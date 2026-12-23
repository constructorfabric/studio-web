//! The Components kit's crate (`kits/components/backend/`, ADR-0079 §7,
//! #1201): studio-components-catalog, the catalogue of our gears, the
//! component registry and the platform's publication queue
//! ([`components_catalog`]).
//!
//! It names the core only through `studio_kit_ports`: a caller's or a run's
//! reach of a tenant through `reach` (the proof every repository read and
//! write takes, and the narrower word for contributing to the platform's
//! gear repositories), the repositories through `repositories::Repositories`,
//! the connections through `connectors::ConnectionCatalog`, a roadmap's host
//! through `git_host::SourceHosts`, its node store through `catalog_graph`,
//! a kit's passport and the gears' claims through `kit_registry`. Its node
//! vocabulary is the catalogue graph's, a crate the kits share
//! (`kits/shared/catalog-graph`). It names
//! no other kit's crate (Amendment 4): what it reads of another kit -- the
//! product's gear writes and engine, the documents' capability vocabulary --
//! comes through the ports' contracts, and an absent provider is no data.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

pub mod components_catalog;

mod gdl_literal; // the passports' declarative subset, read without evaluating it
mod idempotency; // the `Idempotency-Key` header, read and documented once
mod plural; // "1 gear", "2 gears"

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
        assert_eq!(registered, [("studio-components-catalog", "components")]);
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
        let t = "gear";
        assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
    }
}
