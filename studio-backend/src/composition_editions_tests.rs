//! An edition's kit set (#1222): read, checked, and held at the start.
//!
//! The editions' files name the product's kits. The core's tests link none,
//! so the checks of those files read the kits of this repository from disk
//! (`repository_kits`); the rules run on kits made here.

use std::collections::BTreeMap;

use serde_json::json;

use super::super::{EDITION_GLASSHOUSE, EDITION_STUDIO, EDITIONS, edition_for_test, from_vendor};
use super::*;
use crate::kit_registry::testing::repository_kits;

fn facts(version: &str, requires: &[&str]) -> Option<KitFacts> {
    Some(KitFacts {
        version: Some(version.to_owned()),
        requires: requires.iter().map(|r| (*r).to_owned()).collect(),
    })
}

/// A library of four built-in kits: `guard` at 0.2.0, `base` and `picked`,
/// and `leaning`, which requires `base`.
fn library(slug: &str) -> Option<KitFacts> {
    match slug {
        "guard" => facts("0.2.0", &[]),
        "base" | "picked" => facts("0.1.0", &[]),
        "leaning" => facts("0.1.0", &["base"]),
        _ => None,
    }
}

fn read(body: serde_json::Value) -> Result<EditionManifest, String> {
    read_edition_manifest(EDITION_GLASSHOUSE, &body.to_string(), &library)
}

#[test]
fn every_edition_has_a_file_that_reads() {
    let _kits = repository_kits();
    let manifests = edition_manifests().unwrap();
    let editions: Vec<&str> = manifests.iter().map(|m| m.edition.as_str()).collect();
    assert_eq!(editions, EDITIONS);
    assert!(required_kits_of(EDITION_STUDIO).unwrap().is_empty());
}

/// The issue's first box: Glasshouse names the kits its protection goes
/// through, each with the reason a refusal shows; the audit's kit with the
/// guarantee it keeps (ADR-0092).
#[test]
fn glasshouse_requires_the_kit_its_protection_goes_through() {
    let _kits = repository_kits();
    let required = required_kits_of(EDITION_GLASSHOUSE).unwrap();
    assert_eq!(
        required.iter().map(|r| r.slug.as_str()).collect::<Vec<_>>(),
        [
            "assistant",
            "audit",
            "vendor-code",
            "delivery",
            "gitea",
            "ide",
            "project-domain-model",
            "project-git",
            "project-specs"
        ]
    );
    assert!(
        required
            .iter()
            .all(|r| r.reason.as_deref().is_some_and(|r| !r.is_empty()))
    );
    assert_eq!(
        edition_manifest(EDITION_GLASSHOUSE).unwrap().guarantees,
        [
            studio_kit_ports::audit::GUARANTEE,
            studio_kit_ports::model_guard::GUARANTEE,
            studio_kit_ports::composition::OPENCODE_ONLY,
            studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE,
            studio_kit_ports::composition::IDE_BOUNDARY,
            studio_kit_ports::composition::BUILD_PROTECTION,
            studio_kit_ports::composition::TRANSFERS_REVIEWED
        ]
    );
}

#[test]
fn the_levels_and_a_required_kit_s_range_are_read() {
    let m = read(json!({ "edition": "glasshouse", "kits": {
        "required": [{ "slug": "guard", "version": ">=0.2, <0.3", "reason": "why" }],
        "default": ["base", "leaning"],
        "optional": ["picked"] } }))
    .unwrap();
    assert_eq!(m.kits.required[0].slug, "guard");
    assert_eq!(m.kits.required[0].version.as_deref(), Some(">=0.2, <0.3"));
    assert_eq!(m.level_of("guard"), Some(KitLevel::Required));
    assert_eq!(m.level_of("leaning"), Some(KitLevel::Default));
    assert_eq!(m.level_of("picked"), Some(KitLevel::Optional));
    assert_eq!(m.level_of("nobody"), None);
    assert_eq!(
        m.levels()
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>(),
        ["guard", "base", "leaning", "picked"]
    );
    // No level at all is an edition of no kits.
    assert!(
        read(json!({ "edition": "glasshouse", "kits": {} }))
            .unwrap()
            .slugs()
            .is_empty()
    );
}

/// ADR-0092 D2: an edition's file says what the core guarantees there; a
/// file that says nothing guarantees nothing.
#[test]
fn the_guarantees_are_read_and_absent_is_none() {
    let m = read(json!({ "edition": "glasshouse", "kits": {}, "guarantees": ["audit"] })).unwrap();
    assert_eq!(m.guarantees, ["audit"]);
    let m = read(json!({ "edition": "glasshouse", "kits": {} })).unwrap();
    assert!(m.guarantees.is_empty());
    assert_eq!(
        GUARANTEES,
        [
            studio_kit_ports::audit::GUARANTEE,
            studio_kit_ports::model_guard::GUARANTEE,
            studio_kit_ports::composition::OPENCODE_ONLY,
            studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE,
            studio_kit_ports::composition::IDE_BOUNDARY,
            studio_kit_ports::composition::BUILD_PROTECTION,
            studio_kit_ports::composition::TRANSFERS_REVIEWED
        ]
    );
}

/// Studio guarantees nothing; the deployment's answer follows its edition's
/// file, and a test may say otherwise.
#[test]
fn the_deployment_is_guaranteed_what_its_edition_says() {
    let _kits = repository_kits();
    assert!(
        edition_manifest(EDITION_STUDIO)
            .unwrap()
            .guarantees
            .is_empty()
    );
    for edition in EDITIONS {
        let _e = edition_for_test(edition);
        let said = edition_manifest(edition).unwrap().guarantees.clone();
        assert_eq!(guarantees(), said, "{edition}");
        assert_eq!(guaranteed("audit"), said.iter().any(|w| w == "audit"));
    }
    let _g = guarantees_for_test(&["audit"]);
    assert!(guaranteed("audit"));
    // And the ports answer the same, through the core's submission.
    assert!(studio_kit_ports::composition::guaranteed("audit"));
}

#[test]
fn a_file_that_says_something_wrong_is_refused_saying_what() {
    let cases = [
        (
            json!({ "edition": "glasshouse", "kits": {}, "extra": 1 }),
            "unknown field",
        ),
        (
            json!({ "edition": "glasshouse", "kits": { "mandatory": [] } }),
            "unknown field",
        ),
        // The first slice's shape is not read any more.
        (
            json!({ "edition": "glasshouse", "required_kits": [] }),
            "unknown field",
        ),
        (json!({ "edition": "glasshouse" }), "missing field `kits`"),
        (json!({ "edition": "glashouse", "kits": {} }), "glashouse"),
        (json!({ "edition": "studio", "kits": {} }), "not the file's"),
        (
            json!({ "edition": "glasshouse", "kits": { "default": ["base", "base"] } }),
            "twice",
        ),
        (
            json!({ "edition": "glasshouse",
                "kits": { "required": [{ "slug": "guard" }], "optional": ["guard"] } }),
            "twice",
        ),
        (
            json!({ "edition": "glasshouse", "kits": { "optional": ["nobody"] } }),
            "no built-in kit",
        ),
        (
            json!({ "edition": "glasshouse", "kits": { "default": ["leaning"] } }),
            "requires `base`, which the edition does not list",
        ),
        (
            json!({ "edition": "glasshouse",
                "kits": { "required": [{ "slug": "leaning" }], "default": ["base"] } }),
            "not required too",
        ),
        (
            json!({ "edition": "glasshouse",
                "kits": { "required": [{ "slug": "guard", "version": "soon" }] } }),
            "not a semver range",
        ),
        (
            json!({ "edition": "glasshouse",
                "kits": { "required": [{ "slug": "guard", "version": "^0.1" }] } }),
            "outside the required",
        ),
        // ADR-0092 D2: a guarantee is a word of the core's, said once.
        (
            json!({ "edition": "glasshouse", "kits": {}, "guarantees": ["guard"] }),
            "no guarantee",
        ),
        (
            json!({ "edition": "glasshouse", "kits": {}, "guarantees": ["audit", "audit"] }),
            "said twice",
        ),
        (
            json!({ "edition": "glasshouse", "kits": {}, "guarantees": "audit" }),
            "does not read",
        ),
    ];
    for (body, says) in cases {
        let err = read(body.clone()).unwrap_err();
        assert!(err.contains(says), "{body}: {err}");
    }
}

/// The resolved kit set of each edition, by level, before the edition's file
/// owned it: computed from every built-in `kit.json`'s `editions` (none named
/// read as `studio`) and `opt_in` as they stood on 2026-12-17, with
/// Glasshouse's required `assistant` (#1222's first slice). Moving the kit
/// set into the edition's file changed no edition; a change to an edition's
/// kits from now on changes this fixture in the same review.
const KIT_SETS_BEFORE: &str =
    include_str!("../editions/fixtures/kit-sets-before-edition-files.json");

#[test]
fn every_edition_has_the_kits_it_had_before_its_file_owned_them() {
    let _kits = repository_kits();
    let before: BTreeMap<String, BTreeMap<String, Vec<String>>> =
        serde_json::from_str(KIT_SETS_BEFORE).unwrap();
    assert_eq!(before.keys().map(String::as_str).collect::<Vec<_>>(), {
        let mut e = EDITIONS.to_vec();
        e.sort_unstable();
        e
    });
    for (edition, levels) in &before {
        let m = edition_manifest(edition).unwrap();
        let mut now: BTreeMap<String, Vec<String>> = KitLevel::ALL
            .iter()
            .map(|l| (l.as_str().to_owned(), Vec::new()))
            .collect();
        for (slug, level) in m.levels() {
            now.get_mut(level.as_str()).unwrap().push(slug);
        }
        for slugs in now.values_mut() {
            slugs.sort();
        }
        assert_eq!(&now, levels, "{edition}");
    }
}

/// The edition decides, not the kit: no built-in kit of this repository says
/// `editions` or `opt_in` any more.
#[test]
fn no_built_in_kit_says_its_editions_or_that_it_is_opt_in() {
    assert_eq!(legacy_kit_fields(), Vec::<(String, Vec<&str>)>::new());
}

fn vendor(kits: serde_json::Value) -> serde_json::Value {
    json!({ "kits": kits })
}

/// The issue's test: an installation of Glasshouse without its required kit
/// is not silently open; it does not start, and says which kit.
#[test]
fn glasshouse_does_not_start_without_its_required_kit() {
    let _kits = repository_kits();
    for kits in [
        json!({ "edition": "glasshouse", "disabled": ["assistant"] }),
        json!({ "edition": "glasshouse", "disabled": "ide, assistant" }),
        json!({ "edition": "glasshouse", "enabled": ["ide"] }),
        json!({ "edition": "glasshouse", "enabled": "none" }),
        json!({ "edition": "glasshouse", "enabled": ["ide", "audit"] }),
    ] {
        let err = from_vendor(Some(&vendor(kits.clone()))).unwrap_err();
        let said = err.to_string();
        assert!(
            said.contains("assistant") && said.contains("glasshouse"),
            "{kits}: {said}"
        );
    }
    // The audit's kit likewise (ADR-0092): its guarantee needs its recorder.
    let err = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "disabled": ["audit"] }),
    )))
    .unwrap_err()
    .to_string();
    assert!(err.contains("audit") && err.contains("glasshouse"), "{err}");
    // With them, and in Studio without them, the start goes on.
    assert!(from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).is_ok());
    assert!(
        from_vendor(Some(&vendor(json!({ "edition": "glasshouse", "enabled": [
                "assistant", "audit", "vendor-code", "delivery", "gitea", "ide",
                "project-domain-model", "project-git", "project-specs"
            ] }))))
        .is_ok()
    );
    assert!(from_vendor(Some(&vendor(json!({ "disabled": ["assistant"] })))).is_ok());
}

/// A deployment switches a `default` or `optional` kit off; it adds no kit
/// the edition does not list.
#[test]
fn a_deployment_narrows_its_edition_and_adds_nothing_to_it() {
    let _kits = repository_kits();
    let c = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "disabled": ["org-costs", "vm-sessions"] }),
    )))
    .unwrap();
    assert!(!c.kit_on("org-costs"));
    assert!(!c.kit_on("vm-sessions"));
    // vendor-code is required there (#1223): switching it off stops the start.
    let err = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "disabled": ["vendor-code"] }),
    )))
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("vendor-code") && err.contains("requires"),
        "{err}"
    );
    assert!(c.kit_on("assistant"));
    let err = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "enabled": ["assistant", "org-reports"] }),
    )))
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("org-reports") && err.contains("does not have"),
        "{err}"
    );
    // `disabled` naming a kit outside the edition changes nothing.
    assert!(
        from_vendor(Some(&vendor(
            json!({ "edition": "glasshouse", "disabled": ["org-reports"] })
        )))
        .is_ok()
    );
}

#[test]
fn the_deployment_s_edition_says_which_kits_it_requires() {
    let _kits = repository_kits();
    assert_eq!(required_by_edition("assistant"), None);
    {
        let _glasshouse = edition_for_test(EDITION_GLASSHOUSE);
        assert_eq!(
            required_by_edition("assistant").as_deref(),
            Some("glasshouse")
        );
        assert_eq!(required_by_edition("dependency-map"), None);
    }
    let _required = required_kits_for_test(&["ide"]);
    assert_eq!(required_by_edition("ide").as_deref(), Some("studio"));
    assert!(required_kit("ide").unwrap().reason.is_some());
    assert_eq!(kit_level("ide"), Some(KitLevel::Required));
}

/// What `opt_in` in a `kit.json` said is the `optional` level now; a kit
/// outside the deployment's edition reads as the editions that list it say.
#[test]
fn an_optional_kit_is_opt_in_and_a_default_one_is_not() {
    let _kits = repository_kits();
    assert_eq!(kit_level("assistant"), Some(KitLevel::Default));
    assert_eq!(kit_level("mna"), Some(KitLevel::Optional));
    assert_eq!(kit_level("vendor-code"), None);
    assert!(is_opt_in("mna"));
    assert!(!is_opt_in("assistant"));
    // Glasshouse's own, outside Studio: required there (#1223: it brings
    // the model guard), but that is Glasshouse's guarantee, so in Studio,
    // where it does not run, it stays opt-in.
    assert!(is_opt_in("vendor-code"));
    let _glasshouse = edition_for_test(EDITION_GLASSHOUSE);
    assert_eq!(kit_level("assistant"), Some(KitLevel::Required));
    assert_eq!(kit_level("vendor-code"), Some(KitLevel::Required));
    assert_eq!(kit_level("vm-sessions"), Some(KitLevel::Optional));
    assert_eq!(kit_level("org-reports"), None);
    assert!(!is_opt_in("vendor-code"));
    assert!(is_opt_in("vm-sessions"));
    assert!(!is_opt_in("org-reports"), "Studio's default kit");
    assert!(is_opt_in("quotas"), "Studio's optional kit");
    assert_eq!(kit_editions("assistant"), ["studio", "glasshouse"]);
    assert_eq!(kit_editions("vendor-code"), ["glasshouse"]);
}
