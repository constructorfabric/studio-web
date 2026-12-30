//! Source languages: what the route answers, the project's sum, and the
//! store against Postgres.

use serde_json::json;
use tokio::sync::OnceCell;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};
use uuid::Uuid;

use super::super::migrations::Migrator;
use super::*;

const API: &str = "https://github.com/acme/api.git";
const WEB: &str = "https://github.com/acme/web.git";

fn sources() -> Vec<studio_kit_ports::sources::ProjectSource> {
    studio_kit_ports::sources::parse(&json!({ "sources": [
        { "full_path": "acme/api", "clone_url": API },
        { "full_path": "acme/web", "clone_url": WEB },
    ]}))
}

fn share(name: &str, kind: LanguageKind, bytes: u64, files: u32, share: f64) -> LanguageShare {
    LanguageShare {
        name: name.to_owned(),
        kind,
        bytes,
        files,
        share,
    }
}

fn api_counted() -> StoredLanguages {
    StoredLanguages {
        repository: "github.com/acme/api".to_owned(),
        commit: "a".repeat(40),
        computed_at_ms: 1_700_000_000_000,
        languages: vec![
            share("C#", LanguageKind::Programming, 750, 3, 0.75),
            share("JSON", LanguageKind::Data, 250, 2, 0.25),
        ],
    }
}

#[test]
fn the_list_serializes_as_the_contract_says() {
    let list = list_of(&sources(), &[Some(api_counted()), None]);
    let got = serde_json::to_value(&list).expect("serialize");
    assert_eq!(
        got,
        json!({
            "items": [
                {
                    "clone_url": API,
                    "full_path": "acme/api",
                    "state": "counted",
                    "commit": "a".repeat(40),
                    "computed_at": "2023-11-14T22:13:20Z",
                    "total_bytes": 1000,
                    "languages": [
                        { "name": "C#", "kind": "programming", "bytes": 750, "files": 3, "share": 0.75 },
                        { "name": "JSON", "kind": "data", "bytes": 250, "files": 2, "share": 0.25 },
                    ],
                },
                {
                    "clone_url": WEB,
                    "full_path": "acme/web",
                    "state": "never",
                    "commit": null,
                    "computed_at": null,
                    "total_bytes": 0,
                    "languages": [],
                },
            ],
            "total": 2,
            "project": { "languages": [
                { "name": "C#", "kind": "programming", "bytes": 750, "files": 3, "share": 0.75 },
                { "name": "JSON", "kind": "data", "bytes": 250, "files": 2, "share": 0.25 },
            ] },
        })
    );
}

#[test]
fn the_project_sums_its_sources() {
    let api = [
        share("C#", LanguageKind::Programming, 600, 3, 0.6),
        share("JSON", LanguageKind::Data, 400, 2, 0.4),
    ];
    let web = [
        share("TypeScript", LanguageKind::Programming, 700, 7, 0.7),
        share("JSON", LanguageKind::Data, 300, 1, 0.3),
    ];
    let sum = aggregate([api.as_slice(), web.as_slice()]);
    let names: Vec<&str> = sum.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["JSON", "TypeScript", "C#"]);
    assert_eq!(sum[0].bytes, 700);
    assert_eq!(sum[0].files, 3);
    assert!((sum[0].share - 0.35).abs() < 1e-9);
    assert!((sum[2].share - 0.3).abs() < 1e-9);
    assert!(aggregate(std::iter::empty()).is_empty());
}

#[test]
fn a_stored_row_round_trips_through_json() {
    let langs = api_counted().languages;
    let value = serde_json::to_value(&langs).expect("to json");
    assert_eq!(value[0]["kind"], "programming");
    let back: Vec<LanguageShare> = serde_json::from_value(value).expect("from json");
    assert_eq!(back, langs);
}

/// A database of this suite's own, migrated once (`crate::test_pg`).
static MIGRATED: OnceCell<String> = OnceCell::const_new();

async fn store() -> SourceLanguagesStore {
    let dsn = MIGRATED
        .get_or_init(|| async {
            crate::test_pg::migrated_database("source_languages", |dsn| async move {
                let conn = connect_db(&dsn, ConnectOpts::default())
                    .await
                    .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
                run_migrations_for_testing(&conn, Migrator::migrations())
                    .await
                    .expect("run migrations");
            })
            .await
        })
        .await;
    let conn = connect_db(dsn, ConnectOpts::default())
        .await
        .expect("connect");
    SourceLanguagesStore::new(DBProvider::<anyhow::Error>::new(conn).db())
}

/// Counted once per commit: the same commit is not recounted, another one
/// replaces the row.
#[tokio::test]
async fn a_source_is_counted_once_per_commit() {
    use std::process::Command;
    let dir = std::env::temp_dir().join(format!("source-languages-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let sh = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .status()
            .expect("git")
            .success();
        assert!(ok, "git {args:?}");
    };
    sh(&["init", "--quiet"]);
    std::fs::write(dir.join("main.go"), "package main\n").expect("write");
    sh(&["add", "-A"]);
    sh(&["commit", "--quiet", "-m", "one"]);
    let first = studio_kit_ports::git_checkout::head_commit(&dir).expect("head");

    let store = store().await;
    let project = Uuid::new_v4();
    let counted = store
        .refresh(project, API, dir.clone(), first.clone(), None)
        .await
        .expect("refresh")
        .expect("counted");
    assert_eq!(counted.repository, "github.com/acme/api");
    assert_eq!(counted.languages[0].name, "Go");
    let stored = store.of_project(project).await.expect("read");
    assert_eq!(stored, vec![counted.clone()]);

    // The same commit: what is known is answered, nothing recounted.
    let mut known = counted.clone();
    known.languages.clear();
    let again = store
        .refresh(project, API, dir.clone(), first.clone(), Some(&known))
        .await
        .expect("refresh")
        .expect("known");
    assert!(again.languages.is_empty());

    // A new commit replaces the row.
    std::fs::write(dir.join("app.py"), "print(1)\n".repeat(10)).expect("write");
    sh(&["add", "-A"]);
    sh(&["commit", "--quiet", "-m", "two"]);
    let second = studio_kit_ports::git_checkout::head_commit(&dir).expect("head");
    store
        .refresh_after_sync(project, API, dir.clone(), second.clone())
        .await
        .expect("after sync");
    let stored = store.of_project(project).await.expect("read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].commit, second);
    assert_eq!(stored[0].languages[0].name, "Python");

    // Another project sees none of it.
    assert!(
        store
            .of_project(Uuid::new_v4())
            .await
            .expect("read")
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(&dir);
}
