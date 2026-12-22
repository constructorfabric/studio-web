//! `?organization_id=`: the organization a request is about, when that is not
//! the caller's home tenant (a platform administrator's home is the platform
//! root).
//!
//! [`OrgCtx`] is the extractor the routes take instead of
//! `Extension<SecurityContext>`. With no `organization_id` it is the caller's
//! own context. With one, the caller has to reach it -- the tenant read as
//! the caller through account-management, the platform's visibility rule and
//! the guard the core's `org_scope` puts in front of a tenant a request
//! names -- and the handler gets the same caller acting in that tenant, as
//! the core's proof carries it (`studio_kit_ports::reach`). Refused, it is
//! 404: "not yours" and "not there" are one answer.

use std::sync::Arc;

use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use toolkit::api::canonical_prelude::*;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::rest::StudioReportsError;

/// The query parameter, as a route documents it.
pub const PARAM: &str = "organization_id";
pub const PARAM_DOC: &str =
    "The organization the request is about; the caller's home tenant when absent";

/// Who reaches an organization, put on the gear's routes as an `Extension`:
/// the core's check, resolved per request from the ClientHub.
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
    reach(&access.0, ctx, org)
        .await
        .map(|reached| reached.acting().clone())
}

/// The core's proof that `ctx` reaches `org` (`studio_kit_ports::reach`),
/// or the answer a route gives when it does not: 404, "not yours" and "not
/// there" being one answer, or 503 when it cannot be told now.
pub async fn reach(
    hub: &ClientHub,
    ctx: &SecurityContext,
    org: Uuid,
) -> Result<studio_kit_ports::reach::Reached, CanonicalError> {
    match studio_kit_ports::reach::reach(hub, ctx, org).await {
        Ok(reached) => Ok(reached),
        Err(studio_kit_ports::reach::NotReached::Refused(_)) => Err(StudioReportsError::not_found(
            format!("there is no organization {org} for this caller"),
        )
        .with_resource(org.to_string())
        .create()),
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
    use studio_kit_ports::reach::{NotReached, Reached, RunReach, TenantReach};

    /// The core's check, answering one way for every tenant.
    struct Reaches(bool);

    #[async_trait::async_trait]
    impl TenantReach for Reaches {
        async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
            if self.0 {
                Ok(Reached::vouch(crate::test_voucher(), ctx, tenant).unwrap())
            } else {
                Err(NotReached::Refused(tenant))
            }
        }

        async fn reach_organization_of(
            &self,
            ctx: &SecurityContext,
            scope: Uuid,
        ) -> Result<Reached, NotReached> {
            self.reach(ctx, scope).await
        }

        async fn reach_for_run(&self, _: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
            Err(NotReached::Refused(tenant))
        }
    }

    fn access(reaches: bool) -> OrgAccess {
        let hub = Arc::new(ClientHub::new());
        hub.register::<dyn TenantReach>(Arc::new(Reaches(reaches)));
        OrgAccess(hub)
    }

    #[tokio::test]
    async fn the_home_tenant_needs_no_check_and_another_is_reached_or_not_there() {
        let ctx = crate::test_ctx(1);
        let refused = access(false);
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
        let reached = access(true);
        let other = resolve(&reached, &ctx, Some(Uuid::from_u128(2)))
            .await
            .expect("reached");
        assert_eq!(other.subject_tenant_id(), Uuid::from_u128(2));
    }
}
