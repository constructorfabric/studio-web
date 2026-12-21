//! `GET /studio-quotas/v1/limits?organization_id=`: an organization's limits
//! and their use, read from quota-enforcement (ADR-0085 §9). Read-only:
//! limits are set in quota-enforcement itself in phase 1.
//!
//! Anyone who reaches the organization may read it -- the same people a
//! `429` at the limit already tells the numbers to. A caller who does not
//! reach it gets 404, "not yours" and "not there" being one answer.

use std::sync::Arc;

use axum::{Extension, Router};
use studio_kit_ports::admission::LimitsUnavailable;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::port::QuotaAdmission;

/// The same refusal the core's `org_scope` answers: an organization the
/// caller does not reach is not there.
#[resource_error(gts_id!("cf.studio._.organizations.v1~"))]
pub struct OrganizationScopeError;

/// An organization tenant's type, as the core's studio-organizations
/// creates one.
const ORGANIZATION_TENANT_TYPE: &str =
    "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~";

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// What the route reads with.
pub struct Limits {
    pub admission: Arc<QuotaAdmission>,
    /// Where account-management is found, to check the caller reaches the
    /// organization.
    pub hub: Arc<ClientHub>,
}

/// An organization's limits.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OrganizationLimitsDto {
    pub organization_id: String,
    /// Whether the quotas kit is installed for the organization. Not
    /// installed: nothing it creates is counted, and `limits` is empty.
    pub applies: bool,
    /// Whether this deployment asks quota-enforcement at all
    /// (`gears.studio-quotas.config.enforce`). Off: every creation is
    /// admitted, and `limits` is empty.
    pub enforced: bool,
    /// One per resource a limit is set on; a resource without one is
    /// unlimited and not listed.
    pub limits: Vec<OrganizationLimitDto>,
}

/// One limit and its use.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OrganizationLimitDto {
    /// Studio's name for what is counted, e.g. `studio.sessions.running`.
    pub resource: String,
    /// The tightest cap that applies; absent when none bounds it.
    pub limit: Option<u64>,
    pub used: u64,
}

#[derive(Debug, serde::Deserialize)]
pub struct LimitsQuery {
    #[serde(default)]
    pub organization_id: Option<String>,
}

fn not_reached(org: Uuid) -> CanonicalError {
    OrganizationScopeError::not_found(format!("there is no organization {org} for this caller"))
        .with_resource(org.to_string())
        .create()
}

fn unavailable(why: String) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(LimitsUnavailable(why).detail())
        .create()
}

/// Whether the caller reaches `org`, an organization: account-management
/// answers the tenant only to whoever may see it.
async fn reaches(hub: &ClientHub, ctx: &SecurityContext, org: Uuid) -> bool {
    let Ok(am) = hub.get::<dyn account_management_sdk::AccountManagementClient>() else {
        return false;
    };
    am.get_tenant(ctx, org)
        .await
        .is_ok_and(|t| t.tenant_type.as_deref() == Some(ORGANIZATION_TENANT_TYPE))
}

async fn get_limits(
    Extension(ctx): Extension<SecurityContext>,
    Extension(limits): Extension<Arc<Limits>>,
    axum::extract::Query(query): axum::extract::Query<LimitsQuery>,
) -> ApiResult<JsonBody<OrganizationLimitsDto>> {
    let org = query
        .organization_id
        .as_deref()
        .and_then(|raw| Uuid::parse_str(raw.trim()).ok())
        .ok_or_else(|| {
            OrganizationScopeError::invalid_argument()
                .with_constraint("organization_id must be the organization's uuid")
                .create()
        })?;
    if !reaches(&limits.hub, &ctx, org).await {
        return Err(not_reached(org));
    }
    let applies = limits
        .admission
        .applies(&ctx, org)
        .await
        .map_err(unavailable)?;
    let read = if applies {
        limits
            .admission
            .limits_of(&ctx, org)
            .await
            .map_err(|e| unavailable(format!("{e:#}")))?
    } else {
        Vec::new()
    };
    Ok(Json(OrganizationLimitsDto {
        organization_id: org.to_string(),
        applies,
        enforced: limits.admission.enforces(),
        limits: read
            .into_iter()
            .map(|l| OrganizationLimitDto {
                resource: l.resource,
                limit: l.limit,
                used: l.used,
            })
            .collect(),
    }))
}

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    limits: Arc<Limits>,
) -> Router {
    let router = OperationBuilder::get("/studio-quotas/v1/limits")
        .operation_id("studio_quotas.get_organization_limits")
        .summary("An organization's limits and their use")
        .description(
            "Read from the platform's quota-enforcement (ADR-0085 §9): one entry per resource a \
             limit is set on, with the tightest cap and its use. Anyone who reaches the \
             organization may read it; 404 for one the caller does not reach. `applies` says \
             whether the quotas kit is installed for it, `enforced` whether this deployment \
             counts at all. 503 `ORGANIZATION_LIMITS_UNAVAILABLE` when quota-enforcement cannot \
             answer. Limits are set in quota-enforcement itself.",
        )
        .tag("StudioQuotas")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", true, "The organization", "string")
        .handler(get_limits)
        .json_response_with_schema::<OrganizationLimitsDto>(
            openapi,
            StatusCode::OK,
            "The organization's limits",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    router.layer(Extension(limits))
}
