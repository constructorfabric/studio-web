//! An edition's manifest (#1222): read, checked, and held at the start.

use serde_json::json;

use super::super::{EDITION_GLASSHOUSE, EDITION_STUDIO, EDITIONS, edition_for_test, from_vendor};
use super::*;

fn facts(editions: &[&str], opt_in: bool, version: &str) -> Option<KitFacts> {
    Some(KitFacts {
        editions: editions.iter().map(|e| (*e).to_owned()).collect(),
        opt_in,
        version: Some(version.to_owned()),
    })
}

/// One built-in kit, `guard`, of Glasshouse, at 0.2.0.
fn library(slug: &str) -> Option<KitFacts> {
    match slug {
        "guard" => facts(&[EDITION_GLASSHOUSE], false, "0.2.0"),
        "picked" => facts(&[EDITION_GLASSHOUSE], true, "0.1.0"),
        "studio-only" => facts(&[EDITION_STUDIO], false, "0.1.0"),
        _ => None,
    }
}

fn read(body: serde_json::Value) -> Result<EditionManifest, String> {
    read_edition_manifest(EDITION_GLASSHOUSE, &body.to_string(), &library)
}

#[test]
fn every_edition_has_a_manifest_that_reads() {
    let manifests = edition_manifests().unwrap();
    let editions: Vec<&str> = manifests.iter().map(|m| m.edition.as_str()).collect();
    assert_eq!(editions, EDITIONS);
    assert!(required_kits_of(EDITION_STUDIO).unwrap().is_empty());
}

/// The issue's first box: Glasshouse names the kit its protection goes
/// through, with the reason a refusal shows.
#[test]
fn glasshouse_requires_the_kit_its_protection_goes_through() {
    let required = required_kits_of(EDITION_GLASSHOUSE).unwrap();
    assert_eq!(
        required.iter().map(|r| r.slug.as_str()).collect::<Vec<_>>(),
        ["assistant"]
    );
    assert!(required[0].reason.as_deref().is_some_and(|r| !r.is_empty()));
}

#[test]
fn a_required_kit_and_its_range_are_read() {
    let m = read(json!({ "edition": "glasshouse",
        "required_kits": [{ "slug": "guard", "version": ">=0.2, <0.3", "reason": "why" }] }))
    .unwrap();
    assert_eq!(m.required_kits[0].slug, "guard");
    assert_eq!(m.required_kits[0].version.as_deref(), Some(">=0.2, <0.3"));
}

#[test]
fn a_manifest_that_says_something_wrong_is_refused_saying_what() {
    let cases = [
        (
            json!({ "edition": "glasshouse", "extra": 1 }),
            "unknown field",
        ),
        (json!({ "edition": "glashouse" }), "glashouse"),
        (json!({ "edition": "studio" }), "not the file's"),
        (
            json!({ "edition": "glasshouse", "required_kits": [{ "slug": "guard" }, { "slug": "guard" }] }),
            "twice",
        ),
        (
            json!({ "edition": "glasshouse", "required_kits": [{ "slug": "nobody" }] }),
            "no built-in kit",
        ),
        (
            json!({ "edition": "glasshouse", "required_kits": [{ "slug": "studio-only" }] }),
            "does not run in glasshouse",
        ),
        (
            json!({ "edition": "glasshouse", "required_kits": [{ "slug": "picked" }] }),
            "opt-in",
        ),
        (
            json!({ "edition": "glasshouse", "required_kits": [{ "slug": "guard", "version": "soon" }] }),
            "not a semver range",
        ),
        (
            json!({ "edition": "glasshouse", "required_kits": [{ "slug": "guard", "version": "^0.1" }] }),
            "outside the required",
        ),
    ];
    for (body, says) in cases {
        let err = read(body.clone()).unwrap_err();
        assert!(err.contains(says), "{body}: {err}");
    }
}

fn vendor(kits: serde_json::Value) -> serde_json::Value {
    json!({ "kits": kits })
}

/// The issue's test: an installation of Glasshouse without its required kit
/// is not silently open; it does not start, and says which kit.
#[test]
fn glasshouse_does_not_start_without_its_required_kit() {
    for kits in [
        json!({ "edition": "glasshouse", "disabled": ["assistant"] }),
        json!({ "edition": "glasshouse", "enabled": ["ide"] }),
        json!({ "edition": "glasshouse", "enabled": "none" }),
    ] {
        let err = from_vendor(Some(&vendor(kits.clone()))).unwrap_err();
        let said = err.to_string();
        assert!(
            said.contains("assistant") && said.contains("glasshouse"),
            "{kits}: {said}"
        );
    }
    // With it, and in Studio without it, the start goes on.
    assert!(from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).is_ok());
    assert!(
        from_vendor(Some(&vendor(
            json!({ "edition": "glasshouse", "enabled": ["ide", "assistant"] })
        )))
        .is_ok()
    );
    assert!(from_vendor(Some(&vendor(json!({ "disabled": ["assistant"] })))).is_ok());
}

#[test]
fn the_deployment_s_edition_says_which_kits_it_requires() {
    assert_eq!(required_by_edition("assistant"), None);
    {
        let _glasshouse = edition_for_test(EDITION_GLASSHOUSE);
        assert_eq!(
            required_by_edition("assistant").as_deref(),
            Some("glasshouse")
        );
        assert_eq!(required_by_edition("ide"), None);
    }
    let _required = required_kits_for_test(&["ide"]);
    assert_eq!(required_by_edition("ide").as_deref(), Some("studio"));
    assert!(required_kit("ide").unwrap().reason.is_some());
}
