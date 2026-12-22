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
    let seen = Requests::default();
    let log = seen.clone();
    let router = Router::new().fallback(move |method: Method, uri: Uri, bytes: Bytes| {
        let log = log.clone();
        async move {
            let path = uri.path();
            log.lock().unwrap().push((
                method.clone(),
                path.to_owned(),
                serde_json::from_slice(&bytes).unwrap_or_default(),
            ));
            if method == Method::GET && path.contains("persistentvolumeclaims") {
                return (StatusCode::NOT_FOUND, Json(Value::Null));
            }
            let answer = match path {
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
    (format!("http://{addr}"), seen)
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
