//! studio-components-catalog — a connector to crates.io that catalogues "our gears".
//!
//! Lists every crate under a keyword (constructorfabric), pulls each crate's
//! detail and version history from the public crates.io API, and stores them in
//! the knowledge graph as typed `gear` and `crate_version` nodes joined by
//! `has_version`. The portal reads them back to show the gears and their
//! published versions. Prefers the real graph-storage gear; falls back to an
//! in-memory store so the catalog still works when the `graph` feature is off.

mod activity;
mod candidates;
mod catalogue_levels;
mod component_detail;
mod core_ports; // the screen pictures and the sources re-read, through the core's ports
mod cratesio;
pub(crate) mod field_schema;
mod frontx_gdl;
mod history;
mod memo;
mod model_types; // its node types and relations, as the model keeps them
/// The Decisions block of an organization's Overview (ADR-0079 §4).
pub mod overview_block;
// What this gear registers, contributed to the offline GTS inventory
// (`crate::gts_inventory`, ADR-0079 §4).
inventory::submit! {
    studio_kit_ports::gts_inventory::GtsSchemas {
        gear: "studio-components-catalog",
        schemas: inventory_entries,
    }
}

/// This gear's documents as the inventory records them: the catalogue
/// graph's, in both registries.
fn inventory_entries() -> Vec<serde_json::Value> {
    use catalog_graph::gts;
    use studio_kit_ports::gts_inventory::{BOOT_FAILS, GRAPH_STORAGE, TYPES_REGISTRY, entry};
    let gear = "studio-components-catalog";
    let mut out: Vec<serde_json::Value> = gts::type_schemas()
        .into_iter()
        .map(|s| entry(TYPES_REGISTRY, gear, BOOT_FAILS, s))
        .collect();
    for s in gts::graph_node_type_schemas()
        .into_iter()
        .chain(gts::graph_edge_type_schemas())
    {
        out.push(entry(GRAPH_STORAGE, gear, BOOT_FAILS, s));
    }
    out
}
// A push through Studio's Git remote that went through: the organization's
// component registry reads the pushed project again (ADR-0041), through the
// Git port's push listeners (`studio_kit_ports::git::PushListener`).
inventory::submit! {
    studio_kit_ports::git::PushListener {
        gear: "studio-components-catalog",
        pushed: refresh_registry_after_push,
    }
}

/// Queue a `catalog.registry` walk of the pushed project, which reads only
/// the repositories whose files moved. Best effort: the push has already
/// succeeded.
fn refresh_registry_after_push(
    hub: std::sync::Arc<toolkit::client_hub::ClientHub>,
    ctx: toolkit_security::SecurityContext,
    pushed: studio_kit_ports::git::Pushed,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(async move {
        let Ok(registry) = hub.get::<dyn port::Registry>() else {
            return;
        };
        let (project_id, org) = (pushed.project, pushed.organization);
        match registry.queue_refresh(&ctx, org, &[project_id]).await {
            Ok(run_id) => {
                tracing::info!(%project_id, %org, %run_id, "studio-components-catalog: a push refreshes the component registry");
            }
            Err(error) => {
                tracing::warn!(%project_id, %org, error = %format!("{error:#}"), "studio-components-catalog: a push could not queue a registry refresh");
            }
        }
    })
}

mod org_scope; // `?organization_id=`, on the core's check
mod ownership;
pub mod port;
mod project_components; // a project's components, derived when its repositories sync
mod project_gears;
mod quality;
pub(crate) mod reference;
mod registry;
mod registry_consumers;
mod registry_curation;
mod registry_decisions;
mod registry_declare;
mod registry_extract;
mod registry_publish;
mod registry_readiness;
mod registry_suggest;
mod registry_task;
mod repo_enrich;
mod repo_facts;
mod rest;
pub(crate) mod roadmap;
mod screen_previews;
mod service;
pub(crate) mod service_gdl;
mod services;
mod sync_task;
mod taxonomy;
#[cfg(test)]
mod test_reach; // the core's reachability check, faked
mod tiers;
pub(crate) mod values;

/// The types this gear declares in the model itself: its publication
/// requests and its derived view. The catalogue's own node types are the
/// catalogue graph's to declare, from the node types the gear registers.
fn declared_types() -> Vec<studio_kit_ports::objects::TypeNeed> {
    let mut out = vec![registry_curation::request_need()];
    out.extend(project_components::VIEW.needs());
    out
}

// For the core's claims test and its declared-types snapshot.
inventory::submit! {
    studio_kit_ports::objects::DeclaredTypes {
        gear: model_types::GEAR,
        types: declared_types,
    }
}

/// The catalogue's node vocabulary: the catalogue graph's, shared with the
/// Project product kit (`catalog-graph`).
pub(crate) use catalog_graph::gts;

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};
use tracing::info;
use types_registry_sdk::{RegisterResult, TypesRegistryClient};

use service::CatalogService;

/// Default crates.io keyword to catalogue. Overridable via
/// `STUDIO_COMPONENTS_CATALOG_KEYWORD`.
const DEFAULT_KEYWORD: &str = "constructorfabric";

/// `gears.studio-components-catalog.config`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct CatalogConfig {
    /// Where each kind of this gear's data is kept (ADR-0066 §8a).
    pub storage: CatalogStorageConfig,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct CatalogStorageConfig {
    /// The platform's publication queue: `model` or `settings`.
    pub publication_requests: registry_curation::RequestStorage,
}

#[toolkit::gear(
    name = "studio-components-catalog",
    deps = [types_registry, account_management, credstore],
    capabilities = [rest]
)]
#[derive(Default)]
pub struct StudioComponentsCatalogGear {
    service: std::sync::OnceLock<Arc<CatalogService>>,
}

#[async_trait]
impl Gear for StudioComponentsCatalogGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        // Register the catalog GTS type schemas (idempotent). The graph store is
        // resolved later, in the REST phase, where every gear is initialized.
        let registry = ctx.client_hub().get::<dyn TypesRegistryClient>()?;
        let results = registry.register(gts::type_schemas()).await?;
        RegisterResult::ensure_all_ok(&results)?;
        info!("studio-components-catalog: types registered");
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioComponentsCatalogGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
        }
        let keyword = std::env::var("STUDIO_COMPONENTS_CATALOG_KEYWORD")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_KEYWORD.to_string());
        info!(keyword = %keyword, "studio-components-catalog: cataloguing crates.io keyword");

        // One catalogue per tenant, as domain objects or in the graph store
        // (ADR-0066 §8a, `storage.catalog`): the catalogue-graph port.
        let sink = studio_kit_ports::catalog_graph::store(
            ctx.client_hub(),
            "studio-components-catalog",
            studio_kit_ports::catalog_graph::StoreChoice {
                own_tenant: true,
                in_model: studio_kit_ports::records::keeps_in_model(
                    ctx,
                    "studio-components-catalog",
                    "catalog",
                ),
            },
        );
        // The one connector service, resolved when a sync needs it: without a
        // GitHub connector the catalogue is crates.io only.
        let connections = Some(service::Connections::new(ctx.client_hub()));
        let service = Arc::new(CatalogService::new(sink, keyword, connections));

        // A sync is a `catalog.sync` run on studio-tasks — durable,
        // cancellable, retried with backoff. Registered here because the
        // service it needs is built here, and refused loudly if something else
        // has claimed the task type.
        studio_kit_ports::tasks::register(Arc::new(sync_task::CatalogSyncTask::new(Arc::clone(
            &service,
        ))))?;
        // The registry walk (ADR-0041): an organization's projects, read for
        // the components they declare. Resolved through the hub when it runs.
        service.set_hub(ctx.client_hub());
        // A project's components beyond its gears, derived when one of its
        // repositories is synced and kept (the derived-view port): the
        // Components tab reads them instead of the provider.
        studio_kit_ports::derived::register(
            ctx.client_hub(),
            Arc::new(project_components::ProjectComponents::new(ctx.client_hub())),
        )?;
        let config: CatalogConfig = ctx.config_or_default()?;
        studio_kit_ports::records::note_store(
            "studio-components-catalog",
            "publication_requests",
            &studio_kit_ports::records::store_name(config.storage.publication_requests),
        );
        let _ = service
            .request_storage
            .set(config.storage.publication_requests);
        studio_kit_ports::tasks::register(Arc::new(registry_task::RegistryTask::new(
            Arc::clone(&service),
            ctx.client_hub(),
        )))?;

        // The Gearbox engine is studio-product's; the catalogue reads what it
        // says about each gear from the platform's corpus -- its gear
        // repositories (ADR-0046) -- which an organization's sync never
        // changes. Every gear's `init` has run by now, so it is published if it
        // is configured at all.
        // A contract between kits (`studio_kit_ports::gears`): none without
        // the kit that runs the engine.
        let gearbox = studio_kit_ports::gears::engine(&ctx.client_hub());
        if let Some(g) = &gearbox {
            service.set_gearbox(Arc::clone(g));
        }
        // A project's gear repository and picks, asked of the kit that keeps
        // its product when used (`studio_kit_ports::gears::ProjectGears`).
        service.set_products(ctx.client_hub());
        // A project without a gear repository is compared against its own
        // sources, which only its config names. The same client answers
        // whether a caller reaches the organization a request names.
        let mut org_access = None;
        if let Ok(am) = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
        {
            org_access = Some(org_scope::OrgAccess(ctx.client_hub()));
            service.set_account_management(am);
        }

        // What the reports gear reads the roadmap through (`port.rs`).
        ctx.client_hub()
            .register::<dyn port::RoadmapCatalog>(Arc::new(port::CatalogRoadmaps::new(
                Arc::clone(&service),
                ctx.client_hub(),
            )));
        // What the spec-mapping gear matches a specification against.
        ctx.client_hub()
            .register::<dyn port::ComponentCatalog>(Arc::new(port::CatalogComponents::new(
                Arc::clone(&service),
                gearbox.clone(),
            )));
        // The organization's registry, for spec-mapping and studio-git.
        ctx.client_hub()
            .register::<dyn port::Registry>(Arc::new(port::CatalogRegistry::new(
                Arc::clone(&service),
                ctx.client_hub(),
            )));
        // Its gear repository, as another kit writes a new gear into it (the
        // product kit's "Create a gear", `studio_kit_ports::gears`).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::gears::OrganizationGearRepository>(Arc::new(
                port::CatalogRegistry::new(Arc::clone(&service), ctx.client_hub()),
            ));

        let _ = self.service.set(service.clone());
        let router = rest::register_routes(router, openapi, service, ctx.client_hub(), gearbox);
        // The engine reads the platform's gear repositories, listed on the way
        // into a route that may run it (ADR-0046).
        let router = studio_kit_ports::gears::with_gear_roots(router, &ctx.client_hub());
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check.
        let claims = ctx
            .client_hub()
            .get::<dyn studio_kit_ports::claims::RouteClaims>()?;
        let router = claims.with_claimed_routes(router, "studio-components-catalog");
        // Without it, a request that names an organization is refused rather
        // than served from the caller's home tenant.
        Ok(studio_kit_ports::gate::gate_api(match org_access {
            Some(access) => router.layer(axum::Extension(access)),
            None => router,
        }))
    }
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (`crate::composition`, ADR-0079 §5), and
// the core lists no kit's domain (`crate::api_contract`).
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-components-catalog",
        kit: "components",
    }
}
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-components-catalog") }
