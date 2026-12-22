//! studio-reports -- the reports a Studio draws, and where each one's data
//! comes from in an organization (ADR-0033).
//!
//! A report is a **definition** (`definition.rs`) drawn over a **data set**.
//! The definition says which sheets the report has and, for a table, which
//! columns; the planning team's roadmap workbook is the built-in
//! `back_roadmap`. The data set today is the roadmap board as the catalogue
//! reads it (`studio_kit_ports::roadmap`) with the planning team's plan
//! (`roadmap/plan.rs`). An organization configures a report once -- a GitHub
//! connection and the plan file in its repository (`source.rs`) -- and a
//! refresh (`reports.refresh`) reads the plan again and syncs the board.
//!
//! What stays in the catalogue is reading the board: a board is a source of
//! component facts too, shown on a gear's card whether or not anyone draws a
//! report.
//!
//! The Reports kit's crate (`kits/org-reports/backend`, issue #1201): it
//! names the core only through `studio_kit_ports` -- its kit and API domain,
//! whether it starts, the roadmap board, the organization's domain objects,
//! the plan file through a connection, the people directory, the tasks and
//! schedules, the claimed-route check and the GTS inventory.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

pub mod definition;
mod github;
pub mod gts;
mod idempotency;
pub mod mirror;
mod org_scope;
pub mod people_links;
pub mod plan_edit;
pub mod refresh_task;
mod rest;
pub mod roadmap;
pub mod service;
pub mod source;
mod store;
pub mod xlsx;

/// Every type this gear declares in the model.
fn declared_types() -> Vec<studio_kit_ports::objects::TypeNeed> {
    vec![store::ModelStore::need()]
}

// For the core's kits' claims test and its declared-types snapshot.
inventory::submit! {
    studio_kit_ports::objects::DeclaredTypes {
        gear: "studio-reports",
        types: declared_types,
    }
}

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::objects::OrgObjects;
use studio_kit_ports::roadmap::RoadmapCatalog;
use studio_kit_ports::tasks::Schedules;
use studio_kit_ports::{claims, composition, gate, records};
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};
use tracing::info;
use types_registry_sdk::{RegisterResult, TypesRegistryClient};

use service::{CatalogLink, ReportsService};

#[toolkit::gear(
    name = "studio-reports",
    deps = [types_registry, account_management, credstore],
    capabilities = [rest]
)]
#[derive(Default)]
pub struct StudioReportsGear {
    service: std::sync::OnceLock<Arc<ReportsService>>,
}

#[async_trait]
impl Gear for StudioReportsGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let registry = ctx.client_hub().get::<dyn TypesRegistryClient>()?;
        let results = registry.register(gts::type_schemas()).await?;
        RegisterResult::ensure_all_ok(&results)?;
        info!("studio-reports: types registered");
        Ok(())
    }
}

fn build_store(ctx: &GearCtx) -> Arc<dyn store::ReportStore> {
    let legacy = build_legacy_store(ctx);
    if records::keeps_in_model(ctx, "studio-reports", "sources") {
        return Arc::new(store::ModelStore::new(legacy, ctx.client_hub()));
    }
    // Kept in the old store: what the model holds moves back.
    Arc::new(store::ModelStore::returning(legacy, ctx.client_hub()))
}

fn build_legacy_store(ctx: &GearCtx) -> Arc<dyn store::ReportStore> {
    #[cfg(feature = "graph")]
    {
        match ctx
            .client_hub()
            .get::<dyn graph_storage_sdk::GraphStorageClientV1>()
        {
            Ok(client) => return Arc::new(store::GraphStore::new(client)),
            Err(e) => tracing::warn!(
                error = %e,
                "studio-reports: graph-storage client unavailable -- report sources are kept in memory"
            ),
        }
    }
    let _ = ctx;
    Arc::new(store::MemoryStore::default())
}

#[async_trait]
impl RestApiCapability for StudioReportsGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let hub = ctx.client_hub();
        let catalog: CatalogLink = {
            let hub = Arc::clone(&hub);
            Arc::new(move || {
                hub.get::<dyn RoadmapCatalog>().map_err(|_| {
                    anyhow::anyhow!("the components catalogue is not part of this deployment")
                })
            })
        };
        // Resolved per read: without a GitHub connector a plan can still be
        // uploaded, and reading one from a repository says why it cannot.
        let reader = Some(Arc::new(github::GitHubPlanReader::new(Arc::clone(&hub)))
            as Arc<dyn github::PlanReader>);
        let schedules: service::SchedulesLink = {
            let hub = Arc::clone(&hub);
            Arc::new(move || {
                hub.get::<dyn Schedules>().map_err(|_| {
                    anyhow::anyhow!("studio-scheduler is not running in this deployment")
                })
            })
        };
        let domain: service::DomainLink = {
            let hub = Arc::clone(&hub);
            Arc::new(move || {
                hub.get::<dyn OrgObjects>()
                    .map_err(|_| anyhow::anyhow!("the domain model is not part of this deployment"))
            })
        };
        let service = Arc::new(
            ReportsService::new(build_store(ctx), catalog, reader)
                .with_schedules(schedules)
                .with_domain(domain),
        );
        studio_kit_ports::tasks::register(Arc::new(refresh_task::RefreshTask::new(
            Arc::clone(&service),
            Arc::clone(&hub),
        )))?;
        let _ = self.service.set(Arc::clone(&service));
        // Who reaches an organization: the core's check, the tenant read as
        // the caller, the guard documents, kits and sessions already put in
        // front of a tenant a request names.
        let router = rest::register_routes(router, openapi, service, Arc::clone(&hub));
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check.
        let claims = hub.get::<dyn claims::RouteClaims>()?;
        Ok(gate::gate_api(
            claims.with_claimed_routes(router, "studio-reports"),
        ))
    }
}

/// This test binary's voucher, for the core's proofs its fakes make: taken
/// once, here only (`studio_kit_ports::reach::Voucher`).
#[cfg(test)]
pub(crate) fn test_voucher() -> &'static studio_kit_ports::reach::Voucher {
    static V: std::sync::OnceLock<&'static studio_kit_ports::reach::Voucher> =
        std::sync::OnceLock::new();
    V.get_or_init(|| {
        studio_kit_ports::reach::Voucher::take().expect("nothing else in this binary takes it")
    })
}

/// A security context for tests, in one organization.
#[cfg(test)]
pub(crate) fn test_ctx(tenant: u128) -> toolkit_security::SecurityContext {
    toolkit_security::SecurityContext::builder()
        .subject_id(uuid::Uuid::from_u128(0xca7))
        .subject_type("service")
        .subject_tenant_id(uuid::Uuid::from_u128(tenant))
        .build()
        .expect("security context")
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (ADR-0079 §5), and the core lists no
// kit's domain.
inventory::submit! {
    composition::KitGear {
        gear: "studio-reports",
        kit: "org-reports",
    }
}
inventory::submit! { composition::ApiDomain("studio-reports") }

/// The kit gears this crate registers (ADR-0079 §7): the gears the core's
/// composition switch starts and stops with the kit, held here, beside their
/// registrations, rather than in a list of every kit's in the core.
#[cfg(test)]
mod kit_gears_tests {
    #[test]
    fn the_crate_registers_its_kit_gears() {
        let mut registered: Vec<(&str, &str)> =
            inventory::iter::<studio_kit_ports::composition::KitGear>
                .into_iter()
                .map(|g| (g.gear, g.kit))
                .collect();
        registered.sort_unstable();
        assert_eq!(registered, [("studio-reports", "org-reports")]);
    }
}

/// What ADR-0071 §6 gives this kit, held to its own `kit.json`: the types
/// and tools its gears' claims name.
#[cfg(test)]
mod adr_claims_tests {
    #[test]
    fn the_kit_json_claims_what_the_adr_gives_the_kit() {
        let kit: serde_json::Value =
            serde_json::from_str(include_str!("../../kit.json")).expect("the kit.json reads");
        let claimed = |key: &str| -> Vec<String> {
            kit["gears"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g[key].as_array().into_iter().flatten())
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let types = claimed("types");
        let t = "report-source";
        assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
    }
}
