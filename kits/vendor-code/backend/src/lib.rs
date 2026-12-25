//! studio-vendor-code: the vendor's code in a company's repository.
//!
//! Glasshouse never hosts Git and never lets a company reach the vendor's
//! Git. The vendor publishes a snapshot of its code into the installation's
//! Git (the operator's self-managed GitLab, or a GitHub organization) as the
//! company's repository, and the company works there only:
//!
//! - [`snapshot`]: the git of it -- the vendor's tree at a ref as one commit,
//!   no vendor history, `main` first and `vendor` after;
//! - `task`: the `vendor_code.snapshot` run, which makes the company's
//!   repository when it is missing and records what it published;
//! - `rest`: `POST /studio-vendor-code/v1/snapshots` (the run filed under the
//!   vendor's organization) and `GET /studio-vendor-code/v1/snapshots?tenant=`,
//!   that organization's snapshots read off its runs (Organization › Vendor
//!   snapshots, `kits/vendor-code/mfe`).
//!
//! A **project share** (ADR-0086, #1213) replaces the lone snapshot: a vendor
//! organization shares a project with a company organization, as numbered
//! versions of the parts it chose, each copied when published:
//!
//! - [`share`]: the model and its rules (states, selection, versions);
//! - `store`: the shares kept as this gear's account-management documents
//!   (`studio_kit_ports::records`), and the frozen artifact copies;
//! - `service`: each step, with its check of who asks (vendor flag and the
//!   project on the vendor's side, the company's owner on the company's);
//! - `artifacts`: the specifications and the dependency map, read as the
//!   caller through the owning kits' public reads, frozen at publication;
//! - `share_rest`: `/studio-vendor-code/v1/shares…`, `share-invitations` and
//!   `share-inbox` (the kit's Inbox source); `mcp`: a tool per route.
//!
//! Since ADR-0086 Amendment 1 a project is shared **as a whole**:
//! `GET share-plan` proposes a company repository for every repository of the
//! project, `POST project-shares` starts the share (or shares the live one
//! again) and publishes the version, and once the company accepted and a
//! version is published the company's "Work on vendor code" project is made
//! with the same repositories through `studio_kit_ports::project::ProjectCreation`.
//! Since Amendment 3 that project goes to the vendor's workspace in the
//! company (`workspace`): the one this gear marked as the vendor's, else the
//! one named `<vendor> — projects`, made on accept when the company has none.
//!
//! The company's `vendor-code` project is then made on that repository, with
//! `vendor_repository` the source and `base_ref` the snapshot's ref
//! (`docs/glasshouse/learn-demo.md`, "Vendor snapshot").
//!
//! A crate of its own (issue #1158): it names the core only through
//! `studio_kit_ports` -- its kit and API domain, whether it starts, the task
//! contract and queue, the Git connections, the caller in an organization.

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
        kit: "vendor-code",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
        ],
    }
}

mod artifacts;
mod mcp;
mod model_guard;
mod model_rules;
mod rest;
mod service;
#[cfg(test)]
mod service_tests;
mod session_origin;
pub mod share;
mod share_rest;
pub mod snapshot;
mod store;
mod task;
mod workspace;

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

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::{access, composition, gate, mcp as mcp_port, tasks};
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};

#[toolkit::gear(name = "studio-vendor-code", capabilities = [rest])]
#[derive(Default)]
pub struct VendorCodeGear {}

#[async_trait]
impl Gear for VendorCodeGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        tasks::register(Arc::new(task::SnapshotTask::new(ctx.client_hub())))?;
        // Every model request from a workspace holding a share's code is
        // checked against the share's models (#1307), in the assistant
        // kit's proxy (`studio_kit_ports::model_guard`).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::model_guard::ModelRequestGuard>(Arc::new(
                model_guard::ShareModelGuard::new(ctx.client_hub()),
            ));
        // A session opening a share's copy is told the vendor's revisions,
        // which the Glasshouse answers filter reads (#1320).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::session::SessionCodeOrigin>(Arc::new(
                session_origin::ShareSessionOrigin::new(ctx.client_hub()),
            ));
        // A company's build is told the vendor's code in its repositories and
        // the files of it that may ship (#1306, build protection).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::session::VendorCodeImports>(Arc::new(
                session_origin::ShareSessionOrigin::new(ctx.client_hub()),
            ));
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for VendorCodeGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let state = Arc::new(rest::State {
            hub: ctx.client_hub(),
        });
        let router = share_rest::register_routes(router, openapi);
        Ok(gate::gate_api(rest::register_routes(
            router, openapi, state,
        )))
    }
}

// The kit this gear belongs to, and the API domain it serves (ADR-0079 §5).
inventory::submit! {
    composition::KitGear {
        gear: "studio-vendor-code",
        kit: "vendor-code",
    }
}
inventory::submit! { composition::ApiDomain("studio-vendor-code") }

// The project shares, and the mark of a vendor's workspace in a company, are
// this gear's documents alone: the PDP refuses anybody else's write, and the
// records port answers the gear only for these.
inventory::submit! {
    access::GearHeldMetadata {
        gear: "studio-vendor-code",
        type_ids: &[
            share::SHARES_METADATA_TYPE,
            share::ARTIFACTS_METADATA_TYPE,
            workspace::ORIGIN_METADATA_TYPE,
        ],
    }
}

// The project share's tools, after the spec graph's (`tools/list` order).
inventory::submit! {
    mcp_port::ToolSet {
        gear: "studio-vendor-code",
        order: 46,
        tools: mcp::tools,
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
        assert_eq!(registered, [("studio-vendor-code", "vendor-code")]);
    }
}
