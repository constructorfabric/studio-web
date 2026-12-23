//! studio-spec-mapping: from a project's specification to the gears that
//! build it.
//!
//! One place for every rule of that path (`cpt-studio-fr-spec-gear-mapping`,
//! `cpt-studio-fr-mapping-decisions`, `cpt-studio-fr-nfr-to-profile`):
//! - [`reading`]: what a specification needs, read as it is written;
//! - [`plan`]: which gears cover each need -- contract first, evidence second,
//!   gap last -- ranked by what members decided, and the deployment profile
//!   the non-functional statements point to;
//! - `rest`: the routes under `/studio-spec-mapping/v1`.
//!
//! The gear owns rules, not data. The documents gear keeps its index of what
//! each document needs, the components catalogue keeps the gears and what the
//! Gearbox engine says about them, and the artifact graph keeps the decisions;
//! each is read through the port its owner publishes. The design is
//! `docs/design/studio-spec-mapping.md`.
//!
//! The Spec mapping kit's crate (`kits/spec-mapping/`, #1201): it names the
//! core only through `studio_kit_ports` -- the catalogue port
//! (`catalogue`), the document-capability port (`spec_needs`), the reading
//! hook it fills for the documents gear (`spec_reading`), its kit and API
//! domain, whether it starts, the kits' gate and claimed routes, the
//! installation's API gate, its MCP tools, and the organization a project
//! belongs to (`org`).

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::claims::RouteClaims;
use studio_kit_ports::composition;
use studio_kit_ports::mcp as mcp_port;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};

mod local;
mod mcp;
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    mcp_port::ToolSet {
        gear: "studio-spec-mapping",
        order: 30,
        tools: mcp::tools,
    }
}

// What these tools are for, in studio-mcp's `instructions`.
inventory::submit! {
    mcp_port::Instruction {
        gear: "studio-spec-mapping",
        order: 20,
        phrase: "the requirements and capabilities its specifications state",
    }
}
#[cfg(test)]
mod kit_json_tests;
mod org_scope;
mod plan;
mod product;
mod reading;
mod rest;
#[cfg(test)]
mod test_vocabulary;

// How a document is read for what it needs: this kit's rule, which the
// documents gear runs when it indexes a document (the reading hook).
inventory::submit! {
    studio_kit_ports::spec_reading::SpecReader {
        inferred_capabilities: reading::inferred_capabilities,
        declared_requirements: reading::declared_requirements,
    }
}

#[toolkit::gear(name = "studio-spec-mapping", capabilities = [rest])]
#[derive(Default)]
pub struct SpecMappingGear;

#[async_trait]
impl Gear for SpecMappingGear {
    async fn init(&self, _ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for SpecMappingGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
        }
        let router = rest::register_routes(router, openapi, rest::Ports::new(ctx.client_hub()));
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check.
        let claims = ctx.client_hub().get::<dyn RouteClaims>().map_err(|_| {
            anyhow::anyhow!(
                "studio-spec-mapping: the kit registry's route claims are not on the ClientHub; \
                 the writes the Spec mapping kit claims would go unchecked"
            )
        })?;
        let router = claims.with_claimed_routes(router, "studio-spec-mapping");
        // The catalogue is kept per organization: a request that names one is
        // read there, as the catalogue's own routes are (`org_scope`), once
        // the core's check says the caller reaches it.
        Ok(studio_kit_ports::gate::gate_api(router.layer(
            axum::Extension(org_scope::OrgAccess(ctx.client_hub())),
        )))
    }
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (ADR-0079 §5), and the core lists no
// kit's domain.
inventory::submit! {
    composition::KitGear {
        gear: "studio-spec-mapping",
        kit: "spec-mapping",
    }
}
// Application model brings it too: its `project_capabilities` and
// `project_requirements` tools and the capabilities and requirements it
// reads are this gear's, so the gear runs wherever Application model does
// (Glasshouse, without Spec mapping). The plan and the product findings
// still answer KIT_NOT_INSTALLED there (`rest::require_spec_mapping`).
inventory::submit! {
    composition::KitGear {
        gear: "studio-spec-mapping",
        kit: "project-domain-model",
    }
}
inventory::submit! { composition::ApiDomain("studio-spec-mapping") }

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
        assert_eq!(
            registered,
            [
                ("studio-spec-mapping", "project-domain-model"),
                ("studio-spec-mapping", "spec-mapping")
            ]
        );
    }
}

/// What ADR-0071 §6 gives this kit, held to its own `kit.json`: the types
/// and tools its gears' claims name (ADR-0074 as amended: the decisions are Spec mapping's).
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
        let t = "mapping-decision";
        assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
    }
}
