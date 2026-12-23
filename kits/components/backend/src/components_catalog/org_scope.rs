//! `?organization_id=`: the organization a request is about, when that is not
//! the caller's home tenant (a platform administrator's home is the platform
//! root).
//!
//! [`OrgCtx`] is the extractor the catalogue's routes take instead of
//! `Extension<SecurityContext>`. With no `organization_id` it is the caller's
//! own context. With one, the caller has to reach it -- the tenant read as
//! the caller, the core's check (`studio_kit_ports::reach`, ADR-0079
//! Amendment 3) -- and the handler gets the same caller acting in that
//! tenant, as the core's proof carries it. Refused, it is 404: "not yours"
//! and "not there" are one answer.
//!
//! The catalogue's own, as each kit's crate keeps its own (the reports,
//! costs, delivery and spec-mapping kits'); the core keeps its own for its
//! gears.

use std::sync::Arc;

use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use toolkit::api::canonical_prelude::*;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::rest::StudioComponentsCatalogError;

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

/// The context a request works in, given the tenant it names: the caller's
/// own for none (or its home), else the caller acting in that tenant once
/// the core's check says it reaches it.
pub async fn resolve(
    access: &OrgAccess,
    ctx: &SecurityContext,
    org: Option<Uuid>,
) -> Result<SecurityContext, CanonicalError> {
    let Some(org) = org.filter(|o| *o != ctx.subject_tenant_id()) else {
        return Ok(ctx.clone());
    };
    match studio_kit_ports::reach::reach(&access.0, ctx, org).await {
        Ok(reached) => Ok(reached.acting().clone()),
        Err(studio_kit_ports::reach::NotReached::Refused(_)) => {
            Err(StudioComponentsCatalogError::not_found(format!(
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
                CanonicalError::internal("studio-components-catalog does not resolve organizations")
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

    fn caller(home: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0x5e1f))
            .subject_tenant_id(Uuid::from_u128(home))
            .build()
            .unwrap()
    }

    /// The home tenant needs no check; another is reached through the core's
    /// check, or is not there.
    #[tokio::test]
    async fn the_home_tenant_needs_no_check_and_another_is_reached_or_not_there() {
        let ctx = caller(1);
        let refused = OrgAccess(super::super::test_reach::hub(&[]));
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
        let reached = OrgAccess(super::super::test_reach::hub(&[Uuid::from_u128(2)]));
        let other = resolve(&reached, &ctx, Some(Uuid::from_u128(2)))
            .await
            .expect("reached");
        assert_eq!(other.subject_tenant_id(), Uuid::from_u128(2));
        assert_eq!(other.subject_id(), ctx.subject_id());
    }
}
