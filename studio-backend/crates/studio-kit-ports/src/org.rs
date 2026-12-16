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

/// What a kit's gear may know of an organization, read as Studio rather than
/// as the caller (a vendor shares a project with a company it does not
/// reach, ADR-0086), and whether the caller owns one. Filled by the core's
/// studio-organizations.
#[async_trait::async_trait]
pub trait OrganizationDirectory: Send + Sync {
    /// Organization `org`'s name; `None` when `org` is no organization of
    /// this installation (a workspace, a project, nothing).
    async fn organization(&self, org: Uuid) -> anyhow::Result<Option<String>>;

    /// Tenant `tenant`'s name (an organization, a workspace, a project);
    /// `None` when there is none.
    async fn name_of(&self, tenant: Uuid) -> anyhow::Result<Option<String>>;

    /// Whether the caller is an owner of organization `org` (or a platform
    /// administrator).
    async fn is_owner(&self, ctx: &SecurityContext, org: Uuid) -> bool;
}

/// An organization's CI (ADR-0090 §3, §4) as a kit's gear starts a build
/// configuration from it. Filled by the core's studio-organizations.
#[async_trait::async_trait]
pub trait OrganizationCi: Send + Sync {
    /// The ADR-0089 `build_on` kind a project's build configuration starts
    /// from where `tenant` is (an organization, or a workspace or project
    /// under one), read as the caller: `environment` for Studio's own CI,
    /// `ci` (the repository's CI) for Gitea Actions. The organization's
    /// choice in force: one whose kit no longer applies reads as Studio's.
    /// `None` when the caller does not reach an organization there.
    async fn build_on_default(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Option<String>>;
}

/// A CI an organization may choose besides Studio's own (ADR-0090 §3),
/// contributed by the kit that brings it, from the kit's own module:
/// `inventory::submit! { CiKit { ci: "gitea-actions", kit: "gitea" } }`. The
/// core names the value; which kit must apply to the organization for it is
/// the kit's word, so the core names no kit.
pub struct CiKit {
    /// The value, as the organization's `ci` setting spells it.
    pub ci: &'static str,
    /// The slug of the kit that must apply to the organization.
    pub kit: &'static str,
}

inventory::collect!(CiKit);

/// The kit CI `ci` needs, as the kit that brings it said; `None` when no
/// linked kit brings it.
pub fn ci_kit(ci: &str) -> Option<&'static str> {
    inventory::iter::<CiKit>
        .into_iter()
        .find(|c| c.ci == ci)
        .map(|c| c.kit)
}
