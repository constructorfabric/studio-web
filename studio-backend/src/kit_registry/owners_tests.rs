//! Who brings each piece of the model, on two fake kits' manifests, and the
//! retired slugs' marks on those and on the kits this build links.

use super::*;
use crate::kit_registry::aliases::ALIASES;

/// A kit whose model brings a type of its own, a field and a lifecycle on
/// the core's project, and that claims a gear's type.
const PLAN: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-plan",
  "version": "0.1.0",
  "name": "Plan",
  "levels": ["organization", "project"],
  "model": {
    "types": [
      {
        "name": "step",
        "label": "Plan step",
        "fields": [{ "name": "order", "type": "integer" }]
      }
    ],
    "fields": [{ "on": "project", "name": "stage", "type": "early | late" }],
    "lifecycles": [
      {
        "on": "project",
        "field": "stage",
        "states": ["early", "late"],
        "initial": "early",
        "transitions": [{ "name": "advance", "from": ["early"], "to": "late" }]
      }
    ]
  },
  "gears": [{ "gear": "studio-fx-plan", "types": ["fx-run"] }]
}"#;

/// A kit that brings a type of its own and none of [`PLAN`]'s pieces.
const TRACK: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-track",
  "version": "0.1.0",
  "name": "Track",
  "levels": ["project"],
  "model": { "types": [{ "name": "item", "label": "Tracked item" }] }
}"#;

/// The owners the two fake kits' manifests say.
fn owners() -> KitOwners {
    let read = |body: &str| -> KitManifest {
        serde_json::from_str(body).expect("a fixture kit.json reads")
    };
    KitOwners::of(&[read(PLAN), read(TRACK)])
}

#[test]
fn the_built_in_kits_say_who_brings_each_piece() {
    let owners = owners();
    // A claimed gear type, and a kit's own type by its entity.
    assert_eq!(owners.owner("fx-run", MarkOn::Type), Some("fx-plan"));
    assert_eq!(owners.owner("fx-plan-step", MarkOn::Type), Some("fx-plan"));
    assert_eq!(
        owners.owner("fx-track-item", MarkOn::Type),
        Some("fx-track")
    );
    // A field of a kit's own type comes with the type.
    assert_eq!(
        owners.owner("fx-plan-step", MarkOn::Property("order")),
        Some("fx-plan")
    );
    // A field and a lifecycle on a type it does not bring.
    assert_eq!(
        owners.owner("project", MarkOn::Property("stage")),
        Some("fx-plan")
    );
    assert_eq!(
        owners.owner("project", MarkOn::Lifecycle("stage")),
        Some("fx-plan")
    );
    // The core's own.
    assert_eq!(owners.owner("project", MarkOn::Property("name")), None);
    assert!(owners.is_builtin("fx-track"));
    assert!(!owners.is_builtin("acme-ops"));
}

#[test]
fn a_mark_moves_only_from_a_kit_of_studio_s_that_no_longer_brings_it() {
    let owners = owners();
    // A built-in kit's mark on a piece another brings now moves there.
    assert_eq!(
        owners.rehome("fx-track", "fx-plan-step", MarkOn::Type),
        Some(Rehome::Kit("fx-plan".into()))
    );
    assert_eq!(
        owners.rehome("fx-track", "project", MarkOn::Property("stage")),
        Some(Rehome::Kit("fx-plan".into()))
    );
    assert_eq!(
        owners.rehome("fx-track", "project", MarkOn::Lifecycle("stage")),
        Some(Rehome::Kit("fx-plan".into()))
    );
    // Where it already is.
    assert_eq!(owners.rehome("fx-plan", "fx-plan-step", MarkOn::Type), None);
    // An organization's own kit keeps its marks.
    assert_eq!(
        owners.rehome("acme-ops", "fx-plan-step", MarkOn::Type),
        None
    );
    // A piece no built-in kit brings stays its kit's to leave.
    assert_eq!(
        owners.rehome("fx-track", "no-such-type", MarkOn::Type),
        None
    );
    retired_slugs_rehome(&owners);
}

/// On the kits this build links, naming none.
#[test]
fn every_retired_slug_s_marks_go_to_the_kit_that_brings_each_piece() {
    retired_slugs_rehome(KitOwners::builtin());
}

/// A retired slug's marks go to the kit that brings each piece now (ADR-0071
/// §8), so one slug split in two lands in both; a piece no built-in kit
/// brings goes to the first kit the slug resolves to, or back to the core
/// for a slug that went to the shell (ADR-0071 step 6).
fn retired_slugs_rehome(owners: &KitOwners) {
    for alias in ALIASES {
        let retired = alias.retired;
        for (entity, owner) in &owners.types {
            assert_eq!(
                owners.rehome(retired, entity, MarkOn::Type),
                Some(Rehome::Kit(owner.clone())),
                "{retired}: {entity}"
            );
        }
        for ((entity, name), owner) in &owners.properties {
            assert_eq!(
                owners.rehome(retired, entity, MarkOn::Property(name)),
                Some(Rehome::Kit(owner.clone())),
                "{retired}: {entity}.{name}"
            );
        }
        for ((entity, field), owner) in &owners.lifecycles {
            assert_eq!(
                owners.rehome(retired, entity, MarkOn::Lifecycle(field)),
                Some(Rehome::Kit(owner.clone())),
                "{retired}: {entity} lifecycle {field}"
            );
        }
        let elsewhere = match alias.resolves_to.first() {
            Some(first) => Rehome::Kit((*first).to_owned()),
            None => Rehome::Core,
        };
        assert_eq!(
            owners.rehome(retired, "no-such-type", MarkOn::Type),
            Some(elsewhere),
            "{retired}"
        );
    }
}
