//! Routes for platform administrators managed inside Studio
//! (`platform_admins`, ADR-0018 Amendment 1): the list, a grant, a revoke.
//!
//! Who the caller is comes from the identity service, as for ADR-0081's
//! routes; the rules are [`PlatformAdmins`]'.

use std::sync::Arc;

use axum::{Extension, Router, extract::Path};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_security::SecurityContext;

use super::platform_admins::{
    LAST_PLATFORM_ADMIN, PLATFORM_ADMIN_FROM_INSTALLATION, PLATFORM_ADMIN_REQUIRED, PlatformAdmin,
    PlatformAdmins, Refusal, Target,
};
use super::platform_rest::caller;
use super::rest::UserProfileError;
use super::service::IdentityService;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

type Services = (Arc<IdentityService>, Arc<PlatformAdmins>);

fn services(
    identity: Option<Arc<IdentityService>>,
    admins: Option<Arc<PlatformAdmins>>,
) -> ApiResult<Services> {
    match (identity, admins) {
        (Some(i), Some(a)) => Ok((i, a)),
        _ => Err(CanonicalError::service_unavailable()
            .with_detail("studio-user has no database configured")
            .create()),
    }
}

fn refused(refusal: Refusal, subject: &str) -> CanonicalError {
    let message = refusal.message();
    match refusal {
        Refusal::Forbidden => UserProfileError::permission_denied()
            .with_reason(PLATFORM_ADMIN_REQUIRED)
            .create(),
        Refusal::Invalid(_) => UserProfileError::invalid_argument()
            .with_constraint(message)
            .create(),
        Refusal::NotFound(_) => UserProfileError::not_found(message)
            .with_resource(subject.to_owned())
            .create(),
        Refusal::LastAdministrator => UserProfileError::failed_precondition()
            .with_precondition_violation(subject.to_owned(), message, LAST_PLATFORM_ADMIN)
            .create(),
        Refusal::Installation => UserProfileError::failed_precondition()
            .with_precondition_violation(
                subject.to_owned(),
                message,
                PLATFORM_ADMIN_FROM_INSTALLATION,
            )
            .create(),
        // ADR-0092 D2: the edition guarantees the audit and the change's
        // event was not kept, so nothing changed.
        Refusal::AuditUnavailable(unavailable) => CanonicalError::service_unavailable()
            .with_detail(unavailable.detail())
            .create(),
        Refusal::Internal(e) => {
            CanonicalError::internal(format!("studio-user failed: {e:#}")).create()
        }
    }
}

// ── DTOs ─────────────────────────────────────────────────────────────────────

/// One platform administrator.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PlatformAdministratorDto {
    /// The canonical person id.
    pub person_id: String,
    /// Their sign-in subjects in Studio's identity provider.
    pub subjects: Vec<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    /// `installation`: named in the installation's configuration and made an
    /// administrator again at every start, so not revoked here. `granted`:
    /// made one inside Studio.
    pub source: String,
    /// Whether a revoke may be offered: a granted administrator.
    pub revocable: bool,
    /// The person who granted it, when Studio kept that.
    pub granted_by: Option<String>,
    /// Their name, when their profile has one.
    pub granted_by_name: Option<String>,
    pub granted_at_epoch_ms: Option<i64>,
    /// When their membership of the platform root was first written.
    pub since_epoch_ms: i64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PlatformAdministratorListDto {
    pub items: Vec<PlatformAdministratorDto>,
    pub total: u32,
}

/// Who to make a platform administrator: exactly one of the three.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct GrantPlatformAdministratorRequest {
    /// A canonical person id.
    #[serde(default)]
    pub person_id: Option<String>,
    /// A sign-in subject of Studio's identity provider, as All identities
    /// lists it. A user of the provider who never opened Studio becomes a
    /// person here.
    #[serde(default)]
    pub subject: Option<String>,
    /// An address the identity provider verified for somebody who has signed
    /// in at least once.
    #[serde(default)]
    pub email: Option<String>,
}

impl GrantPlatformAdministratorRequest {
    fn target(self) -> ApiResult<Target> {
        let given = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
        match (
            given(self.person_id),
            given(self.subject),
            given(self.email),
        ) {
            (Some(p), None, None) => Ok(Target::Person(p)),
            (None, Some(s), None) => Ok(Target::Subject(s)),
            (None, None, Some(e)) => Ok(Target::Email(e)),
            _ => Err(UserProfileError::invalid_argument()
                .with_constraint("name the person by exactly one of person_id, subject or email")
                .create()),
        }
    }
}

async fn dto(identity: &IdentityService, admin: PlatformAdmin) -> PlatformAdministratorDto {
    let granted_by_name = match admin.granted_by.as_deref() {
        Some(by) => identity
            .get_profile(by)
            .await
            .ok()
            .flatten()
            .and_then(|p| p.display_name.or(p.email)),
        None => None,
    };
    PlatformAdministratorDto {
        revocable: admin.revocable(),
        source: admin.source.to_owned(),
        person_id: admin.person_id,
        subjects: admin.subjects,
        display_name: admin.display_name,
        email: admin.email,
        granted_by: admin.granted_by,
        granted_by_name,
        granted_at_epoch_ms: admin.granted_at_epoch_ms,
        since_epoch_ms: admin.since_epoch_ms,
    }
}

// ── Handlers ─────────────────────────────────────────────────────────────────

async fn list_platform_administrators(
    Extension(ctx): Extension<SecurityContext>,
    Extension(identity): Extension<Option<Arc<IdentityService>>>,
    Extension(admins): Extension<Option<Arc<PlatformAdmins>>>,
) -> ApiResult<JsonBody<PlatformAdministratorListDto>> {
    let (identity, admins) = services(identity, admins)?;
    let me = caller(&ctx, &identity).await?;
    let list = admins.list(&me).await.map_err(|r| refused(r, "platform"))?;
    let mut items = Vec::with_capacity(list.len());
    for admin in list {
        items.push(dto(&identity, admin).await);
    }
    Ok(Json(PlatformAdministratorListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }))
}

async fn grant_platform_administrator(
    Extension(ctx): Extension<SecurityContext>,
    Extension(identity): Extension<Option<Arc<IdentityService>>>,
    Extension(admins): Extension<Option<Arc<PlatformAdmins>>>,
    Json(body): Json<GrantPlatformAdministratorRequest>,
) -> ApiResult<JsonBody<PlatformAdministratorDto>> {
    let (identity, admins) = services(identity, admins)?;
    let me = caller(&ctx, &identity).await?;
    let target = body.target()?;
    let made = admins
        .grant(&ctx, &me, &target)
        .await
        .map_err(|r| refused(r, "person"))?;
    Ok(Json(dto(&identity, made).await))
}

async fn revoke_platform_administrator(
    Extension(ctx): Extension<SecurityContext>,
    Extension(identity): Extension<Option<Arc<IdentityService>>>,
    Extension(admins): Extension<Option<Arc<PlatformAdmins>>>,
    Path(person_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let (identity, admins) = services(identity, admins)?;
    let me = caller(&ctx, &identity).await?;
    admins
        .revoke(&ctx, &me, &person_id)
        .await
        .map_err(|r| refused(r, &person_id))?;
    Ok(StatusCode::NO_CONTENT)
}

// ── Routes ───────────────────────────────────────────────────────────────────

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    identity: Option<Arc<IdentityService>>,
    admins: Option<Arc<PlatformAdmins>>,
) -> Router {
    let layers = |r: Router| {
        r.layer(Extension(identity.clone()))
            .layer(Extension(admins.clone()))
    };

    let router = layers(
        OperationBuilder::get("/studio-user/v1/platform/administrators")
            .operation_id("studio_user.list_platform_administrators")
            .summary("The platform administrators")
            .description(
                "Every person with an active membership of the platform root (ADR-0018 §3), \
                 the installation's first: `installation` for those the installation's \
                 configuration names (seeded at every start, so not revoked here), `granted` \
                 for those made one inside Studio, with who granted it and when where Studio \
                 kept that. For a platform administrator.",
            )
            .tag("StudioUser")
            .authenticated()
            .require_license_features::<License>([])
            .handler(list_platform_administrators)
            .json_response_with_schema::<PlatformAdministratorListDto>(
                openapi,
                StatusCode::OK,
                "The platform administrators",
            )
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .error_503(openapi)
            .register(router, openapi),
    );

    let router = layers(
        OperationBuilder::post("/studio-user/v1/platform/administrators")
            .operation_id("studio_user.grant_platform_administrator")
            .summary("Make a person a platform administrator")
            .description(
                "Names the person by exactly one of `person_id`, `subject` (a user of Studio's \
                 identity provider, as All identities lists them; one who never opened Studio \
                 becomes a person here) or `email` (an address the identity provider verified \
                 for somebody who has signed in at least once). Somebody who already is one is \
                 answered as they are. For a platform administrator. Audited, refusals \
                 included. 503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and \
                 it could not keep the change (ADR-0092): nothing changed.",
            )
            .tag("StudioUser")
            .authenticated()
            .require_license_features::<License>([])
            .json_request::<GrantPlatformAdministratorRequest>(openapi, "Who to make one")
            .handler(grant_platform_administrator)
            .json_response_with_schema::<PlatformAdministratorDto>(
                openapi,
                StatusCode::OK,
                "The platform administrator",
            )
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .error_503(openapi)
            .register(router, openapi),
    );

    layers(
        OperationBuilder::delete("/studio-user/v1/platform/administrators/{person_id}")
            .operation_id("studio_user.revoke_platform_administrator")
            .summary("Stop a person being a platform administrator")
            .description(
                "Ends their membership of the platform root. Refused with \
                 `PLATFORM_ADMIN_FROM_INSTALLATION` for an administrator the installation's \
                 configuration names (the next start would make them one again: change the \
                 configuration instead), and with `LAST_PLATFORM_ADMIN` for the last one, \
                 the caller included. For a platform administrator. Audited, refusals \
                 included. 503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and \
                 it could not keep the change (ADR-0092): nothing changed.",
            )
            .tag("StudioUser")
            .authenticated()
            .require_license_features::<License>([])
            .path_param("person_id", "Canonical Studio person id")
            .handler(revoke_platform_administrator)
            .no_content_response(StatusCode::NO_CONTENT, "Revoked")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .error_503(openapi)
            .register(router, openapi),
    )
}
