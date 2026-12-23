//! studio-dependency-map: a project's dependency map, read from the
//! project's own repositories and documents (issue #1220).
//!
//! What lets a reader understand what a project is, what it is made of --
//! its repositories, services, apps and libraries, and how they depend on
//! each other -- and how each part is built and deployed (Dockerfiles, Helm
//! charts, pipelines, compose files, environments). It reads only the
//! project's sources as the last sync left them, so it needs no components
//! catalogue and no Gears composition: it works on any project, in Studio
//! and in Glasshouse, for instance a vendor's product made of several
//! existing repositories.
//!
//! - [`scan`]: what each kind of file says (manifests, Dockerfiles, charts,
//!   values, pipelines, compose files, READMEs), pure;
//! - [`map`]: the map put together from them, pure and deterministic;
//! - `rest`: `GET /studio-dependency-map/v1/map` and `.../node`, each for one
//!   project the caller reaches;
//! - `mcp`: the same as MCP tools, `dependency_map` and `dependency_map_node`.
//!
//! The map is computed on read from the synced commits, and kept while they
//! are unchanged, so a second look costs one tree listing per repository.
//!
//! A crate of its own (issue #1158): it names the core only through
//! `studio_kit_ports` -- its kit and API domain, whether it starts, its MCP
//! tools, and a project as a kit reads it.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

pub mod map;
mod mcp;
mod rest;
pub mod scan;

#[cfg(test)]
mod local_harness;
#[cfg(test)]
mod map_tests;
#[cfg(test)]
mod scan_tests;

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::composition;
use studio_kit_ports::gate;
use studio_kit_ports::mcp as mcp_port;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};

// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    mcp_port::ToolSet {
        gear: "studio-dependency-map",
        order: 45,
        tools: mcp::tools,
    }
}

#[toolkit::gear(name = "studio-dependency-map", capabilities = [rest])]
#[derive(Default)]
pub struct DependencyMapGear {}

#[async_trait]
impl Gear for DependencyMapGear {
    async fn init(&self, _ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not
        // start, and says so (the core boot proof reads it).
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for DependencyMapGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        // Its kit is switched off in this deployment: no routes.
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let state = Arc::new(rest::State::new(ctx.client_hub()));
        // Only reads: nothing for the kit registry's claimed-route check.
        Ok(gate::gate_api(rest::register_routes(
            router, openapi, state,
        )))
    }
}

// The kit this gear belongs to, and the API domain it serves (ADR-0079 §5).
inventory::submit! {
    composition::KitGear {
        gear: "studio-dependency-map",
        kit: "dependency-map",
    }
}
inventory::submit! { composition::ApiDomain("studio-dependency-map") }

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
        assert_eq!(registered, [("studio-dependency-map", "dependency-map")]);
    }
}
