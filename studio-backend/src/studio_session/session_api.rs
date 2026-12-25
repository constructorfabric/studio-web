//! The session API listener: what an IDE session's `/studio-api` bridge and
//! its agent reach of Studio (#1330).
//!
//! A session's gate forwards `/studio-api/<gear path>` to
//! `STUDIO_SESSION_GATEWAY_URL` with the person's bearer token, and the agent
//! in the session calls the models there with the same token. Where the
//! installation closes session egress (Helm `backend.sessions.networkPolicy.
//! mode: closed`), that address is this listener: a port of its own on the
//! backend, the only one of the backend's ports a session's network reaches.
//! The api-gateway's port is not, so nothing a session runs can skip the
//! check below by calling the API directly.
//!
//! Where the edition guarantees closed session egress
//! ([`studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE`]), a request goes
//! on to the API only when its method and route are on the allow-list the
//! core and the running kits declare
//! ([`studio_kit_ports::session_api`]); anything else is refused, 403
//! [`SESSION_ROUTE_NOT_ALLOWED`], and noted in the organization's audit
//! (`session_route.refused`: the person, the session, the method and the
//! path, never the body). Elsewhere it forwards every request unchanged.
//!
//! The MCP endpoint is on the list: the agent may call Studio's MCP tools,
//! and which tools a session's agent may call is decided there, not by
//! route. A tool's own calls go from the MCP gear to the API in the backend
//! and do not pass this listener.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Uri, header};
use axum::response::{IntoResponse, Response};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioTimer};
use toolkit::client_hub::ClientHub;
use tracing::{info, warn};
use uuid::Uuid;

use studio_kit_ports::audit::{Audit, AuditEvent, RequestFacts};
pub use studio_kit_ports::session_api::SESSION_ROUTE_NOT_ALLOWED;

use super::rest::StudioSessionError;
use super::service::SessionService;

const GEAR: &str = "studio-session";

/// The audit action a refused request writes.
pub const ROUTE_REFUSED: &str = "session_route.refused";

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: ROUTE_REFUSED,
        gate: crate::audit::Gate::Noted,
        routes: &[],
        detail: &["method"],
        summary: "An IDE session called a Studio route that is not on its allow-list, and was refused.",
    }
}

// The core's own routes a session calls: who the person is and their
// organizations, presence, the task runs the IDE waits on, the MCP
// endpoint, and a window's person's own Git space token (served by the core,
// so declared here though the IDE's backend is what asks it). The kits
// declare theirs in their own crates.
inventory::submit! {
    studio_kit_ports::session_api::SessionApiRoutes {
        kit: None,
        routes: &[
            "GET /studio-user/v1/me",
            "GET /studio-user/v1/me/memberships",
            "GET /studio-user/v1/avatars/{subject}/{digest}",
            "POST /studio-presence/v1/me",
            "DELETE /studio-presence/v1/me",
            "GET /studio-organizations/v1/capabilities",
            "GET /studio-organizations/v1/logo",
            "GET /studio-organizations/v1/organization-requests",
            "GET /account-management/v1/tenants/{tenant_id}",
            "GET /account-management/v1/tenants/{tenant_id}/children",
            "GET /studio-tasks/v1/runs/{run_id}",
            "POST /studio-mcp/v1/messages",
            "GET /studio-mcp/v1/oauth-protected-resource",
            "POST /studio-session/v1/sessions/{session_id}/git-token",
        ],
    }
}

/// The api-gateway's prefix, which session clients address gear paths under.
const PREFIX: &str = "/cf";

/// The longest path an audit event keeps.
const ROUTE_MAX: usize = 256;

/// The listener's state.
pub struct SessionApi {
    upstream: String,
    hub: Arc<ClientHub>,
    service: Arc<SessionService>,
}

impl SessionApi {
    pub fn new(upstream: String, hub: Arc<ClientHub>, service: Arc<SessionService>) -> Arc<Self> {
        Arc::new(Self {
            upstream,
            hub,
            service,
        })
    }
}

/// Bind `bind` and serve the listener in the background.
pub async fn serve(bind: &str, api: Arc<SessionApi>) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    info!(
        bind,
        enforced = enforced(),
        "studio-session: session API listener started"
    );
    let app = Router::new().fallback(handle).with_state(api);
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            warn!("studio-session: the session API listener stopped: {e:#}");
        }
    });
    Ok(())
}

/// Whether this deployment holds sessions to the allow-list.
fn enforced() -> bool {
    studio_kit_ports::composition::guaranteed(studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE)
}

/// Whether a session may call `method` on `path` (as it came, under the
/// gateway's prefix).
fn admitted(method: &str, path: &str) -> bool {
    path.strip_prefix(PREFIX)
        .filter(|rest| rest.starts_with('/'))
        .is_some_and(|rest| studio_kit_ports::session_api::allowed(method, rest))
}

async fn handle(State(api): State<Arc<SessionApi>>, req: Request) -> Response {
    if enforced() && !admitted(req.method().as_str(), req.uri().path()) {
        api.note_refused(req.method().as_str(), req.uri().path(), req.headers())
            .await;
        return StudioSessionError::permission_denied()
            .with_reason(SESSION_ROUTE_NOT_ALLOWED)
            .create()
            .into_response();
    }
    forward(&api.upstream, req).await
}

impl SessionApi {
    /// Note a refused request in the audit, as the person its token proves,
    /// in the organization of the session it names (`X-Studio-Session`, which
    /// the gate sets) when that session is theirs, else their own tenant. A
    /// request without a valid token is logged only: the API would not have
    /// served it either.
    async fn note_refused(&self, method: &str, path: &str, headers: &HeaderMap) {
        let path: String = path.chars().take(ROUTE_MAX).collect();
        let Some(token) = bearer(headers) else {
            warn!(
                method,
                path, "studio-session: refused a session's call without a token"
            );
            return;
        };
        let ctx = match self
            .hub
            .get::<dyn authn_resolver_sdk::AuthNResolverClient>()
        {
            Ok(authn) => match authn.authenticate(&token).await {
                Ok(result) => result.security_context,
                Err(_) => {
                    warn!(
                        method,
                        path, "studio-session: refused a session's call with an invalid token"
                    );
                    return;
                }
            },
            Err(e) => {
                warn!(
                    method,
                    path, "studio-session: refused a session's call; no authn to note it: {e}"
                );
                return;
            }
        };
        let named = headers
            .get(studio_kit_ports::audit::SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| Uuid::parse_str(v.trim()).ok());
        let session = match named {
            Some(id) => self.service.probe(id).await.filter(|s| s.is_for(&ctx)),
            None => None,
        };
        let tenant = session
            .as_ref()
            .map_or_else(|| ctx.subject_tenant_id(), |s| s.tenant_id);
        warn!(
            method,
            path,
            session = ?session.as_ref().map(|s| s.id),
            "studio-session: refused a session's call to a route not on its allow-list"
        );
        let facts = RequestFacts::from_request(headers, Some(format!("{method} {path}")));
        let event = AuditEvent::new(&ctx, tenant, GEAR, ROUTE_REFUSED)
            .with(serde_json::json!({ "method": method }));
        facts
            .scope(Audit::new(Arc::clone(&self.hub)).note(&ctx, event))
            .await;
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then(|| token.to_owned())
}

/// How long a kept-alive connection to the API waits in the pool.
const POOL_IDLE: Duration = Duration::from_secs(30);

fn client() -> &'static Client<HttpConnector, Body> {
    static CLIENT: LazyLock<Client<HttpConnector, Body>> = LazyLock::new(|| {
        Client::builder(TokioExecutor::new())
            .pool_timer(TokioTimer::new())
            .pool_idle_timeout(POOL_IDLE)
            .build_http()
    });
    &CLIENT
}

/// `req` sent on to the API at `upstream`, its answer streamed back.
async fn forward(upstream: &str, req: Request) -> Response {
    let (mut parts, body) = req.into_parts();
    let path_and_query = parts
        .uri
        .path_and_query()
        .map_or("/", |pq| pq.as_str())
        .to_owned();
    let Ok(uri) = format!("http://{upstream}{path_and_query}").parse::<Uri>() else {
        return (axum::http::StatusCode::BAD_REQUEST, "bad request path").into_response();
    };
    parts.uri = uri;
    super::proxy::strip_hop_by_hop(&mut parts.headers);
    if let Ok(host) = HeaderValue::from_str(upstream) {
        parts.headers.insert(header::HOST, host);
    }
    match client().request(Request::from_parts(parts, body)).await {
        Ok(answer) => {
            let (mut parts, body) = answer.into_parts();
            super::proxy::strip_hop_by_hop(&mut parts.headers);
            Response::from_parts(parts, Body::new(body))
        }
        Err(e) => {
            warn!("studio-session: the session API could not reach the API: {e}");
            (
                axum::http::StatusCode::BAD_GATEWAY,
                "Studio API unreachable",
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_path_under_the_gateway_prefix_is_admitted() {
        assert!(admitted("GET", "/cf/studio-user/v1/me"));
        assert!(!admitted("GET", "/studio-user/v1/me"));
        assert!(!admitted("GET", "/cfstudio-user/v1/me"));
        assert!(!admitted("POST", "/cf/studio-user/v1/me"));
        assert!(!admitted("GET", "/cf/studio-user/v1/../v1/me"));
    }

    #[test]
    fn a_bearer_is_read_from_its_header_only() {
        let mut headers = HeaderMap::new();
        assert_eq!(bearer(&headers), None);
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer abc"),
        );
        assert_eq!(bearer(&headers).as_deref(), Some("abc"));
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert_eq!(bearer(&headers), None);
    }
}
