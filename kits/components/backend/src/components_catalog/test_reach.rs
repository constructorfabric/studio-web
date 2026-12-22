//! The core's reachability check, faked for the catalogue's tests
//! (`studio_kit_ports::reach::TenantReach`): it admits the tenants it is
//! given and makes the proofs with this test binary's voucher.

use std::sync::Arc;

use studio_kit_ports::reach::{NotReached, Reached, RunReach, TenantReach, Voucher};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// This test binary's voucher: the core's, which the core's tests take.
pub(crate) fn voucher() -> &'static Voucher {
    crate::test_voucher()
}

/// Admits the tenants listed; every tenant when none is.
struct Reaches(Vec<Uuid>);

impl Reaches {
    fn check(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        if self.0.is_empty() || self.0.contains(&tenant) {
            Reached::vouch(voucher(), ctx, tenant)
                .map_err(|e| NotReached::Unavailable(e.to_string()))
        } else {
            Err(NotReached::Refused(tenant))
        }
    }
}

#[async_trait::async_trait]
impl TenantReach for Reaches {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        self.check(ctx, tenant)
    }

    async fn reach_organization_of(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached> {
        self.check(ctx, scope)
    }

    async fn reach_for_run(&self, _: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(tenant))
    }

    async fn reach_platform(&self, ctx: &SecurityContext) -> Result<Reached, NotReached> {
        self.check(ctx, ROOT)
    }

    /// The gear in `tenant`, as the core makes it: here the proof's caller
    /// acting there, which is all a store keeping tenants apart reads. The
    /// platform's root only on a proof of the root, as in the core.
    async fn as_gear(
        &self,
        within: &Reached,
        _gear: &str,
        tenant: Uuid,
    ) -> Result<SecurityContext, NotReached> {
        if tenant == ROOT && within.tenant() != ROOT {
            return Err(NotReached::Refused(tenant));
        }
        Ok(self.check(within.caller(), tenant)?.acting().clone())
    }

    /// The gear's reader of the root, on any proof, as the core makes it:
    /// a service subject of its own in the root.
    async fn as_gear_reading_root(
        &self,
        _within: &Reached,
        _gear: &str,
    ) -> Result<SecurityContext, NotReached> {
        reader()
    }
}

/// The platform's root.
const ROOT: Uuid = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;

/// The subject this double reads the platform's root as.
pub(crate) const READER: Uuid = Uuid::from_u128(0x2ead);

fn reader() -> Result<SecurityContext, NotReached> {
    SecurityContext::builder()
        .subject_id(READER)
        .subject_type("service")
        .subject_tenant_id(ROOT)
        .build()
        .map_err(|e| NotReached::Unavailable(e.to_string()))
}

/// A hub whose check admits `tenants` (none: no tenant but the caller's
/// home, which needs no check).
pub(crate) fn hub(tenants: &[Uuid]) -> Arc<ClientHub> {
    let hub = Arc::new(ClientHub::new());
    let admitted = if tenants.is_empty() {
        vec![Uuid::nil()]
    } else {
        tenants.to_vec()
    };
    hub.register::<dyn TenantReach>(Arc::new(Reaches(admitted)));
    hub
}

/// A hub whose check admits every tenant, the platform's root too.
pub(crate) fn everywhere() -> Arc<ClientHub> {
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn TenantReach>(Arc::new(Reaches(Vec::new())));
    hub
}

/// Admit every tenant on `hub` too.
pub(crate) fn admit_everywhere(hub: &ClientHub) {
    hub.register::<dyn TenantReach>(Arc::new(Reaches(Vec::new())));
}

/// The core's check as it answers a curator (`reach::answer_approval`,
/// `reach::reach_answering`), faked: each caller reaches their own home and
/// the tenants `members` names for them; the platform's administrators
/// reach the root; they and the curators the platform named contribute and
/// answer; an answer stands on a request `objects` holds open, and this
/// gear, as itself, reaches the organization that asked and the tenants
/// `under` names below it, while it is.
pub(crate) struct Curation {
    pub admins: Vec<Uuid>,
    pub curators: Vec<Uuid>,
    pub members: Vec<(Uuid, Uuid)>,
    pub under: Vec<(Uuid, Uuid)>,
    pub objects: Arc<studio_kit_ports::objects::MemoryObjects>,
}

/// The subject this double's gear acts as in an organization that asked.
pub(crate) const ANSWERING_GEAR: Uuid = Uuid::from_u128(0x6ea7);

impl Curation {
    fn reaches(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        let member =
            ctx.subject_tenant_id() == tenant || self.members.contains(&(ctx.subject_id(), tenant));
        if tenant == ROOT || !member {
            return Err(NotReached::Refused(tenant));
        }
        Reached::vouch(voucher(), ctx, tenant).map_err(|e| NotReached::Unavailable(e.to_string()))
    }

    fn admin(&self, ctx: &SecurityContext) -> bool {
        self.admins.contains(&ctx.subject_id())
    }

    fn curates(&self, ctx: &SecurityContext) -> bool {
        self.admin(ctx) || self.curators.contains(&ctx.subject_id())
    }

    async fn open(&self, kind: &str, organization: Uuid, key: &str) -> bool {
        use studio_kit_ports::objects::{APPROVAL_REQUEST, OrgObjects, approval_id};
        let root = SecurityContext::builder()
            .subject_id(READER)
            .subject_tenant_id(ROOT)
            .build()
            .expect("the root's context");
        let id = approval_id(kind, organization, key);
        self.objects
            .list(&root, APPROVAL_REQUEST)
            .await
            .unwrap_or_default()
            .iter()
            .any(|o| o.instance_id == id)
    }
}

#[async_trait::async_trait]
impl TenantReach for Curation {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        self.reaches(ctx, tenant)
    }

    async fn reach_organization_of(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached> {
        self.reaches(ctx, scope)
    }

    async fn reach_for_run(&self, _: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(tenant))
    }

    async fn reach_platform(&self, ctx: &SecurityContext) -> Result<Reached, NotReached> {
        if !self.admin(ctx) {
            return Err(NotReached::Refused(ROOT));
        }
        Reached::vouch(voucher(), ctx, ROOT).map_err(|e| NotReached::Unavailable(e.to_string()))
    }

    async fn as_gear(
        &self,
        within: &Reached,
        _gear: &str,
        tenant: Uuid,
    ) -> Result<SecurityContext, NotReached> {
        if tenant == ROOT && within.tenant() != ROOT {
            return Err(NotReached::Refused(tenant));
        }
        Ok(within.acting().clone())
    }

    async fn as_gear_reading_root(
        &self,
        _within: &Reached,
        _gear: &str,
    ) -> Result<SecurityContext, NotReached> {
        reader()
    }

    async fn contribute_to_platform(
        &self,
        ctx: &SecurityContext,
    ) -> Result<studio_kit_ports::reach::PlatformContribution, NotReached> {
        if !self.curates(ctx) {
            return Err(NotReached::Refused(ROOT));
        }
        Ok(studio_kit_ports::reach::PlatformContribution::vouch(
            voucher(),
            ctx,
        ))
    }

    async fn answer_approval(
        &self,
        ctx: &SecurityContext,
        kind: &str,
        organization: Uuid,
        key: &str,
    ) -> Result<studio_kit_ports::reach::ApprovalAnswer, NotReached> {
        if !self.curates(ctx) {
            return Err(NotReached::Refused(ROOT));
        }
        if !self.open(kind, organization, key).await {
            return Err(NotReached::Refused(organization));
        }
        Ok(studio_kit_ports::reach::ApprovalAnswer::vouch(
            voucher(),
            ctx,
            "component.curate",
            kind,
            organization,
            key,
        ))
    }

    async fn reach_answering(
        &self,
        answer: &studio_kit_ports::reach::ApprovalAnswer,
        _gear: &str,
        tenant: Uuid,
    ) -> Result<Reached, NotReached> {
        let organization = answer.organization();
        let inside = tenant == organization || self.under.contains(&(tenant, organization));
        if tenant == ROOT || !inside {
            return Err(NotReached::Refused(tenant));
        }
        if !self.open(answer.kind(), organization, answer.key()).await {
            return Err(NotReached::Refused(organization));
        }
        let gear = SecurityContext::builder()
            .subject_id(ANSWERING_GEAR)
            .subject_type("service")
            .subject_tenant_id(tenant)
            .build()
            .map_err(|e| NotReached::Unavailable(e.to_string()))?;
        Reached::vouch(voucher(), &gear, tenant).map_err(|e| NotReached::Unavailable(e.to_string()))
    }
}
