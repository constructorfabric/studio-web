//! REST surface of the studio-theia gear.
//!
//! Two families:
//!   * the **portal API** (`/studio-theia/v1/workspaces/{workspace_id}/…`) —
//!     authenticated studio-backend endpoints that drive the IDE through
//!     [`TheiaControlClientV1`], tenant-scoped by the caller's `SecurityContext`;
//!   * the **event ingress** (`/studio-theia/v1/events`) — the Theia→studio
//!     endpoint the container POSTs forwarded `StudioRuntimeClient` events to;
//!   * the **desktop session** routes
//!     (`/studio-theia/v1/desktop-sessions/{id}/…`, ADR-0027 phases 4 and 5) —
//!     a desktop posts the same events under the member's own token, and the
//!     portal sends it commands, which go out over `studio-events`.
//!
//! `client`/`service = None` (gear disabled) makes both answer 503 with a clear
//! reason instead of a 404.

use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::http::HeaderMap;
use axum::{Extension, Router};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use secrecy::ExposeSecret;

use crate::commands;
use crate::sdk::{
    AgentAnswerFiltered, AgentAsk, AgentRun, AgentRunQuery, EnqueueOperation,
    EnqueueOperationResult, OpenDocument, OpenDocumentResult, OpenInEditor, OpenInEditorResult,
    OperationDeltas, OperationSnapshot, RepositoryDescriptor, RuntimeStatus, SessionInfo,
    SessionTarget, TheiaControlClientV1,
};
use crate::service::TheiaService;
use crate::sink::TheiaForwardedEvent;
use studio_kit_ports::ide::SessionIdentity;

/// Errors about a desktop session the bridge reaches (ADR-0027 phases 4 and 5).
#[resource_error(gts_id!("cf.studio.theia.desktop_session.v1~"))]
pub struct DesktopSessionError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// Portal control client for the REST layer. `None` = the bridge is disabled
/// (`studio-theia.enabled = false`): endpoints stay mounted and answer 503.
#[derive(Clone)]
pub struct Portal(pub Option<Arc<dyn TheiaControlClientV1>>);

impl Portal {
    fn client(&self) -> ApiResult<Arc<dyn TheiaControlClientV1>> {
        self.0.clone().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail("the Theia bridge is disabled (studio-theia.enabled = false)")
                .create()
        })
    }
}

/// `?after_sequence=N` cursor for the operation-delta backfill.
#[derive(Debug, serde::Deserialize)]
struct DeltaQuery {
    #[serde(default)]
    after_sequence: i64,
}

/* ── Portal handlers (studio → Theia) ── */

async fn get_status(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<RuntimeStatus>> {
    let client = portal.client()?;
    let out = client
        .get_runtime_status(&ctx, &SessionTarget { workspace_id })
        .await?;
    Ok(Json(out))
}

async fn get_session_info(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<SessionInfo>> {
    let client = portal.client()?;
    let out = client
        .get_session_info(&ctx, &SessionTarget { workspace_id })
        .await?;
    Ok(Json(out))
}

async fn get_repositories(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<Vec<RepositoryDescriptor>>> {
    let client = portal.client()?;
    let out = client
        .get_repositories(&ctx, &SessionTarget { workspace_id })
        .await?;
    Ok(Json(out))
}

async fn enqueue_operation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path(workspace_id): Path<Uuid>,
    Json(body): Json<EnqueueOperation>,
) -> ApiResult<Json<EnqueueOperationResult>> {
    let client = portal.client()?;
    let out = client
        .enqueue_operation(&ctx, &SessionTarget { workspace_id }, &body)
        .await?;
    Ok(Json(out))
}

async fn get_operation_deltas(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<DeltaQuery>,
) -> ApiResult<Json<OperationDeltas>> {
    let client = portal.client()?;
    let out = client
        .get_operation_deltas(&ctx, &SessionTarget { workspace_id }, query.after_sequence)
        .await?;
    Ok(Json(out))
}

async fn retry_operation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path((workspace_id, operation_id)): Path<(Uuid, String)>,
) -> ApiResult<Json<OperationSnapshot>> {
    let client = portal.client()?;
    let out = client
        .retry_operation(&ctx, &SessionTarget { workspace_id }, &operation_id)
        .await?;
    Ok(Json(out))
}

async fn open_in_editor(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path(workspace_id): Path<Uuid>,
    Json(body): Json<OpenInEditor>,
) -> ApiResult<Json<OpenInEditorResult>> {
    let client = portal.client()?;
    let out = client
        .open_in_editor(&ctx, &SessionTarget { workspace_id }, &body)
        .await?;
    Ok(Json(out))
}

/// Open a portal document in the running IDE (ADR-0080 §4): the control
/// channel's half of what the frame's `openDocument` does, for an IDE the
/// portal does not reach through its frame.
async fn open_document(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Path(workspace_id): Path<Uuid>,
    Json(body): Json<OpenDocumentRequest>,
) -> ApiResult<Json<OpenDocumentDto>> {
    let client = portal.client()?;
    let request = OpenDocument {
        workspace_id: body.workspace_id,
        document_id: body.document_id,
        title: body.title,
        content: body.content,
    };
    let out: OpenDocumentResult = client
        .open_document(&ctx, &SessionTarget { workspace_id }, &request)
        .await?;
    Ok(Json(OpenDocumentDto { opened: out.opened }))
}

/// A portal document to open in the running IDE.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct OpenDocumentRequest {
    /// The workspace tenant that stores the document (a project shows its
    /// parent workspace's documents, so not always the path's).
    pub workspace_id: String,
    pub document_id: String,
    /// The tab's title.
    #[serde(default)]
    pub title: Option<String>,
    /// The markdown, for an IDE that cannot read the document itself: it
    /// shows it read-only.
    #[serde(default)]
    pub content: Option<String>,
}

/// Whether the IDE opened it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OpenDocumentDto {
    pub opened: bool,
}

/* ── The session's coding agent, for a caller outside the IDE (ADR-0082) ── */

/// Errors about a question for the session's coding agent.
#[resource_error(gts_id!("cf.studio.theia.agent_run.v1~"))]
pub struct AgentRunError;

/// `?project_id=`: the project whose live IDE session runs the agent.
#[derive(Debug, serde::Deserialize)]
struct ProjectQuery {
    project_id: Uuid,
}

/// Who may ask a session's agent, and where what was asked is recorded
/// (ADR-0082).
#[derive(Clone)]
pub struct AgentGuard {
    /// studio-user's answer to "may this person use a privilege". Absent,
    /// nobody can be shown to hold one, and asking is refused.
    pub authority: Option<Arc<dyn studio_kit_ports::org::OrgAuthority>>,
    pub audit: Option<studio_kit_ports::audit::Audit>,
    /// Where the core's check is (`reach::TenantReach`): the project a
    /// question is noted in is the one it proves the caller reaches.
    pub hub: Arc<toolkit::client_hub::ClientHub>,
    /// The runs whose filtered answer is already noted: a caller polls a run,
    /// and its answer is noted once.
    pub answered: Arc<AnsweredRuns>,
}

/// The last runs whose answer was noted, so a poll does not note it again.
#[derive(Default)]
pub struct AnsweredRuns(std::sync::Mutex<std::collections::VecDeque<String>>);

impl AnsweredRuns {
    const KEPT: usize = 1024;

    /// `true` the first time `run_id` is seen.
    pub fn first(&self, run_id: &str) -> bool {
        let mut runs = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if runs.iter().any(|r| r == run_id) {
            return false;
        }
        if runs.len() >= Self::KEPT {
            runs.pop_front();
        }
        runs.push_back(run_id.to_owned());
        true
    }
}

/// Somebody asked a session's agent: noted, never the question (ADR-0092
/// D5; whether it is gated is the ADR's open question 1).
const IDE_AGENT_ASKED: &str = "ide_agent.asked";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: "studio-theia",
        action: IDE_AGENT_ASKED,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &["POST /studio-theia/v1/agent-runs"],
        detail: &["sandbox", "agent", "thread_id", "prompt_chars"],
        summary: "A person asked the agent of an IDE session; the question is never kept.",
    }
}

/// An answer left the session through the answers filter (ADR-0094 D6,
/// #1319): how much it withheld, never the answer.
const IDE_AGENT_ANSWERED: &str = "ide_agent.answered";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: "studio-theia",
        action: IDE_AGENT_ANSWERED,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &["GET /studio-theia/v1/agent-runs/{run_id}"],
        detail: &["agent", "withheld", "secrets", "files"],
        summary: "The agent of an IDE session answered through the answers filter; counts only, never the answer.",
    }
}

/// To ask the agent: the privilege that opens the IDE.
const ASK_PRIVILEGE: &str = "session.open";
/// To let it change the session's files as well.
const WRITE_PRIVILEGE: &str = "document.edit";

// The kit declares the privileges its gears ask (ADR-0079 §4), this one as
// the Specs kit does: the core offers it, and seeds a fresh organization's
// roles with it, while either kit is on. `session.open` is the core's.
inventory::submit! {
    studio_kit_ports::access::Privilege {
        kit: "ide",
        id: WRITE_PRIVILEGE,
        order: 510,
        roles: &[
            studio_kit_ports::access::SeededRole::Admin,
            studio_kit_ports::access::SeededRole::Editor,
        ],
        group: "Documents",
        label: "Edit documents",
    }
}

/// May the caller ask, and with `write` let the agent change files? On an
/// organization on the roles model the privileges are needed; on the tenant
/// model every member may, as every member opens the IDE today.
/// The reason an agent run is refused where only OpenCode runs (ADR-0094
/// D11): any harness but OpenCode, and any run that would change files. Only
/// OpenCode is driven from Studio there, and an outside client gets answers,
/// not changes (D6).
pub const AGENT_NOT_ALLOWED_IN_GLASSHOUSE: &str = "AGENT_NOT_ALLOWED_IN_GLASSHOUSE";

/// The harness that answers OpenCode, read-only, through the boundary and the
/// answers filter (#1319).
const AGENT_OPENCODE: &str = "opencode";
/// The harness of ADR-0082, everywhere OpenCode is not the only one.
const AGENT_CODEX: &str = "codex";

/// Which harness answers: the one asked for, else the edition's. Where only
/// OpenCode runs, anything else, or a sandbox that writes, is refused, not
/// degraded: no read-only Codex in place of OpenCode.
fn choose_agent(
    opencode_only: bool,
    requested: Option<&str>,
    sandbox: &str,
) -> ApiResult<&'static str> {
    let agent = match requested.map(str::trim).filter(|a| !a.is_empty()) {
        None if opencode_only => AGENT_OPENCODE,
        None | Some(AGENT_CODEX) => AGENT_CODEX,
        Some(AGENT_OPENCODE) => AGENT_OPENCODE,
        Some(other) => {
            return Err(AgentRunError::invalid_argument()
                .with_constraint(format!("agent is `codex` or `opencode`, not `{other}`"))
                .create());
        }
    };
    if opencode_only && (agent != AGENT_OPENCODE || sandbox != "read-only") {
        return Err(AgentRunError::permission_denied()
            .with_reason(AGENT_NOT_ALLOWED_IN_GLASSHOUSE)
            .create());
    }
    Ok(agent)
}

async fn may_ask(guard: &AgentGuard, ctx: &SecurityContext, write: bool) -> ApiResult<()> {
    let Some(authority) = &guard.authority else {
        return Err(CanonicalError::service_unavailable()
            .with_detail("studio-user is not available, so who may ask the IDE agent is unknown")
            .create());
    };
    let org = ctx.subject_tenant_id();
    if !authority.may_use(ctx, org, ASK_PRIVILEGE).await {
        return Err(AgentRunError::permission_denied()
            .with_reason("AGENT_ASK_DENIED")
            .create());
    }
    if write && !authority.may_use(ctx, org, WRITE_PRIVILEGE).await {
        return Err(AgentRunError::permission_denied()
            .with_reason("AGENT_WRITE_DENIED")
            .create());
    }
    Ok(())
}

/// Start a turn of the coding agent in the project's live IDE session, as the
/// caller: their own token is the turn's model credential (ADR-0030), and the
/// run is theirs alone to read back.
async fn start_agent_run(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Extension(guard): Extension<AgentGuard>,
    Query(query): Query<ProjectQuery>,
    Json(body): Json<StartAgentRunRequest>,
) -> ApiResult<(StatusCode, Json<AgentRunDto>)> {
    let opencode_only =
        studio_kit_ports::composition::guaranteed(studio_kit_ports::composition::OPENCODE_ONLY);
    let client = portal.client()?;
    let prompt = body.prompt.trim().to_owned();
    if prompt.is_empty() {
        return Err(AgentRunError::invalid_argument()
            .with_constraint("prompt must not be empty")
            .create());
    }
    let sandbox = match body.sandbox.as_deref().map(str::trim) {
        None | Some("") | Some("read-only") => "read-only",
        Some("workspace-write") => "workspace-write",
        Some(other) => {
            return Err(AgentRunError::invalid_argument()
                .with_constraint(format!(
                    "sandbox is `read-only` or `workspace-write`, not `{other}`"
                ))
                .create());
        }
    };
    let agent = choose_agent(opencode_only, body.agent.as_deref(), sandbox)?;
    may_ask(&guard, &ctx, sandbox == "workspace-write").await?;
    let token = ctx
        .bearer_token()
        .map(|t| t.expose_secret().to_string())
        .ok_or_else(|| {
            AgentRunError::invalid_argument()
                .with_constraint(
                    "the agent runs with the caller's own token, and this call came without one",
                )
                .create()
        })?;
    let prompt_chars = prompt.chars().count();
    let request = AgentAsk {
        prompt,
        token,
        owner: ctx.subject_id().to_string(),
        thread_id: body
            .thread_id
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty()),
        sandbox: Some(sandbox.to_owned()),
        agent: Some(agent.to_owned()),
    };
    let run = client
        .ask_agent(
            &ctx,
            &SessionTarget {
                workspace_id: query.project_id,
            },
            &request,
        )
        .await?;
    // Who asked, where, and how: never the question, which may quote code.
    if let Some(audit) = &guard.audit {
        // Noted in the project the core proves the caller reaches, not in the
        // one the request names; failing that, in the caller's own tenant.
        let tenant = match studio_kit_ports::reach::reach(&guard.hub, &ctx, query.project_id).await
        {
            Ok(project) => project.tenant(),
            Err(_) => ctx.subject_tenant_id(),
        };
        let event = agent_asked(
            &ctx,
            tenant,
            &run.run_id,
            sandbox,
            agent,
            request.thread_id.as_deref(),
            prompt_chars,
        );
        audit.note(&ctx, event).await;
    }
    Ok((StatusCode::ACCEPTED, Json(run.into())))
}

/// The audit's event for a question asked: who asked, where, and how; never
/// the question, which may quote code.
fn agent_asked(
    ctx: &SecurityContext,
    tenant: Uuid,
    run_id: &str,
    sandbox: &str,
    agent: &str,
    thread_id: Option<&str>,
    prompt_chars: usize,
) -> studio_kit_ports::audit::AuditEvent {
    studio_kit_ports::audit::AuditEvent::new(ctx, tenant, "studio-theia", IDE_AGENT_ASKED)
        .on(run_id)
        .with(serde_json::json!({
            "sandbox": sandbox,
            "agent": agent,
            "thread_id": thread_id,
            "prompt_chars": prompt_chars,
        }))
}

/// The Glasshouse guard refused one of the session agent's tool calls: noted
/// with the person whose IDE the agent works in (#1294). Never the command,
/// the path or a file: a rule, the tool and the kind of target only.
const IDE_AGENT_REFUSED: &str = "ide_agent.refused";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: "studio-theia",
        action: IDE_AGENT_REFUSED,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &["POST /studio-theia/v1/agent-refusals"],
        detail: &["rule", "tool", "target", "count"],
        summary: "The Glasshouse guard refused a tool call of the session's agent; \
                  never the command, the path or the file.",
    }
}

/// The guard's reasons, as codes (`kits/ide/theia/studio/opencode/glasshouse-guard`).
const REFUSAL_RULES: &[&str] = &[
    "internet",
    "outside_workspace",
    "secret_file",
    "git_folder",
    "protected_path",
    "shell_not_allowed",
    "package_scripts",
    // A tool outside the policy's `tools` (#1303).
    "tool_not_allowed",
    // The agent's own configuration tried to loosen the policy, and was
    // ignored (#1303).
    "policy_override",
];
/// What kind of thing the refused call aimed at: never the thing itself.
const REFUSAL_TARGETS: &[&str] = &["path", "command", "url", "none"];
/// The most refusals one event stands for (the relay folds a burst into one).
const MAX_REFUSAL_COUNT: u32 = 10_000;

/// A refusal of the session agent's tool call, as the guard reports it.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AgentRefusalRequest {
    /// The workspace whose IDE session's guard refused the call.
    pub workspace_id: Uuid,
    /// Why: `internet`, `outside_workspace`, `secret_file`, `git_folder`,
    /// `protected_path`, `shell_not_allowed` or `package_scripts`.
    pub rule: String,
    /// The agent's action or tool (`shell`, `edit`, `webfetch`).
    pub tool: String,
    /// What kind of thing it aimed at: `path`, `command`, `url` or `none`.
    pub target: String,
    /// How many refusals this event stands for; 1 when absent.
    #[serde(default)]
    pub count: Option<u32>,
}

/// The audit's event for a refusal, after its fields are checked: only the
/// fixed codes, so nothing the agent wrote reaches the audit.
fn agent_refused(
    ctx: &SecurityContext,
    tenant: Uuid,
    body: &AgentRefusalRequest,
) -> ApiResult<studio_kit_ports::audit::AuditEvent> {
    let bad = |what: String| {
        AgentRunError::invalid_argument()
            .with_constraint(what)
            .create()
    };
    let rule = body.rule.trim();
    if !REFUSAL_RULES.contains(&rule) {
        return Err(bad(format!("rule is one of {}", REFUSAL_RULES.join(", "))));
    }
    let tool = body.tool.trim();
    if tool.is_empty()
        || tool.len() > 32
        || !tool
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
    {
        return Err(bad(
            "tool is the agent's tool name: 1 to 32 of a-z, 0-9, `_` and `.`".to_owned(),
        ));
    }
    let target = body.target.trim();
    if !REFUSAL_TARGETS.contains(&target) {
        return Err(bad(format!(
            "target is one of {}",
            REFUSAL_TARGETS.join(", ")
        )));
    }
    let count = body.count.unwrap_or(1);
    if count == 0 || count > MAX_REFUSAL_COUNT {
        return Err(bad(format!("count is 1 to {MAX_REFUSAL_COUNT}")));
    }
    Ok(
        studio_kit_ports::audit::AuditEvent::new(ctx, tenant, "studio-theia", IDE_AGENT_REFUSED)
            .with(serde_json::json!({
                "rule": rule,
                "tool": tool,
                "target": target,
                "count": count,
            })),
    )
}

/// Record that the guard refused a tool call of the agent in this workspace's
/// session, as the person whose IDE it is: the relay forwards the guard's
/// report with that connection's bearer (#1294).
async fn create_agent_refusal(
    Extension(ctx): Extension<SecurityContext>,
    Extension(guard): Extension<AgentGuard>,
    Json(body): Json<AgentRefusalRequest>,
) -> ApiResult<StatusCode> {
    let workspace_id = body.workspace_id;
    // Noted where the core proves the caller reaches: a workspace it does not
    // reach is refused, as an agent run is.
    let reached = studio_kit_ports::reach::reach(&guard.hub, &ctx, workspace_id)
        .await
        .map_err(|_| {
            AgentRunError::not_found("Workspace not found")
                .with_resource(workspace_id.to_string())
                .create()
        })?;
    let event = agent_refused(&ctx, reached.tenant(), &body)?;
    if let Some(audit) = &guard.audit {
        audit.note(&ctx, event).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The session agent read a file: one consistent action for every file read
/// the audit's rules count (`file.read`, #1310). The tool, how the call
/// ended, how many reads the event stands for, and the full paths read (up
/// to [`MAX_TOOL_PATHS`] distinct ones, `paths_truncated` when there were
/// more); never a file's content.
const FILE_READ: &str = "file.read";
/// Any other tool call of the session agent (ADR-0092 D11: the call's
/// metadata, never its input or output).
const IDE_AGENT_TOOL_CALLED: &str = "ide_agent.tool_called";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: "studio-theia",
        action: FILE_READ,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &["POST /studio-theia/v1/agent-tool-calls"],
        detail: &["agent", "tool", "status", "count", "paths", "paths_truncated"],
        summary: "The agent of an IDE session read files of the workspace: their full \
                  paths and a count, never their content.",
    }
}

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: "studio-theia",
        action: IDE_AGENT_TOOL_CALLED,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &["POST /studio-theia/v1/agent-tool-calls"],
        detail: &["agent", "tool", "status", "count", "paths", "paths_truncated"],
        summary: "The agent of an IDE session called a tool: its name, how it ended and \
                  the full paths of the files it worked on; never its other input or output.",
    }
}

/// The agent's tools that read a file (OpenCode's names): their calls are
/// recorded as `file.read`.
const FILE_READ_TOOLS: &[&str] = &["read"];
/// How a tool call ended, as the guard reports it.
const TOOL_STATUSES: &[&str] = &["completed", "error", "unknown"];
/// The kinds of tool call one report carries at most.
const MAX_TOOL_KINDS: usize = 64;
/// Distinct paths one kind lists at most (the relay's `PATHS_PER_KIND`).
const MAX_TOOL_PATHS: usize = 20;
/// The longest path taken.
const MAX_TOOL_PATH_CHARS: usize = 1024;

/// The tool calls of a session's agent within a minute, as its relay folds
/// them.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AgentToolCallsRequest {
    /// The workspace whose IDE session's agent made the calls.
    pub workspace_id: Uuid,
    /// One entry per tool and status, with how many calls it stands for.
    pub calls: Vec<AgentToolCalls>,
}

/// Calls of one tool that ended one way.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AgentToolCalls {
    /// The agent's tool (`read`, `grep`, `edit`, `shell`).
    pub tool: String,
    /// `completed`, `error` or `unknown`.
    pub status: String,
    /// How many calls; 1 when absent.
    #[serde(default)]
    pub count: Option<u32>,
    /// The full paths of the files the calls worked on, distinct, at most
    /// 20.
    #[serde(default)]
    pub paths: Option<Vec<String>>,
    /// More distinct paths were touched than `paths` lists.
    #[serde(default)]
    pub paths_truncated: Option<bool>,
}

/// The audit's events for a report of tool calls, after its fields are
/// checked: names, counts and file paths, so no content the agent read or
/// wrote reaches the audit.
fn agent_tool_calls(
    ctx: &SecurityContext,
    tenant: Uuid,
    body: &AgentToolCallsRequest,
) -> ApiResult<Vec<studio_kit_ports::audit::AuditEvent>> {
    let bad = |what: String| {
        AgentRunError::invalid_argument()
            .with_constraint(what)
            .create()
    };
    if body.calls.is_empty() || body.calls.len() > MAX_TOOL_KINDS {
        return Err(bad(format!("calls holds 1 to {MAX_TOOL_KINDS} entries")));
    }
    body.calls
        .iter()
        .map(|call| {
            let tool = call.tool.trim();
            if tool.is_empty()
                || tool.len() > 32
                || !tool
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
            {
                return Err(bad(
                    "tool is the agent's tool name: 1 to 32 of a-z, 0-9, `_` and `.`".to_owned(),
                ));
            }
            let status = call.status.trim();
            if !TOOL_STATUSES.contains(&status) {
                return Err(bad(format!(
                    "status is one of {}",
                    TOOL_STATUSES.join(", ")
                )));
            }
            let count = call.count.unwrap_or(1);
            if count == 0 || count > MAX_REFUSAL_COUNT {
                return Err(bad(format!("count is 1 to {MAX_REFUSAL_COUNT}")));
            }
            let paths = call.paths.as_deref().unwrap_or_default();
            if paths.len() > MAX_TOOL_PATHS
                || paths.iter().any(|p| {
                    p.is_empty()
                        || p.chars().count() > MAX_TOOL_PATH_CHARS
                        || p.chars().any(char::is_control)
                })
            {
                return Err(bad(format!(
                    "paths holds at most {MAX_TOOL_PATHS} paths of 1 to {MAX_TOOL_PATH_CHARS} characters"
                )));
            }
            let action = if FILE_READ_TOOLS.contains(&tool) {
                FILE_READ
            } else {
                IDE_AGENT_TOOL_CALLED
            };
            let mut event =
                studio_kit_ports::audit::AuditEvent::new(ctx, tenant, "studio-theia", action).with(
                    serde_json::json!({
                        "agent": AGENT_OPENCODE,
                        "tool": tool,
                        "status": status,
                        "count": count,
                        "paths": paths,
                        "paths_truncated": call.paths_truncated.unwrap_or(false),
                    }),
                );
            if status == "error" {
                event.outcome = studio_kit_ports::audit::Outcome::Failed;
            }
            Ok(event)
        })
        .collect()
}

/// Record the tool calls of the agent in this workspace's session, as the
/// person whose IDE it is: the relay forwards the guard's reports, folded
/// per minute, with that connection's bearer (ADR-0092 D11, #1308).
async fn create_agent_tool_calls(
    Extension(ctx): Extension<SecurityContext>,
    Extension(guard): Extension<AgentGuard>,
    Json(body): Json<AgentToolCallsRequest>,
) -> ApiResult<StatusCode> {
    let workspace_id = body.workspace_id;
    let reached = studio_kit_ports::reach::reach(&guard.hub, &ctx, workspace_id)
        .await
        .map_err(|_| {
            AgentRunError::not_found("Workspace not found")
                .with_resource(workspace_id.to_string())
                .create()
        })?;
    let events = agent_tool_calls(&ctx, reached.tenant(), &body)?;
    if let Some(audit) = &guard.audit {
        for event in events {
            audit.note(&ctx, event).await;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Where an agent run stands, for the person who started it.
async fn get_agent_run(
    Extension(ctx): Extension<SecurityContext>,
    Extension(portal): Extension<Portal>,
    Extension(guard): Extension<AgentGuard>,
    Path(run_id): Path<String>,
    Query(query): Query<ProjectQuery>,
) -> ApiResult<Json<AgentRunDto>> {
    let client = portal.client()?;
    may_ask(&guard, &ctx, false).await?;
    let run = client
        .get_agent_run(
            &ctx,
            &SessionTarget {
                workspace_id: query.project_id,
            },
            &AgentRunQuery {
                run_id,
                owner: ctx.subject_id().to_string(),
            },
        )
        .await?;
    if let (Some(audit), Some(filtered), "done") = (&guard.audit, run.filtered, run.status.as_str())
        && guard.answered.first(&run.run_id)
    {
        let tenant = match studio_kit_ports::reach::reach(&guard.hub, &ctx, query.project_id).await
        {
            Ok(project) => project.tenant(),
            Err(_) => ctx.subject_tenant_id(),
        };
        let agent = run.agent.as_deref().unwrap_or(AGENT_OPENCODE);
        audit
            .note(
                &ctx,
                agent_answered(&ctx, tenant, &run.run_id, agent, filtered),
            )
            .await;
    }
    Ok(Json(run.into()))
}

/// The audit's event for an answer that left through the filter: counts only.
fn agent_answered(
    ctx: &SecurityContext,
    tenant: Uuid,
    run_id: &str,
    agent: &str,
    filtered: AgentAnswerFiltered,
) -> studio_kit_ports::audit::AuditEvent {
    studio_kit_ports::audit::AuditEvent::new(ctx, tenant, "studio-theia", IDE_AGENT_ANSWERED)
        .on(run_id)
        .with(serde_json::json!({
            "agent": agent,
            "withheld": filtered.withheld,
            "secrets": filtered.secrets,
            "files": filtered.files,
        }))
}

/// A question for the session's coding agent.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct StartAgentRunRequest {
    /// The question or task, as one would write it in the IDE's chat.
    pub prompt: String,
    /// Continue the conversation an earlier run reported, instead of
    /// starting a new one.
    #[serde(default)]
    pub thread_id: Option<String>,
    /// `read-only` (the default): the agent reads the working tree.
    /// `workspace-write`: it may also change it.
    #[serde(default)]
    pub sandbox: Option<String>,
    /// `codex` or `opencode`. Absent: `opencode` where the edition runs only
    /// OpenCode (Glasshouse, read-only, the answer filtered), else `codex`.
    #[serde(default)]
    pub agent: Option<String>,
}

/// One thing the agent did on the way.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AgentStepDto {
    /// `command`, `file_change`, `tool`, `search` or `note`.
    pub kind: String,
    pub summary: String,
}

/// Where an agent run stands.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AgentRunDto {
    pub run_id: String,
    /// `running`, `done` or `failed`.
    pub status: String,
    /// The conversation, to continue with a later question.
    pub thread_id: Option<String>,
    /// The agent's last message, once `done`.
    pub answer: Option<String>,
    /// Why it failed, once `failed`.
    pub error: Option<String>,
    pub steps: Vec<AgentStepDto>,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// The harness that ran the turn, when the session says.
    pub agent: Option<String>,
    /// How many vendor lines or quotes the answers filter withheld from the
    /// answer, where one runs (Glasshouse); never what they were.
    pub withheld: Option<u32>,
}

impl From<AgentRun> for AgentRunDto {
    fn from(run: AgentRun) -> Self {
        Self {
            run_id: run.run_id,
            status: run.status,
            thread_id: run.thread_id,
            answer: run.answer,
            error: run.error,
            steps: run
                .steps
                .into_iter()
                .map(|s| AgentStepDto {
                    kind: s.kind,
                    summary: s.summary,
                })
                .collect(),
            started_at: run.started_at,
            finished_at: run.finished_at,
            agent: run.agent,
            withheld: run.filtered.map(|f| f.withheld),
        }
    }
}

/* ── Event ingress (Theia → studio) ── */

/// Receive one forwarded `StudioRuntimeClient` event from a Theia container.
///
/// Phase 3 (ADR-0022): the S2S token is reverse-resolved to the session's
/// trusted `(tenant, workspace)` and the event is handed to the sink — by
/// default `StudioEventsSink`, which republishes it onto `studio-events` as
/// `theia.<kind>`; the `event-broker` gear under `theia-event-broker`.
async fn ingest_events(
    Extension(service): Extension<Option<Arc<TheiaService>>>,
    headers: HeaderMap,
    Json(payload): Json<serde_json::Value>,
) -> StatusCode {
    let Some(service) = service else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let Some((presented, protocol)) = presented_token(&headers) else {
        return StatusCode::UNAUTHORIZED;
    };
    // The token IS the credential: reverse-resolve it to the session's trusted
    // (tenant, workspace). This — not the request body — is the source of truth
    // for who the event belongs to, so a forged `session.workspaceId` cannot
    // cross-tenant a forwarded event.
    let (identity, within) = match service.token_resolver().reach_token(presented).await {
        Ok(Some(found)) => found,
        Ok(None) => return StatusCode::UNAUTHORIZED,
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE,
    };
    // The sink decides where this goes: `studio-events` by default (the
    // portal's stream), the event-broker under its feature. The trusted
    // identity below is its input either way.
    service
        .sink()
        .accept(forwarded(
            &identity,
            within,
            "container",
            protocol,
            &payload,
        ))
        .await;
    StatusCode::ACCEPTED
}

/// The session token an event came with, and the bridge protocol its header
/// names (ADR-0080 §4): `X-CFS-Ide-Token` is v2, `X-CFS-Theia-Token` v1. The
/// same per-session token either way; only the kinds it is republished as
/// differ.
fn presented_token(headers: &HeaderMap) -> Option<(&str, u8)> {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.is_empty())
    };
    header(studio_kit_ports::ide::CONTROL_V2.header)
        .map(|token| (token, 2))
        .or_else(|| header(studio_kit_ports::ide::CONTROL_V1.header).map(|token| (token, 1)))
}

/// One forwarded event from the forwarder's envelope `{ kind, sequence?,
/// event }`, under the identity the credential resolved to. The envelope's own
/// `session` is advisory and never read: who the event belongs to is the
/// credential's answer, not the body's.
fn forwarded(
    identity: &SessionIdentity,
    within: Option<studio_kit_ports::reach::Reached>,
    runtime: &'static str,
    protocol: u8,
    payload: &serde_json::Value,
) -> TheiaForwardedEvent {
    TheiaForwardedEvent {
        tenant_id: identity.tenant_id,
        within,
        workspace_id: identity.workspace_id,
        session_id: identity.session_id,
        runtime,
        protocol,
        ide: identity.ide,
        kind: payload
            .get("kind")
            .and_then(|k| k.as_str())
            .unwrap_or("unknown")
            .to_string(),
        sequence: payload.get("sequence").and_then(|s| s.as_i64()),
        payload: payload
            .get("event")
            .or_else(|| payload.get("payload"))
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    }
}

/* ── Desktop sessions (ADR-0027 phases 4 and 5) ── */

fn bridge_disabled() -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail("the Theia bridge is disabled (studio-theia.enabled = false)")
        .create()
}

/// The caller's own live desktop session, or 404 — somebody else's lease is
/// answered like a missing one, as `studio-session` answers it.
async fn own_desktop(
    service: &TheiaService,
    ctx: &SecurityContext,
    desktop_session_id: Uuid,
) -> ApiResult<SessionIdentity> {
    service
        .desktops()
        .resolve_own_desktop(ctx, desktop_session_id)
        .await?
        .ok_or_else(|| {
            DesktopSessionError::not_found("Desktop session not found")
                .with_resource(desktop_session_id.to_string())
                .create()
        })
}

/// A desktop's events (phase 4): the forwarder's envelope, as a container
/// posts it, under the member's token and the lease they hold.
async fn ingest_desktop_events(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<TheiaService>>>,
    Path(desktop_session_id): Path<Uuid>,
    Json(payload): Json<serde_json::Value>,
) -> ApiResult<StatusCode> {
    let service = service.ok_or_else(bridge_disabled)?;
    let identity = own_desktop(&service, &ctx, desktop_session_id).await?;
    let within = service.desktops().reach_desktop(&ctx, &identity).await;
    service
        .sink()
        .accept(forwarded(&identity, within, "desktop", 1, &payload))
        .await;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct DesktopCommandRequest {
    /// `open_in_editor`, `enqueue_operation` or `retry_operation`: one of a
    /// container's control calls.
    pub command: String,
    /// The control call's own parameters, e.g. `{ "relativePath": "docs/a.md" }`.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub params: serde_json::Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DesktopCommandDto {
    /// Names the command in the desktop's events about it.
    #[schema(value_type = String)]
    pub command_id: Uuid,
    #[schema(value_type = String)]
    pub desktop_session_id: Uuid,
    pub command: String,
}

/// A command for a desktop (phase 5): sent, not called. The desktop picks it
/// off `studio-events` and answers with its ordinary events.
async fn send_desktop_command(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<TheiaService>>>,
    Path(desktop_session_id): Path<Uuid>,
    Json(req): Json<DesktopCommandRequest>,
) -> ApiResult<(StatusCode, JsonBody<DesktopCommandDto>)> {
    let service = service.ok_or_else(bridge_disabled)?;
    let command = req.command.trim().to_owned();
    let params = commands::checked_params(&command, req.params).map_err(|refusal| {
        DesktopSessionError::invalid_argument()
            .with_constraint(refusal.to_string())
            .create()
    })?;
    let desktop = own_desktop(&service, &ctx, desktop_session_id).await?;
    let command_id = Uuid::new_v4();
    if !service.commands().send(commands::command_event(
        &desktop, command_id, &command, params,
    )) {
        return Err(CanonicalError::service_unavailable()
            .with_detail(
                "a desktop is reached over studio-events, which this deployment does not have",
            )
            .create());
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(DesktopCommandDto {
            command_id,
            desktop_session_id,
            command,
        }),
    ))
}

/* ── Routes ── */

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    event_ingress_path: &str,
    service: Option<Arc<TheiaService>>,
    client: Option<Arc<dyn TheiaControlClientV1>>,
    agent_guard: AgentGuard,
) -> Router {
    router = OperationBuilder::get("/studio-theia/v1/workspaces/{workspace_id}/status")
        .operation_id("studio_theia.get_runtime_status")
        .summary("IDE runtime status for a workspace's live session")
        .description(
            "Asks the workspace's live IDE session what state its runtime is in, \
             over the backend-to-backend bridge. 404 when the workspace has no \
             live session.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("workspace_id", "Workspace id")
        .handler(get_status)
        .json_response(StatusCode::OK, "Runtime status")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/workspaces/{workspace_id}/session")
        .operation_id("studio_theia.get_session_info")
        .summary("Session identity + feature flags for a workspace's IDE")
        .description(
            "Returns which session serves this workspace and which IDE features \
             it has, so the portal renders the controls the session actually \
             supports.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("workspace_id", "Workspace id")
        .handler(get_session_info)
        .json_response(StatusCode::OK, "Session info")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/workspaces/{workspace_id}/repositories")
        .operation_id("studio_theia.get_repositories")
        .summary("Repositories the IDE has mounted for a workspace")
        .description(
            "Returns the repositories the IDE has mounted in this workspace, as \
             the session itself reports them.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("workspace_id", "Workspace id")
        .handler(get_repositories)
        .json_response(StatusCode::OK, "Repositories")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-theia/v1/workspaces/{workspace_id}/operations")
        .operation_id("studio_theia.enqueue_operation")
        .summary("Queue a save/commit/push through the IDE operation journal")
        .description(
            "Queues a save, commit or push into the IDE's operation journal and \
             returns the operation's first snapshot. The IDE performs it; this \
             answers as soon as it is journalled.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("workspace_id", "Workspace id")
        .handler(enqueue_operation)
        .json_response(StatusCode::OK, "Operation snapshot")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/workspaces/{workspace_id}/operations")
        .operation_id("studio_theia.get_operation_deltas")
        .summary("Cursor backfill of operation events after a sequence")
        .description(
            "Returns the operation events after a sequence number, so a client \
             that was disconnected catches up instead of re-reading the whole \
             journal.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("workspace_id", "Workspace id")
        .query_param("after_sequence", false, "Return events after this sequence")
        .handler(get_operation_deltas)
        .json_response(StatusCode::OK, "Operation deltas")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post(
        "/studio-theia/v1/workspaces/{workspace_id}/operations/{operation_id}/retry",
    )
    .operation_id("studio_theia.retry_operation")
    .summary("Retry a failed operation by id")
    .description(
        "Runs a failed operation from the IDE's journal again, keeping its id, so \
         the history shows one operation that was retried rather than two that \
         were attempted.",
    )
    .tag("StudioTheia")
    .authenticated()
    .require_license_features::<License>([])
    .path_param("workspace_id", "Workspace id")
    .path_param("operation_id", "Operation id")
    .handler(retry_operation)
    .json_response(StatusCode::OK, "Operation snapshot")
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    router = OperationBuilder::post("/studio-theia/v1/workspaces/{workspace_id}/documents/open")
        .operation_id("studio_theia.open_document")
        .summary("Open a portal document in the running IDE")
        .description(
            "Opens a portal document in the running IDE over the control channel \
             (ADR-0080): the way the portal reaches an IDE it cannot talk to \
             through its frame. An IDE that cannot open documents answers so in \
             a sentence.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("workspace_id", "Workspace id")
        .json_request::<OpenDocumentRequest>(openapi, "The document to open")
        .handler(open_document)
        .json_response_with_schema::<OpenDocumentDto>(openapi, StatusCode::OK, "Open result")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-theia/v1/agent-runs")
        .operation_id("studio_theia.start_agent_run")
        .summary("Ask the coding agent in a project's IDE session")
        .description(
            "Starts a turn of the coding agent in the project's live IDE session, \
             as the caller: their own token is the turn's model credential \
             (ADR-0082). Answers 202 at once with the run; read it with \
             `GET /studio-theia/v1/agent-runs/{run_id}`. 404 when the project has \
             no live session; an IDE that cannot run its agent answers so in a \
             sentence.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "project_id",
            true,
            "The project whose IDE session runs the agent",
        )
        .json_request::<StartAgentRunRequest>(openapi, "The question")
        .handler(start_agent_run)
        .json_response_with_schema::<AgentRunDto>(
            openapi,
            StatusCode::ACCEPTED,
            "The run as it starts",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/agent-runs/{run_id}")
        .operation_id("studio_theia.get_agent_run")
        .summary("Where a question to a project's IDE agent stands")
        .description(
            "Answers where an agent run stands: `running`, `done` with the \
             agent's answer and the steps it took, or `failed` with why. Only \
             the person who asked reads it; a session that restarted has \
             forgotten its runs.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("run_id", "Agent run id")
        .query_param(
            "project_id",
            true,
            "The project whose IDE session runs the agent",
        )
        .handler(get_agent_run)
        .json_response_with_schema::<AgentRunDto>(openapi, StatusCode::OK, "The run")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-theia/v1/agent-refusals")
        .operation_id("studio_theia.create_agent_refusal")
        .summary("Record that the Glasshouse guard refused a tool call of the session's agent")
        .description(
            "Notes, in the organization's audit, that the Glasshouse guard refused \
             one of the agent's tool calls in the named workspace's IDE session, as the \
             caller: the session's relay sends it with the person's own token. \
             Only codes are taken (the rule, the tool, the kind of target), never \
             the command, the path or a file (#1294).",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<AgentRefusalRequest>(openapi, "The refusal")
        .handler(create_agent_refusal)
        .no_content_response(StatusCode::NO_CONTENT, "Noted")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-theia/v1/agent-tool-calls")
        .operation_id("studio_theia.create_agent_tool_calls")
        .summary("Record the tool calls of the session's agent")
        .description(
            "Notes, in the organization's audit, the tool calls the agent made in the \
             named workspace's IDE session, as the caller: the session's relay sends \
             them, folded per minute, with the person's own token. A file read is \
             recorded as `file.read`, any other call as `ide_agent.tool_called`. The \
             tool's name, how the call ended, a count and the full paths of the files \
             worked on (at most 20 distinct per entry, `paths_truncated` when there were \
             more) are taken; never other input, the output or a file's content \
             (ADR-0092 D11).",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<AgentToolCallsRequest>(openapi, "The calls")
        .handler(create_agent_tool_calls)
        .no_content_response(StatusCode::NO_CONTENT, "Noted")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-theia/v1/workspaces/{workspace_id}/open")
        .operation_id("studio_theia.open_in_editor")
        .summary("Reveal/open a file in the running IDE")
        .description(
            "Reveals and opens a file in the running IDE, so a link from the \
             portal lands on the right file rather than in the workspace root.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("workspace_id", "Workspace id")
        .handler(open_in_editor)
        .json_response(StatusCode::OK, "Open result")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // Event ingress: S2S-token-gated, and it MUST be `.anonymous().exposed()`
    // rather than a raw route. The Theia container POSTs with no platform
    // token, so the api-gateway's require_auth_by_default would 401 a raw
    // route before it ever reached `ingest_events` — exactly the reason the
    // IDE reverse-proxy routes are exposed (see studio_session::rest). The
    // S2S-token check inside the handler is the real auth, analogous to the
    // proxy's own 256-bit gate. `.anonymous()` keeps the platform auth layer
    // off; `.exposed()` lands the path in the gateway's public-route set.
    router = OperationBuilder::post(event_ingress_path)
        .operation_id("studio_theia.ingest_events")
        .summary("Theia->studio S2S event ingress")
        .description(
            "The Theia node's way back in: a session posts its events here, \
             authenticated by the per-session S2S token rather than by a user's \
             token, since no user is present when a background operation \
             finishes.",
        )
        .tag("StudioTheia")
        .anonymous()
        .exposed()
        .handler(ingest_events)
        .no_content_response(StatusCode::ACCEPTED, "Event accepted")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router =
        OperationBuilder::post("/studio-theia/v1/desktop-sessions/{desktop_session_id}/events")
            .operation_id("studio_theia.push_desktop_events")
            .summary("A desktop session's events")
            .description(
                "The desktop Studio posts its forwarded events here, in the envelope a \
         container posts to the S2S ingress, under the member's own token. The \
         desktop session must be live and the caller's own (ADR-0027 phase 4); \
         somebody else's answers 404.",
            )
            .tag("StudioTheia")
            .authenticated()
            .require_license_features::<License>([])
            .path_param("desktop_session_id", "Desktop session id")
            .handler(ingest_desktop_events)
            .no_content_response(StatusCode::ACCEPTED, "Event accepted")
            .error_401(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .register(router, openapi);

    router =
        OperationBuilder::post("/studio-theia/v1/desktop-sessions/{desktop_session_id}/commands")
            .operation_id("studio_theia.send_desktop_command")
            .summary("Send a command to a desktop session")
            .description(
                "Nothing dials a member's laptop, so a command for a desktop is sent, \
         not called: it goes out on studio-events as \
         `desktop_session.command_sent` about the \
         `desktop_session`, and the desktop runs it through its operation \
         queue and answers with its ordinary events (ADR-0027 phase 5). Only \
         the member holding the session may send it one.",
            )
            .tag("StudioTheia")
            .authenticated()
            .require_license_features::<License>([])
            .path_param("desktop_session_id", "Desktop session id")
            .json_request::<DesktopCommandRequest>(openapi, "The command and its parameters")
            .handler(send_desktop_command)
            .json_response_with_schema::<DesktopCommandDto>(openapi, StatusCode::ACCEPTED, "Sent")
            .error_400(openapi)
            .error_401(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .register(router, openapi);

    // The extension layers apply to the whole router.
    router
        .layer(Extension(service))
        .layer(Extension(Portal(client)))
        .layer(Extension(agent_guard))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    /// Where the edition says only OpenCode runs, a run goes to OpenCode,
    /// read-only; Codex, or a run that writes, is refused with the reason.
    /// Elsewhere Codex stays the default and OpenCode may be asked for.
    #[test]
    fn only_a_read_only_opencode_run_passes_where_only_opencode_runs() {
        let forbidden = |r: ApiResult<&'static str>| {
            assert_eq!(
                r.unwrap_err().into_response().status(),
                StatusCode::FORBIDDEN
            );
        };
        assert_eq!(choose_agent(true, None, "read-only").unwrap(), "opencode");
        assert_eq!(
            choose_agent(true, Some(" opencode "), "read-only").unwrap(),
            "opencode"
        );
        forbidden(choose_agent(true, Some("codex"), "read-only"));
        forbidden(choose_agent(true, None, "workspace-write"));
        forbidden(choose_agent(true, Some("opencode"), "workspace-write"));

        assert_eq!(
            choose_agent(false, None, "workspace-write").unwrap(),
            "codex"
        );
        assert_eq!(choose_agent(false, Some(""), "read-only").unwrap(), "codex");
        assert_eq!(
            choose_agent(false, Some("opencode"), "read-only").unwrap(),
            "opencode"
        );
        let bad = choose_agent(false, Some("claude"), "read-only").unwrap_err();
        assert_eq!(bad.into_response().status(), StatusCode::BAD_REQUEST);
    }

    /// The answer's note: counts and the harness, never the answer; noted
    /// once however often the caller polls.
    #[test]
    fn a_filtered_answer_is_noted_once_with_counts_only() {
        use studio_kit_ports::audit::{Gate, misuse};
        let filtered = AgentAnswerFiltered {
            withheld: 3,
            secrets: 1,
            files: 2,
        };
        let event = agent_answered(
            &caller(1),
            Uuid::from_u128(0x77),
            "run-1",
            "opencode",
            filtered,
        );
        assert_eq!(misuse(&event, Gate::Noted), None);
        assert_eq!(event.action, "ide_agent.answered");
        assert_eq!(
            event.detail,
            json!({ "agent": "opencode", "withheld": 3, "secrets": 1, "files": 2 })
        );
        let answered = AnsweredRuns::default();
        assert!(answered.first("run-1"));
        assert!(!answered.first("run-1"));
        assert!(answered.first("run-2"));
    }
    use serde_json::json;

    /// Holds `session.open` for subjects 1 and 2, `document.edit` for 1 only.
    struct Privileges;

    #[async_trait::async_trait]
    impl studio_kit_ports::org::OrgAuthority for Privileges {
        async fn may_administer(&self, _: &SecurityContext, _: Uuid, _: &str) -> bool {
            false
        }
        async fn may_dispose(&self, _: &SecurityContext, _: Uuid) -> bool {
            false
        }
        async fn may_use(&self, ctx: &SecurityContext, _: Uuid, privilege: &str) -> bool {
            matches!(
                (ctx.subject_id().as_u128(), privilege),
                (1, ASK_PRIVILEGE | WRITE_PRIVILEGE) | (2, ASK_PRIVILEGE)
            )
        }
    }

    fn caller(id: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(id))
            .subject_tenant_id(Uuid::from_u128(0x0a))
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn a_question_asked_is_noted_as_its_action_declares_and_never_quoted() {
        use studio_kit_ports::audit::{Audit, AuditEvent, AuditRecorder, Gate, misuse};
        #[derive(Default)]
        struct Kept(std::sync::Mutex<Vec<AuditEvent>>);
        #[async_trait::async_trait]
        impl AuditRecorder for Kept {
            async fn record(
                &self,
                _: &SecurityContext,
                events: Vec<AuditEvent>,
            ) -> anyhow::Result<()> {
                self.0.lock().unwrap().extend(events);
                Ok(())
            }
        }
        let project = Uuid::from_u128(0x77);
        let event = agent_asked(
            &caller(1),
            project,
            "run-1",
            "read-only",
            "opencode",
            Some("t-1"),
            42,
        );
        assert_eq!(misuse(&event, Gate::Noted), None);
        let kept = Arc::new(Kept::default());
        Audit::fixed(kept.clone()).note(&caller(1), event).await;
        let kept = kept.0.lock().unwrap();
        assert_eq!(kept[0].action, "ide_agent.asked");
        assert_eq!(kept[0].tenant, project);
        assert_eq!(kept[0].subject.as_deref(), Some("run-1"));
        assert_eq!(
            kept[0].detail,
            json!({ "sandbox": "read-only", "agent": "opencode", "thread_id": "t-1", "prompt_chars": 42 })
        );
    }

    fn refusal(rule: &str, tool: &str, target: &str, count: Option<u32>) -> AgentRefusalRequest {
        AgentRefusalRequest {
            workspace_id: Uuid::nil(),
            rule: rule.into(),
            tool: tool.into(),
            target: target.into(),
            count,
        }
    }

    /// A refusal is noted as its action declares, with codes only: whatever
    /// else the guard (or an agent posing as it) sends is refused, so no
    /// command, path or file text reaches the audit (#1294).
    #[test]
    fn a_refusal_is_noted_with_codes_only() {
        use studio_kit_ports::audit::{Gate, misuse};
        let tenant = Uuid::from_u128(0x77);
        let event = agent_refused(
            &caller(1),
            tenant,
            &refusal("shell_not_allowed", "shell", "command", None),
        )
        .unwrap();
        assert_eq!(misuse(&event, Gate::Noted), None);
        assert_eq!(event.action, "ide_agent.refused");
        assert_eq!(event.tenant, tenant);
        assert_eq!(event.actor, Uuid::from_u128(1));
        assert_eq!(
            event.detail,
            json!({ "rule": "shell_not_allowed", "tool": "shell", "target": "command", "count": 1 })
        );
        for bad in [
            refusal("rm -rf /", "shell", "command", None),
            refusal("internet", "curl https://example.com", "url", None),
            refusal("secret_file", "read", "/workspace/.env", None),
            refusal("internet", "webfetch", "url", Some(0)),
            refusal("internet", "webfetch", "url", Some(MAX_REFUSAL_COUNT + 1)),
        ] {
            assert!(agent_refused(&caller(1), tenant, &bad).is_err(), "{bad:?}");
        }
        let folded = agent_refused(
            &caller(1),
            tenant,
            &refusal("internet", "webfetch", "url", Some(12)),
        )
        .unwrap();
        assert_eq!(folded.detail["count"], 12);
    }

    /// The agent's tool calls are noted by name and count only: a read as
    /// `file.read`, what the audit's file-read rules count, anything else as
    /// `ide_agent.tool_called`; a path or a command posing as a tool name is
    /// refused (ADR-0092 D11, #1308, #1310).
    #[test]
    fn tool_calls_are_noted_by_name_and_count_only() {
        use studio_kit_ports::audit::{Gate, Outcome, misuse};
        let tenant = Uuid::from_u128(0x77);
        let call = |tool: &str, status: &str, count: Option<u32>| AgentToolCalls {
            tool: tool.into(),
            status: status.into(),
            count,
            paths: None,
            paths_truncated: None,
        };
        let report = |calls: Vec<AgentToolCalls>| AgentToolCallsRequest {
            workspace_id: Uuid::nil(),
            calls,
        };
        let events = agent_tool_calls(
            &caller(1),
            tenant,
            &report(vec![
                AgentToolCalls {
                    paths: Some(vec!["/workspace/src/main.rs".into()]),
                    paths_truncated: Some(true),
                    ..call("read", "completed", Some(40))
                },
                call("grep", "error", None),
            ]),
        )
        .unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].action, "file.read");
        assert_eq!(events[0].tenant, tenant);
        assert_eq!(
            events[0].detail,
            json!({
                "agent": "opencode", "tool": "read", "status": "completed", "count": 40,
                "paths": ["/workspace/src/main.rs"], "paths_truncated": true,
            })
        );
        assert_eq!(events[1].action, "ide_agent.tool_called");
        assert_eq!(events[1].outcome, Outcome::Failed);
        assert_eq!(events[1].detail["count"], 1);
        for event in &events {
            assert_eq!(misuse(event, Gate::Noted), None);
        }
        for bad in [
            report(vec![]),
            report(vec![call("/workspace/src/main.rs", "completed", None)]),
            report(vec![AgentToolCalls {
                paths: Some((0..=MAX_TOOL_PATHS).map(|n| format!("/w/{n}")).collect()),
                ..call("read", "completed", None)
            }]),
            report(vec![AgentToolCalls {
                paths: Some(vec!["/w/a\nb".into()]),
                ..call("read", "completed", None)
            }]),
            report(vec![call("read", "done", None)]),
            report(vec![call("read", "completed", Some(0))]),
            report(vec![call("read", "completed", Some(MAX_REFUSAL_COUNT + 1))]),
            report(
                (0..=MAX_TOOL_KINDS)
                    .map(|_| call("read", "completed", None))
                    .collect(),
            ),
        ] {
            assert!(
                agent_tool_calls(&caller(1), tenant, &bad).is_err(),
                "{bad:?}"
            );
        }
    }

    fn guard(authority: Option<Arc<dyn studio_kit_ports::org::OrgAuthority>>) -> AgentGuard {
        AgentGuard {
            authority,
            audit: None,
            hub: Arc::new(toolkit::client_hub::ClientHub::new()),
            answered: Default::default(),
        }
    }

    #[tokio::test]
    async fn asking_needs_session_open_and_writing_needs_document_edit() {
        let g = guard(Some(Arc::new(Privileges)));
        assert!(may_ask(&g, &caller(1), true).await.is_ok());
        assert!(may_ask(&g, &caller(2), false).await.is_ok());

        let write = may_ask(&g, &caller(2), true)
            .await
            .expect_err("no document.edit");
        assert_eq!(write.into_response().status(), StatusCode::FORBIDDEN);
        let ask = may_ask(&g, &caller(3), false)
            .await
            .expect_err("no session.open");
        assert_eq!(ask.into_response().status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn without_studio_user_nobody_may_ask() {
        let refused = may_ask(&guard(None), &caller(1), false)
            .await
            .expect_err("no authority");
        assert_eq!(
            refused.into_response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn a_forwarded_event_belongs_to_the_credential_not_to_the_envelope() {
        let identity = SessionIdentity {
            session_id: Uuid::new_v4(),
            tenant_id: Uuid::new_v4(),
            workspace_id: Uuid::new_v4(),
            ide: None,
        };
        let envelope = json!({
            "session": { "workspaceId": Uuid::new_v4() },
            "kind": "operation",
            "sequence": 7,
            "event": { "operationId": "op-1" },
        });
        let event = forwarded(&identity, None, "desktop", 1, &envelope);
        assert_eq!(event.workspace_id, identity.workspace_id);
        assert_eq!(event.tenant_id, identity.tenant_id);
        assert_eq!(event.session_id, identity.session_id);
        assert_eq!(event.runtime, "desktop");
        assert_eq!(event.kind, "operation");
        assert_eq!(event.sequence, Some(7));
        assert_eq!(event.payload, json!({ "operationId": "op-1" }));

        let bare = forwarded(&identity, None, "container", 1, &json!({}));
        assert_eq!(bare.kind, "unknown");
        assert_eq!(bare.sequence, None);
        assert_eq!(bare.payload, serde_json::Value::Null);
    }

    /// v2 names its header, v1 keeps Theia's; the v2 one wins when a caller
    /// sends both, and an empty one is no token at all.
    #[test]
    fn the_header_says_which_protocol_an_event_came_in_on() {
        use axum::http::{HeaderMap, HeaderValue};
        let with = |pairs: &[(&'static str, &'static str)]| {
            let mut headers = HeaderMap::new();
            for (k, v) in pairs {
                headers.insert(*k, HeaderValue::from_static(v));
            }
            headers
        };
        assert_eq!(
            super::presented_token(&with(&[("x-cfs-theia-token", "t")])),
            Some(("t", 1))
        );
        assert_eq!(
            super::presented_token(&with(&[("x-cfs-ide-token", "t")])),
            Some(("t", 2))
        );
        assert_eq!(
            super::presented_token(&with(&[
                ("x-cfs-theia-token", "old"),
                ("x-cfs-ide-token", "new")
            ])),
            Some(("new", 2))
        );
        assert_eq!(
            super::presented_token(&with(&[("x-cfs-ide-token", "")])),
            None
        );
        assert_eq!(super::presented_token(&HeaderMap::new()), None);
    }

    /// An IDE on v2 posts the same envelope; `payload` is read where an
    /// envelope has no `event`.
    #[test]
    fn a_v2_event_carries_the_protocol_and_the_sessions_ide() {
        let identity = SessionIdentity {
            session_id: Uuid::new_v4(),
            tenant_id: Uuid::new_v4(),
            workspace_id: Uuid::new_v4(),
            ide: Some("vscode"),
        };
        let event = forwarded(
            &identity,
            None,
            "container",
            2,
            &json!({ "kind": "open-artifact", "payload": { "kind": "component", "ref": "x" } }),
        );
        assert_eq!(event.protocol, 2);
        assert_eq!(event.ide, Some("vscode"));
        assert_eq!(event.kind, "open-artifact");
        assert_eq!(event.payload, json!({ "kind": "component", "ref": "x" }));
    }
}
