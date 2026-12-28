//! The Project product kit's crate (`kits/project-product/backend/`, ADR-0079
//! §7, #1201): studio-product, a project's product, its gear repository and
//! the Gearbox engine that checks it ([`product`]).
//!
//! It names the core only through `studio_kit_ports`: a caller's or a run's
//! reach of a project's organization through `reach` (the proof every
//! repository read and write takes), the project's repositories through
//! `repositories::Repositories`, the organization's connections through
//! `connectors::ConnectionCatalog`, its creation steps, status part and
//! description texts through `creation`, `status` and `spec_texts`.
//! It names no other kit's crate (Amendment 4): what it reads of another
//! kit -- the project's server checkouts, the artifact graph -- comes through
//! the ports' contracts, and an absent provider is "no data".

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
        kit: "project-product",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
            ("stand-product", include_str!("../../config/stand-product.yaml")),
        ],
    }
}

pub mod product;

/// An assembly strategy's service connection's driver, contributed through
/// studio-connector's connector-driver port (ADR-0074 amendment, ADR-0079).
pub(crate) mod assembly_service_driver;
// One module per plugin gear: `#[toolkit::gear]` aliases its dependencies at
// module scope, so two gears in one module collide.
#[path = "plugins/assembly_service/mod.rs"]
mod assembly_service_connector_plugin;

// The kit this plugin gear belongs to: switched off, it registers no driver
// and the connection is offered nowhere (ADR-0079 §5).
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "assembly-service-connector-plugin",
        kit: "project-product",
    }
}

mod org_scope; // `?organization_id=`, resolved on the core's proof
mod plural; // "1 gear", "2 gears"
#[cfg(test)]
mod test_env; // one lock for the process environment
#[cfg(all(test, feature = "test-support"))]
mod test_pg; // a throwaway PostgreSQL for the records tests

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
                ("assembly-service-connector-plugin", "project-product"),
                ("studio-product", "project-product")
            ]
        );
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
        let t = "project-product";
        assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
    }
}
