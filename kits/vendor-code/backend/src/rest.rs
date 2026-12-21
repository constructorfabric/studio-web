//! The routes under `/studio-vendor-code/v1`: the vendor's snapshot of its
//! code, published into a company's repository in the installation's Git.
//!
//! Who may publish is who may use both connections: the vendor's (to read its
//! repository) and the installation Git's (to write the company's). Both are
//! resolved with the caller's identity before the run is queued, so a wrong id
//! or an unreadable token is answered at once rather than found by a poll.
//!
//! A snapshot's run is filed under the source's tenant -- the vendor's
//! organization -- so `GET /snapshots?tenant=` lists what that organization
//! published, to whoever reaches it.
//!
//! A snapshot published from a project (`project_id`, Project › Shared with)
//! is a vendor organization's alone (ADR-0073 Amendment 4): any project of an
//! organization a platform administrator marked a vendor may be shared, and a
//! project of any other organization is refused.

use std::sync::Arc;

use axum::extract::Query;
use axum::{Extension, Router};
use serde::Deserialize;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::git::GitConnections;
use studio_kit_ports::org::OrganizationVendors;
use studio_kit_ports::pagination::PageQuery;
use studio_kit_ports::reach::NotReached;
use studio_kit_ports::tasks::{NewRun, RecentRuns, RunRecord, TASK_QUEUE_INSTANCE_ID, TaskQueue};

use super::snapshot::ref_ok;
use super::task::{Side, SnapshotPayload, TASK_TYPE};

#[resource_error(gts_id!("cf.studio._.vendor_code.v1~"))]
pub struct VendorCodeError;

pub(crate) struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

pub struct State {
    pub hub: Arc<ClientHub>,
}

fn invalid(field: &str, why: impl Into<String>) -> CanonicalError {
    VendorCodeError::invalid_argument()
        .with_field_violation(field, why.into(), "INVALID")
        .create()
}

fn unavailable(why: impl Into<String>) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(why.into())
        .create()
}

/// A repository path: `owner/name`, or a GitLab group path of any depth.
pub use super::share::repository_ok;

/// One side of a snapshot.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SnapshotSideRequest {
    /// The connection that reaches the repository.
    pub connection_id: Uuid,
    /// The tenant the connection is looked up from; the caller's when absent.
    pub tenant: Option<Uuid>,
    /// `group/subgroup/name` (GitLab) or `owner/name` (GitHub).
    pub repository: String,
}

/// A snapshot to publish.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct VendorSnapshotRequest {
    /// The vendor's repository, read through the vendor's connection.
    pub source: SnapshotSideRequest,
    /// The vendor's branch, tag or commit to take the tree of.
    pub git_ref: String,
    /// The company's repository in the installation's Git; made when missing.
    pub target: SnapshotSideRequest,
    /// The product's name in the commit's subject, "Learn v1.4 snapshot";
    /// the source repository's last segment when absent.
    pub label: Option<String>,
    /// The company the snapshot is for, as the record names it.
    pub company: Option<String>,
    /// Whether a repository made by the run is private (default true).
    pub private: Option<bool>,
    /// The vendor's project it is published from, if any: recorded on the
    /// run, so the project's "Shared with" tab finds it. The project's
    /// organization must be a vendor, and the source's.
    pub project_id: Option<Uuid>,
}

/// The queued snapshot.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct VendorSnapshotAcceptedDto {
    /// The studio-tasks run: `GET /studio-tasks/v1/runs/{run_id}`; its result
    /// is the snapshot's record.
    pub run_id: String,
    pub status: String,
}

fn side(
    field: &str,
    s: &SnapshotSideRequest,
    ctx: &SecurityContext,
) -> Result<Side, CanonicalError> {
    if !repository_ok(&s.repository) {
        return Err(invalid(
            &format!("{field}.repository"),
            "a repository is owner/name or group/subgroup/name",
        ));
    }
    Ok(Side {
        tenant: s.tenant.unwrap_or_else(|| ctx.subject_tenant_id()),
        connection_id: s.connection_id,
        repository: s.repository.trim().trim_matches('/').to_owned(),
    })
}

/// The payload a request asks for, checked.
pub fn payload_of(
    req: VendorSnapshotRequest,
    ctx: &SecurityContext,
) -> Result<SnapshotPayload, CanonicalError> {
    let source = side("source", &req.source, ctx)?;
    let target = side("target", &req.target, ctx)?;
    let git_ref = req.git_ref.trim().to_owned();
    if !ref_ok(&git_ref) {
        return Err(invalid("git_ref", "a branch, tag or commit"));
    }
    let label = req
        .label
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty() && l.len() <= 80 && !l.contains('\n'))
        .unwrap_or_else(|| {
            let last = source.repository.rsplit('/').next().unwrap_or("Vendor");
            let mut c = last.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        });
    Ok(SnapshotPayload {
        source,
        git_ref,
        target,
        label,
        private: req.private.unwrap_or(true),
        company: req
            .company
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty()),
        project_id: req.project_id,
        share: None,
        target_in_git_space: false,
    })
}

/// Reason of the refusal to share a project of an organization that is no
/// vendor.
pub const NOT_A_VENDOR: &str = "NOT_A_VENDOR";

/// May `project`'s code be shared from `source` (the vendor's organization)?
/// Only when the project is that organization's and the organization is a
/// vendor (ADR-0073 Amendment 4).
pub async fn shared_by_a_vendor(
    vendors: &dyn OrganizationVendors,
    ctx: &SecurityContext,
    project: Uuid,
    source: Uuid,
) -> Result<(), CanonicalError> {
    let found = vendors.vendor_of(ctx, project).await.map_err(|e| {
        unavailable(format!(
            "whether the organization is a vendor is unknown: {e:#}"
        ))
    })?;
    match found {
        None => Err(
            VendorCodeError::not_found(format!("project {project} is not found"))
                .with_resource(project.to_string())
                .create(),
        ),
        Some((org, _)) if org != source => Err(invalid(
            "project_id",
            "the project is not the source organization's",
        )),
        Some((_, false)) => Err(VendorCodeError::permission_denied()
            .with_reason(NOT_A_VENDOR)
            .create()),
        Some((_, true)) => Ok(()),
    }
}

async fn publish_snapshot(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Json(req): Json<VendorSnapshotRequest>,
) -> ApiResult<(StatusCode, JsonBody<VendorSnapshotAcceptedDto>)> {
    let payload = payload_of(req, &ctx)?;
    if let Some(project) = payload.project_id {
        let vendors = st
            .hub
            .get::<dyn OrganizationVendors>()
            .map_err(|_| unavailable("organizations are not available in this deployment"))?;
        shared_by_a_vendor(vendors.as_ref(), &ctx, project, payload.source.tenant).await?;
    }
    let connections = st
        .hub
        .get::<dyn GitConnections>()
        .map_err(|_| unavailable("connections are not available in this deployment"))?;
    // The source's proof is what the run is filed on.
    let mut source_at = None;
    for (field, s) in [("source", &payload.source), ("target", &payload.target)] {
        // Each side's connection is read in its own organization: credstore
        // answers an organization's connection token only there, and the
        // vendor's and the company's are two organizations.
        // Only an organization the caller is shown to reach: the core's
        // proof, the caller acting there.
        let in_side = studio_kit_ports::reach::reach(&st.hub, &ctx, s.tenant)
            .await
            .map_err(|e| match e {
                NotReached::Refused(tenant) => {
                    VendorCodeError::not_found(format!("tenant {tenant} is not found"))
                        .with_resource(tenant.to_string())
                        .create()
                }
                NotReached::Unavailable(why) => unavailable(why),
            })?;
        connections
            .open(in_side.acting(), s.tenant, s.connection_id)
            .await
            .map_err(|e| {
                invalid(
                    &format!("{field}.connection_id"),
                    format!("the connection cannot be used: {e:#}"),
                )
            })?;
        if field == "source" {
            source_at = Some(in_side);
        }
    }
    let source_at = source_at.ok_or_else(|| {
        CanonicalError::internal("the source organization was not reached").create()
    })?;
    let queue = st
        .hub
        .get_scoped::<dyn TaskQueue>(&ClientScope::gts_id(TASK_QUEUE_INSTANCE_ID))
        .map_err(|_| unavailable("background work is not available in this deployment"))?;
    // One company repository takes one snapshot at a time.
    let partition = format!(
        "{}:{}",
        payload.target.connection_id, payload.target.repository
    );
    let value = serde_json::to_value(&payload)
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let run_id = queue
        .enqueue(
            &source_at,
            NewRun {
                // The vendor's organization: where its snapshots are listed.
                tenant: source_at.tenant(),
                task_type: TASK_TYPE,
                payload: value,
                partition_key: Some(&partition),
                idempotency_key: None,
                coalesce_queued: true,
                notify_workspace_id: None,
            },
        )
        .await
        .map_err(|e| unavailable(format!("the snapshot could not be queued: {e:#}")))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(VendorSnapshotAcceptedDto {
            run_id: run_id.to_string(),
            status: "queued".to_owned(),
        }),
    ))
}

/// One snapshot an organization published, as its run has it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct VendorSnapshotDto {
    /// The studio-tasks run: `GET /studio-tasks/v1/runs/{run_id}?tenant=`.
    pub run_id: String,
    /// `queued` | `running` | `succeeded` | `failed` | `cancelled`.
    pub status: String,
    pub source_connection_id: String,
    /// The vendor's repository.
    pub source_repository: String,
    /// The vendor's branch, tag or commit asked for.
    pub git_ref: String,
    /// The tenant the company's connection is looked up from: its organization.
    pub target_tenant: String,
    pub target_connection_id: String,
    /// The company's repository.
    pub target_repository: String,
    pub label: String,
    pub company: Option<String>,
    pub private: bool,
    /// The vendor's project it was published from, if any.
    pub project_id: Option<String>,
    /// The company's branch the snapshot went on, once it succeeded.
    pub branch: Option<String>,
    /// The snapshot commit, once it succeeded.
    pub commit: Option<String>,
    /// The vendor's commit whose tree it is, once it succeeded.
    pub source_commit: Option<String>,
    /// The run made the company's repository.
    pub created_repository: Option<bool>,
    /// The branch already held this vendor commit: nothing was pushed.
    pub already_published: Option<bool>,
    /// The phase the run last reported.
    pub progress: Option<String>,
    pub summary: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
    /// The subject who asked for it.
    pub requested_by: String,
    pub created_at: String,
    pub finished_at: Option<String>,
}

/// An organization's snapshots, newest first.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct VendorSnapshotListDto {
    pub items: Vec<VendorSnapshotDto>,
    /// Every snapshot the organization has, across pages: another page exists
    /// exactly when `offset + items.len() < total`.
    pub total: u32,
}

#[derive(Debug, Deserialize)]
pub struct SnapshotsQuery {
    /// The vendor's organization; the caller's home when absent.
    #[serde(default)]
    tenant: Option<Uuid>,
    /// `?offset=&limit=` (docs/api-conventions.md B2): default 50, at most 200.
    #[serde(flatten)]
    page: PageQuery,
}

fn rfc3339(at: time::OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| at.unix_timestamp().to_string())
}

/// A run of [`TASK_TYPE`] as a snapshot; `None` for a payload that is not one.
pub fn record_of(run: RunRecord) -> Option<VendorSnapshotDto> {
    let p: SnapshotPayload = serde_json::from_value(run.payload).ok()?;
    let result = run.result.unwrap_or(serde_json::Value::Null);
    let text = |key: &str| {
        result
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let flag = |key: &str| result.get(key).and_then(serde_json::Value::as_bool);
    Some(VendorSnapshotDto {
        run_id: run.id.to_string(),
        status: run.state,
        source_connection_id: p.source.connection_id.to_string(),
        source_repository: p.source.repository,
        git_ref: p.git_ref,
        target_tenant: p.target.tenant.to_string(),
        target_connection_id: p.target.connection_id.to_string(),
        target_repository: p.target.repository,
        label: p.label,
        company: p.company,
        private: p.private,
        project_id: p.project_id.map(|id| id.to_string()),
        branch: text("branch"),
        commit: text("commit"),
        source_commit: text("source_commit"),
        created_repository: flag("created_repository"),
        already_published: flag("already_published"),
        progress: run.progress,
        summary: run.summary,
        error: run.last_error,
        requested_by: run.requested_by.to_string(),
        created_at: rfc3339(run.created_at),
        finished_at: run.finished_at.map(rfc3339),
    })
}

/// `tenant`, as the core's proof that the caller reaches it; the caller's
/// home when absent.
async fn reached(
    st: &State,
    ctx: &SecurityContext,
    tenant: Option<Uuid>,
) -> Result<studio_kit_ports::reach::Reached, CanonicalError> {
    let tenant = tenant.unwrap_or_else(|| ctx.subject_tenant_id());
    studio_kit_ports::reach::reach(&st.hub, ctx, tenant)
        .await
        .map_err(|e| match e {
            NotReached::Refused(tenant) => {
                VendorCodeError::not_found(format!("tenant {tenant} is not found"))
                    .with_resource(tenant.to_string())
                    .create()
            }
            NotReached::Unavailable(why) => unavailable(why),
        })
}

async fn list_snapshots(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<SnapshotsQuery>,
) -> ApiResult<JsonBody<VendorSnapshotListDto>> {
    let at = reached(&st, &ctx, q.tenant).await?;
    let runs = st
        .hub
        .get::<dyn RecentRuns>()
        .map_err(|_| unavailable("background work is not available in this deployment"))?;
    let (runs, total) = runs
        .runs_of_type(
            &at,
            TASK_TYPE,
            q.page.offset() as u64,
            q.page.limit() as u64,
        )
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let items = runs.into_iter().filter_map(record_of).collect();
    let total = u32::try_from(total).unwrap_or(u32::MAX);
    Ok(Json(VendorSnapshotListDto { items, total }))
}

pub fn register_routes(router: Router, openapi: &dyn OpenApiRegistry, state: Arc<State>) -> Router {
    let router = OperationBuilder::get("/studio-vendor-code/v1/snapshots")
        .operation_id("studio_vendor_code.list_snapshots")
        .summary("The snapshots an organization published, newest first")
        .description(
            "Every `vendor_code.snapshot` run filed under `tenant` (the vendor's organization; \
             the caller's home when absent): the source repository and ref, the company's \
             repository, the run's status and, once it succeeded, the branch and commit it \
             pushed. Answered to whoever reaches the organization.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "tenant",
            false,
            "The vendor's organization, when it is not the caller's",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "1..=200 (default 50)", "integer")
        .handler(list_snapshots)
        .json_response_with_schema::<VendorSnapshotListDto>(openapi, StatusCode::OK, "Snapshots")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-vendor-code/v1/snapshots")
        .operation_id("studio_vendor_code.create_snapshot")
        .summary("Publish the vendor's code at a ref into a company's repository")
        .description(
            "Takes the tree of the vendor's repository at `git_ref`, through the vendor's \
             connection, and pushes it as one commit, without the vendor's history, into the \
             company's repository in the installation's Git, which the run makes (empty) when it \
             is missing. The first snapshot is `main`'s first commit; a later one goes on the \
             `vendor` branch over the previous snapshot, for the company to merge. The commit's \
             trailers record the source repository, the ref and the vendor's commit. Answers 202 \
             with the studio-tasks `run_id`: follow `GET /studio-tasks/v1/runs/{run_id}`, whose \
             result is the snapshot's record. Published from a project (`project_id`): the \
             project must be the source organization's, and that organization a vendor (403 \
             `NOT_A_VENDOR` otherwise, ADR-0073 Amendment 4).",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .handler(publish_snapshot)
        .json_request::<VendorSnapshotRequest>(openapi, "The source, its ref and the target")
        .json_response_with_schema::<VendorSnapshotAcceptedDto>(
            openapi,
            StatusCode::ACCEPTED,
            "The run to follow",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_groups_are_repositories_and_paths_that_climb_are_not() {
        for good in ["frontend/learn", "glasshouse/acme/learn", "a/b/c/d.e_f-g"] {
            assert!(repository_ok(good), "{good}");
        }
        for bad in [
            "learn",
            "",
            "a//b",
            "a/../b",
            "a/-b",
            "a/b c",
            "https://x/a/b",
        ] {
            assert!(!repository_ok(bad), "{bad}");
        }
    }

    fn run(state: &str, result: Option<serde_json::Value>) -> RunRecord {
        let side = |t: u128, repo: &str| {
            serde_json::json!({
                "tenant": Uuid::from_u128(t),
                "connection_id": Uuid::from_u128(t + 1),
                "repository": repo,
            })
        };
        RunRecord {
            id: Uuid::from_u128(9),
            state: state.to_owned(),
            payload: serde_json::json!({
                "source": side(1, "frontend/learn"),
                "git_ref": "v1.4",
                "target": side(3, "glasshouse/learn"),
                "label": "Learn",
                "company": "Constructor Labs",
            }),
            progress: Some("publishing".to_owned()),
            summary: None,
            result,
            last_error: None,
            requested_by: Uuid::from_u128(7),
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            finished_at: None,
        }
    }

    #[test]
    fn a_succeeded_run_is_a_snapshot_with_its_commit() {
        let dto = record_of(run(
            "succeeded",
            Some(serde_json::json!({
                "branch": "main",
                "commit": "abc123",
                "source_commit": "def456",
                "created_repository": true,
                "already_published": false,
            })),
        ))
        .unwrap();
        assert_eq!(dto.status, "succeeded");
        assert_eq!(dto.source_repository, "frontend/learn");
        assert_eq!(dto.git_ref, "v1.4");
        assert_eq!(dto.target_tenant, Uuid::from_u128(3).to_string());
        assert_eq!(dto.target_connection_id, Uuid::from_u128(4).to_string());
        assert_eq!(dto.target_repository, "glasshouse/learn");
        assert_eq!(dto.commit.as_deref(), Some("abc123"));
        assert_eq!(dto.branch.as_deref(), Some("main"));
        assert_eq!(dto.created_repository, Some(true));
        assert!(dto.private);
        assert_eq!(dto.company.as_deref(), Some("Constructor Labs"));
        assert_eq!(dto.created_at, "1970-01-01T00:00:00Z");
    }

    #[test]
    fn a_queued_run_has_no_commit_and_a_foreign_payload_is_no_snapshot() {
        let dto = record_of(run("queued", None)).unwrap();
        assert_eq!(dto.commit, None);
        assert_eq!(dto.progress.as_deref(), Some("publishing"));
        let mut other = run("succeeded", None);
        other.payload = serde_json::json!({ "project_id": "x" });
        assert!(record_of(other).is_none());
    }

    #[test]
    fn a_snapshot_names_the_project_it_was_published_from() {
        // A run queued before the field, or from Vendor snapshots, names none.
        assert_eq!(record_of(run("queued", None)).unwrap().project_id, None);
        let project = Uuid::from_u128(0x9a0e);
        let mut from_project = run("succeeded", None);
        from_project.payload["project_id"] = serde_json::json!(project);
        assert_eq!(
            record_of(from_project).unwrap().project_id,
            Some(project.to_string())
        );

        let ctx = SecurityContext::builder()
            .subject_id(Uuid::from_u128(7))
            .subject_type("user")
            .subject_tenant_id(Uuid::from_u128(1))
            .build()
            .unwrap();
        let side = |repository: &str| SnapshotSideRequest {
            connection_id: Uuid::from_u128(2),
            tenant: None,
            repository: repository.to_owned(),
        };
        let request = |project_id| VendorSnapshotRequest {
            source: side("frontend/learn"),
            git_ref: "v1.4".to_owned(),
            target: side("glasshouse/learn"),
            label: None,
            company: None,
            private: None,
            project_id,
        };
        let payload = payload_of(request(Some(project)), &ctx).unwrap();
        assert_eq!(payload.project_id, Some(project));
        // The queue's payload keeps it, and one without it reads as before.
        let value = serde_json::to_value(&payload).unwrap();
        assert_eq!(value["project_id"], serde_json::json!(project));
        let bare = serde_json::to_value(payload_of(request(None), &ctx).unwrap()).unwrap();
        assert!(bare.get("project_id").is_none());
    }

    /// The organizations of the test: `VENDOR` is a vendor, `COMPANY` is
    /// not; each has one project.
    struct Orgs;
    const VENDOR: Uuid = Uuid::from_u128(0x7e);
    const COMPANY: Uuid = Uuid::from_u128(0xc0);
    const VENDORS_PROJECT: Uuid = Uuid::from_u128(0x7e1);
    const COMPANYS_PROJECT: Uuid = Uuid::from_u128(0xc01);

    #[async_trait::async_trait]
    impl OrganizationVendors for Orgs {
        async fn vendor_of(
            &self,
            _: &SecurityContext,
            tenant: Uuid,
        ) -> anyhow::Result<Option<(Uuid, bool)>> {
            Ok(match tenant {
                VENDORS_PROJECT => Some((VENDOR, true)),
                COMPANYS_PROJECT => Some((COMPANY, false)),
                _ => None,
            })
        }
    }

    fn caller() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(7))
            .subject_type("user")
            .subject_tenant_id(VENDOR)
            .build()
            .unwrap()
    }

    /// ADR-0073 Amendment 4: any project of a vendor organization may be
    /// shared; a project of one that is no vendor may not.
    #[tokio::test]
    async fn a_vendors_project_is_shared_and_a_companys_is_refused() {
        let ctx = caller();
        assert!(
            shared_by_a_vendor(&Orgs, &ctx, VENDORS_PROJECT, VENDOR)
                .await
                .is_ok()
        );
        let refused = shared_by_a_vendor(&Orgs, &ctx, COMPANYS_PROJECT, COMPANY)
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CanonicalError::PermissionDenied { .. }),
            "{refused:?}"
        );
        assert!(format!("{refused:?}").contains(NOT_A_VENDOR), "{refused:?}");
    }

    #[tokio::test]
    async fn a_project_of_another_organization_or_none_is_not_shared() {
        let ctx = caller();
        // The vendor's project, but published as another organization's code.
        assert!(matches!(
            shared_by_a_vendor(&Orgs, &ctx, VENDORS_PROJECT, COMPANY).await,
            Err(CanonicalError::InvalidArgument { .. })
        ));
        // A project the caller does not reach.
        assert!(matches!(
            shared_by_a_vendor(&Orgs, &ctx, Uuid::from_u128(0xdead), VENDOR).await,
            Err(CanonicalError::NotFound { .. })
        ));
    }
}
