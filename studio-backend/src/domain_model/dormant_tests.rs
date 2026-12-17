//! One dormant refusal across every write path (ADR-0070 Amendment 1,
//! #1203): the generic object writes, a gear's trusted writes on a person's
//! behalf, the model's field edits, and the REST answer every gear gives for
//! it. A gear acting as itself, or one holding the type, keeps writing.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::IntoResponse;
use http_body_util::BodyExt;
use serde_json::json;
use studio_kit_ports::model::{DOMAIN_TYPE_DORMANT, DOMAIN_TYPE_NOT_INSTALLED, TypeAbsence};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::ontology::{FieldEdit, FieldSpec};
use super::port::{
    DomainObjects, Objects, OwnedObject, absence_problem, as_gear, is_refusal, type_absence,
};
use super::service::{DomainModelService, WriteOptions};
use super::store::InMemoryDomainStore;
use super::validate::ValidateMode;

const KIT: &str = "team-notes";
const NOTE: &str = "team-notes-note";

fn person() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(Uuid::from_u128(7))
        .token_scopes(vec!["*".to_string()])
        .build()
        .expect("test security context")
}

fn dormant(e: &anyhow::Error) -> bool {
    matches!(type_absence(e), Some(TypeAbsence::Dormant { entity, kit }) if entity == NOTE && kit == KIT)
}

fn one(id: &str) -> Vec<OwnedObject> {
    vec![OwnedObject {
        id: id.to_owned(),
        scope: String::new(),
        payload: json!({"text": id}),
    }]
}

/// An organization whose model kept `team-notes-note` dormant: the kit was
/// installed, a note written, and the kit uninstalled.
async fn left_by_its_kit() -> Arc<DomainModelService> {
    let service = Arc::new(DomainModelService::new(Arc::new(
        InMemoryDomainStore::default(),
    )));
    let notes = serde_json::from_value(json!({
        "types": [{"name": "note", "fields": [{"name": "text", "type": "string"}]}]
    }))
    .unwrap();
    service
        .sync_kit_model(&person(), KIT, "1", Some(&notes))
        .await
        .unwrap();
    let options = WriteOptions {
        validate: ValidateMode::Off,
        ..Default::default()
    };
    service
        .create_object(&person(), NOTE, "n1", options, json!({"text": "kept"}))
        .await
        .unwrap();
    let gone = service
        .sync_kit_model(&person(), KIT, "1", None)
        .await
        .unwrap();
    assert_eq!(gone.kept, [NOTE.to_owned()]);
    service
}

#[tokio::test]
async fn a_gears_write_on_a_persons_behalf_is_refused_as_the_object_routes_refuse_it() {
    let service = left_by_its_kit().await;
    let port = Objects(service.clone());

    let refused = port
        .put_objects(&person(), NOTE, one("n2"))
        .await
        .unwrap_err();
    assert!(dormant(&refused), "{refused:#}");
    assert!(is_refusal(&refused));
    let refused = port
        .check_put(&person(), NOTE, &[String::new()])
        .await
        .unwrap_err();
    assert!(dormant(&refused), "{refused:#}");
    let refused = port
        .claim(&person(), NOTE, "n3", json!({}))
        .await
        .unwrap_err();
    assert!(dormant(&refused), "{refused:#}");
    let refused = port
        .remove_objects(&person(), NOTE, vec!["n1".into()])
        .await
        .unwrap_err();
    assert!(dormant(&refused), "{refused:#}");
    // The port's generic writes: the same refusal.
    let refused = port
        .upsert_in(
            &person(),
            NOTE,
            "n4",
            &Uuid::from_u128(9).to_string(),
            json!({}),
        )
        .await
        .unwrap_err();
    assert!(dormant(&refused), "{refused:#}");

    // A gear acting as itself keeps writing: its sync is not the kit's.
    let gear = as_gear(&person()).unwrap();
    assert_eq!(port.put_objects(&gear, NOTE, one("n2")).await.unwrap(), 1);
    assert!(port.claim(&gear, NOTE, "n3", json!({})).await.unwrap());
    assert_eq!(
        port.remove_objects(&gear, NOTE, vec!["n2".into()])
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn a_dormant_type_takes_no_field_edits_and_reinstalling_takes_them_again() {
    let service = left_by_its_kit().await;
    let field = || FieldSpec {
        name: "due".into(),
        type_name: "date?".into(),
        description: None,
        required: false,
    };
    let refused = service
        .add_field(&person(), NOTE, field())
        .await
        .unwrap_err();
    assert!(dormant(&refused), "{refused:#}");
    let rename = || FieldEdit {
        rename_to: Some("body".into()),
        type_name: None,
        required: None,
        description: None,
    };
    let refused = service
        .edit_field(&person(), NOTE, "text", rename(), true)
        .await
        .unwrap_err();
    assert!(dormant(&refused), "{refused:#}");

    let notes = serde_json::from_value(json!({
        "types": [{"name": "note", "fields": [{"name": "text", "type": "string"}]}]
    }))
    .unwrap();
    service
        .sync_kit_model(&person(), KIT, "1", Some(&notes))
        .await
        .unwrap();
    service.add_field(&person(), NOTE, field()).await.unwrap();
}

#[tokio::test]
async fn a_type_whose_kit_is_not_installed_is_named_with_its_kit_not_unknown() {
    let service = DomainModelService::new(Arc::new(InMemoryDomainStore::default()));
    // `check` moved to project-tests, which this organization has not installed.
    let Some(kit) = service.absent_kit(&person(), "check").await.unwrap() else {
        panic!("`check` is in a fresh organization's model");
    };
    let options = WriteOptions {
        validate: ValidateMode::Off,
        ..Default::default()
    };
    let refused = service
        .create_object(&person(), "check", "c1", options, json!({}))
        .await
        .unwrap_err();
    assert!(
        matches!(type_absence(&refused), Some(TypeAbsence::NotInstalled { entity, kit: k }) if entity == "check" && *k == kit),
        "{refused:#}"
    );
    // A name nothing brings is still unknown.
    let options = WriteOptions {
        validate: ValidateMode::Off,
        ..Default::default()
    };
    let unknown = service
        .create_object(&person(), "no-such-type", "x", options, json!({}))
        .await
        .unwrap_err();
    assert!(type_absence(&unknown).is_none(), "{unknown:#}");
}

#[tokio::test]
async fn every_gear_answers_the_absence_as_the_domain_model_does() {
    let answer = |a: TypeAbsence| async move {
        let response = absence_problem(&a).into_response();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&body).into_owned())
    };
    let (status, body) = answer(TypeAbsence::Dormant {
        entity: NOTE.into(),
        kit: KIT.into(),
    })
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body.contains(DOMAIN_TYPE_DORMANT) && body.contains(KIT),
        "{body}"
    );
    let (status, body) = answer(TypeAbsence::NotInstalled {
        entity: NOTE.into(),
        kit: KIT.into(),
    })
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(
        body.contains(&format!("{DOMAIN_TYPE_NOT_INSTALLED}:{KIT}")),
        "{body}"
    );
}
