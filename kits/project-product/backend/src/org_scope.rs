//! `?organization_id=`: the organization a request is about, when that is not
//! the caller's home tenant (a platform administrator's home is the platform
//! root). The kit's own copy of the core's `org_scope` utility (ADR-0079
//! Amendment 4), as the other kits' crates keep one.
//!
//! [`OrgCtx`] is the extractor the routes take instead of
//! `Extension<SecurityContext>`. With no `organization_id` it is the caller's
//! own context. With one, the caller has to reach it -- the core's check, the
//! tenant read as the caller (`studio_kit_ports::reach`) -- and the handler
//! gets the same caller acting in that tenant, the proof's `acting`. Refused,
//! it is 404: "not yours" and "not there" are one answer.

use std::sync::Arc;

use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use toolkit::api::canonical_prelude::*;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::product::StudioProductError;

/// The query parameter, as a route documents it.
pub const PARAM: &str = "organization_id";
pub const PARAM_DOC: &str =
    "The organization the request is about; the caller's home tenant when absent";

/// Who reaches an organization, put on the gear's routes as an `Extension`:
/// the ClientHub the core's check is read from.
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
        Err(studio_kit_ports::reach::NotReached::Refused(_)) => Err(StudioProductError::not_found(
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
                CanonicalError::internal("studio-product does not resolve organizations")
                    .create()
                    .into_response()
            })?;
        resolve(&access, &ctx, q.organization_id)
            .await
            .map(Self)
            .map_err(IntoResponse::into_response)
    }
}

/// The core's proof that the caller reaches the organization the request
/// names (its home tenant when none is named): what a route that keeps a
/// record on the organization hands the records port
/// (`studio_kit_ports::records`). Its `acting` is the context [`OrgCtx`]
/// would give.
pub struct OrgProof(pub studio_kit_ports::reach::Reached);

impl<S: Send + Sync> FromRequestParts<S> for OrgProof {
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
        let access = parts
            .extensions
            .get::<OrgAccess>()
            .cloned()
            .ok_or_else(|| {
                CanonicalError::internal("studio-product does not resolve organizations")
                    .create()
                    .into_response()
            })?;
        let org = q.organization_id.unwrap_or_else(|| ctx.subject_tenant_id());
        match studio_kit_ports::reach::reach(&access.0, &ctx, org).await {
            Ok(reached) => Ok(Self(reached)),
            Err(studio_kit_ports::reach::NotReached::Refused(_)) => {
                Err(StudioProductError::not_found(format!(
                    "there is no organization {org} for this caller"
                ))
                .with_resource(org.to_string())
                .create()
                .into_response())
            }
            Err(studio_kit_ports::reach::NotReached::Unavailable(why)) => {
                Err(CanonicalError::service_unavailable()
                    .with_detail(why)
                    .create()
                    .into_response())
            }
        }
    }
}
