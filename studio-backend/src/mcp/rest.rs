//! The MCP endpoint and the metadata an agent signs in with.
//!
//! `POST /studio-mcp/v1/messages`: MCP's Streamable HTTP endpoint.
//! `GET /studio-mcp/v1/oauth-protected-resource`: what that endpoint is and
//! where to sign in for it (RFC 9728), as MCP's authorization asks.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, Router};
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};

use super::McpState;
use super::answer_audit;
use super::protocol;
use super::safe_answers::Mode;
use super::sdk::Api;

/// One JSON-RPC 2.0 answer, as MCP defines it. A batch is answered with a list
/// of these. `result` and `error` are the method's own shapes (the MCP schema),
/// so they are not restated here.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct JsonRpcResponseDto {
    /// Always `2.0`.
    pub jsonrpc: String,
    /// The id of the request this answers: a string or a number.
    #[schema(value_type = Object)]
    pub id: serde_json::Value,
    /// What the method answered, when it succeeded.
    #[schema(value_type = Option<Object>)]
    pub result: Option<serde_json::Value>,
    /// `{code, message}`, when it did not.
    #[schema(value_type = Option<Object>)]
    pub error: Option<serde_json::Value>,
}

/// OAuth 2.0 Protected Resource Metadata (RFC 9728) for the MCP endpoint.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProtectedResourceDto {
    /// The MCP endpoint, as reached from outside.
    pub resource: String,
    /// The issuer to sign in at: Studio's Keycloak realm. Absent when this
    /// deployment names none; a token is then given by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_servers: Option<Vec<String>>,
    /// Always `header`: the token goes in `Authorization: Bearer`.
    pub bearer_methods_supported: Vec<String>,
    pub scopes_supported: Vec<String>,
    pub resource_name: String,
}

/// A spec check carries whole documents.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

const MESSAGES: &str = "/studio-mcp/v1/messages";
const METADATA: &str = "/studio-mcp/v1/oauth-protected-resource";

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    state: Arc<McpState>,
) -> Router {
    // `.anonymous().exposed()`: the gateway's 401 carries no challenge, and
    // without one an agent cannot find where to sign in. `send_message`
    // authenticates every request itself, through the same resolver.
    let router = OperationBuilder::post("/studio-mcp/v1/messages")
        .operation_id("studio_mcp.send_message")
        .summary("Send an MCP message: the handshake, the tool list or a tool call")
        .description(
            "MCP's Streamable HTTP endpoint (protocol 2025-06-18, also 2025-03-26 and \
             2024-11-05), for an agent such as Claude Code or Codex rather than for the \
             portal. The body is one JSON-RPC 2.0 message, or a batch of them; the answer is \
             one JSON body, never a stream, and a body of notifications only is answered \
             202 with nothing. Methods: `initialize`, `ping`, `tools/list`, `tools/call`. \
             Takes the caller's Studio bearer token; without a valid one it answers 401 with \
             `WWW-Authenticate: Bearer resource_metadata=...`, which is how an agent finds \
             where to sign in. A tool calls Studio's REST API with that token, so it may do \
             exactly what the caller may do in the portal. Usage: docs/mcp.md.",
        )
        .tag("StudioMcp")
        .anonymous()
        .exposed()
        .handler(send_message)
        .json_response_with_schema::<JsonRpcResponseDto>(
            openapi,
            StatusCode::OK,
            "The JSON-RPC answer",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-mcp/v1/oauth-protected-resource")
        .operation_id("studio_mcp.get_protected_resource")
        .summary("Where an agent signs in for the MCP endpoint (RFC 9728)")
        .description(
            "OAuth 2.0 Protected Resource Metadata for `POST /studio-mcp/v1/messages`: \
             the endpoint as reached from outside and the issuer to sign in at, Studio's \
             Keycloak realm. An MCP client reads it from the `resource_metadata` of the \
             endpoint's 401 challenge, then discovers the issuer and signs its person in. \
             Public: it says nothing a sign-in page does not.",
        )
        .tag("StudioMcp")
        .anonymous()
        .exposed()
        .handler(protected_resource)
        .json_response_with_schema::<ProtectedResourceDto>(openapi, StatusCode::OK, "The metadata")
        .error_500(openapi)
        .register(router, openapi);

    router
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(Extension(state))
}

async fn send_message(
    Extension(state): Extension<Arc<McpState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let base = public_base(&state, &headers);
    let Some(auth) = headers.get(header::AUTHORIZATION).cloned() else {
        return challenge(&base, None);
    };
    let Some(token) = bearer(&auth) else {
        return challenge(
            &base,
            Some("send the token as Authorization: Bearer <token>"),
        );
    };
    let ctx = match state.authn.authenticate(&token).await {
        Ok(result) => result.security_context,
        Err(error) => {
            tracing::debug!(%error, "studio-mcp: token refused");
            return challenge(&base, Some("the token is not valid; sign in again"));
        }
    };
    // The tools carry the same header on, so every request they make is
    // checked again as the caller, by the route it reaches; each says it
    // comes through MCP, and from which tool, for the audit (ADR-0092 D10).
    let api = Api::new(state.client.clone(), &state.api_url, Some(auth))
        .acting_for(ctx.subject_id().to_string(), Arc::clone(&state.limits))
        .via(studio_kit_ports::audit::Channel::Mcp);
    // A session's agent, through the IDE's relay: only its policy's tools (#1303).
    let session = super::session_agent::SessionAgent::of(&headers, &state.hub, &ctx).await;
    let gate = KitGate {
        state: Arc::clone(&state),
        ctx,
        session,
    };
    match protocol::handle_body(&body, &state.tools, &api, &gate).await {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// The kits' gate for this caller: a tool a kit claims answers
/// `KIT_NOT_INSTALLED` where that kit does not apply to the project or
/// organization its arguments name (studio-kits' one shared check). A tool
/// that is not a read, called with an archived project's `project_id`,
/// answers `PROJECT_ARCHIVED` (`organizations::archive`) -- also for a tool
/// that writes account-management directly, which no gear's router sees.
struct KitGate {
    state: Arc<McpState>,
    ctx: toolkit_security::SecurityContext,
    session: Option<super::session_agent::SessionAgent>,
}

/// The tools an archived project still takes: restoring it.
const TAKEN_WHEN_ARCHIVED: [&str; 1] = ["project_archive_set"];

#[async_trait::async_trait]
impl protocol::Gate for KitGate {
    async fn refuse(
        &self,
        tool: &str,
        args: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<String> {
        if let Some(session) = &self.session
            && let Some(found) = self.state.tools.iter().find(|t| t.name == tool)
            && let Some(why) = session.refuse(found).await
        {
            return Some(why);
        }
        if let Some(why) = self.archived(tool, args).await {
            return Some(why);
        }
        crate::kit_registry::port::tool_refusal(&self.state.hub, &self.ctx, tool, args)
            .await
            .map(|refusal| refusal.tool_text())
    }

    /// In glasshouse, what leaves is a safe answer: code, diffs and secrets
    /// taken out, and a note saying so (`safe_answers.rs`). Under `count` the
    /// answer leaves as it is. Either way the answer's event is kept in the
    /// audit before it leaves, and where the audit is guaranteed an answer
    /// whose event is not kept is not given (`answer_audit.rs`). For a tool
    /// that reads only the project it names ([`INDEXED_TOOLS`]), where that
    /// project's protected code can be read (the delivery kit's index,
    /// `ProjectVendorLines`), only the vendor's lines are taken out of a
    /// diff of a code file the index covers (not a brand-new file), so the
    /// company's own code may leave, unless a diff in the answer touches the
    /// vendor's code; else, and for new files, documents, configuration and
    /// text outside a diff, every code line is.
    async fn answer(
        &self,
        tool: &str,
        args: &serde_json::Map<String, serde_json::Value>,
        answer: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let Some(mode) = self.safe_answers() else {
            return Ok(answer);
        };
        // In the organization of the session whose agent calls, else the
        // caller's own tenant.
        let tenant = self
            .session
            .as_ref()
            .and_then(super::session_agent::SessionAgent::tenant)
            .unwrap_or_else(|| self.ctx.subject_tenant_id());
        // A session's own agent, through the IDE's relay, else an outside client.
        let channel = if self.session.is_some() {
            studio_kit_ports::audit::Channel::Agent
        } else {
            studio_kit_ports::audit::Channel::Mcp
        };
        let index = self.vendor_lines(tool, args).await;
        let audit = crate::audit::Audit::new(std::sync::Arc::clone(&self.state.hub));
        answer_audit::checked(
            &audit,
            &self.ctx,
            tenant,
            channel,
            mode,
            tool,
            args,
            index.as_deref(),
            answer,
        )
        .await
    }
}

/// The tools whose answer is read against the named project's protected
/// code: those that read only that project's own sources (a pull request of
/// one of them, resolved within the project), so the project's index covers
/// everything they can return. A tool that reads further (`gdl_file` also
/// reads the gear repositories a product reads) keeps the rule that takes out
/// every code line: naming a project must not decide which index another
/// repository's code is held to.
const INDEXED_TOOLS: &[&str] = &["pull_request_diff", "pull_request_get", "pull_request_list"];

impl KitGate {
    /// The protected code of the project the call names (`project_id`), as
    /// the caller may read it, for a tool in [`INDEXED_TOOLS`]; `None` for
    /// any other tool, without a project, without the kit that reads it, or
    /// where it cannot be read, and the check then takes out every code line
    /// (fails closed).
    async fn vendor_lines(
        &self,
        tool: &str,
        args: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<std::sync::Arc<dyn studio_kit_ports::session::VendorLines>> {
        if !INDEXED_TOOLS.contains(&tool) {
            return None;
        }
        let project = args
            .get("project_id")
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())?;
        let port = self
            .state
            .hub
            .get::<dyn studio_kit_ports::session::ProjectVendorLines>()
            .ok()?;
        port.vendor_lines(&self.ctx, project).await
    }

    /// Safe answers' mode when this deployment runs the glasshouse edition
    /// and the check is on.
    fn safe_answers(&self) -> Option<Mode> {
        (crate::composition::edition() == crate::composition::EDITION_GLASSHOUSE
            && self.state.safe_answers != Mode::Off)
            .then_some(self.state.safe_answers)
    }

    async fn archived(
        &self,
        tool: &str,
        args: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<String> {
        use crate::organizations::sdk::archive::{ProjectArchive, tool_text};
        if TAKEN_WHEN_ARCHIVED.contains(&tool) {
            return None;
        }
        let writes = self
            .state
            .tools
            .iter()
            .find(|t| t.name == tool)
            .is_some_and(|t| t.effect != super::sdk::Effect::Read);
        if !writes {
            return None;
        }
        let project = args
            .get("project_id")
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())?;
        let reader = self.state.hub.get::<dyn ProjectArchive>().ok()?;
        reader.archived(project).await.then(|| tool_text(project))
    }
}

/// The token of an `Authorization: Bearer` header.
fn bearer(auth: &HeaderValue) -> Option<String> {
    let value = auth.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then(|| token.to_owned())
}

async fn protected_resource(
    Extension(state): Extension<Arc<McpState>>,
    headers: HeaderMap,
) -> Json<ProtectedResourceDto> {
    Json(metadata(
        &public_base(&state, &headers),
        &state.authorization_server,
    ))
}

fn metadata(base: &str, issuer: &str) -> ProtectedResourceDto {
    ProtectedResourceDto {
        resource: format!("{base}{MESSAGES}"),
        // Absent rather than empty: RFC 9728 makes it optional, and an empty
        // list could read as "no server will do".
        authorization_servers: (!issuer.is_empty()).then(|| vec![issuer.to_owned()]),
        bearer_methods_supported: vec!["header".to_owned()],
        scopes_supported: vec![
            "openid".to_owned(),
            "profile".to_owned(),
            "email".to_owned(),
        ],
        resource_name: "Constructor Studio".to_owned(),
    }
}

/// 401 with the challenge MCP clients follow to the metadata.
fn challenge(base: &str, error: Option<&str>) -> Response {
    let mut value = format!("Bearer resource_metadata=\"{base}{METADATA}\"");
    if let Some(why) = error {
        value.push_str(&format!(
            ", error=\"invalid_token\", error_description=\"{why}\""
        ));
    }
    let mut response = Response::new(Body::from(
        "Sign in to Constructor Studio: this endpoint takes your Studio token. See docs/mcp.md.\n",
    ));
    *response.status_mut() = StatusCode::UNAUTHORIZED;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    if let Ok(v) = HeaderValue::from_str(&value) {
        response.headers_mut().insert(header::WWW_AUTHENTICATE, v);
    }
    response
}

/// `https://host/cf`: the configured public URL, or the one the request came
/// in on (the ingress's forwarded scheme and host, with the gateway's prefix).
fn public_base(state: &McpState, headers: &HeaderMap) -> String {
    if !state.public_url.is_empty() {
        return state.public_url.clone();
    }
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    let host = header("x-forwarded-host")
        .or_else(|| header("host"))
        .unwrap_or("localhost");
    let scheme = header("x-forwarded-proto").unwrap_or("http");
    format!("{scheme}://{host}{}", prefix(&state.api_url))
}

/// The gateway's prefix, as the path of `api_url` (`/cf`).
fn prefix(api_url: &str) -> &str {
    let after_scheme = api_url.split_once("://").map_or(api_url, |(_, rest)| rest);
    after_scheme
        .find('/')
        .map_or("", |at| &after_scheme[at..])
        .trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prefix_is_the_path_of_the_api_url() {
        assert_eq!(prefix("http://127.0.0.1:8090/cf"), "/cf");
        assert_eq!(prefix("http://127.0.0.1:8090/cf/"), "/cf");
        assert_eq!(prefix("http://127.0.0.1:8090"), "");
    }

    #[test]
    fn only_a_bearer_token_is_taken() {
        let h = |v: &str| HeaderValue::from_str(v).unwrap();
        assert_eq!(bearer(&h("Bearer abc")).as_deref(), Some("abc"));
        assert_eq!(bearer(&h("bearer  abc ")).as_deref(), Some("abc"));
        assert_eq!(bearer(&h("Basic abc")), None);
        assert_eq!(bearer(&h("Bearer ")), None);
    }

    #[test]
    fn the_metadata_names_the_endpoint_and_the_issuer_when_there_is_one() {
        let doc = metadata(
            "https://studio-dev.cfabric.org/cf",
            "https://studio-dev.cfabric.org/auth/realms/studio",
        );
        assert_eq!(
            doc.resource,
            "https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages"
        );
        assert_eq!(
            doc.authorization_servers,
            Some(vec![
                "https://studio-dev.cfabric.org/auth/realms/studio".to_owned()
            ])
        );
        assert_eq!(metadata("http://x/cf", "").authorization_servers, None);
    }

    #[test]
    fn the_challenge_points_at_the_metadata() {
        let r = challenge("https://h/cf", None);
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            r.headers()[header::WWW_AUTHENTICATE],
            "Bearer resource_metadata=\"https://h/cf/studio-mcp/v1/oauth-protected-resource\""
        );
        let bad = challenge("https://h/cf", Some("expired"));
        assert!(
            bad.headers()[header::WWW_AUTHENTICATE]
                .to_str()
                .unwrap()
                .contains("error=\"invalid_token\"")
        );
    }
}
