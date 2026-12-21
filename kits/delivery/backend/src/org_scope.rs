//! `?organization_id=`: the organization a request is about, when that is not
//! the caller's home tenant (a platform administrator's home is the platform
//! root).
//!
//! [`OrgCtx`] is the extractor the routes take instead of
//! `Extension<SecurityContext>`. With no `organization_id` it is the caller's
//! own context. With one, the caller has to reach it -- the tenant read as
//! the caller through account-management, the platform's visibility rule --
//! and the handler gets the same caller acting in that tenant
//! (the core's proof, `studio_kit_ports::reach`). Refused, it is 404: "not yours" and
//! "not there" are one answer.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use toolkit::api::canonical_prelude::*;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::rest::StudioEnvironmentsError;

/// Who reaches an organization, put on the gear's routes as an `Extension`.
#[derive(Clone)]
pub struct OrgAccess(pub Arc<ClientHub>);

#[derive(Debug, Default, serde::Deserialize)]
struct OrganizationQuery {
    #[serde(default)]
    organization_id: Option<Uuid>,
}

/// The context a request works in, given the organization it names.
async fn resolve(
    access: &OrgAccess,
    ctx: &SecurityContext,
    org: Option<Uuid>,
) -> Result<SecurityContext, CanonicalError> {
    let Some(org) = org.filter(|o| *o != ctx.subject_tenant_id()) else {
        return Ok(ctx.clone());
    };
    // The core's check, the tenant read as the caller: its proof carries
    // the caller acting there.
    match studio_kit_ports::reach::reach(&access.0, ctx, org).await {
        Ok(reached) => Ok(reached.acting().clone()),
        Err(studio_kit_ports::reach::NotReached::Refused(_)) => {
            Err(StudioEnvironmentsError::not_found(format!(
                "there is no organization {org} for this caller"
            ))
            .with_resource(org.to_string())
            .create())
        }
        Err(studio_kit_ports::reach::NotReached::Unavailable(why)) => {
            Err(CanonicalError::service_unavailable()
                .with_detail(why)
                .create())
        }
    }
}

/// The caller's context in the organization the request names.
pub struct OrgCtx(pub SecurityContext);

impl<S: Send + Sync> FromRequestParts<S> for OrgCtx {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ctx = parts
            .extensions
            .get::<SecurityContext>()
            .cloned()
            .ok_or_else(|| {
                CanonicalError::internal("no security context on an authenticated route")
                    .create()
                    .into_response()
            })?;
        let Query(q) = Query::<OrganizationQuery>::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        if q.organization_id.is_none() {
            return Ok(Self(ctx));
        }
        let access = parts
            .extensions
            .get::<OrgAccess>()
            .cloned()
            .ok_or_else(|| {
                CanonicalError::internal("studio-environments does not resolve organizations")
                    .create()
                    .into_response()
            })?;
        resolve(&access, &ctx, q.organization_id)
            .await
            .map(Self)
            .map_err(IntoResponse::into_response)
    }
}

/// An organization tenant's type, as the core's studio-organizations
/// creates one.
const ORGANIZATION_TENANT_TYPE: &str =
    "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~";

/// The organization a project or workspace hangs under (project → workspace →
/// organization), read as the caller, so a caller learns nothing about an
/// organization their scope does not reach. `None` when any step fails or no
/// organization is found within that many steps up. The core's
/// `organizations::sdk::organization_of`, read the same way.
pub async fn organization_of(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    scope: Uuid,
) -> Option<Uuid> {
    let mut id = scope;
    for _ in 0..3 {
        let tenant = am.get_tenant(ctx, id).await.ok()?;
        if tenant.tenant_type.as_deref() == Some(ORGANIZATION_TENANT_TYPE) {
            return Some(id);
        }
        id = tenant.parent_id?.0;
    }
    None
}
