//! studio-spec-graph: a project's documents as a typed graph, checked by
//! deterministic rules and judged by models.
//!
//! The kit's engine (`spec-graph-engine`) does the work; this gear gives it a
//! project's repository, its graph and a model, and keeps what it answers:
//! - [`config`], `embed`: the embedding model facts are paired by;
//! - `store`: what a project's people set and decided, the runs that ask a
//!   model and what it answered, in the gear's own database;
//! - `scope`: which documents of a repository are read;
//! - `work`: the engine without a model;
//! - `runs`: the index without a model, as a background run;
//! - `jobs`, `asking`, `model_runs`: the jobs that ask a model, on a key of
//!   the person who started them;
//! - `graph`: a project's graph in graph-storage, for the engine;
//! - `rest`: the routes under `/studio-spec-graph/v1`, each for one project;
//! - `mcp`: the same as MCP tools.
//!
//! The graph lies in the project's own graph-storage tenant; decisions are
//! Application model's, and are kept here too for the rules' calibration.
//! The Spec graph kit (`kits/spec-graph/kit.json`) claims the
//! tools and the write routes, so where it is not installed they answer
//! `KIT_NOT_INSTALLED` (ADR-0071).
//!
//! A crate of its own (issues #1158, #1180): it names the core only through
//! `studio_kit_ports` -- its kit and API domain, whether it starts, its MCP
//! tools, the claimed routes' check, a project as a kit reads it, and the
//! model providers.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// Its database in each of Studio's config profiles.
inventory::submit! {
    composition::KitConfig {
        kit: "spec-graph",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
            ("stand-product", include_str!("../../config/stand-product.yaml")),
        ],
    }
}

mod asking;
pub mod config;
mod embed;
mod graph;
mod jobs;
mod mcp;
mod model_runs;
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    mcp_port::ToolSet {
        gear: "studio-spec-graph",
        order: 40,
        tools: mcp::tools,
    }
}
mod rest;
mod runs;
mod scope;
mod store;
#[cfg(all(test, feature = "test-support"))]
mod test_pg;
mod work;

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::claims::RouteClaims;
use studio_kit_ports::mcp as mcp_port;
use studio_kit_ports::{composition, gate};
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::{DatabaseCapability, RestApiCapability};
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};

use config::SpecGraphConfig;

#[toolkit::gear(name = "studio-spec-graph", capabilities = [db, rest])]
#[derive(Default)]
pub struct SpecGraphGear {
    /// `None` while its kit is switched off.
    state: OnceLock<Arc<rest::State>>,
}

#[async_trait]
impl Gear for SpecGraphGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: SpecGraphConfig = ctx.config_or_default()?;
        info!(
            embeddings = ?cfg.embedding_provider,
            "studio-spec-graph: the embedding model of the jobs that ask models"
        );
        let store = match ctx.db_required() {
            Ok(db) => Some(store::Store::new(db.db())),
            Err(e) => {
                warn!(
                    "studio-spec-graph: no database configured; its routes answer 503 (add a \
                     `database:` section with server and dbname `studio_spec_graph`): {e}"
                );
                None
            }
        };
        let state = Arc::new(rest::State {
            embedders: embed::Embedders::new(cfg),
            hub: ctx.client_hub(),
            store,
        });
        studio_kit_ports::tasks::register(Arc::new(runs::IndexTask(Arc::clone(&state))))?;
        self.state
            .set(state)
            .map_err(|_| anyhow::anyhow!("studio-spec-graph gear already initialized"))?;
        Ok(())
    }
}

impl DatabaseCapability for SpecGraphGear {
    fn migrations(&self) -> Vec<Box<dyn toolkit_db::sea_orm_migration::MigrationTrait>> {
        use toolkit_db::sea_orm_migration::MigratorTrait;
        if !composition::gear_on(Self::MODULE_NAME) {
            return Vec::new();
        }
        store::migrations::Migrator::migrations()
    }
}

#[async_trait]
impl RestApiCapability for SpecGraphGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let state = self
            .state
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-spec-graph is not initialized"))?;
        let router = rest::register_routes(router, openapi, Arc::clone(state));
        // The write routes the Spec graph kit claims answer KIT_NOT_INSTALLED
        // without it (ADR-0071 §4): studio-kits' one shared check.
        let claims = ctx.client_hub().get::<dyn RouteClaims>().map_err(|_| {
            anyhow::anyhow!(
                "studio-spec-graph: the kit registry's route claims are not on the ClientHub; \
                 the writes the Spec graph kit claims would go unchecked"
            )
        })?;
        Ok(gate::gate_api(
            claims.with_claimed_routes(router, "studio-spec-graph"),
        ))
    }
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (ADR-0079 §5), and the core lists no
// kit's domain.
inventory::submit! {
    composition::KitGear {
        gear: "studio-spec-graph",
        kit: "spec-graph",
    }
}
inventory::submit! { composition::ApiDomain("studio-spec-graph") }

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
        assert_eq!(registered, [("studio-spec-graph", "spec-graph")]);
    }
}
