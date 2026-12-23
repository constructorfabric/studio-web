//! Organization Actions runners (ADR-0090 §8), and the settings they are
//! provisioned with (ADR-0090 §5): the cluster and the images, which a
//! platform administrator sets here and which win over the deployment's
//! `STUDIO_RUNNER_*` variables (`git_space/runner_config.rs`).
use std::sync::Arc;

use axum::extract::Query;
use axum::{Extension, Router};
use serde::Deserialize;

use crate::git_space::{Denied, GitSpaceService, Refusal, RunnerSettingsInput, RunnerSettingsView};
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

/// The settings organizations' CI runners are provisioned with (ADR-0090
/// §5), as a platform administrator reads them. The cluster's token is
/// never answered: `token_set` says whether one is kept.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CiRunnerSettingsDto {
    /// Where provisioning reads its settings now: `stored` (set here; they
    /// win), `environment` (the deployment's `STUDIO_RUNNER_*` variables,
    /// read while nothing is stored) or `none` (no runner can be
    /// provisioned).
    pub source: String,
    /// The cluster's API server, `https://`; `null` while nothing is stored.
    pub cluster_url: Option<String>,
    /// The cluster's CA, PEM; `null` while nothing is stored.
    pub cluster_ca: Option<String>,
    /// The Gitea runner's image, `<image>@sha256:<digest>`.
    pub runner_image: Option<String>,
    /// The image each job pod runs, `<image>@sha256:<digest>`.
    pub job_image: Option<String>,
    /// A token of the cluster's bootstrap deployer is kept in credstore.
    pub token_set: bool,
    /// The deployment's `STUDIO_RUNNER_CLUSTER_URL`, `_CA_FILE` and
    /// `_TOKEN_FILE` are set: the fallback while nothing is stored.
    pub environment: bool,
    /// When the settings were stored, RFC 3339.
    pub updated_at: Option<String>,
    /// The subject id of the platform administrator who stored them.
    pub updated_by: Option<String>,
}

/// The settings to store, every one of them; the token only to replace it.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CiRunnerSettingsBody {
    /// The cluster's API server: an `https://` URL with no credentials,
    /// query or fragment.
    pub cluster_url: String,
    /// The cluster's CA: one or more PEM certificates.
    pub cluster_ca: String,
    /// The cluster's bootstrap deployer token, which a cluster administrator
    /// gives (`deploy/k8s/studio-environments/bootstrap.yaml`). Write-only:
    /// omitted keeps the one kept, and required while none is.
    #[serde(default)]
    pub cluster_token: Option<String>,
    /// The Gitea runner's image, pinned: `<image>@sha256:<64 hex digits>`.
    pub runner_image: String,
    /// The job pods' image, pinned the same way.
    pub job_image: String,
}

fn settings_dto(v: &RunnerSettingsView) -> CiRunnerSettingsDto {
    let stored = v.stored.as_ref();
    CiRunnerSettingsDto {
        source: v.source().to_owned(),
        cluster_url: stored.map(|s| s.cluster_url.clone()),
        cluster_ca: stored.map(|s| s.cluster_ca.clone()),
        runner_image: stored.map(|s| s.runner_image.clone()),
        job_image: stored.map(|s| s.job_image.clone()),
        token_set: v.token_set,
        environment: v.environment,
        updated_at: stored.and_then(|s| s.updated_at.clone()),
        updated_by: stored.and_then(|s| s.updated_by.clone()),
    }
}

/// The settings' refusals: 403 to anybody but a platform administrator,
/// 404 when there is nothing to clear, 400 a setting refused, 503 an unkept
/// audit event where the edition guarantees the audit.
fn settings_answer(d: Denied) -> CanonicalError {
    match d {
        Denied::PlatformAdminRequired | Denied::OwnerRequired | Denied::NotFound => {
            RunnerError::permission_denied()
                .with_reason(PLATFORM_ADMIN_REQUIRED)
                .create()
        }
        Denied::Refused(r @ Refusal::NoRunnerSettings) => RunnerError::not_found(r.message())
            .with_resource("runner-settings")
            .create(),
        Denied::Refused(r) => RunnerError::invalid_argument()
            .with_constraint(r.message())
            .create(),
        Denied::Unavailable(detail) => CanonicalError::service_unavailable()
            .with_detail(detail)
            .create(),
        Denied::Failed(e) => CanonicalError::internal(format!("{e:#}")).create(),
    }
}

fn settings_service(hub: &ClientHub) -> ApiResult<Arc<GitSpaceService>> {
    hub.get::<GitSpaceService>().map_err(|_| {
        CanonicalError::service_unavailable()
            .with_detail("Git spaces are not available in this deployment")
            .create()
    })
}

async fn get_settings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(RunnerHub(hub)): Extension<RunnerHub>,
) -> ApiResult<JsonBody<CiRunnerSettingsDto>> {
    let view = settings_service(&hub)?
        .runner_settings(&ctx)
        .await
        .map_err(settings_answer)?;
    Ok(Json(settings_dto(&view)))
}

async fn put_settings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(RunnerHub(hub)): Extension<RunnerHub>,
    Json(body): Json<CiRunnerSettingsBody>,
) -> ApiResult<JsonBody<CiRunnerSettingsDto>> {
    let input = RunnerSettingsInput {
        cluster_url: body.cluster_url,
        cluster_ca: body.cluster_ca,
        cluster_token: body.cluster_token,
        runner_image: body.runner_image,
        job_image: body.job_image,
    };
    let view = settings_service(&hub)?
        .set_runner_settings(&ctx, input)
        .await
        .map_err(settings_answer)?;
    Ok(Json(settings_dto(&view)))
}

async fn delete_settings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(RunnerHub(hub)): Extension<RunnerHub>,
) -> ApiResult<StatusCode> {
    settings_service(&hub)?
        .clear_runner_settings(&ctx)
        .await
        .map_err(settings_answer)?;
    Ok(StatusCode::NO_CONTENT)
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
    router = OperationBuilder::get("/studio-gitea/v1/runner-settings")
        .operation_id("studio_gitea.get_ci_runner_settings")
        .summary("Read the cluster and images organizations' CI runners are provisioned with.")
        .description(
            "A platform administrator only. `source` says where provisioning reads its \
             settings now: `stored` (set here; they win as a whole), `environment` (the \
             deployment's `STUDIO_RUNNER_*` variables, read while nothing is stored) or `none`. \
             The cluster's token is never answered: `token_set` says whether one is kept.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_settings)
        .json_response_with_schema::<CiRunnerSettingsDto>(
            openapi,
            StatusCode::OK,
            "Runner settings",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::put("/studio-gitea/v1/runner-settings")
        .operation_id("studio_gitea.update_ci_runner_settings")
        .summary("Store the cluster and images organizations' CI runners are provisioned with.")
        .description(
            "A platform administrator only. Every setting is checked as provisioning needs \
             it (an https URL, a PEM CA, images pinned by digest) and 400 names the one refused. \
             `cluster_token` is write-only: omitted keeps the kept one, required while none is. \
             Stored settings win over the deployment's variables from the next provisioning \
             call on; reprovision a runner (`POST /studio-gitea/v1/runners`) to move it. 503 \
             `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not keep \
             the change: nothing changed.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<CiRunnerSettingsBody>(openapi, "Runner settings")
        .handler(put_settings)
        .json_response_with_schema::<CiRunnerSettingsDto>(
            openapi,
            StatusCode::OK,
            "Runner settings",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    router = OperationBuilder::delete("/studio-gitea/v1/runner-settings")
        .operation_id("studio_gitea.delete_ci_runner_settings")
        .summary("Clear the stored runner settings and the runner cluster's token.")
        .description(
            "A platform administrator only. The deployment's `STUDIO_RUNNER_*` variables count \
             again from the next provisioning call on. Runners already provisioned keep \
             running. 404 when nothing is stored. 503 `AUDIT_UNAVAILABLE` where the edition \
             guarantees the audit and it could not keep the change: nothing changed.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .handler(delete_settings)
        .no_content_response(StatusCode::NO_CONTENT, "Cleared")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    router.layer(Extension(RunnerHub(hub)))
}
