//! studio-usage — what Studio's model calls and IDE sessions use, and what it
//! costs an organization (issue #781).
//!
//! **Recording** is not this gear's code path: studio-llm-proxy records every
//! model call and studio-session every running session through the metering
//! port (`studio_kit_ports::metering`), and this gear's recorder ([`sdk`],
//! registered at init) puts them into the platform's `usage-collector` gear,
//! whose storage is `plugins/postgres-usage-collector-plugin`. This module
//! holds the shape of a use ([`port`]) and the usage types it becomes
//! ([`types`]).
//!
//! **Costs** are this gear's: an organization's price list (one
//! account-management metadata row on the organization, [`PRICES_METADATA_TYPE`])
//! and a report of its usage over a period, priced with that list and grouped
//! (`rest.rs`, `service.rs`). Records stay quantities; money is derived when
//! the report is read. Its monthly budgets ([`BUDGETS_METADATA_TYPE`]) warn
//! when this month's spend, or its forecast, nears or passes them, and stop
//! nothing.
//!
//! No database of its own: the records are the collector's and the price list
//! is bounded.
//!
//! The Costs kit's crate (`kits/org-costs/backend`, issue #1201): it names the
//! core only through `studio_kit_ports` -- its kit and API domain, whether it
//! starts, the metering, Overview and records ports, an organization's
//! projects and who may administer it, the claimed-route check.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// The tenant types its gears read, seeded in types-registry by the deployment
// profiles Studio ships, which name no kit (`kits/<slug>/config/<profile>.yaml`,
// `types:`), added after the profile's own types when the backend loads it
// (`studio_kit_ports::composition::KitConfig`).
inventory::submit! {
    studio_kit_ports::composition::KitConfig {
        kit: "org-costs",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
        ],
    }
}

mod budgets;
mod costs;
mod metering; // its meter behind the cost metering port (ADR-0079)
mod org_scope;
mod prices;
mod rest;
mod service;

mod reader;

/// The Spend block of an organization's Overview (ADR-0079 §4).
pub mod overview_block;

pub mod port;
pub mod sdk;
pub mod types;

/// An organization's priced usage, for the organization's overview.
pub use reader::{Fact, FactKind, GroupBy, OrganizationUsage, PricedUsage};

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::{access, claims, composition, gate, records};
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};

/// An organization's price list.
pub const PRICES_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.usage.prices.v1~";

/// An organization's monthly budgets: warnings, never limits.
pub const BUDGETS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.usage.budgets.v1~";

// Only this gear writes the price list and the budgets; the PDP refuses a
// caller's own write of either (ADR-0079 §4 access rules).
inventory::submit! {
    access::GearHeldMetadata {
        gear: "studio-usage",
        type_ids: &[PRICES_METADATA_TYPE, BUDGETS_METADATA_TYPE],
    }
}

/// The documents this gear keeps as domain objects, each record of their
/// lists an object (ADR-0066 §8a, `storage.metadata`).
pub static MODEL_KINDS: &[records::MetadataKind] = {
    use records::{MetadataKind as Kind, MetadataPart as Part};
    &[
        Kind {
            type_id: PRICES_METADATA_TYPE,
            gear: "studio-usage",
            parts: &[Part {
                field: "models",
                entity: "model-price",
                name: "Model Price",
                description: "What an organization pays per million tokens of one provider's model.",
                key: &["provider", "model"],
            }],
        },
        Kind {
            type_id: BUDGETS_METADATA_TYPE,
            gear: "studio-usage",
            parts: &[Part {
                field: "items",
                entity: "budget",
                name: "Budget",
                description: "A monthly spending limit for an organization or one of its workspaces or projects.",
                key: &["tenant_id"],
            }],
        },
    ]
};

// The core's model declares their records' types (`budget`, `model-price`).
inventory::submit! {
    records::ModelKinds {
        gear: "studio-usage",
        kinds: MODEL_KINDS,
    }
}

#[toolkit::gear(
    name = "studio-usage",
    deps = [account_management],
    capabilities = [rest]
)]
#[derive(Default)]
pub struct StudioUsageGear;

#[async_trait]
impl Gear for StudioUsageGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        // Where every metering gear's records go (the metering port).
        ctx.client_hub()
            .register::<dyn sdk::UsageRecorder>(sdk::recorder(ctx.client_hub()));
        // An organization's priced usage, for the organization's overview.
        if let Ok(am) = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
        {
            ctx.client_hub()
                .register::<dyn reader::OrganizationUsage>(Arc::new(reader::UsageReader::new(
                    records::client_for(ctx, am, MODEL_KINDS),
                    ctx.client_hub(),
                )));
        }
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioUsageGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let am = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()?;
        let access = org_scope::OrgAccess(ctx.client_hub());
        let service = Arc::new(service::UsageService::new(
            records::client_for(ctx, am, MODEL_KINDS),
            ctx.client_hub(),
        ));
        let router = rest::register_routes(router, openapi, service);
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check.
        let claims = ctx.client_hub().get::<dyn claims::RouteClaims>()?;
        let router = claims.with_claimed_routes(router, "studio-usage");
        // `?organization_id=` resolves through it.
        Ok(gate::gate_api(router.layer(axum::Extension(access))))
    }
}

// The kit this gear belongs to, and the API domain it serves (ADR-0079 §5).
inventory::submit! {
    composition::KitGear {
        gear: "studio-usage",
        kit: "org-costs",
    }
}
inventory::submit! { composition::ApiDomain("studio-usage") }

#[cfg(test)]
mod held_tests {
    /// The price list and the budgets are written by this gear alone: the
    /// PDP refuses a member's own write of either through the generic
    /// metadata route. What the PDP decides is the core's test over every
    /// registration.
    #[test]
    fn prices_and_budgets_are_written_by_this_gear_alone() {
        let held: Vec<&str> = inventory::iter::<super::access::GearHeldMetadata>
            .into_iter()
            .flat_map(|h| h.type_ids.iter().copied())
            .collect();
        for type_id in [super::PRICES_METADATA_TYPE, super::BUDGETS_METADATA_TYPE] {
            assert!(held.contains(&type_id), "{type_id} is not gear-held");
        }
    }
}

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
        assert_eq!(registered, [("studio-usage", "org-costs")]);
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
        for t in ["budget", "model-price"] {
            assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
        }
    }
}
