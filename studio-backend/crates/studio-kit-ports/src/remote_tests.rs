//! The remote ports against Studio's routes over a test's own ports
//! (`runtime_api_tests.rs`), and against a Studio that answers wrong.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::Router;
use axum::routing::get;
use serde_json::json;

use super::*;
use crate::reach::tests::voucher;
use crate::runtime_api::tests::{
    Fake, GEAR_TOKEN, KIT, MEMBER, ORG, PROJECT, STRANGER, caller, studio,
};

/// A file holding `token`, as a gear's projected token is mounted.
fn token_file(token: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("kit-gear-token-{}", Uuid::new_v4()));
    std::fs::write(&path, format!("{token}\n")).unwrap();
    path
}

fn api(url: &str, token: &str) -> StudioApi {
    StudioApi::new(&RemoteConfig::new(
        url,
        GearTokenSource::File(token_file(token)),
    ))
    .unwrap()
}

async fn ports(fake: Arc<Fake>) -> (RemoteObjects, RemoteAccess) {
    let url = studio(fake).await;
    let api = api(&url, GEAR_TOKEN);
    (
        RemoteObjects::new(api.clone(), voucher()),
        RemoteAccess::new(api, voucher()),
    )
}

#[tokio::test]
async fn a_proof_is_made_for_what_studio_confirmed_only() {
    let (_, access) = ports(Arc::new(Fake::applying())).await;
    let reached = access.reached(&caller(MEMBER), PROJECT).await.unwrap();
    assert_eq!(reached.tenant(), PROJECT);
    assert_eq!(reached.caller().subject_id(), MEMBER);
    assert_eq!(
        reached.acting().subject_tenant_id(),
        PROJECT,
        "the caller acts in the tenant Studio confirmed"
    );

    let refused = access
        .reached(&caller(STRANGER), PROJECT)
        .await
        .unwrap_err();
    assert!(
        matches!(refused, NotReached::Refused(t) if t == PROJECT),
        "{refused:?}"
    );
    let error = ProjectAccess::reach(&access, &caller(STRANGER), PROJECT)
        .await
        .unwrap_err();
    assert_eq!(
        error.status_code(),
        404,
        "not yours and not there are one answer"
    );
}

#[tokio::test]
async fn a_caller_without_a_token_reaches_nothing() {
    let (_, access) = ports(Arc::new(Fake::applying())).await;
    let anonymous = SecurityContext::builder()
        .subject_id(MEMBER)
        .subject_type("user")
        .subject_tenant_id(ORG)
        .build()
        .unwrap();
    let refused = access.reached(&anonymous, PROJECT).await.unwrap_err();
    assert!(matches!(refused, NotReached::Refused(_)), "{refused:?}");
}

#[tokio::test]
async fn a_gear_without_its_own_token_is_unavailable_and_another_gear_s_is_refused() {
    let url = studio(Arc::new(Fake::applying())).await;
    let missing = RemoteAccess::new(
        StudioApi::new(&RemoteConfig::new(
            url.as_str(),
            GearTokenSource::File(std::env::temp_dir().join(format!("none-{}", Uuid::new_v4()))),
        ))
        .unwrap(),
        voucher(),
    );
    let unavailable = missing.reached(&caller(MEMBER), PROJECT).await.unwrap_err();
    assert!(
        matches!(unavailable, NotReached::Unavailable(_)),
        "{unavailable:?}"
    );

    let other = RemoteAccess::new(api(&url, "not-a-gear-studio-knows"), voucher());
    let refused = other.reached(&caller(MEMBER), PROJECT).await.unwrap_err();
    assert!(matches!(refused, NotReached::Refused(_)), "{refused:?}");
}

/// A Studio whose reach route answers 200 for another tenant: what a proof
/// is never made from.
async fn studio_answering(tenant: Uuid, subject: Uuid) -> String {
    let router = Router::new().route(
        crate::runtime_api::REACH_PATH,
        get(move || async move {
            axum::Json(json!({
                "tenant_id": tenant.to_string(),
                "subject_id": subject.to_string(),
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{address}")
}

#[tokio::test]
async fn an_answer_about_another_tenant_or_subject_makes_no_proof() {
    for (tenant, subject) in [(ORG, MEMBER), (PROJECT, STRANGER)] {
        let url = studio_answering(tenant, subject).await;
        let access = RemoteAccess::new(api(&url, GEAR_TOKEN), voucher());
        let refused = access.reached(&caller(MEMBER), PROJECT).await.unwrap_err();
        assert!(matches!(refused, NotReached::Unavailable(_)), "{refused:?}");
    }
}

#[tokio::test]
async fn the_kit_s_state_is_read_and_written_through_studio() {
    let fake = Arc::new(Fake::applying());
    let (objects, _) = ports(Arc::clone(&fake)).await;
    let member = caller(MEMBER);
    let scope = objects
        .applies(&member, PROJECT, KIT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(scope.organization(), ORG);
    assert_eq!(scope.project(), PROJECT);
    assert_eq!(
        scope.caller().subject_tenant_id(),
        ORG,
        "acting in the organization"
    );

    assert_eq!(objects.project_object(&scope).await.unwrap(), None);
    let project = json!({ "tenant_id": PROJECT.to_string(), "phase": "idea" });
    objects
        .put_project_object(&scope, project.clone())
        .await
        .unwrap();
    assert_eq!(objects.project_object(&scope).await.unwrap(), Some(project));

    objects
        .upsert(&scope, "risk", "r1", json!({ "title": "late" }))
        .await
        .unwrap();
    let listed = objects.list(&scope, "risk").await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].instance_id, "risk/r1");
    objects.delete(&scope, "risk/r1").await.unwrap();
    assert!(objects.list(&scope, "risk").await.unwrap().is_empty());
    let gone = objects.delete(&scope, "risk/r1").await.unwrap_err();
    assert_eq!(refused(gone).status_code(), 404);
}

#[tokio::test]
async fn an_organization_s_projects_are_read_as_the_caller_reaching_it() {
    let fake = Arc::new(Fake::applying());
    *fake.project.lock().unwrap() =
        Some(json!({ "tenant_id": PROJECT.to_string(), "phase": "build" }));
    let (objects, access) = ports(Arc::clone(&fake)).await;
    let org = access.reached(&caller(MEMBER), ORG).await.unwrap();
    let rows = objects
        .projects_where(&org, KIT, "phase", &["build".to_owned(), "idea".to_owned()])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rows.len(), 1);
    let none = objects
        .projects_where(&org, KIT, "phase", &["idea".to_owned()])
        .await
        .unwrap()
        .unwrap();
    assert!(none.is_empty());
    let comma = objects
        .projects_where(&org, KIT, "phase", &["a,b".to_owned()])
        .await
        .unwrap_err();
    assert!(matches!(comma, Refusal::Invalid(_)), "{comma:?}");

    fake.applies.store(false, Ordering::SeqCst);
    let off = objects
        .projects_where(&org, KIT, "phase", &["build".to_owned()])
        .await
        .unwrap();
    assert_eq!(off, None);
}

#[tokio::test]
async fn studio_s_refusals_come_back_as_the_port_s() {
    let fake = Arc::new(Fake {
        refuse_writes: true,
        ..Fake::applying()
    });
    let (objects, _) = ports(Arc::clone(&fake)).await;
    let scope = objects
        .applies(&caller(MEMBER), PROJECT, KIT)
        .await
        .unwrap()
        .unwrap();
    let write = objects
        .put_project_object(&scope, json!({}))
        .await
        .unwrap_err();
    assert!(
        matches!(write, Refusal::Forbidden(DOMAIN_EDIT_REQUIRED)),
        "{write:?}"
    );

    fake.applies.store(false, Ordering::SeqCst);
    assert!(
        objects
            .applies(&caller(MEMBER), PROJECT, KIT)
            .await
            .unwrap()
            .is_none()
    );
    // A scope from before the kit went away: Studio checks again.
    let stale = objects.project_object(&scope).await.unwrap_err();
    assert!(
        matches!(&stale, Refusal::KitNotInstalled(k) if k == KIT),
        "{stale:?}"
    );

    // A stranger's scope cannot be had, and Studio's 404 stays a 404.
    let stranger = objects
        .applies(&caller(STRANGER), PROJECT, KIT)
        .await
        .unwrap_err();
    assert_eq!(refused(stranger).status_code(), 404);
}

#[tokio::test]
async fn studio_unreachable_is_unavailable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let objects = RemoteObjects::new(api(&format!("http://{address}"), GEAR_TOKEN), voucher());
    let error = objects
        .applies(&caller(MEMBER), PROJECT, KIT)
        .await
        .unwrap_err();
    assert_eq!(refused(error).status_code(), 503);
}

#[test]
fn a_kit_not_installed_is_answered_as_studio_answers_it() {
    let error = refused(Refusal::KitNotInstalled(KIT.to_owned()));
    assert_eq!(error.status_code(), 400);
    let problem = serde_json::to_value(Problem::from(error)).unwrap();
    assert_eq!(
        problem["context"]["violations"][0]["type"],
        KIT_NOT_INSTALLED
    );
    assert_eq!(problem["context"]["violations"][0]["subject"], KIT);
}

#[test]
fn the_api_url_is_http_with_a_host() {
    for bad in ["", "studio", "ftp://studio/cf", "http://"] {
        assert!(
            StudioApi::new(&RemoteConfig::new(
                bad,
                GearTokenSource::Env("UNSET".into())
            ))
            .is_err(),
            "{bad}"
        );
    }
    let api = StudioApi::new(&RemoteConfig::new(
        "http://studio:8080/cf/",
        GearTokenSource::Env("UNSET".into()),
    ))
    .unwrap();
    assert_eq!(api.base, "http://studio:8080/cf");
}

#[test]
fn the_gear_s_token_is_read_from_its_file_and_kept_when_a_read_fails() {
    let path = token_file("first");
    let token = GearToken::new(GearTokenSource::File(path.clone()));
    assert_eq!(token.current().unwrap(), "first");
    std::fs::remove_file(&path).unwrap();
    // Read again once the minute is up: the file is gone, the token stays.
    token.read.lock().unwrap().as_mut().unwrap().0 = Instant::now() - REREAD;
    assert_eq!(token.current().unwrap(), "first");
    let none = GearToken::new(GearTokenSource::File(path));
    assert!(none.current().is_err());
}
