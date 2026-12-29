//! A session agent's calls of Studio's MCP tools (#1303).
//!
//! Inside the Glasshouse boundary the session's agent reaches Studio's MCP
//! server only through the IDE's relay, which holds the person's bearer and
//! says what it forwards: `x-studio-channel: agent` and the workspace whose
//! session it is (`x-studio-workspace`). Such a call may use only the tools
//! the session's policy lists in `tools` (`mcp:<glob>`, `mcp:@read`,
//! `studio_kit_ports::ide_boundary::mcp_tool_allowed`): any other answers
//! `TOOL_NOT_ALLOWED`, and every call, allowed or refused, is noted in the
//! organization's audit.
//!
//! What this can and cannot tell: the agent has no Studio token of its own,
//! so the relay is its only way here, and the relay always says it. A person
//! calling with their own token and without those headers is not a session
//! agent and is not limited here; the headers are a label, never proof
//! (ADR-0094 D8). The guard and the relay in the session hold the same list.

use std::sync::Arc;

use axum::http::HeaderMap;
use serde_json::json;
use studio_kit_ports::ide_boundary::{TOOL_NOT_ALLOWED, TOOLS, mcp_tool_allowed};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::sdk::{Effect, Tool};
use crate::audit::{Audit, AuditAction, AuditEvent, Gate};

const GEAR: &str = "studio-mcp";

/// The header the IDE's relay names the session's workspace with.
pub const WORKSPACE_HEADER: &str = "x-studio-workspace";

/// A session agent called one of Studio's MCP tools its policy lists.
const SESSION_AGENT_CALL: &str = "mcp.session_agent_call";
/// A session agent's call of a tool its policy does not list was refused.
const SESSION_AGENT_REFUSED: &str = "mcp.session_agent_refused";

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: SESSION_AGENT_CALL,
        gate: Gate::Noted,
        routes: &["POST /studio-mcp/v1/messages"],
        detail: &["tool", "reads", "workspace_id"],
        summary: "A session's agent called one of Studio's MCP tools its boundary policy lists.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: SESSION_AGENT_REFUSED,
        gate: Gate::Noted,
        routes: &["POST /studio-mcp/v1/messages"],
        detail: &["tool", "reads", "workspace_id", "code"],
        summary: "A session's agent called one of Studio's MCP tools its boundary policy does \
                  not list, and was refused.",
    }
}

/// The session agent a request comes from, and what its policy lets it call.
pub struct SessionAgent {
    hub: Arc<ClientHub>,
    ctx: SecurityContext,
    workspace: Option<Uuid>,
    /// The organization the workspace hangs under; `None` when the caller
    /// is not shown to reach it, and every call is refused.
    tenant: Option<Uuid>,
    /// The policy's `tools`; `None` when no list limits them.
    tools: Option<Vec<String>>,
}

impl SessionAgent {
    /// The session agent `headers` say the request comes from, or `None`
    /// for any other caller.
    pub async fn of(
        headers: &HeaderMap,
        hub: &Arc<ClientHub>,
        ctx: &SecurityContext,
    ) -> Option<Self> {
        let channel = headers
            .get(studio_kit_ports::audit::CHANNEL_HEADER)
            .and_then(|v| v.to_str().ok())?;
        if !channel.trim().eq_ignore_ascii_case("agent") {
            return None;
        }
        let workspace = headers
            .get(WORKSPACE_HEADER)
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| Uuid::parse_str(raw.trim()).ok());
        let mut agent = Self {
            hub: Arc::clone(hub),
            ctx: ctx.clone(),
            workspace,
            tenant: None,
            tools: Some(Vec::new()),
        };
        // No workspace, or one the caller does not reach: nothing is allowed.
        let Some(workspace) = workspace else {
            return Some(agent);
        };
        let Ok(at) = studio_kit_ports::reach::reach_organization_of(hub, ctx, workspace).await
        else {
            return Some(agent);
        };
        agent.tenant = Some(at.tenant());
        let guaranteed =
            crate::composition::guaranteed(studio_kit_ports::composition::IDE_BOUNDARY);
        agent.tools = studio_kit_ports::ide_boundary::organization_allow_list(
            hub, ctx, workspace, TOOLS, guaranteed,
        )
        .await;
        Some(agent)
    }

    /// The organization the session's workspace hangs under, when the caller
    /// is shown to reach it.
    pub fn tenant(&self) -> Option<Uuid> {
        self.tenant
    }

    /// Why `tool` is refused to this session agent, as the text it reads;
    /// `None` when it may call it. Either way the call is noted.
    pub async fn refuse(&self, tool: &Tool) -> Option<String> {
        let reads = tool.effect == Effect::Read;
        let allowed = self.tenant.is_some()
            && self
                .tools
                .as_deref()
                .is_none_or(|list| mcp_tool_allowed(list, tool.name, reads));
        let detail = json!({
            "tool": tool.name,
            "reads": reads,
            "workspace_id": self.workspace,
        });
        let action = if allowed {
            SESSION_AGENT_CALL
        } else {
            SESSION_AGENT_REFUSED
        };
        // Noted in the organization; a caller shown to reach none is noted in
        // its own tenant.
        let tenant = self.tenant.unwrap_or_else(|| self.ctx.subject_tenant_id());
        let mut detail = detail;
        if !allowed {
            detail["code"] = json!(TOOL_NOT_ALLOWED);
        }
        let event = AuditEvent::new(&self.ctx, tenant, GEAR, action)
            .on(tool.name)
            .with(detail);
        Audit::new(Arc::clone(&self.hub))
            .note(&self.ctx, event)
            .await;
        if allowed {
            return None;
        }
        tracing::info!(
            tool = tool.name,
            "studio-mcp: a session agent's call refused, not on its policy's tools"
        );
        Some(format!(
            "{TOOL_NOT_ALLOWED}: `{}` is not one of the Studio tools this workspace's boundary \
             policy lets its agent call. Tell the person what you wanted to do; an \
             administrator of the organization decides the list.",
            tool.name
        ))
    }
}
