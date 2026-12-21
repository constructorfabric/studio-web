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
        self.check(ctx, studio_kit_ports::connectors::PLATFORM_ROOT_TENANT)
    }

    /// The gear in `tenant`, as the core makes it: here the proof's caller
    /// acting there, which is all a store keeping tenants apart reads.
    async fn as_gear(
        &self,
        within: &Reached,
        _gear: &str,
        tenant: Uuid,
    ) -> Result<SecurityContext, NotReached> {
        Ok(self.check(within.caller(), tenant)?.acting().clone())
    }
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
