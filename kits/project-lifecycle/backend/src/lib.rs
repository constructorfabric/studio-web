//! Project lifecycle's function (the built-in kit `project-lifecycle`,
//! ADR-0068 §7): a project's phase, moved only along the lifecycle the kit
//! declares.
//!
//! A kit function on the kit-runtime port (ADR-0079 §4,
//! `studio_kit_ports::runtime`): studio-kits starts it and mounts its routes
//! on its own router, held to what the kit's `kit.json` claims, and names it
//! nowhere. Its MCP tools go through the MCP port; its function also answers
//! the rollups' [`ProjectPhases`] port, registered on the ClientHub, which
//! its row contributor reads for the phase column (`rows.rs`).
//!
//! A crate of its own (issue #1201): it names the core only through
//! `studio_kit_ports` -- the kit runtime (its kit's state in a project and
//! an organization's projects, whether a caller reaches them, how a refusal
//! is answered), the MCP port and the pagination contract.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

mod mcp;
mod phase;
// Public for the kit's gear beside Studio (`kits/project-lifecycle/gear/`,
// ADR-0077 Amendment 6), which serves the same handlers under its own name.
pub mod rest;
mod rows; // its column on a project's row (ADR-0079)

pub use phase::{
    DOMAIN_EDIT_REQUIRED, Lifecycle, NO_SUCH_TRANSITION, Phase, ProjectLifecycle, SLUG, lifecycle,
};

use std::sync::Arc;

use axum::Router;
use studio_kit_ports::mcp::ToolSet;
use studio_kit_ports::project::ProjectPhases;
use studio_kit_ports::runtime::{GEAR, KitFunction, KitHost, KitRoutes, ProjectAccess, Refusal};
use toolkit::api::OpenApiRegistry;
use toolkit_canonical_errors::CanonicalError;

inventory::submit! {
    KitFunction {
        kit: SLUG,
        order: 10,
        start,
    }
}

// Its tools, right after the kit library's (`tools/list` keeps its order).
inventory::submit! {
    ToolSet {
        gear: GEAR,
        order: 141,
        tools: mcp::tools,
    }
}

fn start(host: &KitHost) -> anyhow::Result<Arc<dyn KitRoutes>> {
    let state = state(host);
    // Every project's phase, for the rows of studio-organizations' rollups.
    // A ClientHub port stays in process even where a deployment serves the
    // kit's routes from its gear (ADR-0077 Amendment 2, decision 11).
    host.hub
        .register::<dyn ProjectPhases>(Arc::clone(&state.lifecycle) as Arc<dyn ProjectPhases>);
    Ok(Arc::new(routes(
        state.lifecycle,
        state.access,
        state.refused,
    )))
}

/// What the kit's handlers read, over `host`: inside Studio the core's
/// ports, in the kit's gear beside Studio the remote ones
/// (`studio_kit_ports::remote::host`). The same function either way.
pub fn state(host: &KitHost) -> rest::State {
    rest::State {
        lifecycle: Arc::new(ProjectLifecycle::new(Arc::clone(&host.objects))),
        access: Arc::clone(&host.access),
        refused: host.refused,
    }
}

/// The routes of `project-lifecycle`, with `access` checking the caller
/// reaches the project (or the organization) and `refused` answering a
/// refusal.
pub fn routes(
    lifecycle: Arc<ProjectLifecycle>,
    access: Arc<dyn ProjectAccess>,
    refused: fn(Refusal) -> CanonicalError,
) -> impl KitRoutes {
    Routes {
        lifecycle,
        access,
        refused,
    }
}

struct Routes {
    lifecycle: Arc<ProjectLifecycle>,
    access: Arc<dyn ProjectAccess>,
    refused: fn(Refusal) -> CanonicalError,
}

impl KitRoutes for Routes {
    fn register_rest(&self, router: Router, openapi: &dyn OpenApiRegistry) -> Router {
        rest::register_routes(
            router,
            openapi,
            rest::State {
                lifecycle: Arc::clone(&self.lifecycle),
                access: Arc::clone(&self.access),
                refused: self.refused,
            },
        )
    }
}

/// What ADR-0071 §6 gives this kit, held to its own `kit.json`: the types
/// and tools its gears' claims name (Planning names its phase tools).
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
        for t in ["delivery-scope", "project-type"] {
            assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
        }
        let mcp_tools = claimed("mcp_tools");
        let t = "project_phases";
        assert!(
            mcp_tools.iter().any(|x| x == t),
            "the tool `{t}`: {mcp_tools:?}"
        );
    }
}
