//! The kit registry's checks of what the kits' crates register, over the
//! kits this binary links: the core's tests run them on fake kits.

use std::collections::BTreeSet;

use cf_studio_backend::assembly_tests::declared::CORE_API_DOMAINS;
use studio_kit_ports::composition::{KitGear, linked_kits};

/// The linked kits' `kit.json`, read.
fn linked() -> Vec<serde_json::Value> {
    linked_kits()
        .map(|json| serde_json::from_str(json).expect("a kit.json"))
        .collect()
}

/// Every source of Studio's own a gear of this build registers is declared,
/// as a `studio` source, by the built-in kit that turns it on (ADR-0070 §7).
#[test]
fn every_registered_studio_source_is_a_built_in_kit_s() {
    let declared: BTreeSet<String> = linked()
        .iter()
        .flat_map(|kit| kit["inbox"].as_array().cloned().unwrap_or_default())
        .filter(|source| source["kind"] == "studio")
        .filter_map(|source| source["id"].as_str().map(str::to_owned))
        .collect();
    let registered: Vec<_> = studio_kit_ports::inbox::sources().collect();
    assert!(
        !registered.is_empty(),
        "no linked gear registers an Inbox source"
    );
    for source in registered {
        assert!(
            declared.contains(source.id),
            "{} (registered by {}) is no built-in kit's `studio` source",
            source.id,
            source.gear
        );
    }
}

/// Each kit gear is a built-in kit's, and none is a domain of the core's.
#[test]
fn every_kit_gear_is_a_built_in_kit_s_and_none_is_the_core_s() {
    let kits: BTreeSet<String> = linked()
        .iter()
        .filter_map(|kit| kit["slug"].as_str().map(str::to_owned))
        .collect();
    let gears: Vec<&KitGear> = inventory::iter::<KitGear>.into_iter().collect();
    assert!(!gears.is_empty(), "no linked kit registers a gear");
    for g in gears {
        assert!(
            kits.contains(g.kit),
            "`{}`'s kit `{}` is no built-in kit",
            g.gear,
            g.kit
        );
        assert!(
            !CORE_API_DOMAINS.contains(&g.gear),
            "`{}` is both the core's and `{}`'s",
            g.gear,
            g.kit
        );
    }
}
