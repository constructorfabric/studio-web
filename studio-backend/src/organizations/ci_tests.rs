//! An organization's CI (ADR-0090 §3): the values, which kit each needs, what
//! is in force when that kit goes away, and how a stored row reads. The
//! kits' values are the registered ones: here a test kit's, `acme-ci`.

use super::*;
use crate::kit_registry::testing::{BOARD, NOTES};

// A CI a kit brings, as the kit registers it.
inventory::submit! {
    studio_kit_ports::org::CiKit {
        ci: "acme-ci",
        kit: "acme",
        build_on: "ci",
        label: "Acme CI",
    }
}

fn acme() -> Ci {
    Ci::parse("acme-ci").expect("registered")
}

fn kits(slugs: &[&str]) -> Vec<String> {
    slugs.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn the_values_are_studio_s_and_the_registered_ones() {
    assert_eq!(Ci::parse("studio"), Some(Ci::STUDIO));
    assert_eq!(Ci::parse(" ACME-ci "), Some(acme()));
    assert_eq!(acme().as_str(), "acme-ci");
    // What a person reads: the kit's word for its CI, the core's for its own.
    assert_eq!(acme().label(), "Acme CI");
    assert_eq!(Ci::STUDIO.label(), "Studio CI");
    assert_eq!(Ci::parse("nobody-registered-this"), None);
    assert_eq!(Ci::parse(""), None);
    assert_eq!(Ci::default(), Ci::STUDIO);
    let all = Ci::all();
    assert_eq!(all[0], Ci::STUDIO, "Studio's own comes first");
    assert!(all.contains(&acme()));
    assert_eq!(all.len(), studio_kit_ports::org::ci_kits().len() + 1);
    assert!(values().starts_with("studio, "), "{}", values());
    assert!(values().contains("acme-ci"), "{}", values());
    for ci in all {
        assert_eq!(Ci::parse(ci.as_str()), Some(ci));
    }
}

#[test]
fn each_value_maps_to_the_build_on_a_project_starts_from() {
    assert_eq!(Ci::STUDIO.build_on(), "environment");
    assert_eq!(acme().build_on(), "ci", "the kit's word");
}

#[test]
fn a_kit_s_ci_is_chosen_only_where_its_kit_applies() {
    let without = kits(&[NOTES, BOARD]);
    let with = kits(&[NOTES, BOARD, "acme"]);

    assert!(check(Ci::STUDIO, &[]).is_ok(), "Studio's CI needs no kit");
    let refusal = check(acme(), &without).unwrap_err();
    assert!(refusal.contains("`acme` kit"), "{refusal}");
    assert!(refusal.contains("acme-ci"), "{refusal}");
    assert!(check(acme(), &with).is_ok());
}

#[test]
fn the_view_offers_every_value_and_says_which_may_be_chosen() {
    let v = view(Ci::STUDIO, &kits(&[NOTES]));
    assert_eq!(v.ci, Ci::STUDIO);
    assert_eq!(v.effective, Ci::STUDIO);
    assert_eq!(v.options.len(), Ci::all().len());
    assert_eq!(
        v.options[0],
        CiOption {
            ci: Ci::STUDIO,
            requires_kit: None,
            available: true,
        }
    );
    assert!(v.options.contains(&CiOption {
        ci: acme(),
        requires_kit: Some("acme"),
        available: false,
    }));

    let v = view(acme(), &kits(&["acme"]));
    assert_eq!(v.effective, acme());
    assert!(
        v.options
            .iter()
            .find(|o| o.ci == acme())
            .is_some_and(|o| o.available)
    );
}

#[test]
fn a_choice_whose_kit_went_away_is_kept_and_studio_s_ci_is_in_force() {
    let v = view(acme(), &kits(&[NOTES]));
    assert_eq!(v.ci, acme(), "the choice is kept");
    assert_eq!(v.effective, Ci::STUDIO, "builds go on in Studio's CI");
}

#[test]
fn a_stored_row_reads_its_value_and_an_unknown_one_reads_as_studio() {
    let row: CiRow = serde_json::from_value(serde_json::json!({ "ci": "acme-ci" })).unwrap();
    assert_eq!(row.ci(), acme());
    // A value a newer Studio wrote, or one whose kit is not linked, does not
    // fail the read.
    let row: CiRow = serde_json::from_value(serde_json::json!({ "ci": "gitlab-ci" })).unwrap();
    assert_eq!(row.ci(), Ci::STUDIO);
    let row: CiRow = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(row.ci(), Ci::STUDIO);
    assert_eq!(
        serde_json::to_value(CiRow {
            ci: acme().as_str().to_owned()
        })
        .unwrap(),
        serde_json::json!({ "ci": "acme-ci" })
    );
}
