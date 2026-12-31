use crate::settings::Settings;
use axum::{
    Json, Router,
    body::Bytes,
    http::{Method, StatusCode, Uri},
    response::IntoResponse,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use studio_kit_ports::{
    ide::{CONTROL_V2, IdeRuntime},
    session::LaunchSpec,
};
use uuid::Uuid;

type Requests = Arc<Mutex<Vec<(Method, String, Value)>>>;

/// The project the fake identity service signs an application credential
/// in to.
pub const PROJECT: Uuid = Uuid::from_u128(0x51);

pub async fn server() -> (String, Requests) {
    let (local, seen, _) = server_with_versions().await;
    (local, seen)
}

/// The compute microversion each request asked for (`OpenStack-API-Version`),
/// by method and path.
pub type Versions = Arc<Mutex<Vec<(Method, String, String)>>>;

/// [`server`], also keeping the compute microversion each request named.
pub async fn server_with_versions() -> (String, Requests, Versions) {
    let seen = Requests::default();
    let log = seen.clone();
    let versions = Versions::default();
    let asked = versions.clone();
    let router = Router::new().fallback(move |method: Method, uri: Uri, headers: axum::http::HeaderMap, bytes: Bytes| {
        let log = log.clone();
        let asked = asked.clone();
        async move {
            let path = uri.path();
            if let Some(version) = headers.get("OpenStack-API-Version").and_then(|v| v.to_str().ok()) {
                asked.lock().unwrap().push((method.clone(), path.to_owned(), version.to_owned()));
            }
            log.lock().unwrap().push((
                method.clone(),
                path.to_owned(),
                serde_json::from_slice(&bytes).unwrap_or_default(),
            ));
            if method == Method::GET && path.contains("persistentvolumeclaims") {
                return (StatusCode::NOT_FOUND, Json(Value::Null)).into_response();
            }
            // Keystone: an application credential named `rejected` fails;
            // any other signs in to [`PROJECT`], every service on this
            // server.
            if path == "/v3/auth/tokens" {
                let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
                if body["auth"]["identity"]["application_credential"]["id"] == "rejected" {
                    return (StatusCode::UNAUTHORIZED, Json(Value::Null)).into_response();
                }
                let host = headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
                let url = format!("http://{host}");
                let catalog: Vec<Value> = ["volumev3", "image", "compute", "network"]
                    .iter()
                    .map(|kind| json!({"type":kind,"endpoints":[{"interface":"public","url":url}]}))
                    .collect();
                return (
                    StatusCode::CREATED,
                    [("x-subject-token", "token")],
                    Json(json!({"token":{"project":{"id":PROJECT,"name":"studio"},"catalog":catalog}})),
                )
                    .into_response();
            }
            let answer = match path {
                p if p.starts_with("/v2/images/") => json!({"status":"active","os_hash_algo":"sha512","os_hash_value":"a".repeat(128)}),
                p if p.starts_with("/v2.0/security-groups/") => json!({"security_group":{"security_group_rules":[{"direction":"ingress","protocol":"tcp","port_range_min":3003,"port_range_max":3003,"remote_ip_prefix":"10.0.0.1/32"}]}}),
                "/v2.0/ports" => json!({"port":{"id":Uuid::from_u128(7),"fixed_ips":[{"ip_address":"10.0.0.9"}]}}),
                "/v2.1/servers" => json!({"server":{"id":Uuid::from_u128(8)}}),
                p if p.starts_with("/v2.1/servers/") && method == Method::GET => return (StatusCode::NOT_FOUND,Json(Value::Null)).into_response(),
                // Discovery: one session network beside an external one, three
                // flavors and a disabled one, one volume type, the quotas.
                "/v2.0/networks" => json!({"networks":[
                    {"id":Uuid::from_u128(0x61),"name":"sessions","shared":false},
                    {"id":Uuid::from_u128(0x62),"name":"public","router:external":true}]}),
                "/v2.0/subnets" => json!({"subnets":[
                    {"id":Uuid::from_u128(0x63),"name":"sessions-v4","network_id":Uuid::from_u128(0x61),"cidr":"192.0.2.0/24","ip_version":4}]}),
                "/v2.1/flavors/detail" => json!({"flavors":[
                    {"id":"f3","name":"m1.large","vcpus":8,"ram":16384,"disk":0},
                    {"id":"f1","name":"m1.small","vcpus":2,"ram":4096,"disk":20},
                    {"id":"f2","name":"m1.standard","vcpus":4,"ram":8192,"disk":0},
                    {"id":"f0","name":"m1.retired","vcpus":4,"ram":8192,"disk":0,"OS-FLV-DISABLED:disabled":true}]}),
                "/types" => json!({"volume_types":[{"id":"t1","name":"ssd"}]}),
                p if p.starts_with("/os-quota-sets/") => json!({"quota_set":{"gigabytes_ssd":{"limit":500,"in_use":200,"reserved":0}}}),
                "/v2.1/limits" => json!({"limits":{"absolute":{"maxTotalCores":20,"totalCoresUsed":4,"maxTotalRAMSize":49152,"totalRAMUsed":16384,"maxTotalInstances":-1,"totalInstancesUsed":2}}}),
                "/limits" => json!({"limits":{"absolute":{"maxTotalVolumeGigabytes":1000,"totalGigabytesUsed":600,"maxTotalVolumes":10,"totalVolumesUsed":3}}}),
                "/volumes/detail" => json!({"volumes":[]}),
                "/volumes" => json!({"volume":{"id":Uuid::from_u128(5)}}),
                p if p.starts_with("/volumes/") => json!({"volume":{"status":"available"}}),
                _ => json!({}),
            };
            (StatusCode::OK, Json(answer)).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (format!("http://{addr}"), seen, versions)
}

pub fn settings() -> Settings {
    serde_json::from_value(json!({
        "backend_ip":"10.0.0.1","default_size":"standard","workspace_gib":20,"gpu_organizations":[],
        "sizes":{"standard":{"vcpus":4,"memory_gib":8,"gpus":0,"warm":0}},
        "provider":{"driver":"kubevirt","namespace":"sessions","storage_class":"fast","image":format!("registry.example.com/guest@sha256:{}","a".repeat(64))}
    })).unwrap()
}

pub fn launch() -> LaunchSpec {
    static RUNTIME: IdeRuntime = IdeRuntime {
        id: "test",
        label: "Test",
        default_image: "test",
        container_port: 3003,
        container_name: "test",
        launch_env: &[],
        control: CONTROL_V2,
        adopt_token_envs: &[],
        capabilities: &[],
        default: false,
    };
    LaunchSpec {
        runtime: &RUNTIME,
        workspace_dir: "workspace".into(),
        workspace_host_dir: String::new(),
        local_binds: vec![],
        size: None,
        image: "test".into(),
        name: "example".into(),
        port: 3003,
        env: vec!["STUDIO_TEST=1".into()],
        labels: [
            (
                "cf.studio.workspace_id".into(),
                Uuid::from_u128(3).to_string(),
            ),
            ("cf.studio.owner".into(), "owner".into()),
        ]
        .into(),
    }
}
