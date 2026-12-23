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
//! - `runner_api`: the `studio-gitea` gear with the organization runner
//!   routes and MCP tools (ADR-0090 §8), backed by the plugin above.
//! - `git_space`: what a Git space is on Gitea and how it is made
//!   (ADR-0087): the platform's ledger, the provisioning run, the deployment's
//!   seed of the installation Git.
//!
//! The core keeps the connection records, credstore, `url_guard`, the driver
//! contract and the host-neutral Git space routes, tools and screens. It asks the port,
//! and names no Gitea code. What the kit writes into the core's catalogue
//! (the ledger, the installation Git connection, an organization's
//! connection, the provisioning token) goes through
//! `studio_kit_ports::git_space::SpaceCatalogue`. With the kit switched off
//! in a deployment the plugin gear does not start: no Gitea driver, no Git
//! spaces.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// Its gears' sections in the deployment profiles Studio ships, which name no
// kit (`kits/<slug>/config/<profile>.yaml`), laid under the profile when the
// backend loads it (`studio_kit_ports::composition::KitConfig`).
inventory::submit! {
    studio_kit_ports::composition::KitConfig {
        kit: "gitea",
        profiles: &[
            ("oidc", include_str!("../../config/oidc.yaml")),
        ],
    }
}

mod driver;
mod git_space;
mod runner_api;
mod runner_mcp;
mod runner_rest;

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

/// The driver's plugin instance id: the one it always had (ADR-0090 §9).
pub const INSTANCE_ID: &str =
    "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.gitea_connector.v1";

// studio-connector looks for the driver under its id, and the core's
// repository reads take it as a source host's: the kit's word, so the core
// names no kit (ADR-0079).
inventory::submit! {
    studio_kit_ports::connectors::DriverSlot {
        instance_id: INSTANCE_ID,
        source_host: true,
    }
}

// The plugin gear starts only while the Gitea kit is on (ADR-0079 §5).
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "gitea-connector-plugin",
        kit: KIT,
    }
}

/// Gitea Actions, the Gitea kit's CI, as an organization's `ci` setting
/// spells it: an organization may choose it while this kit applies to it
/// (ADR-0090 §3).
pub const CI: &str = "gitea-actions";

// Registered for the core, which names only its own CI.
inventory::submit! {
    studio_kit_ports::org::CiKit {
        ci: CI,
        kit: KIT,
        // A project builds in its repository's own CI.
        build_on: "ci",
        label: "Gitea Actions",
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

#[cfg(test)]
mod registration_tests {
    /// studio-connector looks for the driver, and the core's repository
    /// reads take it as a source host's, only because the kit's slot says
    /// so.
    #[test]
    fn the_driver_s_slot_is_a_source_host_s() {
        let hosts = studio_kit_ports::connectors::source_host_slots();
        assert!(hosts.contains(&super::INSTANCE_ID), "{hosts:?}");
        assert!(studio_kit_ports::connectors::slots().contains(&super::INSTANCE_ID));
    }

    /// Gitea Actions is offered, as the kit says: it needs this kit, and a
    /// project then builds in its repository's CI.
    #[test]
    fn gitea_actions_is_the_kit_s_ci() {
        let ci = studio_kit_ports::org::ci_kits()
            .into_iter()
            .find(|c| c.ci == super::CI)
            .expect("registered");
        assert_eq!(ci.kit, super::KIT);
        assert_eq!(ci.build_on, "ci");
        assert_eq!(ci.label, "Gitea Actions");
        assert_eq!(studio_kit_ports::org::ci_kit(super::CI), Some(super::KIT));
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
        assert_eq!(
            registered,
            [
                ("gitea-connector-plugin", super::KIT),
                ("studio-gitea", super::KIT)
            ]
        );
    }
}
