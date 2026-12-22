//! `assembly_strategy` as a kit writes it (ADR-0074 and its amendment): a
//! service strategy speaks a known contract and requires the built-in kit
//! whose pipeline runs it; the shipped ids stay their kits'. On two fixture
//! kits in place of the built-in ones: [`PIPELINE`], whose service strategy
//! Studio ships, and [`OWN_CODE`], whose strategy Studio runs itself. (The
//! real kits' strategies are tested in their crates.)

use std::sync::LazyLock;

use super::*;
use crate::kit_registry::testing::{FakeKitSet, use_kit_set};

/// The built-in kit whose service strategy Studio ships: its pipeline runs
/// every service strategy.
const PIPELINE: &str = "fx-pipeline";
/// The built-in kit whose strategy Studio runs in its own code.
const OWN_CODE: &str = "fx-own-code";

/// [`PIPELINE`] and [`OWN_CODE`] as the built-in kits. A contract is one
/// Studio speaks, so [`PIPELINE`]'s is read from the ports.
static STRATEGY_KITS: LazyLock<FakeKitSet> = LazyLock::new(|| {
    let pipeline = serde_json::json!({
        "manifest_version": "1",
        "slug": PIPELINE,
        "version": "0.1.0",
        "name": "Fixture pipeline",
        "description": "A fixture kit whose service strategy Studio ships.",
        "publisher": "Fixture",
        "levels": ["organization"],
        "assembly_strategy": {
            "id": "fx_pipeline",
            "name": "Fixture pipeline",
            "service": {"contract": STRATEGY_CONTRACTS[0]}
        }
    })
    .to_string();
    let pipeline: &'static str = Box::leak(pipeline.into_boxed_str());
    FakeKitSet::new(
        &[
            pipeline,
            r#"{
              "manifest_version": "1",
              "slug": "fx-own-code",
              "version": "0.1.0",
              "name": "Fixture mapping",
              "description": "A fixture kit whose strategy Studio runs itself.",
              "publisher": "Fixture",
              "levels": ["organization"],
              "assembly_strategy": {"id": "fx_own_code", "name": "Fixture mapping"}
            }"#,
        ],
        &[],
        &[],
    )
});

fn kit(slug: &str, requires: &[&str], strategy: serde_json::Value) -> String {
    serde_json::json!({
        "slug": slug,
        "name": "Acme",
        "levels": ["organization"],
        "requires": requires,
        "assembly_strategy": strategy,
    })
    .to_string()
}

#[test]
fn an_organization_kit_brings_a_service_strategy() {
    let _kits = use_kit_set(&STRATEGY_KITS);
    let m = read_kit_json(&kit(
        "fx-acme-matcher",
        &[PIPELINE],
        serde_json::json!({"id": "fx_acme_matcher", "name": "Acme matcher",
            "service": {"contract": STRATEGY_CONTRACTS[0]}}),
    ))
    .unwrap();
    let s = m.assembly_strategy.unwrap();
    assert_eq!(s.id, "fx_acme_matcher");
    assert_eq!(s.service.unwrap().contract, STRATEGY_CONTRACTS[0]);
}

#[test]
fn a_strategy_section_that_does_not_check_is_refused() {
    let _kits = use_kit_set(&STRATEGY_KITS);
    let refused = |slug: &str, requires: &[&str], s: serde_json::Value, says: &str| {
        let e = read_kit_json(&kit(slug, requires, s))
            .unwrap_err()
            .to_string();
        assert!(e.contains(says), "{e}");
    };
    // No service: only the built-in kit's own runs in Studio's own code.
    refused(
        "fx-acme-matcher",
        &[PIPELINE],
        serde_json::json!({"id": "fx_acme", "name": "Acme"}),
        "assembly_strategy.service",
    );
    // A contract Studio does not speak.
    refused(
        "fx-acme-matcher",
        &[PIPELINE],
        serde_json::json!({"id": "fx_acme", "name": "Acme", "service": {"contract": "fx-acme/v9"}}),
        "not one Studio speaks",
    );
    // The pipeline is the built-in kit's whose service strategy Studio ships.
    refused(
        "fx-acme-matcher",
        &[],
        serde_json::json!({"id": "fx_acme", "name": "Acme",
            "service": {"contract": STRATEGY_CONTRACTS[0]}}),
        "add `fx-pipeline` to `requires`",
    );
    // The shipped ids are their kits'.
    refused(
        "fx-acme-matcher",
        &[PIPELINE],
        serde_json::json!({"id": "fx_pipeline", "name": "Acme",
            "service": {"contract": STRATEGY_CONTRACTS[0]}}),
        "is the `fx-pipeline` kit's",
    );
    refused(
        "fx-acme-matcher",
        &[],
        serde_json::json!({"id": "fx_own_code", "name": "Acme"}),
        "is the `fx-own-code` kit's",
    );
}

/// Each built-in kit's strategy is found by its id, with the contract its
/// manifest declares, which is one Studio speaks: what a service
/// connection's test asks of the service. Answers how many are services.
fn built_in_strategies_are_found() -> usize {
    let mut service_strategies = 0;
    for m in builtin_manifests_ref() {
        let Some(declared) = &m.assembly_strategy else {
            continue;
        };
        let found = crate::kit_registry::port::builtin_strategy(&declared.id)
            .expect("a built-in kit's strategy");
        assert_eq!(found.kit, m.slug);
        assert_eq!(
            found.service,
            declared.service.as_ref().map(|s| s.contract.clone())
        );
        if let Some(contract) = &found.service {
            service_strategies += 1;
            assert!(
                STRATEGY_CONTRACTS.contains(&contract.as_str()),
                "{contract}"
            );
        }
    }
    assert!(crate::kit_registry::port::builtin_strategy("acme_matcher_nobody_ships").is_none());
    service_strategies
}

/// A built-in kit's strategy is found by its id with its contract: on the
/// fixture kits, which ship a service strategy, and on whatever kits this
/// build links.
#[test]
fn a_built_in_strategy_is_found_by_its_id_with_its_contract() {
    {
        let _kits = use_kit_set(&STRATEGY_KITS);
        assert_eq!(
            built_in_strategies_are_found(),
            1,
            "the pipeline ships a service strategy"
        );
        let own = crate::kit_registry::port::builtin_strategy("fx_own_code").expect("shipped");
        assert_eq!(own.kit, OWN_CODE);
        assert_eq!(own.service, None);
    }
    built_in_strategies_are_found();
}
