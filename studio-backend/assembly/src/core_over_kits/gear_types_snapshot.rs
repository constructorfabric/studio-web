//! The types gears declare at run time (`TypeNeed`, through
//! `DomainObjects::ensure_type`), written down where the portal's type
//! generator can read them: `gear-declared-types.json`.
//!
//! An organization's model is the seed, the base kits' types and what its
//! gears declare as they start. `scripts/gen-domain-client.mjs` reads the
//! first two from their files; the third exists only in the gears' code, so
//! this test renders it, and fails when the file no longer says what the
//! gears declare. `UPDATE_GOLDEN=1` writes it instead; then run the
//! generator.
//!
//! A kit's gears are read from their registrations
//! (`studio_kit_ports::objects::DeclaredTypes`, and the catalogue's node types
//! `HeldNodeTypes`), linked here: the core's tests link no kit.

use cf_studio_backend::assembly_tests::declared::gear_declared_types;

#[test]
fn the_generator_reads_what_the_gears_declare() {
    let mut actual = serde_json::to_string_pretty(&gear_declared_types()).unwrap();
    actual.push('\n');
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../src/domain_model/gear-declared-types.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(&path, &actual).expect("write gear-declared-types.json");
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; run with UPDATE_GOLDEN=1", path.display()))
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "gear-declared-types.json is not what the gears declare; run this test with \
         UPDATE_GOLDEN=1, then `node scripts/gen-domain-client.mjs`"
    );
}
