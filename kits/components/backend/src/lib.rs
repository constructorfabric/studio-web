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

/// What the Components kit's own `kit.json` says of the gears (a unit test,
/// not an integration-test binary of its own linked for one check).
#[cfg(test)]
mod kit_json_tests {
    /// The catalogue writes no connection any more: connections are Studio's
    /// own (ADR-0071 step 6), so the kit's writes name no studio-connector route.
    #[test]
    fn the_catalogue_writes_no_connection() {
        let kit: serde_json::Value =
            serde_json::from_str(include_str!("../../kit.json")).expect("the kit.json reads");
        let writes = kit["permissions"]["writes"]
            .as_array()
            .expect("the kit writes through the gears");
        assert!(
            writes
                .iter()
                .filter_map(serde_json::Value::as_str)
                .all(|w| !w.contains("/studio-connector/")),
            "{writes:?}"
        );
    }
}
