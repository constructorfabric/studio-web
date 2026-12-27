//! The connector providers the kits bring (ADR-0079, wave 11): a provider
//! whose connection only a kit reads is that kit's driver, so a deployment
//! without the kit offers it nowhere. Its plugin gear stands down with the
//! kit, registers no driver, and `GET /providers` lists none.

use std::collections::BTreeSet;

use cf_studio_backend::assembly_tests::composition::{self, Composition, with};
use studio_kit_ports::composition::{KitGear, stands_down};

/// The kits' connector plugin gears, with their kit.
fn kit_plugins() -> BTreeSet<(&'static str, &'static str)> {
    inventory::iter::<KitGear>
        .into_iter()
        .filter(|g| g.gear.ends_with("-connector-plugin"))
        .map(|g| (g.gear, g.kit))
        .collect()
}

#[test]
fn a_kit_s_connector_plugin_stands_down_with_its_kit() {
    let plugins = kit_plugins();
    for expected in [
        ("kubernetes-connector-plugin", "delivery"),
        ("registry-connector-plugin", "delivery"),
        ("assembly-service-connector-plugin", "project-product"),
    ] {
        assert!(plugins.contains(&expected), "{expected:?} is not a kit's");
    }
    let every = composition::known_kits();
    for (gear, kit) in &plugins {
        let others: BTreeSet<String> = every.iter().filter(|k| k != kit).cloned().collect();
        with(Composition::Only(others), || {
            assert!(stands_down(gear), "{gear} starts with {kit} off");
        });
        with(Composition::Only(every.clone()), || {
            assert!(!stands_down(gear), "{gear} stands down with {kit} on");
        });
    }
    // STUDIO_KITS_ENABLED=none: no kit's provider anywhere.
    with(Composition::Only(BTreeSet::new()), || {
        for (gear, _) in &plugins {
            assert!(stands_down(gear), "{gear} starts with every kit off");
        }
    });
}
