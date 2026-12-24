//! The PDP's service rules (`studio_kit_ports::access::ServiceRule`), as the
//! kits' crates linked here register them.

/// A rule names PDP resource types as strings, and those known here are
/// graph-storage's: a rename there would otherwise leave the service refused
/// everywhere without a word. A rule naming another gear's types adds
/// them here. No kit linked here registers one today.
#[cfg(feature = "graph")]
#[test]
fn a_service_rule_names_graph_storages_resource_types() {
    use graph_storage_sdk::gts::{EDGE_RESOURCE, NODE_RESOURCE, TYPE_RESOURCE};
    use studio_kit_ports::access::ServiceRule;
    let known = [NODE_RESOURCE, EDGE_RESOURCE, TYPE_RESOURCE];
    for rule in inventory::iter::<ServiceRule> {
        for t in rule.resource_types {
            assert!(
                known.contains(t),
                "{}: `{t}` is not one of graph-storage's resource types",
                rule.gear
            );
        }
    }
}
