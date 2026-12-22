//! Where the catalogue acts (ADR-0079 Amendment 3): only on the core's proof,
//! picked in one place ([`CatalogService::acting_in`]). The platform's tier
//! is written on a platform administrator's proof; a run acts in its own
//! tenant and in the ones the core proves for it; a refusal stays one.

use std::sync::Arc;

use studio_kit_ports::catalog_graph::MemorySink;
use studio_kit_ports::reach::{NotReached, Reached, RunReach, TenantReach};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{CatalogService, as_run};
use crate::components_catalog::registry_curation::Curator;
use crate::components_catalog::test_reach;
use crate::components_catalog::tiers::PLATFORM_TENANT;
use crate::components_catalog::{gts, test_reach::voucher};

const ORG: Uuid = Uuid::from_u128(0x0c31);
const PROJECT: Uuid = Uuid::from_u128(0x0c32);
const OTHER: Uuid = Uuid::from_u128(0x0c33);

fn ctx_in(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xad))
        .subject_type("user")
        .subject_tenant_id(tenant)
        .build()
        .expect("security context")
}

fn service(hub: Arc<ClientHub>) -> CatalogService {
    let service = CatalogService::new(Arc::new(MemorySink::tenant_scoped()), "k".to_owned(), None);
    service.set_hub(hub);
    service
}

fn refused(e: &anyhow::Error) -> Option<Uuid> {
    match e.downcast_ref::<NotReached>() {
        Some(NotReached::Refused(tenant)) => Some(*tenant),
        _ => None,
    }
}

fn curator(id: &str) -> Curator {
    Curator {
        id: id.to_owned(),
        name: None,
    }
}

/// What the root holds of the catalogue's settings, read straight from the
/// store.
async fn root_settings_kept(service: &CatalogService) -> usize {
    service
        .sink
        .list(&ctx_in(PLATFORM_TENANT), Some(gts::REGISTRY_SETTINGS_TYPE))
        .await
        .expect("the store answers")
        .len()
}

#[tokio::test]
async fn a_member_who_is_no_platform_administrator_is_refused_a_platform_tier_write() {
    // The core proves the member's organization, never the root.
    let service = service(test_reach::hub(&[ORG]));
    let member = ctx_in(ORG);

    let e = service
        .set_gear_curators(&member, vec![curator("u1")])
        .await
        .expect_err("a member writes nothing in the root");
    assert_eq!(refused(&e), Some(PLATFORM_TENANT), "{e:#}");

    let e = service
        .acting_in(&member, PLATFORM_TENANT)
        .await
        .expect_err("the root is a platform administrator's");
    assert_eq!(refused(&e), Some(PLATFORM_TENANT), "{e:#}");
    assert_eq!(root_settings_kept(&service).await, 0, "nothing was written");
}

#[tokio::test]
async fn a_platform_administrator_writes_the_platform_tier() {
    // The core proves the root for a platform administrator.
    let service = service(test_reach::everywhere());
    let admin = ctx_in(ORG);

    let kept = service
        .set_gear_curators(&admin, vec![curator("u1")])
        .await
        .expect("a platform administrator writes the root");
    assert_eq!(kept, vec![curator("u1")]);
    assert_eq!(root_settings_kept(&service).await, 1);
    assert_eq!(
        service.gear_curators(&admin).await.expect("read back"),
        vec![curator("u1")]
    );
}

/// The core's check for runs only: the tenants it proves for a run, and no
/// route's.
struct ProvesForRuns(Vec<Uuid>);

#[async_trait::async_trait]
impl TenantReach for ProvesForRuns {
    async fn reach(&self, _: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(tenant))
    }

    async fn reach_organization_of(
        &self,
        _: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(scope))
    }

    async fn reach_for_run(&self, run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        if !self.0.contains(&tenant) {
            return Err(NotReached::Refused(tenant));
        }
        Reached::vouch(voucher(), run.home().caller(), tenant)
            .map_err(|e| NotReached::Unavailable(e.to_string()))
    }
}

fn run_in(home: Uuid) -> RunReach {
    let worker = ctx_in(home);
    let home = Reached::vouch(voucher(), &worker, home).expect("proof");
    RunReach::vouch(voucher(), home, None)
}

#[tokio::test]
async fn a_run_acts_only_in_its_proven_tenants() {
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn TenantReach>(Arc::new(ProvesForRuns(vec![PROJECT])));
    let service = service(hub);
    let worker = ctx_in(ORG);

    as_run(Some(run_in(ORG)), async {
        let home = service.acting_in(&worker, ORG).await.expect("its own");
        assert_eq!(home.tenant(), ORG);
        let project = service
            .acting_in(&worker, PROJECT)
            .await
            .expect("the core proves it for the run");
        assert_eq!(project.tenant(), PROJECT);
        assert_eq!(project.acting().subject_tenant_id(), PROJECT);
        for tenant in [OTHER, PLATFORM_TENANT] {
            let e = service
                .acting_in(&worker, tenant)
                .await
                .expect_err("not proven for the run");
            assert_eq!(refused(&e), Some(tenant), "{e:#}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_refused_reach_stays_refused_with_no_fallback_to_the_runs_own_tenant() {
    // The route's check would admit every tenant; a run does not use it.
    let service = service(test_reach::everywhere());
    let worker = ctx_in(ORG);

    as_run(Some(run_in(ORG)), async {
        let e = service
            .reach(&ctx_in(PROJECT))
            .await
            .expect_err("a run nobody asked for is proven nothing but its own");
        assert_eq!(refused(&e), Some(PROJECT), "{e:#}");
        let e = service
            .acting_in(&worker, PROJECT)
            .await
            .expect_err("no fallback to the organization");
        assert_eq!(refused(&e), Some(PROJECT), "{e:#}");
    })
    .await;
}

/// The platform's tier is read as the catalogue's reader of the root
/// (`reach::as_gear_reading_root`), on any member's proof. The gear's own
/// identity, which writes, is not made at the root on that proof: the core's
/// stores refuse the reader any write, so nothing a member does through the
/// catalogue writes the platform's tier.
#[tokio::test]
async fn a_member_reads_the_platform_tier_as_the_catalogues_reader_only() {
    let hub = test_reach::hub(&[ORG]);
    let service = service(Arc::clone(&hub));
    let member = ctx_in(ORG);

    let reader = service
        .platform_reader(&member)
        .await
        .expect("a member reads the platform's tier");
    assert_eq!(reader.subject_tenant_id(), PLATFORM_TENANT);
    assert_eq!(reader.subject_id(), test_reach::READER);

    let within = service
        .reach(&member)
        .await
        .expect("the member's organization");
    let e = studio_kit_ports::reach::as_gear(
        &hub,
        &within,
        crate::components_catalog::model_types::GEAR,
        PLATFORM_TENANT,
    )
    .await
    .expect_err("the gear's own identity is not made at the root");
    assert_eq!(e, NotReached::Refused(PLATFORM_TENANT));
}
