//! The PDP's service rules (`studio_kit_ports::access::ServiceRule`), as the
//! kits' crates linked here register them.

/// A rule names PDP resource types as strings, and today every one is
/// graph-storage's (the spec-graph service's rule, from its kit's own
/// crate): a rename there would otherwise leave the service refused
/// everywhere without a word. A rule naming another gear's types adds
/// them here.
#[cfg(feature = "graph")]
#[test]
fn a_service_rule_names_graph_storages_resource_types() {
    use graph_storage_sdk::gts::{EDGE_RESOURCE, NODE_RESOURCE, TYPE_RESOURCE};
    use studio_kit_ports::access::ServiceRule;
    let known = [NODE_RESOURCE, EDGE_RESOURCE, TYPE_RESOURCE];
    let rules: Vec<&ServiceRule> = inventory::iter::<ServiceRule>.into_iter().collect();
    assert!(!rules.is_empty(), "no service rule is registered");
    for rule in rules {
        for t in rule.resource_types {
            assert!(
                known.contains(t),
                "{}: `{t}` is not one of graph-storage's resource types",
                rule.gear
            );
        }
    }
}
