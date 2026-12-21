//! The Git space's routes (ADR-0087): an organization's status and request,
//! the platform administrator's list, decisions and settings. Each asks the
//! providing kit through its port ([`GitSpaceProvider`], ADR-0090 §1),
//! resolved per call: without one, or where its kit does not apply to the
//! organization, there is no installation Git to make a space in.

use std::sync::Arc;

use axum::extract::Query;
use axum::{Extension, Router};
use serde::Deserialize;
use studio_kit_ports::git_space::{
    GitSpaceProvider, STATUSES, SpaceDecision, SpaceProgress, SpaceRefusal, SpaceRequest,
    SpaceSettings, SpaceStatus,
};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::kit_registry::port::KitPresence;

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

/// Where the providing kit is found: the ClientHub, asked per call.
#[derive(Clone)]
pub struct GitSpaces(pub Arc<ClientHub>);

impl GitSpaces {
    /// The kit that provides Git spaces in this deployment, if one does.
    fn provider(&self) -> Option<Arc<dyn GitSpaceProvider>> {
        self.0.get::<dyn GitSpaceProvider>().ok()
    }

    fn get(&self) -> ApiResult<Arc<dyn GitSpaceProvider>> {
        self.provider().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail("Git spaces are not available in this deployment")
                .create()
        })
    }

    /// Whether the provider's kit applies to `org`. An assembly without
    /// studio-kits, or one that cannot say, is taken at its word: the kit
    /// runs, so it applies.
    async fn applies(&self, ctx: &SecurityContext, org: Uuid, kit: &str) -> bool {
        match self.0.get::<dyn KitPresence>() {
            Ok(kits) => kits.applies(ctx, org, kit).await.unwrap_or(true),
            Err(_) => true,
        }
    }
}

/// The reason a request is refused with where the providing kit does not
/// apply to the organization.
pub const KIT_NOT_INSTALLED: &str = "KIT_NOT_INSTALLED";

/// The reason a caller who is not a platform administrator is refused with.
pub const PLATFORM_ADMIN_REQUIRED: &str = "PLATFORM_ADMIN_REQUIRED";
/// The reason a member who is not the organization's owner is refused with.
pub const OWNER_REQUIRED: &str = "ORGANIZATION_OWNER_REQUIRED";

fn answer(d: SpaceRefusal, org: Option<Uuid>) -> CanonicalError {
    let subject = org.map(|o| o.to_string()).unwrap_or_default();
    match d {
        SpaceRefusal::PlatformAdminRequired => GitSpaceError::permission_denied()
            .with_reason(PLATFORM_ADMIN_REQUIRED)
            .create(),
        SpaceRefusal::OwnerRequired => GitSpaceError::permission_denied()
            .with_reason(OWNER_REQUIRED)
            .create(),
        SpaceRefusal::NotFound => GitSpaceError::not_found("no such organization for this caller")
            .with_resource(subject)
            .create(),
        SpaceRefusal::RequestNotFound(message) => GitSpaceError::not_found(message)
            .with_resource(subject)
            .create(),
        SpaceRefusal::Invalid(message) => GitSpaceError::invalid_argument()
            .with_constraint(message)
            .create(),
        SpaceRefusal::Precondition { code, message } => GitSpaceError::failed_precondition()
            .with_precondition_violation(subject, message, code)
            .create(),
        SpaceRefusal::Failed(e) => CanonicalError::internal(format!("{e:#}")).create(),
    }
}

/// What provisioning has done.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceProgressDto {
    /// The host's organization the space's repositories go under (on
    /// Gitea, the Gitea organization; the wire name ADR-0087 gave it).
    pub gitea_org: Option<String>,
    /// The space's service account.
    pub service_user: Option<String>,
    pub team_id: Option<i64>,
    pub member_added: bool,
    /// The organization's connection, once made.
    pub connection_id: Option<String>,
}

impl From<&SpaceProgress> for GitSpaceProgressDto {
    fn from(p: &SpaceProgress) -> Self {
        Self {
            gitea_org: p.owner.clone(),
            service_user: p.account.clone(),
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

impl From<&SpaceRequest> for GitSpaceRequestDto {
    fn from(r: &SpaceRequest) -> Self {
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
    /// The organization holds a connection to the installation Git.
    pub connected: bool,
    pub request: Option<GitSpaceRequestDto>,
}

impl From<&SpaceStatus> for GitSpaceStatusDto {
    fn from(s: &SpaceStatus) -> Self {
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

fn settings_dto(v: &SpaceSettings) -> GitSpaceSettingsDto {
    GitSpaceSettingsDto {
        installation: v.installation.as_ref().map(|i| GitSpaceInstallationDto {
            connection_id: i.connection_id.to_string(),
            source: i.source.clone(),
            label: i.label.clone(),
            base_url: i.base_url.clone(),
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
    /// A connection the platform's root holds to the installation Git's host
    /// (Gitea, with the Gitea kit); omitted keeps the one set. Refused while
    /// the deployment's Secret sets it.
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
    let org = org_of(q.organization_id.as_deref())?;
    // No kit provides Git spaces here: there is nothing to ask for, and the
    // screens hide the space.
    let Some(svc) = spaces.provider() else {
        return Ok(Json(GitSpaceStatusDto {
            organization_id: org.to_string(),
            available: false,
            connected: false,
            request: None,
        }));
    };
    let mut status = svc
        .status(&ctx, org)
        .await
        .map_err(|d| answer(d, Some(org)))?;
    // The kit was removed for this organization: its request, if any, is
    // still shown, but no new one can be made.
    if status.available && !spaces.applies(&ctx, org, svc.kit()).await {
        status.available = false;
    }
    Ok(Json((&status).into()))
}

async fn post_request(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Json(body): Json<GitSpaceRequestBody>,
) -> ApiResult<JsonBody<GitSpaceRequestDto>> {
    let svc = spaces.get()?;
    let org = body.organization_id;
    if !spaces.applies(&ctx, org, svc.kit()).await {
        return Err(GitSpaceError::failed_precondition()
            .with_precondition_violation(
                org.to_string(),
                format!(
                    "the `{}` kit, which makes Git spaces, is not installed for this organization",
                    svc.kit()
                ),
                KIT_NOT_INSTALLED,
            )
            .create());
    }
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
    let items = svc
        .requests(&ctx, status)
        .await
        .map_err(|d| answer(d, None))?;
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
    let decision = match body.decision.trim() {
        DECISION_APPROVE => SpaceDecision::Approve,
        DECISION_REJECT => SpaceDecision::Reject {
            reason: body.reason.clone(),
        },
        _ => {
            return Err(GitSpaceError::invalid_argument()
                .with_constraint("decision is `approve` or `reject`")
                .create());
        }
    };
    let r = svc
        .decide(&ctx, org, decision)
        .await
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

mod events;
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CiRunnerStatusDto {
    pub namespace: String,
    pub ready: bool,
    pub registered: u64,
}

async fn runner_status(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<CiRunnerStatusDto>> {
    let org = org_of(q.organization_id.as_deref())?;
    let svc = spaces.get()?;

    let result = svc
        .ci_runner(&ctx, org, studio_kit_ports::git_space::RunnerAction::Status)
        .await
        .map_err(|d| answer(d, Some(org)))?;
    Ok(Json(CiRunnerStatusDto {
        namespace: result.namespace,
        ready: result.ready,
        registered: result.registered as u64,
    }))
}
async fn runner_provision(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<CiRunnerStatusDto>> {
    let org = org_of(q.organization_id.as_deref())?;
    let svc = spaces.get()?;
    if !spaces.applies(&ctx, org, svc.kit()).await {
        return Err(answer(SpaceRefusal::NotFound, Some(org)));
    }
    let result = svc
        .ci_runner(
            &ctx,
            org,
            studio_kit_ports::git_space::RunnerAction::Provision,
        )
        .await
        .map_err(|d| answer(d, Some(org)))?;
    Ok(Json(CiRunnerStatusDto {
        namespace: result.namespace,
        ready: result.ready,
        registered: result.registered as u64,
    }))
}
async fn runner_remove(
    Extension(ctx): Extension<SecurityContext>,
    Extension(spaces): Extension<GitSpaces>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<CiRunnerStatusDto>> {
    let org = org_of(q.organization_id.as_deref())?;
    let svc = spaces.get()?;

    let result = svc
        .ci_runner(&ctx, org, studio_kit_ports::git_space::RunnerAction::Remove)
        .await
        .map_err(|d| answer(d, Some(org)))?;
    Ok(Json(CiRunnerStatusDto {
        namespace: result.namespace,
        ready: result.ready,
        registered: result.registered as u64,
    }))
}
pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    hub: Arc<ClientHub>,
) -> Router {
    router = OperationBuilder::get("/studio-gitea/v1/runners")
        .operation_id("studio_gitea.get_ci_runner")
        .summary("Read the organization runner registration and readiness.")
        .description("Read the organization runner registration and readiness.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", true, "The organization", "string")
        .handler(runner_status)
        .json_response_with_schema::<CiRunnerStatusDto>(openapi, StatusCode::OK, "Runner status")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router=OperationBuilder::post("/studio-gitea/v1/runners")
 .operation_id("studio_gitea.create_ci_runner")
 .summary("Provision the organization CI runner and mirrored actions as a platform administrator.").description("Provision the organization CI runner and mirrored actions as a platform administrator.").tag("StudioConnectors").authenticated()
 .require_license_features::<License>([]).query_param_typed("organization_id",true,"The organization","string")
 .handler(runner_provision).json_response_with_schema::<CiRunnerStatusDto>(openapi,StatusCode::OK,"Runner status")
 .error_400(openapi).error_401(openapi).error_403(openapi).error_404(openapi).error_500(openapi).register(router,openapi);
    router=OperationBuilder::delete("/studio-gitea/v1/runners")
 .operation_id("studio_gitea.delete_ci_runner")
 .summary("Remove the organization CI runner and revoke its registrations as a platform administrator.").description("Remove the organization CI runner and revoke its registrations as a platform administrator.").tag("StudioConnectors").authenticated()
 .require_license_features::<License>([]).query_param_typed("organization_id",true,"The organization","string")
 .handler(runner_remove).json_response_with_schema::<CiRunnerStatusDto>(openapi,StatusCode::OK,"Runner status")
 .error_400(openapi).error_401(openapi).error_403(openapi).error_404(openapi).error_500(openapi).register(router,openapi);
    router = OperationBuilder::post("/studio-connector/v1/git-space/events")
        .operation_id("studio_connector.accept_git_space_event")
        .summary("Receive a signed Git space event")
        .description("Verifies the raw body and schedules refreshes of matching project sources.")
        .tag("StudioConnectors")
        .anonymous()
        .exposed()
        .query_param_typed("organization_id", true, "Git space organization", "string")
        .handler(events::receive)
        .json_response_with_schema::<events::GitSpaceEventReceipt>(
            openapi,
            StatusCode::OK,
            "Refreshes queued",
        )
        .error_400(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::get("/studio-connector/v1/git-space")
        .operation_id("studio_connector.get_git_space")
        .summary("An organization's Git space: whether it can ask for one, and its request")
        .description(
            "`available` when the platform has an installation Git and the kit that makes Git \
             spaces (Gitea) applies to the organization, `connected` when the organization holds \
             a connection to it already, and its request, if any. Anyone who reaches the \
             organization reads it.",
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
             the space is made at once. 400 `NO_INSTALLATION_GIT` when the platform has none, \
             `KIT_NOT_INSTALLED` when the kit that makes Git spaces does not apply to the \
             organization.",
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
             background run makes the space: a private organization on the installation Git, a \
             service user with write on it, its token and the organization's connection; approving a failed \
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
            "A platform administrator only. `installation_connection_id` names a \
             connection the platform's root holds to the installation Git's host, and is refused while the deployment's \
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

    router.layer(Extension(GitSpaces(hub)))
}
