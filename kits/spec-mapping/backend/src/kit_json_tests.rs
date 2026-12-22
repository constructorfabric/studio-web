//! What the kit's `kit.json` says of the crate: the assembly strategy
//! Studio runs in its own code (ADR-0074), with no service.

#[test]
fn the_kit_ships_its_strategy_without_a_service() {
    let kit: serde_json::Value =
        serde_json::from_str(include_str!("../../kit.json")).expect("the kit.json reads");
    let strategy = &kit["assembly_strategy"];
    assert_eq!(strategy["id"], "spec_mapping");
    assert!(strategy.get("service").is_none());
}
