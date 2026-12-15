//! A caller acting in an organization other than its home.

use toolkit_security::{SecurityContext, SecurityContextBuildError};
use uuid::Uuid;

/// The caller, acting in `tenant`: the same person, token and scopes, with
/// `tenant` as the tenant everything downstream reads and writes in. Only
/// after the caller has been shown to reach it.
pub fn acting_in(
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Result<SecurityContext, SecurityContextBuildError> {
    let mut b = SecurityContext::builder()
        .subject_id(ctx.subject_id())
        .subject_tenant_id(tenant)
        .token_scopes(ctx.token_scopes().to_vec());
    if let Some(t) = ctx.subject_type() {
        b = b.subject_type(t);
    }
    if let Some(t) = ctx.bearer_token() {
        b = b.bearer_token(t.clone());
    }
    b.build()
}

/// The caller acting in organization `org`: the caller's own context when
/// that is its home already. Only after the caller has been shown to reach
/// what it acts on there.
pub fn acting_in_org(
    ctx: &SecurityContext,
    org: Uuid,
) -> Result<SecurityContext, SecurityContextBuildError> {
    if ctx.subject_tenant_id() == org {
        return Ok(ctx.clone());
    }
    acting_in(ctx, org)
}

/// Whether an organization is a vendor (ADR-0073 Amendment 4): it shares its
/// projects' code with companies. A platform administrator sets it; the
/// core's studio-organizations publishes this on the ClientHub.
#[async_trait::async_trait]
pub trait OrganizationVendors: Send + Sync {
    /// The organization `tenant` is, or hangs under (a workspace's, a
    /// project's), read as the caller, and whether it is a vendor. `None`
    /// when the caller does not reach one.
    async fn vendor_of(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Option<(Uuid, bool)>>;
}
