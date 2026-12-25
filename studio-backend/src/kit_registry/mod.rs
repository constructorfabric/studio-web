//! Constructor Studio kit registry.
//!
//! The first vertical slice deliberately keeps kit bytes in their canonical
//! Git repositories. This gear owns catalogue metadata and project-scoped
//! desired installations; `cfs` remains the only component that materializes
//! kit files into a checkout.

mod aliases;
mod archive;
mod bundles;
mod claims;
mod contents;
mod edition; // GET /studio-kits/v1/edition: the deployment's edition and its kit set (#1222)
mod events;
mod function_gears; // a linked kit's function answered by its gear beside Studio, by the deployment's choice (ADR-0077 Amendment 6)
mod gate;
mod gdl;
mod inbox;
pub(crate) mod installed;
mod kind;
pub(crate) mod kit_gdl; // a kit's passport, `kit.gdl`: the registry's, the catalogue reads it too
mod kit_gears; // GET /studio-kits/v1/kit-gears: the kit-gears host and the kit gears it holds (§3.23 step 2)
mod manifest;
mod mcp;
mod model_port; // the domain-model kit port (studio_kit_ports::model), published on the ClientHub
mod models;
mod owners;
mod platform_sources;
pub mod port;
mod project_types;
mod requires;
// Whether each kit requires the kits whose gears it reads (ADR-0071 §5): the
// check's logic, which the core's tests run on fake kits and the assembly's
// (`assembly-tests`) on the kits it links, with their allowlist.
#[cfg(any(test, feature = "assembly-tests"))]
pub(crate) mod requires_reads;
mod rest;
pub(crate) mod runtime; // the kit-runtime port: a kit's function joins studio-kits without being named (ADR-0079)
pub(crate) mod service;
mod shelf;
mod shelf_bundles;
mod sweep;
#[cfg(test)]
pub(crate) mod testing; // an installer over memory and fake kits, for the registry's and the kit-runtime port's tests

pub(crate) use installed::KITS_INSTALLED_METADATA_TYPE;
// The order the library lists the built-in kits in, registered by the binary
// that links them (the crate root re-exports it).
pub use manifest::LibraryOrder;
// What the composition switch reads of the built-in kits.
pub(crate) use manifest::{STUDIO_VERSION, builtin_outside_studio_range};
// What an edition's file checks its kits against, and the built-in kits
// whose `kit.json` still says `editions` or `opt_in` (#1222).
#[cfg(any(test, feature = "assembly-tests"))]
pub(crate) use manifest::namesake_gears;
pub(crate) use manifest::{builtin_manifest, builtin_manifests_ref};
// The built-in kits' claims (ADR-0071 §3), for the assembly's tests
// (`assembly-tests`), which hold them to what the linked gears declare.
#[cfg(feature = "assembly-tests")]
pub use claims::{CORE_GEAR_TYPES, Claims};
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
// The kit library, and installing kits for everyone or one organization.
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-kits",
        order: 140,
        tools: mcp::tools,
    }
}

use std::sync::{Arc, OnceLock};

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::{Gear, GearCtx};

use installed::{AmInstalledStore, HubAuthority, KitInstaller};
use service::KitRegistryService;

#[toolkit::gear(
    name = "studio-kits",
    deps = [account_management],
    capabilities = [rest]
)]
#[derive(Default)]
pub struct StudioKitsGear {
    service: OnceLock<Arc<KitRegistryService>>,
    installer: OnceLock<Arc<KitInstaller>>,
    access: OnceLock<crate::org_scope::OrgAccess>,
    kit_functions: OnceLock<runtime::Started>,
    function_gears: OnceLock<function_gears::FunctionGears>,
}

#[async_trait]
impl Gear for StudioKitsGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        let account_management = ctx.client_hub().get::<dyn AccountManagementClient>()?;
        let service = KitRegistryService::new(
            crate::model_metadata::client_for(
                ctx,
                account_management.clone(),
                service::MODEL_KINDS,
            ),
            ctx.client_hub(),
        )?;
        // Which kits apply to an organization (ADR-0069 §4): plain tenant
        // metadata, written as the gear after it has checked who asks.
        let installer = Arc::new(
            KitInstaller::new(
                service.catalogue(),
                Arc::new(AmInstalledStore::new(account_management.clone())),
                Arc::new(HubAuthority::new(ctx.client_hub())),
            )
            // An organization's own kits are read through its connections
            // (ADR-0068 phase 7).
            .with_reader(shelf::reader(ctx.client_hub()))
            // A kit's model overlay goes into the organization's model through
            // the domain model's port (ADR-0067 §6).
            .with_models(Arc::new(models::HubModels(ctx.client_hub())))
            // `kit.installed` / `kit.uninstalled`, so the shell reads the kits
            // again when somebody else changes them.
            .with_events(Arc::new(events::HubEvents(ctx.client_hub())))
            // Who installed or removed which kit, where (the audit port).
            .with_audit(crate::audit::Audit::new(ctx.client_hub())),
        );
        let service = Arc::new(service.with_ide_shelf(Arc::clone(&installer)));
        // An organization's own kits' screens, read from its repository at the
        // pinned commit (ADR-0068 phases 5 and 7).
        service
            .bundles()
            .add_source(Arc::new(shelf_bundles::ShelfBundles::new(
                Arc::clone(&installer) as Arc<dyn shelf_bundles::ShelfLookup>,
            )));
        let access = crate::org_scope::OrgAccess(Arc::new(
            crate::studio_session::sdk::TenantMembership::new(account_management),
        ));
        // The kits a new project asked for, for its creation run
        // (studio-organizations, `organizations.project_create`).
        ctx.client_hub()
            .register::<dyn port::ProjectKitRequests>(Arc::new(port::KitRequests::new(
                Arc::clone(&service),
                Arc::clone(&installer),
            ))
                as Arc<dyn port::ProjectKitRequests>);
        // Whether a kit applies to an organization, for the gears that act
        // only where a kit is installed (studio-environments: Research).
        ctx.client_hub()
            .register::<dyn port::KitPresence>(Arc::new(port::InstalledKits::new(Arc::clone(
                &installer,
            ))) as Arc<dyn port::KitPresence>);
        // An organization's effective model and a kit's layer of it, for a
        // kit whose backend is a crate of its own (studio_kit_ports::model,
        // ADR-0070): published at init, beside the other kit ports.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::model::DomainModel>(Arc::new(model_port::PortModel {
                installer: Arc::clone(&installer),
                access: access.clone(),
            })
                as Arc<dyn studio_kit_ports::model::DomainModel>);
        // The claimed write routes' check, for a kit whose backend is a crate
        // of its own (studio_kit_ports::claims): published at init, so it is
        // there for every gear's REST phase.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::claims::RouteClaims>(Arc::new(gate::HubRouteClaims(
                ctx.client_hub(),
            ))
                as Arc<dyn studio_kit_ports::claims::RouteClaims>);
        // Whether a sync reads a type a kit claims, for the sync in the
        // Project Git kit's crate (#1201).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::claims::SyncClaims>(Arc::new(gate::HubSyncClaims(
                ctx.client_hub(),
            ))
                as Arc<dyn studio_kit_ports::claims::SyncClaims>);
        // Whether a kit applies where a call acts, for the same crates.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::claims::KitGate>(Arc::new(gate::HubKitGate(
                ctx.client_hub(),
            ))
                as Arc<dyn studio_kit_ports::claims::KitGate>);
        // The built-in kits' functions (ADR-0068 §9), each registered in its
        // own module through the kit-runtime port (ADR-0079): started here,
        // their routes mounted in `register_rest`. This gear names none.
        let kit_functions = runtime::start_all(&runtime::KitHost {
            runtime: Arc::new(runtime::InstallerRuntime(Arc::clone(&installer))),
            hub: ctx.client_hub(),
            access: access.clone(),
        })?;
        // The kits whose function a gear beside Studio answers, as this
        // deployment chooses (ADR-0077 Amendment 6); none unless it names any.
        let function_gears = function_gears::FunctionGears::from_env()?;
        let started: Vec<&str> = kit_functions.0.iter().map(|(kit, _)| *kit).collect();
        function_gears.check(&started, &crate::kit_gears_host::host())?;
        // The kit-rename sweep (ADR-0071 §8): every installation and every
        // organization's model moved off the retired slugs, once after start.
        crate::model_sweep::register(Arc::new(sweep::KitRenameSweep(Arc::clone(&installer))));
        // The platform shelf's kits the deployment names (#1156), added in
        // the background as the gear; a value that does not read stops it.
        platform_sources::start(Arc::clone(&installer), platform_sources::from_env()?);
        self.service
            .set(service)
            .map_err(|_| anyhow::anyhow!("studio-kits already initialized"))?;
        self.installer
            .set(installer)
            .map_err(|_| anyhow::anyhow!("studio-kits already initialized"))?;
        self.access
            .set(access)
            .map_err(|_| anyhow::anyhow!("studio-kits already initialized"))?;
        self.kit_functions
            .set(kit_functions)
            .map_err(|_| anyhow::anyhow!("studio-kits already initialized"))?;
        self.function_gears
            .set(function_gears)
            .map_err(|_| anyhow::anyhow!("studio-kits already initialized"))?;
        Ok(())
    }
}

/// The start's check for `model-guard` (#1223), beside the audit's: where
/// `edition` guarantees it, a `ModelRequestGuard` is on `hub` once every gear
/// has initialised, or the deployment does not start, saying why. The guard
/// is a kit's (the edition's file requires the kit that registers it); the
/// core names none.
pub(crate) fn model_guard_boot_check(
    hub: &toolkit::client_hub::ClientHub,
    edition: &str,
    guaranteed: bool,
) -> anyhow::Result<()> {
    if !guaranteed
        || hub
            .get::<dyn studio_kit_ports::model_guard::ModelRequestGuard>()
            .is_ok()
    {
        return Ok(());
    }
    anyhow::bail!(
        "the {edition} edition guarantees `model-guard` (`guarantees` in editions/{edition}.json, \
         #1223), and no model request guard is registered once every gear has started: the kit \
         that provides it (the edition's file lists it among its required kits) is not linked, \
         is switched off, or did not register its guard. The deployment does not start."
    )
}

#[async_trait]
impl toolkit::contracts::RestApiCapability for StudioKitsGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        // Every gear has initialised by now, the audit's recorder too where
        // it runs: under the guarantee the start needs one (ADR-0092 D2).
        crate::audit::boot_check(
            &ctx.client_hub(),
            &crate::composition::edition(),
            crate::composition::guaranteed(studio_kit_ports::audit::GUARANTEE),
        )?;
        // Under `model-guard` (#1223) the start needs a guard too: an
        // installation must not run with model requests nobody checks.
        model_guard_boot_check(
            &ctx.client_hub(),
            &crate::composition::edition(),
            crate::composition::guaranteed(studio_kit_ports::model_guard::GUARANTEE),
        )?;
        let service = self
            .service
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-kits not initialized"))?
            .clone();
        let installer = self
            .installer
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-kits not initialized"))?
            .clone();
        let access = self
            .access
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-kits not initialized"))?
            .clone();
        let kit_functions = self
            .kit_functions
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-kits not initialized"))?;
        let function_gears = self
            .function_gears
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-kits not initialized"))?;
        let mut router =
            rest::register_routes(router, openapi, service, Arc::clone(&installer), access);
        router = kit_gears::register_kit_gears_route(
            router,
            openapi,
            installer,
            ctx.client_hub(),
            function_gears.clone(),
        );
        // Each kit function's routes, held to what its kit.json claims; a kit
        // the deployment routes to its gear keeps them, forwarded there.
        for (kit, routes) in &kit_functions.0 {
            router = match function_gears.gear_of(kit) {
                None => runtime::mount(kit, routes.as_ref(), router, openapi)?,
                Some(gear) => {
                    let own = runtime::mount(kit, routes.as_ref(), Router::new(), openapi)?;
                    router.merge(function_gears::forward_to(
                        own,
                        gear,
                        function_gears.gateway_url(),
                    )?)
                }
            };
        }
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): its own routes' and the kit functions' alike.
        Ok(studio_kit_ports::gate::gate_api(gate::with_claimed_routes(
            router,
            ctx.client_hub(),
            "studio-kits",
        )))
    }
}
