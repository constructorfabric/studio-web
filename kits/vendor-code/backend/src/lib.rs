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
//! The company's `vendor-code` project is then made on that repository, with
//! `vendor_repository` the source and `base_ref` the snapshot's ref
//! (`docs/glasshouse/learn-demo.md`, "Vendor snapshot").
//!
//! A crate of its own (issue #1158): it names the core only through
//! `studio_kit_ports` -- its kit and API domain, whether it starts, the task
//! contract and queue, the Git connections, the caller in an organization.

mod rest;
pub mod snapshot;
mod task;

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::{composition, tasks};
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
            return Ok(router);
        }
        let state = Arc::new(rest::State {
            hub: ctx.client_hub(),
        });
        Ok(rest::register_routes(router, openapi, state))
    }
}

// The kit this gear belongs to, and the API domain it serves (ADR-0079 §5).
inventory::submit! {
    composition::KitGear {
        gear: "studio-vendor-code",
        kit: "vendor-code",
    }
}
// It starts with Vendor product too: that kit's "Shared with" tab lists and
// publishes the snapshots, and a vendor's installation may run it without
// the company side's kit (which requires delivery).
inventory::submit! {
    composition::KitGear {
        gear: "studio-vendor-code",
        kit: "vendor-product",
    }
}
inventory::submit! { composition::ApiDomain("studio-vendor-code") }
