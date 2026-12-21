//! studio-product — what a project builds out of gears, and the engine that
//! checks it.
//!
//! A project's product is the gears picked for it, the deployment profile, and
//! what the Gearbox engine said when it resolved them. This gear keeps that
//! record and the repository it is written to, composes `product.gdl` and
//! asks the engine about it, writes a new gear's skeleton into the project's
//! repository, and relays the gear corpus to IDEs that cannot clone it
//! themselves.
//!
//! It was part of `studio-components-catalog` until it became a gear of its
//! own: the catalogue says what gears exist, the product says what a project
//! makes of them. The catalogue still reads the engine (what each gear's
//! `gear.gdl` says) and a project's gear repository, both through
//! [`port`].

mod assembly;
mod creation_steps; // its part of a project's creation (ADR-0079)
mod description_edit;
mod descriptions;
mod explanations;
mod frontx;
mod gear_match;
mod gear_roots;
mod gearbox;
mod git_relay; // the gear corpus's Git smart-HTTP relay (ADR-0027)
mod infra_gdl;
mod kind;
mod mcp;
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-product",
        order: 100,
        tools: mcp::tools,
    }
}

// What this gear registers, contributed to the offline GTS inventory
// (`studio_kit_ports::gts_inventory`, ADR-0079 §4). Its node types live in the
// catalogue graph, which the catalogue's store registers with graph-storage
// whole; the types-registry entries are the product's own.
inventory::submit! {
    studio_kit_ports::gts_inventory::GtsSchemas {
        gear: "studio-product",
        schemas: inventory_entries,
    }
}

// The catalogue graph's node types this gear writes, and the catalogue
// does not.
inventory::submit! {
    studio_kit_ports::catalog_graph::HeldNodeTypes {
        gear: "studio-product",
        type_ids: &studio_kit_ports::catalog_graph::gts::PRODUCT_NODE_TYPES,
        entities: &[
            (
                studio_kit_ports::catalog_graph::gts::PROJECT_GEAR_REPO_TYPE,
                "project-gear-repository",
                "Project Gear Repository",
                "Where a project's gears live and new ones are written.",
            ),
            (
                studio_kit_ports::catalog_graph::gts::PROJECT_PRODUCT_TYPE,
                "project-product",
                "Project Product",
                "The product a project composes out of gears, and what the engine said of it.",
            ),
        ],
    }
}

/// This gear's documents as the inventory records them.
fn inventory_entries() -> Vec<serde_json::Value> {
    use studio_kit_ports::gts_inventory::{BOOT_FAILS, TYPES_REGISTRY, entry};
    studio_kit_ports::catalog_graph::gts::product_type_schemas()
        .into_iter()
        .map(|s| entry(TYPES_REGISTRY, "studio-product", BOOT_FAILS, s))
        .collect()
}

/// Every type this gear declares in the model, for the kits' claims test:
/// the catalogue's (it holds the product's two) and its gear explanations.
#[cfg(test)]
pub(crate) fn declared_types() -> Vec<crate::domain_model::port::TypeNeed> {
    // The explanations' kinds are the records port's (`records::ModelKinds`),
    // which the model reads with every kit's.
    crate::catalog_graph::needs_of("studio-product")
}
mod migrations;
mod new_gear;
pub mod port;
mod project_roots;
mod rest;
mod save_guard;
mod scaffold;
mod service;
mod skeleton;
pub mod sources_lock;
mod status_part; // its part of a project's status (ADR-0079)

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::{DatabaseCapability, RestApiCapability};
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};
use types_registry_sdk::{RegisterResult, TypesRegistryClient};

use service::ProductService;

/// The metadata row an organization's plain explanations of gears are kept
/// in. Only this gear writes it (`studio_authz_plugin::GEAR_HELD_METADATA`);
/// the inventory reads it through `studio_kit_ports::gts_inventory::ProfileDeclaredType`.
#[cfg(test)]
pub use explanations::EXPLANATIONS_METADATA_TYPE;

#[toolkit::gear(
    name = "studio-product",
    deps = [types_registry, account_management],
    capabilities = [db, rest]
)]
#[derive(Default)]
pub struct StudioProductGear {
    /// A product's description by revision (ADR-0053 §1); `None` when no
    /// database is configured, and the description routes answer 503.
    descriptions: OnceLock<Option<Arc<descriptions::DescriptionStore>>>,
    /// Which gears the gears-matcher service reads in a project's
    /// specifications (`gear_match`); its routes answer 503 without the
    /// service or the database.
    matches: OnceLock<Arc<gear_match::GearMatches>>,
    /// How a project's product is assembled (ADR-0072); `None` without a
    /// database, and every product follows Studio's default.
    strategies: OnceLock<Option<Arc<assembly::StrategyStore>>>,
}

impl DatabaseCapability for StudioProductGear {
    fn migrations(&self) -> Vec<Box<dyn toolkit_db::sea_orm_migration::MigrationTrait>> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Vec::new();
        }
        use toolkit_db::sea_orm_migration::MigratorTrait;
        migrations::Migrator::migrations()
    }
}

#[async_trait]
impl Gear for StudioProductGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        // The descriptions stand down without a database, rather than the
        // whole gear: previews, writes and the corpus need none.
        let mut match_store = None;
        let mut strategies = None;
        let store = match ctx.db_required() {
            Ok(db) => {
                match_store = Some(Arc::new(gear_match::store::MatchStore::new(db.db())));
                strategies = Some(Arc::new(assembly::StrategyStore::new(db.db())));
                Some(Arc::new(descriptions::DescriptionStore::new(db.db())))
            }
            Err(e) => {
                warn!(
                    "studio-product: no database configured — product descriptions are not \
                     kept by revision (their routes answer 503) until a `database:` section \
                     is added: {e}"
                );
                None
            }
        };
        let _ = self.descriptions.set(store);
        let _ = self.strategies.set(strategies);

        // The gears-matcher service: optional, and said so when it is off.
        let config: gear_match::config::ProductConfig = ctx.config_or_default()?;
        let matcher = Arc::new(gear_match::client::HttpMatcher::from_config(
            &config.gears_matcher,
        ));
        match gear_match::client::Matcher::missing(matcher.as_ref()) {
            Some(why) => info!("studio-product: gear matches are off -- {why}"),
            None => info!(
                url = %config.gears_matcher.resolve_base_url(),
                "studio-product: gear matches through the gears-matcher service"
            ),
        }
        let matches = Arc::new(gear_match::GearMatches::new(
            config.gears_matcher,
            matcher,
            match_store,
            ctx.client_hub(),
        ));
        studio_kit_ports::tasks::register(Arc::new(gear_match::task::GearMatchTask::new(
            Arc::clone(&matches),
        )))?;
        // A check of the product, queued rather than waited for over HTTP.
        studio_kit_ports::tasks::register(Arc::new(rest::check_task::ProductCheckTask))?;
        let _ = self.matches.set(matches);
        // The explanations' client, kept where the gear's `storage.metadata`
        // setting says (the records port, `records::client_for`, which notes
        // the store and moves a tenant's documents at start).
        if let Ok(am) = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
        {
            let _ = explanations::CLIENT.set(studio_kit_ports::records::client_for(
                ctx,
                am,
                explanations::MODEL_KINDS,
            ));
        }
        let registry = ctx.client_hub().get::<dyn TypesRegistryClient>()?;
        let results = registry
            .register(studio_kit_ports::catalog_graph::gts::product_type_schemas())
            .await?;
        RegisterResult::ensure_all_ok(&results)?;

        // Published at init, so every gear finds it by the REST phase.
        if let Some(cfg) = gearbox::GearboxConfig::from_env() {
            info!(
                workdir = %cfg.workdir.display(),
                corpus = %cfg.corpus_url,
                corpus_ref = %cfg.corpus_ref,
                "studio-product: product previews through the Gearbox engine; the platform's gear repositories replace this corpus once connected"
            );
            let engine = Arc::new(gearbox::Gearbox::new(cfg));
            ctx.client_hub()
                .register::<gearbox::Gearbox>(Arc::clone(&engine));
            // The same engine, as another kit reads it (the catalogue's,
            // `studio_kit_ports::gears`).
            ctx.client_hub()
                .register::<dyn studio_kit_ports::gears::GearEngine>(Arc::new(port::Engine::new(
                    Arc::clone(&engine),
                    ctx.client_hub(),
                ))
                    as Arc<dyn studio_kit_ports::gears::GearEngine>);
            // Read the platform's gear repositories, check them out and run the
            // engine once at start -- in the background, so readiness does not
            // wait -- and the first preview or components reference does not
            // pay for a clone.
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let connectors = crate::connectors::sdk::Connectors::new(ctx.client_hub());
                rt.spawn(async move {
                    gear_roots::warm_up(&engine, &connectors).await;
                });
            }
        }
        info!("studio-product: types registered");
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioProductGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
        }
        // A project's gear repository and product, as domain objects or in
        // the graph store (ADR-0066 §8a, `storage.catalog`): the
        // catalogue-graph port.
        let sink = studio_kit_ports::catalog_graph::store(
            ctx.client_hub(),
            "studio-product",
            studio_kit_ports::catalog_graph::StoreChoice {
                own_tenant: false,
                in_model: studio_kit_ports::records::keeps_in_model(
                    ctx,
                    "studio-product",
                    "catalog",
                ),
            },
        );
        let connectors = crate::connectors::sdk::Connectors::new(ctx.client_hub());
        let service = Arc::new(ProductService::new(sink, connectors));
        // A project's repository is read from the server's checkout, which
        // studio-artifact-ingest keeps: resolved per read, since that gear
        // may publish it after this one starts.
        service.set_hub(ctx.client_hub());
        if let Some(store) = self.descriptions.get().cloned().flatten() {
            service.set_descriptions(store);
        }

        // A project without a gear repository writes into its own sources,
        // which only its config names. The same client answers whether a
        // caller reaches the organization a request names.
        let mut org_access = None;
        if let Ok(am) = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
        {
            org_access = Some(crate::org_scope::OrgAccess(Arc::new(
                crate::studio_session::sdk::TenantMembership::new(Arc::clone(&am)),
            )));
            service.set_account_management(am);
        }

        ctx.client_hub().register::<dyn port::ProjectProducts>(
            Arc::clone(&service) as Arc<dyn port::ProjectProducts>
        );
        // The same, as a kit's crate reads it (the delivery kit's, #1201).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::product::ProductDescriptions>(Arc::new(
                port::Descriptions(Arc::clone(&service) as Arc<dyn port::ProjectProducts>),
            )
                as Arc<dyn studio_kit_ports::product::ProductDescriptions>);
        // Writing into a project's repository the way it takes changes, for
        // the documents gear's domain model (docs/project-domain-model.md).
        ctx.client_hub()
            .register::<dyn port::ProjectFiles>(
                Arc::new(port::Files::new(Arc::clone(&service))) as Arc<dyn port::ProjectFiles>
            );
        // A project's gears and the gears written for it, as another kit asks
        // (the catalogue's registry: Declare it, ADR-0041 P3; Publish, a gear
        // given to the platform's gear repository, ADR-0042 §4; "Create a
        // gear" into the organization's gear repository, ADR-0042 §2).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::gears::ProjectGears>(
                Arc::clone(&service) as Arc<dyn studio_kit_ports::gears::ProjectGears>
            );
        ctx.client_hub()
            .register::<dyn port::GearWrites>(Arc::new(port::Writes::new(
                Arc::clone(&service),
                ctx.client_hub(),
            )) as Arc<dyn port::GearWrites>);

        // A project's repository, made or attached by its creation run
        // (studio-organizations, `organizations.project_create`).
        ctx.client_hub()
            .register::<dyn port::ProjectRepositories>(Arc::new(port::Repositories::new(
                Arc::clone(&service),
            ))
                as Arc<dyn port::ProjectRepositories>);

        // The last step of a project's spec pipeline: a gear match of its
        // specifications (studio-documents, `documents::pipeline`).
        if let Some(matches) = self.matches.get() {
            ctx.client_hub()
                .register::<dyn port::ProductProposals>(Arc::new(port::Proposals::new(
                    Arc::clone(&service),
                    Arc::clone(matches),
                ))
                    as Arc<dyn port::ProductProposals>);
        }

        let gearbox = port::engine(&ctx.client_hub());
        let router = rest::register_routes(router, openapi, service, ctx.client_hub(), gearbox);
        let router = match self.matches.get() {
            Some(m) => router.layer(axum::Extension(Arc::clone(m))),
            None => router,
        };
        let router = match self.strategies.get().cloned().flatten() {
            Some(s) => router.layer(axum::Extension(s)),
            None => router,
        };
        // The platform's gear repositories, read on the way in (ADR-0046).
        let router = port::with_gear_roots(router, &ctx.client_hub());
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check, through the claims
        // port (`studio_kit_ports::claims`), without which a gear whose kit
        // claims write routes does not start.
        let claims = ctx
            .client_hub()
            .get::<dyn studio_kit_ports::claims::RouteClaims>()?;
        let router = claims.with_claimed_routes(router, "studio-product");
        // Without it, a request that names an organization is refused rather
        // than served from the caller's home tenant.
        Ok(studio_kit_ports::gate::gate_api(match org_access {
            Some(access) => router.layer(axum::Extension(access)),
            None => router,
        }))
    }
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (the core's `composition`, ADR-0079 §5), and
// the core lists no kit's domain (the core's `api_contract`).
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-product",
        kit: "project-product",
    }
}
// Vendor code does not bring it (#1199): an own build reads the project's
// repository through the core's `project_sources::ProjectRepository`, so a
// deployment without Project product (Glasshouse) builds a vendor-code
// project with this gear off.
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-product") }
