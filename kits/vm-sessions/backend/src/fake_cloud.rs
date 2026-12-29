//! A small stateful OpenStack for the Studio-managed security group and the
//! readiness probe: Neutron security groups, rules, tags, networks and ports,
//! Nova flavors and servers, Glance images. Each request is logged.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Bytes,
    http::{Method, StatusCode, Uri},
};
use reqwest::Client;
use serde_json::{Value, json};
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
                (Method::POST, ["v2.1", "servers"]) => {
                    let sid = id();
                    let mut server = body["server"].clone();
                    server["id"] = json!(sid);
                    server["status"] =
                        json!(s.server_status.clone().unwrap_or_else(|| "ACTIVE".into()));
                    server["fault"] = json!({"message": "No valid host was found."});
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
                    Some(_) => (StatusCode::NO_CONTENT, Json(Value::Null)),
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
