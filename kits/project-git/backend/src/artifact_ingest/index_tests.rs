//! The index, against the engine the assembly actually runs.
//!
//! The claim this module makes is that a page served from Postgres is the page
//! the in-process path would have served from the graph — same rows, same
//! order, same total, same cursor behaviour. So most of what follows asks both
//! the same question and compares, with [`page_of_nodes`] over the graph's own
//! projection as the reference. The server comes from [`crate::test_pg`].

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::OnceCell;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::super::graph::{
    GraphStore, GtsNode, InMemoryGraphStore, NodePageQuery, PageStart, page_of_nodes,
};
use super::super::gts;
use super::super::migrations::Migrator;
use super::{ArtifactIndex, FillState, IndexedGraphStore, fill_tenant};

/// A database of this suite's own, migrated once. Not the shared one: every
/// suite that migrates the shared database creates the same `_test` history
/// table, and two doing it at the same instant collide on it.
static MIGRATED: OnceCell<String> = OnceCell::const_new();

async fn dsn() -> &'static str {
    MIGRATED
        .get_or_init(|| async {
            crate::test_pg::migrated_database("artifact_index", |dsn| async move {
                let conn = connect_db(&dsn, ConnectOpts::default())
                    .await
                    .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
                run_migrations_for_testing(&conn, Migrator::migrations())
                    .await
                    .expect("run migrations");
            })
            .await
        })
        .await
}

async fn index() -> Arc<ArtifactIndex> {
    let conn = connect_db(dsn().await, ConnectOpts::default())
        .await
        .expect("connect");
    Arc::new(ArtifactIndex::new(
        DBProvider::<anyhow::Error>::new(conn).db(),
    ))
}

/// A caller in a tenant no other test uses: the suite shares one database and
/// keeps itself apart by tenant, which is also the boundary under test.
fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::new_v4())
        .subject_type("user")
        .subject_tenant_id(Uuid::new_v4())
        .build()
        .expect("security context")
}

const WS: &str = "11111111-1111-1111-1111-111111111111";
const PROJECT: &str = "22222222-2222-2222-2222-222222222222";
const OTHER: &str = "33333333-3333-3333-3333-333333333333";

fn node(type_id: &'static str, id: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id,
        instance_id: id.to_owned(),
        value,
    }
}

/// A graph with the shapes the listings meet: two scopes, two repositories,
/// ties on `updated_at`, nodes with no `updated_at`, directories, a node in a
/// workspace only, one in another project, ids whose byte order differs from a
/// locale's (dashes and upper case), and text a `LIKE` would misread.
fn fixture() -> Vec<GtsNode> {
    let mut out = Vec::new();
    for i in 0..40u32 {
        let repo = if i % 3 == 0 { "acme/web" } else { "acme/api" };
        let scope = match i % 5 {
            0 => json!({ "workspace_id": WS }),
            4 => json!({ "workspace_id": WS, "project_id": OTHER }),
            _ => json!({ "workspace_id": WS, "project_id": PROJECT }),
        };
        let mut v = json!({
            "repo": repo,
            "title": format!("Issue {i} about 100%_done"),
            "author": if i % 2 == 0 { "Alice" } else { "Bob" },
            "number": i + 1,
        });
        // Every fourth one ties with its neighbour; every seventh has none.
        if i % 7 != 0 {
            v["updated_at"] = json!(format!("2026-09-{:02}T10:00:00Z", 1 + (i / 4) % 28));
        }
        merge(&mut v, &scope);
        let id = if i % 2 == 0 {
            format!("a-{i:03}")
        } else {
            format!("A{i:03}")
        };
        out.push(node(gts::ISSUE_TYPE, &id, v));
    }
    for i in 0..30u32 {
        let mut v = json!({
            "repo": if i % 2 == 0 { "acme/web" } else { "acme/api" },
            "path": format!("docs/spec-{i}.md"),
            "full_path": format!("acme/docs/spec-{i}.md"),
            "is_dir": i % 10 == 9,
            "updated_at": format!("2026-08-{:02}T00:00:00Z", 1 + i % 28),
            "text_excerpt": "short",
        });
        merge(
            &mut v,
            &json!({ "workspace_id": WS, "project_id": PROJECT }),
        );
        out.push(node(gts::FILE_TYPE, &format!("f-{i:03}"), v));
    }
    out.push(node(
        gts::FILE_TYPE,
        "f-nopath",
        json!({ "workspace_id": WS, "project_id": PROJECT, "repo": "acme/web" }),
    ));
    out.push(node(
        gts::REPO_TYPE,
        "r-web",
        json!({ "workspace_id": WS, "project_id": PROJECT, "full_path": "acme/web" }),
    ));
    out.push(node(
        gts::COMMIT_TYPE,
        "c-1",
        json!({ "workspace_id": WS, "project_id": PROJECT, "repo": "acme/web", "sha": "abc" }),
    ));
    // Findings: three detectors on two documents of the project, one on a
    // document of another project, and a subject a naive SQL string would
    // break on.
    let findings = [
        ("sf-1", "f-001", PROJECT, "purpose"),
        ("sf-2", "f-001", PROJECT, "leak"),
        ("sf-3", "f-001", PROJECT, "bloat"),
        ("sf-4", "f-002", PROJECT, "purpose"),
        ("sf-5", "f-001", OTHER, "purpose"),
        ("sf-6", "studio-doc:it's", PROJECT, "purpose"),
    ];
    for (id, subject, project, detector) in findings {
        out.push(node(
            gts::SPEC_FINDING_TYPE,
            id,
            json!({
                "workspace_id": WS, "project_id": project,
                "subject": subject, "detector": detector,
                "details": { "findings": [] },
            }),
        ));
    }
    out
}

fn merge(into: &mut Value, from: &Value) {
    if let (Some(a), Some(b)) = (into.as_object_mut(), from.as_object()) {
        for (k, v) in b {
            a.insert(k.clone(), v.clone());
        }
    }
}

/// An in-memory graph holding the fixture, an indexed store in front of it,
/// and the index filled.
async fn filled(ctx: &SecurityContext) -> (Arc<InMemoryGraphStore>, IndexedGraphStore) {
    let graph = Arc::new(InMemoryGraphStore::default());
    graph
        .upsert_nodes(ctx, &fixture())
        .await
        .expect("seed graph");
    let index = index().await;
    let fills = FillState::default();
    fill_tenant(&*graph, &index, &fills, ctx)
        .await
        .expect("fill");
    let store = IndexedGraphStore::new(graph.clone(), index);
    assert!(
        store.ready(ctx).await,
        "a filled tenant is served from the index"
    );
    (graph, store)
}

fn ids(nodes: &[GtsNode]) -> Vec<&str> {
    nodes.iter().map(|n| n.instance_id.as_str()).collect()
}

/// Every pair of values of `dims` (one value per dimension, `dims[i]` values
/// in dimension `i`) in at least one of the rows answered: a pairwise
/// covering, picked greedily from the full product, deterministic.
fn pairwise<const N: usize>(dims: [usize; N]) -> Vec<[usize; N]> {
    let mut all: Vec<[usize; N]> = vec![[0; N]];
    for (d, &n) in dims.iter().enumerate() {
        all = all
            .into_iter()
            .flat_map(|row| {
                (0..n).map(move |v| {
                    let mut row = row;
                    row[d] = v;
                    row
                })
            })
            .collect();
    }
    let pairs = |row: &[usize; N]| {
        let mut out = Vec::new();
        for i in 0..N {
            for j in i + 1..N {
                out.push((i, row[i], j, row[j]));
            }
        }
        out
    };
    let mut uncovered: BTreeSet<(usize, usize, usize, usize)> =
        all.iter().flat_map(pairs).collect();
    let mut rows = Vec::new();
    while !uncovered.is_empty() {
        let best = all
            .iter()
            .max_by_key(|row| pairs(row).iter().filter(|p| uncovered.contains(*p)).count())
            .copied()
            .expect("a row");
        for p in pairs(&best) {
            uncovered.remove(&p);
        }
        rows.push(best);
    }
    rows
}

#[test]
fn the_pairwise_rows_cover_every_pair() {
    let dims = [4, 2, 6, 2, 6];
    let rows = pairwise(dims);
    for i in 0..dims.len() {
        for j in i + 1..dims.len() {
            for a in 0..dims[i] {
                for b in 0..dims[j] {
                    assert!(
                        rows.iter().any(|r| r[i] == a && r[j] == b),
                        "dimensions {i}={a} and {j}={b} never meet"
                    );
                }
            }
        }
    }
    // The point of it: far fewer than the 576 rows of the full product.
    assert!(rows.len() < 60, "{} rows", rows.len());
}

/// Every page of `type_filter` the index serves is the page the graph's own
/// projection gives: same rows, order, total and start.
///
/// Over every pair of scope, repository, needle, order and start (and so
/// every triple with the type filter, one test per type filter): the full
/// product was 2 880 queries in one test, the slowest of the kits' run.
async fn every_page_matches_the_graph(type_filter: Option<&'static str>) {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;

    let scopes = [WS, PROJECT, OTHER, "nobody"];
    let repos = [None, Some("acme/web")];
    let needles = [
        None,
        Some("alice"),
        Some("100%_"),
        Some("%"),
        Some("1"),
        Some("spec-2"),
    ];
    let orders = [false, true];
    let starts = [
        PageStart::Offset(0),
        PageStart::Offset(7),
        PageStart::Offset(1000),
        PageStart::After("a-012"),
        PageStart::After("A013"),
        PageStart::After("not-there"),
    ];
    let projection = graph.list(&ctx, type_filter).await.expect("graph list");
    let rows = pairwise([
        scopes.len(),
        repos.len(),
        needles.len(),
        orders.len(),
        starts.len(),
    ]);
    for [scope, repo, needle, by_updated, start] in rows {
        let q = NodePageQuery {
            type_filter,
            scope: Some(scopes[scope]),
            repo: repos[repo],
            subject: None,
            needle: needles[needle],
            by_updated: orders[by_updated],
            start: starts[start],
            limit: 5,
        };
        let want = page_of_nodes(&projection, &q);
        let got = store.page(&ctx, &q).await.expect("index page");
        assert_eq!(
            (ids(&got.nodes), got.total, got.start),
            (ids(&want.nodes), want.total, want.start),
            "{q:?}"
        );
    }
}

#[tokio::test]
async fn every_page_of_every_type_matches_the_graph() {
    every_page_matches_the_graph(None).await;
}

#[tokio::test]
async fn every_page_of_issues_matches_the_graph() {
    every_page_matches_the_graph(Some("issue")).await;
}

#[tokio::test]
async fn every_page_of_files_matches_the_graph() {
    every_page_matches_the_graph(Some("file")).await;
}

#[tokio::test]
async fn every_page_of_repositories_matches_the_graph() {
    every_page_matches_the_graph(Some(gts::REPO_TYPE)).await;
}

#[tokio::test]
async fn every_page_of_commits_matches_the_graph() {
    every_page_matches_the_graph(Some("commit")).await;
}

#[tokio::test]
async fn a_page_carries_the_graph_payload() {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;
    let q = NodePageQuery {
        type_filter: Some("file"),
        scope: Some(PROJECT),
        repo: None,
        subject: None,
        needle: None,
        by_updated: false,
        start: PageStart::Offset(0),
        limit: 200,
    };
    let want = page_of_nodes(&graph.list(&ctx, Some("file")).await.unwrap(), &q);
    let got = store.page(&ctx, &q).await.unwrap();
    let values = |p: &[GtsNode]| {
        p.iter()
            .map(|n| (n.type_id, n.value.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(values(&got.nodes), values(&want.nodes));
}

#[tokio::test]
async fn scoped_reads_match_the_graph() {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;
    for type_filter in [
        None,
        Some("issue"),
        Some("file"),
        Some("commit"),
        Some("spec_finding"),
    ] {
        for scope in [WS, PROJECT, OTHER] {
            let set = |nodes: Vec<GtsNode>| {
                nodes
                    .into_iter()
                    .map(|n| (n.instance_id, n.value.to_string()))
                    .collect::<BTreeSet<_>>()
            };
            let want = graph.list_in_scope(&ctx, type_filter, scope).await.unwrap();
            let got = store.list_in_scope(&ctx, type_filter, scope).await.unwrap();
            assert_eq!(set(got), set(want.clone()), "{type_filter:?} {scope}");
            assert_eq!(
                store
                    .count_in_scope(&ctx, type_filter, scope)
                    .await
                    .unwrap(),
                want.len() as u64
            );
        }
    }
    for scope in [WS, PROJECT, OTHER] {
        let mut want = graph.files_in_scope(&ctx, scope).await.unwrap();
        let mut got = store.files_in_scope(&ctx, scope).await.unwrap();
        want.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        got.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        assert_eq!(got, want, "{scope}");
    }
}

#[tokio::test]
async fn a_sync_after_the_fill_is_visible_at_once() {
    let ctx = ctx();
    let (_graph, store) = filled(&ctx).await;
    let fresh = node(
        gts::ISSUE_TYPE,
        "a-000",
        json!({ "workspace_id": WS, "project_id": PROJECT, "title": "Renamed", "updated_at": "2027-01-01T00:00:00Z" }),
    );
    store.upsert_nodes(&ctx, &[fresh]).await.unwrap();
    let page = store
        .page(
            &ctx,
            &NodePageQuery {
                type_filter: Some("issue"),
                scope: Some(PROJECT),
                repo: None,
                subject: None,
                needle: None,
                by_updated: true,
                start: PageStart::Offset(0),
                limit: 1,
            },
        )
        .await
        .unwrap();
    assert_eq!(ids(&page.nodes), ["a-000"]);
    assert_eq!(page.nodes[0].value["title"], "Renamed");
}

#[tokio::test]
async fn a_forgotten_file_leaves_every_page_at_once() {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;
    let gone: Vec<GtsNode> = graph
        .list_in_scope(&ctx, Some("file"), PROJECT)
        .await
        .unwrap()
        .into_iter()
        .take(3)
        .collect();
    assert_eq!(store.delete_nodes(&ctx, &gone).await.unwrap(), 3);
    assert!(
        store.ready(&ctx).await,
        "a clean delete keeps the tenant on the index"
    );
    let q = NodePageQuery {
        type_filter: Some("file"),
        scope: Some(PROJECT),
        repo: None,
        subject: None,
        needle: None,
        by_updated: false,
        start: PageStart::Offset(0),
        limit: 200,
    };
    let want = page_of_nodes(&graph.list(&ctx, Some("file")).await.unwrap(), &q);
    let got = store.page(&ctx, &q).await.unwrap();
    assert_eq!((ids(&got.nodes), got.total), (ids(&want.nodes), want.total));
    for n in &gone {
        assert!(!ids(&got.nodes).contains(&n.instance_id.as_str()));
    }
}

/// A file's content goes to the graph and never to the index: no page lists
/// it, even when asked for by name, and the file's own row stays light. A
/// prune retiring both keeps the tenant on the index.
#[tokio::test]
async fn a_files_content_never_becomes_a_row() {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;
    let scope = json!({ "workspace_id": WS, "project_id": PROJECT });
    let mut file = node(
        gts::FILE_TYPE,
        "f-content",
        json!({ "repo": "acme/web", "path": "docs/with-text.md", "has_text": true }),
    );
    merge(&mut file.value, &scope);
    let mut content = gts::file_content_node(&file, "# words").expect("text has content");
    merge(&mut content.value, &scope);
    store
        .upsert_nodes(&ctx, &[file.clone(), content.clone()])
        .await
        .unwrap();
    assert!(store.ready(&ctx).await);

    let page = |type_filter| NodePageQuery {
        type_filter,
        scope: Some(PROJECT),
        repo: None,
        subject: None,
        needle: None,
        by_updated: false,
        start: PageStart::Offset(0),
        limit: 1000,
    };
    let everything = store.page(&ctx, &page(None)).await.unwrap();
    assert!(ids(&everything.nodes).contains(&"f-content"));
    assert!(!ids(&everything.nodes).contains(&content.instance_id.as_str()));
    let files = store.page(&ctx, &page(Some("file"))).await.unwrap();
    let row = files
        .nodes
        .iter()
        .find(|n| n.instance_id == "f-content")
        .expect("the file is listed");
    assert!(row.value.get("text").is_none() && row.value.get("text_excerpt").is_none());
    let named = store
        .page(&ctx, &page(Some(gts::FILE_CONTENT_TYPE)))
        .await
        .unwrap();
    assert_eq!(named.total, 0);
    // The graph holds it, so search still finds the file through it.
    assert_eq!(
        ids(&graph.search(&ctx, "words", 10).await.unwrap()),
        ["f-content"]
    );

    store.delete_nodes(&ctx, &[content]).await.unwrap();
    store.delete_nodes(&ctx, &[file]).await.unwrap();
    assert!(store.ready(&ctx).await);
    let after = store.page(&ctx, &page(Some("file"))).await.unwrap();
    assert!(!ids(&after.nodes).contains(&"f-content"));
}

#[tokio::test]
async fn a_fill_never_overwrites_what_a_sync_wrote() {
    let ctx = ctx();
    let tenant = ctx.subject_tenant_id();
    let index = index().await;
    let newer = node(
        gts::ISSUE_TYPE,
        "x",
        json!({ "workspace_id": WS, "title": "new" }),
    );
    let older = node(
        gts::ISSUE_TYPE,
        "x",
        json!({ "workspace_id": WS, "title": "old" }),
    );
    index
        .write(
            tenant,
            vec![super::row_of(tenant, &newer, newer.value.clone())],
            true,
        )
        .await
        .unwrap();
    // Every row of this chunk conflicts, which the ORM reports as "nothing
    // inserted" — the fill must take that as the ordinary outcome.
    index
        .write(
            tenant,
            vec![super::row_of(tenant, &older, older.value.clone())],
            false,
        )
        .await
        .unwrap();
    let rows = index.list(tenant, Some("issue"), WS).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value["title"], "new");
}

#[tokio::test]
async fn an_unfilled_tenant_reads_the_graph_and_fills_behind_it() {
    let ctx = ctx();
    let graph = Arc::new(InMemoryGraphStore::default());
    graph.upsert_nodes(&ctx, &fixture()).await.unwrap();
    let index = index().await;
    let store = IndexedGraphStore::new(graph.clone(), index.clone());

    // Nothing in the index yet, and the answer is still complete.
    let want = graph.count_in_scope(&ctx, None, PROJECT).await.unwrap();
    assert!(want > 0);
    assert_eq!(
        store.count_in_scope(&ctx, None, PROJECT).await.unwrap(),
        want
    );

    let tenant = ctx.subject_tenant_id();
    let mut filled = false;
    for _ in 0..100 {
        if index.is_filled(tenant).await.unwrap() {
            filled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(filled, "the first read starts a fill");
    assert_eq!(index.count(tenant, None, PROJECT).await.unwrap(), want);
}

#[tokio::test]
async fn a_withdrawn_fill_sends_readers_back_to_the_graph() {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;
    // What a failed index write does after the graph took the batch.
    store.index.unfill(ctx.subject_tenant_id()).await.unwrap();
    // The graph now has a node the index never saw.
    let late = node(
        gts::ISSUE_TYPE,
        "late",
        json!({ "workspace_id": WS, "project_id": PROJECT }),
    );
    graph.upsert_nodes(&ctx, &[late]).await.unwrap();
    let want = graph
        .count_in_scope(&ctx, Some("issue"), PROJECT)
        .await
        .unwrap();
    assert_eq!(
        store
            .count_in_scope(&ctx, Some("issue"), PROJECT)
            .await
            .unwrap(),
        want
    );
}

#[test]
fn a_fill_that_outlives_a_failed_write_is_not_trusted() {
    let fills = FillState::default();
    let tenant = Uuid::new_v4();
    let at_start = fills.generation(tenant);
    fills.bump(tenant);
    assert_ne!(fills.generation(tenant), at_start);
    assert_eq!(fills.generation(Uuid::new_v4()), at_start, "per tenant");
}

#[tokio::test]
async fn tenants_do_not_see_each_other() {
    let (a, b) = (ctx(), ctx());
    let (_graph, store) = filled(&a).await;
    // `b` has no fill row, so it would read its (empty) graph — ask the index
    // directly instead, which is the boundary under test.
    let rows = store
        .index
        .list(b.subject_tenant_id(), None, PROJECT)
        .await
        .unwrap();
    assert!(rows.is_empty());
}

#[test]
fn nul_is_stripped_before_it_reaches_postgres() {
    let n = node(
        gts::FILE_TYPE,
        "f",
        json!({ "path": "a\u{0}b", "k\u{0}": ["x\u{0}"] }),
    );
    let row = super::row_of(Uuid::nil(), &n, n.value.clone());
    assert_eq!(row.path, "ab");
    assert_eq!(row.payload, json!({ "path": "ab", "k": ["x"] }));
}

#[test]
fn like_metacharacters_are_escaped() {
    assert_eq!(super::escape_like(r"100%_\x"), r"100\%\_\\x");
}

/// One document's verdicts, asked by subject, are the page the in-process
/// listing gives: the IDE reads them on every open, and a page that differed
/// from the graph would show one document another's findings.
#[tokio::test]
async fn a_subject_page_matches_the_graph() {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;
    let projection = graph
        .list(&ctx, Some("spec_finding"))
        .await
        .expect("graph list");
    let cases = [
        (PROJECT, Some("f-001"), vec!["sf-1", "sf-2", "sf-3"]),
        (PROJECT, Some("f-002"), vec!["sf-4"]),
        (OTHER, Some("f-001"), vec!["sf-5"]),
        (WS, Some("f-001"), vec!["sf-1", "sf-2", "sf-3", "sf-5"]),
        (PROJECT, Some("studio-doc:it's"), vec!["sf-6"]),
        (PROJECT, Some("nobody"), vec![]),
        (PROJECT, None, vec!["sf-1", "sf-2", "sf-3", "sf-4", "sf-6"]),
    ];
    for (scope, subject, expected) in cases {
        let q = NodePageQuery {
            type_filter: Some("spec_finding"),
            scope: Some(scope),
            repo: None,
            subject,
            needle: None,
            by_updated: false,
            start: PageStart::Offset(0),
            limit: 200,
        };
        let want = page_of_nodes(&projection, &q);
        let got = store.page(&ctx, &q).await.expect("index page");
        assert_eq!(ids(&want.nodes), expected, "graph: {q:?}");
        assert_eq!(
            (ids(&got.nodes), got.total),
            (ids(&want.nodes), want.total),
            "index: {q:?}"
        );
    }
}

/// A graph that writes in chunks, as graph-storage's backend does, and fails
/// on the chunk after the first: the rows before it are in the graph and the
/// call still answers an error.
struct FailsAfterFirstChunk {
    inner: Arc<InMemoryGraphStore>,
    chunk: usize,
}

#[async_trait::async_trait]
impl GraphStore for FailsAfterFirstChunk {
    async fn upsert_nodes(&self, ctx: &SecurityContext, nodes: &[GtsNode]) -> anyhow::Result<()> {
        let first = &nodes[..nodes.len().min(self.chunk)];
        self.inner.upsert_nodes(ctx, first).await?;
        if nodes.len() > self.chunk {
            anyhow::bail!("graph-storage ingest: deadline exceeded on the second chunk");
        }
        Ok(())
    }

    async fn upsert_edges(
        &self,
        ctx: &SecurityContext,
        edges: &[super::super::graph::GtsEdge],
    ) -> anyhow::Result<()> {
        self.inner.upsert_edges(ctx, edges).await
    }

    async fn delete_nodes(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
    ) -> anyhow::Result<usize> {
        self.inner.delete_nodes(ctx, nodes).await
    }

    async fn list(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Arc<Vec<GtsNode>>> {
        self.inner.list(ctx, type_filter).await
    }

    async fn list_relations(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<Vec<super::super::graph::GtsEdgeView>> {
        self.inner.list_relations(ctx).await
    }
}

/// A batch whose second chunk fails has its first chunk in the graph. The
/// listing must not then come from an index that holds none of it: the error
/// goes back to the caller, and the tenant is read from the graph until a
/// fill catches up.
#[tokio::test]
async fn a_batch_that_fails_part_way_does_not_leave_the_listing_behind() {
    let ctx = ctx();
    let (graph, _) = filled(&ctx).await;
    let store = IndexedGraphStore::new(
        Arc::new(FailsAfterFirstChunk {
            inner: graph.clone(),
            chunk: 32,
        }),
        index().await,
    );
    assert!(store.ready(&ctx).await, "served from the index before");
    let before = store
        .count_in_scope(&ctx, Some("issue"), PROJECT)
        .await
        .unwrap();

    let batch: Vec<GtsNode> = (0..40)
        .map(|i| {
            node(
                gts::ISSUE_TYPE,
                &format!("late-{i:02}"),
                json!({ "workspace_id": WS, "project_id": PROJECT, "title": format!("Late {i}") }),
            )
        })
        .collect();
    assert!(
        store.upsert_nodes(&ctx, &batch).await.is_err(),
        "the failure is the caller's to see"
    );

    let in_graph = graph
        .count_in_scope(&ctx, Some("issue"), PROJECT)
        .await
        .unwrap();
    assert_eq!(in_graph, before + 32, "the first chunk did land");
    assert!(
        !store
            .index
            .is_filled(ctx.subject_tenant_id())
            .await
            .unwrap(),
        "the tenant is no longer served from the index"
    );
    assert_eq!(
        store
            .count_in_scope(&ctx, Some("issue"), PROJECT)
            .await
            .unwrap(),
        in_graph,
        "the listing counts what the graph has"
    );
    let listed = store
        .list_in_scope(&ctx, Some("issue"), PROJECT)
        .await
        .unwrap();
    assert!(listed.iter().any(|n| n.instance_id == "late-00"));
}

/// Pull requests and commits with the shapes a window meets: open, closed and
/// merged (by flag or by state), moved inside and outside it, with no
/// `updated_at`, times with an offset that names another day than their
/// instant, a non-string `state` and `merged`, commits of a repository that
/// has none in the window, a node without a repository, and another scope.
fn activity_fixture(now_ms: i64) -> Vec<GtsNode> {
    let day = super::super::activity::DAY_MS;
    let at = |ms: i64| {
        let secs = ms.div_euclid(1000);
        let date = super::super::activity::date_of_day(secs.div_euclid(86_400));
        let s = secs.rem_euclid(86_400);
        format!("{date}T{:02}:{:02}:{:02}Z", s / 3600, (s / 60) % 60, s % 60)
    };
    let in_project = json!({ "workspace_id": WS, "project_id": PROJECT });
    let mut out = Vec::new();
    let pulls = [
        json!({ "repo": "acme/web", "state": "open", "updated_at": at(now_ms - day) }),
        json!({ "repo": "acme/web", "state": "open", "updated_at": at(now_ms - 40 * day) }),
        json!({ "repo": "acme/web", "state": "closed", "merged": true, "updated_at": at(now_ms - 2 * day) }),
        json!({ "repo": "acme/web", "state": "merged", "updated_at": at(now_ms - 3 * day) }),
        json!({ "repo": "acme/api", "state": "closed", "updated_at": at(now_ms - day) }),
        json!({ "repo": "acme/api", "state": "closed", "merged": true, "updated_at": at(now_ms - 30 * day) }),
        json!({ "repo": "acme/api", "state": "open", "created_at": at(now_ms - day) }),
        json!({ "repo": "acme/api", "state": 3, "merged": "true", "updated_at": at(now_ms) }),
        json!({ "repo": "acme/api", "state": "open", "updated_at": "2026-11-16T23:30:00-05:00" }),
        json!({ "state": "open", "updated_at": at(now_ms) }),
    ];
    for (i, mut v) in pulls.into_iter().enumerate() {
        merge(&mut v, &in_project);
        out.push(node(gts::PULL_REQUEST_TYPE, &format!("pr-{i}"), v));
    }
    let commits = [
        json!({ "repo": "acme/web", "created_at": at(now_ms - day) }),
        json!({ "repo": "acme/web", "created_at": at(now_ms - 6 * day) }),
        json!({ "repo": "acme/web", "created_at": at(now_ms - 7 * day) }),
        json!({ "repo": "acme/web", "created_at": at(now_ms - 8 * day) }),
        json!({ "repo": "acme/old", "created_at": at(now_ms - 90 * day) }),
        json!({ "repo": "acme/old" }),
        json!({ "repo": "acme/api", "created_at": "2026-11-12T01:00:00+14:00" }),
        json!({ "repo": "acme/api", "created_at": "2026-11-09T22:00:00-12:00" }),
        json!({ "repo": "acme/api", "created_at": 12 }),
        json!({ "created_at": at(now_ms) }),
    ];
    for (i, mut v) in commits.into_iter().enumerate() {
        merge(&mut v, &in_project);
        out.push(node(gts::COMMIT_TYPE, &format!("c-{i}"), v));
    }
    out.push(node(
        gts::COMMIT_TYPE,
        "c-other",
        json!({ "workspace_id": WS, "project_id": OTHER, "repo": "acme/web", "created_at": at(now_ms) }),
    ));
    out
}

/// The activity the index counts is the activity the in-process fold of the
/// whole listing gives, for every scope and window.
#[tokio::test]
async fn repo_activity_matches_the_graph() {
    // 2026-11-17T09:30:00Z: the fixture's fixed offsets are around it.
    let now_ms = 1_794_907_800_000;
    let ctx = ctx();
    let graph = Arc::new(InMemoryGraphStore::default());
    graph
        .upsert_nodes(&ctx, &activity_fixture(now_ms))
        .await
        .expect("seed graph");
    let index = index().await;
    fill_tenant(&*graph, &index, &FillState::default(), &ctx)
        .await
        .expect("fill");
    let store = IndexedGraphStore::new(graph.clone(), index);
    assert!(store.ready(&ctx).await);
    let mut checked = 0;
    for scope in [WS, PROJECT, OTHER, "nobody"] {
        for days in [1, 7, 30] {
            for now in [now_ms, now_ms + 14 * 3_600_000] {
                let want =
                    super::super::graph::activity_of_listing(&*graph, &ctx, scope, now, days)
                        .await
                        .unwrap();
                let got = store.repo_activity(&ctx, scope, now, days).await.unwrap();
                assert_eq!(got, want, "{scope} {days} {now}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 4 * 3 * 2);
    // And it says something: the project's web repository moved this week.
    let week = store.repo_activity(&ctx, PROJECT, now_ms, 7).await.unwrap();
    assert!(
        week.get("acme/web")
            .is_some_and(|a| a.commits > 0 && a.merged > 0)
    );
    assert!(week.contains_key("acme/old"));
}

/// The repositories of a set of files, asked by id, are those the scope's
/// file listing gives them.
#[tokio::test]
async fn repos_of_files_match_the_graph() {
    let ctx = ctx();
    let (graph, store) = filled(&ctx).await;
    let mut ids: Vec<String> = (0..30).map(|i| format!("f-{i:03}")).collect();
    ids.extend(["f-nopath", "r-web", "c-1", "missing"].map(String::from));
    for scope in [WS, PROJECT, OTHER] {
        for asked in [&ids[..], &ids[..3], &[][..]] {
            let want = super::super::graph::repos_of_listed_files(&*graph, &ctx, scope, asked)
                .await
                .unwrap();
            let got = store.repos_of_files(&ctx, scope, asked).await.unwrap();
            assert_eq!(got, want, "{scope} {}", asked.len());
        }
    }
    assert!(
        !store
            .repos_of_files(&ctx, PROJECT, &ids)
            .await
            .unwrap()
            .is_empty()
    );
}
