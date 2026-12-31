//! The engine over the real graph-storage service, in process: it answers what
//! it does over the memory the engine's own tests hold to the Python engine.
//!
//! The ignored ones run over Postgres 16 or later with pgvector, each over an
//! empty database:
//!
//! ```text
//! GRAPH_PG=postgres://user:pass@127.0.0.1:5432/graph \
//!   cargo test -p spec-graph-kit over_postgres -- --ignored
//! ```

#[allow(unused_imports)]
#[path = "../../engine/tests/common/mod.rs"]
mod common;

use std::sync::Mutex;
use std::time::Instant;

use async_trait::async_trait;
use authz_resolver_sdk::api::AuthZResolverApi;
use authz_resolver_sdk::batch::{EvaluationBatchRequest, EvaluationBatchResponse};
use authz_resolver_sdk::constraints::{Constraint, InPredicate, Predicate};
use authz_resolver_sdk::models::{
    EvaluationRequest, EvaluationResponse, EvaluationResponseContext,
};
use authz_resolver_sdk::pep::PolicyEnforcer;
use graph_storage::config::{GraphStorageConfig, ValidatedConfig};
use graph_storage::domain::embedding::{EmbeddingCoordinator, SpaceState};
use graph_storage::domain::local_client::GraphStorageLocalClient;
use graph_storage::domain::service::GraphServices;
use graph_storage::infra::embedding::fake::FakeEmbeddingProvider;
use graph_storage::infra::engine::PgGraphEngine;
use graph_storage::infra::fake_store::{FakeGraphEngine, FakeGraphStore};
use graph_storage::infra::storage::migrations::Migrator;
use graph_storage::infra::store::PgGraphStore;
use graph_storage_sdk::plugin_api::{GraphEngineV1, GraphStoreV1};
use sea_orm_migration::MigratorTrait;
use serde_json::{Value as Json, json};
use spec_graph_engine::explore::{
    neighbors, node, ontology_with_counts, overview, search, subgraph,
};
use spec_graph_engine::rules::{Decided, Scope};
use spec_graph_engine::storage::Replace;
use spec_graph_engine::stored::{metrics, stored_findings};
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::{ConnectOpts, connect_db};
use toolkit_security::{PlatformSecurityContext, pep_properties};

use self::common::memory::Memory;
use self::common::stored::{indexed, judged};
use self::common::{Changed, unpacked};
use super::*;

pub(crate) const PROJECT: Uuid = Uuid::from_u128(7);
const HOME: Uuid = Uuid::from_u128(1);

/// Lets the caller into the project alone, and keeps which tenants it was
/// asked about.
#[derive(Default)]
pub(crate) struct OnlyTheProject(Mutex<Vec<Option<Uuid>>>);

impl OnlyTheProject {
    fn decide(&self, request: &EvaluationRequest) -> EvaluationResponse {
        let about = request.context.tenant_context.as_ref();
        let about = about.and_then(|t| t.root_id);
        self.0.lock().unwrap().push(about);
        let within = Predicate::In(InPredicate::new(pep_properties::OWNER_TENANT_ID, [PROJECT]));
        EvaluationResponse {
            decision: about == Some(PROJECT),
            context: EvaluationResponseContext {
                constraints: vec![Constraint {
                    predicates: vec![within],
                }],
                deny_reason: None,
            },
        }
    }
}

#[async_trait]
impl AuthZResolverApi for OnlyTheProject {
    async fn evaluate(
        &self,
        _ctx: PlatformSecurityContext,
        request: EvaluationRequest,
    ) -> Result<EvaluationResponse, CanonicalError> {
        Ok(self.decide(&request))
    }

    async fn evaluate_batch(
        &self,
        _ctx: PlatformSecurityContext,
        batch: EvaluationBatchRequest,
    ) -> Result<EvaluationBatchResponse, CanonicalError> {
        let each = batch.requests().map(|r| self.decide(&r.unwrap()));
        Ok(EvaluationBatchResponse {
            evaluations: each.collect(),
        })
    }
}

/// As Studio's deployments configure it.
fn config() -> GraphStorageConfig {
    GraphStorageConfig {
        traversal_max_nodes: 10_000,
        ontology_max_chain_depth: 4,
        ..GraphStorageConfig::default()
    }
}

pub(crate) fn hub() -> (ClientHub, Arc<OnlyTheProject>) {
    let store = Arc::new(FakeGraphStore::new().with_max_chain_depth(4));
    let engine = Arc::new(FakeGraphEngine::new(Arc::clone(&store)));
    hub_over(store, engine)
}

/// The service over the empty database `$GRAPH_PG` names.
async fn postgres() -> (ClientHub, Arc<OnlyTheProject>) {
    let dsn = std::env::var("GRAPH_PG").expect("$GRAPH_PG");
    let opts = ConnectOpts {
        max_conns: Some(8),
        ..ConnectOpts::default()
    };
    let db = Arc::new(connect_db(&dsn, opts).await.unwrap());
    run_migrations_for_testing(&db, Migrator::migrations())
        .await
        .unwrap();
    let config = config().validated().unwrap();
    let store = Arc::new(PgGraphStore::new(db, config));
    let engine = Arc::new(PgGraphEngine::new(Arc::clone(&store)));
    hub_over(store, engine)
}

fn hub_over(
    store: Arc<dyn GraphStoreV1>,
    engine: Arc<dyn GraphEngineV1>,
) -> (ClientHub, Arc<OnlyTheProject>) {
    let embedding = EmbeddingCoordinator::new(
        Arc::new(FakeEmbeddingProvider::new(384)),
        SpaceState::Active { epoch: 1 },
        8 * 1024,
    );
    let pdp = Arc::new(OnlyTheProject::default());
    let services = GraphServices::new(
        ValidatedConfig::unchecked(config()),
        store,
        engine,
        PolicyEnforcer::new(Arc::clone(&pdp) as Arc<dyn AuthZResolverApi>),
        embedding,
    );
    let hub = ClientHub::new();
    let client: Arc<dyn GraphStorageClientV1> =
        Arc::new(GraphStorageLocalClient::new(Arc::new(services)));
    hub.register::<dyn GraphStorageClientV1>(client);
    (hub, pdp)
}

/// Somebody whose own tenant is not the project's.
fn graph(hub: &ClientHub, project: Uuid) -> ProjectGraph {
    graph_for(hub, project, 2)
}

fn graph_for(hub: &ClientHub, project: Uuid, who: u128) -> ProjectGraph {
    let ctx = SecurityContext::builder()
        .subject_id(Uuid::from_u128(who))
        .subject_tenant_id(HOME)
        .build()
        .unwrap();
    let writer = SecurityContext::builder()
        .subject_id(Uuid::from_u128(9))
        .subject_tenant_id(project)
        .build()
        .unwrap();
    ProjectGraph {
        writer: Some(writer),
        ..ProjectGraph::of(hub, ctx, project).unwrap()
    }
}

/// In any order: graph-storage gives rows in the order of its own ids.
fn unordered(v: Json) -> Json {
    match v {
        Json::Array(items) => common::sorted(items.into_iter().map(unordered).collect()).into(),
        Json::Object(fields) => {
            let fields = fields.into_iter().map(|(k, v)| (k, unordered(v)));
            Json::Object(fields.collect())
        }
        v => v,
    }
}

async fn answers<S: Storage>(storage: &S, keys: &[String]) -> Vec<(String, Json)> {
    let some = ["document".to_owned(), "requirement".to_owned()];
    let mut out = vec![
        (
            "ontology".to_owned(),
            json!(ontology_with_counts(storage).await.unwrap()),
        ),
        (
            "overview".to_owned(),
            json!(overview(storage, &[], 4000).await.unwrap()),
        ),
        (
            "some".to_owned(),
            json!(overview(storage, &some, 4000).await.unwrap()),
        ),
        (
            "metrics".to_owned(),
            json!(metrics(storage, "p", &Decided::default()).await.unwrap()),
        ),
        (
            "findings".to_owned(),
            json!(
                stored_findings(storage, &Decided::default(), 200)
                    .await
                    .unwrap()
            ),
        ),
    ];
    for key in keys {
        let shown = match node(storage, key).await {
            Ok(shown) => json!(shown),
            Err(StorageError::Missing(key)) => json!({ "missing": key }),
            Err(e) => panic!("{key}: {e}"),
        };
        out.push((format!("node {key}"), shown));
        for way in [Direction::Either, Direction::In, Direction::Out] {
            let found = neighbors(storage, key, way, &[]).await.unwrap();
            out.push((format!("{way:?} {key}"), json!(found)));
        }
        for types in [&[][..], &some[..]] {
            let around = match subgraph(storage, key, 2, types, &[], 300).await {
                Ok(around) => json!(around),
                Err(StorageError::Missing(key)) => json!({ "missing": key }),
                Err(e) => panic!("{key}: {e}"),
            };
            out.push((format!("around {key} {types:?}"), around));
        }
    }
    out.into_iter().map(|(k, v)| (k, unordered(v))).collect()
}

/// Which nodes a cut answer has is up to the storage's order, and so is how many
/// of them are of the types asked for: only that it was cut is compared.
fn same(real: &[(String, Json)], memory: &[(String, Json)]) {
    for ((what, got), (_, expected)) in real.iter().zip(memory) {
        if expected["truncated"] == true {
            assert_eq!(got["truncated"], true, "{what}");
            continue;
        }
        for (field, expected) in expected.as_object().unwrap() {
            assert_eq!(&got[field], expected, "{what}: {field}");
        }
    }
}

#[tokio::test]
async fn graph_storage_answers_as_the_memory_the_engine_is_tested_on() {
    answers_as_the_memory(hub()).await;
}

#[tokio::test]
#[ignore = "needs an empty Postgres with pgvector in $GRAPH_PG"]
async fn graph_storage_over_postgres_answers_as_the_memory() {
    answers_as_the_memory(postgres().await).await;
}

/// Graph-storage lets only its first writer replace a scope.
#[tokio::test]
async fn whoever_indexes_next_replaces_the_graph() {
    let (hub, _) = hub();
    let scope = |generation| Batch {
        replace: Some(Replace {
            scope: "gear:orders".to_owned(),
            generation,
        }),
        ..Batch::default()
    };
    graph_for(&hub, PROJECT, 2).write(scope(1)).await.unwrap();
    graph_for(&hub, PROJECT, 3).write(scope(2)).await.unwrap();
    // one opened to read writes nothing
    let ctx = graph_for(&hub, PROJECT, 2).ctx;
    let read = ProjectGraph::of(&hub, ctx, PROJECT).unwrap();
    assert!(read.write(scope(3)).await.is_err());
}

/// An id nobody defined is taken for what it is named as, until a document
/// defines it as something else, and again once that document is gone; and the
/// same documents may get another name.
#[tokio::test]
async fn an_id_defined_later_and_a_place_renamed_are_indexed() {
    let feature =
        "# Pay\n\n- [ ] `p1` - **ID**: `cpt-pay-flow-refund`\n\nCovers `cpt-pay-interface-api`.\n";
    let design = "# Design\n\n- [ ] `p1` - **ID**: `cpt-pay-interface-api`\n";
    let before = common::files(&[("docs/FEATURE.md", feature)]);
    let after = common::files(&[("docs/FEATURE.md", feature), ("docs/DESIGN.md", design)]);
    let named = |project: &str| Scope::Documents {
        project: project.to_owned(),
        folders: vec!["docs".into()],
        gears: Vec::new(),
    };
    let (hub, _) = hub();
    let real = graph(&hub, PROJECT);
    real.register_types().await.unwrap();
    let kind = async || {
        let row = real.node("cpt-pay-interface-api").await.unwrap();
        ontology::name(&row.type_id).to_owned()
    };
    indexed(&real, &before, &named("pay"), "2026-12-23T11:00:00Z", 1).await;
    assert_eq!(kind().await, "phantom_node");
    indexed(&real, &after, &named("pay"), "2026-12-23T12:00:00Z", 2).await;
    assert_eq!(kind().await, "design_element");
    indexed(&real, &after, &named("payments"), "2026-12-23T13:00:00Z", 3).await;
    assert_eq!(kind().await, "design_element");
    // the design is gone, and the work item still names the id
    indexed(
        &real,
        &before,
        &named("payments"),
        "2026-12-23T14:00:00Z",
        4,
    )
    .await;
    assert_eq!(kind().await, "phantom_node");
}

/// What the storage refused is said, not only that it did.
#[tokio::test]
async fn a_refusal_says_what_was_wrong() {
    let (hub, _) = hub();
    let real = graph(&hub, PROJECT);
    real.register_types().await.unwrap();
    let row = Row {
        key: "doc:a.md".into(),
        type_id: ontology::ontology().nodes["document"].id.clone(),
        name: Some("a".repeat(5000)),
        payload: Payload::new(),
    };
    let batch = Batch {
        nodes: vec![row],
        ..Batch::default()
    };
    let refused = real.write(batch).await.unwrap_err().to_string();
    assert!(refused.contains("identifier_max_bytes"), "{refused}");
}

async fn answers_as_the_memory((hub, pdp): (ClientHub, Arc<OnlyTheProject>)) {
    let read = |text: &str| serde_json::from_str::<Json>(text).unwrap();
    let golden = read(include_str!("../../engine/tests/golden/stored.json"));
    let case = read(include_str!("../../engine/golden/stored.json"));
    let change = read(include_str!("../../engine/golden/change.json"));
    let keys = common::texts(&case["ask"]["keys"]);
    let scope: Scope = common::scope(&golden["scope"]);
    let before = unpacked(&common::faults(), &golden["runs"][0]);
    let after = Changed {
        faults: unpacked(&common::faults(), &golden["runs"][1]),
        files: serde_json::from_value(change["files"].clone()).unwrap(),
    };

    let (real, memory) = (graph(&hub, PROJECT), Memory::default());
    real.register_types().await.unwrap();
    // again, as at each index
    real.register_types().await.unwrap();

    let (at, later) = ("2026-12-23T10:00:00Z", "2026-12-23T11:00:00Z");
    indexed(&real, &before, &scope, at, 1).await;
    indexed(&memory, &before, &scope, at, 1).await;
    real.write(judged(&case)).await.unwrap();
    memory.write(judged(&case)).await.unwrap();
    same(&answers(&real, &keys).await, &answers(&memory, &keys).await);

    indexed(&real, &after, &scope, later, 2).await;
    indexed(&memory, &after, &scope, later, 2).await;
    same(&answers(&real, &keys).await, &answers(&memory, &keys).await);

    let sections = ["section".to_owned()];
    let found = search(&real, "refund", &sections, 5).await.unwrap();
    assert!(!found.hits.is_empty() && found.hits.len() <= 5);
    assert!(found.hits.iter().all(|h| h.node_type == "section"));

    // every one of those calls was about the project, none about the caller's own tenant
    assert!(pdp.0.lock().unwrap().iter().all(|t| *t == Some(PROJECT)));
}

/// The recording and the files are those of the engine's own whole-repository
/// test (`engine/tests/stored.rs`).
#[tokio::test]
#[ignore = "needs $GRAPH_PG, and recorded answers in $STORED and the repository's files in $UNPACKED"]
async fn a_repositorys_graph_in_postgres_answers_as_the_memory() {
    let at = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("${name}"));
    let golden: Json =
        serde_json::from_str(&std::fs::read_to_string(at("STORED")).unwrap()).unwrap();
    let repository = unpacked(at("UNPACKED").as_ref(), &golden);
    let scope = common::scope(&golden["scope"]);
    let (hub, _) = postgres().await;
    let (real, memory) = (graph(&hub, PROJECT), Memory::default());
    real.register_types().await.unwrap();
    let now = "2026-12-23T09:00:00Z";
    let start = Instant::now();
    indexed(&real, &repository, &scope, now, 1).await;
    println!("indexed in {:?}", start.elapsed());
    indexed(&memory, &repository, &scope, now, 1).await;

    let start = Instant::now();
    let whole = overview(&real, &[], 4000).await.unwrap();
    let drawn = (whole.picture.nodes.len(), whole.picture.edges.len());
    println!("overview {drawn:?} in {:?}", start.elapsed());
    let start = Instant::now();
    ontology_with_counts(&real).await.unwrap();
    println!("ontology in {:?}", start.elapsed());
    let sections = ["section".to_owned()];
    let start = Instant::now();
    search(&real, "tenant", &sections, 20).await.unwrap();
    println!("search in {:?}", start.elapsed());

    let keys = common::texts(&golden["ask"]["keys"]);
    let start = Instant::now();
    let got = answers(&real, &keys).await;
    println!("{} answers in {:?}", got.len(), start.elapsed());
    same(&got, &answers(&memory, &keys).await);
}

/// The service's in-memory store gives one page whatever there is, so the
/// pages here are the test's own.
#[tokio::test]
async fn every_page_is_read() {
    let at = |k: &str| CursorV1 {
        k: vec![k.to_owned()],
        o: toolkit_odata::SortDir::Asc,
        s: "+node_key".to_owned(),
        f: None,
        d: "fwd".to_owned(),
    };
    let read = async |query: ODataQuery| {
        assert_eq!(query.limit, Some(PAGE));
        let asked = query.cursor.map(|c| c.k[0].clone());
        let (items, next) = match asked.as_deref() {
            None => (vec![1, 2], Some(at("2"))),
            // no row of the page passed, but there are more
            Some("2") => (vec![], Some(at("4"))),
            Some("4") => (vec![5], None),
            other => panic!("{other:?}"),
        };
        Ok(Page {
            items,
            page_info: toolkit_odata::page::PageInfo {
                next_cursor: next.map(|c| c.encode().unwrap()),
                prev_cursor: None,
                limit: PAGE,
            },
        })
    };
    assert_eq!(every_page(read).await.unwrap(), [1, 2, 5]);
}

#[tokio::test]
async fn a_project_out_of_reach_and_a_key_nobody_has_are_not_found() {
    let (hub, _) = hub();
    let real = graph(&hub, PROJECT);
    real.register_types().await.unwrap();
    let nothing = node(&real, "doc:none.md").await;
    assert!(matches!(nothing, Err(StorageError::Missing(key)) if key == "doc:none.md"));

    let other = graph(&hub, Uuid::from_u128(8));
    let Err(StorageError::Other(e)) = ontology_with_counts(&other).await else {
        panic!("another project's graph was read");
    };
    let e = e.downcast::<CanonicalError>().unwrap();
    assert!(matches!(*e, CanonicalError::NotFound { .. }), "{e:?}");
}

/// A project nobody has indexed: graph-storage knows none of its types.
#[tokio::test]
async fn a_graph_nobody_filled_is_not_found() {
    let (hub, _) = hub();
    let real = graph(&hub, PROJECT);
    let sections = ["section".to_owned()];
    let refusals = [
        overview(&real, &[], 4000).await.err(),
        ontology_with_counts(&real).await.err(),
        search(&real, "x", &sections, 5).await.err(),
        node(&real, "doc:a.md").await.err(),
        subgraph(&real, "doc:a.md", 2, &[], &[], 300).await.err(),
    ];
    for e in refusals {
        let said = match e {
            Some(StorageError::Missing(_)) => continue,
            Some(StorageError::Other(e)) => e.downcast::<CanonicalError>().unwrap(),
            e => panic!("{e:?}"),
        };
        assert!(matches!(*said, CanonicalError::NotFound { .. }), "{said:?}");
    }
}
