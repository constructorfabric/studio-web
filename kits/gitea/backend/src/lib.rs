//! The Gitea kit's backend (ADR-0090 §1): the installation's own Git.
//!
//! A crate of its own, `gitea-kit`, as the other kits' are: it depends on the
//! kits' ports (`studio-kit-ports`) and on external crates only, never on
//! cf-studio-backend. It brings
//!
//! - `driver`: the Gitea connector driver, its CI half included (Gitea
//!   Actions' runs, jobs, logs and artifacts), a
//!   `studio_kit_ports::git_host::GitHostDriver`;
//! - the plugin gear `gitea-connector-plugin` (`plugin/`), which registers the
//!   driver under studio-connector's plugin point through the Git-host driver
//!   port, keeping its GTS id ([`INSTANCE_ID`]), and the organizations' Git
//!   spaces behind the core's port
//!   (`studio_kit_ports::git_space::GitSpaceProvider`);
//! - `git_space`: what a Git space is on Gitea and how it is made
//!   (ADR-0087): the platform's ledger, the provisioning run, the deployment's
//!   seed of the installation Git.
//!
//! The core keeps the connection records, credstore, `url_guard`, the driver
//! contract and the Git space's routes, tools and screens: it asks the port,
//! and names no Gitea code. What the kit writes into the core's catalogue
//! (the ledger, the installation Git connection, an organization's
//! connection, the provisioning token) goes through
//! `studio_kit_ports::git_space::SpaceCatalogue`. With the kit switched off
//! in a deployment the plugin gear does not start: no Gitea driver, no Git
//! spaces.

mod driver;
mod git_space;

/// The driver, for the core's test of what each source host lets a
/// connection point at.
pub use driver::GiteaDriver;
/// The Git spaces ledger's metadata type, which only studio-connector writes.
pub use git_space::GIT_SPACES_METADATA_TYPE;

// One module per plugin gear: `#[toolkit::gear]` aliases its dependencies at
// module scope.
#[path = "plugin/mod.rs"]
mod gitea_connector_plugin;

/// The kit's slug.
pub const KIT: &str = "gitea";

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

/// The driver's plugin instance id: the one it always had (ADR-0090 §9). The
/// core looks a source host up by it (`connectors::gts::GITEA_INSTANCE_ID`,
/// held equal by a test there).
pub const INSTANCE_ID: &str =
    "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.gitea_connector.v1";

// The plugin gear starts only while the Gitea kit is on (ADR-0079 §5).
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "gitea-connector-plugin",
        kit: KIT,
    }
}

// Gitea Actions is the Gitea kit's CI: an organization may choose it while
// this kit applies to it (ADR-0090 §3).
inventory::submit! {
    studio_kit_ports::org::CiKit {
        ci: "gitea-actions",
        kit: KIT,
    }
}

/// The plain HTTPS client the driver calls Gitea with, as the core gives its
/// own drivers: a connection that cannot be opened fails after ten seconds,
/// and there is no overall timeout, because build logs stream for longer.
pub fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("constructor-studio")
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()?)
}
