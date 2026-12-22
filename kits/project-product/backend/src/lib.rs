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

pub mod product;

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
        assert_eq!(registered, [("studio-product", "project-product")]);
    }
}
