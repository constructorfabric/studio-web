//! The read model, against the engine the assembly runs.
//!
//! The claim is that a query answered from Postgres is the query the graph
//! path would have answered — same rows, same order, same totals, same
//! groups — because a tenant moves from one to the other when its fill
//! completes. So most of what follows asks both the same question over the
//! same objects and compares. The server comes from [`crate::test_pg`].

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::OnceCell;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::super::migrations::Migrator;
use super::super::mutate::{self, Operation};
use super::super::ontology::Ontology;
use super::super::query::{Outcome, Query};
use super::super::service::DomainModelService;
use super::super::store::{DomainStore, InMemoryDomainStore};
use super::super::validate::ValidateMode;
use super::{DomainMirror, FillState, IndexedDomainStore, fill_tenant, object_rows};

static MIGRATED: OnceCell<String> = OnceCell::const_new();

async fn dsn() -> &'static str {
    MIGRATED
        .get_or_init(|| async {
            crate::test_pg::migrated_database("domain_mirror", |dsn| async move {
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

async fn mirror() -> Arc<DomainMirror> {
    let conn = connect_db(dsn().await, ConnectOpts::default())
        .await
        .expect("connect");
    Arc::new(DomainMirror::new(
        DBProvider::<anyhow::Error>::new(conn).db(),
    ))
}

/// A caller in a tenant of its own: the suite shares one database and keeps
/// itself apart by tenant, so every test makes its tenants anew
/// (`Uuid::new_v4`) — two tests on one tenant clear and fill each other's rows.
fn ctx_in(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_string()])
        .build()
        .expect("test security context")
}

/// A fixture kit's model, as a kit that took `risk` out of the core
/// writes it (ADR-0070): the type whole, by its id, a project's phase and
/// the project's relation to its risks.
fn risks_overlay() -> super::super::kit_overlay::KitOverlay {
    let risk = json!({
        "id": "risk",
        "bucket": "planning",
        "name": "Risk",
        "kind": "governance record",
        "description": "A scoped uncertainty that may affect delivery or outcomes.",
        "meta": {},
        "properties": [
            {"name": "id", "type": "EntityId", "required": true, "description": "", "relationLabel": "", "override": true},
            {"name": "title", "type": "string", "required": true, "description": "", "relationLabel": "", "override": true},
            {"name": "scope_ref", "type": "EntityRef", "required": true, "description": "", "relationLabel": ""},
            {"name": "category", "type": "schedule | cost | technical | security | compliance | operational", "description": "", "relationLabel": ""},
            {"name": "probability", "type": "0..1", "description": "", "relationLabel": ""},
            {"name": "impact", "type": "low | medium | high | critical", "description": "", "relationLabel": ""},
            {"name": "score", "type": "decimal?", "description": "", "relationLabel": ""},
            {"name": "owner_ref", "type": "ActorRef?", "description": "", "relationLabel": ""},
            {"name": "mitigation_ref", "type": "EntityRef?", "description": "", "relationLabel": ""},
            {"name": "status", "type": "identified | analyzing | mitigating | accepted | closed", "description": "", "relationLabel": ""},
            {"name": "owned_by", "type": "Person", "description": "", "relation": "person", "relationType": "member", "relationLabel": "owned by", "required": false, "extends": "edge"},
            {"name": "mitigated_by", "type": "WorkItem", "description": "", "relation": "work-item", "relationType": "references", "relationLabel": "mitigated by", "required": false, "extends": "edge"},
            {"name": "assessed_as", "type": "Evidence", "description": "", "relation": "evidence", "relationType": "derives", "relationLabel": "assessed as", "required": false, "extends": "link"}
        ],
        "layer": "product",
        "abstract": false,
        "extends": "managed-object"
    });
    serde_json::from_value(json!({
        "types": [{"name": "risk", "id": "risk", "label": "Risk",
            "description": "A scoped uncertainty that may affect delivery or outcomes.",
            "entity": risk}],
        "fields": [
            {"on": "project", "name": "phase", "type": "idea | discovery | build | run", "description": "The phase the project is in"},
            {"on": "project", "name": "phase_since", "type": "timestamp?", "description": "When the project entered its phase"}
        ],
        "lifecycles": [{"on": "project", "field": "phase", "states": ["idea", "discovery", "build", "run"],
            "initial": "idea", "transitions": [
                {"name": "discover", "from": ["idea"], "to": "discovery"},
                {"name": "build", "from": ["discovery"], "to": "build"},
                {"name": "launch", "from": ["build"], "to": "run"},
                {"name": "rethink", "from": ["discovery", "build"], "to": "idea"},
                {"name": "rework", "from": ["run"], "to": "build"}
            ]}],
        "properties": [{"on": "project", "property": {"name": "tracks", "type": "Risk", "description": "",
            "relation": "risk", "relationType": "composes", "relationLabel": "tracks", "required": false, "extends": "edge"}}]
    }))
    .expect("the fixture kit's model")
}

/// The same objects behind two services: one reads the graph (the in-memory
/// store), the other the read model in front of it.
struct Pair {
    graph: DomainModelService,
    sql: DomainModelService,
    inner: Arc<InMemoryDomainStore>,
    mirror: Arc<DomainMirror>,
    ctx: SecurityContext,
}

impl Pair {
    async fn new(tenant: Uuid) -> Self {
        let inner = Arc::new(InMemoryDomainStore::default());
        let mirror = mirror().await;
        let pair = Self {
            graph: DomainModelService::new(inner.clone()),
            sql: DomainModelService::new(Arc::new(IndexedDomainStore::new(
                inner.clone(),
                mirror.clone(),
            ))),
            inner,
            mirror,
            ctx: ctx_in(tenant),
        };
        // The objects below are risks, which a kit brings (ADR-0070): the
        // organization's model carries it, as a base kit.
        let overlay = risks_overlay();
        for service in [&pair.sql, &pair.graph] {
            service
                .sync_kit_model(&pair.ctx, "fx-risks", "1", Some(&overlay))
                .await
                .expect("the kit's model");
        }
        pair
    }

    /// Written through the read model's store, so both halves have it.
    async fn write(&self, ops: Value) {
        let ops: Vec<Operation> = serde_json::from_value(ops).expect("operations");
        mutate::run(&self.sql, &self.ctx, ops, ValidateMode::Off)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
    }

    async fn fill(&self) {
        // The organization's model, kits and all, as the service hands it.
        let model = self.graph.tenant_model(&self.ctx).await.expect("model");
        fill_tenant(
            self.inner.as_ref() as &dyn DomainStore,
            &self.mirror,
            &FillState::default(),
            &self.ctx,
            &model,
        )
        .await
        .expect("fill");
    }

    async fn both(&self, ty: &str, body: Value) -> (Outcome, Outcome) {
        let q = query(ty, body);
        let g = self
            .graph
            .query(&self.ctx, &q)
            .await
            .unwrap_or_else(|e| panic!("graph: {e:?}"));
        let s = self
            .sql
            .query(&self.ctx, &q)
            .await
            .unwrap_or_else(|e| panic!("sql: {e:?}"));
        assert_eq!(g.source, "graph");
        assert_eq!(
            s.source, "read_model",
            "the fill should have made the read model answer"
        );
        (g, s)
    }

    async fn same(&self, ty: &str, body: Value) -> Value {
        let (g, s) = self.both(ty, body.clone()).await;
        let (g, s) = (shape(&g), shape(&s));
        assert_eq!(g, s, "graph and read model differ on {ty} {body}");
        s
    }
}

fn query(ty: &str, body: Value) -> Query {
    let mut body = body;
    let aggregate = body
        .as_object_mut()
        .and_then(|o| o.remove("aggregate"))
        .map(|a| serde_json::from_value(a).expect("aggregate"));
    let offset = body
        .as_object_mut()
        .and_then(|o| o.remove("offset"))
        .and_then(|o| o.as_u64())
        .map(|o| o as usize);
    Query {
        type_ref: ty.to_string(),
        selection: serde_json::from_value(body).expect("selection"),
        aggregate,
        offset,
        ..Default::default()
    }
}

fn shape(o: &Outcome) -> Value {
    json!({
        "items": o.rows.items.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
        "total": o.rows.total,
        "complete": o.rows.complete,
        "groups": o.groups.as_ref().map(|gs| gs.iter().map(|g| {
            let mut out = json!({"key": g.key, "count": g.count});
            for (k, v) in &g.folds {
                out[k] = v.clone();
            }
            out
        }).collect::<Vec<_>>()),
    })
}

fn names(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            r["value"]["title"]
                .as_str()
                .or(r["value"]["name"].as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect()
}

/// Risks with numbers, text, absent and null fields, and a list; teams that
/// deliver projects.
async fn seeded() -> Pair {
    let p = Pair::new(Uuid::new_v4()).await;
    p.write(json!([
        {"op": "upsert", "type": "risk", "key": "r1", "value": {"title": "DB outage", "score": 0.9, "impact": "critical", "status": "mitigating"}},
        {"op": "upsert", "type": "risk", "key": "r2", "value": {"title": "Late vendor", "score": 0.5, "impact": "high", "status": "identified"}},
        {"op": "upsert", "type": "risk", "key": "r3", "value": {"title": "db schema drift", "score": 0.2, "impact": "low", "status": "closed"}},
        {"op": "upsert", "type": "risk", "key": "r4", "value": {"title": "Key person", "impact": "high"}},
        {"op": "upsert", "type": "risk", "key": "r5", "value": {"title": "Zebra", "score": null, "impact": "medium", "status": "identified"}},
        {"op": "upsert", "type": "risk", "key": "r6", "value": {"title": "Ärger", "score": 2, "impact": "high", "status": "accepted"}},
        {"op": "upsert", "type": "risk", "key": "r7", "value": {"title": "Budget", "score": "unknown", "impact": "medium", "status": "analyzing"}},
        {"op": "upsert", "type": "team", "key": "core", "value": {"name": "Core", "aliases": ["kernel", "base"]}, "as": "core"},
        {"op": "upsert", "type": "team", "key": "edge", "value": {"name": "Edge", "aliases": []}, "as": "edge"},
        {"op": "upsert", "type": "project", "key": "apollo", "value": {"name": "Apollo", "status": "active"}, "as": "apollo"},
        {"op": "upsert", "type": "project", "key": "gemini", "value": {"name": "Gemini", "status": "paused"}, "as": "gemini"},
        {"op": "upsert", "type": "project", "key": "mercury", "value": {"name": "Mercury", "status": "active"}, "as": "mercury"},
        {"op": "link", "relation": "team.delivers", "from": "$core", "to": "$apollo"},
        {"op": "link", "relation": "team.delivers", "from": "$core", "to": "$gemini"},
        {"op": "link", "relation": "team.delivers", "from": "$edge", "to": "$gemini"},
    ]))
    .await;
    p.fill().await;
    p
}

#[tokio::test]
async fn files_and_their_subtypes_share_fields_in_both_readers() {
    let p = Pair::new(Uuid::new_v4()).await;
    p.write(json!([
        {"op":"upsert", "type":"file", "key":"uploaded", "value":{"name":"interview.txt", "media_type":"text/plain"}},
        {"op":"upsert", "type":"repository-file", "key":"readme", "value":{"name":"README.md", "media_type":"text/markdown", "revision":"abc"}}
    ])).await;
    p.fill().await;
    // `file` reads what extends it too; the subtype only itself.
    for (ty, total) in [("file", 2), ("repository-file", 1)] {
        let result = p.same(ty, json!({"fields":["name", "media_type"], "order_by":[{"field":"name", "direction":"asc"}]})).await;
        assert_eq!(result["total"], total, "{ty}");
        assert!(result["items"][0]["value"]["media_type"].is_string());
    }
    // `_type` narrows by the concrete type, in SQL as in memory.
    for (w, want) in [
        (
            json!({"_type": {"_eq": "repository-file"}}),
            vec!["README.md"],
        ),
        (
            json!({"_type": {"_nin": ["repository-file"]}}),
            vec!["interview.txt"],
        ),
        (
            json!({"_or": [{"_type": {"_eq": "file"}}, {"name": {"_eq": "README.md"}}]}),
            vec!["README.md", "interview.txt"],
        ),
        (json!({"_type": {"_in": []}}), vec![]),
    ] {
        let result = p
            .same("file", json!({"where": w, "order_by":[{"field":"name"}]}))
            .await;
        assert_eq!(names(&result), want, "{w}");
    }
}

/// `project_ids` reads several projects in one statement, the same as the
/// graph reads them one by one.
#[tokio::test]
async fn several_projects_answer_the_same_from_postgres() {
    let p = Pair::new(Uuid::new_v4()).await;
    let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    p.write(json!([
        {"op": "upsert", "type": "team", "key": "x", "project_id": a.to_string(), "value": {"name": "in a"}},
        {"op": "upsert", "type": "team", "key": "y", "project_id": b.to_string(), "value": {"name": "in b"}},
        {"op": "upsert", "type": "team", "key": "z", "project_id": c.to_string(), "value": {"name": "in c"}},
    ]))
    .await;
    p.fill().await;
    let q = Query::from_json(
        json!({"type": "team", "project_ids": [a.to_string(), c.to_string()],
        "order_by": [{"field": "name"}]}),
    )
    .expect("query");
    let g = p.graph.query(&p.ctx, &q).await.unwrap();
    let s = p.sql.query(&p.ctx, &q).await.unwrap();
    assert_eq!(s.source, "read_model");
    assert_eq!(shape(&g), shape(&s));
    assert_eq!(names(&shape(&s)), ["in a", "in c"]);
}

#[tokio::test]
async fn filters_answer_the_same_from_postgres_as_from_the_graph() {
    let p = seeded().await;
    for w in [
        json!({}),
        json!({"score": {"_gt": 0.5}}),
        json!({"score": {"_gte": 0.5}}),
        json!({"score": {"_lt": 1}}),
        json!({"score": {"_eq": 2}}),
        json!({"score": {"_neq": 0.5}}),
        json!({"score": {"_is_null": true}}),
        json!({"score": {"_is_null": false}}),
        json!({"_not": {"score": {"_lt": 0.3}}}),
        json!({"impact": {"_in": ["high", "critical"]}}),
        json!({"impact": {"_nin": ["high", "critical"]}}),
        json!({"impact": {"_in": []}}),
        json!({"status": {"_neq": "closed"}}),
        json!({"status": {"_gt": "identified"}}),
        json!({"title": {"_contains": "db"}}),
        json!({"title": {"_contains": "OUTAGE"}}),
        json!({"title": {"_ilike": "%DB%"}}),
        json!({"title": {"_ilike": "db%"}}),
        json!({"title": {"_nilike": "%outage%"}}),
        json!({"impact": {"_ilike": "h_gh"}}),
        json!({"status": {"_nilike": "C%"}}),
        json!({"score": {"_ilike": "0.%"}}),
        json!({"score": {"_nilike": "%5"}}),
        json!({"_or": [{"impact": {"_eq": "low"}}, {"score": {"_gte": 0.9}}]}),
        json!({"_and": [{"impact": {"_eq": "high"}}, {"_not": {"status": {"_is_null": true}}}]}),
        json!({"score": {"_eq": "unknown"}}),
        json!({"score": {"_gt": "a"}}),
        // Equality as containment, mixed with the typed reading: a string
        // never equals a number, nor a number a string.
        json!({"score": {"_in": ["unknown", 2]}}),
        json!({"score": {"_nin": ["unknown", 2]}}),
        json!({"score": {"_neq": "unknown"}}),
        json!({"impact": {"_in": ["high", 2]}}),
        json!({"_or": [{"impact": {"_eq": "low"}}, {"status": {"_eq": "closed"}}]}),
    ] {
        p.same("risk", json!({"where": w, "limit": 200})).await;
    }
    // A list past the OR form's length is one test of the list.
    let mut long: Vec<Value> = (0..30).map(|i| json!(format!("level-{i}"))).collect();
    long.push(json!("high"));
    long.push(json!("unknown"));
    for w in [
        json!({"impact": {"_in": long}}),
        json!({"score": {"_in": long}}),
        json!({"impact": {"_nin": long}}),
    ] {
        p.same("risk", json!({"where": w, "limit": 200})).await;
    }
    let all = p.same("risk", json!({"limit": 200})).await;
    let id = all["items"][0]["id"].clone();
    let one = p.same("risk", json!({"where": {"id": {"_eq": id}}})).await;
    assert_eq!(one["total"], json!(1));

    for w in [
        json!({"aliases": {"_contains": "kernel"}}),
        json!({"aliases": {"_contains": "KERNEL"}}),
        json!({"name": {"_contains": "or"}}),
        json!({"name": {"_ilike": "c%"}}),
        json!({"name": {"_ilike": "C_RE"}}),
        json!({"aliases": {"_ilike": "%"}}),
        json!({"aliases": {"_nilike": "%"}}),
        // A list holding a value does not equal it, in either reader.
        json!({"aliases": {"_eq": "kernel"}}),
        json!({"aliases": {"_in": ["kernel", "base"]}}),
        json!({"aliases": {"_neq": "kernel"}}),
        json!({"name": {"_in": ["Core", "Nobody"]}}),
    ] {
        p.same("team", json!({"where": w})).await;
    }
}

#[tokio::test]
async fn orders_and_pages_answer_the_same() {
    let p = seeded().await;
    let by_title = p
        .same(
            "risk",
            json!({"order_by": [{"field": "title"}], "limit": 200}),
        )
        .await;
    // Byte order, as the in-memory path has it: upper case before lower,
    // and the umlaut after every ASCII letter.
    assert_eq!(
        names(&by_title),
        [
            "Budget",
            "DB outage",
            "Key person",
            "Late vendor",
            "Zebra",
            "db schema drift",
            "Ärger"
        ]
    );
    for body in [
        json!({"order_by": [{"field": "title", "direction": "desc"}]}),
        json!({"order_by": [{"field": "impact"}, {"field": "title", "direction": "desc"}]}),
        json!({"order_by": [{"field": "status", "direction": "desc"}]}),
        json!({"order_by": [{"field": "title"}], "offset": 2, "limit": 3}),
        json!({"order_by": [{"field": "title"}], "offset": 50}),
        json!({"where": {"impact": {"_eq": "high"}}, "order_by": [{"field": "title"}], "limit": 1}),
        json!({"fields": ["title"], "order_by": [{"field": "title"}]}),
    ] {
        p.same("risk", body).await;
    }
    // Numbers by value with the absent ones last, both ways. The one risk
    // whose score is text is left out: two kinds have no order between them.
    for dir in ["asc", "desc"] {
        let body = json!({
            "where": {"_not": {"score": {"_eq": "unknown"}}},
            "order_by": [{"field": "score", "direction": dir}],
        });
        let out = p.same("risk", body).await;
        let last: Vec<String> = names(&out).into_iter().rev().take(2).collect();
        assert!(
            last.contains(&"Key person".to_string()) && last.contains(&"Zebra".to_string()),
            "{out}"
        );
    }
}

/// Every row once, in the order of the whole listing, page by page.
async fn walk(
    s: &DomainModelService,
    ctx: &SecurityContext,
    ty: &str,
    body: &Value,
) -> Vec<String> {
    let mut q = query(ty, body.clone());
    let mut ids = Vec::new();
    loop {
        let out = s.query(ctx, &q).await.unwrap_or_else(|e| panic!("{e:?}"));
        ids.extend(out.rows.items.iter().map(|r| r.id.clone()));
        match out.next_cursor {
            Some(c) => q.cursor = Some(c),
            None => return ids,
        }
    }
}

#[tokio::test]
async fn cursors_walk_the_same_pages_from_postgres_as_from_the_graph() {
    let p = seeded().await;
    let no_text_score = json!({"_not": {"score": {"_eq": "unknown"}}});
    for (order, filter) in [
        (json!([{"field": "title"}]), json!({})),
        (json!([{"field": "title", "direction": "desc"}]), json!({})),
        (
            json!([{"field": "impact"}, {"field": "title", "direction": "desc"}]),
            json!({}),
        ),
        // Absent and null scores sit last both ways; a page boundary on them
        // has to find what follows.
        (json!([{"field": "score"}]), no_text_score.clone()),
        (
            json!([{"field": "score", "direction": "desc"}]),
            no_text_score.clone(),
        ),
        (
            json!([{"field": "status", "direction": "desc"}, {"field": "score"}]),
            no_text_score,
        ),
        (json!([]), json!({})),
    ] {
        let whole = json!({"where": filter, "order_by": order, "limit": 200});
        let (g, s) = p.both("risk", whole.clone()).await;
        let expected: Vec<String> = s.rows.items.iter().map(|r| r.id.clone()).collect();
        assert_eq!(
            expected,
            g.rows
                .items
                .iter()
                .map(|r| r.id.clone())
                .collect::<Vec<_>>(),
            "{whole}"
        );
        for limit in [1, 2, 3] {
            let paged = json!({"where": filter, "order_by": order, "limit": limit});
            assert_eq!(
                walk(&p.graph, &p.ctx, "risk", &paged).await,
                expected,
                "graph {paged}"
            );
            assert_eq!(
                walk(&p.sql, &p.ctx, "risk", &paged).await,
                expected,
                "sql {paged}"
            );
        }
    }
    // A cursor from one executor reads on in the other: the read model can
    // fill between two pages.
    let body = json!({"order_by": [{"field": "title"}], "limit": 3});
    let first = p
        .graph
        .query(&p.ctx, &query("risk", body.clone()))
        .await
        .unwrap();
    let mut q = query("risk", body);
    q.cursor = first.next_cursor;
    let rest = p.sql.query(&p.ctx, &q).await.unwrap();
    assert_eq!(names(&shape(&rest))[0], "Late vendor");
}

#[tokio::test]
async fn relations_both_ways_and_nested_answer_the_same() {
    let p = seeded().await;
    let teams = p
        .same(
            "team",
            json!({"order_by": [{"field": "name"}], "include": {"delivers": {"order_by": [{"field": "name"}]}}}),
        )
        .await;
    assert_eq!(
        teams["items"][0]["relations"]["delivers"]["total"],
        json!(2)
    );

    let projects = p
        .same(
            "project",
            json!({"order_by": [{"field": "name"}], "include": {"~delivers": {"order_by": [{"field": "name"}]}}}),
        )
        .await;
    let gemini = &projects["items"][1];
    assert_eq!(gemini["value"]["name"], json!("Gemini"));
    assert_eq!(names(&gemini["relations"]["~delivers"]), ["Core", "Edge"]);
    assert_eq!(
        projects["items"][2]["relations"]["~delivers"]["total"],
        json!(0)
    );

    p.same(
        "team",
        json!({"include": {"delivers": {"where": {"status": {"_eq": "active"}}, "limit": 1,
            "include": {"~delivers": {"fields": ["name"]}}}}}),
    )
    .await;
}

#[tokio::test]
async fn aggregates_answer_the_same() {
    let p = seeded().await;
    let by_impact = p
        .same(
            "risk",
            json!({"aggregate": {"group_by": ["impact"]}, "limit": 1}),
        )
        .await;
    assert_eq!(by_impact["groups"][0], json!({"key": ["high"], "count": 3}));
    p.same(
        "risk",
        json!({"aggregate": {"group_by": ["impact", "status"]}}),
    )
    .await;
    p.same("risk", json!({"aggregate": {"group_by": ["score"]}}))
        .await;
    p.same(
        "risk",
        json!({"where": {"impact": {"_eq": "high"}}, "aggregate": {"group_by": []}}),
    )
    .await;
}

#[tokio::test]
async fn writes_after_the_fill_reach_the_read_model() {
    let p = seeded().await;
    p.write(json!([
        {"op": "upsert", "type": "risk", "key": "r8", "value": {"title": "New", "score": 0.7, "impact": "low"}, "as": "r8"},
        {"op": "patch", "id": "$r8", "set": {"impact": "critical"}},
    ]))
    .await;
    let all = p
        .same(
            "risk",
            json!({"where": {"impact": {"_eq": "critical"}}, "order_by": [{"field": "title"}]}),
        )
        .await;
    assert_eq!(names(&all), ["DB outage", "New"]);

    let gemini = p
        .same("project", json!({"where": {"name": {"_eq": "Gemini"}}}))
        .await;
    let core = p
        .same("team", json!({"where": {"name": {"_eq": "Core"}}}))
        .await;
    p.write(json!([
        {"op": "unlink", "relation": "team.delivers", "from": core["items"][0]["id"], "to": gemini["items"][0]["id"]},
        {"op": "delete", "id": all["items"][1]["id"]},
    ]))
    .await;
    let teams = p
        .same(
            "team",
            json!({"order_by": [{"field": "name"}], "include": {"delivers": {}}}),
        )
        .await;
    assert_eq!(
        teams["items"][0]["relations"]["delivers"]["total"],
        json!(1)
    );
    let critical = p
        .same("risk", json!({"where": {"impact": {"_eq": "critical"}}}))
        .await;
    assert_eq!(
        names(&critical),
        ["DB outage"],
        "the deleted risk left both"
    );
}

#[tokio::test]
async fn an_unfilled_tenant_reads_the_graph_and_starts_a_fill() {
    let tenant = Uuid::new_v4();
    let inner = Arc::new(InMemoryDomainStore::default());
    let store = IndexedDomainStore::new(inner.clone(), mirror().await);
    let ctx = ctx_in(tenant);
    let model = Ontology::load();
    assert!(store.read_model(&ctx, &model).await.is_none());
    // The fill runs in the background; it finds nothing and declares the
    // tenant complete.
    for _ in 0..50 {
        if store.read_model(&ctx, &model).await.is_some() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the fill never completed");
}

// ── ADR-0035 on the SQL path: what a project-scoped grant lets through ─────

use super::super::access::{Access, AccessError, ObjectPolicy, TenantParents};
use toolkit_security::{AccessScope, ScopeConstraint, ScopeFilter, pep_properties};

/// An organization with two projects, made anew by every test that needs one:
/// the read model keeps tests apart only by tenant, and two tests filling the
/// same organization see each other's rows.
#[derive(Clone, Copy)]
struct Org {
    org: Uuid,
    mine: Uuid,
    theirs: Uuid,
}

impl Org {
    fn new() -> Self {
        Self {
            org: Uuid::new_v4(),
            mine: Uuid::new_v4(),
            theirs: Uuid::new_v4(),
        }
    }
}

struct Tree(Org);
#[async_trait::async_trait]
impl TenantParents for Tree {
    async fn parent_of(&self, _ctx: &SecurityContext, t: Uuid) -> Option<Uuid> {
        (t == self.0.mine || t == self.0.theirs).then_some(self.0.org)
    }
}

/// The caller may read one project of the organization: `mine`.
struct OneProject(Org);
#[async_trait::async_trait]
impl ObjectPolicy for OneProject {
    async fn access(
        &self,
        ctx: &SecurityContext,
        _action: &str,
        _entity: Option<&str>,
    ) -> Result<Access, AccessError> {
        let only = ScopeFilter::in_uuids(pep_properties::OWNER_TENANT_ID, vec![self.0.mine]);
        let subtree =
            ScopeFilter::InTenantSubtree(toolkit_security::InTenantSubtreeScopeFilter::new(
                pep_properties::OWNER_TENANT_ID,
                toolkit_security::ScopeValue::Uuid(self.0.org),
            ));
        Ok(Access::new(
            ctx,
            AccessScope::from_constraints(vec![ScopeConstraint::new(vec![subtree, only])]),
            Some(Arc::new(Tree(self.0))),
        ))
    }
}

#[tokio::test]
async fn a_project_grant_narrows_the_sql_root_its_total_and_its_relations() {
    let org = Org::new();
    let (mine, theirs) = (org.mine, org.theirs);
    let p = Pair::new(org.org).await;
    p.write(json!([
        {"op": "upsert", "type": "team", "key": "core", "project_id": mine.to_string(), "value": {"name": "core"}, "as": "core"},
        {"op": "upsert", "type": "project", "key": "apollo", "project_id": mine.to_string(), "value": {"name": "apollo"}, "as": "a"},
        {"op": "upsert", "type": "project", "key": "gemini", "project_id": theirs.to_string(), "value": {"name": "gemini"}, "as": "g"},
        {"op": "link", "relation": "team.delivers", "from": "$core", "to": "$a"},
        {"op": "link", "relation": "team.delivers", "from": "$core", "to": "$g"},
    ]))
    .await;
    p.fill().await;
    let narrowed = DomainModelService::new(Arc::new(IndexedDomainStore::new(
        p.inner.clone(),
        p.mirror.clone(),
    )))
    .with_policy(Arc::new(OneProject(org)));

    let out = narrowed
        .query(&p.ctx, &query("project", json!({})))
        .await
        .unwrap();
    assert_eq!(out.source, "read_model");
    assert_eq!(out.rows.total, 1, "a hidden row is not counted either");
    assert_eq!(out.rows.items[0].value["name"], json!("apollo"));

    let out = narrowed
        .query(
            &p.ctx,
            &query("project", json!({"aggregate": {"group_by": []}})),
        )
        .await
        .unwrap();
    assert_eq!(out.groups.unwrap()[0].count, 1);

    let out = narrowed
        .query(&p.ctx, &query("team", json!({"include": {"delivers": {}}})))
        .await
        .unwrap();
    assert_eq!(out.rows.items[0].relations["delivers"].total, 1);
}

/// The caller may read every type but `project`.
struct NoProjects;
#[async_trait::async_trait]
impl ObjectPolicy for NoProjects {
    async fn access(
        &self,
        ctx: &SecurityContext,
        _action: &str,
        entity: Option<&str>,
    ) -> Result<Access, AccessError> {
        if entity == Some("project") {
            return Err(AccessError::Denied);
        }
        Ok(Access::new(ctx, AccessScope::allow_all(), None))
    }
}

/// A related type the caller may not read is left out of a filter on
/// related objects and of `include` in SQL too, with a warning.
#[tokio::test]
async fn a_related_type_is_read_under_its_own_grant_in_sql() {
    let p = seeded().await;
    let narrowed = DomainModelService::new(Arc::new(IndexedDomainStore::new(
        p.inner.clone(),
        p.mirror.clone(),
    )))
    .with_policy(Arc::new(NoProjects));
    let q = query(
        "team",
        json!({"where": {"delivers": {"status": {"_eq": "active"}}}}),
    );
    assert_eq!(p.sql.query(&p.ctx, &q).await.unwrap().rows.total, 1);
    let out = narrowed.query(&p.ctx, &q).await.unwrap();
    assert_eq!(out.source, "read_model");
    assert_eq!(out.rows.total, 0);
    assert!(
        out.warnings.iter().any(|w| w.contains("`project`")),
        "{:?}",
        out.warnings
    );
    let out = narrowed
        .query(&p.ctx, &query("team", json!({"include": {"delivers": {}}})))
        .await
        .unwrap();
    assert_eq!(out.rows.total, 2);
    assert!(
        out.rows
            .items
            .iter()
            .all(|r| r.relations["delivers"].total == 0)
    );
}

/// The SQL reader counts only when its page cannot say how many match: the
/// total must be the graph's at every page shape, including past the end.
#[tokio::test]
async fn totals_match_at_every_page_shape() {
    let p = seeded().await;
    let order = json!([{"field": "title", "direction": "asc"}]);
    for (limit, offset) in [
        (1, 0),
        (3, 0),
        (7, 0),
        (8, 0),
        (200, 0),
        (3, 3),
        (3, 6),
        (3, 7),
        (3, 9),
        (200, 5),
    ] {
        let page = p
            .same(
                "risk",
                json!({"limit": limit, "offset": offset, "order_by": order}),
            )
            .await;
        assert_eq!(page["total"], json!(7), "limit {limit} offset {offset}");
    }
    let narrowed = p
        .same(
            "risk",
            json!({"where": {"impact": {"_eq": "high"}}, "limit": 2, "offset": 2}),
        )
        .await;
    assert_eq!(narrowed["total"], json!(3));
}

// ── Several scopes at once, and a gear's counts without rows ───────────────

const SCOPE_A: Uuid = Uuid::from_u128(0xd0d2);
const SCOPE_B: Uuid = Uuid::from_u128(0xd0d3);
const SCOPE_C: Uuid = Uuid::from_u128(0xd0d4);

/// Risks in three projects and one in the organization.
async fn scoped(tenant: Uuid) -> Pair {
    let p = Pair::new(tenant).await;
    p.write(json!([
        {"op": "upsert", "type": "risk", "key": "a1", "project_id": SCOPE_A.to_string(), "value": {"title": "A1", "impact": "high"}},
        {"op": "upsert", "type": "risk", "key": "a2", "project_id": SCOPE_A.to_string(), "value": {"title": "A2", "impact": "low"}},
        {"op": "upsert", "type": "risk", "key": "b1", "project_id": SCOPE_B.to_string(), "value": {"title": "B1", "impact": "high"}},
        {"op": "upsert", "type": "risk", "key": "c1", "project_id": SCOPE_C.to_string(), "value": {"title": "C1", "impact": "high"}},
        {"op": "upsert", "type": "risk", "key": "o1", "value": {"title": "Org", "impact": "high"}},
    ]))
    .await;
    p.fill().await;
    p
}

impl Pair {
    /// A gear's read (`query_bulk`, what the port runs) from both readers,
    /// compared.
    async fn same_bulk(&self, body: Value) -> Value {
        let q = Query::from_json(body.clone()).expect("query");
        let g = self
            .graph
            .query_bulk(&self.ctx, &q)
            .await
            .unwrap_or_else(|e| panic!("graph: {e:?}"));
        let s = self
            .sql
            .query_bulk(&self.ctx, &q)
            .await
            .unwrap_or_else(|e| panic!("sql: {e:?}"));
        assert_eq!((g.source, s.source), ("graph", "read_model"));
        let (g, s) = (shape(&g), shape(&s));
        assert_eq!(g, s, "graph and read model differ on {body}");
        s
    }
}

#[tokio::test]
async fn several_scopes_answer_the_same_as_one_at_a_time() {
    let p = scoped(Uuid::new_v4()).await;
    let (a, b) = (SCOPE_A.to_string(), SCOPE_B.to_string());
    let order = json!([{"field": "title"}]);

    let both = p
        .same_bulk(json!({"type": "risk", "project_ids": [a, b], "order_by": order}))
        .await;
    assert_eq!(names(&both), ["A1", "A2", "B1"]);
    assert_eq!(both["total"], json!(3));

    // One scope in a list is the scope alone.
    let listed = p
        .same_bulk(json!({"type": "risk", "project_ids": [a], "order_by": order}))
        .await;
    let alone = p
        .same_bulk(json!({"type": "risk", "project_id": a, "order_by": order}))
        .await;
    assert_eq!(listed, alone);

    // Repeated and blank entries are one scope and none.
    let repeated = p
        .same_bulk(json!({"type": "risk", "project_ids": [a, " ", a], "order_by": order}))
        .await;
    assert_eq!(repeated, alone);

    // No scope at all matches nothing, not everything.
    let none = p
        .same_bulk(json!({"type": "risk", "project_ids": []}))
        .await;
    assert_eq!(none["total"], json!(0));

    let refused = Query::from_json(json!({"type": "risk", "project_id": a, "project_ids": [b]}));
    assert!(refused.is_err(), "one or the other");
}

#[tokio::test]
async fn counts_without_rows_answer_the_same() {
    let p = scoped(Uuid::new_v4()).await;
    let (a, b) = (SCOPE_A.to_string(), SCOPE_B.to_string());

    let grouped = p
        .same_bulk(json!({
            "type": "risk",
            "project_ids": [a, b],
            "aggregate": {"group_by": ["impact"]},
            "limit": 0,
        }))
        .await;
    assert_eq!(grouped["items"], json!([]), "no row is read");
    assert_eq!(grouped["total"], json!(3), "the groups' sum");
    assert_eq!(
        grouped["groups"],
        json!([{"key": ["high"], "count": 2}, {"key": ["low"], "count": 1}])
    );

    // Without an aggregate the count stands alone.
    let counted = p
        .same_bulk(json!({"type": "risk", "project_ids": [a], "limit": 0}))
        .await;
    assert_eq!(counted["items"], json!([]));
    assert_eq!(counted["total"], json!(2));

    // Over the whole tenant, every scope and none.
    let all = p
        .same_bulk(json!({"type": "risk", "aggregate": {"group_by": []}, "limit": 0}))
        .await;
    assert_eq!(all["total"], json!(5));
    assert_eq!(all["groups"], json!([{"key": [], "count": 5}]));
}

/// What made a project's read slow (studio-web#1077): the PDP was asked
/// about every owner of the type in the organization, and the read then
/// went through all their rows. Scopes narrow the owners first.
#[tokio::test]
async fn scopes_narrow_the_owners_the_pdp_is_asked_about() {
    let tenant = Uuid::new_v4();
    let p = scoped(tenant).await;
    let model = p.graph.tenant_model(&p.ctx).await.expect("model");
    let entity = model.resolve_entity_id("risk").expect("risk");
    let types = vec![super::super::gts::node_type_id(&entity)];

    let mut every = p.mirror.owners(tenant, &types, None).await.unwrap();
    every.sort();
    let mut expected = vec![SCOPE_A, SCOPE_B, SCOPE_C, tenant];
    expected.sort();
    assert_eq!(every, expected);

    let asked = [SCOPE_A.to_string(), SCOPE_B.to_string()];
    let mut narrowed = p.mirror.owners(tenant, &types, Some(&asked)).await.unwrap();
    narrowed.sort();
    assert_eq!(narrowed, [SCOPE_A, SCOPE_B]);
}

/// A project grant still decides over several scopes: the rows of a project
/// the caller may not read are neither listed nor counted.
#[tokio::test]
async fn a_project_grant_narrows_several_scopes_too() {
    let org = Org::new();
    let (mine, theirs) = (org.mine, org.theirs);
    let p = Pair::new(org.org).await;
    p.write(json!([
        {"op": "upsert", "type": "project", "key": "apollo", "project_id": mine.to_string(), "value": {"name": "apollo"}},
        {"op": "upsert", "type": "project", "key": "gemini", "project_id": theirs.to_string(), "value": {"name": "gemini"}},
    ]))
    .await;
    p.fill().await;
    let narrowed = DomainModelService::new(Arc::new(IndexedDomainStore::new(
        p.inner.clone(),
        p.mirror.clone(),
    )))
    .with_policy(Arc::new(OneProject(org)));
    let q = Query::from_json(json!({
        "type": "project",
        "project_ids": [mine.to_string(), theirs.to_string()],
        "aggregate": {"group_by": []},
        "limit": 0,
    }))
    .unwrap();
    let out = narrowed.query_bulk(&p.ctx, &q).await.unwrap();
    assert_eq!(out.source, "read_model");
    assert_eq!(out.rows.total, 1);
    assert_eq!(out.groups.unwrap()[0].count, 1);
}

// ── Writes the graph took only part of, or whose answer was lost ───────────

use super::super::ontology::{EdgeType, NodeType};
use super::super::store::{
    EdgeUpsert, EdgeView, NodeUpsert, ObjectNode, WRITE_DEADLINE, WRITE_REFUSED,
};

/// How [`Flaky`] fails a node write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Failure {
    /// Nothing fails.
    None,
    /// The graph took the batch and the answer never came back.
    LostAnswer,
    /// The graph refused the batch at admission: nothing was stored.
    Refused,
    /// The graph took the batch, the answer never came back, and reading
    /// the objects back fails too.
    LostAnswerUnreadable,
    /// A batch of more than one object runs out of time and stores nothing.
    DeadlineOverOne,
}

/// The in-memory graph, with writes that fail the way the real one's can.
struct Flaky {
    inner: Arc<InMemoryDomainStore>,
    failure: Failure,
}

#[async_trait::async_trait]
impl DomainStore for Flaky {
    async fn register_meta_types(&self, ctx: &SecurityContext) -> anyhow::Result<()> {
        self.inner.register_meta_types(ctx).await
    }
    async fn register_types(
        &self,
        ctx: &SecurityContext,
        node_types: &[NodeType],
        edge_types: &[EdgeType],
    ) -> anyhow::Result<Vec<String>> {
        self.inner.register_types(ctx, node_types, edge_types).await
    }
    async fn create_relation(
        &self,
        ctx: &SecurityContext,
        edge_type_id: &str,
        from: &str,
        to: &str,
        discriminator: Option<&str>,
        payload: Option<Value>,
    ) -> anyhow::Result<()> {
        self.inner
            .create_relation(ctx, edge_type_id, from, to, discriminator, payload)
            .await
    }
    async fn get_object(
        &self,
        ctx: &SecurityContext,
        instance_id: &str,
    ) -> anyhow::Result<Option<ObjectNode>> {
        if self.failure == Failure::LostAnswerUnreadable {
            anyhow::bail!("graph-storage node read: unavailable");
        }
        self.inner.get_object(ctx, instance_id).await
    }
    async fn list_objects(
        &self,
        ctx: &SecurityContext,
        type_ids: &[String],
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<ObjectNode>> {
        self.inner.list_objects(ctx, type_ids, scope, limit).await
    }
    async fn upsert_nodes(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64> {
        match self.failure {
            Failure::None => self.inner.upsert_nodes(ctx, nodes).await,
            Failure::LostAnswer | Failure::LostAnswerUnreadable => {
                self.inner.upsert_nodes(ctx, nodes).await?;
                anyhow::bail!("graph-storage node batch ingest: deadline exceeded")
            }
            Failure::DeadlineOverOne if nodes.len() > 1 => {
                anyhow::bail!(
                    "graph-storage node batch ingest: {WRITE_DEADLINE}: deadline_exceeded"
                )
            }
            Failure::DeadlineOverOne => self.inner.upsert_nodes(ctx, nodes).await,
            Failure::Refused => {
                anyhow::bail!("graph-storage node batch ingest: {WRITE_REFUSED}: invalid payload")
            }
        }
    }
    async fn upsert_nodes_keeping_vectors(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64> {
        self.upsert_nodes(ctx, nodes).await
    }
    async fn upsert_edges(
        &self,
        ctx: &SecurityContext,
        edges: &[EdgeUpsert],
    ) -> anyhow::Result<u64> {
        self.inner.upsert_edges(ctx, edges).await
    }
    async fn read_edges(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<Vec<EdgeView>> {
        self.inner.read_edges(ctx, seeds).await
    }
}

fn team_upsert(key: &str) -> NodeUpsert {
    let type_id = super::super::gts::node_type_id("team");
    NodeUpsert {
        expected_version: None,
        node_key: super::super::gts::instance_id(&type_id, key),
        type_id,
        name: Some(key.to_string()),
        payload: json!({"name": key}),
    }
}

/// A write that reached the graph and answered an error (a deadline, a lost
/// answer) is read back: the rows say what the graph holds, and the tenant
/// keeps its read model rather than paying for a refill.
#[tokio::test]
async fn a_write_that_landed_but_failed_is_read_back_into_the_read_model() {
    let p = seeded().await;
    let tenant = p.ctx.subject_tenant_id();
    assert!(p.mirror.is_filled(tenant).await.unwrap());
    let store = IndexedDomainStore::new(
        Arc::new(Flaky {
            inner: p.inner.clone(),
            failure: Failure::LostAnswer,
        }),
        p.mirror.clone(),
    );
    assert!(
        store
            .upsert_nodes(&p.ctx, &[team_upsert("late")])
            .await
            .is_err()
    );
    assert!(
        p.mirror.is_filled(tenant).await.unwrap(),
        "the read model still answers for the tenant"
    );
    let out = p
        .sql
        .query(
            &p.ctx,
            &query("team", json!({"order_by": [{"field": "name"}]})),
        )
        .await
        .unwrap();
    assert_eq!(out.source, "read_model");
    assert_eq!(names(&shape(&out)), ["Core", "Edge", "late"]);
}

/// When the objects cannot be read back either, nothing says what the graph
/// holds: the tenant goes back to the graph, which has the object.
#[tokio::test]
async fn a_write_that_landed_and_cannot_be_read_back_sends_the_tenant_to_the_graph() {
    let p = seeded().await;
    let tenant = p.ctx.subject_tenant_id();
    let store = IndexedDomainStore::new(
        Arc::new(Flaky {
            inner: p.inner.clone(),
            failure: Failure::LostAnswerUnreadable,
        }),
        p.mirror.clone(),
    );
    assert!(
        store
            .upsert_nodes(&p.ctx, &[team_upsert("late")])
            .await
            .is_err()
    );
    assert!(!p.mirror.is_filled(tenant).await.unwrap());
    let out = p
        .sql
        .query(
            &p.ctx,
            &query("team", json!({"order_by": [{"field": "name"}]})),
        )
        .await
        .unwrap();
    assert_eq!(out.source, "graph");
    assert_eq!(names(&shape(&out)), ["Core", "Edge", "late"]);
}

/// A batch past the graph's deadline is written again in halves until each
/// part fits, and every object reaches the graph and the rows.
#[tokio::test]
async fn a_batch_that_runs_out_of_time_is_written_again_in_halves() {
    let p = seeded().await;
    let tenant = p.ctx.subject_tenant_id();
    let store = IndexedDomainStore::new(
        Arc::new(Flaky {
            inner: p.inner.clone(),
            failure: Failure::DeadlineOverOne,
        }),
        p.mirror.clone(),
    );
    let batch: Vec<NodeUpsert> = ["x1", "x2", "x3"].iter().map(|k| team_upsert(k)).collect();
    let n = super::super::service::upsert_in_halves(&store, &p.ctx, &batch, true)
        .await
        .expect("written in halves");
    assert_eq!(n, 3);
    assert!(p.mirror.is_filled(tenant).await.unwrap());
    let teams = p
        .same("team", json!({"order_by": [{"field": "name"}]}))
        .await;
    assert_eq!(names(&teams), ["Core", "Edge", "x1", "x2", "x3"]);
}

/// A refill over a tenant whose rows already match rewrites none of them,
/// and one whose objects changed behind the rows brings them in line.
#[tokio::test]
async fn a_refill_rewrites_only_the_rows_that_differ() {
    let p = seeded().await;
    let tenant = p.ctx.subject_tenant_id();
    let before = p.mirror.object_stamps(tenant).await.unwrap();
    p.fill().await;
    let after = p.mirror.object_stamps(tenant).await.unwrap();
    let stamps = |v: &[super::ObjectStamp]| {
        let mut v: Vec<(String, i64)> = v
            .iter()
            .map(|r| (r.instance_id.clone(), r.updated_at_ms))
            .collect();
        v.sort();
        v
    };
    assert_eq!(stamps(&before), stamps(&after), "nothing rewritten");

    // Behind the rows' back: an object added, then marked deleted.
    p.inner
        .upsert_nodes(&p.ctx, &[team_upsert("zeta")])
        .await
        .unwrap();
    p.fill().await;
    let teams = p
        .same("team", json!({"order_by": [{"field": "name"}]}))
        .await;
    assert_eq!(names(&teams), ["Core", "Edge", "zeta"]);
    let mut gone = team_upsert("zeta");
    gone.payload = json!({"name": "zeta", super::super::store::DELETED_FIELD: true});
    p.inner.upsert_nodes(&p.ctx, &[gone]).await.unwrap();
    p.fill().await;
    let teams = p
        .same("team", json!({"order_by": [{"field": "name"}]}))
        .await;
    assert_eq!(names(&teams), ["Core", "Edge"]);
}

/// A write the graph refused stored nothing: the rows still match, and the
/// tenant keeps its read model rather than paying for a refill.
#[tokio::test]
async fn a_refused_write_keeps_the_read_model() {
    let p = seeded().await;
    let tenant = p.ctx.subject_tenant_id();
    let store = IndexedDomainStore::new(
        Arc::new(Flaky {
            inner: p.inner.clone(),
            failure: Failure::Refused,
        }),
        p.mirror.clone(),
    );
    assert!(
        store
            .upsert_nodes(&p.ctx, &[team_upsert("late")])
            .await
            .is_err()
    );
    assert!(p.mirror.is_filled(tenant).await.unwrap());
    let teams = p
        .same("team", json!({"order_by": [{"field": "name"}]}))
        .await;
    assert_eq!(names(&teams), ["Core", "Edge"]);
    // Nothing fails: the write reaches both.
    let fine = IndexedDomainStore::new(
        Arc::new(Flaky {
            inner: p.inner.clone(),
            failure: Failure::None,
        }),
        p.mirror.clone(),
    );
    fine.upsert_nodes(&p.ctx, &[team_upsert("later")])
        .await
        .unwrap();
    assert!(p.mirror.is_filled(tenant).await.unwrap());
}

// ── Removing a relation: the row goes only when the edge does ──────────────

/// The in-memory graph, whose walk for a relation to delete is always cut.
struct CutWalk(Arc<InMemoryDomainStore>);

#[async_trait::async_trait]
impl DomainStore for CutWalk {
    async fn register_meta_types(&self, ctx: &SecurityContext) -> anyhow::Result<()> {
        self.0.register_meta_types(ctx).await
    }
    async fn register_types(
        &self,
        ctx: &SecurityContext,
        node_types: &[NodeType],
        edge_types: &[EdgeType],
    ) -> anyhow::Result<Vec<String>> {
        self.0.register_types(ctx, node_types, edge_types).await
    }
    async fn create_relation(
        &self,
        ctx: &SecurityContext,
        edge_type_id: &str,
        from: &str,
        to: &str,
        discriminator: Option<&str>,
        payload: Option<Value>,
    ) -> anyhow::Result<()> {
        self.0
            .create_relation(ctx, edge_type_id, from, to, discriminator, payload)
            .await
    }
    async fn get_object(
        &self,
        ctx: &SecurityContext,
        instance_id: &str,
    ) -> anyhow::Result<Option<ObjectNode>> {
        self.0.get_object(ctx, instance_id).await
    }
    async fn list_objects(
        &self,
        ctx: &SecurityContext,
        type_ids: &[String],
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<ObjectNode>> {
        self.0.list_objects(ctx, type_ids, scope, limit).await
    }
    async fn upsert_nodes(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64> {
        self.0.upsert_nodes(ctx, nodes).await
    }
    async fn upsert_nodes_keeping_vectors(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64> {
        self.0.upsert_nodes_keeping_vectors(ctx, nodes).await
    }
    async fn upsert_edges(
        &self,
        ctx: &SecurityContext,
        edges: &[EdgeUpsert],
    ) -> anyhow::Result<u64> {
        self.0.upsert_edges(ctx, edges).await
    }
    async fn read_edges(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<Vec<EdgeView>> {
        self.0.read_edges(ctx, seeds).await
    }
    async fn delete_relation(
        &self,
        _ctx: &SecurityContext,
        _edge_type_id: &str,
        _from: &str,
        _to: &str,
        _relation: Option<&str>,
    ) -> anyhow::Result<super::super::store::RelationRemoval> {
        anyhow::bail!("{}", super::super::store::RELATION_UNSEEN)
    }
    /// The first seed has more edges than one walk carries.
    async fn read_edges_whole(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<super::super::store::EdgeRead> {
        Ok(super::super::store::EdgeRead {
            edges: self.0.read_edges(ctx, seeds).await?,
            cut: seeds.iter().take(1).cloned().collect(),
        })
    }
}

async fn core_and_gemini(p: &Pair) -> (String, String) {
    let gemini = p
        .same("project", json!({"where": {"name": {"_eq": "Gemini"}}}))
        .await;
    let core = p
        .same("team", json!({"where": {"name": {"_eq": "Core"}}}))
        .await;
    (
        core["items"][0]["id"].as_str().unwrap().to_string(),
        gemini["items"][0]["id"].as_str().unwrap().to_string(),
    )
}

/// The graph could not see whether the edge is there and removed nothing:
/// the read model keeps its row and its fill.
#[tokio::test]
async fn an_unseen_relation_keeps_its_row() {
    let p = seeded().await;
    let tenant = p.ctx.subject_tenant_id();
    let (core, gemini) = core_and_gemini(&p).await;
    let cut = DomainModelService::new(Arc::new(IndexedDomainStore::new(
        Arc::new(CutWalk(p.inner.clone())),
        p.mirror.clone(),
    )));
    let e = cut
        .delete_relation(&p.ctx, "team.delivers", &core, &gemini)
        .await
        .expect_err("unseen is an error");
    assert!(super::super::store::is_relation_unseen(&e), "{e}");
    assert!(p.mirror.is_filled(tenant).await.unwrap());
    let teams = p
        .same(
            "team",
            json!({"where": {"name": {"_eq": "Core"}}, "include": {"delivers": {}}}),
        )
        .await;
    assert_eq!(
        teams["items"][0]["relations"]["delivers"]["total"],
        json!(2),
        "the edge and its row are both still there"
    );
}

/// An older edge naming no relation stands for every relation of its verb.
/// Removing the named edge leaves it in the graph, so its row stays too, and
/// both readers still see the relation; removing again takes the old one.
#[tokio::test]
async fn removing_a_named_edge_leaves_an_unnamed_one_in_both_readers() {
    let p = seeded().await;
    let (core, gemini) = core_and_gemini(&p).await;
    // The verb `team.delivers` is stored under, as the seed wrote it.
    let delivers = p
        .inner
        .read_edges(&p.ctx, std::slice::from_ref(&core))
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.to == gemini)
        .expect("core delivers gemini")
        .type_id;
    // Written the way relations were before they carried their name.
    p.inner
        .create_relation(&p.ctx, &delivers, &core, &gemini, None, None)
        .await
        .unwrap();
    p.fill().await;
    let delivered = |out: Value| out["items"][0]["relations"]["delivers"]["total"].clone();
    let q = json!({"where": {"name": {"_eq": "Core"}}, "include": {"delivers": {}}});

    assert!(
        p.sql
            .delete_relation(&p.ctx, "team.delivers", &core, &gemini)
            .await
            .unwrap()
    );
    assert_eq!(delivered(p.same("team", q.clone()).await), json!(2));

    assert!(
        p.sql
            .delete_relation(&p.ctx, "team.delivers", &core, &gemini)
            .await
            .unwrap(),
        "the unnamed edge went this time"
    );
    assert_eq!(delivered(p.same("team", q.clone()).await), json!(1));

    assert!(
        !p.sql
            .delete_relation(&p.ctx, "team.delivers", &core, &gemini)
            .await
            .unwrap()
    );
    assert_eq!(delivered(p.same("team", q).await), json!(1));
}

/// A fill whose traversal could not read some object's edges whole would
/// miss those relations for good. The tenant stays on the graph instead.
#[tokio::test]
async fn a_fill_that_cannot_read_every_edge_leaves_the_tenant_on_the_graph() {
    let p = Pair::new(Uuid::new_v4()).await;
    p.write(json!([
        {"op": "upsert", "type": "team", "key": "core", "value": {"name": "Core"}, "as": "core"},
        {"op": "upsert", "type": "project", "key": "apollo", "value": {"name": "Apollo"}, "as": "apollo"},
        {"op": "link", "relation": "team.delivers", "from": "$core", "to": "$apollo"},
    ]))
    .await;
    let tenant = p.ctx.subject_tenant_id();
    let model = p.graph.tenant_model(&p.ctx).await.expect("model");
    let cut = CutWalk(p.inner.clone());
    let e = fill_tenant(&cut, &p.mirror, &FillState::default(), &p.ctx, &model)
        .await
        .expect_err("a cut walk does not fill");
    assert!(e.to_string().contains("traversal"), "{e}");
    assert!(!p.mirror.is_filled(tenant).await.unwrap());
    // The same tenant read whole fills.
    p.fill().await;
    assert!(p.mirror.is_filled(tenant).await.unwrap());
}

/// `id` filters compile to the key column on the SQL side; every shape of
/// them answers what the graph answers, including the ones that match
/// nothing or everything.
#[tokio::test]
async fn id_filters_answer_the_same_from_postgres_as_from_the_graph() {
    let p = seeded().await;
    let all = p
        .same("risk", json!({"order_by": [{"field": "title"}]}))
        .await;
    let ids: Vec<Value> = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].clone())
        .collect();
    assert_eq!(ids.len(), 7);
    let order = json!([{"field": "title"}]);
    let cases = [
        (json!({"id": {"_eq": ids[0]}}), 1),
        (json!({"id": {"_eq": "no-such-id"}}), 0),
        (json!({"id": {"_eq": 7}}), 0),
        (json!({"id": {"_neq": ids[0]}}), 6),
        (json!({"id": {"_neq": 7}}), 7),
        (json!({"id": {"_in": [ids[1], ids[2], "no-such-id", 3]}}), 2),
        (json!({"id": {"_in": []}}), 0),
        (json!({"id": {"_nin": [ids[1], ids[2]]}}), 5),
        (json!({"id": {"_nin": []}}), 7),
        (json!({"_not": {"id": {"_in": [ids[3]]}}}), 6),
        (
            json!({"_or": [{"id": {"_eq": ids[4]}}, {"impact": {"_eq": "low"}}]}),
            2,
        ),
        (
            json!({"id": {"_eq": ids[5]}, "impact": {"_eq": "nothing"}}),
            0,
        ),
    ];
    for (filter, expected) in cases {
        let out = p
            .same(
                "risk",
                json!({"where": filter.clone(), "order_by": order.clone()}),
            )
            .await;
        assert_eq!(out["items"].as_array().unwrap().len(), expected, "{filter}");
    }
}

/// A project stored as its kit's subtype (ADR-0073 amendment) is a project
/// to the read model as to the graph: `project` answers it, the row says
/// the subtype, and the counts file it under the subtype.
#[tokio::test]
async fn a_project_subtype_is_a_project_in_both_readers_and_the_counts() {
    let p = Pair::new(Uuid::new_v4()).await;
    let deals: super::super::kit_overlay::KitOverlay = serde_json::from_value(json!({"types": [
        {"name": "project", "extends": "project", "label": "Deal",
         "fields": [{"name": "deal_size", "type": "number?"}]}]}))
    .expect("overlay");
    for service in [&p.sql, &p.graph] {
        service
            .sync_kit_model(&p.ctx, "deals", "1", Some(&deals))
            .await
            .expect("the kit's model");
    }
    p.write(json!([
        {"op": "upsert", "type": "deals-project", "key": "acme", "value": {"name": "Acme", "deal_size": 5}},
        {"op": "upsert", "type": "project", "key": "plain", "value": {"name": "Plain"}},
    ]))
    .await;
    p.fill().await;
    let result = p
        .same(
            "project",
            json!({"order_by": [{"field": "name", "direction": "asc"}]}),
        )
        .await;
    assert_eq!(names(&result), ["Acme", "Plain"]);
    assert_eq!(result["items"][0]["entity"], "deals-project");
    let counts = p.sql.type_counts(&p.ctx).await.unwrap().expect("filled");
    assert_eq!(counts.get("deals-project"), Some(&1));
    assert_eq!(counts.get("project"), Some(&1));
}

/// A kit's read of every project's phase (what the projects list's rollups
/// carry) answers the same from Postgres as from the graph, and finds a
/// project stored as a kit's subtype of Project (studio-web#1118).
#[tokio::test]
async fn every_project_s_phase_answers_the_same_from_postgres_and_finds_subtypes() {
    let p = Pair::new(Uuid::new_v4()).await;
    // A fixture kit's subtype of Project, with a field of its own.
    let overlay: super::super::kit_overlay::KitOverlay = serde_json::from_value(json!({"types": [
        {"name": "project", "extends": "project", "label": "Fixture project",
         "fields": [{"name": "home_repository", "type": "string?",
             "description": "The repository the project's own work goes to, owner/name"}]}]}))
    .expect("its model");
    for service in [&p.sql, &p.graph] {
        service
            .sync_kit_model(&p.ctx, "fx-forge", "1", Some(&overlay))
            .await
            .expect("the subtype");
    }
    let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    p.write(json!([
        {"op": "upsert", "type": "project", "key": "a", "value": {"name": "A", "tenant_id": a.to_string(), "phase": "build", "phase_since": "2026-11-01T00:00:00Z"}},
        {"op": "upsert", "type": "fx-forge-project", "key": "b", "value": {"name": "B", "tenant_id": b.to_string(), "phase": "idea", "home_repository": "acme/forge"}},
        {"op": "upsert", "type": "project", "key": "c", "value": {"name": "C", "tenant_id": c.to_string()}},
    ]))
    .await;
    p.fill().await;
    // What a kit's function asks for every project's phase (#1201).
    let phases: Vec<String> = ["idea", "discovery", "build", "run"]
        .map(str::to_owned)
        .to_vec();
    let mut body = crate::kit_registry::runtime::projects_query("phase", &phases);
    let ty = body
        .as_object_mut()
        .and_then(|o| o.remove("type"))
        .and_then(|t| t.as_str().map(str::to_owned))
        .expect("the query names its type");
    let result = p.same(&ty, body).await;
    let mut phases: Vec<(String, String)> = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["value"]["tenant_id"].as_str().unwrap().to_owned(),
                r["value"]["phase"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    phases.sort();
    let mut want = vec![
        (a.to_string(), "build".to_owned()),
        (b.to_string(), "idea".to_owned()),
    ];
    want.sort();
    assert_eq!(phases, want, "a project without a phase is not listed");
}

/// A fill that keeps failing is not tried every minute for good: each failure
/// in a row doubles the wait, up to an hour, and a success starts over.
#[test]
fn a_fill_that_keeps_failing_waits_longer_each_time() {
    use std::time::{Duration, Instant};
    let wait = super::fill_retry_after;
    assert_eq!(wait(1), Duration::from_secs(60));
    assert_eq!(wait(2), Duration::from_secs(120));
    assert_eq!(wait(4), Duration::from_secs(480));
    assert_eq!(wait(7), Duration::from_secs(3600), "capped at an hour");
    assert_eq!(wait(u32::MAX), Duration::from_secs(3600));

    let fills = FillState::default();
    let tenant = Uuid::new_v4();
    let back_date = |by: u64| {
        fills.failed_at.lock().unwrap().get_mut(&tenant).unwrap().0 =
            Instant::now() - Duration::from_secs(by);
    };
    assert!(fills.claim(tenant));
    fills.release(tenant, None);
    assert!(!fills.claim(tenant), "a failed fill waits");
    back_date(61);
    assert!(
        fills.claim(tenant),
        "and is tried again after the first wait"
    );
    fills.release(tenant, None);
    back_date(61);
    assert!(!fills.claim(tenant), "the second wait is longer");
    back_date(121);
    assert!(fills.claim(tenant));
    fills.release(tenant, Some(super::FillOutcome::Filled));
    assert!(fills.claim(tenant), "a success clears the count");
}

/// A gear's read of every match by a field is read unordered and ordered in
/// process: the same rows in the same order as Postgres's `ORDER BY` gives a
/// page of them, mixed kinds and absent values included.
#[tokio::test]
async fn a_read_of_every_match_orders_as_the_sql_does() {
    let p = seeded().await;
    for order in [
        json!([{"field": "title"}]),
        json!([{"field": "title", "direction": "desc"}]),
        json!([{"field": "impact"}, {"field": "title", "direction": "desc"}]),
        // Numbers, text, `null` and absent in one key, both ways.
        json!([{"field": "score"}]),
        json!([{"field": "score", "direction": "desc"}]),
        json!([{"field": "status", "direction": "desc"}, {"field": "score"}]),
    ] {
        let every = Query::from_json(json!({"type": "risk", "order_by": order})).expect("query");
        // With a limit the read model pages with its `ORDER BY`.
        let paged = Query::from_json(json!({"type": "risk", "order_by": order, "limit": 1000}))
            .expect("query");
        let a = p.sql.query_bulk(&p.ctx, &every).await.expect("every match");
        let b = p.sql.query_bulk(&p.ctx, &paged).await.expect("a page");
        assert_eq!(a.source, "read_model");
        assert_eq!(shape(&a), shape(&b), "order {order}");
        assert_eq!(a.rows.total, 7);
    }
    // Where every value is of one kind, the graph's order is the same.
    p.same_bulk(json!({"type": "risk", "order_by": [{"field": "title"}]}))
        .await;
    p.same_bulk(json!({"type": "risk", "where": {"_not": {"score": {"_eq": "unknown"}}}, "order_by": [{"field": "score", "direction": "desc"}]}))
        .await;
}

// ── Filters on related objects, folds and buckets ─────────────────────────

#[tokio::test]
async fn relation_filters_answer_the_same() {
    let p = seeded().await;
    let order = json!([{"field": "name"}]);
    for (ty, w) in [
        ("team", json!({"delivers": {"status": {"_eq": "paused"}}})),
        ("team", json!({"delivers": {"status": {"_eq": "active"}}})),
        (
            "team",
            json!({"_not": {"delivers": {"status": {"_eq": "active"}}}}),
        ),
        (
            "team",
            json!({"delivers": {"_or": [{"name": {"_eq": "Apollo"}}, {"name": {"_eq": "Gemini"}}]}}),
        ),
        ("team", json!({"delivers": {"id": {"_in": []}}})),
        (
            "team",
            json!({"name": {"_eq": "Edge"}, "delivers": {"name": {"_contains": "gem"}}}),
        ),
        ("project", json!({"~delivers": {"name": {"_eq": "Core"}}})),
        (
            "project",
            json!({"~delivers": {"aliases": {"_contains": "kernel"}}}),
        ),
        (
            "project",
            json!({"_or": [{"status": {"_eq": "active"}}, {"~delivers": {"name": {"_eq": "Edge"}}}]}),
        ),
    ] {
        p.same(ty, json!({"where": w, "order_by": order})).await;
    }
    let teams = p
        .same(
            "team",
            json!({"where": {"delivers": {"status": {"_eq": "paused"}}}, "order_by": order}),
        )
        .await;
    assert_eq!(names(&teams), ["Core", "Edge"]);
    let projects = p
        .same(
            "project",
            json!({"where": {"~delivers": {"name": {"_eq": "Core"}}}, "order_by": order}),
        )
        .await;
    assert_eq!(names(&projects), ["Apollo", "Gemini"]);

    // A cursor over a relation filter walks the same pages.
    let first = p
        .same(
            "project",
            json!({"where": {"~delivers": {"name": {"_eq": "Core"}}}, "order_by": order, "limit": 1}),
        )
        .await;
    assert_eq!(names(&first), ["Apollo"]);
}

#[tokio::test]
async fn a_relation_filter_reads_only_what_the_caller_may_in_sql() {
    let org = Org::new();
    let (mine, theirs) = (org.mine, org.theirs);
    let p = Pair::new(org.org).await;
    p.write(json!([
        {"op": "upsert", "type": "team", "key": "core", "project_id": mine.to_string(), "value": {"name": "core"}, "as": "core"},
        {"op": "upsert", "type": "project", "key": "apollo", "project_id": mine.to_string(), "value": {"name": "apollo"}, "as": "a"},
        {"op": "upsert", "type": "project", "key": "gemini", "project_id": theirs.to_string(), "value": {"name": "gemini"}, "as": "g"},
        {"op": "link", "relation": "team.delivers", "from": "$core", "to": "$a"},
        {"op": "link", "relation": "team.delivers", "from": "$core", "to": "$g"},
    ]))
    .await;
    p.fill().await;
    let narrowed = DomainModelService::new(Arc::new(IndexedDomainStore::new(
        p.inner.clone(),
        p.mirror.clone(),
    )))
    .with_policy(Arc::new(OneProject(org)));
    let (narrowed, ctx) = (&narrowed, &p.ctx);
    let total = move |name: &'static str| async move {
        let out = narrowed
            .query(
                ctx,
                &query(
                    "team",
                    json!({"where": {"delivers": {"name": {"_eq": name}}}}),
                ),
            )
            .await
            .unwrap();
        assert_eq!(out.source, "read_model");
        out.rows.total
    };
    assert_eq!(total("apollo").await, 1);
    assert_eq!(total("gemini").await, 0, "a hidden object does not match");
}

/// Projects with versions (numbers, a decimal, a word, none) and start
/// times (offsets, a bare date, a word, an impossible day).
async fn versioned() -> Pair {
    let p = Pair::new(Uuid::new_v4()).await;
    p.write(json!([
        {"op": "upsert", "type": "project", "key": "a", "value": {"name": "a", "status": "active", "version": 3, "started_at": "2026-03-02T10:00:00Z"}},
        {"op": "upsert", "type": "project", "key": "b", "value": {"name": "b", "status": "active", "version": 5, "started_at": "2026-03-08T23:30:00-02:00"}},
        {"op": "upsert", "type": "project", "key": "c", "value": {"name": "c", "status": "paused", "version": 1.5, "started_at": "2026-01-31"}},
        {"op": "upsert", "type": "project", "key": "d", "value": {"name": "d", "status": "active", "version": "seven", "started_at": "not a date"}},
        {"op": "upsert", "type": "project", "key": "e", "value": {"name": "e", "status": "paused", "version": null, "started_at": "2026-02-30T00:00:00Z"}},
        {"op": "upsert", "type": "project", "key": "f", "value": {"name": "f", "status": "planned", "version": 0.1, "started_at": "2026-03-04t01:00:00.1234567+03:00"}},
        {"op": "upsert", "type": "project", "key": "g", "value": {"name": "g", "status": "planned", "version": 0.2}},
    ]))
    .await;
    p.fill().await;
    p
}

#[tokio::test]
async fn folds_and_buckets_answer_the_same() {
    let p = versioned().await;
    let all = json!({"sum": ["version"], "avg": ["version"], "min": ["version", "started_at"], "max": ["version", "started_at"]});
    let with = |group_by: Value| {
        let mut a = all.clone();
        a["group_by"] = group_by;
        json!({"aggregate": a})
    };
    let by_status = p.same("project", with(json!(["status"]))).await;
    assert_eq!(
        by_status["groups"][0],
        json!({"key": ["active"], "count": 3,
            "sum": {"version": 8}, "avg": {"version": 4},
            "min": {"version": 3, "started_at": "2026-03-02T10:00:00Z"},
            "max": {"version": 5, "started_at": "not a date"}})
    );
    // 0.1 + 0.2 is 0.3 in decimals, which both readers fold in.
    let planned = by_status["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["key"] == json!(["planned"]))
        .cloned()
        .unwrap();
    assert_eq!(planned["sum"], json!({"version": 0.3}));
    assert_eq!(planned["avg"], json!({"version": 0.15}));

    let bucketed = |mut body: Value, bucket: &str| {
        body["aggregate"]["bucket"] = json!({"started_at": bucket});
        body
    };
    for bucket in ["day", "week", "month"] {
        p.same("project", bucketed(with(json!(["started_at"])), bucket))
            .await;
        p.same(
            "project",
            bucketed(with(json!(["status", "started_at"])), bucket),
        )
        .await;
    }
    let by_month = p
        .same(
            "project",
            json!({"aggregate": {"group_by": ["started_at"], "bucket": {"started_at": "month"}}}),
        )
        .await;
    let mut keys: Vec<(String, u64)> = by_month["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g["key"][0].to_string(), g["count"].as_u64().unwrap()))
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            ("\"2026-01-01\"".to_string(), 1),
            ("\"2026-03-01\"".to_string(), 3),
            ("null".to_string(), 3),
        ]
    );

    // No group: the whole match folded at once, and under a filter.
    p.same("project", with(json!([]))).await;
    let mut filtered = with(json!([]));
    filtered["where"] = json!({"status": {"_neq": "paused"}});
    p.same("project", filtered).await;
    let mut none = with(json!(["status"]));
    none["where"] = json!({"status": {"_eq": "archived"}});
    let none = p.same("project", none).await;
    assert_eq!(none["groups"], json!([]));
}

#[tokio::test]
async fn folds_answer_the_same_without_rows_over_several_scopes() {
    let p = Pair::new(Uuid::new_v4()).await;
    let (a, b) = (SCOPE_A.to_string(), SCOPE_B.to_string());
    p.write(json!([
        {"op": "upsert", "type": "project", "key": "a1", "project_id": a, "value": {"name": "a1", "status": "active", "version": 2, "created_at": "2026-05-01T00:00:00Z"}},
        {"op": "upsert", "type": "project", "key": "a2", "project_id": a, "value": {"name": "a2", "status": "active", "version": 4, "created_at": "2026-05-20T00:00:00Z"}},
        {"op": "upsert", "type": "project", "key": "b1", "project_id": b, "value": {"name": "b1", "status": "paused", "version": 10, "created_at": "2026-06-02T00:00:00Z"}},
        {"op": "upsert", "type": "project", "key": "c1", "project_id": SCOPE_C.to_string(), "value": {"name": "c1", "status": "active", "version": 100}},
    ]))
    .await;
    p.fill().await;
    let out = p
        .same_bulk(json!({
            "type": "project",
            "project_ids": [a, b],
            "limit": 0,
            "aggregate": {
                "group_by": ["created_at"], "bucket": {"created_at": "month"},
                "sum": ["version"], "max": ["created_at"],
            },
        }))
        .await;
    assert_eq!(out["items"], json!([]));
    assert_eq!(out["total"], json!(3));
    assert_eq!(
        out["groups"],
        json!([
            {"key": ["2026-05-01"], "count": 2, "sum": {"version": 6}, "max": {"created_at": "2026-05-20T00:00:00Z"}},
            {"key": ["2026-06-01"], "count": 1, "sum": {"version": 10}, "max": {"created_at": "2026-06-02T00:00:00Z"}},
        ])
    );
}

fn upsert(type_id: &str, key: &str, payload: Value) -> NodeUpsert {
    NodeUpsert {
        expected_version: None,
        type_id: type_id.to_string(),
        node_key: key.to_string(),
        name: None,
        payload,
    }
}

/// A key written twice in one batch is one row, the later write's: Postgres
/// refuses a key twice in one `ON CONFLICT DO UPDATE`, and that refusal used
/// to withdraw the whole tenant's read model.
#[test]
fn a_key_twice_in_one_batch_is_one_row_the_last_write_winning() {
    let tenant = Uuid::new_v4();
    let ty = "gts.cf.studio.domain.thing.v1~";
    let (live, gone) = object_rows(
        tenant,
        &[
            upsert(ty, "a", json!({"n": 1})),
            upsert(ty, "b", json!({"n": 1})),
            upsert(ty, "a", json!({"n": 2})),
            upsert(ty, "c", json!({"n": 1})),
            upsert(ty, "c", json!({"_deleted": true})),
            upsert(ty, "d", json!({"_deleted": true})),
            upsert(ty, "d", json!({"n": 3})),
            upsert("gts.cf.studio.meta.other.v1~", "a", json!({"n": 9})),
        ],
    );
    let rows: Vec<(String, Value)> = live
        .into_iter()
        .map(|r| (r.instance_id, r.payload))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("b".to_string(), json!({"n": 1})),
            ("a".to_string(), json!({"n": 2})),
            ("d".to_string(), json!({"n": 3})),
        ]
    );
    assert_eq!(gone, vec!["c".to_string()]);
}

/// One replica fills a tenant at a time: while the tenant's fill lock is
/// held, a fill leaves the tenant to its holder and writes nothing.
#[tokio::test]
async fn a_fill_leaves_a_tenant_whose_fill_lock_is_held_to_its_holder() {
    let p = Pair::new(Uuid::new_v4()).await;
    p.write(json!([
        {"op": "upsert", "type": "team", "key": "core", "value": {"name": "Core"}},
    ]))
    .await;
    let tenant = p.ctx.subject_tenant_id();
    let model = p.graph.tenant_model(&p.ctx).await.expect("model");
    let super::FillLock::Held(guard) = p.mirror.lock_fill(tenant).await else {
        panic!("the lock is free");
    };
    let outcome = fill_tenant(
        p.inner.as_ref() as &dyn DomainStore,
        &p.mirror,
        &FillState::default(),
        &p.ctx,
        &model,
    )
    .await
    .expect("no failure");
    assert_eq!(outcome, super::FillOutcome::Busy);
    assert!(!p.mirror.is_filled(tenant).await.unwrap());
    guard.release().await.expect("released");
    p.fill().await;
    assert!(p.mirror.is_filled(tenant).await.unwrap());
}

/// `GET /objects` reads a page from Postgres, and a project's graph its
/// relations from its own objects' edges: both answer what the graph path
/// answers.
#[tokio::test]
async fn a_page_of_objects_and_relations_among_a_set_answer_the_same_from_postgres() {
    let p = seeded().await;
    let ids_of = |v: &[super::super::store::ObjectNode]| {
        v.iter().map(|n| n.instance_id.clone()).collect::<Vec<_>>()
    };
    for (offset, limit) in [(0, 2), (1, 2), (6, 2), (9, 2), (0, 50)] {
        let (g, gt) = p
            .graph
            .list_objects_page(&p.ctx, Some("risk"), None, offset, limit)
            .await
            .unwrap();
        let (s, st) = p
            .sql
            .list_objects_page(&p.ctx, Some("risk"), None, offset, limit)
            .await
            .unwrap();
        assert_eq!((gt, st), (7, 7), "offset {offset}");
        assert_eq!(ids_of(&g), ids_of(&s), "offset {offset}");
        assert_eq!(s.len(), limit.min(7usize.saturating_sub(offset)));
    }

    let teams = p
        .graph
        .list_objects(&p.ctx, Some("team"), None)
        .await
        .unwrap();
    let projects = p
        .graph
        .list_objects(&p.ctx, Some("project"), None)
        .await
        .unwrap();
    let core = teams
        .iter()
        .find(|t| t.value["name"] == json!("Core"))
        .expect("core")
        .instance_id
        .clone();
    let mut ids = ids_of(&projects);
    ids.push(core.clone());
    let names: Vec<String> = p
        .inner
        .read_edges(&p.ctx, &ids)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|e| e.relation)
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut g = p
        .graph
        .relations_named_among(&p.ctx, &names, &ids)
        .await
        .unwrap();
    let mut s = p
        .sql
        .relations_named_among(&p.ctx, &names, &ids)
        .await
        .unwrap();
    g.sort();
    s.sort();
    assert_eq!(g, s);
    // Edge's relation leaves the set: only Core's two are among it.
    assert_eq!(g.len(), 2);
    assert!(g.iter().all(|(_, from, _)| *from == core));
}
