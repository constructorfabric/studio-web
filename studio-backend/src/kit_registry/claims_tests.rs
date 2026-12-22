//! The build tests of ADR-0071 §3: every type a gear declares is claimed by
//! exactly one built-in kit or is core, every MCP tool a gear serves is
//! claimed by exactly one built-in kit or is the shell's, and every claim
//! names something real.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use super::super::manifest::read_kit_json;
use super::*;
use crate::domain_model::port::TypeNeed;
use crate::kit_registry::testing::{DEAL, NOTES, NOTES_GEAR, SHARED, TOOLS, fake_kits};

/// `(gear, type id)` of every type a gear declares through its `TypeNeed`,
/// held or open, read from the gears' own declarations.
fn declared() -> BTreeSet<(String, String)> {
    let mut needs: Vec<TypeNeed> = Vec::new();
    // The kits' gears', as each registers them, in the gears' order.
    let mut kits: Vec<_> = studio_kit_ports::objects::declared_types().collect();
    kits.sort_by_key(|k| k.gear);
    for kit in kits {
        needs.extend((kit.types)());
    }
    // The catalogue's node types, which the catalogue graph declares for each
    // gear that keeps them.
    needs.extend(crate::catalog_graph::declared_needs());
    needs.extend(crate::organizations::declared_view_types());
    for kinds in [
        crate::connectors::gts::MODEL_KINDS,
        super::super::service::MODEL_KINDS,
        crate::organizations::project_types::MODEL_KINDS,
    ]
    .into_iter()
    .chain(crate::model_metadata::kit_kinds())
    {
        needs.extend(crate::model_metadata::declared_types(kinds));
    }
    needs.into_iter().map(|n| (n.declared_by, n.id)).collect()
}

/// Every gear's MCP tools, by the gear that serves them.
fn tools_by_gear() -> BTreeMap<&'static str, &'static str> {
    crate::mcp::tools_by_gear()
        .into_iter()
        .map(|(gear, t)| (t.name, gear))
        .collect()
}

#[test]
fn a_gears_claims_name_every_kit_that_stands_for_it() {
    let _kits = fake_kits();
    let claims = builtin_gear_claims(NOTES_GEAR);
    assert!(
        claims.iter().any(|c| c.kit == NOTES
            && c.types.iter().any(|t| t == "fx-note")
            && !c.kit_name.is_empty()),
        "{claims:?}"
    );
    // A kit that claims only a tool of the gear stands for it too.
    assert!(
        claims
            .iter()
            .any(|c| c.kit == SHARED && c.mcp_tools.iter().any(|t| t == "fx_notes_plan")),
        "{claims:?}"
    );
    // Case-blind, and nothing for a gear no kit names.
    assert_eq!(builtin_gear_claims(&NOTES_GEAR.to_uppercase()), claims);
    assert!(builtin_gear_claims("no-such-gear").is_empty());
    assert!(builtin_gear_claims(" ").is_empty());
}

/// Studio's running core types: the seed's types no kit owns.
fn running_core() -> BTreeSet<String> {
    let seed: serde_json::Value =
        serde_json::from_str(include_str!("../domain_model/ontology.studio.json")).unwrap();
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
fn every_built_in_kit_has_a_kit_json_and_the_claims_do_not_conflict() {
    for kit in builtin_catalogue() {
        assert!(
            builtin_manifest(&kit.slug).is_some(),
            "`{}` has no compiled-in kit.json (ADR-0071 §6)",
            kit.slug
        );
    }
    Claims::of(&builtin_manifests()).expect("one kit per type, tool and route");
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

#[test]
fn a_type_moved_out_of_the_core_is_claimed_by_the_kit_it_moved_to() {
    let seed: serde_json::Value =
        serde_json::from_str(include_str!("../domain_model/ontology.studio.json")).unwrap();
    for (key, kit) in seed["moved_to_kits"].as_object().unwrap() {
        if let Some(claim) = Claims::builtin().type_claim(key) {
            assert_eq!(claim.kit, kit.as_str().unwrap(), "`{key}`");
        }
    }
}

#[test]
fn every_tool_a_gear_serves_is_claimed_once_or_the_shells() {
    let claims = Claims::builtin();
    let by_gear = tools_by_gear();
    let all: BTreeSet<&str> = crate::mcp::tools().iter().map(|t| t.name).collect();
    assert_eq!(
        all,
        by_gear.keys().copied().collect(),
        "the test reads every gear's tools"
    );
    let mut unclaimed = Vec::new();
    for tool in &all {
        let shell = SHELL_MCP_TOOLS.contains(tool);
        match claims.tool_claim(tool) {
            Some(c) => {
                assert!(!shell, "`{tool}` is claimed by `{}` and the shell's", c.kit);
                assert_eq!(
                    by_gear[tool], c.gear,
                    "`{}` claims `{tool}` of the wrong gear",
                    c.kit
                );
            }
            None if shell => {}
            None => unclaimed.push(*tool),
        }
    }
    assert!(
        unclaimed.is_empty(),
        "tools no built-in kit claims and the shell does not name: {unclaimed:?}"
    );
    for tool in SHELL_MCP_TOOLS {
        assert!(all.contains(tool), "the shell's `{tool}` is no tool");
    }
}

#[test]
fn every_claimed_route_is_a_write_route_the_backend_serves() {
    let contract: serde_json::Value =
        serde_json::from_str(include_str!("../../docs/api-contract.json")).unwrap();
    let served: BTreeSet<String> = contract["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| {
            format!(
                "{} {}",
                op["method"].as_str().unwrap(),
                op["path"].as_str().unwrap()
            )
        })
        .collect();
    let mut n = 0;
    for (route, claim) in Claims::builtin().routes() {
        n += 1;
        assert!(
            served.contains(&route),
            "`{}` claims `{route}`, not a route",
            claim.kit
        );
        assert!(!route.starts_with("GET "), "{route}: reads are not claimed");
        let m = builtin_manifest(&claim.kit).unwrap();
        assert!(m.permissions.writes.contains(&route), "{route}");
    }
    assert!(n > 0);
}

/// A type, a tool and a route are each claimed by the kit whose `kit.json`
/// claims them. Which kit claims which type and tool of ADR-0071 §6 is each
/// kit's own `kit.json`, checked in its crate.
#[test]
fn the_claims_name_the_kit_of_a_type_a_tool_and_a_route() {
    let _kits = fake_kits();
    let claims = Claims::builtin();
    let kit = |c: Option<&Claim>| c.map(|c| c.kit.clone());
    assert_eq!(kit(claims.type_claim("fx-note")).as_deref(), Some(NOTES));
    assert_eq!(
        kit(claims.tool_claim("fx_board_match")).as_deref(),
        Some(TOOLS)
    );
    assert_eq!(
        kit(claims.tool_claim("fx_notes_plan")).as_deref(),
        Some(SHARED)
    );
    assert_eq!(
        kit(claims.route_claim("PUT", "/studio-kits/v1/fx-deal/deal")).as_deref(),
        Some(DEAL)
    );
    assert_eq!(kit(claims.type_claim("fx-nothing")), None);
}

/// The core's own types are no kit's (ADR-0071 §6), whatever kits are built
/// in.
#[test]
fn no_built_in_kit_claims_a_core_type() {
    for core in [
        "repository",
        "source-account",
        "kit-installation",
        "record-chunk",
    ] {
        assert!(
            Claims::builtin().type_claim(core).is_none(),
            "{core} is core"
        );
    }
}

/// Kits that claim write routes, for the route tests.
fn route_kits() -> Claims {
    let kit = |slug: &str, gear: &str, routes: &[&str]| {
        read_kit_json(
            &serde_json::json!({
                "slug": slug, "name": slug,
                "permissions": {"writes": routes},
                "gears": [{"gear": gear, "routes": routes}],
            })
            .to_string(),
        )
        .unwrap()
    };
    Claims::of(&[
        kit(
            "fx-env",
            "studio-fx-env",
            &["PUT /studio-fx-env/v1/project-environments/{environment_id}"],
        ),
        kit(
            "fx-usage",
            "studio-fx-usage",
            &["PUT /studio-fx-usage/v1/budgets"],
        ),
        kit(
            "fx-catalog",
            "studio-fx-catalog",
            &["POST /studio-fx-catalog/v1/registry/gear-repository/create"],
        ),
        kit(
            "fx-entries",
            "studio-fx-catalog",
            &["POST /studio-fx-catalog/v1/registry/{entry}/create"],
        ),
    ])
    .unwrap()
}

#[test]
fn a_route_is_found_by_its_template_and_binds_its_parameters() {
    let claims = route_kits();
    let (claim, params) = claims
        .route_match(
            "PUT",
            "/cf/studio-fx-env/v1/project-environments/7f3c0d3e-0000-0000-0000-000000000001",
        )
        .unwrap();
    assert_eq!(claim.kit, "fx-env");
    assert_eq!(
        params.get("environment_id").map(String::as_str),
        Some("7f3c0d3e-0000-0000-0000-000000000001")
    );
    assert_eq!(
        claims
            .route_claim("PUT", "/studio-fx-usage/v1/budgets")
            .map(|c| c.kit.as_str()),
        Some("fx-usage")
    );
    // A read of a claimed path is not claimed.
    assert!(
        claims
            .route_claim("GET", "/studio-fx-usage/v1/budgets")
            .is_none()
    );
    // A literal segment is not a parameter's: the literal route wins over
    // the template that would also match.
    assert_eq!(
        claims
            .route_claim(
                "POST",
                "/studio-fx-catalog/v1/registry/gear-repository/create"
            )
            .map(|c| c.kit.as_str()),
        Some("fx-catalog")
    );
    assert_eq!(
        claims
            .route_claim("POST", "/studio-fx-catalog/v1/registry/other/create")
            .map(|c| c.kit.as_str()),
        Some("fx-entries")
    );
    assert!(
        claims
            .route_claim("POST", "/studio-fx-usage/v1/budgets/x")
            .is_none()
    );
}

#[test]
fn two_kits_claiming_one_thing_is_a_conflict() {
    let _kits = fake_kits();
    let kit = |slug: &str, gears: serde_json::Value| {
        read_kit_json(
            &serde_json::json!({
                "slug": slug, "name": slug,
                "permissions": {"writes": ["POST /studio-fx-notes/v1/notes"]},
                "gears": gears,
            })
            .to_string(),
        )
        .unwrap()
    };
    let a = kit(
        "a",
        serde_json::json!([{"gear": "studio-fx-notes", "types": ["fx-note"]}]),
    );
    let b = kit(
        "b",
        serde_json::json!([{"gear": "studio-fx-notes", "types": ["fx-note"]}]),
    );
    assert!(
        Claims::of(&[a.clone(), b])
            .unwrap_err()
            .contains("`fx-note`")
    );
    let c = kit(
        "c",
        serde_json::json!([{"gear": "studio-fx-notes", "routes": ["POST /studio-fx-notes/v1/notes"]}]),
    );
    let d = kit(
        "d",
        serde_json::json!([{"gear": "studio-fx-notes", "routes": ["POST /studio-fx-notes/v1/notes"]}]),
    );
    assert!(Claims::of(&[c.clone(), d]).unwrap_err().contains("notes"));
    // An organization's kit cannot take a built-in kit's type, tool or route,
    // the core's types or the shell's tools.
    let builtin = Claims::builtin();
    assert!(builtin.conflict_with(&a).unwrap().contains(NOTES));
    assert!(builtin.conflict_with(&c).unwrap().contains(NOTES));
    let core = kit(
        "e",
        serde_json::json!([{"gear": "studio-kits", "types": ["kit-installation"]}]),
    );
    assert!(builtin.conflict_with(&core).unwrap().contains("core"));
    let shell = kit(
        "f",
        serde_json::json!([{"gear": "studio-kits", "mcp_tools": ["kits_catalog"]}]),
    );
    assert!(builtin.conflict_with(&shell).unwrap().contains("shell"));
    let free = kit(
        "g",
        serde_json::json!([{"gear": "studio-fx-notes", "mcp_tools": ["nobodys_tool"]}]),
    );
    assert_eq!(builtin.conflict_with(&free), None);
}
