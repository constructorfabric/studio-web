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

fn job(name: &str, key: Option<&str>) -> NewRun {
    NewRun {
        job: name.into(),
        params: json!({}),
        model: "acme/m-1".into(),
        asked_by: Uuid::nil(),
        idempotency_key: key.map(str::to_owned),
    }
}

#[tokio::test]
async fn runs_wait_in_line_and_end_once() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    let (first, new) = store
        .add_run(project, job("index", Some("k")))
        .await
        .unwrap();
    assert!(new);
    let (same, new) = store
        .add_run(project, job("index", Some("k")))
        .await
        .unwrap();
    assert_eq!((same.id, new), (first.id, false));
    let (second, _) = store
        .add_run(project, job("realization", None))
        .await
        .unwrap();
    let (_, new) = store
        .add_run(project, job("realization", None))
        .await
        .unwrap();
    assert!(new, "without a key each is a run of its own");
    let going = store.going(project).await.unwrap();
    assert_eq!((going[0].id, going[1].id), (first.id, second.id));
    assert_eq!(store.going(Uuid::from_u128(2)).await.unwrap(), []);

    store.start_run(project, first.id).await.unwrap();
    let at = json!({"stage": "facts"});
    let on = store
        .beat(project, first.id, Some(at.clone()), Some("abc".into()))
        .await;
    assert!(on.unwrap());
    // what is not told stays
    assert!(store.beat(project, first.id, None, None).await.unwrap());
    let run = store.run(project, first.id).await.unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.progress), ("running", Some(at)));
    assert_eq!(run.revision.as_deref(), Some("abc"));

    store.cancel_run(project, first.id).await.unwrap();
    assert!(!store.beat(project, first.id, None, None).await.unwrap());
    let end = |state, result| store.finish_run(project, first.id, state, result, None);
    end("cancelled", None).await.unwrap();
    end("succeeded", Some(json!(1))).await.unwrap();
    let run = store.run(project, first.id).await.unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.result), ("cancelled", None));
    let going = store.going(project).await.unwrap();
    assert_eq!(going[0].id, second.id);
    let listed = store.runs(project, Some("index"), 10).await.unwrap();
    assert_eq!(listed.len(), 1);
}

#[tokio::test]
async fn a_run_without_a_sign_of_life_was_interrupted() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    let (run, _) = store.add_run(project, job("index", None)).await.unwrap();
    let conn = store.db.conn().unwrap();
    runs::Entity::update_many()
        .secure()
        .scope_with(&AccessScope::for_tenant(project))
        .col_expr(
            runs::Column::Beat,
            Expr::value(OffsetDateTime::now_utc() - SILENT * 2),
        )
        .exec(&conn)
        .await
        .unwrap();
    assert_eq!(store.going(project).await.unwrap(), []);
    let run = store.run(project, run.id).await.unwrap().unwrap();
    assert_eq!(run.state, "interrupted");
    assert!(run.error.is_some());
    assert!(!store.beat(project, run.id, None, None).await.unwrap());
}

#[tokio::test]
async fn answers_and_vectors_are_kept_for_their_project() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    let another = Uuid::from_u128(2);
    assert_eq!(store.answer(project, "q").await.unwrap(), None);
    for said in ["one", "two"] {
        store.keep_answer(project, "q", said, "m-1").await.unwrap();
    }
    let kept = store.answer(project, "q").await.unwrap();
    assert_eq!(kept, Some(("two".into(), "m-1".into())));
    assert_eq!(store.answer(another, "q").await.unwrap(), None);

    let made: Vec<(String, Vec<f32>)> = (0_u8..=200)
        .map(|n| (n.to_string(), vec![f32::from(n), -0.5]))
        .collect();
    store.keep_vectors(project, "s", &made).await.unwrap();
    store.keep_vectors(project, "s", &made[..1]).await.unwrap();
    let ids = ["7".to_owned(), "none".to_owned()];
    let found = store.vectors(project, "s", &ids).await.unwrap();
    assert_eq!(found, HashMap::from([("7".into(), vec![7.0, -0.5])]));
    assert!(store.vectors(project, "t", &ids).await.unwrap().is_empty());
    // nothing of it is old yet
    store.forget(project).await.unwrap();
    assert!(store.answer(project, "q").await.unwrap().is_some());
}

#[tokio::test]
async fn a_decision_is_taken_back_with_its_label() {
    let (store, project) = (store().await, Uuid::from_u128(1));
    let another = Uuid::from_u128(2);
    for p in [project, another] {
        store.label(p, &label("f1", Answer::Not)).await.unwrap();
        store.dismiss(p, &dismissal("f1")).await.unwrap();
    }
    store.dismiss(project, &dismissal("f2")).await.unwrap();
    store
        .label(project, &label("f2", Answer::Real))
        .await
        .unwrap();
    store.show_again(project, "f2").await.unwrap();
    store.undecide(project, "f1").await.unwrap();
    let own = store.decided(project).await.unwrap();
    assert!(own.dismissed.is_empty());
    assert_eq!(own.labels.keys().collect::<Vec<_>>(), ["f2"]);
    let theirs = store.decided(another).await.unwrap();
    assert_eq!((theirs.labels.len(), theirs.dismissed.len()), (1, 1));
}
