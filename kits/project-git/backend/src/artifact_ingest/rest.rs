//! REST surface for artifact ingest.
//!
//! `POST /studio-artifact-ingest/v1/sync` enqueues a background sync (issues,
//! pull requests and files) and answers `202` with a `run_id`.
//!
//! The sync is an `artifact.ingest` run on `studio-tasks`:
//! `GET /studio-tasks/v1/runs/{run_id}` is how it is polled (its
//! `result` carries the counts per phase), and the sync survives the process
//! that accepted it. This gear used to answer the same poll a second time
//! under its own path.

use std::sync::Arc;

use axum::extract::Query;
use axum::http::HeaderMap;
use axum::{Extension, Router};
use serde_json::Value;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::graph::{NodePageQuery, PageStart};
use super::ingest_task::{IngestPayload, TASK_TYPE};
use super::read_access;
use super::service::{IngestService, KeptRepo, ProjectArtifact};
use studio_kit_ports::pagination::{PageQuery, page_of};

/// Errors attributable to an artifact-ingest resource (e.g. an unknown task).
/// Five tokens in the segment (`vendor.package.namespace.type.vN`); `_` is the
/// empty namespace slot.
#[resource_error(gts_id!("cf.studio._.artifact_ingest.v1~"))]
pub struct StudioArtifactIngestError;

/// The domain model's resource, which a type not in use is answered as
/// (`studio-domain-model`'s own, as the core's `absence_problem` says it).
#[resource_error(gts_id!("cf.studio._.domain_model.v1~"))]
struct StudioDomainModelError;

/// A type not in use here, answered as the domain model answers it
/// (ADR-0070 §4, Amendment 1): a write to a dormant type is a failed
/// precondition whose violation carries `DOMAIN_TYPE_DORMANT` and names the
/// kit; a type not installed is a not-found whose resource is
/// `DOMAIN_TYPE_NOT_INSTALLED:<kit>`. The core's, as this kit's crate needs
/// it (#1201).
pub(super) fn absence_problem(absence: &studio_kit_ports::model::TypeAbsence) -> CanonicalError {
    use studio_kit_ports::model::{DOMAIN_TYPE_DORMANT, DOMAIN_TYPE_NOT_INSTALLED, TypeAbsence};
    match absence {
        TypeAbsence::Dormant { kit, .. } => StudioDomainModelError::failed_precondition()
            .with_precondition_violation(kit.clone(), absence.to_string(), DOMAIN_TYPE_DORMANT)
            .create(),
        TypeAbsence::NotInstalled { kit, .. } => {
            StudioDomainModelError::not_found(absence.to_string())
                .with_resource(format!("{DOMAIN_TYPE_NOT_INSTALLED}:{kit}"))
                .create()
        }
    }
}

/// An account key as the identity gear keeps it: trimmed and lowercased.
pub(super) fn normalize_key(value: &str) -> String {
    value.trim().to_lowercase()
}

/// Service handle, plus the hub the sync routes resolve the task queue
/// through.
#[derive(Clone)]
pub struct Ingest {
    /// `None` = the gear booted without any connector driver linked; the route
    /// stays mounted and answers 503 with the reason.
    service: Option<Arc<IngestService>>,
    /// Resolved per request rather than held: a sync is a run now, and both the
    /// enqueue and the poll endpoint read through here — lazily, so this gear
    /// does not care whether `studio-tasks` initialized first.
    hub: Arc<ClientHub>,
}

impl Ingest {
    pub fn new(service: Option<Arc<IngestService>>, hub: Arc<ClientHub>) -> Self {
        Self { service, hub }
    }

    fn get(&self) -> ApiResult<&Arc<IngestService>> {
        self.service.as_ref().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail(
                    "artifact ingest is not available in this deployment \
                     (no connector driver plugin is registered)",
                )
                .create()
        })
    }

    /// What each ingested file was decided to be called, for the feed.
    ///
    /// Best-effort by design and by signature: it answers a map, empty when
    /// the documents gear is not here or the project's parent cannot be
    /// resolved. A feed reading by path is worse than one reading by name and
    /// very much better than no feed.
    async fn binding_names(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> std::collections::HashMap<String, String> {
        let Ok(id) = uuid::Uuid::parse_str(project_id.trim()) else {
            return std::collections::HashMap::new();
        };
        let Ok(names) = self
            .hub
            .get::<dyn studio_kit_ports::documents::BindingNames>()
        else {
            return std::collections::HashMap::new();
        };
        names.names_for(ctx, id).await.unwrap_or_default()
    }

    fn queue(&self) -> ApiResult<Arc<dyn studio_kit_ports::tasks::TaskQueue>> {
        self.hub
            .get_scoped::<dyn studio_kit_ports::tasks::TaskQueue>(&ClientScope::gts_id(
                studio_kit_ports::tasks::TASK_QUEUE_INSTANCE_ID,
            ))
            .map_err(|_| {
                CanonicalError::service_unavailable()
                    .with_detail(
                        "repository syncs are not available in this deployment \
                         (studio-tasks has no database configured)",
                    )
                    .create()
            })
    }
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SyncRequest {
    /// Driver key: `github` (gitlab/bitbucket land as drivers implement them).
    pub provider: String,
    /// Installation root; omitted = the provider's default.
    #[serde(default)]
    pub base_url: Option<String>,
    /// credstore reference holding the connector token.
    pub secret_ref: String,
    /// Namespaced repository path, e.g. `org/repo`.
    pub repo_full_path: String,
    /// RFC 3339 lower bound for incremental sync (optional).
    #[serde(default)]
    pub since: Option<String>,
    /// Workspace tenant this repo belongs to (the parent of `project_id`).
    /// Tagged onto every stored node so a workspace-level graph can show every
    /// project's artifacts. Omitted = not scoped to a workspace.
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Project tenant this repo belongs to. Tagged onto every stored node so a
    /// project-level graph shows only its own artifacts, and used (in
    /// preference to `workspace_id`) to locate the IDE's shared checkout —
    /// `{workspaces_root}/{project_id}/{repo_dir}` — so ingest reads the same
    /// clone the IDE opened instead of cloning its own. Omitted = fall back to
    /// `workspace_id`, then own-clone / tree API.
    #[serde(default)]
    pub project_id: Option<String>,
    /// Directory name of this repo under the checkout root (the source's
    /// `target`, or its `name`). Pairs with `project_id`/`workspace_id`.
    #[serde(default)]
    pub repo_dir: Option<String>,
}

/// Acknowledgement that a sync was accepted and is running in the background.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SyncEnqueued {
    /// The studio-tasks run doing the sync: poll `GET /studio-tasks/v1/runs/{run_id}`
    /// for the outcome; its `result` carries the counts as they tick up.
    pub run_id: String,
    /// `queued` at enqueue time.
    pub status: String,
}

/// One repository a reconcile keeps — the same pair a sync of it is sent.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AttachedRepo {
    /// credstore reference of the connection the repository is attached
    /// through (the sync's `secret_ref`).
    pub secret_ref: String,
    /// Namespaced repository path, e.g. `org/repo`.
    pub repo_full_path: String,
}

/// Which attachment scope to reconcile, and what it has attached now.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ReconcileRequest {
    /// Same meaning as on [`SyncRequest`]: the scope a sync stamps is the
    /// project when one is named, else the workspace.
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    /// Every repository the scope has attached now. Any other repository
    /// synced into the scope is forgotten, with everything synced from it.
    pub keep: Vec<AttachedRepo>,
}

/// The source of a project to detach.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct DetachSourceRequest {
    /// The source's clone URL, as the project's config lists it. Matched by
    /// the repository it names: scheme, credentials, a trailing slash, `.git`
    /// and case do not count.
    pub clone_url: String,
}

/// A detach accepted: the run that does it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourceDetachQueued {
    /// The `artifact.source_detach` run: poll `GET /studio-tasks/v1/runs/{run_id}`.
    /// Its `result` says whether the source was taken out of the config and
    /// what was forgotten (`unlisted`, `pruned`, `kept_attached`).
    pub run_id: String,
    /// `queued` when it was accepted.
    pub status: String,
}

/// What a reconcile forgot.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ReconcileResponse {
    /// Repository nodes forgotten.
    pub repos: usize,
    /// Issues, pull requests, files, comments and commits forgotten with them.
    pub nodes: usize,
    /// Document bindings dropped for those files.
    pub bindings: usize,
}

#[derive(Debug, serde::Deserialize)]
pub struct NodesQuery {
    /// Filter to one artifact type by its full GTS id
    /// (`gts.cf.studio.artifact.issue.v1~`); the bare leaf (`issue`) also works.
    /// Omitted = the four first-class artifacts (repo, file, issue,
    /// pull_request).
    #[serde(default)]
    pub r#type: Option<String>,
    /// Tenant scope: keep only nodes whose `workspace_id` OR `project_id`
    /// equals this. Pass a workspace tenant to see every project under it, or a
    /// project tenant to see just that project. Omitted = no scoping.
    #[serde(default)]
    pub scope: Option<String>,
    /// Filter to one repository — the repo node's instance id (the `repo`
    /// field carried by issue/pull_request/file/comment/commit nodes).
    #[serde(default)]
    pub repo: Option<String>,
    /// Filter to the nodes about one document — the `subject` a
    /// `spec_finding` carries (a file node id, or `studio-doc:<id>`). The IDE
    /// asks this for the document on screen instead of reading every finding
    /// in the project.
    #[serde(default)]
    pub subject: Option<String>,
    /// Sort order: `updated` (newest `updated_at` first) or the default stable
    /// order by instance id.
    #[serde(default)]
    pub sort: Option<String>,
    /// Case-insensitive substring search over title / author / path / number.
    /// Applied before pagination, so `total` reflects the matches.
    #[serde(default)]
    pub q: Option<String>,
    /// Zero-based offset for classic paginator pagination (page = offset/limit).
    /// Takes precedence over `cursor` when both are present.
    #[serde(default)]
    pub offset: Option<usize>,
    /// Opaque continuation cursor returned by the preceding response (legacy;
    /// `offset` is preferred).
    #[serde(default)]
    pub cursor: Option<String>,
    /// Number of nodes to return. Defaults to 50 and is capped at 200.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, serde::Deserialize)]
pub struct EdgesQuery {
    /// Tenant scope (see [`NodesQuery::scope`]): keep only edges whose both
    /// endpoints are in-scope nodes. Omitted = every relation.
    #[serde(default)]
    pub scope: Option<String>,
    /// `?offset=&limit=` — see [`studio_kit_ports::pagination`]. A client that lays the
    /// whole graph out (the portal, the IDE graph widget) walks the pages.
    #[serde(flatten)]
    pub page: PageQuery,
}

/// True when a node's `value` is inside `scope` — i.e. its `workspace_id` or
/// its `project_id` equals `scope`. Used to keep a project's (or workspace's)
/// graph to its own artifacts. A `None` scope admits everything.
pub(super) fn node_in_scope(value: &Value, scope: Option<&str>) -> bool {
    let Some(scope) = scope else {
        return true;
    };
    let obj = match value.as_object() {
        Some(o) => o,
        None => return false,
    };
    let matches = |key: &str| obj.get(key).and_then(Value::as_str) == Some(scope);
    matches("workspace_id") || matches("project_id")
}

/// One ingested artifact node.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct ArtifactNodeDto {
    /// GTS type id, e.g. `gts.cf.studio.artifact.issue.v1~`.
    pub type_id: String,
    /// Deterministic instance id (uuid5 of a stable key).
    pub instance_id: String,
    /// The normalized artifact payload.
    #[schema(value_type = Object)]
    pub value: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ArtifactNodeListResponse {
    pub nodes: Vec<ArtifactNodeDto>,
    /// Total number of artifacts matching the type/scope filter across every
    /// page, so a caller can show "N of M" without walking the whole cursor.
    pub total: u32,
    /// Present when another page is available. Pass it as `cursor` unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// One relation between two artifact nodes, endpoints addressed by instance id.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ArtifactEdgeDto {
    /// GTS relation type id, e.g. `gts.cf.studio.rel.modifies.v1~`.
    pub type_id: String,
    /// Instance id of the source node.
    pub from: String,
    /// Instance id of the target node.
    pub to: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ArtifactEdgeListResponse {
    pub edges: Vec<ArtifactEdgeDto>,
    /// Relations matching the scope filter across every page, so a caller
    /// laying out the whole graph knows how many pages to walk: another page
    /// exists exactly when `offset + edges.len() < total`.
    pub total: u32,
}

/// One spec-quality finding to persist (portal-parsed from a detector result).
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct QualityFindingDto {
    /// `bloat` | `traceability` | `leak` | `purpose`.
    pub detector: String,
    /// Instance id of the document node the finding is about.
    pub subject: String,
    /// Document path/name, for display.
    #[serde(default)]
    pub path: Option<String>,
    /// Verdict/severity label (detector-specific).
    #[serde(default)]
    pub severity: Option<String>,
    /// One-line human summary of the finding.
    #[serde(default)]
    pub summary: Option<String>,
    /// Optional numeric score (e.g. duplication ratio).
    #[serde(default)]
    pub score: Option<f64>,
    /// The raw detector detail object, stored verbatim.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub details: Value,
}

/// A derived relation between two document nodes (endpoints by instance id).
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct QualityLinkDto {
    pub from: String,
    pub to: String,
}

/// Batch of spec-quality results to materialize into the graph.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct QualityFindingsRequest {
    #[serde(default)]
    pub findings: Vec<QualityFindingDto>,
    /// Bloat near-duplicate pairs → `duplicates` edges.
    #[serde(default)]
    pub duplicates: Vec<QualityLinkDto>,
    /// Traceability links → `traces_to` edges.
    #[serde(default)]
    pub traces: Vec<QualityLinkDto>,
    /// Workspace tenant these findings belong to — tagged onto each finding
    /// node so it survives a workspace-level graph scope (see the `scope` param
    /// on `/nodes`). Omitted = the findings are unscoped.
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Project tenant these findings belong to — tagged onto each finding node
    /// so it survives a project-level graph scope. Omitted = workspace-only.
    #[serde(default)]
    pub project_id: Option<String>,
}

/// Count of graph objects upserted.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct QualityFindingsResponse {
    pub nodes: u32,
    pub edges: u32,
}

/// A search over the artifact graph. Semantic (hybrid) when an embedder is
/// wired, lexical otherwise — the request shape is the same either way.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SearchRequest {
    /// Free-text query.
    pub text: String,
    /// Maximum matches (default 20, capped at 200).
    #[serde(default)]
    pub limit: Option<u32>,
}

/// A durable file-storage reference. Artifact Graph stores this metadata, not
/// the object bytes.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ArtifactObjectRefRequest {
    pub storage: String,
    pub file_id: String,
    pub version_id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub checksum: Option<String>,
}

/// A manually-added or Studio-generated project file to register in the graph.
/// Its bytes must already be available through file-storage.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ManualFileRequest {
    /// Organization owning the workspace/project hierarchy.
    pub organization_id: String,
    /// Workspace tenant this file belongs to (the parent of `project_id`).
    /// Tagged onto the node so a workspace-level graph shows it. Also keys the
    /// node's identity, so re-uploading the same name upserts.
    pub workspace_id: String,
    /// Project tenant this file belongs to. Tagged onto the node so a
    /// project-level graph shows only its own files. Omitted = workspace-only.
    #[serde(default)]
    pub project_id: String,
    /// `manual` for a user upload, `generated` for Studio-produced output.
    pub origin: String,
    /// File name or relative path.
    pub path: String,
    pub size: u64,
    /// Reference returned by file-storage after the signed upload finalized.
    pub object_ref: ArtifactObjectRefRequest,
}

/// The stored file node's id.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ManualFileResponse {
    pub instance_id: String,
}

async fn sync(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    headers: HeaderMap,
    Json(req): Json<SyncRequest>,
) -> ApiResult<(StatusCode, JsonBody<SyncEnqueued>)> {
    let idempotency_key = crate::idempotency::key(&headers)?;
    let svc = ingest.get()?;
    let queue = ingest.queue()?;

    let provider = req.provider.trim().to_string();
    let secret_ref = req.secret_ref.trim().to_string();
    let repo_full_path = req.repo_full_path.trim().to_string();
    if repo_full_path.is_empty() {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_constraint("repo_full_path must not be empty")
            .create());
    }
    let trimmed = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let workspace_id = trimmed(req.workspace_id.as_deref());
    let project_id = trimmed(req.project_id.as_deref());

    // Only the organization's own token reads its repositories
    // (`connectors::sdk::ownership`): refused here, with the reason, rather
    // than in a run nobody is watching. The run checks again per attempt.
    let caller = ctx.subject_tenant_id();
    let tenant = sync_tenant(project_id.as_deref(), workspace_id.as_deref(), caller)?;
    if let Err(refused) = svc
        .ensure_token_owned(&ctx, caller, tenant, &secret_ref)
        .await
    {
        tracing::warn!(%tenant, repo = %repo_full_path, %refused, "studio-artifact-ingest: a sync named a token the organization does not hold; refused");
        return Err(token_refused(&refused));
    }

    // Resolved here and thrown away: the run resolves its own token per attempt
    // (a queue row is no place for one). What this call is for is the errors —
    // a malformed reference, or a credstore that cannot answer — which belong
    // on this request rather than in a run that dead-letters where nobody is
    // looking.
    //
    // A reference that resolves to nothing is deliberately NOT one of them. A
    // public repository syncs and clones without credentials, and answering 500
    // because a token is missing refuses work that would have succeeded — it is
    // how this environment ended up with a Specs tab that could not scan a
    // public repo. The run logs that it is unauthenticated; a private
    // repository still fails, at the provider, with the provider's reason.
    if svc
        .resolve_token(&ctx, &secret_ref)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        .is_none()
    {
        tracing::warn!(
            secret_ref = %secret_ref,
            repo = %repo_full_path,
            "studio-artifact-ingest: no readable token — the sync will run without credentials"
        );
    }

    // Filed under the project's organization, where the sync writes and the
    // organization's Background work lists it; never the caller's home, which
    // for a platform administrator is the root. The caller must reach the
    // project; they stay the run's `requested_by`.
    let reached = svc
        .run_tenant(&ctx, project_id.as_deref().or(workspace_id.as_deref()))
        .await
        .map_err(|e| scope_not_found(tenant, &e))?;
    let org = reached.tenant();
    let run = IngestPayload {
        provider,
        base_url: trimmed(req.base_url.as_deref()),
        secret_ref,
        repo_full_path,
        since: trimmed(req.since.as_deref()),
        workspace_id,
        project_id: project_id.clone(),
        repo_dir: trimmed(req.repo_dir.as_deref()),
        organization_id: Some(org),
        requested_in: Some(caller),
    };
    let partition_key = run.partition_key();
    let payload = serde_json::to_value(run)
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;

    let run_id = queue
        .enqueue(
            &reached,
            studio_kit_ports::tasks::NewRun {
                tenant: org,
                task_type: TASK_TYPE,
                payload,
                partition_key: Some(&partition_key),
                idempotency_key: idempotency_key.as_deref(),
                coalesce_queued: true,
                // A sync is the long job someone waits for, and the project it
                // was asked for is the session they are waiting in. A
                // workspace-scoped sync addresses nobody: a workspace tenant is
                // not a session, and guessing one would notify a window that
                // has nothing to do with this.
                notify_workspace_id: project_id.as_deref().and_then(|p| Uuid::parse_str(p).ok()),
            },
        )
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;

    Ok((
        StatusCode::ACCEPTED,
        Json(SyncEnqueued {
            run_id: run_id.to_string(),
            status: "queued".to_string(),
        }),
    ))
}

/// The tenant a sync is for: its project, else its workspace, else the
/// caller's own tenant.
fn sync_tenant(
    project_id: Option<&str>,
    workspace_id: Option<&str>,
    caller: Uuid,
) -> Result<Uuid, CanonicalError> {
    match project_id.or(workspace_id) {
        None => Ok(caller),
        Some(id) => Uuid::parse_str(id).map_err(|_| {
            StudioArtifactIngestError::invalid_argument()
                .with_constraint("project_id and workspace_id are tenant ids")
                .create()
        }),
    }
}

/// A project or workspace the caller does not reach (or whose organization
/// cannot be read), as the API says it: 404, "not yours" and "not there"
/// being one answer.
fn scope_not_found(scope: Uuid, e: &anyhow::Error) -> CanonicalError {
    StudioArtifactIngestError::not_found(format!("{e:#}"))
        .with_resource(scope.to_string())
        .create()
}

/// A sync refused for its token, as the API says it (400
/// `CONNECTION_NOT_OWNED`).
fn token_refused(refused: &super::service::TokenRefused) -> CanonicalError {
    use studio_kit_ports::connectors::CONNECTION_NOT_OWNED;
    let subject = match refused {
        super::service::TokenRefused::NotOwned(n) => format!("connection:{}", n.holder),
        super::service::TokenRefused::Unknown => "secret_ref".to_owned(),
    };
    StudioArtifactIngestError::failed_precondition()
        .with_precondition_violation(subject, refused.to_string(), CONNECTION_NOT_OWNED)
        .create()
}

// ── Builds (ADR-0045 phases 2 and 3) ─────────────────────────────────────────

/// One report of a build the IDE ran: its start, or its end.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct BuildReportRequest {
    /// The IDE's id for the build, the same at its start and its end: 8 to 64
    /// letters, digits and hyphens.
    pub build_id: String,
    /// `desktop` | `session`.
    pub r#where: String,
    /// `build` (default) | `run`.
    #[serde(default)]
    pub action: Option<String>,
    /// `running` | `passed` | `failed` | `cancelled`.
    pub status: String,
    #[serde(default)]
    pub product: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    /// `owner/repo` of the repository the product lives in.
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// The `product.lock` hash.
    #[serde(default)]
    pub lock_hash: Option<String>,
    /// RFC 3339; the server's clock when absent from a start.
    #[serde(default)]
    pub started_at: Option<String>,
    /// RFC 3339; the server's clock when absent from an end.
    #[serde(default)]
    pub finished_at: Option<String>,
    /// The first error, when it failed.
    #[serde(default)]
    pub failure: Option<String>,
    /// The step it failed in.
    #[serde(default)]
    pub failure_step: Option<String>,
    /// The images it built.
    #[serde(default)]
    pub outputs: Vec<String>,
    /// The images it published, by application (ADR-0048 §4).
    #[serde(default)]
    pub images: Vec<BuildImageItem>,
    /// The chart it published, `oci://…`, and its version.
    #[serde(default)]
    pub chart_ref: Option<String>,
    #[serde(default)]
    pub chart_version: Option<String>,
    /// The revision of the product description it was built with, which
    /// Studio keeps (ADR-0053 §2).
    #[serde(default)]
    pub description_revision: Option<i64>,
}

/// One image a build published.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct BuildImageItem {
    pub app: String,
    /// With its registry and tag (and digest, when known).
    pub image: String,
}

/// What Build asks CI for.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct BuildDispatchRequest {
    /// `owner/repo`: one of the project's repositories. Default: the
    /// project's build workflow's.
    #[serde(default)]
    pub repo: Option<String>,
    /// The workflow's file (`build.yml`) or id. Default: the project's build
    /// workflow.
    #[serde(default)]
    pub workflow: Option<String>,
    /// Branch or tag. Default: the repository's branch in the project, else
    /// its default branch.
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
}

/// Where Build started a run.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildDispatchedDto {
    pub repo: String,
    pub workflow: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
}

fn build_problem(e: super::builds::BuildRefusal) -> CanonicalError {
    use super::builds::BuildRefusal;
    match e {
        BuildRefusal::Invalid(why) => StudioArtifactIngestError::invalid_argument()
            .with_constraint(why)
            .create(),
        BuildRefusal::NotFound(why) => StudioArtifactIngestError::not_found(why)
            .with_resource("build".to_owned())
            .create(),
        BuildRefusal::Finished(why) => StudioArtifactIngestError::failed_precondition()
            .with_precondition_violation("build".to_owned(), why, "BUILD_FINISHED")
            .create(),
        BuildRefusal::NotOwned(n) => StudioArtifactIngestError::failed_precondition()
            .with_precondition_violation(
                format!("connection:{}", n.holder),
                n.to_string(),
                studio_kit_ports::connectors::CONNECTION_NOT_OWNED,
            )
            .create(),
        BuildRefusal::Provider(why) => StudioArtifactIngestError::failed_precondition()
            .with_precondition_violation("ci".to_owned(), why, "CI_REFUSED")
            .create(),
        BuildRefusal::NeedsApproval(why) => StudioArtifactIngestError::failed_precondition()
            .with_precondition_violation(
                "output".to_owned(),
                why,
                super::download_gate::DOWNLOAD_NEEDS_APPROVAL,
            )
            .create(),
        BuildRefusal::Internal(e) => CanonicalError::internal(format!("{e:#}")).create(),
    }
}

/// `?project_id=` of the build routes: the project the build belongs to.
#[derive(Debug, serde::Deserialize)]
pub struct BuildQuery {
    pub project_id: String,
}

impl BuildQuery {
    fn project(&self) -> ApiResult<Uuid> {
        Uuid::parse_str(self.project_id.trim()).map_err(|_| {
            StudioArtifactIngestError::invalid_argument()
                .with_field_violation("project_id", "must name a project".to_owned(), "INVALID")
                .create()
        })
    }
}

/// The project's workspace, read as the caller: `None` (404) when the caller
/// does not reach the project.
async fn reachable_project(
    ingest: &Ingest,
    ctx: &SecurityContext,
    project_id: Uuid,
) -> ApiResult<(
    Arc<dyn account_management_sdk::AccountManagementClient>,
    Option<Uuid>,
)> {
    let am = ingest
        .hub
        .get::<dyn account_management_sdk::AccountManagementClient>()
        .map_err(|_| {
            CanonicalError::service_unavailable()
                .with_detail("account-management is not available")
                .create()
        })?;
    let tenant = am.get_tenant(ctx, project_id).await.map_err(|_| {
        StudioArtifactIngestError::not_found(format!("project {project_id} is not found"))
            .with_resource(project_id.to_string())
            .create()
    })?;
    Ok((am, tenant.parent_id.map(|p| p.0)))
}

async fn upsert_build(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(query): Query<BuildQuery>,
    Json(req): Json<BuildReportRequest>,
) -> ApiResult<JsonBody<ArtifactNodeDto>> {
    let project_id = query.project()?;
    let svc = ingest.get()?;
    let (_, workspace) = reachable_project(&ingest, &ctx, project_id).await?;
    // A pipeline's build is recorded from the manifest it uploaded, by the
    // sync; nobody reports one in its name.
    if super::builds::RECORDED_BY_STUDIO.contains(&req.r#where.trim()) {
        return Err(build_problem(super::builds::BuildRefusal::Invalid(
            "a ci or studio build is recorded by Studio itself; report desktop or session".into(),
        )));
    }
    let report = super::builds::BuildReport {
        build_id: req.build_id,
        r#where: req.r#where,
        action: req.action,
        status: req.status,
        product: req.product,
        profile: req.profile,
        repository: req.repository,
        commit: req.commit,
        branch: req.branch,
        lock_hash: req.lock_hash,
        started_at: req.started_at,
        finished_at: req.finished_at,
        failure: req.failure,
        failure_step: req.failure_step,
        step: None,
        outputs: req.outputs,
        images: req.images.into_iter().map(|i| (i.app, i.image)).collect(),
        chart_ref: req.chart_ref,
        chart_version: req.chart_version,
        charts: Vec::new(),
        description_revision: req.description_revision,
        place: Default::default(),
    };
    let workspace = workspace.map(|w| w.to_string());
    let node = svc
        .record_build(&ctx, &project_id.to_string(), workspace.as_deref(), &report)
        .await
        .map_err(build_problem)?;
    Ok(Json(ArtifactNodeDto {
        type_id: node.type_id.to_string(),
        instance_id: node.instance_id,
        value: node.value,
    }))
}

async fn start_build(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(query): Query<BuildQuery>,
    Json(req): Json<BuildDispatchRequest>,
) -> ApiResult<(StatusCode, JsonBody<BuildDispatchedDto>)> {
    let project_id = query.project()?;
    let svc = ingest.get()?;
    let (am, _) = reachable_project(&ingest, &ctx, project_id).await?;
    let (repo, workflow, git_ref) = svc
        .dispatch_build(
            &ctx,
            am.as_ref(),
            project_id,
            &super::builds::BuildDispatch {
                repo: req.repo,
                workflow: req.workflow,
                git_ref: req.git_ref,
            },
        )
        .await
        .map_err(build_problem)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(BuildDispatchedDto {
            repo,
            workflow,
            git_ref,
        }),
    ))
}

async fn reconcile(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Json(req): Json<ReconcileRequest>,
) -> ApiResult<JsonBody<ReconcileResponse>> {
    let svc = ingest.get()?;
    let trimmed = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let workspace_id = trimmed(req.workspace_id.as_deref());
    let project_id = trimmed(req.project_id.as_deref());
    // Refused rather than read as "the unscoped graph": a caller that lost its
    // ids would otherwise forget every repository nobody scoped.
    if workspace_id.is_none() && project_id.is_none() {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_constraint("workspace_id or project_id is required")
            .create());
    }
    let keep: Vec<KeptRepo> = req
        .keep
        .into_iter()
        .map(|k| KeptRepo {
            connector_id: k.secret_ref.trim().to_string(),
            repo_full_path: k.repo_full_path.trim().to_string(),
        })
        .collect();
    let summary = svc
        .prune_detached(&ctx, workspace_id.as_deref(), project_id.as_deref(), &keep)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(ReconcileResponse {
        repos: summary.repos,
        nodes: summary.nodes,
        bindings: summary.bindings,
    }))
}

/// Detach a source from a project: its config entry and everything synced
/// from it, as one `artifact.source_detach` run (#1042).
///
/// Decided here, as the caller (`cpt-studio-principle-tasks-authorize-at-enqueue`):
/// the project must be one they reach and its config, read as them, must list
/// the source. The run then does the two writes. It shares the partition of a
/// sync of the same repository in the project, so a sync still running is
/// let finish before what it wrote is forgotten.
async fn detach_source(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    headers: HeaderMap,
    Query(query): Query<BuildQuery>,
    Json(req): Json<DetachSourceRequest>,
) -> ApiResult<(StatusCode, JsonBody<SourceDetachQueued>)> {
    use super::detach_task::{DetachPayload, TASK_TYPE as DETACH_TASK_TYPE};

    let idempotency_key = crate::idempotency::key(&headers)?;
    let project_id = query.project()?;
    ingest.get()?;
    let queue = ingest.queue()?;
    if studio_kit_ports::tasks::handler(DETACH_TASK_TYPE).is_none() {
        return Err(CanonicalError::service_unavailable()
            .with_detail(
                "detaching a source is not available in this deployment \
                 (account-management is not wired into artifact ingest)",
            )
            .create());
    }
    let clone_url = req.clone_url.trim();
    if clone_url.is_empty() {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_field_violation("clone_url", "must name the source".to_owned(), "REQUIRED")
            .create());
    }
    let (am, _) = reachable_project(&ingest, &ctx, project_id).await?;
    let sources = studio_kit_ports::sources::read_checked(am.as_ref(), &ctx, project_id)
        .await
        .map_err(|why| CanonicalError::internal(why).create())?
        .unwrap_or_default();
    let Some(source) = studio_kit_ports::sources::source_for_url(&sources, clone_url) else {
        return Err(StudioArtifactIngestError::not_found(format!(
            "the project has no source {clone_url}"
        ))
        .with_resource(clone_url.to_owned())
        .create());
    };

    // The sync's partition, when the connection can be read: a detach queued
    // behind a sync of the repository prunes what that sync wrote.
    let connection = match source.connection_id {
        Some(id) => match ingest.get()?.source_connections() {
            Some(connections) => connections.connection(&ctx, project_id, id).await,
            None => None,
        },
        None => None,
    };
    let partition_key = match connection {
        Some(c) => IngestPayload {
            provider: c.provider,
            base_url: None,
            secret_ref: c.secret_ref,
            repo_full_path: source.full_path.clone(),
            since: None,
            workspace_id: None,
            project_id: Some(project_id.to_string()),
            repo_dir: None,
            organization_id: None,
            requested_in: None,
        }
        .partition_key(),
        None => format!("source_detach:{project_id}:{}", source.full_path),
    };
    // The tenant a sync of the repository writes its nodes in: the
    // project's organization.
    let project = project_id.to_string();
    let reached = ingest
        .get()?
        .run_tenant(&ctx, Some(project.as_str()))
        .await
        .map_err(|e| scope_not_found(project_id, &e))?;
    let org = reached.tenant();
    let payload = serde_json::to_value(DetachPayload {
        project_id,
        clone_url: source.clone_url.clone(),
        full_path: source.full_path.clone(),
        asked_by: ctx.subject_id().to_string(),
        organization_id: Some(org),
    })
    .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;

    let run_id = queue
        .enqueue(
            &reached,
            studio_kit_ports::tasks::NewRun {
                tenant: org,
                task_type: DETACH_TASK_TYPE,
                payload,
                partition_key: Some(&partition_key),
                idempotency_key: idempotency_key.as_deref(),
                coalesce_queued: true,
                notify_workspace_id: Some(project_id),
            },
        )
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok((
        StatusCode::ACCEPTED,
        Json(SourceDetachQueued {
            run_id: run_id.to_string(),
            status: "queued".to_string(),
        }),
    ))
}

async fn list_nodes(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(q): Query<NodesQuery>,
) -> ApiResult<JsonBody<ArtifactNodeListResponse>> {
    let svc = ingest.get()?;
    let trimmed = |v: &Option<String>| -> Option<String> {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let (filter, scope, repo) = (trimmed(&q.r#type), trimmed(&q.scope), trimmed(&q.repo));
    let subject = trimmed(&q.subject);
    let needle = trimmed(&q.q).map(|s| s.to_lowercase());
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    // Offset wins when present (classic paginator); otherwise the legacy cursor
    // resolves to the position just after it.
    let start = match (q.offset, q.cursor.as_deref()) {
        (Some(offset), _) => PageStart::Offset(offset),
        (None, Some(cursor)) => PageStart::After(cursor),
        (None, None) => PageStart::Offset(0),
    };
    let query = NodePageQuery {
        type_filter: filter.as_deref(),
        scope: scope.as_deref(),
        repo: repo.as_deref(),
        subject: subject.as_deref(),
        needle: needle.as_deref(),
        by_updated: q.sort.as_deref() == Some("updated"),
        start,
        limit,
    };
    // What `domain.view` admits, asked where the scope's artifacts live: the
    // answer `POST /query` gives the same caller (ADR-0035).
    let asked_in = svc.read_ctx(&ctx, query.scope).await;
    let access = read_access::ask(
        &ingest.hub,
        &asked_in,
        read_access::entity_of(query.type_filter),
    )
    .await?;
    let internal = |e: anyhow::Error| CanonicalError::internal(format!("{e:#}")).create();
    let whole = access.is_unconstrained()
        || match query.scope {
            Some(scope) => read_access::admits_scope(&access, &asked_in, scope).await,
            None => false,
        };
    let page = if whole {
        // The store pages; the page is still narrowed, so a node owned by a
        // project the scope holds but the grant does not name is never shown.
        let mut page = svc.page_nodes(&ctx, &query).await.map_err(internal)?;
        let listed = page.nodes.len();
        page.nodes = read_access::retain(&access, &asked_in, page.nodes).await;
        page.total = page
            .total
            .saturating_sub(u64::try_from(listed - page.nodes.len()).unwrap_or(u64::MAX));
        page
    } else {
        // Only some of it is readable: narrowed before it is paged, so
        // `total` and the pages count only what the caller may read.
        let nodes = svc
            .nodes_of(&ctx, query.type_filter, query.scope)
            .await
            .map_err(internal)?;
        let nodes = read_access::retain(&access, &asked_in, nodes).await;
        super::graph::page_of_nodes(&nodes, &query)
    };
    let end = page.start + page.nodes.len() as u64;
    let next_cursor = (end < page.total)
        .then(|| page.nodes.last().map(|node| node.instance_id.clone()))
        .flatten();
    let nodes = page
        .nodes
        .into_iter()
        .map(|n| {
            // A file's text is its content node, which is not listed, so a
            // file here has none (`has_text` still flags it). Dropped anyway,
            // so no node that does carry one ever makes a listing heavy. A
            // dedicated content endpoint can serve the body when needed.
            let mut value = n.value;
            if let Some(obj) = value.as_object_mut() {
                obj.remove("text");
            }
            ArtifactNodeDto {
                type_id: n.type_id.to_string(),
                instance_id: n.instance_id,
                value,
            }
        })
        .collect();
    Ok(Json(ArtifactNodeListResponse {
        nodes,
        total: u32::try_from(page.total).unwrap_or(u32::MAX),
        next_cursor,
    }))
}

/// How long a caller's ordered relations of a scope are kept while it walks
/// their pages. `GET /edges` pages by at most 200, and a client laying a
/// graph out walks every page in a row: each page read the scope's nodes and
/// relations again, so a graph of 10 000 relations read them 50 times. A
/// relation written meanwhile shows within this long.
const EDGES_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// The ordered relations `GET /edges` pages, per organization, caller and
/// scope: the caller's own, as the scope's nodes are read as the caller.
type EdgesKey = (Uuid, Uuid, Option<String>);

fn edges_kept() -> &'static crate::flight_cache::FlightCache<EdgesKey, Vec<ArtifactEdgeDto>> {
    static KEPT: std::sync::OnceLock<
        crate::flight_cache::FlightCache<EdgesKey, Vec<ArtifactEdgeDto>>,
    > = std::sync::OnceLock::new();
    KEPT.get_or_init(|| crate::flight_cache::FlightCache::new(EDGES_KEPT_FOR))
}

async fn list_edges(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(q): Query<EdgesQuery>,
) -> ApiResult<JsonBody<ArtifactEdgeListResponse>> {
    let svc = ingest.get()?;
    let scope = q
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let key = (ctx.subject_tenant_id(), ctx.subject_id(), scope.clone());
    let edges = edges_kept()
        .get_or_read(key, || ordered_edges(&svc, &ctx, scope.as_deref()))
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let total = u32::try_from(edges.len()).unwrap_or(u32::MAX);
    let start = q.page.offset().min(edges.len());
    let end = start.saturating_add(q.page.limit()).min(edges.len());
    let edges = edges[start..end]
        .iter()
        .map(|e| ArtifactEdgeDto {
            type_id: e.type_id.clone(),
            from: e.from.clone(),
            to: e.to.clone(),
        })
        .collect();
    Ok(Json(ArtifactEdgeListResponse { edges, total }))
}

/// Every relation `GET /edges` pages, in its order. Scoped, an edge is kept
/// only if BOTH endpoints are in-scope nodes, and only those nodes' relations
/// are read (endpoints reference nodes by instance id), not every relation of
/// the organization.
async fn ordered_edges(
    svc: &IngestService,
    ctx: &SecurityContext,
    scope: Option<&str>,
) -> anyhow::Result<Vec<ArtifactEdgeDto>> {
    let edges = match scope {
        Some(scope) => {
            let in_scope: std::collections::HashSet<String> = svc
                .list_in_scope(ctx, None, scope)
                .await?
                .into_iter()
                .map(|n| n.instance_id)
                .collect();
            svc.list_relations_among(ctx, scope, &in_scope).await?
        }
        None => svc.list_relations(ctx, None).await?,
    };
    let mut edges: Vec<ArtifactEdgeDto> = edges
        .into_iter()
        .map(|e| ArtifactEdgeDto {
            type_id: e.type_id,
            from: e.from,
            to: e.to,
        })
        .collect();
    sort_edges(&mut edges);
    Ok(edges)
}

/// Same reason `/nodes` sorts: the graph adapters return storage pages in no
/// particular order, and paging an unordered sequence would let one page
/// repeat an edge the previous page already carried. Endpoints plus type
/// make a total order — a pair can be joined by more than one relation.
fn sort_edges(edges: &mut [ArtifactEdgeDto]) {
    edges.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.to.cmp(&b.to))
            .then_with(|| a.type_id.cmp(&b.type_id))
    });
}

async fn save_quality(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Json(req): Json<QualityFindingsRequest>,
) -> ApiResult<JsonBody<QualityFindingsResponse>> {
    let svc = ingest.get()?;
    let findings: Vec<super::service::QualityFinding> = req
        .findings
        .into_iter()
        .map(|f| super::service::QualityFinding {
            detector: f.detector,
            subject: f.subject,
            path: f.path,
            severity: f.severity,
            summary: f.summary,
            score: f.score,
            details: f.details,
        })
        .collect();
    let to_link = |l: QualityLinkDto| super::service::QualityLink {
        from: l.from,
        to: l.to,
    };
    let duplicates: Vec<super::service::QualityLink> =
        req.duplicates.into_iter().map(to_link).collect();
    let traces: Vec<super::service::QualityLink> = req.traces.into_iter().map(to_link).collect();
    let workspace_id = req
        .workspace_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let project_id = req
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (nodes, edges) = svc
        .upsert_quality(
            &ctx,
            &findings,
            &duplicates,
            &traces,
            workspace_id.as_deref(),
            project_id.as_deref(),
        )
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(QualityFindingsResponse {
        nodes: nodes as u32,
        edges: edges as u32,
    }))
}

async fn search(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Json(req): Json<SearchRequest>,
) -> ApiResult<JsonBody<ArtifactNodeListResponse>> {
    let svc = ingest.get()?;
    let limit = req.limit.unwrap_or(20).clamp(1, 200);
    let nodes = svc
        .search(&ctx, req.text.trim(), limit)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let items: Vec<ArtifactNodeDto> = nodes
        .into_iter()
        .map(|n| {
            let mut value = n.value;
            if let Some(obj) = value.as_object_mut() {
                obj.remove("text");
            }
            ArtifactNodeDto {
                type_id: n.type_id.to_string(),
                instance_id: n.instance_id,
                value,
            }
        })
        .collect();
    Ok(Json(ArtifactNodeListResponse {
        total: items.len() as u32,
        nodes: items,
        next_cursor: None,
    }))
}

async fn add_file(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Json(req): Json<ManualFileRequest>,
) -> ApiResult<JsonBody<ManualFileResponse>> {
    let svc = ingest.get()?;
    let organization_id = req.organization_id.trim().to_string();
    let workspace_id = req.workspace_id.trim().to_string();
    let project_id = req.project_id.trim().to_string();
    let origin = req.origin.trim().to_ascii_lowercase();
    let path = req.path.trim().to_string();
    if organization_id.is_empty()
        || workspace_id.is_empty()
        || project_id.is_empty()
        || path.is_empty()
    {
        return Err(CanonicalError::internal(
            "organization_id, workspace_id, project_id and path are required",
        )
        .create());
    }
    if !matches!(origin.as_str(), "manual" | "generated") {
        return Err(CanonicalError::internal("origin must be 'manual' or 'generated'").create());
    }
    if req.object_ref.storage != "file-storage"
        || uuid::Uuid::parse_str(&req.object_ref.file_id).is_err()
        || uuid::Uuid::parse_str(&req.object_ref.version_id).is_err()
    {
        return Err(CanonicalError::internal(
            "object_ref must contain valid file-storage file_id and version_id values",
        )
        .create());
    }
    if req.size != req.object_ref.size {
        return Err(CanonicalError::internal("size must match object_ref.size").create());
    }
    let object_ref = serde_json::json!({
        "storage": req.object_ref.storage,
        "file_id": req.object_ref.file_id,
        "version_id": req.object_ref.version_id,
        "name": req.object_ref.name,
        "mime": req.object_ref.mime,
        "size": req.object_ref.size,
        "checksum": req.object_ref.checksum,
    });
    let instance_id = svc
        .upsert_project_artifact(
            &ctx,
            ProjectArtifact {
                organization_id: &organization_id,
                workspace_id: &workspace_id,
                project_id: &project_id,
                origin: &origin,
                path: &path,
                size: req.size,
                object_ref,
            },
        )
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(ManualFileResponse { instance_id }))
}

// ── what has been happening, folded here rather than in a page ───────────────

/// How many days of movement the Sources table asks for when it says nothing.
const ACTIVITY_DAYS_DEFAULT: u32 = 7;
/// The longest window offered. Beyond this the daily buckets stop being a
/// shape anybody can read, and the answer is a different question.
const ACTIVITY_DAYS_MAX: u32 = 90;

#[derive(Debug, serde::Deserialize)]
pub struct SourceActivityQuery {
    /// Workspace or project tenant whose repositories these are.
    pub scope: String,
    /// Days of movement to count, ending today. Defaults to 7.
    pub days: Option<u32>,
}

/// Events on a page of the feed when the caller does not say.
const FEED_PAGE_DEFAULT: usize = 100;

#[derive(Debug, serde::Deserialize)]
pub struct FeedQuery {
    /// The project whose feed this is.
    pub project_id: String,
    /// Events on the page: 100 when not given, clamped to
    /// `1..=`[`studio_kit_ports::pagination::MAX_LIMIT`].
    #[serde(default)]
    pub limit: Option<usize>,
    /// Where the page starts: the `next_cursor` of the page before it.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// One repository's movement over the window.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RepoActivityDto {
    /// Instance id of the repo node these numbers are about.
    pub repo: String,
    /// Pull requests open RIGHT NOW, however old. Deliberately not windowed:
    /// one opened three weeks ago and still open is the one most worth seeing.
    pub open: u32,
    /// Pull requests merged inside the window — a rate, so it is windowed.
    pub merged: u32,
    /// Commits inside the window, for the same reason.
    pub commits: u32,
    /// One bucket per day, oldest first, always `days` long, so a sparkline
    /// never has to guess its own axis and a quiet repository draws a flat
    /// line rather than nothing.
    pub days: Vec<u32>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourceActivityListDto {
    pub items: Vec<RepoActivityDto>,
    pub total: u32,
    /// The window these numbers cover, in days.
    pub days: u32,
}

/// One thing that happened.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ActivityEventDto {
    pub id: String,
    /// `check` or `comment`.
    pub kind: String,
    /// What happened, in the product's words.
    pub event: String,
    /// What it happened to — a document, or the issue a comment is on.
    pub subject: String,
    /// Who or what did it. A detector is a "who" here.
    pub by: String,
    /// RFC 3339, or null when the node carries no time. An undated row sorts
    /// LAST rather than first.
    pub recorded: Option<String>,
    /// The detector's own word for how it went, when there is one.
    pub severity: Option<String>,
    /// The `id` of the entry of `included.documents` it happened to: the pull request,
    /// issue or document a screen folds its events under. Null only for a
    /// comment that names no repository and number.
    pub document_id: Option<String>,
    /// `by` is an automation account (a CI bot, an app, a project access
    /// token), read off its login. Always false for a check.
    pub by_bot: bool,
    /// A comment's opening words.
    pub text: Option<String>,
    /// Where the comment is on its provider.
    pub url: Option<String>,
}

/// What the feed's events happened to, once each.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ActivityDocumentDto {
    /// What `document_id` names.
    pub id: String,
    /// `pull_request` (a merge request too), `issue`, `item` (a comment's
    /// target the sync did not keep, of a kind its address does not say) or
    /// `document` (a project document a check was run on).
    pub kind: String,
    /// The provider's number, for a pull request or issue.
    pub number: Option<i64>,
    pub title: Option<String>,
    /// Where it is on its provider.
    pub url: Option<String>,
    /// The repository's path on its provider.
    pub repo: Option<String>,
    /// `open`, `closed`, `merged`, … as the provider says it.
    pub state: Option<String>,
}

/// What the feed's items refer to, sent beside them once each.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ActivityFeedIncludedDto {
    /// Every document an item names by `document_id`, once.
    pub documents: Vec<ActivityDocumentDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ActivityFeedListDto {
    /// One page of the feed, newest first.
    pub items: Vec<ActivityEventDto>,
    /// Every event of the feed across every page, as the first page counted
    /// it: the pages after it carry the same number.
    pub total: u32,
    /// What the items refer to: their documents.
    pub included: ActivityFeedIncludedDto,
    /// Present when older events follow: send it back as `cursor`, unchanged,
    /// for the next page. Absent on the last page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// GET /studio-artifact-ingest/v1/source-activity — a week per repository.
/// How long `/source-activity`'s answer is kept per caller, scope and
/// window. A merge or a commit synced meanwhile shows within this long; the
/// window's buckets are a day wide.
const ACTIVITY_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(30);

type ActivityKey = (Uuid, Uuid, String, u32);
type Activity = std::collections::BTreeMap<String, super::activity::RepoActivity>;

fn activity_kept() -> &'static crate::flight_cache::FlightCache<ActivityKey, Activity> {
    static KEPT: std::sync::OnceLock<crate::flight_cache::FlightCache<ActivityKey, Activity>> =
        std::sync::OnceLock::new();
    KEPT.get_or_init(|| crate::flight_cache::FlightCache::new(ACTIVITY_KEPT_FOR))
}

async fn source_activity(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(query): Query<SourceActivityQuery>,
) -> ApiResult<JsonBody<SourceActivityListDto>> {
    let days = query.days.unwrap_or(ACTIVITY_DAYS_DEFAULT);
    if !(1..=ACTIVITY_DAYS_MAX).contains(&days) {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_field_violation(
                "days",
                format!("must be between 1 and {ACTIVITY_DAYS_MAX}, got {days}"),
                "INVALID",
            )
            .create());
    }
    let scope = query.scope.trim();
    if scope.is_empty() {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_field_violation("scope", "must name a tenant".to_owned(), "INVALID")
            .create());
    }
    let service = ingest.get()?;

    // One instant for every row: a render spanning midnight would otherwise
    // put two repositories on different axes.
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
    )
    .unwrap_or(0);

    // Counted by the store: the index reads a few columns, and of the
    // commits only the window's, where every pull request and commit of the
    // scope used to be read whole and folded here (`source-activity` at
    // 10 s on Dev, growing with every commit ever synced).
    //
    // Where the store cannot count (the domain model reads the scope's pull
    // requests and commits whole), the answer is kept per caller, scope and
    // window for [`ACTIVITY_KEPT_FOR`]: a project's dashboard asks it on
    // every open, for every member looking.
    let key = (
        ctx.subject_tenant_id(),
        ctx.subject_id(),
        scope.to_owned(),
        days,
    );
    let activity = activity_kept()
        .get_or_read(key, || {
            service.repo_activity(&ctx, scope, now, days as usize)
        })
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let items: Vec<RepoActivityDto> = activity
        .iter()
        .map(|(repo, a)| RepoActivityDto {
            repo: repo.clone(),
            open: a.open,
            merged: a.merged,
            commits: a.commits,
            days: a.days.clone(),
        })
        .collect();
    Ok(Json(SourceActivityListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
        days,
    }))
}

/// A page of the feed as `GET /activity` answers it, from what the store
/// read: its events and their documents, the feed's `total`, and the
/// `next_cursor`.
pub(super) fn feed_of_page(
    page: super::graph::FeedPage,
    targets: super::graph::FeedTargets,
    cursor: Option<&super::activity::FeedCursor>,
    name_of: &dyn Fn(&str) -> Option<String>,
) -> (super::activity::ActivityFeed, u64, Option<String>) {
    let entries = |nodes: Vec<super::graph::GtsNode>| -> Vec<(String, Value)> {
        nodes
            .into_iter()
            .map(|n| (n.instance_id, n.value))
            .collect()
    };
    let (findings, comments) = (entries(page.findings), entries(page.comments));
    let (pulls, issues, repos) = (
        entries(targets.pulls),
        entries(targets.issues),
        entries(targets.repos),
    );
    // The first page counts the feed; the cursor carries that count on.
    let total = cursor.map_or(page.total, |c| c.total);
    let next_cursor = page
        .next
        .map(|after| super::activity::FeedCursor { after, total }.encode());
    let feed = super::activity::activity_feed_with_documents(
        &findings,
        &comments,
        name_of,
        super::activity::FeedSources {
            pulls: &pulls,
            issues: &issues,
            repos: &repos,
        },
    );
    (feed, total, next_cursor)
}

/// GET /studio-artifact-ingest/v1/activity — what was checked and what was said,
/// a page at a time.
async fn activity_feed(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(query): Query<FeedQuery>,
) -> ApiResult<JsonBody<ActivityFeedListDto>> {
    let project_id = query.project_id.trim();
    if project_id.is_empty() {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_field_violation("project_id", "must name a project".to_owned(), "INVALID")
            .create());
    }
    let limit = query
        .limit
        .unwrap_or(FEED_PAGE_DEFAULT)
        .clamp(1, studio_kit_ports::pagination::MAX_LIMIT);
    let cursor = match query.cursor.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(token) => Some(super::activity::FeedCursor::decode(token).ok_or_else(|| {
            StudioArtifactIngestError::invalid_argument()
                .with_field_violation(
                    "cursor",
                    "is not one this feed gave out: send back a `next_cursor` unchanged".to_owned(),
                    "INVALID",
                )
                .create()
        })?),
    };
    let service = ingest.get()?;

    // The page, and the names the bindings gave its documents, at once. The
    // page reads at most `limit + 1` events of each kind and what its
    // comments are on (studio-web#1077): it used to be every finding,
    // comment, pull request, issue and repository of the project.
    //
    // The names are best-effort on purpose: losing them leaves rows reading
    // by path, which is worse than a name and very much better than no feed.
    let after = cursor.as_ref().map(|c| &c.after);
    let (read, names) = tokio::join!(
        service.feed_page(&ctx, project_id, after, limit),
        ingest.binding_names(&ctx, project_id),
    );
    let (page, targets) = read.map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let name_of = |id: &str| names.get(id).cloned();
    let (feed, total, next_cursor) = feed_of_page(page, targets, cursor.as_ref(), &name_of);
    let items: Vec<ActivityEventDto> = feed
        .events
        .into_iter()
        .map(|e| ActivityEventDto {
            id: e.id,
            kind: e.kind.as_str().to_owned(),
            event: e.event,
            subject: e.subject,
            by: e.by,
            recorded: e.recorded,
            severity: e.severity,
            document_id: e.document,
            by_bot: e.by_bot,
            text: e.text,
            url: e.url,
        })
        .collect();
    let documents = feed
        .documents
        .into_iter()
        .map(|d| ActivityDocumentDto {
            id: d.id,
            kind: d.kind.as_str().to_owned(),
            number: d.number,
            title: d.title,
            url: d.url,
            repo: d.repo,
            state: d.state,
        })
        .collect();
    Ok(Json(ActivityFeedListDto {
        total: u32::try_from(total).unwrap_or(u32::MAX),
        items,
        included: ActivityFeedIncludedDto { documents },
        next_cursor,
    }))
}

// ── who the open pull requests are waiting on ────────────────────────────────

#[derive(Debug, serde::Deserialize)]
pub struct OpenPullRequestsQuery {
    /// The project whose pull requests these are. Exactly one of this and
    /// `workspace_id`.
    pub project_id: Option<String>,
    /// Every project of this workspace instead.
    pub workspace_id: Option<String>,
    /// `me`: only the pull requests waiting on the caller, as a person.
    pub waiting_on: Option<String>,
    #[serde(flatten)]
    pub page: PageQuery,
}

/// An account a pull request names, read as a person where it can be.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct PullRequestPersonDto {
    /// The account's login on the provider, as the provider spells it.
    pub login: String,
    /// The organization member this account is confirmed as belonging to
    /// (their canonical person id), or null.
    pub user_id: Option<String>,
    /// That member's name, when their profile carries one.
    pub display_name: Option<String>,
    /// `true` for a member of the project's organization, `false` for an
    /// account nobody in it has confirmed as theirs, and null when the member
    /// directory could not be asked — which says nothing either way.
    pub in_organization: Option<bool>,
}

/// One reviewer and where they stand.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PullRequestReviewerDto {
    pub person: PullRequestPersonDto,
    /// `pending` (asked and not answered, or asked again), `approved`,
    /// `changes_requested` or `commented`.
    pub state: String,
}

/// One open pull request, and who it is waiting on.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct WaitingPullRequestDto {
    /// Instance id of the `pull_request` node.
    pub id: String,
    /// The repository, as `owner/name`, when its repo node is in the project.
    pub repo: Option<String>,
    /// The provider key of that repository (`github`, …).
    pub provider: Option<String>,
    /// The project it was synced for.
    pub project_id: Option<String>,
    pub number: i64,
    pub title: String,
    /// The pull request on the provider's site.
    pub url: Option<String>,
    /// The branch it would merge: what its CI runs ran on.
    pub source_branch: Option<String>,
    pub author: Option<PullRequestPersonDto>,
    /// The one bucket it is in: `review`, `author`, `merge`, `draft` or
    /// `nobody`.
    pub waiting: String,
    /// Who it is waiting on: the reviewers still owing a review for `review`,
    /// the author for `author`, `merge` and `draft`, nobody for `nobody`.
    pub waiting_on: Vec<PullRequestPersonDto>,
    /// Teams still owing a review, by name (only for `review`).
    pub waiting_on_teams: Vec<String>,
    /// Why, in one plain sentence.
    pub reason: String,
    /// `approved`, `changes_requested`, `review_required`, or null when the
    /// reviews were not read or nobody was asked.
    pub review_decision: Option<String>,
    /// Everyone asked to review it or who did, with where they stand.
    pub reviewers: Vec<PullRequestReviewerDto>,
    pub assignees: Vec<PullRequestPersonDto>,
    pub draft: bool,
    /// Unresolved review conversations, or null when the provider cannot say.
    pub open_threads: Option<u32>,
    /// RFC 3339, as the provider reported it.
    pub created_at: Option<String>,
    /// RFC 3339, the last time anything happened on it.
    pub updated_at: Option<String>,
    /// Whole days since it was opened.
    pub days_open: Option<u32>,
    /// Whole days since anything happened on it.
    pub days_since_update: Option<u32>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct WaitingPullRequestListDto {
    pub items: Vec<WaitingPullRequestDto>,
    pub total: u32,
    /// Whether accounts were matched against the organization's members. False
    /// when the member directory or the project's organization could not be
    /// read; every `in_organization` is then null.
    pub members_known: bool,
}

/// GET /studio-artifact-ingest/v1/open-pull-requests — who they wait on.
async fn open_pull_requests(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(query): Query<OpenPullRequestsQuery>,
) -> ApiResult<JsonBody<WaitingPullRequestListDto>> {
    use std::collections::{BTreeMap, BTreeSet};

    let trimmed = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let scope = match (
        trimmed(query.project_id.as_deref()),
        trimmed(query.workspace_id.as_deref()),
    ) {
        (Some(project), None) => project,
        (None, Some(workspace)) => workspace,
        _ => {
            return Err(StudioArtifactIngestError::invalid_argument()
                .with_field_violation(
                    "project_id",
                    "name exactly one of project_id and workspace_id".to_owned(),
                    "INVALID",
                )
                .create());
        }
    };
    let only_me = match trimmed(query.waiting_on.as_deref()).as_deref() {
        None => false,
        Some("me") => true,
        Some(_) => {
            return Err(StudioArtifactIngestError::invalid_argument()
                .with_field_violation("waiting_on", "only `me` is supported".to_owned(), "INVALID")
                .create());
        }
    };
    let scope = scope.as_str();
    let service = ingest.get()?;

    // Only the open ones: the whole read was every pull request the
    // workspace ever had, once per page of the Inbox (studio-web#1077).
    let pulls: Vec<(String, Value)> = service
        .open_pulls_in_scope(&ctx, scope)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        .into_iter()
        .map(|node| (node.instance_id, node.value))
        .collect();
    let repos: BTreeMap<String, (Option<String>, Option<String>)> =
        scoped_entries(service, &ctx, "repo", scope)
            .await?
            .into_iter()
            .map(|(id, v)| {
                let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
                (id, (text("full_path"), text("provider")))
            })
            .collect();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
    )
    .unwrap_or(0);
    let mut waiting = super::pull_request_waits::waiting_pulls(&pulls, now);
    // Two projects of a workspace may sync the same repository; across them a
    // pull request is still one pull request, shown under the first project.
    let path_of = |repo: &Option<String>| {
        repo.as_ref()
            .and_then(|r| repos.get(r))
            .and_then(|(path, _)| path.clone())
    };
    let mut seen = BTreeSet::new();
    waiting.retain(|p| match p.repo.as_ref().and_then(|r| repos.get(r)) {
        Some((Some(path), provider)) => {
            seen.insert((provider.clone(), path.to_ascii_lowercase(), p.number))
        }
        _ => true,
    });
    let provider_of = |repo: &Option<String>| {
        repo.as_ref()
            .and_then(|r| repos.get(r))
            .and_then(|(_, provider)| provider.clone())
    };

    // Every account named, per provider: a login means something only on the
    // provider it came from.
    let mut accounts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in &waiting {
        let Some(provider) = provider_of(&p.repo) else {
            continue;
        };
        let set = accounts.entry(provider).or_default();
        set.extend(p.facts.author.iter().cloned());
        set.extend(p.facts.requested_reviewers.iter().cloned());
        set.extend(p.assignees.iter().cloned());
        set.extend(p.facts.reviews.iter().flatten().map(|r| r.login.clone()));
    }

    // Who of them is one of the organization's people. Best-effort: without
    // the directory every account reads as a bare login and the answer says
    // so, rather than calling everybody an outsider.
    let directory = ingest
        .hub
        .get_scoped::<dyn studio_kit_ports::org::MemberAliases>(&ClientScope::gts_id(
            studio_kit_ports::org::IDENTITY_INSTANCE_ID,
        ))
        .ok();
    // The organization the scope hangs under, as the core's proof that the
    // caller reaches it: the directory answers its members only.
    let org = match Uuid::parse_str(scope) {
        Ok(id) => studio_kit_ports::reach::reach_organization_of(&ingest.hub, &ctx, id)
            .await
            .ok(),
        Err(_) => None,
    };
    let mut members: BTreeMap<(String, String), studio_kit_ports::org::AttributedMember> =
        BTreeMap::new();
    let mut members_known = false;
    if let (Some(directory), Some(org)) = (directory, org) {
        members_known = true;
        for (provider, logins) in &accounts {
            let logins: Vec<String> = logins.iter().cloned().collect();
            match directory.members_by_alias(&org, provider, &logins).await {
                Ok(found) => {
                    for (login, member) in found {
                        members.insert((provider.clone(), login), member);
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, provider, "studio-artifact-ingest: member lookup failed");
                    members_known = false;
                }
            }
        }
    }
    let person = |provider: Option<&str>, login: &str| {
        let member =
            provider.and_then(|p| members.get(&(p.to_owned(), super::rest::normalize_key(login))));
        PullRequestPersonDto {
            login: login.to_owned(),
            user_id: member.map(|m| m.person.clone()),
            display_name: member.and_then(|m| m.display_name.clone()),
            in_organization: members_known.then_some(member.is_some()),
        }
    };

    let items: Vec<WaitingPullRequestDto> = waiting
        .into_iter()
        .map(|p| {
            let provider = provider_of(&p.repo);
            let provider_ref = provider.as_deref();
            let requested = &p.facts.requested_reviewers;
            let mut reviewers: Vec<PullRequestReviewerDto> = requested
                .iter()
                .map(|login| PullRequestReviewerDto {
                    person: person(provider_ref, login),
                    state: "pending".to_owned(),
                })
                .collect();
            for r in p.facts.reviews.iter().flatten() {
                if !requested.iter().any(|q| q.eq_ignore_ascii_case(&r.login)) {
                    reviewers.push(PullRequestReviewerDto {
                        person: person(provider_ref, &r.login),
                        state: r.state.clone(),
                    });
                }
            }
            WaitingPullRequestDto {
                repo: path_of(&p.repo),
                project_id: p.project_id,
                number: p.number,
                title: p.title,
                url: p.url,
                source_branch: p.source_branch,
                author: p.facts.author.as_deref().map(|a| person(provider_ref, a)),
                waiting: p.verdict.waiting.as_str().to_owned(),
                waiting_on: p
                    .verdict
                    .on
                    .iter()
                    .map(|login| person(provider_ref, login))
                    .collect(),
                waiting_on_teams: p.verdict.teams,
                reason: p.verdict.reason,
                review_decision: p.review_decision.map(str::to_owned),
                reviewers,
                assignees: p
                    .assignees
                    .iter()
                    .map(|login| person(provider_ref, login))
                    .collect(),
                draft: p.facts.draft,
                open_threads: p.facts.open_threads.and_then(|n| u32::try_from(n).ok()),
                created_at: p.created_at,
                updated_at: p.updated_at,
                days_open: p.days_open,
                days_since_update: p.days_since_update,
                provider,
                id: p.id,
            }
        })
        .collect();
    let items = if only_me {
        // The caller as a person, not as a sign-in method: an account is
        // theirs once they confirmed it, whichever way they signed in today.
        let people = ingest
            .hub
            .get_scoped::<dyn studio_kit_ports::org::PersonResolver>(&ClientScope::gts_id(
                studio_kit_ports::org::IDENTITY_INSTANCE_ID,
            ))
            .map_err(|_| {
                CanonicalError::service_unavailable()
                    .with_detail("studio-user is not available, so nobody can be told apart")
                    .create()
            })?;
        let me = people
            .resolve_caller(&ctx)
            .await
            .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
        items
            .into_iter()
            .filter(|p| {
                p.waiting_on
                    .iter()
                    .any(|w| w.user_id.as_deref() == Some(me.as_str()))
            })
            .collect()
    } else {
        items
    };
    let (items, total) = page_of(items, query.page);
    Ok(Json(WaitingPullRequestListDto {
        items,
        total,
        members_known,
    }))
}

/// One CI run, as the sync kept it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CiRunDto {
    pub id: String,
    pub repo: Option<String>,
    pub workflow: String,
    pub workflow_path: Option<String>,
    pub title: Option<String>,
    pub event: Option<String>,
    pub branch: Option<String>,
    pub sha: String,
    pub status: Option<String>,
    pub conclusion: Option<String>,
    pub url: Option<String>,
    pub number: Option<i64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    /// The jobs of the attempt the run is at, in the order they started;
    /// empty until a sync has read them.
    pub jobs: Vec<CiJobDto>,
}

/// One job of a CI run: which part of it passed or failed, and where.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CiJobDto {
    pub name: String,
    pub status: Option<String>,
    pub conclusion: Option<String>,
    /// The first step that failed, when one did.
    pub failed_step: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    /// From start to finish, for a finished job.
    pub duration_seconds: Option<i64>,
    pub url: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CiRunListDto {
    pub items: Vec<CiRunDto>,
    pub total: u32,
    /// The newest completed run on a mainline (else the newest completed
    /// run): what says whether the project's code passes now.
    pub latest_completed: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct CiRunQuery {
    pub project_id: String,
    /// A full or short commit sha.
    pub revision: Option<String>,
    pub branch: Option<String>,
}

fn ci_job_dto(j: &super::ci_runs::CiJob) -> CiJobDto {
    let at = |s: &Option<String>| {
        s.as_deref().and_then(|s| {
            time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).ok()
        })
    };
    let duration_seconds = match (at(&j.started_at), at(&j.completed_at)) {
        (Some(start), Some(end)) if end >= start => Some((end - start).whole_seconds()),
        _ => None,
    };
    CiJobDto {
        name: j.name.clone(),
        status: j.status.clone(),
        conclusion: j.conclusion.clone(),
        failed_step: j.failed_step.clone(),
        started_at: j.started_at.clone(),
        completed_at: j.completed_at.clone(),
        duration_seconds,
        url: j.url.clone(),
    }
}

fn ci_run_dto(r: super::ci_runs::CiRun, jobs: &[super::ci_runs::CiJob]) -> CiRunDto {
    let jobs = super::ci_runs::jobs_of_run(&r, jobs)
        .into_iter()
        .map(ci_job_dto)
        .collect();
    CiRunDto {
        jobs,
        id: r.id,
        repo: r.repo,
        workflow: r.workflow,
        workflow_path: r.workflow_path,
        title: r.title,
        event: r.event,
        branch: r.branch,
        sha: r.sha,
        status: r.status,
        conclusion: r.conclusion,
        url: r.url,
        number: r.number,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

/// A project's CI runs, by revision or branch, newest first.
async fn list_ci_runs(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(query): Query<CiRunQuery>,
) -> ApiResult<JsonBody<CiRunListDto>> {
    let scope = query.project_id.trim();
    if scope.is_empty() {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_field_violation("project_id", "required".to_owned(), "REQUIRED")
            .create());
    }
    let service = ingest.get()?;
    // What `domain.view` admits, asked as `POST /query` asks it (ADR-0035):
    // runs and jobs of a project outside the caller's grants are not listed.
    let asked_in = service.read_ctx(&ctx, Some(scope)).await;
    let access = read_access::ask(&ingest.hub, &asked_in, Some("ci-run")).await?;
    let mut runs = Vec::new();
    for (id, v) in scoped_entries(service, &ctx, "workflow_run", scope).await? {
        if read_access::admits(&access, &asked_in, &v).await
            && let Some(run) = super::ci_runs::run_of(&id, &v)
        {
            runs.push(run);
        }
    }
    let mut jobs = Vec::new();
    for (id, v) in scoped_entries(service, &ctx, "workflow_job", scope).await? {
        if read_access::admits(&access, &asked_in, &v).await
            && let Some(job) = super::ci_runs::job_of(&id, &v)
        {
            jobs.push(job);
        }
    }
    let latest = super::ci_runs::latest_completed(&runs).map(|r| r.id.clone());
    let items: Vec<CiRunDto> =
        super::ci_runs::filter(runs, query.revision.as_deref(), query.branch.as_deref())
            .into_iter()
            .map(|r| ci_run_dto(r, &jobs))
            .collect();
    Ok(Json(CiRunListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
        latest_completed: latest,
    }))
}

/// A file attached to a release.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OutputAssetDto {
    /// The provider's id: what `asset_id` names for a download.
    pub id: String,
    pub name: String,
    pub size: Option<i64>,
    pub content_type: Option<String>,
    pub download_count: Option<i64>,
}

/// What a build produced: a file a CI run kept, or a release with its files.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OutputDto {
    pub id: String,
    /// `build_artifact` or `release`.
    pub kind: String,
    /// The repo node.
    pub repo: Option<String>,
    /// `owner/name`.
    pub repo_full_path: Option<String>,
    /// An artifact's name; a release's name, else its tag.
    pub title: String,
    pub size_in_bytes: Option<i64>,
    /// The provider no longer keeps the artifact: listed, not downloadable.
    pub expired: bool,
    /// The run that kept an artifact: an id from `/runs`.
    pub run: Option<String>,
    pub branch: Option<String>,
    pub sha: Option<String>,
    pub tag: Option<String>,
    pub draft: bool,
    pub prerelease: bool,
    /// The release's page at the provider.
    pub url: Option<String>,
    pub assets: Vec<OutputAssetDto>,
    /// RFC 3339: when the run kept the artifact, or the release was made.
    pub created_at: Option<String>,
    /// RFC 3339: when the provider drops the artifact.
    pub expires_at: Option<String>,
    /// RFC 3339: when the release was published.
    pub published_at: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OutputListDto {
    pub items: Vec<OutputDto>,
    pub total: u32,
}

#[derive(Debug, serde::Deserialize)]
pub struct OutputQuery {
    pub project_id: String,
    /// `build_artifact` or `release`.
    pub kind: Option<String>,
    /// A run id from `/runs`: that run's artifacts only.
    pub run: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct OutputDownloadQuery {
    pub project_id: String,
    /// For a release: which of its files.
    pub asset_id: Option<String>,
}

/// A link that downloads an output with no credential, for about a minute.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OutputDownloadDto {
    /// The provider-signed link. Open it right away; it is not kept.
    pub url: String,
}

fn output_dto(o: super::outputs::Output) -> OutputDto {
    OutputDto {
        id: o.id,
        kind: o.kind.leaf().to_owned(),
        repo: o.repo,
        repo_full_path: o.repo_full_path,
        title: o.title,
        size_in_bytes: o.size_in_bytes,
        expired: o.expired,
        run: o.run,
        branch: o.branch,
        sha: o.sha,
        tag: o.tag,
        draft: o.draft,
        prerelease: o.prerelease,
        url: o.url,
        assets: o
            .assets
            .into_iter()
            .map(|a| OutputAssetDto {
                id: a.id,
                name: a.name,
                size: a.size,
                content_type: a.content_type,
                download_count: a.download_count,
            })
            .collect(),
        created_at: o.created_at,
        expires_at: o.expires_at,
        published_at: o.published_at,
    }
}

/// What a project's builds produced, newest first.
async fn list_outputs(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    Query(query): Query<OutputQuery>,
) -> ApiResult<JsonBody<OutputListDto>> {
    let scope = query.project_id.trim();
    if scope.is_empty() {
        return Err(StudioArtifactIngestError::invalid_argument()
            .with_field_violation("project_id", "required".to_owned(), "REQUIRED")
            .create());
    }
    let kind = match query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        None => None,
        Some(k) => Some(super::outputs::OutputKind::parse(k).ok_or_else(|| {
            StudioArtifactIngestError::invalid_argument()
                .with_field_violation("kind", "build_artifact or release".to_owned(), "INVALID")
                .create()
        })?),
    };
    let service = ingest.get()?;
    let mut outputs = service
        .list_outputs(&ctx, scope)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    if let Some(kind) = kind {
        outputs.retain(|o| o.kind == kind);
    }
    let items: Vec<OutputDto> = super::outputs::filter(outputs, query.run.as_deref())
        .into_iter()
        .map(output_dto)
        .collect();
    Ok(Json(OutputListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }))
}

/// A provider-signed link to one output, for a member of its project.
/// A member downloaded one of a project's build outputs (#1310): what the
/// audit's repeated-downloads rule counts. Ids only, never the file.
const OUTPUT_DOWNLOADED: &str = "artifact_output.downloaded";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: "studio-artifact-ingest",
        action: OUTPUT_DOWNLOADED,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &[
            "GET /studio-artifact-ingest/v1/outputs/{output_id}/download",
            "GET /studio-artifact-ingest/v1/outputs/{output_id}/content",
        ],
        detail: &["output_id", "asset_id", "via"],
        summary: "A member downloaded a build output of a project: a signed link handed out, \
                  or the file streamed through Studio; never the file.",
    }
}

/// Note a download of `output_id` in the project's audit, `via` a signed
/// link or Studio's stream.
async fn note_download(
    ingest: &Ingest,
    ctx: &SecurityContext,
    project_id: Uuid,
    output_id: &str,
    asset_id: Option<&str>,
    via: &str,
) {
    let event = studio_kit_ports::audit::AuditEvent::new(
        ctx,
        project_id,
        "studio-artifact-ingest",
        OUTPUT_DOWNLOADED,
    )
    .on(output_id.to_owned())
    .with(serde_json::json!({
        "output_id": output_id,
        "asset_id": asset_id,
        "via": via,
    }));
    studio_kit_ports::audit::Audit::new(ingest.hub.clone())
        .note(ctx, event)
        .await;
}

async fn get_output_download(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    axum::extract::Path(output_id): axum::extract::Path<String>,
    Query(query): Query<OutputDownloadQuery>,
) -> ApiResult<JsonBody<OutputDownloadDto>> {
    let project_id = BuildQuery {
        project_id: query.project_id.clone(),
    }
    .project()?;
    let svc = ingest.get()?;
    let (am, _) = reachable_project(&ingest, &ctx, project_id).await?;
    let url = svc
        .output_download_link(
            &ctx,
            am.as_ref(),
            project_id,
            output_id.trim(),
            query.asset_id.as_deref(),
        )
        .await
        .map_err(|e| output_refusal(e, &output_id))?;
    // A link to Studio's own stream is noted when the stream is read, once.
    if !url.contains("/outputs/") || !url.contains("/content") {
        note_download(
            &ingest,
            &ctx,
            project_id,
            output_id.trim(),
            query.asset_id.as_deref(),
            "link",
        )
        .await;
    }
    Ok(Json(OutputDownloadDto { url }))
}

/// A refused download as a problem.
fn output_refusal(e: super::builds::BuildRefusal, output_id: &str) -> CanonicalError {
    use super::builds::BuildRefusal;
    match e {
        BuildRefusal::NotFound(why) => StudioArtifactIngestError::not_found(why)
            .with_resource(output_id.to_owned())
            .create(),
        BuildRefusal::Invalid(why) => StudioArtifactIngestError::failed_precondition()
            .with_precondition_violation("output".to_owned(), why, "NOT_DOWNLOADABLE")
            .create(),
        BuildRefusal::Provider(why) => StudioArtifactIngestError::failed_precondition()
            .with_precondition_violation("provider".to_owned(), why, "DOWNLOAD_REFUSED")
            .create(),
        other => build_problem(other),
    }
}

/// One output's bytes, streamed through Studio, for a member of its project:
/// where the provider serves the file itself and signs no link.
async fn get_output_content(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ingest): Extension<Ingest>,
    axum::extract::Path(output_id): axum::extract::Path<String>,
    Query(query): Query<OutputDownloadQuery>,
) -> ApiResult<axum::response::Response> {
    use axum::http::header;
    let project_id = BuildQuery {
        project_id: query.project_id.clone(),
    }
    .project()?;
    let svc = ingest.get()?;
    let (am, _) = reachable_project(&ingest, &ctx, project_id).await?;
    let upstream = svc
        .output_download(
            &ctx,
            am.as_ref(),
            project_id,
            output_id.trim(),
            query.asset_id.as_deref(),
        )
        .await
        .map_err(|e| output_refusal(e, &output_id))?;
    note_download(
        &ingest,
        &ctx,
        project_id,
        output_id.trim(),
        query.asset_id.as_deref(),
        "stream",
    )
    .await;
    let mut out = axum::response::Response::builder().status(StatusCode::OK);
    for name in [header::CONTENT_TYPE, header::CONTENT_LENGTH] {
        if let Some(value) = upstream.headers().get(&name) {
            out = out.header(name, value.clone());
        }
    }
    let disposition = upstream
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .cloned()
        .unwrap_or_else(|| header::HeaderValue::from_static("attachment"));
    out.header(header::CONTENT_DISPOSITION, disposition)
        .body(axum::body::Body::from_stream(upstream.bytes_stream()))
        .map_err(|e| {
            CanonicalError::internal(format!("could not answer the download: {e}")).create()
        })
}

async fn scoped_entries(
    service: &Arc<IngestService>,
    ctx: &SecurityContext,
    type_leaf: &str,
    scope: &str,
) -> ApiResult<Vec<(String, serde_json::Value)>> {
    Ok(service
        .list_in_scope(ctx, Some(type_leaf), scope)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        .into_iter()
        .map(|node| (node.instance_id, node.value))
        .collect())
}

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Option<Arc<IngestService>>,
    hub: Arc<ClientHub>,
) -> Router {
    let router = OperationBuilder::post("/studio-artifact-ingest/v1/sync")
        .operation_id("studio_artifact_ingest.sync")
        .summary("Enqueue a background sync of a connector source into the graph")
        .description(
            "Checks the connector token -- it must be held by a connection of the \
             organization the sync is for, its workspaces or projects, else 400 \
             `CONNECTION_NOT_OWNED` -- then queues a durable `artifact.ingest` \
             run: issues and pull requests from the API, and files from a \
             shallow git clone (or the tree API when no volume is mounted). \
             Answers 202 with the `run_id`: follow it at \
             `GET /studio-tasks/v1/runs/{run_id}`, which can also cancel or retry it. \
             Send an `Idempotency-Key` header to make a retry of this request safe: \
             a repeat with the same key answers the same run.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .param(crate::idempotency::param())
        .json_request::<SyncRequest>(openapi, "Source to ingest")
        .handler(sync)
        .json_response_with_schema::<SyncEnqueued>(openapi, StatusCode::ACCEPTED, "Sync enqueued")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-artifact-ingest/v1/builds")
        .operation_id("studio_artifact_ingest.upsert_build")
        .summary("Record a build the IDE ran: its start, or its end")
        .description(
            "ADR-0045 phase 2. The IDE's Build and Run, in a desktop or a session, \
             report a build's start (`running`) and its end (`passed`, `failed`, \
             `cancelled`) under one `build_id`; the end lands on the start. The \
             record is a `build` node in the project's graph, listed by \
             `GET /nodes?type=build&scope=<project>`. A build that ended is not \
             changed: a further report is 400 `BUILD_FINISHED`.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project the build belongs to")
        .json_request::<BuildReportRequest>(openapi, "The build's start or end")
        .handler(upsert_build)
        .json_response_with_schema::<ArtifactNodeDto>(
            openapi,
            StatusCode::OK,
            "The build as recorded",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-artifact-ingest/v1/builds/dispatch")
        .operation_id("studio_artifact_ingest.start_build")
        .summary("Start the project's build workflow in CI")
        .description(
            "ADR-0045 phase 3. Starts a run of the project's build workflow \
                 (`project.config` `build`), or of the workflow and repository the \
                 request names, through the connection of that project repository \
                 (`workflow_dispatch`). Only a connection the project's organization \
                 owns is used (400 `CONNECTION_NOT_OWNED`); the provider's refusal is \
                 400 `CI_REFUSED`. The run arrives with the next sync.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "project_id",
            true,
            "The project whose build workflow to start",
        )
        .json_request::<BuildDispatchRequest>(openapi, "Which workflow, on which ref")
        .handler(start_build)
        .json_response_with_schema::<BuildDispatchedDto>(openapi, StatusCode::ACCEPTED, "Started")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-artifact-ingest/v1/reconcile")
        .operation_id("studio_artifact_ingest.reconcile_repositories")
        .summary("Forget repositories a project no longer has attached")
        .description(
            "Forgets, in one attachment scope, every synced repository that is \
             not in `keep` — its issues, pull requests, files, comments and \
             commits, and the document bindings of its files. Called when a \
             repository is detached, so the project stops listing what it let \
             go of. Attaching it again later syncs it as before.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ReconcileRequest>(openapi, "Scope and the repositories it keeps")
        .handler(reconcile)
        .json_response_with_schema::<ReconcileResponse>(
            openapi,
            StatusCode::OK,
            "What was forgotten",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-artifact-ingest/v1/sources/detach")
        .operation_id("studio_artifact_ingest.detach_source")
        .summary("Detach a source from a project, durably")
        .description(
            "Takes the repository `clone_url` names out of the project's config \
             (`sources[]`, the rest of the config untouched) and forgets everything \
             synced from it into the project — issues, pull requests, files, \
             comments, commits and the document bindings of its files — as one \
             `artifact.source_detach` run on studio-tasks, resumable step by step. \
             Answers 202 with the run; poll `GET /studio-tasks/v1/runs/{run_id}`. \
             404 when the project is not the caller's to reach or its config lists \
             no such source. A sync of the same repository still running finishes \
             first. Send an `Idempotency-Key` header to make a retry of this request \
             safe. Nothing is pruned when the config still names the same repository \
             through another source.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .param(crate::idempotency::param())
        .query_param("project_id", true, "The project to detach the source from")
        .json_request::<DetachSourceRequest>(openapi, "The source to detach")
        .handler(detach_source)
        .json_response_with_schema::<SourceDetachQueued>(
            openapi,
            StatusCode::ACCEPTED,
            "Detach queued",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/source-activity")
        .operation_id("studio_artifact_ingest.list_source_activity")
        .summary("A week of movement per repository, from the graph a sync filled")
        .description(
            "Pull requests and commits per repository over a window of days, folded from the \
             `pull_request` and `commit` nodes an ingest run wrote. A repository nobody has \
             synced reports nothing rather than reporting a plausible seven.\n\n\
             THE WINDOW IS CLOSED AT ONE END ONLY, on purpose. `open` counts pull requests open \
             right now however old they are — one opened three weeks ago and still open is the \
             one most worth seeing, and windowing it would hide exactly that. `merged` and \
             `commits` are windowed, because those are rates: what is interesting about a merge \
             is that it happened recently.\n\n\
             `days` is one bucket per day, oldest first, and always as long as the window — so a \
             sparkline never has to guess its own axis and a quiet repository draws a flat line \
             rather than nothing. Every row is measured against ONE instant, so a render \
             spanning midnight cannot put two repositories on different axes.\n\n\
             This used to be folded in the portal, which paged `pull_request` and `commit` \
             newest-first until it fell out of the window — commits outnumber everything else in \
             a repository, and the projection cannot narrow by a payload field, so each of those \
             pages was a slice of the tenant's whole typed node set.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("scope", true, "Workspace or project tenant to count within")
        .query_param("days", false, "Days of movement, ending today (default 7)")
        .handler(source_activity)
        .json_response_with_schema::<SourceActivityListDto>(
            openapi,
            StatusCode::OK,
            "Movement per repository",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/activity")
        .operation_id("studio_artifact_ingest.list_activity")
        .summary("What was checked and what was said, in one feed")
        .description(
            "Spec-quality checks and repository comments for one project, in one list, newest \
             first. An undated row sorts LAST rather than first: a missing timestamp at the top \
             would put the least informative rows where the most recent ones belong, and \
             findings written before `recorded_at` existed are exactly that case.\n\n\
             WHAT THE HISTORY CAN SAY, and what it cannot. A `spec_finding`'s instance id is \
             keyed on (detector, subject), so re-running a detector UPSERTS: there is one \
             finding per detector per document, carrying when it was last produced. That is a \
             current state with a timestamp on it, not a log, so the feed shows the latest check \
             per document and nothing before it. Comments are the other half and are a genuine \
             history — every comment a sync pulled is its own node with its own `created_at`.\n\n\
             A check is named by the document it is about: the binding's name first, then the \
             node's own path, then its id. A row naming an opaque id is still a row somebody can \
             chase, and dropping it would hide a check that really happened. When the documents \
             gear is not here the names are simply absent and rows read by path.\n\n\
             Each item names what it happened to by `document_id`, an entry of `included.documents` \
             (sent once however many items name it): a comment's pull request or issue -- its \
             number, title, state, address and repository -- and a check's document. `by_bot` \
             marks an automation account (a CI bot, an app, a project access token), read off \
             its login; a comment carries its opening words as `text` and its address as `url`.\n\n\
             ONE PAGE AT A TIME. `limit` events (100 when not given; a larger value than 200 \
             is clamped to 200), and `next_cursor` when older ones follow: send it back as \
             `cursor`, unchanged, for the next page. It is absent on the last page. The cursor \
             is the page's last event, not a position: what arrives while a reader pages lands \
             ahead of it, and the pages after it neither skip nor repeat an event (a check run \
             again moves to the head, as a new event does). `total` \
             counts the whole feed as its first page found it, and the pages after it say the \
             same number. A page reads at most `limit + 1` events of each kind, and what its \
             comments are on. The order is by the event's time as text (RFC 3339, so newest \
             first), then by `id`; the time is a check's `recorded_at` and a comment's \
             `created_at`, else its `updated_at`.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project whose feed to read")
        .query_param(
            "limit",
            false,
            "Events on the page, newest first: 100 when not given, at most 200",
        )
        .query_param(
            "cursor",
            false,
            "Where the page starts: the previous page's `next_cursor`, unchanged",
        )
        .handler(activity_feed)
        .json_response_with_schema::<ActivityFeedListDto>(
            openapi,
            StatusCode::OK,
            "A page of the feed",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/runs")
        .operation_id("studio_artifact_ingest.list_ci_runs")
        .summary("A project's CI runs, by revision or branch: execution evidence")
        .description(
            "The workflow runs the last sync kept for one project (ADR-0045), newest first, \
             narrowed to a revision (a full or short sha) or a branch: workflow, revision, \
             branch, status, conclusion and when. `latest_completed` names the newest \
             completed run on a mainline (main, master, trunk), else the newest completed run \
             — what a `tests` stage gate reads (issue #783). Each run carries the jobs of \
             the attempt it is at, with the step a failed job failed at, once a sync has \
             read them. As fresh as the last sync.\n\n\
             Read as `POST /studio-domain-model/v1/query` reads: the caller needs \
             `domain.view` (403 without it, 503 while it cannot be asked), and only \
             runs of projects the grant admits are listed.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param("revision", false, "A full or short commit sha")
        .query_param("branch", false, "A branch name")
        .handler(list_ci_runs)
        .json_response_with_schema::<CiRunListDto>(openapi, StatusCode::OK, "The runs")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/outputs")
        .operation_id("studio_artifact_ingest.list_outputs")
        .summary("What a project's builds produced: CI artifacts and releases")
        .description(
            "The files CI runs kept (`build_artifact`: name, size, the run from `/runs` \
             that kept it, when the provider drops it) and the repositories' releases with \
             their attached files (`release`), newest first, as the last sync read them. \
             Only descriptions: download one with `GET /outputs/{output_id}/download`. \
             `kind` keeps one of the two; `run` keeps one run's artifacts.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param("kind", false, "build_artifact or release")
        .query_param("run", false, "A run id from /runs")
        .handler(list_outputs)
        .json_response_with_schema::<OutputListDto>(openapi, StatusCode::OK, "The outputs")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/outputs/{output_id}/download")
        .operation_id("studio_artifact_ingest.get_output_download")
        .summary("A short-lived link that downloads one output")
        .description(
            "For a member of the project: asks the provider, through the connection of the \
             project repository the output came from, for its own signed link to the file \
             (a CI artifact's zip, or the release file `asset_id` names) and answers it as \
             `url`. The link works without a credential for about a minute, so open it at \
             once and do not keep it; the bytes go from the provider to the browser and \
             never through Studio. A link rather than a redirect, because a browser \
             navigation does not carry the bearer token. 400 `NOT_DOWNLOADABLE` for an \
             expired artifact or a release without `asset_id`; 400 `DOWNLOAD_REFUSED` with \
             the provider's words; 400 `CONNECTION_NOT_OWNED` as for Build in CI; 400 \
             `DOWNLOAD_NEEDS_APPROVAL` where the edition guarantees build protection, which \
             holds every output's download until a reviewer approves it.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("output_id", "An output id from /outputs")
        .query_param("project_id", true, "The project")
        .query_param("asset_id", false, "For a release: which of its files")
        .handler(get_output_download)
        .json_response_with_schema::<OutputDownloadDto>(openapi, StatusCode::OK, "The link")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/outputs/{output_id}/content")
        .operation_id("studio_artifact_ingest.get_output_content")
        .summary("One output's file, streamed through Studio")
        .description(
            "For a member of the project, where the provider serves the file itself and signs \
             no link (a GitLab with its artifacts on local storage): `GET /outputs/{output_id}/\
             download` then answers this route's path as `url`. Fetches the file through the \
             connection of the project repository the output came from and streams it on with \
             its type and `Content-Disposition: attachment`; the connection's token never \
             reaches the browser. Call it with the bearer token and save the body. The same \
             refusals as `/download`: 400 `NOT_DOWNLOADABLE`, 400 `DOWNLOAD_REFUSED`, 400 \
             `CONNECTION_NOT_OWNED`, 400 `DOWNLOAD_NEEDS_APPROVAL`; 404 for an output that is \
             not the project's.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("output_id", "An output id from /outputs")
        .query_param("project_id", true, "The project")
        .query_param("asset_id", false, "For a release: which of its files")
        .handler(get_output_content)
        .text_response(StatusCode::OK, "The file", "application/octet-stream")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/open-pull-requests")
        .operation_id("studio_artifact_ingest.list_open_pull_requests")
        .summary("A project's or workspace's open pull requests, each with who it is waiting on")
        .description(
            "Every open pull request of one project, from the `pull_request` nodes the last \
             sync wrote, each put in exactly one bucket: `review` (somebody asked to review it \
             has not), `author` (changes were asked for, conversations are open, or it was \
             only commented on), `merge` (approved, nothing outstanding), `draft`, or `nobody` \
             (open, not a draft, and nobody was asked — the stuck ones). The rules are in \
             `artifact_ingest/pull_request_waits.rs`. Longest-quiet first.\n\n\
             AS FRESH AS THE LAST SYNC, not as the provider: a review given since then is not \
             here until the project syncs again. Reviews are read for at most 200 open pull \
             requests per repository; past that, and on a provider whose reviews Studio does \
             not read, `review_decision` is null and a pull request nobody was asked about \
             says its reviews could not be read.\n\n\
             An account is shown as a person only where a member of the project's \
             organization has CONFIRMED it as theirs; anything less names nobody. \
             `members_known: false` means the directory could not be asked, and then no \
             account is called an outsider. Group by `waiting_on` on the client: a pull \
             request waiting on two reviewers is in both of their queues.\n\n\
             `workspace_id` instead of `project_id` reads every project of the workspace; a \
             repository two of them sync is listed once, under the first. \
             `waiting_on=me` keeps only what waits on the caller — matched as a person \
             through the accounts they confirmed, so it is empty while they have confirmed \
             none.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "project_id",
            false,
            "The project whose pull requests to read (or give workspace_id)",
        )
        .query_param(
            "workspace_id",
            false,
            "Every project of this workspace instead of one project",
        )
        .query_param(
            "waiting_on",
            false,
            "`me`: only the pull requests waiting on the caller",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first pull request",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(open_pull_requests)
        .json_response_with_schema::<WaitingPullRequestListDto>(
            openapi,
            StatusCode::OK,
            "Open pull requests and who they are waiting on",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/nodes")
        .operation_id("studio_artifact_ingest.list_nodes")
        .summary("List ingested artifact nodes")
        .description(
            "Reads back the artifact nodes upserted by /sync, optionally \
             filtered to a type (issue, pull_request, repo).\n\n\
             Read as `POST /studio-domain-model/v1/query` reads: the caller needs \
             `domain.view` (403 without it, 503 while it cannot be asked), and only \
             nodes of projects the grant admits are listed and counted.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "type",
            false,
            "GTS type id, or its bare leaf (issue, repo, ...)",
        )
        .query_param("scope", false, "Workspace or project tenant to scope to")
        .query_param("repo", false, "Instance id of the repo node to filter by")
        .query_param(
            "sort",
            false,
            "`updated` for newest first; default is by instance id",
        )
        .query_param(
            "q",
            false,
            "Case-insensitive substring over title/author/path/number",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first node",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_nodes)
        .json_response_with_schema::<ArtifactNodeListResponse>(
            openapi,
            StatusCode::OK,
            "Ingested nodes",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-artifact-ingest/v1/edges")
        .operation_id("studio_artifact_ingest.list_edges")
        .summary("List relations between ingested artifact nodes")
        .description(
            "Reads back the relations upserted by /sync — authored_by, modifies, \
             artifact_of, contains — as endpoint instance-id pairs, so the portal \
             can draw links between the nodes it already holds.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("scope", false, "Workspace or project tenant to scope to")
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first edge",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_edges)
        .json_response_with_schema::<ArtifactEdgeListResponse>(
            openapi,
            StatusCode::OK,
            "Ingested relations",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-artifact-ingest/v1/quality")
        .operation_id("studio_artifact_ingest.save_quality")
        .summary("Persist spec-quality detector results into the artifact graph")
        .description(
            "Upserts, per document, a spec_finding node (bloat/traceability/leak/\
             purpose) with its finding_on edge, plus the derived document↔document \
             relations (duplicates, traces_to) the portal built from a detector \
             result. Idempotent by (detector, document).",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<QualityFindingsRequest>(openapi, "Findings and derived links")
        .handler(save_quality)
        .json_response_with_schema::<QualityFindingsResponse>(
            openapi,
            StatusCode::OK,
            "Upsert counts",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-artifact-ingest/v1/search")
        .operation_id("studio_artifact_ingest.search")
        .summary("Search the artifact graph (semantic when embeddings exist, else lexical)")
        .description(
            "Ranks artifact nodes against a free-text query. With node embeddings \
             present the store runs hybrid retrieval (vector similarity seeds a \
             graph walk, filtered by text); without them it falls back to a \
             lexical full-text match. The request shape is identical either way.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<SearchRequest>(openapi, "Query text and limit")
        .handler(search)
        .json_response_with_schema::<ArtifactNodeListResponse>(
            openapi,
            StatusCode::OK,
            "Ranked matches, most relevant first",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-artifact-ingest/v1/files")
        .operation_id("studio_artifact_ingest.add_file")
        .summary("Register an uploaded or generated project artifact")
        .description(
            "Registers a file-storage object reference as a standard `file` node, \
             scoped by organization, workspace and project. The object bytes are \
             never sent to Graph Storage. Origin is `manual` or `generated`; \
             repository-ingested files use the separate sync path. Idempotent by \
             (project, path).",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ManualFileRequest>(openapi, "File to store")
        .handler(add_file)
        .json_response_with_schema::<ManualFileResponse>(openapi, StatusCode::OK, "Stored file id")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(Ingest::new(service, hub)))
}

#[cfg(test)]
#[path = "read_access_tests.rs"]
mod read_access_tests;
