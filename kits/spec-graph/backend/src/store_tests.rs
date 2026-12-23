//! The settings over PostgreSQL ([`crate::test_pg`]), migrated as the gear
//! migrates them.

use spec_graph_engine::rules::{Answer, Origin};
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};

use super::*;

pub(crate) async fn store() -> Store {
    let dsn = crate::test_pg::fresh_database("spec_graph").await;
    let conn = connect_db(&dsn, ConnectOpts::default()).await.unwrap();
    run_migrations_for_testing(&conn, migrations::Migrator::migrations())
        .await
        .unwrap();
    Store::new(DBProvider::<anyhow::Error>::new(conn).db())
}

fn settings(scope: &str) -> Settings {
    Settings {
        source: "shop".into(),
        clone_path: "/studio-git/v1/workspaces/w/sources/shop".into(),
        branch: "main".into(),
        scope: scope.into(),
        profile: json!({}),
        ..Settings::default()
    }
}

fn label(fingerprint: &str, verdict: Answer) -> Label {
    Label {
        fingerprint: fingerprint.into(),
        rule: "link.resolves".into(),
        verdict,
        note: String::new(),
        by: Some("somebody".into()),
        at: Some("2026-12-23T09:00:00Z".into()),
        from: Origin::Service,
    }
}

fn dismissal(fingerprint: &str) -> Dismissal {
    Dismissal {
        fingerprint: fingerprint.into(),
        reason: "meant".into(),
        by: None,
        at: None,
        from: Origin::Service,
    }
}

#[tokio::test]
async fn a_new_set_up_keeps_the_profile_the_rules_and_the_trace() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    assert_eq!(store.settings(project).await.unwrap(), None);
    store.register(project, &settings("docs")).await.unwrap();
    let profile = json!({"anchors": "github"});
    let rules = vec![json!({"rule": "link.resolves", "gate": "advise"})];
    let trace = json!({"mode": "none"});
    store.set_profile(project, &profile).await.unwrap();
    store.set_rules(project, &rules).await.unwrap();
    store.keep_trace(project, &trace).await.unwrap();
    store.register(project, &settings("other")).await.unwrap();
    let expected = Settings {
        profile,
        rules,
        trace: Some(trace),
        ..settings("other")
    };
    assert_eq!(store.settings(project).await.unwrap(), Some(expected));
    let another = Uuid::from_u128(2);
    assert_eq!(store.settings(another).await.unwrap(), None);
}

#[tokio::test]
async fn a_label_and_a_dismissal_of_one_finding_are_both_kept() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    store
        .label(project, &label("one", Answer::Real))
        .await
        .unwrap();
    store.dismiss(project, &dismissal("one")).await.unwrap();
    store
        .label(project, &label("one", Answer::Not))
        .await
        .unwrap();
    let decided = store.decided(project).await.unwrap();
    assert_eq!(decided.labels["one"], label("one", Answer::Not));
    assert_eq!(decided.dismissed["one"], dismissal("one"));
    let another = store.decided(Uuid::from_u128(2)).await.unwrap();
    assert_eq!(another, Decided::default());
}

#[tokio::test]
async fn a_decision_changed_while_it_was_sent_is_sent_again() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    store
        .label(project, &label("one", Answer::Real))
        .await
        .unwrap();
    let read = store.unsent(project).await.unwrap();
    store
        .label(project, &label("one", Answer::Not))
        .await
        .unwrap();
    store.sent(project, &read[0]).await.unwrap();
    let again = store.unsent(project).await.unwrap();
    assert_eq!(again[0].label.as_ref().unwrap()["verdict"], json!("not"));
    store.sent(project, &again[0]).await.unwrap();
    assert_eq!(store.unsent(project).await.unwrap(), []);
}

#[tokio::test]
async fn what_the_service_kept_is_taken_over_once() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    let mut decided = Decided::default();
    decided
        .labels
        .insert("one".into(), label("one", Answer::Real));
    decided.dismissed.insert("two".into(), dismissal("two"));
    let theirs = Settings {
        rules: vec![json!({"rule": "id.unique", "enabled": false})],
        ..settings("theirs")
    };
    store.adopt(project, &theirs, &decided).await.unwrap();
    assert_eq!(store.settings(project).await.unwrap(), Some(theirs.clone()));
    assert_eq!(store.decided(project).await.unwrap(), decided);
    assert_eq!(store.unsent(project).await.unwrap(), []);
    // what is here wins
    store
        .label(project, &label("one", Answer::Not))
        .await
        .unwrap();
    store
        .adopt(project, &settings("again"), &decided)
        .await
        .unwrap();
    assert_eq!(store.settings(project).await.unwrap(), Some(theirs));
    let labels = store.decided(project).await.unwrap().labels;
    assert_eq!(labels["one"].verdict, Answer::Not);
}

#[tokio::test]
async fn a_branch_keeps_its_latest_review() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    let at = |s: i64| OffsetDateTime::from_unix_timestamp(s).unwrap();
    for (head, when, record) in [("a", 1, 1), ("b", 2, 2), ("a", 3, 3)] {
        store
            .keep_review(project, head, at(when), json!(record))
            .await
            .unwrap();
    }
    assert_eq!(store.reviews(project).await.unwrap(), [json!(3), json!(2)]);
}
