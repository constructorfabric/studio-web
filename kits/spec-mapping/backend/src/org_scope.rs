//! `?organization_id=`: the organization a request is about, when that is not
//! the caller's home tenant (a platform administrator's home is the platform
//! root).
//!
//! [`OrgCtx`] is the extractor the routes take instead of
//! `Extension<SecurityContext>`. With no `organization_id` it is the caller's
//! own context. With one, the caller has to reach it -- the tenant read as
//! the caller through account-management, the platform's visibility rule --
//! and the handler gets the same caller acting in that tenant
//! (`studio_kit_ports::org::acting_in`). Refused, it is 404: "not yours" and
//! "not there" are one answer. The core's `org_scope` answers it the same way
//! for its gears; the Costs kit's crate has the same module.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use toolkit::api::canonical_prelude::*;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The query parameter, as a route documents it.
pub const PARAM: &str = "organization_id";
pub const PARAM_DOC: &str =
    "The organization the request is about; the caller's home tenant when absent";

/// The same refusal the core's `org_scope` answers: an organization the
/// caller does not reach is not there.
#[resource_error(gts_id!("cf.studio._.organizations.v1~"))]
pub struct OrganizationScopeError;

/// Who reaches an organization, put on the gear's routes as an `Extension`.
#[derive(Clone)]
pub struct OrgAccess(pub Arc<dyn AccountManagementClient>);

impl OrgAccess {
    /// Whether the caller reads the tenant `org`.
    async fn may_reach(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        match self.0.get_tenant(ctx, org).await {
            Ok(_) => true,
            Err(e) => {
                tracing::debug!(%org, "studio-spec-mapping: organization not reachable by this caller ({e})");
                false
            }
        }
    }
}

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
    if !access.may_reach(ctx, org).await {
        return Err(OrganizationScopeError::not_found(format!(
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
                CanonicalError::internal("studio-spec-mapping does not resolve organizations")
                    .create()
                    .into_response()
            })?;
        resolve(&access, &ctx, q.organization_id)
            .await
            .map(Self)
            .map_err(IntoResponse::into_response)
    }
}
