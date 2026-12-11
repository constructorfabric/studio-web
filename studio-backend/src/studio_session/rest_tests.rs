//! The Construct Browser check (`device.rs`) where it bites: the launch and
//! the IDE proxy.

use std::sync::Arc;

use async_trait::async_trait;
use axum::Extension;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::super::config::StudioSessionConfig;
use super::super::driver::{
    AdoptedSession, LaunchSpec, LaunchedSession, SessionAddress, SessionDriver,
};
use super::super::service::SessionService;
use super::{CreateSessionRequest, Json, Sessions, create_session};

const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                      (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const CONSTRUCT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                         (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Construct/0.4.2";

/// A runtime with no sessions in it and nothing it may launch: a request the
/// check lets through finds no session (404), one it refuses never gets here.
struct EmptyRuntime;

#[async_trait]
impl SessionDriver for EmptyRuntime {
    async fn image_present(&self) -> bool {
        true
    }
    async fn refresh_image(&self) -> anyhow::Result<()> {
        Ok(())
    }
    async fn launch(&self, _spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
        unimplemented!("a refused launch never reaches the runtime")
    }
    async fn is_running(&self, _handle: &str) -> bool {
        false
    }
    async fn is_reachable(&self, _address: &SessionAddress) -> bool {
        false
    }
    async fn destroy(&self, _handle: &str) -> anyhow::Result<()> {
        Ok(())
    }
    async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
        Ok(Vec::new())
    }
}

fn sessions(require_construct_browser: bool) -> Sessions {
    let cfg = StudioSessionConfig {
        require_construct_browser,
        registry_ttl_secs: 0,
        ..StudioSessionConfig::default()
    };
    Sessions {
        service: Some(SessionService::new(cfg, Arc::new(EmptyRuntime))),
        hub: Arc::new(ClientHub::new()),
    }
}

fn ide_request(user_agent: &str) -> Request {
    Request::builder()
        .uri("/studio-session/v1/ide/x/")
        .header(header::USER_AGENT, user_agent)
        .body(Body::empty())
        .expect("request")
}

async fn reason_of(response: axum::response::Response) -> String {
    let body = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("body");
    String::from_utf8_lossy(&body).into_owned()
}

#[tokio::test]
async fn the_refusal_is_a_403_that_names_the_device() {
    let response = super::device_not_trusted().into_response();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(reason_of(response).await.contains("DEVICE_NOT_TRUSTED"));
}

#[tokio::test]
async fn a_session_link_opened_in_chrome_is_refused_when_the_check_is_on() {
    let response = super::super::proxy::ide_proxy_root(
        Extension(sessions(true)),
        Path(Uuid::new_v4()),
        ide_request(CHROME),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(reason_of(response).await.contains("DEVICE_NOT_TRUSTED"));

    // Every asset and the WebSocket path under the root, too.
    let response = super::super::proxy::ide_proxy_rest(
        Extension(sessions(true)),
        Path((Uuid::new_v4(), "bundle.js".to_owned())),
        ide_request(CHROME),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn construct_browser_passes_the_proxy_check() {
    // Past the check, to the lookup: this runtime has no such session.
    let response = super::super::proxy::ide_proxy_root(
        Extension(sessions(true)),
        Path(Uuid::new_v4()),
        ide_request(CONSTRUCT),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn with_the_check_off_any_browser_passes_the_proxy() {
    let response = super::super::proxy::ide_proxy_root(
        Extension(sessions(false)),
        Path(Uuid::new_v4()),
        ide_request(CHROME),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_launch_from_chrome_is_refused_when_the_check_is_on() {
    let ctx = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xC0))
        .subject_type("user")
        .subject_tenant_id(Uuid::from_u128(0x11))
        .build()
        .expect("security context");
    let request: CreateSessionRequest =
        serde_json::from_value(serde_json::json!({ "workspace_id": Uuid::new_v4() }))
            .expect("request");
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::USER_AGENT,
        axum::http::HeaderValue::from_static(CHROME),
    );

    let refused = match create_session(
        Extension(ctx),
        Extension(sessions(true)),
        headers,
        Json(request),
    )
    .await
    {
        Ok(_) => panic!("a launch from Chrome must be refused"),
        Err(e) => e.into_response(),
    };
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(reason_of(refused).await.contains("DEVICE_NOT_TRUSTED"));
}
