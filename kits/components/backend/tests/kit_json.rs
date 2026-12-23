//! What the Components kit's own `kit.json` says of the gears.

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
