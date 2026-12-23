//! The build tests of ADR-0071 §3 that need the gears' declarations: every
//! type a gear declares is claimed by exactly one built-in kit or is core,
//! and every claimed type is one its gear declares. The kits' gears register
//! what they declare (`studio_kit_ports::objects::DeclaredTypes`), linked
//! here; the claims' other tests are the core's, over the kits' `kit.json`
//! files.

use std::collections::BTreeSet;

use cf_studio_backend::assembly_tests::declared::{CORE_GEAR_TYPES, Claims, gear_declared_types};

/// `(gear, type id)` of every type a gear declares through its `TypeNeed`,
/// held or open, read from the gears' own declarations.
fn declared() -> BTreeSet<(String, String)> {
    gear_declared_types()
        .into_iter()
        .map(|n| (n.declared_by, n.id))
        .collect()
}

/// Whether `id` is a core gear type ([`CORE_GEAR_TYPES`]).
fn is_core_gear_type(id: &str) -> bool {
    CORE_GEAR_TYPES.iter().any(|(t, _)| *t == id)
}

/// Studio's running core types: the seed's types no kit owns.
fn running_core() -> BTreeSet<String> {
    let seed: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src/domain_model/ontology.studio.json"
    ))
    .unwrap();
    seed["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            e.pointer("/meta/kit")
                .is_none_or(serde_json::Value::is_null)
        })
        .filter_map(|e| e["id"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn every_type_a_gear_declares_is_claimed_once_or_core() {
    let claims = Claims::builtin();
    let core = running_core();
    let mut unclaimed = Vec::new();
    for (gear, id) in declared() {
        match claims.type_claim(&id) {
            Some(_) => assert!(
                !is_core_gear_type(&id),
                "`{id}` is claimed and listed as core"
            ),
            None if is_core_gear_type(&id) || core.contains(&id) => {}
            None => unclaimed.push(format!("{gear}: {id}")),
        }
    }
    assert!(
        unclaimed.is_empty(),
        "types a gear declares that no built-in kit claims and the core list does not \
         name (ADR-0071 §3, §7): {unclaimed:?}"
    );
}

#[test]
fn every_claimed_type_is_one_the_claimed_gear_declares() {
    let declared = declared();
    for (id, claim) in Claims::builtin().types() {
        assert!(
            declared.contains(&(claim.gear.clone(), id.to_owned())),
            "`{}` claims `{id}` of `{}`, which does not declare it",
            claim.kit,
            claim.gear
        );
    }
    for (id, _) in CORE_GEAR_TYPES {
        assert!(
            declared.iter().any(|(_, t)| t == id),
            "the core gear type `{id}` is declared by no gear"
        );
    }
}
