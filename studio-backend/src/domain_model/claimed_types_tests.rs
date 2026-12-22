//! A gear's type a kit claims (ADR-0071 §3): `meta.kit` names the claiming
//! kit, the type is dormant where that kit does not apply and installed again
//! where it does, and the gear keeps writing it either way.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use serde_json::{Value, json};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::kit_overlay::KitOverlay;
use super::ontology::Ontology;
use super::port::{DomainObjects, Objects, OwnedObject, TypeNeed};
use super::service::DomainModelService;
use super::store::InMemoryDomainStore;
use crate::kit_registry::testing::{NOTES, NOTES_GEAR, SHARED, fake_kits};

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(Uuid::from_u128(7))
        .token_scopes(vec!["*".to_string()])
        .build()
        .expect("test security context")
}

/// The documents a fixture kit's gear keeps in the model, as a kit's gear
/// registers its kinds: their type, `fx-note`, is one its kit ([`NOTES`])
/// claims.
static NOTE_KINDS: &[crate::model_metadata::Kind] = &[crate::model_metadata::Kind {
    type_id: "gts.cf.core.am.tenant_metadata.v1~cf.studio.fx_notes.notes.v1~",
    gear: NOTES_GEAR,
    parts: &[crate::model_metadata::Part {
        field: "notes",
        entity: "fx-note",
        name: "Note",
        description: "A note on a project.",
        key: &["id"],
    }],
}];

/// What the fixture kit's gear declares.
fn note_needs() -> Vec<TypeNeed> {
    crate::model_metadata::declared_types(NOTE_KINDS)
        .into_iter()
        .filter(|n| n.declared_by == NOTES_GEAR)
        .collect()
}

fn entity(doc: &Value, id: &str) -> Value {
    doc["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no type {id}"))
}

#[tokio::test]
async fn a_claimed_gear_type_names_its_kit_and_sleeps_without_it() {
    let _kits = fake_kits();
    let service = Arc::new(DomainModelService::new(Arc::new(
        InMemoryDomainStore::default(),
    )));
    let port = Objects(service.clone());
    for need in note_needs() {
        port.ensure_type(&ctx(), &need).await.unwrap();
    }
    let doc = service.ontology_document(&ctx()).await.unwrap();
    let e = entity(&doc, "fx-note");
    assert_eq!(e["meta"]["origin"], "gear");
    assert_eq!(e["meta"]["kit"], NOTES, "the claiming kit");
    assert!(e["meta"]["left_by"].is_null());
    // The kits' reconciliation sees the claiming kit, so it syncs it.
    assert!(
        service
            .kit_models(&ctx())
            .await
            .unwrap()
            .contains_key(NOTES)
    );

    // Uninstalled: dormant, left by its kit, still the gear's.
    let change = service
        .sync_kit_model(&ctx(), NOTES, "", None)
        .await
        .unwrap();
    assert!(change.kept.contains(&"fx-note".to_owned()), "{change:?}");
    let doc = service.ontology_document(&ctx()).await.unwrap();
    let e = entity(&doc, "fx-note");
    assert_eq!(e["meta"]["left_by"]["kit"], NOTES);
    assert!(e["meta"]["kit"].is_null());
    assert_eq!(e["meta"]["held_by"], NOTES_GEAR);
    let installed = Ontology::without_dormant(&doc);
    assert!(
        installed["entities"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["id"] != "fx-note"),
        "a member does not see a dormant type"
    );
    // The gear goes on writing (ADR-0070 §7, decision 7).
    port.put_objects(
        &ctx(),
        "fx-note",
        vec![OwnedObject {
            id: "b-1".into(),
            scope: String::new(),
            payload: json!({}),
        }],
    )
    .await
    .unwrap();
    // A repeated declaration does not wake it up.
    for need in note_needs() {
        port.ensure_type(&ctx(), &need).await.unwrap();
    }
    let again = service.ontology_document(&ctx()).await.unwrap();
    assert_eq!(entity(&again, "fx-note")["meta"]["left_by"]["kit"], NOTES);

    // Installed again: its kit's once more.
    let change = service
        .sync_kit_model(&ctx(), NOTES, "1", Some(&KitOverlay::default()))
        .await
        .unwrap();
    assert!(
        change.updated.contains(&"type fx-note".to_owned()),
        "{change:?}"
    );
    let doc = service.ontology_document(&ctx()).await.unwrap();
    let e = entity(&doc, "fx-note");
    assert_eq!(e["meta"]["kit"], NOTES);
    assert!(e["meta"]["left_by"].is_null());
}

/// What the fixture kit's gear declares for a record people search: a
/// type its kit claims, of a gear another kit ([`SHARED`]) brings too.
fn searchable_note_need() -> TypeNeed {
    TypeNeed {
        declared_by: NOTES_GEAR.into(),
        id: "fx-note".into(),
        name: "Note".into(),
        description: "A note on a project.".into(),
        extends: Some("record".into()),
        bucket: Some("content".into()),
        fields: vec![("title".into(), "string".into(), "What it is called".into())],
        relations: Vec::new(),
        held_by: Some(NOTES_GEAR.into()),
        searchable: true,
    }
}

/// ADR-0074 as amended: a claimed type's records are the claiming kit's.
/// Uninstalling it leaves them dormant, kept and readable; uninstalling
/// another kit, even one that brings the same gear, does not touch them.
#[tokio::test]
async fn claimed_records_sleep_with_their_kit_and_stay_readable() {
    let _kits = fake_kits();
    let service = Arc::new(DomainModelService::new(Arc::new(
        InMemoryDomainStore::default(),
    )));
    let port = Objects(service.clone());
    port.ensure_type(&ctx(), &searchable_note_need())
        .await
        .unwrap();
    let doc = service.ontology_document(&ctx()).await.unwrap();
    assert_eq!(entity(&doc, "fx-note")["meta"]["kit"], NOTES);
    port.put_objects(
        &ctx(),
        "fx-note",
        vec![OwnedObject {
            id: "d-1".into(),
            scope: String::new(),
            payload: json!({"title": "auth → authn-resolver"}),
        }],
    )
    .await
    .unwrap();

    // The other kit uninstalled: the records are not its own.
    service
        .sync_kit_model(&ctx(), SHARED, "", None)
        .await
        .unwrap();
    let doc = service.ontology_document(&ctx()).await.unwrap();
    assert!(entity(&doc, "fx-note")["meta"]["left_by"].is_null());

    // The claiming kit uninstalled: dormant, and the rows are still there.
    service
        .sync_kit_model(&ctx(), NOTES, "", None)
        .await
        .unwrap();
    let doc = service.ontology_document(&ctx()).await.unwrap();
    assert_eq!(entity(&doc, "fx-note")["meta"]["left_by"]["kit"], NOTES);
    let kept = port.list(&ctx(), "fx-note").await.unwrap();
    assert_eq!(kept.len(), 1, "the records outlive the kit");
    assert_eq!(kept[0].payload["title"], "auth → authn-resolver");

    // Installed again: its kit's once more, the same rows.
    service
        .sync_kit_model(&ctx(), NOTES, "1", Some(&KitOverlay::default()))
        .await
        .unwrap();
    let doc = service.ontology_document(&ctx()).await.unwrap();
    assert_eq!(entity(&doc, "fx-note")["meta"]["kit"], NOTES);
    assert_eq!(port.list(&ctx(), "fx-note").await.unwrap().len(), 1);
}
