//! A small stateful OpenStack for the Studio-managed security group and the
//! readiness probe: Neutron security groups, rules, tags, networks and ports,
//! Nova flavors and servers (a server's volumes attach and detach), Glance
//! images (created, uploaded, patched, deleted; uploads refused where a test
//! says), Cinder volumes and their upload to Glance. Each request is logged.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Bytes,
    http::{Method, StatusCode, Uri},
};
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use uuid::Uuid;

use crate::openstack::Catalog;

#[derive(Default)]
pub struct State {
    pub groups: BTreeMap<String, Value>,
    pub servers: BTreeMap<String, Value>,
    pub ports: BTreeMap<String, Value>,
    pub images: Vec<Value>,
    pub flavors: Vec<Value>,
    /// Subnets a test names; any other id answers the session subnet.
    pub subnets: BTreeMap<String, Value>,
    pub log: Vec<(Method, String, Value)>,
    /// A server's status once created (`ACTIVE` unless a test says `ERROR`).
    pub server_status: Option<String>,
    /// A server's `OS-EXT-STS:task_state` once created, where a test names
    /// one (`block_device_mapping`: Cinder still making its boot volume).
    pub server_task: Option<String>,
    pub volumes: BTreeMap<String, Value>,
    /// Glance refuses `PUT /v2/images/{id}/file` with 403, as a policy
    /// without `upload_image` for the project's roles does.
    pub forbid_upload: bool,
    /// The SHA-512 Glance records for a volume Cinder uploads as raw.
    pub upload_hash: Option<String>,
    /// The SHA-512 Glance records for a volume Cinder converts to qcow2
    /// (not byte-predictable: a test names it; `e…` unless it does).
    pub qcow2_hash: Option<String>,
    /// How Cinder refuses a qcow2 upload, where a test says: `"error"`
    /// answers the action with 400, `"killed"` leaves the image killed.
    pub qcow2_refusal: Option<&'static str>,
    /// `PUT /v2/images/{id}/file` requests, refused or not.
    pub image_uploads: usize,
}

pub type Shared = Arc<Mutex<State>>;

fn id() -> String {
    Uuid::new_v4().to_string()
}

/// Neutron's two default egress rules on a new group.
fn defaults(group: &str) -> Vec<Value> {
    ["IPv4", "IPv6"]
        .map(|e| {
            json!({"id": id(), "security_group_id": group, "direction": "egress",
                "ethertype": e, "protocol": null, "port_range_min": null,
                "port_range_max": null, "remote_ip_prefix": null, "remote_group_id": null})
        })
        .into()
}

impl State {
    pub fn group(&mut self, name: &str, tags: &[&str], rules: Vec<Value>) -> String {
        let gid = id();
        self.groups.insert(
            gid.clone(),
            json!({"id": gid, "name": name, "tags": tags, "security_group_rules": rules}),
        );
        gid
    }
}

pub async fn start() -> (String, Shared) {
    let state = Shared::default();
    {
        let mut s = state.lock().unwrap();
        s.flavors = vec![
            json!({"id": "f-large", "name": "large", "vcpus": 8, "ram": 16384, "disk": 0}),
            json!({"id": "f-tiny", "name": "tiny", "vcpus": 1, "ram": 256, "disk": 0}),
            json!({"id": "f-small", "name": "small", "vcpus": 1, "ram": 1024, "disk": 0}),
            json!({"id": "f-off", "name": "off", "vcpus": 1, "ram": 1024, "disk": 0,
                "OS-FLV-DISABLED:disabled": true}),
        ];
    }
    let shared = state.clone();
    let router = Router::new().fallback(move |method: Method, uri: Uri, bytes: Bytes| {
        let state = shared.clone();
        async move {
            let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let mut s = state.lock().unwrap();
            let path = uri.path().to_owned();
            s.log.push((method.clone(), uri.to_string(), body.clone()));
            let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
            let not_found = (StatusCode::NOT_FOUND, Json(Value::Null));
            let ok = |v: Value| (StatusCode::OK, Json(v));
            match (method.clone(), parts.as_slice()) {
                (Method::GET, ["v2.0", "security-groups"]) => {
                    ok(json!({"security_groups": s.groups.values().cloned().collect::<Vec<_>>()}))
                }
                (Method::POST, ["v2.0", "security-groups"]) => {
                    let gid = id();
                    let group = json!({"id": gid, "name": body["security_group"]["name"],
                        "description": body["security_group"]["description"], "tags": [],
                        "security_group_rules": defaults(&gid)});
                    s.groups.insert(gid, group.clone());
                    (StatusCode::CREATED, Json(json!({"security_group": group})))
                }
                (Method::GET, ["v2.0", "security-groups", gid]) => match s.groups.get(*gid) {
                    Some(g) => ok(json!({"security_group": g})),
                    None => not_found,
                },
                (Method::PUT, ["v2.0", "security-groups", gid, "tags"]) => {
                    match s.groups.get_mut(*gid) {
                        Some(g) => {
                            g["tags"] = body["tags"].clone();
                            ok(json!({"tags": body["tags"]}))
                        }
                        None => not_found,
                    }
                }
                (Method::DELETE, ["v2.0", "security-groups", gid]) => match s.groups.remove(*gid) {
                    Some(_) => (StatusCode::NO_CONTENT, Json(Value::Null)),
                    None => not_found,
                },
                (Method::POST, ["v2.0", "security-group-rules"]) => {
                    let mut rule = body["security_group_rule"].clone();
                    rule["id"] = json!(id());
                    for key in [
                        "remote_group_id",
                        "protocol",
                        "port_range_min",
                        "port_range_max",
                    ] {
                        if rule.get(key).is_none() {
                            rule[key] = Value::Null;
                        }
                    }
                    let gid = rule["security_group_id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    match s.groups.get_mut(&gid) {
                        Some(g) => {
                            g["security_group_rules"]
                                .as_array_mut()
                                .unwrap()
                                .push(rule.clone());
                            (
                                StatusCode::CREATED,
                                Json(json!({"security_group_rule": rule})),
                            )
                        }
                        None => not_found,
                    }
                }
                (Method::DELETE, ["v2.0", "security-group-rules", rid]) => {
                    for g in s.groups.values_mut() {
                        let rules = g["security_group_rules"].as_array_mut().unwrap();
                        if let Some(at) = rules.iter().position(|r| r["id"] == *rid) {
                            rules.remove(at);
                            return (StatusCode::NO_CONTENT, Json(Value::Null));
                        }
                    }
                    not_found
                }
                (Method::GET, ["v2.0", "networks", nid]) => {
                    ok(json!({"network": {"id": nid, "name": "sessions", "subnets": ["s-1"]}}))
                }
                (Method::GET, ["v2.0", "subnets", sid]) => match s.subnets.get(*sid) {
                    Some(subnet) => ok(json!({"subnet": subnet})),
                    None => {
                        ok(json!({"subnet": {"id": sid, "cidr": "192.0.2.0/24", "ip_version": 4}}))
                    }
                },
                (Method::GET, ["v2.0", "ports"]) => {
                    // `fixed_ips=ip_address=<address>`, as Neutron filters.
                    let address = uri
                        .query()
                        .and_then(|q| {
                            reqwest::Url::parse(&format!("http://x/?{q}"))
                                .ok()?
                                .query_pairs()
                                .find(|(k, _)| k == "fixed_ips")
                                .and_then(|(_, v)| v.strip_prefix("ip_address=").map(str::to_owned))
                        })
                        .unwrap_or_default();
                    let ports: Vec<Value> = s
                        .ports
                        .values()
                        .filter(|p| {
                            p["fixed_ips"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .any(|ip| ip["ip_address"] == address.as_str())
                        })
                        .cloned()
                        .collect();
                    ok(json!({"ports": ports}))
                }
                (Method::POST, ["v2.0", "ports"]) => {
                    let pid = id();
                    let port = json!({"id": pid, "name": body["port"]["name"],
                        "security_groups": body["port"]["security_groups"],
                        "fixed_ips": [{"ip_address": "192.0.2.50"}]});
                    s.ports.insert(pid, port.clone());
                    (StatusCode::CREATED, Json(json!({"port": port})))
                }
                (Method::DELETE, ["v2.0", "ports", pid]) => match s.ports.remove(*pid) {
                    Some(_) => (StatusCode::NO_CONTENT, Json(Value::Null)),
                    None => not_found,
                },
                (Method::GET, ["v2.1", "flavors", "detail"]) => {
                    ok(json!({"flavors": s.flavors.clone()}))
                }
                (Method::GET, ["v2", "images"]) => ok(json!({"images": s.images.clone()})),
                (Method::GET, ["v2", "images", iid]) => {
                    match s.images.iter().find(|i| i["id"] == *iid) {
                        Some(i) => ok(i.clone()),
                        None => not_found,
                    }
                }
                (Method::POST, ["v2", "images"]) => {
                    let mut image = body.clone();
                    image["id"] = json!(id());
                    image["status"] = json!("queued");
                    s.images.push(image.clone());
                    (StatusCode::CREATED, Json(image))
                }
                (Method::PUT, ["v2", "images", iid, "file"]) => {
                    s.image_uploads += 1;
                    if s.forbid_upload {
                        return (
                            StatusCode::FORBIDDEN,
                            Json(json!({"message": "You are not authorized to complete upload_image action."})),
                        );
                    }
                    let hash = hex::encode(Sha512::digest(&bytes));
                    match s.images.iter_mut().find(|i| i["id"] == *iid) {
                        Some(i) => {
                            i["status"] = json!("active");
                            i["os_hash_algo"] = json!("sha512");
                            i["os_hash_value"] = json!(hash);
                            i["size"] = json!(bytes.len());
                            (StatusCode::NO_CONTENT, Json(Value::Null))
                        }
                        None => not_found,
                    }
                }
                (Method::PATCH, ["v2", "images", iid]) => {
                    match s.images.iter_mut().find(|i| i["id"] == *iid) {
                        Some(i) => {
                            for op in body.as_array().into_iter().flatten() {
                                let key = op["path"].as_str().unwrap_or("/").trim_start_matches('/');
                                i[key] = op["value"].clone();
                            }
                            ok(i.clone())
                        }
                        None => not_found,
                    }
                }
                (Method::DELETE, ["v2", "images", iid]) => {
                    match s.images.iter().position(|i| i["id"] == *iid) {
                        Some(at) => {
                            s.images.remove(at);
                            (StatusCode::NO_CONTENT, Json(Value::Null))
                        }
                        None => not_found,
                    }
                }
                (Method::GET, ["v2.1", "servers"]) => ok(json!({"servers": []})),
                (Method::POST, ["volumes"]) => {
                    let vid = id();
                    let mut volume = body["volume"].clone();
                    volume["id"] = json!(vid);
                    volume["status"] = json!("available");
                    s.volumes.insert(vid, volume.clone());
                    (StatusCode::ACCEPTED, Json(json!({"volume": volume})))
                }
                (Method::GET, ["volumes", "detail"]) => {
                    ok(json!({"volumes": s.volumes.values().cloned().collect::<Vec<_>>()}))
                }
                (Method::GET, ["volumes", vid]) => match s.volumes.get(*vid) {
                    Some(v) => ok(json!({"volume": v})),
                    None => not_found,
                },
                (Method::DELETE, ["volumes", vid]) => match s.volumes.get(*vid) {
                    Some(v) if v["status"] != "available" => {
                        (StatusCode::BAD_REQUEST, Json(json!({"message": "volume busy"})))
                    }
                    Some(_) => {
                        s.volumes.remove(*vid);
                        (StatusCode::ACCEPTED, Json(Value::Null))
                    }
                    None => not_found,
                },
                (Method::POST, ["volumes", vid, "action"]) => {
                    let upload = &body["os-volume_upload_image"];
                    let Some(volume) = s.volumes.get(*vid).cloned() else {
                        return not_found;
                    };
                    if upload.is_null() || volume["status"] != "available" {
                        return (StatusCode::BAD_REQUEST, Json(json!({"message": "invalid volume"})));
                    }
                    let iid = id();
                    let bytes = volume["size"].as_u64().unwrap_or(0) << 30;
                    let qcow2 = upload["disk_format"] == "qcow2";
                    if qcow2 && s.qcow2_refusal == Some("error") {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"message": "Invalid disk-format 'qcow2' specified."})),
                        );
                    }
                    let (status, hash, size) = if qcow2 {
                        let status = if s.qcow2_refusal == Some("killed") { "killed" } else { "active" };
                        (status, s.qcow2_hash.clone().unwrap_or_else(|| "e".repeat(128)), bytes / 8)
                    } else {
                        ("active", s.upload_hash.clone().unwrap_or_else(|| "f".repeat(128)), bytes)
                    };
                    s.images.push(json!({"id": iid, "name": upload["image_name"],
                        "status": status, "visibility": "shared",
                        "disk_format": upload["disk_format"], "container_format": upload["container_format"],
                        "os_hash_algo": "sha512", "os_hash_value": hash,
                        "size": size, "virtual_size": bytes}));
                    (
                        StatusCode::ACCEPTED,
                        Json(json!({"os-volume_upload_image": {"image_id": iid, "status": "uploading"}})),
                    )
                }
                (Method::POST, ["v2.1", "servers"]) => {
                    let sid = id();
                    let mut server = body["server"].clone();
                    server["id"] = json!(sid);
                    server["status"] =
                        json!(s.server_status.clone().unwrap_or_else(|| "ACTIVE".into()));
                    server["fault"] = json!({"message": "No valid host was found."});
                    if let Some(task) = &s.server_task {
                        server["OS-EXT-STS:task_state"] = json!(task);
                    }
                    for disk in server["block_device_mapping_v2"].as_array().into_iter().flatten() {
                        if disk["source_type"] == "volume"
                            && let Some(v) = s.volumes.get_mut(disk["uuid"].as_str().unwrap_or_default())
                        {
                            v["status"] = json!("in-use");
                        }
                    }
                    s.servers.insert(sid.clone(), server);
                    (StatusCode::ACCEPTED, Json(json!({"server": {"id": sid}})))
                }
                (Method::GET, ["v2.1", "servers", "detail"]) => {
                    ok(json!({"servers": s.servers.values().cloned().collect::<Vec<_>>()}))
                }
                (Method::GET, ["v2.1", "servers", sid]) => match s.servers.get(*sid) {
                    Some(v) => ok(json!({"server": v})),
                    None => not_found,
                },
                (Method::DELETE, ["v2.1", "servers", sid]) => match s.servers.remove(*sid) {
                    Some(server) => {
                        // Its volumes detach.
                        for disk in server["block_device_mapping_v2"].as_array().into_iter().flatten() {
                            if let Some(v) = s.volumes.get_mut(disk["uuid"].as_str().unwrap_or_default()) {
                                v["status"] = json!("available");
                            }
                        }
                        (StatusCode::NO_CONTENT, Json(Value::Null))
                    }
                    None => not_found,
                },
                _ => not_found,
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (format!("http://{addr}"), state)
}

/// A catalogue whose every service is the fake.
pub fn catalog<'a>(http: &'a Client, local: &str) -> Catalog<'a> {
    Catalog {
        http,
        services: Value::Array(
            ["volumev3", "image", "compute", "network"]
                .map(|kind| json!({"type": kind, "endpoints": [{"interface": "public", "url": local}]}))
                .into(),
        ),
        token: reqwest::header::HeaderValue::from_static(""),
        project: (Uuid::from_u128(1), "studio".into()),
    }
}
