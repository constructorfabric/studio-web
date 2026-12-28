use std::sync::Arc;

use axum::extract::Path;
use axum::http::HeaderMap;
use axum::{Extension, Router};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::access::{NotReachable, TermsPending};
use super::driver::NoCapacity;
use super::service::{RepoKind, RepoSpec, Session, SessionService};

/// Errors attributable to an IDE session as a resource.
#[resource_error(gts_id!("cf.studio.session.session.v1~"))]
pub struct StudioSessionError;

/// Session driver handle for the REST layer. `None` = sessions disabled
/// (config flag, or no Docker daemon on the host): the endpoints stay
/// mounted and answer 503 so clients get a clear reason instead of 404s.
#[derive(Clone)]
pub struct Sessions {
    pub service: Option<Arc<SessionService>>,
    /// For the task queue. Resolved per request rather than held, so this gear
    /// keeps no opinion about gear init order.
    pub hub: Arc<ClientHub>,
}

impl Sessions {
    fn get(&self) -> ApiResult<&Arc<SessionService>> {
        self.service.as_ref().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail(
                    "IDE sessions are not available in this deployment \
                     (session driver disabled — see studio-session.enabled)",
                )
                .create()
        })
    }

    /// Enqueue the run that waits for a session to answer.
    ///
    /// Best-effort by design: a deployment without `studio-tasks` still
    /// launches sessions, and the caller falls back to asking for the record
    /// itself. Failing a launch because the queue is absent would trade a
    /// working IDE for a tidier contract.
    async fn watch_until_ready(&self, ctx: &SecurityContext, session: &Session) -> Option<Uuid> {
        let queue = self
            .hub
            .get_scoped::<dyn crate::tasks::TaskQueue>(&ClientScope::gts_id(
                crate::tasks::TASK_QUEUE_INSTANCE_ID,
            ))
            .ok()?;
        let payload = serde_json::to_value(super::ready_task::ReadyPayload {
            session_id: session.id,
        })
        .ok()?;
        let partition = session.id.to_string();
        let key = session.readiness_key();
        // In the caller's own tenant, where the session was launched.
        let reached = crate::tasks::core_reached(ctx, ctx.subject_tenant_id()).ok()?;
        match queue
            .enqueue(
                &reached,
                crate::tasks::sdk::NewRun {
                    tenant: ctx.subject_tenant_id(),
                    task_type: super::ready_task::TASK_TYPE,
                    payload,
                    // One probe per session, however many times a launch is
                    // retried: the session id is the natural key.
                    partition_key: Some(&partition),
                    idempotency_key: Some(&key),
                    coalesce_queued: false,
                    // The session is the thing being launched; telling its own
                    // IDE that it is ready would be addressed to a window that
                    // is only there because it already is.
                    notify_workspace_id: None,
                },
            )
            .await
        {
            Ok(run_id) => Some(run_id),
            Err(e) => {
                tracing::warn!(
                    session = %session.id,
                    "studio-session: could not queue the readiness probe ({e:#}) — \
                     the caller will have to ask for the session record itself"
                );
                None
            }
        }
    }
}

/// A launch the organization's limits stopped (ADR-0085 §3, §6): `429
/// resource_exhausted` naming the resource, its limit and its use
/// (`ORGANIZATION_LIMIT_EXHAUSTED`), or `503` when the limits could not be
/// read (`ORGANIZATION_LIMITS_UNAVAILABLE`, fail closed). `None` for any
/// other error.
pub(crate) fn limit_problem(e: &anyhow::Error) -> Option<CanonicalError> {
    use crate::admission::{LimitsUnavailable, Refusal};
    if let Some(refusal) = e.downcast_ref::<Refusal>() {
        let (subject, description) = refusal.violation();
        return Some(
            StudioSessionError::resource_exhausted(refusal.detail())
                .with_quota_violation(subject, description)
                .create(),
        );
    }
    e.downcast_ref::<LimitsUnavailable>().map(|unavailable| {
        CanonicalError::service_unavailable()
            .with_detail(unavailable.detail())
            .create()
    })
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/* ── DTOs ── */

/// One workspace source, mirrored into the canonical `.cf-workspace.toml`.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct RepoSpecDto {
    /// Directory name under the workspace root — `[a-z0-9_-]+`.
    pub name: String,
    /// "git" (cloned on first launch) or "local" (backend-host folder
    /// bind-mounted as ./name).
    pub kind: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// Mount/clone target relative to the workspace root (defaults to name).
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// credstore secret reference with a PAT for private repos. Resolved
    /// server-side; the token value never travels through this API.
    #[serde(default)]
    pub token_ref: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CreateSessionRequest {
    #[serde(default)]
    pub size: Option<String>,
    /// Workspace tenant id the IDE session is for.
    #[schema(value_type = String)]
    pub workspace_id: Uuid,
    /// Existing Studio workspace folder on the backend host (e.g. created by
    /// the Studio CLI) mounted as the workspace root instead of the managed
    /// directory. Its own .cf-workspace.toml is left untouched.
    #[serde(default)]
    pub root_path: Option<String>,
    /// Clone URL of the workspace repository itself (a CLI-created Studio
    /// workspace is a git repo). Cloned into the managed directory on first
    /// launch; ignored when `root_path` is set.
    #[serde(default)]
    pub root_repo_url: Option<String>,
    #[serde(default)]
    pub root_branch: Option<String>,
    /// credstore secret reference with a PAT for the workspace repository.
    #[serde(default)]
    pub root_token_ref: Option<String>,
    /// Sources beyond the project's own. The project's repositories are read
    /// from its config and always cloned; list here only what is not one of
    /// them (a backend-host folder, the gear corpus). One the project already
    /// has is cloned once, as the project's.
    #[serde(default)]
    pub repos: Vec<RepoSpecDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SessionDto {
    pub size: Option<String>,
    pub driver: String,
    pub last_seen_epoch_secs: Option<u64>,
    pub stage: Option<String>,
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub workspace_id: Uuid,
    /// starting | running | stopped
    pub state: String,
    /// Browser URL of the Theia IDE (loopback-published).
    pub url: String,
    pub created_at_epoch_secs: u64,
    /// Source summaries, e.g. "docs (git)", "demo (local)".
    pub sources: Vec<String>,
    /// The `session.await_ready` run probing this session, when one was queued.
    ///
    /// Present only on the answer to a launch: follow it on studio-events and
    /// re-read the session when it succeeds. Absent where `studio-tasks` has no
    /// database — then the caller polls this endpoint as it always did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready_run_id: Option<String>,
    /// The IDE the session runs and what it can do (ADR-0080). Absent for a
    /// session whose IDE this build no longer has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ide: Option<SessionIdeDto>,
}

/// The IDE a session runs (ADR-0080), for a portal deciding what to offer.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SessionIdeDto {
    /// `theia` or `vscode`.
    pub id: String,
    /// What a person calls it.
    pub label: String,
    /// What it can be asked to do (`kits/ide/bridge/protocol.json`,
    /// `capabilities`): a portal does not offer what is not listed.
    pub capabilities: Vec<String>,
}

/// A window's person's own token for the organization's Git space (#1330).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SessionGitTokenDto {
    /// The token, for HTTP Basic as the password. Short-lived: it goes when
    /// the session ends, and at the latest a day after it was made.
    pub token: String,
}

/// The audit action a handed-out Git space token writes.
pub const GIT_TOKEN_ISSUED: &str = "git_token.issued";

inventory::submit! {
    crate::audit::AuditAction {
        gear: "studio-session",
        action: GIT_TOKEN_ISSUED,
        gate: crate::audit::Gate::Noted,
        routes: &["POST /studio-session/v1/sessions/{id}/git-token"],
        detail: &[],
        summary: "A person's own token for the organization's Git space was handed to their IDE window.",
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SessionListDto {
    pub items: Vec<SessionDto>,
}

/// The session as `ctx` reads it: a shared session's URL carries the
/// caller's person ticket (`persons.rs`), which the IDE proxy asks for.
async fn dto_for(svc: &SessionService, ctx: &SecurityContext, s: Session) -> SessionDto {
    let ticket = svc.person_ticket(ctx, &s).await;
    to_dto(svc, s, ticket)
}

fn to_dto(svc: &SessionService, s: Session, ticket: Option<String>) -> SessionDto {
    // The gate token travels once, in the URL the portal embeds: the
    // in-container proxy swaps it for an HttpOnly cookie and redirects to
    // the clean path. Only callers who may read the session get it here. A
    // shared session's URL also names the person it is handed to: the IDE
    // proxy keeps that ticket in a cookie of its own and closes only that
    // person's connections when their access goes (#1311).
    let mut url = if s.session_token.is_empty() {
        svc.session_url(&s)
    } else {
        format!("{}?token={}", svc.session_url(&s), s.session_token)
    };
    if let Some(ticket) = ticket {
        let sep = if url.contains('?') { '&' } else { '?' };
        url = format!("{url}{sep}{}={ticket}", super::persons::TICKET_PARAM);
    }
    let driver = svc.driver_name_of(&s);
    SessionDto {
        size: s.size.map(|size| size.id),
        driver,
        stage: None,
        last_seen_epoch_secs: svc.presence().last_seen(s.id),
        id: s.id,
        workspace_id: s.workspace_id,
        state: s.state.as_str().to_string(),
        url,
        created_at_epoch_secs: s.created_at_epoch_secs,
        sources: s.sources,
        // Only a launch queues a probe; a plain read is not waiting for one.
        ready_run_id: None,
        ide: s.ide.map(|runtime| SessionIdeDto {
            id: runtime.id.to_owned(),
            label: runtime.label.to_owned(),
            capabilities: runtime
                .capability_names()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }),
    }
}

/* ── Handlers ── */

/// 403 `DEVICE_NOT_TRUSTED`: this deployment opens an IDE only from
/// Construct Browser and the request is not from it (`device.rs`). A
/// demo-grade check — the User-Agent it reads is spoofable.
pub(crate) fn device_not_trusted() -> CanonicalError {
    StudioSessionError::permission_denied()
        .with_reason(super::device::DEVICE_NOT_TRUSTED)
        .create()
}

/// The Construct Browser check (`device.rs`) for a request to `svc`.
pub(crate) fn check_device(svc: &SessionService, headers: &HeaderMap) -> ApiResult<()> {
    if super::device::device_allowed(svc.requires_construct_browser(), headers) {
        Ok(())
    } else {
        Err(device_not_trusted())
    }
}

/// Record what a launch knows about its project sources' clones (#1071), in
/// the background and best effort: the launch does not wait on it, and a
/// deployment where studio-artifact-ingest keeps no clone status records
/// nothing.
fn note_launch_clones(
    hub: &ClientHub,
    project_id: Uuid,
    clones: Vec<(String, super::launch_sources::LaunchClone)>,
) {
    use super::launch_sources::LaunchClone;
    use crate::clone_outcomes::{
        CloneChannel, CloneFailure, CloneOutcome, CloneOutcomes, clone_order,
    };

    if clones.iter().all(|(_, c)| *c == LaunchClone::Nothing) {
        return;
    }
    let Ok(outcomes) = hub.get::<dyn CloneOutcomes>() else {
        return;
    };
    // When the launch learnt it, not when the task gets to it: a later
    // launch's news must not be overwritten by this one's.
    let order = clone_order();
    tokio::spawn(async move {
        for (url, clone) in clones {
            let done = match clone {
                LaunchClone::Nothing => continue,
                LaunchClone::Clear => {
                    outcomes
                        .clear_failure(project_id, &url, CloneChannel::IdeSession, order)
                        .await
                }
                LaunchClone::Failed(cause) => {
                    let failed =
                        CloneOutcome::failed(CloneChannel::IdeSession, CloneFailure::new(cause));
                    outcomes
                        .record(project_id, &url, CloneOutcome { order, ..failed })
                        .await
                }
            };
            if let Err(error) = done {
                tracing::warn!(%project_id, error = %format!("{error:#}"), "studio-session: a launch's clone status was not recorded");
            }
        }
    });
}

async fn create_session(
    Extension(ctx): Extension<SecurityContext>,
    Extension(sessions): Extension<Sessions>,
    headers: HeaderMap,
    Json(req): Json<CreateSessionRequest>,
) -> ApiResult<impl IntoResponse> {
    let svc = sessions.get()?;
    // Before anything is read or launched: a browser this deployment does not
    // open IDEs in gets no session to open.
    check_device(svc, &headers)?;
    // The project's own repositories, then what the caller adds that is not
    // one of them (`launch_sources`).
    let planned = super::launch_sources::plan(
        svc.project_git_sources(&ctx, req.workspace_id).await,
        req.repos
            .into_iter()
            .map(|r| super::launch_sources::Planned {
                name: r.name,
                kind: r.kind,
                url: r.url,
                path: r.path,
                target: r.target,
                branch: r.branch,
                token_ref: r.token_ref,
                from_project: false,
                no_token: None,
            })
            .collect(),
    );
    // Map them to specs, resolving per-repo PATs from credstore under the
    // caller's tenant.
    // The project's own sources' tokens are its organization's connections.
    let in_org = svc.in_project_org(&ctx, req.workspace_id).await;
    // The person's own token where a source is in the organization's Git
    // space and the session is theirs alone (#1330): the installation Git
    // then names them on their pushes. In a shared session such a source is
    // marked, and each window's credential helper asks its person's token.
    let personal = if planned
        .iter()
        .any(|r| r.from_project && r.token_ref.is_some())
    {
        svc.person_git_token(&ctx, req.workspace_id, req.size.as_deref())
            .await
    } else {
        None
    };
    let mut repos = Vec::with_capacity(planned.len());
    // What the launch says on the project's Sources tab, by clone URL.
    let mut clones = Vec::new();
    for r in planned {
        let kind = match r.kind.as_str() {
            "git" => RepoKind::Git,
            "local" => RepoKind::Local,
            other => {
                return Err(CanonicalError::internal(format!(
                    "source '{}': unknown kind '{other}' (expected git|local)",
                    r.name
                ))
                .create());
            }
        };
        // A missing/inaccessible secret must not block the launch: public
        // repositories clone fine without it, and a private one fails later
        // with git's own message in the session log.
        let in_space = r.from_project
            && personal.as_ref().is_some_and(|(space_ref, _)| {
                r.token_ref
                    .as_deref()
                    .is_some_and(|t| t.trim() == space_ref.as_str())
            });
        let own = personal
            .as_ref()
            .and_then(|(_, t)| t.clone())
            .filter(|_| in_space);
        let token = match r.token_ref.as_deref().filter(|t| !t.trim().is_empty()) {
            Some(_) if own.is_some() => own.clone(),
            Some(token_ref) => match svc
                .resolve_git_token(
                    if r.from_project { &in_org } else { &ctx },
                    token_ref.trim(),
                )
                .await
            {
                Ok(t) => Some(t),
                Err(e) => {
                    tracing::warn!(
                        source = %r.name,
                        token_ref = %token_ref.trim(),
                        "studio-session: repo token unavailable ({e:#}) — cloning without credentials"
                    );
                    None
                }
            },
            None => None,
        };
        let token_read = r
            .token_ref
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .map(|_| token.is_some());
        if let Some(url) = r.url.clone() {
            clones.push((url, super::launch_sources::launch_clone(&r, token_read)));
        }
        // The token is the person's own: the launch drops it if the session
        // turns out shared.
        let own_token = own.is_some() && token.is_some();
        repos.push(RepoSpec {
            name: r.name,
            kind,
            url: r.url,
            path: r.path,
            target: r.target,
            branch: r.branch,
            token,
            // A shared session's window asks its person's own token.
            person_token: in_space && own.is_none(),
            own_token,
        });
    }
    // Workspace root repository (optional).
    let root_repo = match req
        .root_repo_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(url) => {
            let token = match req
                .root_token_ref
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                Some(token_ref) => match svc.resolve_git_token(&ctx, token_ref).await {
                    Ok(t) => Some(t),
                    Err(e) => {
                        tracing::warn!(
                            token_ref = %token_ref,
                            "studio-session: workspace-root token unavailable ({e:#}) — cloning without credentials"
                        );
                        None
                    }
                },
                None => None,
            };
            Some(RepoSpec {
                name: "workspace-root".to_string(),
                kind: RepoKind::Git,
                url: Some(url.to_string()),
                path: None,
                target: None,
                branch: req.root_branch.clone(),
                token,
                person_token: false,
                own_token: false,
            })
        }
        None => None,
    };

    let (session, existed) = svc
        .create_sized(
            &ctx,
            req.workspace_id,
            req.root_path,
            root_repo,
            repos,
            req.size,
        )
        .await
        .map_err(|e| {
            // A workspace the caller does not reach is not an internal error
            // and not a launch failure: it is the 404 `get_session` and
            // `delete_session` already answer, for the reason they answer it —
            // naming the difference between "not yours" and "not there" would
            // be telling somebody it exists.
            if let Some(refused) = e.downcast_ref::<NotReachable>() {
                return StudioSessionError::not_found("Workspace not found")
                    .with_resource(refused.workspace_id.to_string())
                    .create();
            }
            // Terms to accept first (ADR-0081 §3): the caller reaches the
            // workspace, so saying why is no leak.
            if let Some(pending) = e.downcast_ref::<TermsPending>() {
                return StudioSessionError::failed_precondition()
                    .with_precondition_violation(
                        "terms".to_owned(),
                        pending.to_string(),
                        "TERMS_NOT_ACCEPTED",
                    )
                    .create();
            }
            if e.is::<super::service::SizeUnavailable>() {
                return StudioSessionError::failed_precondition()
                    .with_precondition_violation(
                        "size".to_owned(),
                        "Choose an available session size".to_owned(),
                        "SESSION_SIZE_UNAVAILABLE",
                    )
                    .create();
            }
            // Closed session egress guaranteed and not in place (#1224): the
            // installation's fault, which clears when its operator applies
            // the policy; 503 with what to fix, never a session let out.
            if e.is::<super::service::EgressNotClosed>() {
                return CanonicalError::service_unavailable()
                    .with_detail(format!(
                        "IDE sessions are off: {e}. The operator applies the session egress \
                         policy (Helm backend.sessions.networkPolicy.mode: closed)."
                    ))
                    .create();
            }
            // The organization's limits (ADR-0085): reached, or unreadable.
            if let Some(problem) = limit_problem(&e) {
                return problem;
            }
            // The runtime this launch was routed to is off or misconfigured
            // (ADR-0096 amendment): only its launches are refused, and the
            // reason says what the platform administrator fixes.
            if let Some(off) = e.downcast_ref::<super::driver::RuntimeUnavailable>() {
                return CanonicalError::service_unavailable()
                    .with_detail(format!("{off}"))
                    .create();
            }
            match e.downcast_ref::<NoCapacity>() {
                // A full namespace is not an internal error: nothing is broken,
                // the caller did nothing wrong, and it clears when a session
                // ends or an operator raises the quota. 503 says exactly that,
                // and the detail names the quota so the person reading it knows
                // what to raise instead of opening the backend's logs to find
                // out.
                Some(no_room) => CanonicalError::service_unavailable()
                    .with_detail(format!(
                        "no capacity for an IDE session right now: {}. \
                         Close a running session, or raise the namespace quota.",
                        no_room.detail
                    ))
                    .create(),
                None => CanonicalError::internal(format!("session launch failed: {e:#}")).create(),
            }
        })?;
    let status = if existed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    // A session already running cloned nothing now.
    if !existed {
        note_launch_clones(&sessions.hub, req.workspace_id, clones);
    }
    // A running session needs no probe (`create` has probed a reused one); one
    // that is starting gets a run, so it comes up whether or not the caller
    // stays to watch.
    let ready_run_id = if session.state.as_str() == "starting" {
        sessions.watch_until_ready(&ctx, &session).await
    } else {
        None
    };
    let mut dto = dto_for(svc, &ctx, session).await;
    dto.ready_run_id = ready_run_id.map(|id| id.to_string());
    Ok((status, Json(dto)))
}

#[toolkit_macros::api_dto(response)]
struct SessionSizesDto {
    items: Vec<serde_json::Value>,
}

async fn session_sizes(
    Extension(ctx): Extension<SecurityContext>,
    Extension(sessions): Extension<Sessions>,
    Path(id): Path<Uuid>,
) -> ApiResult<JsonBody<SessionSizesDto>> {
    let svc = sessions.get()?;
    if !svc.may_reach(&ctx, id).await {
        return Err(StudioSessionError::not_found("Workspace not found")
            .with_resource(id.to_string())
            .create());
    }
    Ok(Json(SessionSizesDto {
        items: svc
            .sizes(&ctx, id)
            .await
            .into_iter()
            .map(|size| serde_json::json!(size))
            .collect(),
    }))
}

async fn list_sessions(
    Extension(ctx): Extension<SecurityContext>,
    Extension(sessions): Extension<Sessions>,
) -> ApiResult<JsonBody<SessionListDto>> {
    // List degrades gracefully: no driver = no sessions (portal keeps working).
    let Some(svc) = sessions.service.as_ref() else {
        return Ok(Json(SessionListDto { items: Vec::new() }));
    };
    let mut items = Vec::new();
    for s in svc.list(&ctx).await {
        items.push(dto_for(svc, &ctx, s).await);
    }
    Ok(Json(SessionListDto { items }))
}

async fn get_session(
    Extension(ctx): Extension<SecurityContext>,
    Extension(sessions): Extension<Sessions>,
    Path(id): Path<Uuid>,
) -> ApiResult<JsonBody<SessionDto>> {
    let svc = sessions.get()?;
    let session = svc.get(&ctx, id).await.ok_or_else(|| {
        StudioSessionError::not_found("Session not found")
            .with_resource(id.to_string())
            .create()
    })?;
    let mut dto = dto_for(svc, &ctx, session).await;
    if dto.state == "starting" {
        dto.stage = svc.launch_stage(id).await.map(|s| s.as_str().to_owned());
    }
    Ok(Json(dto))
}

async fn session_git_token(
    Extension(ctx): Extension<SecurityContext>,
    Extension(sessions): Extension<Sessions>,
    Path(id): Path<Uuid>,
) -> ApiResult<JsonBody<SessionGitTokenDto>> {
    let svc = sessions.get()?;
    let (token, org) = svc.session_git_token(&ctx, id).await.ok_or_else(|| {
        StudioSessionError::not_found("No Git space token for this session")
            .with_resource(id.to_string())
            .create()
    })?;
    crate::audit::Audit::new(Arc::clone(&sessions.hub))
        .note(
            &ctx,
            crate::audit::AuditEvent::new(&ctx, org, "studio-session", GIT_TOKEN_ISSUED)
                .on(id.to_string()),
        )
        .await;
    Ok(Json(SessionGitTokenDto { token }))
}

async fn delete_session(
    Extension(ctx): Extension<SecurityContext>,
    Extension(sessions): Extension<Sessions>,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let svc = sessions.get()?;
    let removed = svc
        .stop(&ctx, id)
        .await
        .map_err(|e| CanonicalError::internal(format!("session stop failed: {e:#}")).create())?;
    if !removed {
        return Err(StudioSessionError::not_found("Session not found")
            .with_resource(id.to_string())
            .create());
    }
    Ok(StatusCode::NO_CONTENT)
}

/* ── Routes ── */

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Option<Arc<SessionService>>,
    hub: Arc<ClientHub>,
) -> Router {
    router = OperationBuilder::get("/studio-session/v1/workspaces/{id}/sizes")
        .operation_id("studio_session.list_session_sizes")
        .summary("Session sizes available in a workspace")
        .description(
            "The configured sizes that the organization may use. Capacity is reserved at launch.",
        )
        .tag("StudioSessions")
        .authenticated()
        .require_license_features::<License>([])
        .handler(session_sizes)
        .json_response_with_schema::<SessionSizesDto>(openapi, StatusCode::OK, "Sizes")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-session/v1/sessions")
        .operation_id("studio_session.create_session")
        .summary("Launch (or reuse) an IDE session for a workspace")
        .description(
            "Starts a per-workspace IDE container. Idempotent per workspace: \
             an existing non-stopped session is returned with 200.",
        )
        .tag("StudioSessions")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<CreateSessionRequest>(openapi, "Session parameters")
        .handler(create_session)
        .json_response_with_schema::<SessionDto>(openapi, StatusCode::CREATED, "Session created")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-session/v1/sessions")
        .operation_id("studio_session.list_sessions")
        .summary("List IDE sessions of the caller's tenant")
        .description(
            "Returns the IDE sessions of the caller's tenant as the runtime \
             currently has them, so a session another replica launched is listed \
             too.",
        )
        .tag("StudioSessions")
        .authenticated()
        .require_license_features::<License>([])
        .handler(list_sessions)
        .json_response_with_schema::<SessionListDto>(openapi, StatusCode::OK, "Sessions")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-session/v1/sessions/{id}")
        .operation_id("studio_session.get_session")
        .summary("Get one IDE session (state refreshes to running when ready)")
        .description(
            "Returns one session. A session still starting is promoted to \
             `running` here, once its port accepts a connection — the runtime \
             reports a container as up well before the IDE answers.",
        )
        .tag("StudioSessions")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Session id")
        .handler(get_session)
        .json_response_with_schema::<SessionDto>(openapi, StatusCode::OK, "Session")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-session/v1/sessions/{id}/git-token")
        .operation_id("studio_session.create_git_token")
        .summary("The caller's own token for the organization's Git space in a session")
        .description(
            "Hands the caller's own short-lived token for the Git space of the session's \
             organization, for the session's credential helper, which asks it through the \
             caller's IDE window: the installation Git then names the caller on their pushes. \
             Only for a person who may reach the session; 404 when the session has no Git \
             space or the providing kit has no personal accounts.",
        )
        .tag("StudioSessions")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Session id")
        .handler(session_git_token)
        .json_response_with_schema::<SessionGitTokenDto>(openapi, StatusCode::OK, "Token")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-session/v1/sessions/{id}")
        .operation_id("studio_session.delete_session")
        .summary("Stop and remove an IDE session")
        .description(
            "Stops the session's container and removes it. The workspace's files \
             are unaffected; a later launch starts a fresh session for the same \
             workspace.",
        )
        .tag("StudioSessions")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Session id")
        .handler(delete_session)
        .no_content_response(StatusCode::NO_CONTENT, "Session stopped and removed")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // Browser → session reverse proxy (Kubernetes driver). These are `.anonymous().exposed()`
    // on purpose: the browser opens the IDE in an iframe with no platform token,
    // so the api-gateway must NOT auth-gate them — the session container's own
    // 256-bit gate (?token -> cookie) is the auth (see proxy.rs). `.anonymous().exposed()`
    // (vs a raw route) is what lands the path in the gateway's public-route set;
    // a raw route is still caught by require_auth_by_default and 401s. The
    // handler mounts as a plain `get`/`post`, so the WebSocket upgrade passes
    // through untouched. Theia loads at the trailing-slash root and every asset/
    // WS path under it; GET carries the page + WS upgrade, POST the RPC services.
    for (method, is_root) in [(true, true), (true, false), (false, true), (false, false)] {
        let (path, tag) = if is_root {
            ("/studio-session/v1/ide/{id}/", "ide-root")
        } else {
            ("/studio-session/v1/ide/{id}/{*rest}", "ide-asset")
        };
        let base = if method {
            OperationBuilder::get(path)
        } else {
            OperationBuilder::post(path)
        };
        let op = base
            .operation_id(format!(
                "studio_session.ide_proxy.{}.{}",
                if method { "get" } else { "post" },
                tag
            ))
            .summary("Reverse proxy to a Kubernetes IDE session")
            .description(
                "Proxies the browser to a Kubernetes session's Service, HTTP and \
                 the WebSocket upgrade alike. A session Pod has no ingress of its \
                 own; the session container's own gate token is the credential, \
                 which is why this route is anonymous to the platform. A shared \
                 session also needs the person ticket its URL carries \
                 (`studio_person`, kept in a cookie): 403 `PERSON_TICKET_REQUIRED` \
                 without one, `PERSON_CUT_OFF` for a person whose access went \
                 (#1311).",
            )
            .tag("StudioSessions")
            .anonymous()
            .exposed();
        router = if is_root {
            op.handler(super::proxy::ide_proxy_root)
                .text_response(StatusCode::OK, "IDE session stream", "text/html")
                .register(router, openapi)
        } else {
            op.handler(super::proxy::ide_proxy_rest)
                .text_response(StatusCode::OK, "IDE session stream", "text/html")
                .register(router, openapi)
        };
    }

    router.layer(Extension(Sessions { service, hub }))
}

#[cfg(test)]
#[path = "rest_tests.rs"]
mod tests;
