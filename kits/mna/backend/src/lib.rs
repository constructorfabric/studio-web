//! M&A due diligence's function (the built-in kit `mna`, studio-web#1024,
//! `docs/design/mna-kit.md`): a deal on the project's object, its findings,
//! risks and open questions, and the evidence read from what Studio already
//! holds.
//!
//! A kit function on the kit-runtime port (ADR-0079 §4,
//! `studio_kit_ports::runtime`): studio-kits starts it and mounts its routes
//! on its own router, held to what the kit's `kit.json` claims, and names it
//! nowhere. Its MCP tools go through the MCP port.
//!
//! A crate of its own (issues #1158, #1201): it names the core only through
//! `studio_kit_ports` -- the kit runtime (its kit's state in a project,
//! whether a caller reaches it, how a refusal is answered), the MCP port, a
//! project's configuration and its sources' history.

mod deal;
mod mcp;
mod rest;

pub use deal::{
    DEAL_LEAD_REQUIRED, Deal, DealPatch, DealProjects, Evidence, EvidenceRepository, Fact,
    GearReads, HubProjects, Item, Kind, Mna, NO_RECOMMENDATION, SLUG,
};

use std::sync::Arc;

use axum::Router;
use studio_kit_ports::mcp::ToolSet;
use studio_kit_ports::runtime::{GEAR, KitFunction, KitHost, KitRoutes, ProjectAccess, Refusal};
use toolkit::api::OpenApiRegistry;
use toolkit_canonical_errors::CanonicalError;

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

inventory::submit! {
    KitFunction {
        kit: SLUG,
        order: 20,
        start,
    }
}

// Its tools, after Project lifecycle's (`tools/list` keeps its order).
inventory::submit! {
    ToolSet {
        gear: GEAR,
        order: 142,
        tools: mcp::tools,
    }
}

fn start(host: &KitHost) -> anyhow::Result<Arc<dyn KitRoutes>> {
    let mna = Arc::new(Mna::new(
        Arc::clone(&host.objects),
        Arc::new(HubProjects::new(Arc::clone(&host.hub))),
    ));
    Ok(Arc::new(routes(
        mna,
        Arc::clone(&host.access),
        host.refused,
    )))
}

/// The routes of `mna`, with `access` checking the caller reaches the
/// project and `refused` answering a refusal.
pub fn routes(
    mna: Arc<Mna>,
    access: Arc<dyn ProjectAccess>,
    refused: fn(Refusal) -> CanonicalError,
) -> impl KitRoutes {
    Routes {
        mna,
        access,
        refused,
    }
}

struct Routes {
    mna: Arc<Mna>,
    access: Arc<dyn ProjectAccess>,
    refused: fn(Refusal) -> CanonicalError,
}

impl KitRoutes for Routes {
    fn register_rest(&self, router: Router, openapi: &dyn OpenApiRegistry) -> Router {
        rest::register_routes(
            router,
            openapi,
            rest::State {
                mna: Arc::clone(&self.mna),
                access: Arc::clone(&self.access),
                refused: self.refused,
            },
        )
    }
}
