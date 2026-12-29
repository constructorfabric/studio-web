//! A project's creation over the kits this binary links: which gear does
//! each of the kits' steps (`organizations::creation_port::step`), in each
//! edition's kit set. The Project Git kit makes or attaches the repository,
//! so every edition with Git -- Glasshouse among them, which has no Product
//! -- creates a project with a new repository; the Product kit writes the
//! starter gear into it.

use std::collections::BTreeSet;

use cf_studio_backend::assembly_tests::composition::{Composition, with};
use cf_studio_backend::assembly_tests::project_create::step;

/// The kits an edition's deployment runs: its required and default kits, as
/// its file says (`editions/<edition>.json`; the optional ones are opt-in).
fn edition_kits(file: &str) -> BTreeSet<String> {
    let edition: serde_json::Value = serde_json::from_str(file).expect("the edition reads");
    let kits = &edition["kits"];
    kits["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k["slug"].as_str())
        .chain(
            kits["default"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str()),
        )
        .map(str::to_owned)
        .collect()
}

fn gear_of(key: &str) -> Option<&'static str> {
    step(key).map(|s| s.gear)
}

#[test]
fn every_deployment_with_git_makes_the_repository_and_the_product_writes_the_starter_gear() {
    with(Composition::All, || {
        assert_eq!(gear_of("repository"), Some("studio-git"));
        assert_eq!(gear_of("scaffold"), Some("studio-product"));
        assert_eq!(gear_of("prd"), Some("studio-documents"));
    });
}

#[test]
fn glasshouse_creates_a_project_with_a_new_repository() {
    let kits = edition_kits(include_str!("../../../editions/glasshouse.json"));
    assert!(kits.contains("project-git"), "{kits:?}");
    assert!(!kits.contains("project-product"), "{kits:?}");
    with(Composition::Only(kits), || {
        assert_eq!(gear_of("repository"), Some("studio-git"));
        // No Product: no starter gear, and the core says so when one is asked.
        assert_eq!(gear_of("scaffold"), None);
    });
}

#[test]
fn without_git_no_gear_makes_the_repository() {
    with(Composition::Only(BTreeSet::new()), || {
        assert_eq!(gear_of("repository"), None);
        assert_eq!(gear_of("scaffold"), None);
    });
}
