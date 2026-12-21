//! Organization Actions runners (ADR-0090 §8).
use std::sync::Arc;

use axum::extract::Query;
use axum::{Extension, Router};
use serde::Deserialize;
use studio_kit_ports::git_space::{GitSpaceProvider, RunnerAction, SpaceRefusal};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// Errors attributable to a Git space request.
#[resource_error(gts_id!("cf.studio.connector.git_space.v1~"))]
pub struct RunnerError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// The reason a caller who is not a platform administrator is refused with.
pub const PLATFORM_ADMIN_REQUIRED: &str = "PLATFORM_ADMIN_REQUIRED";
/// The reason a member who is not the organization's owner is refused with.
pub const OWNER_REQUIRED: &str = "ORGANIZATION_OWNER_REQUIRED";

fn answer(d: SpaceRefusal, org: Uuid) -> CanonicalError {
    let subject = org.to_string();
    match d {
        SpaceRefusal::PlatformAdminRequired => RunnerError::permission_denied()
            .with_reason(PLATFORM_ADMIN_REQUIRED)
            .create(),
        SpaceRefusal::OwnerRequired => RunnerError::permission_denied()
            .with_reason(OWNER_REQUIRED)
            .create(),
        SpaceRefusal::NotFound => RunnerError::not_found("no such organization for this caller")
            .with_resource(subject)
            .create(),
        SpaceRefusal::RequestNotFound(message) => RunnerError::not_found(message)
            .with_resource(subject)
            .create(),
        SpaceRefusal::Invalid(message) => RunnerError::invalid_argument()
            .with_constraint(message)
            .create(),
        SpaceRefusal::Precondition { code, message } => RunnerError::failed_precondition()
            .with_precondition_violation(subject, message, code)
            .create(),
        SpaceRefusal::Failed(e) => CanonicalError::internal(format!("{e:#}")).create(),
    }
}

#[derive(Debug, Deserialize)]
struct OrgQuery {
    organization_id: Option<String>,
}

fn org_of(raw: Option<&str>) -> ApiResult<Uuid> {
    raw.and_then(|s| Uuid::parse_str(s.trim()).ok())
        .ok_or_else(|| {
            RunnerError::invalid_argument()
                .with_constraint("organization_id must be a uuid")
                .create()
        })
}

#[derive(Clone)]
struct RunnerHub(Arc<ClientHub>);
fn provider(hub: &ClientHub) -> ApiResult<Arc<dyn GitSpaceProvider>> {
    hub.get::<dyn GitSpaceProvider>().map_err(|_| {
        CanonicalError::service_unavailable()
            .with_detail("Git spaces are not available in this deployment")
            .create()
    })
}
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CiRunnerStatusDto {
    pub namespace: String,
    pub ready: bool,
    pub registered: u64,
}

async fn run(
    hub: &ClientHub,
    ctx: &SecurityContext,
    q: OrgQuery,
    action: RunnerAction,
) -> ApiResult<JsonBody<CiRunnerStatusDto>> {
    let org = org_of(q.organization_id.as_deref())?;
    let result = provider(hub)?
        .ci_runner(ctx, org, action)
        .await
        .map_err(|d| answer(d, org))?;
    Ok(Json(CiRunnerStatusDto {
        namespace: result.namespace,
        ready: result.ready,
        registered: result.registered as u64,
    }))
}
async fn runner_status(
    Extension(ctx): Extension<SecurityContext>,
    Extension(RunnerHub(hub)): Extension<RunnerHub>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<CiRunnerStatusDto>> {
    run(&hub, &ctx, q, RunnerAction::Status).await
}
async fn runner_provision(
    Extension(ctx): Extension<SecurityContext>,
    Extension(RunnerHub(hub)): Extension<RunnerHub>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<CiRunnerStatusDto>> {
    run(&hub, &ctx, q, RunnerAction::Provision).await
}
async fn runner_remove(
    Extension(ctx): Extension<SecurityContext>,
    Extension(RunnerHub(hub)): Extension<RunnerHub>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<CiRunnerStatusDto>> {
    run(&hub, &ctx, q, RunnerAction::Remove).await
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
    router = OperationBuilder::post("/studio-gitea/v1/runners")
        .operation_id("studio_gitea.create_ci_runner")
        .summary("Provision the organization CI runner and mirrored actions as a platform administrator.")
        .description("Provision the organization CI runner and mirrored actions as a platform administrator.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", true, "The organization", "string")
        .handler(runner_provision)
        .json_response_with_schema::<CiRunnerStatusDto>(openapi, StatusCode::OK, "Runner status")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::delete("/studio-gitea/v1/runners")
        .operation_id("studio_gitea.delete_ci_runner")
        .summary("Remove the organization CI runner and revoke its registrations as a platform administrator.")
        .description("Remove the organization CI runner and revoke its registrations as a platform administrator.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", true, "The organization", "string")
        .handler(runner_remove)
        .json_response_with_schema::<CiRunnerStatusDto>(openapi, StatusCode::OK, "Runner status")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router.layer(Extension(RunnerHub(hub)))
}
