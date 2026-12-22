//! The access-rules port (ADR-0079 §4): a gear vouches for a service identity
//! of its own, and the PDP reads the registrations instead of naming the gear.
//!
//! A service beside Studio that works in projects' tenants on nobody's behalf
//! (the spec-graph service indexing a project's documents) signs in with a
//! client-credentials token of its own. Its token's tenant is the platform
//! root, whose subtree is every tenant, so without a rule of its own it would
//! reach every project of every organization. A [`ServiceRule`] narrows that
//! subject to:
//! - the resource types the rule lists, and nothing else of the platform;
//! - a target tenant the request names (`?tenant=`), never its own home;
//! - a target where the rule's kit applies (base ∪ organization ∪ project).
//!
//! The gear registers the rule in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::access::ServiceRule {
//!         gear: "studio-spec-graph",
//!         subject: config::service_subject,
//!         resource_types: &[...],
//!         kit: "spec-graph",
//!     }
//! }
//! ```

use authz_resolver_sdk::EvaluationRequest;
use uuid::Uuid;

///// One service identity a gear vouches for. Defined in
/// `studio_kit_ports::access`, so a kit's own crate submits the same type
/// this module collects.
pub use studio_kit_ports::access::ServiceRule;
// The rule whose subject made this request, if any.
pub(super) fn rule_for(request: &EvaluationRequest) -> Option<&'static ServiceRule> {
    // A person is never a service rule's subject, whatever id they carry.
    if request.subject.subject_type.as_deref() == Some("user") {
        return None;
    }
    inventory::iter::<ServiceRule>
        .into_iter()
        .filter(|rule| {
            crate::composition::contributes(rule.gear) && crate::composition::kit_on(rule.kit)
        })
        .find(|rule| (rule.subject)() == Some(request.subject.id))
}

/// What a rule answers before the kit is read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RuleDecision {
    /// Not a resource the rule lists, or no target tenant named.
    Deny,
    /// Allowed in `target` alone, if the rule's kit applies there.
    IfKit { target: Uuid },
}

/// `target` is the tenant the request names when it is not the subject's
/// home ([`super::foreign_target`]).
pub(super) fn decide(
    rule: &ServiceRule,
    request: &EvaluationRequest,
    target: Option<Uuid>,
) -> RuleDecision {
    if !rule
        .resource_types
        .contains(&request.resource.resource_type.as_str())
    {
        return RuleDecision::Deny;
    }
    match target {
        Some(target) => RuleDecision::IfKit { target },
        None => RuleDecision::Deny,
    }
}

/// Metadata documents a gear writes alone (ADR-0079 §4, access rules).
///
/// The gear checks who may change them and then writes as the service; the
/// generic metadata route would answer a member's write with the tenant
/// clamp, so the PDP refuses every caller's own write of a type listed here,
/// and lets reads through as before. The gear registers its types in its own
/// module:
///
/// ```ignore
/// inventory::submit! {
///     crate::studio_authz_plugin::GearHeldMetadata {
///         gear: "studio-environments",
///         type_ids: &[ENVIRONMENTS_METADATA_TYPE, DEPLOYMENTS_METADATA_TYPE],
///     }
/// }
/// ```
///
/// Defined in `studio_kit_ports::access`, so a kit's own crate registers
/// the same type.
pub use studio_kit_ports::access::GearHeldMetadata;

/// Is `type_id` held by some gear's registration?
pub(super) fn is_gear_held(type_id: &str) -> bool {
    inventory::iter::<GearHeldMetadata>
        .into_iter()
        .any(|held| held.type_ids.contains(&type_id))
}

/// A family of resource types one service alone reaches: the access-rules
/// port's (`studio_kit_ports::access`), registered by the kit whose gear
/// keeps them.
pub use studio_kit_ports::access::ServiceOnlyResources;

/// Every linked family of resources one service alone reaches, whether or
/// not its kit runs here: with the kit off nobody is the service, and the
/// family is refused to everybody.
pub(super) fn service_only() -> Vec<&'static ServiceOnlyResources> {
    #[cfg(test)]
    if let Some(held) = testing::held() {
        return held.to_vec();
    }
    inventory::iter::<ServiceOnlyResources>
        .into_iter()
        .collect()
}

/// The family `resource_type` belongs to, if one service alone reaches it.
pub(super) fn service_only_for(resource_type: &str) -> Option<&'static ServiceOnlyResources> {
    service_only()
        .into_iter()
        .find(|family| resource_type.starts_with(family.prefix))
}

/// A test's families of resources, in place of the linked ones, so the
/// PDP's tests decide on families of their own.
#[cfg(test)]
pub(super) mod testing {
    use std::cell::Cell;

    use super::ServiceOnlyResources;

    type Held = &'static [&'static ServiceOnlyResources];

    thread_local! {
        static HELD: Cell<Option<Held>> = const { Cell::new(None) };
    }

    pub(in crate::studio_authz_plugin) fn held() -> Option<Held> {
        HELD.with(Cell::get)
    }

    /// Puts the linked families back on this thread when dropped.
    pub(in crate::studio_authz_plugin) struct Reset;

    impl Drop for Reset {
        fn drop(&mut self) {
            HELD.with(|h| h.set(None));
        }
    }

    /// Read `held` in place of the linked families on this thread until the
    /// answer is dropped: across the awaits of a current-thread test runtime
    /// too.
    pub(in crate::studio_authz_plugin) fn hold(held: Held) -> Reset {
        HELD.with(|h| h.set(Some(held)));
        Reset
    }
}

#[cfg(all(test, feature = "graph"))]
mod graph_resources_tests {
    /// A rule names PDP resource types as strings, and today every one is
    /// graph-storage's (the spec-graph service's rule, from its kit's own
    /// crate): a rename there would otherwise leave the service refused
    /// everywhere without a word. A rule naming another gear's types adds
    /// them here.
    #[test]
    fn a_service_rule_names_graph_storages_resource_types() {
        use graph_storage_sdk::gts::{EDGE_RESOURCE, NODE_RESOURCE, TYPE_RESOURCE};
        let known = [NODE_RESOURCE, EDGE_RESOURCE, TYPE_RESOURCE];
        let rules: Vec<&super::ServiceRule> =
            inventory::iter::<super::ServiceRule>.into_iter().collect();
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
}
