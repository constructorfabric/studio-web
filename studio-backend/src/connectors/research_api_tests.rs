use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::*;

const ACCOUNT: &str = "/api/platform-account/v1";
const DAV: &str = "/api/platform-storage/desks/d1/dav/project/";

/// A fake Research: the account API, a desk's WebDAV and the build logs, on
/// one origin as on a stand. What it was sent, and the state it keeps.
struct Fake {
    /// The token it accepts.
    token: String,
    auth: Vec<String>,
    calls: Vec<String>,
    desks: Vec<Value>,
    /// Whether the project may have more than one desk.
    multi_desk: bool,
    desk_status: String,
    folders: BTreeSet<String>,
    files: BTreeMap<String, Vec<u8>>,
    removed: Vec<String>,
    /// Image id -> (name, dockerfile, polls before it ends).
    images: BTreeMap<String, (String, String, u32)>,
    image_ends: &'static str,
    /// Each image reports `error` once before it ends, as Research does
    /// while it retries a build itself.
    image_blips: bool,
    /// The project's deployments, off in a new Research project.
    deployment_enabled: bool,
    /// Whether the member owns the project: only its owner may turn its
    /// deployments on.
    owner: bool,
    /// The member's tenant lacks the Research licence: every key call is
    /// refused 403, as Research does.
    unlicensed: bool,
    /// What a refused token is answered (empty: nothing).
    unauthorized_body: &'static str,
    /// A service started fails instead of running.
    crashes: bool,
    /// A service starting stays starting, as one whose container crashes
    /// as it starts does.
    stuck: bool,
    /// What each connection to a service's log is sent, in turn.
    service_logs: Vec<&'static str>,
    apps: Vec<Value>,
    /// Service id -> service.
    services: BTreeMap<String, Value>,
    bodies: Vec<(String, Value)>,
    /// How many WebDAV calls answer 502 "no healthy upstream" first, as
    /// Research's gateway did while a desk's storage was not there.
    dav_unavailable: u32,
    /// Each PUT's `Content-Range` and `X-CheckSum`, with its body's size.
    parts: Vec<(String, String, usize)>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            token: "t0ken".into(),
            auth: Vec::new(),
            calls: Vec::new(),
            desks: Vec::new(),
            multi_desk: true,
            desk_status: "not_started".into(),
            folders: BTreeSet::new(),
            files: BTreeMap::new(),
            removed: Vec::new(),
            images: BTreeMap::new(),
            image_ends: "done",
            image_blips: false,
            deployment_enabled: false,
            owner: true,
            unlicensed: false,
            unauthorized_body: "",
            crashes: false,
            stuck: false,
            service_logs: Vec::new(),
            apps: Vec::new(),
            services: BTreeMap::new(),
            bodies: Vec::new(),
            dav_unavailable: 0,
            parts: Vec::new(),
        }
    }
}

type Shared = Arc<Mutex<Fake>>;

fn refusal(msg: &str) -> Response {
    (
        StatusCode::MISDIRECTED_REQUEST,
        Json(json!({ "detail": { "msg": msg, "error_code": 4001 } })),
    )
        .into_response()
}

fn service(id: &str, name: &str, status: &str, link: Option<&str>) -> Value {
    json!({ "id": id, "name": name, "image_id": "i", "hardware_configuration_id": "h",
            "volumes": [], "ports": [], "environment_variables": [], "status": status, "link": link })
}

async fn handle(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut f = s.lock().unwrap();
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    // An access key comes in Research's own header, anything else as a bearer.
    let (auth, seen) = match header("x-research-accesskey") {
        Some(key) => (key.clone(), format!("X-Research-AccessKey: {key}")),
        None => {
            let bearer = header("authorization").unwrap_or_default();
            (bearer.clone(), bearer)
        }
    };
    let path = uri.path().to_owned();
    // A product's public addresses, on the same origin here, take no token.
    match path.as_str() {
        "/up" => return "ok".into_response(),
        "/down" => return StatusCode::BAD_GATEWAY.into_response(),
        _ => {}
    }
    f.auth.push(seen);
    f.calls.push(format!("{method} {path}"));
    if auth != format!("Bearer {}", f.token) {
        return (StatusCode::UNAUTHORIZED, f.unauthorized_body).into_response();
    }
    if f.unlicensed && path.starts_with(ACCOUNT) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "detail": { "msg": "Insufficient permission", "error_code": 20005 } })),
        )
            .into_response();
    }
    let json_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);

    // A key is made with the sign-in's token; from then on the key is what
    // Research accepts.
    if method == Method::POST && path == "/api/platform-account/access-keys" {
        f.bodies.push((path, json_body.clone()));
        f.token = "rk-made".into();
        return Json(
            json!({ "id": "k1", "name": json_body["name"], "key": "rk-made",
                            "expires_at": json_body["expires_at"] }),
        )
        .into_response();
    }

    if let Some(rel) = path.strip_prefix(DAV) {
        if f.dav_unavailable > 0 {
            f.dav_unavailable -= 1;
            return (StatusCode::BAD_GATEWAY, "no healthy upstream").into_response();
        }
        let rel = rel.trim_end_matches('/').to_owned();
        return match method.as_str() {
            "MKCOL" => {
                if f.folders.insert(rel) {
                    StatusCode::CREATED.into_response()
                } else {
                    StatusCode::METHOD_NOT_ALLOWED.into_response()
                }
            }
            "PUT" => {
                if let Some(range) = headers.get("content-range").and_then(|v| v.to_str().ok()) {
                    let sum = headers
                        .get("x-checksum")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default();
                    f.parts.push((range.to_owned(), sum.to_owned(), body.len()));
                }
                f.files.insert(rel, body.to_vec());
                StatusCode::CREATED.into_response()
            }
            "GET" => match f.files.get(&rel) {
                Some(b) => b.clone().into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            },
            "DELETE" => {
                f.removed.push(rel.clone());
                f.files.retain(|k, _| !k.starts_with(&rel));
                StatusCode::NO_CONTENT.into_response()
            }
            _ => StatusCode::BAD_REQUEST.into_response(),
        };
    }
    // A service's log: each connection takes the next of `service_logs`,
    // the last one again once they run out.
    if path.starts_with("/api/platform-keeper/services/") {
        let body = if f.service_logs.len() > 1 {
            f.service_logs.remove(0)
        } else {
            f.service_logs
                .first()
                .copied()
                .unwrap_or("event: log\ndata: listening on 127.0.0.1:8080\n\n")
        };
        return body.into_response();
    }
    if path.starts_with("/api/platform-keeper/image-builds/") {
        return "event: log\ndata: Step 3/7 : RUN cargo build\ndata: error[E0425]: cannot find value `x`\n\n"
            .into_response();
    }
    let Some(route) = path.strip_prefix(ACCOUNT) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let parts: Vec<&str> = route.trim_start_matches('/').split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        ("GET", ["auth", "session"]) => Json(json!({
            "user": { "id": "u-1", "email": "ann@example.com", "first_name": "Ann", "last_name": "Lee", "status": "active" },
            "refresh_interval": 300, "config": {}, "state": "active"
        }))
        .into_response(),
        ("GET", ["projects"]) => Json(json!({ "total": 1, "results": [{
            "id": "p1", "name": "ML team", "archived": false, "multi_desk": true
        }] }))
        .into_response(),
        ("GET", ["projects", p]) => Json(json!({
            "id": p, "name": "ML team", "deployment_enabled": f.deployment_enabled
        }))
        .into_response(),
        // As Research (HYP-3135): a key turns deployments on with this
        // route, and only the project's owner may.
        ("POST", ["projects", p, "deployment"]) => {
            f.bodies.push((format!("DEPLOYMENT {p}"), json_body.clone()));
            if !f.owner {
                return (
                    StatusCode::MISDIRECTED_REQUEST,
                    [("x-rp-error-code", "40005")],
                    Json(json!({ "detail": { "msg": "You are not owner of project", "error_code": 40005 } })),
                )
                    .into_response();
            }
            if let Some(on) = json_body["enabled"].as_bool() {
                f.deployment_enabled = on;
            }
            Json(json!({ "id": p, "deployment_enabled": f.deployment_enabled })).into_response()
        }
        ("GET", ["projects", p, "hardware-configurations"]) => {
            if *p != "p%201" && *p != "p 1" {
                return refusal("Project not found");
            }
            Json(json!({ "total": 3, "results": [
                { "id": "gpu-a10", "name": "A10", "cpu_count": 8.0, "ram_gb": 32, "available_for_trial": true,
                  "gpu": { "name": "A10", "vram_gb": 24, "amount": 1 }, "availability": { "status": "high", "total": 4, "used": 0 } },
                { "id": "cpu-s", "name": "CPU S", "cpu_count": 2.0, "ram_gb": 4, "available_for_trial": false, "gpu": null },
                { "id": "old", "name": "Old", "cpu_count": 1.0, "ram_gb": 2, "available_for_trial": false, "gpu": null, "removed": true },
            ] }))
            .into_response()
        }
        ("GET", ["projects", _, "desks"]) => {
            Json(json!({ "total": f.desks.len(), "results": f.desks })).into_response()
        }
        ("POST", ["projects", _, "desks"]) => {
            if !f.multi_desk && !f.desks.is_empty() {
                return refusal("Multi-desk is disabled for this project");
            }
            let desk = json!({ "id": "d1", "name": json_body["name"], "filesystem": { "status": "not_started" } });
            f.desks.push(desk.clone());
            Json(desk).into_response()
        }
        ("GET", ["desks", d]) => {
            Json(json!({ "id": d, "name": "studio", "filesystem": { "status": f.desk_status } }))
                .into_response()
        }
        ("POST", ["desks", d, "filesystem"]) => {
            // It takes one more look to come up.
            f.desk_status = "starting".into();
            let next = json!({ "id": d, "name": "studio", "filesystem": { "status": "starting" } });
            f.desk_status = "running".into();
            Json(next).into_response()
        }
        ("DELETE", ["desks", _, "filesystem"]) => {
            f.desk_status = "not_started".into();
            Json(json!({})).into_response()
        }
        ("POST", ["desks", _, "images"]) => {
            let id = format!("img-{}", f.images.len() + 1);
            let name = json_body["name"].as_str().unwrap_or_default().to_owned();
            let dockerfile = json_body["dockerfile"].as_str().unwrap_or_default().to_owned();
            f.images.insert(id.clone(), (name.clone(), dockerfile, 2));
            Json(json!({ "id": id, "name": name, "build_status": "not_started" })).into_response()
        }
        ("GET", ["images", id]) => {
            let (ends, blips) = (f.image_ends, f.image_blips);
            let Some(img) = f.images.get_mut(*id) else {
                return refusal("Image not found");
            };
            img.2 = img.2.saturating_sub(1);
            let status = match img.2 {
                0 => ends,
                1 if blips => "error",
                _ => "in_progress",
            };
            Json(json!({ "id": id, "name": img.0, "build_status": status })).into_response()
        }
        ("GET", ["projects", _, "applications"]) => {
            let apps: Vec<Value> = f
                .apps
                .iter()
                .map(|a| {
                    let mut a = a.clone();
                    let ids: Vec<String> = a["service_ids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect();
                    a["services"] = ids.iter().filter_map(|i| f.services.get(i).cloned()).collect();
                    a
                })
                .collect();
            Json(json!({ "total": apps.len(), "results": apps })).into_response()
        }
        ("POST", ["projects", _, "applications"]) => {
            let app = json!({ "id": "a-new", "name": json_body["name"], "project_id": "p1",
                              "created_at": "2026-10-29T00:00:00Z", "services": [], "service_ids": [] });
            f.apps.push(app.clone());
            Json(app).into_response()
        }
        ("GET", ["applications", a]) => {
            let Some(app) = f.apps.iter().find(|x| x["id"] == *a).cloned() else {
                return refusal("Application not found");
            };
            let services: Vec<Value> = f.services.values().cloned().collect();
            Json(json!({ "id": app["id"], "name": app["name"], "services": services })).into_response()
        }
        ("DELETE", ["applications", _]) => StatusCode::NO_CONTENT.into_response(),
        ("POST", ["applications", _, "services"]) => {
            if json_body["image_id"].as_str().unwrap_or_default().is_empty() {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "detail": [{ "loc": ["body", "image_id"], "msg": "Field required" }] })),
                )
                    .into_response();
            }
            let name = json_body["name"].as_str().unwrap_or_default().to_owned();
            let id = format!("s-{name}");
            f.bodies.push((format!("POST {name}"), json_body.clone()));
            f.services.insert(id.clone(), service(&id, &name, "stopped", Some(&format!("https://{id}.apps.example"))));
            Json(f.services[&id].clone()).into_response()
        }
        ("PATCH", ["applications", _, "services", sid]) => {
            f.bodies.push((format!("PATCH {sid}"), json_body.clone()));
            Json(f.services.get(*sid).cloned().unwrap_or(Value::Null)).into_response()
        }
        ("GET", ["services", sid]) => match f.services.get(*sid) {
            Some(s) => {
                let s = s.clone();
                // A service started is running at the next look, one
                // stopped is stopped.
                let next = match s["status"].as_str() {
                    Some("starting") if f.stuck => "",
                    Some("starting") if f.crashes => "failed",
                    Some("starting") => "running",
                    Some("stopping") => "stopped",
                    _ => "",
                };
                if !next.is_empty() {
                    f.services.get_mut(*sid).unwrap()["status"] = json!(next);
                }
                Json(s).into_response()
            }
            None => refusal("Service not found"),
        },
        // As Research: a start only from stopped or failed, a stop only
        // from running.
        ("POST", ["services", sid, verb]) if *verb == "start" || *verb == "stop" => {
            let Some(s) = f.services.get_mut(*sid) else {
                return refusal("Service not found");
            };
            let from = s["status"].as_str().unwrap_or_default().to_owned();
            if *verb == "start" && !matches!(from.as_str(), "stopped" | "failed" | "") {
                return refusal("Service is not stopped.");
            }
            if *verb == "stop" && from != "running" {
                return refusal("Service is not running.");
            }
            s["status"] = json!(if *verb == "start" { "starting" } else { "stopping" });
            let answer = s.clone();
            f.bodies.push((format!("{} {sid}", verb.to_uppercase()), json!(from)));
            Json(answer).into_response()
        }
        ("DELETE", ["services", sid]) => {
            f.services.remove(*sid);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// A fake Research on a free port; the connection's address and its state.
async fn serve(fake: Fake) -> (String, Shared) {
    let shared: Shared = Arc::new(Mutex::new(fake));
    let app = Router::new()
        .fallback(handle)
        .layer(axum::extract::DefaultBodyLimit::disable())
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("{origin}{ACCOUNT}/"), shared)
}

fn api(url: &str) -> ResearchApi {
    ResearchApi::new(reqwest::Client::new(), url, "t0ken".into())
}

const FAST: Pace = Pace {
    poll: Duration::from_millis(1),
    desk_for: Duration::from_secs(5),
    build_for: Duration::from_secs(5),
    start_for: Duration::from_secs(5),
    settle: Duration::ZERO,
    ready_for: Duration::ZERO,
};

fn quiet<'a>(_: String) -> BoxFuture<'a, ()> {
    Box::pin(async {})
}

fn token_is(t: &'static str) -> Renew {
    Arc::new(move || -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move { Ok(t.to_owned()) })
    })
}

fn never() -> bool {
    false
}

#[test]
fn the_services_beside_the_account_api_are_found_on_its_origin() {
    let (account, base) = roots("https://stand.example/api/platform-account/v1/");
    assert_eq!(account, "https://stand.example/api/platform-account/v1");
    assert_eq!(base, "https://stand.example");
    let (account, _) = roots("https://stand.example/api/platform-account");
    assert_eq!(account, "https://stand.example/api/platform-account/v1");
    let (_, base) = roots("http://127.0.0.1:9/other/v1");
    assert_eq!(base, "http://127.0.0.1:9");
}

#[tokio::test]
async fn who_projects_and_hardware_are_read_with_the_members_token() {
    let (url, seen) = serve(Fake::default()).await;
    let api = api(&url);
    let me = api.me().await.unwrap();
    assert_eq!(me.id, "u-1");
    assert_eq!(me.display_name().as_deref(), Some("Ann Lee"));
    assert_eq!(
        api.projects().await.unwrap(),
        [Project {
            id: "p1".into(),
            name: "ML team".into(),
            // Not in the list: read from the project itself.
            deployment_enabled: Some(false),
        }]
    );
    assert!(
        seen.lock()
            .unwrap()
            .auth
            .iter()
            .all(|a| a == "Bearer t0ken")
    );

    let hw = api.hardware("p 1").await.unwrap();
    let ids: Vec<_> = hw.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(
        ids,
        ["gpu-a10", "cpu-s"],
        "a removed configuration is not offered"
    );
    assert!(hw[0].trial && hw[0].gpu);
    assert_eq!(smallest(&hw).unwrap().id, "cpu-s");
    assert!(
        seen.lock().unwrap().calls.contains(&format!(
            "GET {ACCOUNT}/projects/p%201/hardware-configurations"
        )),
        "a project id is escaped into the path"
    );

    let e = api.hardware("other").await.unwrap_err().to_string();
    assert_eq!(
        e,
        "Constructor Research refused the hardware: Project not found"
    );
}

#[tokio::test]
async fn a_sign_in_makes_an_access_key_and_calls_go_with_it_in_researchs_header() {
    let (url, seen) = serve(Fake::default()).await;
    let made = api(&url)
        .create_access_key("studio", "2027-01-31T00:00:00Z")
        .await
        .unwrap();
    assert_eq!((made.id.as_str(), made.key.as_str()), ("k1", "rk-made"));
    assert_eq!(
        seen.lock().unwrap().bodies[0],
        (
            "/api/platform-account/access-keys".to_owned(),
            json!({ "name": "studio", "expires_at": "2027-01-31T00:00:00Z" })
        ),
        "keys are made on the account API's root, not under /v1"
    );

    let keyed = ResearchApi::new(reqwest::Client::new(), &url, made.key);
    assert_eq!(keyed.me().await.unwrap().id, "u-1");
    assert_eq!(
        seen.lock().unwrap().auth.last().map(String::as_str),
        Some("X-Research-AccessKey: Bearer rk-made")
    );
}

#[tokio::test]
async fn a_refused_token_is_renewed_once_and_then_the_member_signs_in_again() {
    let (url, seen) = serve(Fake {
        token: "fresh".into(),
        ..Fake::default()
    })
    .await;

    let e = api(&url).projects().await.unwrap_err().to_string();
    assert_eq!(e, SIGN_IN_AGAIN);

    let renewed = api(&url).renewing(token_is("fresh"));
    assert_eq!(renewed.projects().await.unwrap()[0].id, "p1");
    // The list, refused then renewed; then the project itself, for its
    // Deployment setting the list does not carry -- with the renewed token.
    assert_eq!(
        seen.lock().unwrap().auth[1..],
        ["Bearer t0ken", "Bearer fresh", "Bearer fresh"]
    );

    let stale = api(&url).renewing(token_is("stale"));
    let e = stale.projects().await.unwrap_err().to_string();
    assert_eq!(e, SIGN_IN_AGAIN, "renewed once, not forever");
}

#[tokio::test]
async fn a_build_starts_a_desk_uploads_the_tree_builds_each_image_and_stops_the_desk() {
    let (url, seen) = serve(Fake::default()).await;
    seen.lock().unwrap().files.insert(
        ".git/info/exclude".into(),
        b"# git ls-files --others\n".to_vec(),
    );
    let work = std::env::temp_dir().join(format!("research-api-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(work.join("repo/src")).unwrap();
    std::fs::create_dir_all(work.join("repo/.git")).unwrap();
    std::fs::create_dir_all(work.join("repo/target/debug")).unwrap();
    std::fs::write(work.join("repo/studio-api.dockerfile"), "FROM scratch\n").unwrap();
    std::fs::write(work.join("repo/src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(work.join("repo/.git/HEAD"), "ref: x\n").unwrap();
    std::fs::write(work.join("repo/target/debug/big"), "x").unwrap();

    let images = [ImageBuild {
        key: "api".into(),
        name: "gbx-api".into(),
        dockerfile: "repo/studio-api.dockerfile".into(),
    }];
    let built = api(&url)
        .build_in_desk("p1", &work, "research-b1", &images, FAST, &quiet, &never)
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(&work);
    assert_eq!(
        built,
        [Built {
            key: "api".into(),
            name: "gbx-api".into(),
            id: "img-1".into()
        }]
    );

    let f = seen.lock().unwrap();
    assert_eq!(
        f.desks[0]["name"], STUDIO_DESK,
        "Studio builds in a desk of its own"
    );
    let calls = |c: &str| f.calls.iter().filter(|x| x.as_str() == c).count();
    assert_eq!(calls(&format!("POST {ACCOUNT}/desks/d1/filesystem")), 1);
    assert_eq!(
        calls(&format!("DELETE {ACCOUNT}/desks/d1/filesystem")),
        1,
        "the desk Studio started is stopped"
    );
    assert!(f.folders.contains("studio-build/research-b1/repo/src"));
    assert!(
        !f.folders
            .iter()
            .any(|d| d.contains(".git") || d.contains("target"))
    );
    assert_eq!(
        f.images["img-1"].1, "studio-build/research-b1/repo/studio-api.dockerfile",
        "the Dockerfile is named by its path in the project folder"
    );
    assert_eq!(
        f.removed,
        [
            "studio-build/research-b1",
            "studio-build/research-b1",
            "studio-build/.studio-desk-lock"
        ],
        "cleared before the upload, removed after the build, the desk let go"
    );
    assert!(
        String::from_utf8_lossy(&f.files[".git/info/exclude"]).ends_with("\n/studio-build/\n"),
        "the build folder is kept out of the project's git"
    );
    assert!(
        f.calls
            .iter()
            .any(|c| c == &format!("PUT {DAV}studio-build/research-b1/repo/src/main.rs")),
        "{:?}",
        f.calls
    );
}

#[tokio::test]
async fn a_failed_image_is_built_once_more_then_says_which_and_its_last_log_lines() {
    let (url, seen) = serve(Fake {
        image_ends: "error",
        desk_status: "running".into(),
        multi_desk: false,
        desks: vec![json!({ "id": "d1", "name": "main", "filesystem": { "status": "running" } })],
        ..Fake::default()
    })
    .await;
    // One desk per project: creating Studio's own is refused.
    let work = std::env::temp_dir().join(format!("research-api-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("Dockerfile"), "FROM scratch\n").unwrap();
    let images = [ImageBuild {
        key: "api".into(),
        name: "gbx-api".into(),
        dockerfile: "Dockerfile".into(),
    }];
    let e = api(&url)
        .build_in_desk("p1", &work, "b2", &images, FAST, &quiet, &never)
        .await
        .unwrap_err()
        .to_string();
    let _ = std::fs::remove_dir_all(&work);
    assert!(
        e.starts_with(
            "Constructor Research could not build image gbx-api (Dockerfile), nor again as gbx-api-r2:\n"
        ),
        "{e}"
    );
    assert!(e.ends_with("error[E0425]: cannot find value `x`"), "{e}");
    let f = seen.lock().unwrap();
    let names: Vec<&str> = f.images.values().map(|i| i.0.as_str()).collect();
    assert_eq!(names, ["gbx-api", "gbx-api-r2"]);
    assert!(
        !f.calls
            .iter()
            .any(|c| c.ends_with("/desks/d1/filesystem") && c.starts_with("DELETE")),
        "a desk that was already running is left running"
    );
}

#[tokio::test]
async fn an_error_research_reports_for_a_moment_is_not_a_failed_build() {
    let (url, seen) = serve(Fake {
        image_blips: true,
        desk_status: "running".into(),
        ..Fake::default()
    })
    .await;
    let work = std::env::temp_dir().join(format!("research-api-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("Dockerfile"), "FROM scratch\n").unwrap();
    let images = [ImageBuild {
        key: "api".into(),
        name: "gbx-api".into(),
        dockerfile: "Dockerfile".into(),
    }];
    let built = api(&url)
        .build_in_desk("p1", &work, "b3", &images, FAST, &quiet, &never)
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(&work);
    assert_eq!(built[0].id, "img-1");
    assert_eq!(
        seen.lock().unwrap().images.len(),
        1,
        "nothing is built again"
    );
}

#[test]
fn an_image_built_again_keeps_to_thirty_characters() {
    assert_eq!(retry_name("gbx-api"), "gbx-api-r2");
    let again = retry_name("a-very-long-product-image-name");
    assert_eq!(again, "a-very-long-product-image-n-r2");
    assert!(again.len() <= 30);
}

#[tokio::test]
async fn an_application_is_reconciled_service_by_service() {
    let mut fake = Fake::default();
    fake.apps.push(json!({ "id": "a1", "name": "shop-dev", "project_id": "p1",
                           "created_at": "2026-10-29T00:00:00Z", "service_ids": ["s-web", "s-old"] }));
    fake.services.insert(
        "s-web".into(),
        service(
            "s-web",
            "web",
            "running",
            Some("https://s-web.apps.example"),
        ),
    );
    fake.services
        .insert("s-old".into(), service("s-old", "old", "running", None));
    let (url, seen) = serve(fake).await;

    let body = |name: &str| ServiceBody {
        name: name.into(),
        image_id: "img-1".into(),
        hardware_configuration_id: "cpu-s".into(),
        volumes: vec![VolumeBody {
            name: "data".into(),
            mount_point: "/data".into(),
            size_gb: 10,
        }],
        ports: vec![PortBody {
            number: 8087,
            expose_to_internet: name == "web",
        }],
        environment_variables: vec![EnvBody {
            name: "MODE".into(),
            value: "live".into(),
        }],
    };
    let app = api(&url)
        .put_application("p1", "shop-dev", &[body("web"), body("db")], FAST, &quiet)
        .await
        .unwrap();
    let mut links = app.links();
    links.sort();
    assert_eq!(
        links,
        ["https://s-db.apps.example", "https://s-web.apps.example"]
    );

    let f = seen.lock().unwrap();
    let sent: Vec<&str> = f.bodies.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        sent,
        [
            "DEPLOYMENT p1",
            "STOP s-web",
            "PATCH s-web",
            "START s-web",
            "POST db",
            "START s-db"
        ],
        "deployments turned on, and a running service changed while stopped"
    );
    assert_eq!(f.bodies[0].1, json!({ "enabled": true }));
    assert!(
        !f.calls.contains(&format!("PATCH {ACCOUNT}/projects/p1")),
        "no key may PATCH a project"
    );
    assert_eq!(
        f.bodies[4].1["ports"],
        json!([{ "number": 8087, "expose_to_internet": false }])
    );
    assert_eq!(f.bodies[4].1["volumes"][0]["size_gb"], 10);
    assert!(
        f.calls
            .contains(&format!("DELETE {ACCOUNT}/services/s-old")),
        "a service the product dropped goes"
    );
    assert!(!f.services.contains_key("s-old"));
}

#[tokio::test]
async fn a_new_application_is_created_and_a_body_research_rejects_is_named() {
    let (url, _) = serve(Fake::default()).await;
    let bad = ServiceBody {
        name: "web".into(),
        image_id: String::new(),
        hardware_configuration_id: "cpu-s".into(),
        volumes: vec![],
        ports: vec![],
        environment_variables: vec![],
    };
    let e = api(&url)
        .put_application("p1", "shop-dev", &[bad], FAST, &quiet)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        e,
        "Constructor Research refused creating service web: body.image_id: Field required"
    );
}

#[tokio::test]
async fn running_is_not_ready_until_the_public_link_answers() {
    let (url, _) = serve(Fake::default()).await;
    let origin = url.split(ACCOUNT).next().unwrap().to_owned();
    let app: Application =
        serde_json::from_value(json!({ "id": "a1", "name": "shop-dev", "services": [
            service("s-web", "web", "running", Some(&format!("{origin}/up"))),
            service("s-api", "api", "running", Some(&format!("{origin}/down"))),
            service("s-db", "db", "running", None),
        ]}))
        .unwrap();
    let pace = Pace {
        ready_for: Duration::from_millis(50),
        ..FAST
    };
    let silent = api(&url).unanswered(&app, pace).await;
    let names: Vec<&str> = silent.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["api"], "a 502 is not an answer, and db has no link");
    assert!(
        api(&url).unanswered(&app, FAST).await.is_empty(),
        "zero skips the check"
    );
}

#[tokio::test]
async fn a_service_that_fails_to_start_says_what_its_log_says() {
    let (url, _) = serve(Fake {
        crashes: true,
        deployment_enabled: true,
        ..Fake::default()
    })
    .await;
    let web = ServiceBody {
        name: "web".into(),
        image_id: "img-1".into(),
        hardware_configuration_id: "cpu-s".into(),
        volumes: vec![],
        ports: vec![],
        environment_variables: vec![],
    };
    let e = api(&url)
        .put_application("p1", "shop-dev", &[web], FAST, &quiet)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        e,
        "service web did not start in Constructor Research; its last log lines:\nlistening on 127.0.0.1:8080"
    );
}

async fn watched(logs: Vec<&'static str>) -> Watched {
    let (url, _) = serve(Fake {
        service_logs: logs,
        ..Fake::default()
    })
    .await;
    let until = tokio::time::Instant::now() + Duration::from_millis(300);
    api(&url)
        .watch_log("s-web", until, Duration::from_millis(20))
        .await
}

#[tokio::test]
async fn a_watched_log_that_replays_the_same_container_is_no_restart() {
    let w = watched(vec![
        "data: 10:00 up\ndata: 10:01 ready\n\n",
        "data: 10:00 up\ndata: 10:01 ready\ndata: 10:02 served /\n\n",
    ])
    .await;
    assert_eq!(w.restarts, 0);
    assert_eq!(w.lines, ["10:00 up", "10:01 ready", "10:02 served /"]);
}

#[tokio::test]
async fn a_new_container_is_a_restart_and_keeps_why_the_old_one_stopped() {
    let w = watched(vec![
        "data: 10:00 up\ndata: 10:01 panic: no config\n\n",
        "data: 10:11 up\n\n",
    ])
    .await;
    assert_eq!(w.restarts, 1);
    assert_eq!(w.before, ["10:00 up", "10:01 panic: no config"]);
    assert_eq!(w.lines, ["10:11 up"]);
}

#[tokio::test]
async fn the_platform_saying_a_container_waits_to_start_is_a_restart() {
    let w = watched(vec![
        "data: Container is waiting to start\ndata: 10:00 up\ndata: 10:01 exit 1\n\
         data: Container is waiting to start\ndata: 10:11 up\n\n",
        // A reconnect replays the current container only.
        "data: Container is waiting to start\ndata: 10:11 up\n\n",
    ])
    .await;
    assert_eq!(w.restarts, 1, "the first wait is the first start");
    assert_eq!(w.before, ["10:00 up", "10:01 exit 1"]);
    assert_eq!(w.lines, ["10:11 up"]);
}

const FAST_RETRY: DavRetry = DavRetry {
    for_: Duration::from_millis(400),
    first: Duration::from_millis(1),
    cap: Duration::from_millis(5),
    start_for: Duration::from_millis(400),
    poll: Duration::from_millis(1),
};

/// A tree of `files` files under `repo/`, and its Dockerfile.
fn tree(files: usize) -> std::path::PathBuf {
    let work = std::env::temp_dir().join(format!("research-api-{}", uuid::Uuid::new_v4().simple()));
    for n in 0..files {
        let dir = work.join(format!("repo/d{}", n % 7));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("f{n}.json")), format!("{{\"n\":{n}}}")).unwrap();
    }
    std::fs::write(work.join("repo/studio-api.dockerfile"), "FROM scratch\n").unwrap();
    work
}

fn api_image() -> [ImageBuild; 1] {
    [ImageBuild {
        key: "api".into(),
        name: "gbx-api".into(),
        dockerfile: "repo/studio-api.dockerfile".into(),
    }]
}

#[tokio::test]
async fn a_desk_call_is_asked_again_while_the_gateway_answers_5xx() {
    // Seen on Research DEV, 2026-11-18: "503 Service Unavailable: no healthy
    // upstream" on the first DELETE after a start, and a 502 on one PUT of
    // thousands on 2026-11-19.
    // A 502 starts the desk's filesystem and asks again, twice at most.
    let (url, fake) = serve(Fake {
        dav_unavailable: 2,
        ..Fake::default()
    })
    .await;
    let research = api(&url).with_dav_retry(FAST_RETRY);
    research.remove_path("d1", "studio-build/b1").await.unwrap();
    research.put_file("d1", "a.txt", b"a").await.unwrap();
    assert_eq!(fake.lock().unwrap().removed, ["studio-build/b1"]);
    assert_eq!(fake.lock().unwrap().files["a.txt"], b"a");

    // For a bounded time only: then the gateway's own words.
    let (url, _) = serve(Fake {
        dav_unavailable: u32::MAX,
        ..Fake::default()
    })
    .await;
    let e = api(&url)
        .with_dav_retry(FAST_RETRY)
        .put_file("d1", "a.txt", b"a")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("502 Bad Gateway: no healthy upstream"),
        "{e:#}"
    );
}

#[tokio::test]
async fn an_upload_of_many_files_goes_through_gateway_hiccups() {
    let (url, seen) = serve(Fake {
        // A desk that just started, and a 502 on the way.
        dav_unavailable: 2,
        ..Fake::default()
    })
    .await;
    let work = tree(60);
    let built = api(&url)
        .with_dav_retry(FAST_RETRY)
        .build_in_desk("p1", &work, "b1", &api_image(), FAST, &quiet, &never)
        .await;
    let _ = std::fs::remove_dir_all(&work);
    built.unwrap();
    let f = seen.lock().unwrap();
    let puts = f
        .calls
        .iter()
        .filter(|c| c.starts_with("PUT ") && c.contains("/studio-build/b1/repo/d"))
        .count();
    assert!(puts >= 60, "every file went up: {puts}");
}

/// What the concurrent builds below said.
static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn say<'a>(m: String) -> BoxFuture<'a, ()> {
    SAID.lock().unwrap().push(m);
    Box::pin(async {})
}

#[tokio::test]
async fn a_second_build_waits_for_the_desk_and_says_so() {
    let (url, seen) = serve(Fake::default()).await;
    let (one, two) = (tree(20), tree(20));
    let (first, second) = (api(&url), api(&url));
    let images = api_image();
    let (a, b) = tokio::join!(
        first.build_in_desk("p1", &one, "b1", &images, FAST, &say, &never),
        second.build_in_desk("p1", &two, "b2", &images, FAST, &say, &never),
    );
    let _ = (std::fs::remove_dir_all(&one), std::fs::remove_dir_all(&two));
    a.unwrap();
    b.unwrap();
    let said = SAID.lock().unwrap();
    assert!(
        said.iter()
            .any(|m| m.starts_with("waiting for build b1") || m.starts_with("waiting for build b2")),
        "{said:?}"
    );
    // Each build had the desk to itself: the images were asked for one build
    // after the other, never interleaved.
    let f = seen.lock().unwrap();
    let order: Vec<&str> = f
        .images
        .values()
        .map(|(_, dockerfile, _)| dockerfile.as_str())
        .collect();
    assert_eq!(order.len(), 2, "{order:?}");
    assert!(
        !f.files.contains_key("studio-build/.studio-desk-lock"),
        "the desk is let go"
    );
}

#[tokio::test]
async fn a_desk_another_build_stopped_is_started_again() {
    // Research DEV, 2026-11-19: a second build waited ten minutes for a desk
    // the first had stopped, whose status was neither running nor not_started.
    let (url, seen) = serve(Fake {
        desk_status: "stopped".into(),
        ..Fake::default()
    })
    .await;
    let work = tree(3);
    let built = api(&url)
        .build_in_desk("p1", &work, "b1", &api_image(), FAST, &quiet, &never)
        .await;
    let _ = std::fs::remove_dir_all(&work);
    built.unwrap();
    let f = seen.lock().unwrap();
    assert!(
        f.calls
            .iter()
            .any(|c| c == &format!("POST {ACCOUNT}/desks/d1/filesystem"))
    );
}

#[test]
fn a_gateway_page_is_said_in_its_own_words_not_only_its_status() {
    let page = "<html><head><title>503</title></head><body><h1>503 Service Temporarily \
                Unavailable</h1><hr><center>nginx</center></body></html>";
    assert_eq!(
        problem(reqwest::StatusCode::SERVICE_UNAVAILABLE, page),
        "503 Service Unavailable: 503 503 Service Temporarily Unavailable nginx"
    );
    assert_eq!(
        problem(reqwest::StatusCode::SERVICE_UNAVAILABLE, "  "),
        "503 Service Unavailable"
    );
}

#[tokio::test]
async fn a_12_mb_file_goes_up_in_three_parts_of_exactly_5_mib_each_but_the_last() {
    // Research's rules for a desk (2026-11), §5.2: 12,582,912 bytes are
    // 5 MiB + 5 MiB + 2 MiB, each part to the same path with its range and
    // the sha256 of its bytes.
    let (url, seen) = serve(Fake::default()).await;
    let content: Vec<u8> = (0..12_582_912u32).map(|i| (i % 251) as u8).collect();
    api(&url)
        .with_dav_retry(FAST_RETRY)
        .put_file("d1", "src/model/weights.bin", &content)
        .await
        .unwrap();
    let f = seen.lock().unwrap();
    let mut parts = f.parts.clone();
    parts.sort();
    let sum = |a: usize, b: usize| {
        use sha2::Digest as _;
        hex::encode(sha2::Sha256::digest(&content[a..b]))
    };
    assert_eq!(
        parts,
        [
            (
                "bytes 0-5242879/12582912".to_owned(),
                sum(0, 5_242_880),
                5_242_880
            ),
            (
                "bytes 10485760-12582911/12582912".to_owned(),
                sum(10_485_760, 12_582_912),
                2_097_152
            ),
            (
                "bytes 5242880-10485759/12582912".to_owned(),
                sum(5_242_880, 10_485_760),
                5_242_880
            ),
        ]
    );
    assert!(parts.iter().all(|(_, _, size)| *size <= MAX_BODY));
    // The old file goes first: parts write into it at their places.
    let delete = f
        .calls
        .iter()
        .position(|c| c == &format!("DELETE {DAV}src/model/weights.bin"));
    let first_put = f
        .calls
        .iter()
        .position(|c| c == &format!("PUT {DAV}src/model/weights.bin"));
    assert!(delete.is_some() && delete < first_put, "{:?}", f.calls);
}

fn bare(name: &str) -> ServiceBody {
    ServiceBody {
        name: name.into(),
        image_id: "img-2".into(),
        hardware_configuration_id: "cpu-s".into(),
        volumes: vec![],
        ports: vec![],
        environment_variables: vec![],
    }
}

fn app_with(services: &[(&str, &str)]) -> Fake {
    let mut fake = Fake {
        deployment_enabled: true,
        ..Fake::default()
    };
    let ids: Vec<String> = services.iter().map(|(id, _)| (*id).to_owned()).collect();
    fake.apps
        .push(json!({ "id": "a1", "name": "shop-dev", "project_id": "p1",
                           "created_at": "2026-10-29T00:00:00Z", "service_ids": ids }));
    for (id, status) in services {
        let name = id.trim_start_matches("s-");
        fake.services
            .insert((*id).into(), service(id, name, status, None));
    }
    fake
}

#[tokio::test]
async fn a_service_that_stays_starting_is_made_again_not_waited_for_past_the_attempt() {
    // studioweb-frontend on Research DEV (2026-11-24): crashing as it
    // starts, it stayed `starting`, and each attempt waited on it until the
    // queue's lease ran out.
    let (url, seen) = serve(Fake {
        stuck: true,
        ..app_with(&[("s-web", "starting")])
    })
    .await;
    let until = tokio::time::Instant::now() + Duration::from_millis(50);
    let started = tokio::time::Instant::now();
    let state = api(&url)
        .put_services_until(
            "p1",
            "shop-dev",
            &[bare("web")],
            FAST,
            until,
            &AppDeploy::default(),
            &quiet,
        )
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "it did not wait"
    );
    assert!(!state.pending);
    assert_eq!(state.services, [("web".to_owned(), "s-web".to_owned())]);
    let f = seen.lock().unwrap();
    assert!(
        f.calls
            .contains(&format!("DELETE {ACCOUNT}/services/s-web")),
        "{:?}",
        f.calls
    );
    let sent: Vec<&str> = f.bodies.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(sent, ["POST web", "START s-web"]);
}

#[tokio::test]
async fn an_attempt_out_of_time_hands_the_services_left_to_the_next() {
    let (url, seen) = serve(app_with(&[("s-web", "stopped"), ("s-db", "stopped")])).await;
    let research = api(&url);
    let past = tokio::time::Instant::now();
    let first = research
        .put_services_until(
            "p1",
            "shop-dev",
            &[bare("web"), bare("db")],
            FAST,
            past,
            &AppDeploy::default(),
            &quiet,
        )
        .await
        .unwrap();
    assert!(first.pending, "nothing begun past the attempt's time");
    assert!(first.services.is_empty());
    // What the run keeps, read back by the next attempt.
    let kept: AppDeploy = serde_json::from_value(serde_json::to_value(&first).unwrap()).unwrap();
    assert_eq!(kept, first);
    let earlier = AppDeploy {
        services: vec![("web".into(), "s-web".into())],
        ..kept
    };
    let far = tokio::time::Instant::now() + Duration::from_secs(60);
    let second = research
        .put_services_until(
            "p1",
            "shop-dev",
            &[bare("web"), bare("db")],
            FAST,
            far,
            &earlier,
            &quiet,
        )
        .await
        .unwrap();
    assert!(!second.pending);
    assert_eq!(second.services.len(), 2);
    let f = seen.lock().unwrap();
    let sent: Vec<&str> = f.bodies.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        sent,
        ["PATCH s-db", "START s-db"],
        "web, put before, is not put again"
    );
}

#[tokio::test]
async fn a_service_that_fails_without_a_log_says_its_state_and_its_neighbours() {
    let (url, _) = serve(Fake {
        crashes: true,
        deployment_enabled: true,
        service_logs: vec![": keep-alive\n\n"],
        ..Fake::default()
    })
    .await;
    let e = api(&url)
        .put_application("p1", "shop-dev", &[bare("web")], FAST, &quiet)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        e.starts_with(
            "service web did not start in Constructor Research, which keeps no log of it; its \
             state: failed"
        ),
        "{e}"
    );
}

#[test]
fn a_services_state_is_its_status_and_what_research_says_beside_it() {
    let s: Service = serde_json::from_value(json!({
        "id": "s1", "name": "api-gateway", "status": "failed", "link": null,
        "image_id": "img", "volumes": [], "status_message": "Error",
        "updated_at": "2026-11-24T10:41:26Z", "restarts": 7
    }))
    .unwrap();
    assert_eq!(
        s.state(),
        "failed (restarts: 7, status_message: Error, updated_at: 2026-11-24T10:41:26Z)"
    );
    let plain: Service =
        serde_json::from_value(json!({ "id": "s2", "name": "ui", "status": "starting" })).unwrap();
    assert_eq!(plain.state(), "starting");
}

#[tokio::test]
async fn a_call_research_never_answers_ends_instead_of_holding_the_run() {
    let app = Router::new().fallback(|| async {
        tokio::time::sleep(Duration::from_secs(30)).await;
        "late"
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let research = ResearchApi::new(
        reqwest::Client::new(),
        &format!("{origin}{ACCOUNT}/"),
        "t".into(),
    )
    .with_call_timeout(Duration::from_millis(200))
    .with_net_retry(NetRetry {
        tries: 0,
        first: Duration::ZERO,
    });
    let started = tokio::time::Instant::now();
    let e = research.service("s1").await.unwrap_err().to_string();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(e.contains("did not answer within"), "{e}");
}

#[tokio::test]
async fn deployments_are_turned_on_by_the_owner_with_researchs_own_route() {
    let (url, seen) = serve(Fake::default()).await;
    api(&url).enable_deployment("p1").await.unwrap();
    let f = seen.lock().unwrap();
    assert!(f.deployment_enabled);
    assert!(
        f.calls
            .contains(&format!("POST {ACCOUNT}/projects/p1/deployment")),
        "{:?}",
        f.calls
    );
    assert_eq!(
        f.bodies,
        [("DEPLOYMENT p1".to_owned(), json!({ "enabled": true }))]
    );
}

#[tokio::test]
async fn deployments_already_on_are_left_alone() {
    let (url, seen) = serve(Fake {
        deployment_enabled: true,
        ..Fake::default()
    })
    .await;
    api(&url).enable_deployment("p1").await.unwrap();
    assert!(seen.lock().unwrap().bodies.is_empty());
}

#[tokio::test]
async fn a_collaborator_is_told_to_ask_the_owner_to_turn_deployments_on() {
    let (url, seen) = serve(Fake {
        owner: false,
        ..Fake::default()
    })
    .await;
    let e = api(&url)
        .enable_deployment("p1")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains(DEPLOYMENT_OWNER_ONLY), "{e}");
    assert!(e.contains("in ML team"), "names the project: {e}");
    assert!(e.contains("You are not owner of project"), "{e}");
    assert!(!seen.lock().unwrap().deployment_enabled);
}

#[tokio::test]
async fn a_tenant_without_the_research_licence_is_told_what_it_needs() {
    let (url, _) = serve(Fake {
        unlicensed: true,
        ..Fake::default()
    })
    .await;
    let e = api(&url).projects().await.unwrap_err().to_string();
    assert!(e.contains("Insufficient permission"), "{e}");
    assert!(e.contains(NEEDS_LICENCE), "{e}");
    assert!(e.contains("Research.API"), "{e}");
}

#[tokio::test]
async fn a_key_the_gateway_refuses_says_the_gateways_words() {
    let (url, _) = serve(Fake {
        unauthorized_body: r#"{"code":401,"message":"Access key expired"}"#,
        ..Fake::default()
    })
    .await;
    let research = ResearchApi::new(reqwest::Client::new(), &url, "rk-stale".into());
    let e = research.projects().await.unwrap_err().to_string();
    assert!(e.starts_with(SIGN_IN_AGAIN), "{e}");
    assert!(e.contains("Access key expired"), "{e}");
}

#[test]
fn refusals_a_person_can_act_on_say_what_to_do() {
    use reqwest::StatusCode as S;
    // The owner's running services limit (HYP-3311), by its code.
    let limit = r#"{"detail":{"msg":"Running services limit reached (3 of 3) for the project owner. Stop a running service or ask an administrator to raise the limit.","error_code":230006,"info":{"limit":3,"running":3}}}"#;
    let said = refusal_text(
        "starting service web",
        S::MISDIRECTED_REQUEST,
        error_code(None, limit),
        limit,
    );
    assert!(said.contains("(3 of 3)"), "{said}");
    assert!(said.ends_with(RUNNING_LIMIT), "{said}");
    // A run duration a trial owner may not pick.
    let trial = r#"{"detail":{"msg":"Invalid parameters","error_code":10001,"info":{"details":"Run duration is not available for a trial project owner"}}}"#;
    let said = refusal_text(
        "making service web",
        S::MISDIRECTED_REQUEST,
        error_code(None, trial),
        trial,
    );
    assert!(said.ends_with(RUN_DURATION), "{said}");
    // The gateway's own 403, `{"code", "message"}`, with a code in a string.
    let gateway = r#"{"code":"403","message":"Forbidden"}"#;
    assert_eq!(error_code(None, gateway), Some(403));
    let said = refusal_text(
        "the projects",
        S::FORBIDDEN,
        error_code(None, gateway),
        gateway,
    );
    assert_eq!(
        said,
        format!("Constructor Research refused the projects: Forbidden; {NEEDS_LICENCE}")
    );
    // Research's header wins over the body.
    assert_eq!(error_code(Some("40005"), limit), Some(40005));
    // Not owner, on any route.
    let not_owner = r#"{"detail":{"msg":"You are not owner of project","error_code":40005}}"#;
    let said = refusal_text(
        "removing the desk",
        S::MISDIRECTED_REQUEST,
        error_code(None, not_owner),
        not_owner,
    );
    assert!(said.ends_with(OWNER_ONLY), "{said}");
    // Anything else stays Research's words alone.
    let other = r#"{"detail":{"msg":"Image not found","error_code":110001}}"#;
    assert_eq!(
        refusal_text(
            "the image",
            S::MISDIRECTED_REQUEST,
            error_code(None, other),
            other
        ),
        "Constructor Research refused the image: Image not found"
    );
}
