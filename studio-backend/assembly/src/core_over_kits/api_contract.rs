//! `docs/api-contract.json` and the rules of `docs/api-conventions.md`, over
//! the routes the core and the kits' crates declare: a kit gear's API domain
//! is registered by its crate (`studio_kit_ports::composition::ApiDomain`),
//! linked here. The scanner's own tests are the core's.

use cf_studio_backend::assembly_tests::declared::{api_contract, api_rules};

/// The committed snapshot still describes the surface the code declares.
///
/// This is what makes an API change visible in a pull request: the diff of
/// `docs/api-contract.json` is the diff of the contract, and it is what a
/// frontend reviewer reads instead of the whole backend patch.
#[test]
fn the_snapshot_matches_the_committed_contract() -> anyhow::Result<()> {
    let committed = include_str!("../../../docs/api-contract.json");
    assert_eq!(
        api_contract()?,
        committed,
        concat!(
            "the API surface changed — regenerate the snapshot with ",
            "`cargo run --quiet -- api-contract > docs/api-contract.json` ",
            "and review the diff. If a path, an operation_id or a DTO moved, ",
            "both portals have to move with it (rule G3): ",
            "`node scripts/check-api-usage.mjs` says whether they did."
        )
    );
    Ok(())
}

/// Every rule in `docs/api-conventions.md`, against every operation.
///
/// See the core's `api_contract` module docs for why this is a ratchet
/// rather than a gate.
#[test]
fn the_api_contract_holds() {
    let message = api_rules();
    assert!(message.is_empty(), "{message}");
}
