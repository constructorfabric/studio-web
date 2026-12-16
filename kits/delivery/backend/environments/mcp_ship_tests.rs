use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

use super::*;

/// What the fake gateway saw: method, path with query, Authorization, body.
type Seen = Arc<Mutex<Vec<(String, String, String, Value)>>>;

/// The gateway the tools call, faked: each route answers as Studio's does.
async fn handle(
    State(seen): State<Seen>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    seen.lock()
        .unwrap()
        .push((method.to_string(), uri.to_string(), auth, body.clone()));
    let ok = |v: Value| (StatusCode::OK, axum::Json(v)).into_response();
    match (method.as_str(), uri.path()) {
        ("POST", "/cf/studio-environments/v1/builds") => ok(json!({
            "build_id": "studio-7", "run_id": "00000000-0000-0000-0000-000000000001", "namespace": "acme-build"
        })),
        ("GET", "/cf/studio-environments/v1/builds/studio-7") => ok(json!({
            "build_id": "studio-7", "status": "failed", "failure": "cargo build failed",
            "failure_step": "build", "cause": {"code": "BUILD_COMPILE"}, "git_ref": "feature/x",
            "commit": "abc", "images": [{"repository": "r"}], "source_commits": "a=abc"
        })),
        ("GET", "/cf/studio-environments/v1/builds/studio-7/log") => ok(json!({
            "build_id": "studio-7", "environment": "dev", "namespace": "acme-build",
            "steps": [
                {"step": "prepare", "state": "passed", "log": "cloned\nlocked"},
                {"step": "build", "state": "failed", "log": "one\ntwo\nthree\nerror: boom"},
                {"step": "publish", "state": "waiting", "log": ""}
            ]
        })),
        ("GET", "/cf/studio-environments/v1/builds/gone/log") => StatusCode::NOT_FOUND.into_response(),
        ("GET", "/cf/studio-environments/v1/builds/gone") => ok(json!({"build_id": "gone", "status": "passed"})),
        ("POST", "/cf/studio-environments/v1/deployments") => (
            StatusCode::ACCEPTED,
            axum::Json(json!({"id": "d-1", "state": "queued", "environment_name": "dev", "build": "studio-7", "warnings": []})),
        )
            .into_response(),
        ("GET", "/cf/studio-environments/v1/deployments/d-1") => ok(json!({
            "id": "d-1", "state": "succeeded", "environment_name": "dev", "public_url": null
        })),
        ("GET", "/cf/studio-environments/v1/deployments/d-1/status") => ok(json!({
            "deployment": {}, "hosts": ["shop.acme.dev"], "workloads": [{"name": "web", "ready": 1, "desired": 1}], "problems": []
        })),
        ("GET", "/cf/studio-environments/v1/deployments/d-2") => ok(json!({
            "id": "d-2", "state": "awaiting_approval"
        })),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn gateway() -> (Api, Seen) {
    let seen: Seen = Arc::default();
    let app = Router::new().fallback(handle).with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/cf", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let auth = axum::http::HeaderValue::from_static("Bearer caller-token");
    (Api::new(reqwest::Client::new(), &base, Some(auth)), seen)
}

async fn run(api: &Api, name: &str, args: Value) -> Result<Value, ToolError> {
    let all = tools();
    let tool = all.iter().find(|t| t.name == name).unwrap();
    studio_kit_ports::mcp::call(tool, api.clone(), args.as_object().cloned().unwrap()).await
}

#[tokio::test]
async fn a_branch_is_built_as_the_caller_and_answers_its_build_id() {
    let (api, seen) = gateway().await;
    let out = run(
        &api,
        "project_build_start",
        json!({"project_id": "p", "environment_id": "e", "branch": "feature/x"}),
    )
    .await
    .unwrap();
    assert_eq!(out["build_id"], "studio-7");
    assert_eq!(out["ref"], "feature/x");
    let seen = seen.lock().unwrap();
    let (method, uri, auth, body) = &seen[0];
    assert_eq!(
        (method.as_str(), uri.as_str()),
        ("POST", "/cf/studio-environments/v1/builds?project_id=p")
    );
    assert_eq!(
        auth, "Bearer caller-token",
        "the caller's own token goes on"
    );
    assert_eq!(body, &json!({"environment_id": "e", "ref": "feature/x"}));
}

#[tokio::test]
async fn a_build_status_has_the_failed_steps_bounded_tail_and_no_images() {
    let (api, _) = gateway().await;
    let out = run(
        &api,
        "project_build_status",
        json!({"project_id": "p", "build_id": "studio-7", "log_lines": 2}),
    )
    .await
    .unwrap();
    assert_eq!(out["state"], "failed");
    assert_eq!(out["ended"], true);
    assert_eq!(out["failure_step"], "build");
    assert_eq!(out["cause"]["code"], "BUILD_COMPILE");
    assert_eq!(out["log_step"], "build");
    assert_eq!(out["log_tail"], "three\nerror: boom");
    assert_eq!(out["log_truncated"], true);
    assert_eq!(out["steps"].as_array().unwrap().len(), 3);
    assert!(out.get("images").is_none() && out.get("source_commits").is_none());
    // A build whose pod is gone still answers its state.
    let out = run(
        &api,
        "project_build_status",
        json!({"project_id": "p", "build_id": "gone"}),
    )
    .await
    .unwrap();
    assert_eq!(out["state"], "passed");
    assert!(out["log_tail"].is_null());
    assert!(out["log_unavailable"].is_string());
}

#[tokio::test]
async fn a_deploy_sends_a_build_and_nothing_else() {
    let (api, seen) = gateway().await;
    let out = run(
        &api,
        "project_deploy",
        json!({"project_id": "p", "environment_id": "e", "build_id": "studio-7",
            "action": "uninstall", "chart": "oci://x", "images": ["y"]}),
    )
    .await
    .unwrap();
    assert_eq!(out["deployment_id"], "d-1");
    assert_eq!(out["state"], "queued");
    let seen = seen.lock().unwrap();
    let (_, uri, auth, body) = &seen[0];
    assert_eq!(uri, "/cf/studio-environments/v1/deployments?project_id=p");
    assert_eq!(auth, "Bearer caller-token");
    assert_eq!(
        body,
        &json!({"environment_id": "e", "build": "studio-7", "profile": "", "product": ""})
    );
    let schema = (tools()
        .into_iter()
        .find(|t| t.name == "project_deploy")
        .unwrap()
        .input_schema)();
    let mut props: Vec<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    props.sort_unstable();
    assert_eq!(props, ["build_id", "environment_id", "project_id"]);
}

#[tokio::test]
async fn a_deployment_status_answers_its_state_and_url() {
    let (api, seen) = gateway().await;
    let out = run(
        &api,
        "project_deployment_status",
        json!({"project_id": "p", "deployment_id": "d-1"}),
    )
    .await
    .unwrap();
    assert_eq!(out["state"], "succeeded");
    assert_eq!(out["url"], "https://shop.acme.dev");
    assert_eq!(out["workloads"][0]["ready"], 1);
    // One awaiting a decision is not asked of the cluster.
    let out = run(
        &api,
        "project_deployment_status",
        json!({"project_id": "p", "deployment_id": "d-2"}),
    )
    .await
    .unwrap();
    assert_eq!(out["state"], "awaiting_approval");
    assert!(out["url"].is_null());
    let uris: Vec<String> = seen.lock().unwrap().iter().map(|s| s.1.clone()).collect();
    assert!(!uris.iter().any(|u| u.contains("d-2/status")), "{uris:?}");
}

#[test]
fn a_tail_is_bounded_in_lines_and_characters() {
    assert_eq!(tail("a\nb\nc", 2), ("b\nc".to_owned(), true));
    assert_eq!(tail("a\nb", 5), ("a\nb".to_owned(), false));
    let long = "é".repeat(MAX_LOG_CHARS);
    let (t, cut) = tail(&long, 1);
    assert!(cut && t.len() <= MAX_LOG_CHARS && t.chars().all(|c| c == 'é'));
    let args = |v: Value| v.as_object().cloned().unwrap();
    assert_eq!(log_lines_of(&args(json!({}))), DEFAULT_LOG_LINES);
    assert_eq!(
        log_lines_of(&args(json!({"log_lines": 9999}))),
        MAX_LOG_LINES
    );
    // No step wrote: no tail.
    let part = log_part(
        &json!({"steps": [{"step": "prepare", "state": "running", "log": ""}]}),
        10,
    );
    assert!(part["log_step"].is_null());
    // None failed: the last step that wrote.
    let part = log_part(
        &json!({"steps": [
            {"step": "prepare", "state": "passed", "log": "x"},
            {"step": "build", "state": "running", "log": "y"},
            {"step": "publish", "state": "waiting", "log": ""}
        ]}),
        10,
    );
    assert_eq!(part["log_step"], "build");
}

/// Glasshouse (a vendor's code never leaves): Claude Code gets the specs, the
/// findings, the domain model and the ship tools; no tool that answers a file
/// of the repository (the product description, a gear's GDL) is served.
#[test]
fn glasshouse_serves_specs_domain_model_and_shipping_but_no_repository_file() {
    use crate::composition::{from_vendor, with};
    let glasshouse = from_vendor(Some(&json!({ "kits": { "edition": "glasshouse" } }))).unwrap();
    let names: Vec<&str> = with(glasshouse, || {
        crate::mcp::tools().iter().map(|t| t.name).collect()
    });
    for kept in [
        // The Studio domain model (the shell's).
        "domain_model_types",
        "domain_type",
        "domain_model_query",
        // Project model (project-domain-model).
        "project_capabilities",
        "project_requirements",
        "project_domain_model_issues",
        "project_domain_model_readiness",
        "project_domain_model_facts",
        "project_domain_model_build",
        "project_domain_model_build_status",
        "project_domain_model_coverage",
        "project_domain_model_doc_quality",
        "project_domain_model_fact_review",
        "project_domain_model_finding_decide",
        // Specs (project-specs) and the spec graph (spec-graph).
        "spec_check",
        "spec_check_result",
        "review_requests",
        "review_verdict",
        "spec_graph_check",
        "spec_graph_findings",
        "spec_graph_search",
        // Shipping (delivery).
        "project_build_start",
        "project_build_status",
        "project_deploy",
        "project_deployment_status",
        "deploy_targets",
    ] {
        assert!(names.contains(&kept), "{kept} is not served in Glasshouse");
    }
    for gone in [
        "gdl_file",
        "product_description",
        "product_description_revision",
        "product_description_revisions",
        "product_description_outline",
        "project_findings",
        "project_plan",
    ] {
        assert!(!names.contains(&gone), "{gone} is served in Glasshouse");
    }
}
