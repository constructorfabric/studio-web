//! `docs/gts-types.json`: every GTS document the binary registers, the kits'
//! gears' among them. The inventory's other checks are the core's.

use cf_studio_backend::assembly_tests::declared::gts_types;

#[test]
fn snapshot_matches_the_committed_inventory() -> anyhow::Result<()> {
    let committed = include_str!("../../../docs/gts-types.json");
    assert_eq!(
        gts_types()?,
        committed,
        "the GTS inventory changed — regenerate the snapshot with \
         `cargo run --quiet -- gts-types > docs/gts-types.json` and review \
         the diff. A changed schema under an unchanged type id is a \
         graph-storage migration, not an edit: graph-storage treats a \
         registered type's schema as immutable."
    );
    Ok(())
}
