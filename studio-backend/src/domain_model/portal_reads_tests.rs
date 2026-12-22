//! What the portal's reads cost the read model (studio-web#1077), measured
//! on the engine the assembly runs: statements per call and the rows they
//! return ([`crate::test_sql`]), on an organization of realistic shape.
//!
//! The projects table's rows (`GET /studio-organizations/v1/rollups`, and the
//! Overview built from them) fold each project's findings, comments, pull
//! requests and repositories into a count, a sparkline and one line. Read
//! whole, that was every such object of every project, several thousand rows
//! per request; read as the fold uses them, it is the few that count.
//!
//! A project's Activity feed (`GET /studio-artifact-ingest/v1/activity`) was
//! every finding and comment the project ever had, and every pull request,
//! issue and repository to name what the comments are on; it is now read a
//! page at a time, and a page reads about the page.

use std::sync::Arc;

use serde_json::{Value, json};
use toolkit::client_hub::ClientHub;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::super::migrations::Migrator;
use super::super::port::{KitObjectsPort, Objects};
use super::super::service::DomainModelService;
use super::super::store::{DomainStore, InMemoryDomainStore};
use super::{DomainMirror, FillState, IndexedDomainStore, fill_tenant};
use crate::test_sql::Recorder;

/// An organization of the shape the slow stand had: 19 projects in three
/// workspaces, each with a repository and a history of pull requests,
/// comments and findings, most of it long past.
const PROJECTS: usize = 19;
const PULLS: usize = 120;
const COMMENTS: usize = 200;
const FINDINGS: usize = 40;

fn ctx_in(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_string()])
        .build()
        .expect("test security context")
}

fn days_ago(days: usize, hours: usize) -> String {
    let at = chrono::Utc::now()
        - chrono::Duration::days(i64::try_from(days).expect("days"))
        - chrono::Duration::hours(i64::try_from(hours).expect("hours"));
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// One project's artifacts, `(kind, id, payload)`.
fn project_artifacts(project: &str, workspace: &str) -> Vec<(&'static str, String, Value)> {
    let at = |extra: Value| {
        let mut v = json!({"project_id": project, "workspace_id": workspace, "repo": "acme/app"});
        if let (Some(v), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
            v.extend(extra.clone());
        }
        v
    };
    let mut out = vec![(
        "repo",
        format!("repo-{project}"),
        at(json!({
            "full_path": "acme/app",
            "title": "app",
            "open_document_threads": 2,
            "open_review_threads": 1,
        })),
    )];
    for n in 0..PULLS {
        // A few open, the rest merged or closed, one every three days.
        let (state, merged) = match n % 20 {
            0 => ("open", false),
            1..=14 => ("merged", true),
            _ => ("closed", false),
        };
        out.push((
            "pull_request",
            format!("pr-{project}-{n}"),
            at(json!({
                "number": n + 1,
                "title": format!("Change {n} of the app"),
                "author": "dev",
                "state": state,
                "merged": merged,
                "draft": false,
                "created_at": days_ago(3 * n + 2, 0),
                "updated_at": days_ago(3 * n, 1),
                "body": "A description of the change, as long as such texts are. ".repeat(6),
                "reviews": [{"login": "lead", "state": "approved"}],
            })),
        ));
    }
    for n in 0..COMMENTS {
        out.push((
            "comment",
            format!("comment-{project}-{n}"),
            at(json!({
                "author": "dev",
                "number": n % PULLS + 1,
                "target_number": n % PULLS + 1,
                "body": "A comment on the change, a sentence or two long. ".repeat(3),
                "created_at": days_ago(2 * n + 1, n % 24),
                "updated_at": days_ago(2 * n, n % 24),
            })),
        ));
    }
    for n in 0..FINDINGS {
        let placed: Vec<Value> = if n % 7 == 0 {
            vec![json!({"id": format!("f-{n}"), "line": n, "text": "a claim the code contradicts"})]
        } else {
            Vec::new()
        };
        out.push((
            "spec_finding",
            format!("finding-{project}-{n}"),
            at(json!({
                "path": format!("docs/spec-{n}.md"),
                "title": format!("Check of spec {n}"),
                "subject": format!("doc-{n}"),
                "detector": "drift",
                "severity": if n % 10 == 0 { "high" } else { "low" },
                "recorded_at": days_ago(5 * n + 1, 0),
                "details": {"findings": placed},
            })),
        ));
    }
    out
}

/// An organization of [`PROJECTS`] projects over the read model, its reads
/// as the kit makes them, and the pool they run on, counted.
struct Fixture {
    recorder: Recorder,
    reads: project_git_kit::artifact_ingest::for_tests::Reads,
    ctx: SecurityContext,
    workspaces: Vec<String>,
    projects: Vec<String>,
    written: usize,
}

impl Fixture {
    async fn new(name: &str) -> Self {
        let dsn = crate::test_pg::fresh_database(name).await;
        let conn = connect_db(&dsn, ConnectOpts::default())
            .await
            .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
        run_migrations_for_testing(&conn, Migrator::migrations())
            .await
            .expect("run migrations");
        let (recorder, db) = Recorder::connect(&dsn).await;
        let mirror = Arc::new(DomainMirror::new(DBProvider::<anyhow::Error>::new(db).db()));
        let inner = Arc::new(InMemoryDomainStore::default());
        let service = Arc::new(DomainModelService::new(Arc::new(IndexedDomainStore::new(
            inner.clone(),
            mirror.clone(),
        ))));
        let ctx = ctx_in(Uuid::new_v4());
        // The organization reads from the rows from the start, as one does
        // once its fill completed: no fill runs behind the reads measured.
        let fill = || async {
            let model = service.tenant_model(&ctx).await.expect("model");
            fill_tenant(
                inner.as_ref() as &dyn DomainStore,
                &mirror,
                &FillState::default(),
                &ctx,
                &model,
            )
            .await
            .expect("fill");
        };
        fill().await;

        let hub = Arc::new(ClientHub::new());
        hub.register::<dyn studio_kit_ports::objects::OrgObjects>(Arc::new(KitObjectsPort(
            Arc::new(Objects(Arc::clone(&service))),
            None,
        )));
        let reads = project_git_kit::artifact_ingest::for_tests::reads_over_model(hub, &ctx)
            .await
            .expect("the kit's reads over the model");

        let workspaces: Vec<String> = (0..3).map(|_| Uuid::new_v4().to_string()).collect();
        let projects: Vec<String> = (0..PROJECTS).map(|_| Uuid::new_v4().to_string()).collect();
        let mut written = 0;
        for (i, project) in projects.iter().enumerate() {
            let items = project_artifacts(project, &workspaces[i % workspaces.len()]);
            written += items.len();
            reads
                .artifacts
                .put(&ctx, items)
                .await
                .expect("the fixture's artifacts");
        }
        // Everything written is in the rows, whatever the writes mirrored.
        fill().await;
        Self {
            recorder,
            reads,
            ctx,
            workspaces,
            projects,
            written,
        }
    }

    /// What `read` costs: statements and rows, after a first call that
    /// warms what is cached per organization (its model, its fill).
    async fn measure<T, F, Fut>(&self, read: F) -> (T, crate::test_sql::Tally)
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = T>,
    {
        let _ = read().await;
        self.recorder.clear();
        let out = read().await;
        (out, self.recorder.tally().await)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_projects_rows_read_what_they_fold_not_every_object() {
    let f = Fixture::new("portal_reads_rows").await;
    let source = f.reads.rows(true);
    let (whole, before) = f
        .measure(|| source.row_signals_in(&f.ctx, &f.projects, 7))
        .await;
    let source = f.reads.rows(false);
    let (narrowed, after) = f
        .measure(|| source.row_signals_in(&f.ctx, &f.projects, 7))
        .await;
    println!("{} objects in {PROJECTS} projects", f.written);
    println!("rows read whole (before #1077): {before}");
    println!("rows read narrowed: {after}");

    assert_eq!(narrowed.len(), PROJECTS);
    assert_eq!(
        whole, narrowed,
        "the rows read narrowed must say what the rows read whole say"
    );
    let row = &narrowed[&f.projects[0]];
    assert!(
        row.open_findings > 0
            && row.pulls.as_ref().is_some_and(|p| p.open > 0)
            && row.last_event.is_some()
    );

    assert!(
        before.rows as usize >= f.written,
        "the whole read is every object: {before}"
    );
    // The guard: a handful of statements however many projects, and the rows
    // the fold keeps (each project's few open pull requests and the
    // window's, the findings that count, the newest comment and finding,
    // the repository), not the organization's history.
    assert!(after.statements <= 12, "statements: {after}");
    // 418 on this fixture: 22 a project, and the 57 groups of the three
    // aggregates.
    assert!(after.rows <= (PROJECTS * 25) as u64, "rows: {after}");
    assert!(
        after.rows * 10 <= before.rows,
        "at least ten times fewer rows than the whole read: {after}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_pull_requests_are_read_not_every_pull_request() {
    let f = Fixture::new("portal_reads_pulls").await;
    // The Overview's Delivery block: the organization's projects at once.
    let source = f.reads.open_pulls(true);
    let (whole, before) = f
        .measure(|| source.open_pulls_in(&f.ctx, &f.projects))
        .await;
    let source = f.reads.open_pulls(false);
    let (narrowed, after) = f
        .measure(|| source.open_pulls_in(&f.ctx, &f.projects))
        .await;
    println!("delivery read whole (before #1077): {before}");
    println!("delivery read narrowed: {after}");
    let ids = |pulls: &[studio_kit_ports::artifacts::OpenPull]| {
        let mut ids: Vec<String> = pulls.iter().map(|p| format!("{p:?}")).collect();
        ids.sort();
        ids
    };
    assert!(!narrowed.is_empty());
    assert_eq!(ids(&whole), ids(&narrowed));
    let open = (PROJECTS * PULLS.div_ceil(20)) as u64;
    assert!(after.statements <= 2, "statements: {after}");
    assert!(after.rows <= open, "rows: {after}");
    assert!(before.rows >= (PROJECTS * PULLS) as u64, "{before}");

    // A person's Inbox, one workspace at a time.
    let scope = &f.workspaces[0];
    let (whole, before) = f
        .measure(|| async {
            f.reads
                .inbox_pulls(&f.ctx, scope, true)
                .await
                .expect("whole")
        })
        .await;
    let (mut narrowed, after) = f
        .measure(|| async {
            f.reads
                .inbox_pulls(&f.ctx, scope, false)
                .await
                .expect("narrowed")
        })
        .await;
    println!("inbox read whole (before #1077): {before}");
    println!("inbox read narrowed: {after}");
    // Seven of the projects are the first workspace's, each with its few
    // open pull requests, among every one it ever had.
    let in_scope = (0..PROJECTS).filter(|i| i % 3 == 0).count();
    assert_eq!(narrowed.len(), in_scope * PULLS.div_ceil(20));
    assert_eq!(whole.len(), in_scope * PULLS);
    narrowed.retain(|id| !whole.contains(id));
    assert!(narrowed.is_empty(), "the open ones are among them");
    assert!(after.statements <= 2, "statements: {after}");
    assert!(after.rows <= open, "rows: {after}");
    assert!(after.rows * 10 <= before.rows, "{after} against {before}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_activity_feed_is_read_a_page_at_a_time() {
    const LIMIT: usize = 30;
    let f = Fixture::new("portal_reads_activity").await;
    let project = &f.projects[0];
    let events = COMMENTS + FINDINGS;
    let page = |cursor: Option<String>, whole: bool| {
        let reads = &f.reads;
        let ctx = &f.ctx;
        async move {
            reads
                .activity_page(ctx, project, cursor.as_deref(), LIMIT, whole)
                .await
                .expect("a page of the feed")
        }
    };

    // Before #1077: the whole feed, and what every comment is on, at once.
    let (all, before) = f
        .measure(|| async {
            f.reads
                .activity_page(&f.ctx, project, None, events, true)
                .await
                .expect("the whole feed")
        })
        .await;
    assert_eq!(all.ids.len(), events);
    assert_eq!(all.total, events as u64);
    assert!(all.next_cursor.is_none());
    println!("feed read whole (before #1077): {before}");

    // Walked a page at a time, narrowed: every event once, in the whole
    // feed's order, each page what the reference cuts at the same place,
    // and each read about the page.
    let (mut walked, mut cursor, mut pages, mut widest) = (Vec::new(), None, 0, 0);
    loop {
        let (narrowed, cost) = f.measure(|| page(cursor.clone(), false)).await;
        let reference = page(cursor.clone(), true).await;
        assert_eq!(narrowed, reference, "page {pages}");
        assert_eq!(
            narrowed.total, events as u64,
            "every page says the feed's total"
        );
        assert!(narrowed.ids.len() <= LIMIT);
        if pages == 0 {
            println!("first page read narrowed: {cost}");
        }
        // Each of the three reads of events `LIMIT + 1` rows at most (one
        // of them, the comments with no `created_at`, empty here), a pull
        // request or issue per comment on the page and its repositories, and
        // the counts: a bound set by the page, not by the feed's 240 events
        // and 120 pull requests.
        assert!(cost.rows <= (4 * LIMIT + 16) as u64, "page {pages}: {cost}");
        assert!(cost.statements <= 16, "page {pages}: {cost}");
        widest = widest.max(cost.rows);
        walked.extend(narrowed.ids);
        pages += 1;
        match narrowed.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(walked, all.ids, "every event once, in order");
    assert_eq!(pages, events.div_ceil(LIMIT));
    assert!(
        widest * 2 <= before.rows,
        "a page reads at most half of what the whole feed did: {widest} against {before}"
    );
}
