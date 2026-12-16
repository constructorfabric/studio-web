//! The Gitea kit's backend (ADR-0090 §1): the installation's own Git.
//!
//! A module of the one cf-studio-backend crate, declared by `#[path]` in
//! `lib.rs` from the kit's folder (`kits/gitea/backend/gitea/`): one crate, a
//! visible boundary (`kits_layout`). It brings
//!
//! - [`driver`]: the Gitea connector driver, its CI half included (Gitea
//!   Actions' runs, jobs, logs and artifacts);
//! - the plugin gear `gitea-connector-plugin` (`plugin/`), which registers the
//!   driver under studio-connector's plugin point, keeping its GTS id
//!   (`connectors::gts::GITEA_INSTANCE_ID`), and the organizations' Git spaces
//!   behind the core's port (`studio_kit_ports::git_space::GitSpaceProvider`);
//! - [`git_space`]: what a Git space is on Gitea and how it is made
//!   (ADR-0087): the platform's ledger, the provisioning run, the deployment's
//!   seed of the installation Git.
//!
//! The core keeps the connection records, credstore, `url_guard`, the driver
//! contract and the Git space's routes, tools and screens: it asks the port,
//! and names no Gitea code. With the kit switched off in a deployment the
//! plugin gear does not start: no Gitea driver, no Git spaces.

pub(crate) mod driver;
pub(crate) mod git_space;

// One module per plugin gear: `#[toolkit::gear]` aliases its dependencies at
// module scope (see connectors/plugin.rs).
#[path = "plugin/mod.rs"]
mod gitea_connector_plugin;

/// The kit's slug.
pub(crate) const KIT: &str = "gitea";

// The plugin gear starts only while the Gitea kit is on (ADR-0079 §5).
inventory::submit! {
    crate::composition::KitGear {
        gear: "gitea-connector-plugin",
        kit: "gitea",
    }
}

// Gitea Actions is the Gitea kit's CI: an organization may choose it while
// this kit applies to it (ADR-0090 §3).
inventory::submit! {
    studio_kit_ports::org::CiKit {
        ci: "gitea-actions",
        kit: "gitea",
    }
}
