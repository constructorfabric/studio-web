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

/// ClientHub key under which the core's studio-user publishes its readers
/// for other gears (`hub.get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))`).
///
/// Not a plugin: nothing selects between implementations, so unlike
/// `studio-credstore-pg` this is not published to the types-registry — the id is
/// the hub's scope key and nothing more.
pub const IDENTITY_INSTANCE_ID: &str = "cf.studio._.user_identity.v1~";

/// May the caller administer an organization: is one privilege theirs to use?
///
/// The administrative half of ADR-0019 §3, published so a gear other than this
/// one asks the same question the same way, rather than re-deriving it from
/// the access config and drifting from it. The answer is the platform
/// administrator arm plus studio-user's `IdentityService::may_administer`: ownership on any
/// model, and the privilege on the roles model.
///
/// Never the PDP's to answer. On the `tenant` model its clamp admits every
/// member, which is the widening this exists to prevent.
#[async_trait::async_trait]
pub trait OrgAuthority: Send + Sync + 'static {
    async fn may_administer(&self, ctx: &SecurityContext, org_id: Uuid, privilege: &str) -> bool;

    /// May the caller dispose of an organization — delete it, or hand it over?
    /// Its owner, or a platform administrator; never a privilege (ADR-0019
    /// §2). Asked here so a gear that disposes of organizations does not read
    /// the access config itself (ADR-0040 §2).
    async fn may_dispose(&self, ctx: &SecurityContext, org_id: Uuid) -> bool;

    /// May the caller use what one member privilege names (`session.open`,
    /// `document.edit`) in an organization? On the roles model the privilege
    /// is needed, as for [`Self::may_administer`]; on the `tenant` model, which
    /// has no roles to hold it by, every active member may (ADR-0082).
    ///
    /// The default is the stricter administrative answer, for a test double
    /// that implements only that.
    async fn may_use(&self, ctx: &SecurityContext, org_id: Uuid, privilege: &str) -> bool {
        self.may_administer(ctx, org_id, privilege).await
    }
}
