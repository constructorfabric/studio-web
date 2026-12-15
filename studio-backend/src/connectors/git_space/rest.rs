//! The Git space's routes (ADR-0087): an organization's status and request,
//! the platform administrator's list, decisions and settings.

use std::sync::Arc;

use axum::extract::Query;
use axum::{Extension, Router};
use serde::Deserialize;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::model::{GitSpaceRequest, Installation, Progress, Refusal, STATUSES};
use super::service::{Denied, GitSpaceService, SettingsView, Status};

/// Errors attributable to a Git space request.
#[resource_error(gts_id!("cf.studio.connector.git_space.v1~"))]
pub struct GitSpaceError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// The service; `None` where the connector gear has no service (no driver).
#[derive(Clone)]
pub struct GitSpaces(pub Option<Arc<GitSpaceService>>);

impl GitSpaces {
    fn get(&self) -> ApiResult<&Arc<GitSpaceService>> {
        self.0.as_ref().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail("Git spaces are not available in this deployment")
                .create()
        })
    }
}

/// The reason a caller who is not a platform administrator is refused with.
pub const PLATFORM_ADMIN_REQUIRED: &str = "PLATFORM_ADMIN_REQUIRED";
/// The reason a member who is not the organization's owner is refused with.
pub const OWNER_REQUIRED: &str = "ORGANIZATION_OWNER_REQUIRED";

fn answer(d: Denied, org: Option<Uuid>) -> CanonicalError {
    let subject = org.map(|o| o.to_string()).unwrap_or_default();
    match d {
        Denied::PlatformAdminRequired => GitSpaceError::permission_denied()
            .with_reason(PLATFORM_ADMIN_REQUIRED)
            .create(),
        Denied::OwnerRequired => GitSpaceError::permission_denied()
            .with_reason(OWNER_REQUIRED)
            .create(),
        Denied::NotFound => GitSpaceError::not_found("no such organization for this caller")
            .with_resource(subject)
            .create(),
        Denied::Refused(Refusal::NotFound) => GitSpaceError::not_found(Refusal::NotFound.message())
            .with_resource(subject)
            .create(),
        Denied::Refused(r @ Refusal::BadText(_)) => GitSpaceError::invalid_argument()
            .with_constraint(r.message())
            .create(),
        Denied::Refused(r) => GitSpaceError::failed_precondition()
            .with_precondition_violation(subject, r.message(), r.code())
            .create(),
        Denied::Failed(e) => CanonicalError::internal(format!("{e:#}")).create(),
    }
}

/// What provisioning has done.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceProgressDto {
    pub gitea_org: Option<String>,
    pub service_user: Option<String>,
    pub team_id: Option<i64>,
    pub member_added: bool,
    /// The organization's connection, once made.
    pub connection_id: Option<String>,
}

impl From<&Progress> for GitSpaceProgressDto {
    fn from(p: &Progress) -> Self {
        Self {
            gitea_org: p.gitea_org.clone(),
            service_user: p.service_user.clone(),
            team_id: p.team_id,
            member_added: p.member_added,
            connection_id: p.connection_id.map(|c| c.to_string()),
        }
    }
}

/// One organization's request for a Git space.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceRequestDto {
    pub organization_id: String,
    pub organization_name: String,
    /// pending | provisioning | ready | failed | rejected
    pub status: String,
    pub requested_by: String,
    pub requested_at: String,
    pub note: Option<String>,
    /// The platform administrator who decided, or `auto`.
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    /// Why it was rejected.
    pub reason: Option<String>,
    /// Why the last provisioning attempt stopped.
    pub last_error: Option<String>,
    /// The background run (`GET /studio-tasks/v1/runs/{id}`), when queued.
    pub run_id: Option<String>,
    pub progress: GitSpaceProgressDto,
    pub updated_at: String,
}

impl From<&GitSpaceRequest> for GitSpaceRequestDto {
    fn from(r: &GitSpaceRequest) -> Self {
        Self {
            organization_id: r.organization_id.to_string(),
            organization_name: r.organization_name.clone(),
            status: r.status.clone(),
            requested_by: r.requested_by.clone(),
            requested_at: r.requested_at.clone(),
            note: r.note.clone(),
            decided_by: r.decided_by.clone(),
            decided_at: r.decided_at.clone(),
            reason: r.reason.clone(),
            last_error: r.last_error.clone(),
            run_id: r.run_id.map(|i| i.to_string()),
            progress: (&r.progress).into(),
            updated_at: r.updated_at.clone(),
        }
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceRequestListDto {
    pub items: Vec<GitSpaceRequestDto>,
    /// Every request there is: the list is never paged.
    pub total: u32,
}

/// An organization's Git space as it sees it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceStatusDto {
    pub organization_id: String,
    /// The platform has an installation Git to make a space in.
    pub available: bool,
    /// The organization holds a Gitea connection to the installation Git.
    pub connected: bool,
    pub request: Option<GitSpaceRequestDto>,
}

impl From<&Status> for GitSpaceStatusDto {
    fn from(s: &Status) -> Self {
        Self {
            organization_id: s.organization_id.to_string(),
            available: s.available,
            connected: s.connected,
            request: s.request.as_ref().map(Into::into),
        }
    }
}

/// The installation Git, as the platform administrator sees it. Read-only
/// when it comes from the deployment's Secret.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceInstallationDto {
    pub connection_id: String,
    /// `deployment_secret` (seeded at start, read-only here) or
    /// `platform_admin` (picked in Admin).
    pub source: String,
    /// The connection's label and address, when it is in the catalogue.
    pub label: Option<String>,
    pub base_url: Option<String>,
    /// The installation's own organization in its Git, as the Secret names it.
    pub org: Option<String>,
    /// Provisioning has an admin-scoped token of its own.
    pub provisioner: bool,
    pub updated_at: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceSettingsDto {
    pub installation: Option<GitSpaceInstallationDto>,
    pub auto_approve: bool,
}

fn settings_dto(v: &SettingsView) -> GitSpaceSettingsDto {
    GitSpaceSettingsDto {
        installation: v
            .installation
            .as_ref()
            .map(|i: &Installation| GitSpaceInstallationDto {
                connection_id: i.connection_id.to_string(),
                source: i.source.clone(),
                label: v.connection.as_ref().map(|c| c.label.clone()),
                base_url: v.connection.as_ref().map(|c| c.base_url.clone()),
                org: i.org.clone(),
                provisioner: i.provisioner,
                updated_at: i.updated_at.clone(),
            }),
        auto_approve: v.auto_approve,
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct GitSpaceRequestBody {
    #[schema(value_type = String)]
    pub organization_id: Uuid,
    /// A word for the platform administrator.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct GitSpaceDecisionBody {
    #[schema(value_type = String)]
    pub organization_id: Uuid,
    /// `approve` (also retries a failed request) or `reject`.
    pub decision: String,
    /// Why it is rejected; required with `reject`.
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct GitSpaceSettingsBody {
    /// A Gitea connection the platform's root holds; omitted keeps the one
    /// set. Refused while the deployment's Secret sets it.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub installation_connection_id: Option<Uuid>,
    #[serde(default)]
    pub auto_approve: bool,
}

#[derive(Debug, Deserialize)]
struct OrgQuery {
    organization_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    status: Option<String>,
}

fn org_of(raw: Option<&str>) -> ApiResult<Uuid> {
    raw.and_then(|s| Uuid::parse_str(s.trim()).ok())
        .ok_or_else(|| {
            GitSpaceError::invalid_argument()
                .with_constraint("organization_id must be a uuid")
                .create()
        })
}

async fn get_status(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<GitSpaceStatusDto>> {
    let svc = spaces.get()?;
    let org = org_of(q.organization_id.as_deref())?;
    let status = svc
        .status(&ctx, org)
        .await
        .map_err(|d| answer(d, Some(org)))?;
    Ok(Json((&status).into()))
}

async fn post_request(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Json(body): Json<GitSpaceRequestBody>,
) -> ApiResult<JsonBody<GitSpaceRequestDto>> {
    let svc = spaces.get()?;
    let org = body.organization_id;
    let r = svc
        .request(&ctx, org, body.note.as_deref())
        .await
        .map_err(|d| answer(d, Some(org)))?;
    Ok(Json((&r).into()))
}

async fn list_requests(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Query(q): Query<ListQuery>,
) -> ApiResult<JsonBody<GitSpaceRequestListDto>> {
    let svc = spaces.get()?;
    let status = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(s) = status
        && !STATUSES.contains(&s)
    {
        return Err(GitSpaceError::invalid_argument()
            .with_constraint(format!("status is one of {}", STATUSES.join(", ")))
            .create());
    }
    let items = svc.list(&ctx, status).await.map_err(|d| answer(d, None))?;
    Ok(Json(GitSpaceRequestListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items: items.iter().map(Into::into).collect(),
    }))
}

async fn decide(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Json(body): Json<GitSpaceDecisionBody>,
) -> ApiResult<JsonBody<GitSpaceRequestDto>> {
    let svc = spaces.get()?;
    let org = body.organization_id;
    let r = match body.decision.trim() {
        DECISION_APPROVE => svc.approve(&ctx, org).await,
        DECISION_REJECT => svc.reject(&ctx, org, body.reason.as_deref()).await,
        _ => {
            return Err(GitSpaceError::invalid_argument()
                .with_constraint("decision is `approve` or `reject`")
                .create());
        }
    }
    .map_err(|d| answer(d, Some(org)))?;
    Ok(Json((&r).into()))
}

const DECISION_APPROVE: &str = "approve";
const DECISION_REJECT: &str = "reject";

async fn get_settings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
) -> ApiResult<JsonBody<GitSpaceSettingsDto>> {
    let svc = spaces.get()?;
    let v = svc.settings(&ctx).await.map_err(|d| answer(d, None))?;
    Ok(Json(settings_dto(&v)))
}

async fn put_settings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Json(body): Json<GitSpaceSettingsBody>,
) -> ApiResult<JsonBody<GitSpaceSettingsDto>> {
    let svc = spaces.get()?;
    let v = svc
        .set_settings(&ctx, body.installation_connection_id, body.auto_approve)
        .await
        .map_err(|d| answer(d, None))?;
    Ok(Json(settings_dto(&v)))
}

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    spaces: Option<Arc<GitSpaceService>>,
) -> Router {
    router = OperationBuilder::get("/studio-connector/v1/git-space")
        .operation_id("studio_connector.get_git_space")
        .summary("An organization's Git space: whether it can ask for one, and its request")
        .description(
            "`available` when the platform has an installation Git, `connected` when the \
             organization holds a Gitea connection to it already, and its request, if any. \
             Anyone who reaches the organization reads it.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", true, "The organization", "string")
        .handler(get_status)
        .json_response_with_schema::<GitSpaceStatusDto>(openapi, StatusCode::OK, "Status")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/git-space-requests")
        .operation_id("studio_connector.create_git_space_request")
        .summary("Ask the platform for a Git space in the installation Git")
        .description(
            "The organization's owner (403 `ORGANIZATION_OWNER_REQUIRED`), or a platform \
             administrator for any organization, owned or not: theirs is approved at once, and \
             one pending or failed is approved (retried). Asking again answers the request that \
             stands; after a rejection it files a new one. With the platform's `auto_approve` \
             the space is made at once. 400 `NO_INSTALLATION_GIT` when the platform has none.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<GitSpaceRequestBody>(openapi, "The organization and a note")
        .handler(post_request)
        .json_response_with_schema::<GitSpaceRequestDto>(openapi, StatusCode::OK, "The request")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-connector/v1/git-space-requests")
        .operation_id("studio_connector.list_git_space_requests")
        .summary("Every organization's Git space request")
        .description("A platform administrator only. Newest first; `status` filters.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "status",
            false,
            "pending | provisioning | ready | failed | rejected",
            "string",
        )
        .handler(list_requests)
        .json_response_with_schema::<GitSpaceRequestListDto>(openapi, StatusCode::OK, "Requests")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/git-space-requests/decide")
        .operation_id("studio_connector.decide_git_space_request")
        .summary("Approve or reject an organization's Git space request")
        .description(
            "A platform administrator only. `approve` makes the request `provisioning` and a \
             background run makes the space: a private Gitea organization, a service user with \
             write on it, its token and the organization's connection; approving a failed \
             request continues where it stopped. `reject` needs a `reason`, which the \
             organization sees; a pending or failed request only.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<GitSpaceDecisionBody>(openapi, "The organization and the decision")
        .handler(decide)
        .json_response_with_schema::<GitSpaceRequestDto>(openapi, StatusCode::OK, "The request")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-connector/v1/git-space-settings")
        .operation_id("studio_connector.get_git_space_settings")
        .summary("The platform's Git space settings and its installation Git")
        .description(
            "A platform administrator only. `installation.source` is `deployment_secret` when \
             the installation Git was connected from the deployment's Secret at start.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_settings)
        .json_response_with_schema::<GitSpaceSettingsDto>(openapi, StatusCode::OK, "Settings")
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-connector/v1/git-space-settings")
        .operation_id("studio_connector.update_git_space_settings")
        .summary("Approve Git space requests automatically, or pick the installation Git")
        .description(
            "A platform administrator only. `installation_connection_id` names a Gitea \
             connection the platform's root holds, and is refused while the deployment's \
             Secret sets it.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<GitSpaceSettingsBody>(openapi, "Settings")
        .handler(put_settings)
        .json_response_with_schema::<GitSpaceSettingsDto>(openapi, StatusCode::OK, "Settings")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(GitSpaces(spaces)))
}
