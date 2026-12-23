//! The domain-model kit port over the installer: the effective model read as
//! layers, and a kit's layer brought in only as its installed version
//! records it. On fake kits (`kit_registry::testing`): the standard set and
//! [`PLAN`], a base kit whose model adds to the core's project.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use serde_json::json;
use studio_kit_ports::model::{DomainModel, KIT_LAYER_MISMATCH, KitLayer, Layer};
use studio_kit_ports::runtime::Refusal;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{PortModel, effective_model};
use crate::kit_registry::runtime::builtin_overlay;
use crate::kit_registry::testing::{
    ADMIN, DEAL, FakeKitSet, KitSetReset, ORG, anyone, caller, installer_over, use_kit_set,
};

/// A base kit whose model brings a type of its own and adds a field to the
/// core's project.
const PLAN: &str = "fx-plan";

const PLAN_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-plan",
  "version": "0.1.0",
  "name": "Plan",
  "description": "A fixture base kit whose model brings a type and adds a field to the core's project.",
  "publisher": "Fixture",
  "levels": ["organization", "project"],
  "model": {
    "types": [
      {
        "name": "step",
        "label": "Plan step",
        "description": "One step of a project's plan.",
        "fields": [
          { "name": "order", "type": "integer", "description": "Where the step sits in the plan" }
        ]
      }
    ],
    "fields": [
      { "on": "project", "name": "stage", "type": "early | late", "description": "Where the project is in its plan" }
    ]
  }
}"#;

/// The standard Studio edition with [`PLAN`] among its default kits.
const STUDIO_WITH_PLAN: &str = r#"{
  "edition": "studio",
  "kits": {
    "required": [],
    "default": ["fx-notes", "fx-board", "fx-shared", "fx-guard", "fx-docs", "fx-plan"],
    "optional": ["fx-tools", "fx-deal"]
  }
}"#;

/// The standard fake kits and [`PLAN`].
static KITS: LazyLock<FakeKitSet> = LazyLock::new(|| {
    let standard = FakeKitSet::standard();
    let mut manifests: Vec<&'static str> = standard.index.iter().map(|(_, body)| *body).collect();
    manifests.push(PLAN_JSON);
    let editions: Vec<(&'static str, &'static str)> = standard
        .editions
        .iter()
        .map(|&(edition, body)| {
            if edition == crate::composition::EDITION_STUDIO {
                (edition, STUDIO_WITH_PLAN)
            } else {
                (edition, body)
            }
        })
        .collect();
    FakeKitSet::new(&manifests, &standard.gears, &editions)
        .with_official(standard.official, standard.official_copies)
});

/// [`KITS`] in place of the built-in kits until the answer is dropped.
fn kits() -> KitSetReset {
    use_kit_set(&KITS)
}

fn port() -> PortModel {
    PortModel {
        installer: installer_over(crate::domain_model::port::in_memory()),
        access: anyone(),
    }
}

fn layer_of(kit: &str, version: &str) -> KitLayer {
    KitLayer {
        kit: kit.into(),
        version: version.into(),
        model: serde_json::to_value(builtin_overlay(kit).expect("a built-in kit with a model"))
            .unwrap(),
    }
}

#[tokio::test]
async fn the_effective_model_shows_a_base_kit_s_layer() {
    let _kits = kits();
    let port = port();
    let model = port
        .effective(&caller(ADMIN, ORG), ORG)
        .await
        .expect("the organization's model reads");
    assert_eq!(model.organization, ORG);
    let version = model
        .kit_version(PLAN)
        .expect("a base kit's layer is carried");
    assert!(!version.is_empty());
    let own: Vec<&str> = model.types_of(PLAN).map(|t| t.id.as_str()).collect();
    assert!(!own.is_empty(), "the kit brings types of its own");
    let project = model.get("project").expect("the core's project");
    assert_eq!(project.layer, Layer::Core);
    assert!(
        project
            .properties
            .iter()
            .any(|p| p.layer.kit() == Some(PLAN)),
        "the kit adds fields to the core's project"
    );
}

#[tokio::test]
async fn the_installed_layer_contributed_again_changes_nothing() {
    let _kits = kits();
    let port = port();
    let ctx = caller(ADMIN, ORG);
    let model = port.effective(&ctx, ORG).await.unwrap();
    let version = model.kit_version(PLAN).unwrap().to_owned();
    let change = port
        .contribute(&ctx, ORG, &layer_of(PLAN, &version))
        .await
        .expect("the installed layer is accepted");
    assert!(change.is_empty(), "the model was in step: {change:?}");
}

#[tokio::test]
async fn another_layer_than_the_installed_one_is_refused() {
    let _kits = kits();
    let port = port();
    let ctx = caller(ADMIN, ORG);
    let version = port
        .effective(&ctx, ORG)
        .await
        .unwrap()
        .kit_version(PLAN)
        .unwrap()
        .to_owned();

    let mut other = layer_of(PLAN, &version);
    other.model["types"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "extra", "label": "Extra"}));
    let refused = port.contribute(&ctx, ORG, &other).await.unwrap_err();
    assert!(
        matches!(refused, Refusal::Precondition(_, _, KIT_LAYER_MISMATCH)),
        "{refused:?}"
    );

    let refused = port
        .contribute(&ctx, ORG, &layer_of(PLAN, "9.9.9"))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, Refusal::Precondition(_, _, KIT_LAYER_MISMATCH)),
        "another version is another layer: {refused:?}"
    );

    let mut unreadable = layer_of(PLAN, &version);
    unreadable.model = json!({"no_such_part": []});
    assert!(matches!(
        port.contribute(&ctx, ORG, &unreadable).await.unwrap_err(),
        Refusal::Invalid(_)
    ));
}

#[tokio::test]
async fn a_kit_that_does_not_apply_contributes_nothing() {
    let _kits = kits();
    let port = port();
    // An opt-in project type: no organization has it unasked.
    let refused = port
        .contribute(&caller(ADMIN, ORG), ORG, &layer_of(DEAL, "0.1.0"))
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, Refusal::KitNotInstalled(k) if k == DEAL),
        "{refused:?}"
    );
}

struct Nobody;

#[async_trait]
impl crate::studio_session::sdk::WorkspaceAccess for Nobody {
    async fn may_reach(&self, _: &SecurityContext, _: Uuid) -> bool {
        false
    }
}

#[tokio::test]
async fn a_caller_who_does_not_reach_the_organization_reads_nothing() {
    let _kits = kits();
    let port = PortModel {
        installer: installer_over(crate::domain_model::port::in_memory()),
        access: crate::org_scope::OrgAccess(Arc::new(Nobody)),
    };
    let stranger = caller(Uuid::from_u128(0x5e), Uuid::from_u128(0x0e));
    assert!(matches!(
        port.effective(&stranger, ORG).await.unwrap_err(),
        Refusal::Answered(_)
    ));
    assert!(matches!(
        port.contribute(&stranger, ORG, &layer_of(PLAN, "0.1.0"))
            .await
            .unwrap_err(),
        Refusal::Answered(_)
    ));
}

#[test]
fn the_marks_of_the_stored_model_read_as_layers() {
    let document = json!({"entities": [
        {"id": "project", "name": "Project", "abstract": false, "meta": {},
         "properties": [
            {"name": "name", "type": "string", "required": true},
            {"name": "phase", "type": "idea | build", "origin": "kit",
             "kit": "planning", "kit_version": "2"},
            {"name": "phase_of", "type": "Phase", "relation": "planning-phase",
             "origin": "kit", "kit": "planning", "kit_version": "2"}
         ]},
        {"id": "planning-phase", "name": "Phase", "extends": null,
         "meta": {"origin": "kit", "kit": "planning", "kit_version": "2",
                  "gts": "gts.cf.studio.kit.planning.phase.v1~"}},
        {"id": "budget", "name": "Budget",
         "meta": {"origin": "gear", "kit": "fx-board"}},
        {"id": "old-thing", "name": "Old",
         "meta": {"origin": "kit", "kit": "gone", "kit_version": "1",
                  "left_by": {"kit": "gone", "version": "1", "at": "2026-12-01"}}},
        {"name": "no id: skipped"}
    ]});
    let kits = BTreeMap::from([("planning".to_owned(), "2".to_owned())]);
    let model = effective_model(ORG, &document, kits);
    let planning = Layer::Kit {
        kit: "planning".into(),
        version: "2".into(),
    };

    assert_eq!(model.types.len(), 4);
    let project = model.get("project").unwrap();
    assert_eq!(project.layer, Layer::Core);
    let kit_props: Vec<&str> = project
        .properties_of(&planning)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(kit_props, ["phase", "phase_of"]);
    assert_eq!(
        project.properties[2].relation.as_deref(),
        Some("planning-phase")
    );
    assert!(project.properties[0].required);

    let phase = model.get("planning-phase").unwrap();
    assert_eq!(phase.layer, planning);
    assert_eq!(
        phase.gts.as_deref(),
        Some("gts.cf.studio.kit.planning.phase.v1~")
    );
    assert_eq!(phase.extends, None);

    let budget = model.get("budget").unwrap();
    assert_eq!(budget.layer, Layer::Core);
    assert_eq!(budget.claimed_by.as_deref(), Some("fx-board"));

    let old = model.get("old-thing").unwrap();
    assert_eq!(old.left_by.as_deref(), Some("gone"));
    assert_eq!(model.types_of("gone").count(), 1);
    assert_eq!(model.kit_version("planning"), Some("2"));
}
