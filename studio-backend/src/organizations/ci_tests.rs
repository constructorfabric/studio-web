//! An organization's CI (ADR-0090 §3): the values, which kit each needs, what
//! is in force when that kit goes away, and how a stored row reads.

use super::*;

fn kits(slugs: &[&str]) -> Vec<String> {
    slugs.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn the_values_are_spelled_as_the_api_takes_them() {
    assert_eq!(Ci::parse("studio"), Some(Ci::Studio));
    assert_eq!(Ci::parse(" Gitea-Actions "), Some(Ci::GiteaActions));
    assert_eq!(Ci::parse("github-actions"), None);
    assert_eq!(Ci::parse(""), None);
    assert_eq!(Ci::default(), Ci::Studio);
    assert_eq!(values(), "studio, gitea-actions");
    for ci in Ci::ALL {
        assert_eq!(Ci::parse(ci.as_str()), Some(ci));
    }
}

#[test]
fn each_value_maps_to_the_build_on_a_project_starts_from() {
    assert_eq!(Ci::Studio.build_on(), "environment");
    assert_eq!(Ci::GiteaActions.build_on(), "ci");
}

#[test]
fn gitea_actions_is_chosen_only_where_the_gitea_kit_applies() {
    let without = kits(&["delivery", "project-git"]);
    let with = kits(&["delivery", "project-git", "gitea"]);

    assert!(check(Ci::Studio, &[]).is_ok(), "Studio's CI needs no kit");
    let refusal = check(Ci::GiteaActions, &without).unwrap_err();
    assert!(refusal.contains("`gitea` kit"), "{refusal}");
    assert!(refusal.contains("gitea-actions"), "{refusal}");
    assert!(check(Ci::GiteaActions, &with).is_ok());
}

#[test]
fn the_view_offers_every_value_and_says_which_may_be_chosen() {
    let v = view(Ci::Studio, &kits(&["delivery"]));
    assert_eq!(v.ci, Ci::Studio);
    assert_eq!(v.effective, Ci::Studio);
    assert_eq!(
        v.options,
        vec![
            CiOption {
                ci: Ci::Studio,
                requires_kit: None,
                available: true,
            },
            CiOption {
                ci: Ci::GiteaActions,
                requires_kit: Some("gitea"),
                available: false,
            },
        ]
    );

    let v = view(Ci::GiteaActions, &kits(&["gitea"]));
    assert_eq!(v.effective, Ci::GiteaActions);
    assert!(v.options.iter().all(|o| o.available));
}

#[test]
fn a_choice_whose_kit_went_away_is_kept_and_studio_s_ci_is_in_force() {
    let v = view(Ci::GiteaActions, &kits(&["delivery"]));
    assert_eq!(v.ci, Ci::GiteaActions, "the choice is kept");
    assert_eq!(v.effective, Ci::Studio, "builds go on in Studio's CI");
}

#[test]
fn a_stored_row_reads_its_value_and_an_unknown_one_reads_as_studio() {
    let row: CiRow = serde_json::from_value(serde_json::json!({ "ci": "gitea-actions" })).unwrap();
    assert_eq!(row.ci(), Ci::GiteaActions);
    // A value a newer Studio wrote does not fail the read.
    let row: CiRow = serde_json::from_value(serde_json::json!({ "ci": "gitlab-ci" })).unwrap();
    assert_eq!(row.ci(), Ci::Studio);
    let row: CiRow = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(row.ci(), Ci::Studio);
    assert_eq!(
        serde_json::to_value(CiRow {
            ci: Ci::GiteaActions.as_str().to_owned()
        })
        .unwrap(),
        serde_json::json!({ "ci": "gitea-actions" })
    );
}
