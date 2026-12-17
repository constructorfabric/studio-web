//! `?organization_id=`: the organization a request is about, when that is not
//! the caller's home tenant (a platform administrator's home is the platform
//! root).
//!
//! [`OrgCtx`] is the extractor the routes take instead of
//! `Extension<SecurityContext>`. With no `organization_id` it is the caller's
//! own context. With one, the caller has to reach it -- the tenant read as
//! the caller through account-management, the platform's visibility rule and
//! the guard the core's `org_scope` puts in front of a tenant a request
//! names -- and the handler gets the same caller acting in that tenant
//! (`studio_kit_ports::org::acting_in`). Refused, it is 404: "not yours" and
//! "not there" are one answer.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use toolkit::api::canonical_prelude::*;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::rest::StudioReportsError;

/// The query parameter, as a route documents it.
pub const PARAM: &str = "organization_id";
pub const PARAM_DOC: &str =
    "The organization the request is about; the caller's home tenant when absent";

/// Whether the caller reaches a tenant.
#[async_trait]
pub trait WorkspaceAccess: Send + Sync + 'static {
    async fn may_reach(&self, ctx: &SecurityContext, tenant: Uuid) -> bool;
}

/// The real one: the tenant, read as the caller through account-management.
pub struct TenantMembership {
    client: Arc<dyn AccountManagementClient>,
}

impl TenantMembership {
    pub fn new(client: Arc<dyn AccountManagementClient>) -> Self {
        Self { client }
    }
}

#[async_trait]
impl WorkspaceAccess for TenantMembership {
    async fn may_reach(&self, ctx: &SecurityContext, tenant: Uuid) -> bool {
        match self.client.get_tenant(ctx, tenant).await {
            Ok(_) => true,
            Err(e) => {
                // Logged at debug, and without the caller's identity: a refusal
                // is the ordinary answer for an organization somebody does not
                // have.
                tracing::debug!(%tenant, "studio-reports: organization not reachable by this caller ({e})");
                false
            }
        }
    }
}

/// Who reaches an organization, put on the gear's routes as an `Extension`.
#[derive(Clone)]
pub struct OrgAccess(pub Arc<dyn WorkspaceAccess>);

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
    if !access.0.may_reach(ctx, org).await {
        return Err(StudioReportsError::not_found(format!(
            "there is no organization {org} for this caller"
        ))
        .with_resource(org.to_string())
        .create());
    }
    studio_kit_ports::org::acting_in(ctx, org)
        .map_err(|e| CanonicalError::internal(e.to_string()).create())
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
                CanonicalError::internal("studio-reports does not resolve organizations")
                    .create()
                    .into_response()
            })?;
        resolve(&access, &ctx, q.organization_id)
            .await
            .map(Self)
            .map_err(IntoResponse::into_response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Reaches(bool);

    #[async_trait]
    impl WorkspaceAccess for Reaches {
        async fn may_reach(&self, _ctx: &SecurityContext, _tenant: Uuid) -> bool {
            self.0
        }
    }

    #[tokio::test]
    async fn the_home_tenant_needs_no_check_and_another_is_reached_or_not_there() {
        let ctx = crate::test_ctx(1);
        let refused = OrgAccess(Arc::new(Reaches(false)));
        let home = resolve(&refused, &ctx, None).await.expect("home");
        assert_eq!(home.subject_tenant_id(), Uuid::from_u128(1));
        let same = resolve(&refused, &ctx, Some(Uuid::from_u128(1)))
            .await
            .expect("the home, named");
        assert_eq!(same.subject_tenant_id(), Uuid::from_u128(1));
        assert!(
            resolve(&refused, &ctx, Some(Uuid::from_u128(2)))
                .await
                .is_err()
        );
        let reached = OrgAccess(Arc::new(Reaches(true)));
        let other = resolve(&reached, &ctx, Some(Uuid::from_u128(2)))
            .await
            .expect("reached");
        assert_eq!(other.subject_tenant_id(), Uuid::from_u128(2));
    }
}
