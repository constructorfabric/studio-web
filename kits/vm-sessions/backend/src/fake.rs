use crate::settings::Settings;
use axum::{
    Json, Router,
    body::Bytes,
    http::{Method, StatusCode, Uri},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use studio_kit_ports::{
    ide::{CONTROL_V2, IdeRuntime},
    session::LaunchSpec,
};
use uuid::Uuid;

type Requests = Arc<Mutex<Vec<(Method, String, Value)>>>;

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
                return (StatusCode::NOT_FOUND, Json(Value::Null));
            }
            let answer = match path {
                p if p.starts_with("/v2/images/") => json!({"status":"active","os_hash_algo":"sha512","os_hash_value":"a".repeat(128)}),
                p if p.starts_with("/v2.0/security-groups/") => json!({"security_group":{"security_group_rules":[{"direction":"ingress","protocol":"tcp","port_range_min":3003,"port_range_max":3003,"remote_ip_prefix":"10.0.0.1/32"}]}}),
                "/v2.0/ports" => json!({"port":{"id":Uuid::from_u128(7),"fixed_ips":[{"ip_address":"10.0.0.9"}]}}),
                "/v2.1/servers" => json!({"server":{"id":Uuid::from_u128(8)}}),
                p if p.starts_with("/v2.1/servers/") && method == Method::GET => return (StatusCode::NOT_FOUND,Json(Value::Null)),
                "/volumes/detail" => json!({"volumes":[]}),
                "/volumes" => json!({"volume":{"id":Uuid::from_u128(5)}}),
                p if p.starts_with("/volumes/") => json!({"volume":{"status":"available"}}),
                _ => json!({}),
            };
            (StatusCode::OK, Json(answer))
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
