//! The objects port's double and the gear's own reach of it.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::*;

fn ctx_in(org: u128) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(7))
        .subject_tenant_id(Uuid::from_u128(org))
        .token_scopes(vec!["*".to_owned()])
        .build()
        .unwrap()
}

fn owned(id: &str, scope: &str, payload: Value) -> OwnedObject {
    OwnedObject {
        id: id.to_owned(),
        scope: scope.to_owned(),
        payload,
    }
}

/// The core's proof that `ctx` reaches `tenant`, as this test binary makes
/// it.
fn reached(ctx: &SecurityContext, tenant: u128) -> Reached {
    Reached::vouch(crate::reach::tests::voucher(), ctx, Uuid::from_u128(tenant)).unwrap()
}

fn ids(rows: &[StoredObject]) -> Vec<&str> {
    rows.iter().map(|r| r.instance_id.as_str()).collect()
}

#[tokio::test]
async fn scoped_objects_are_read_back_in_their_scope_and_deleted_by_id() {
    let model = MemoryObjects::new();
    let ctx = ctx_in(1);
    let (ws_1, ws_2) = (reached(&ctx, 0x31), reached(&ctx, 0x32));
    let a = model
        .upsert_in(&ctx, "stage", "review", &ws_1, json!({"label": "Review"}))
        .await
        .unwrap();
    let again = model
        .upsert_in(&ctx, "stage", "review", &ws_1, json!({"label": "Reviewed"}))
        .await
        .unwrap();
    assert_eq!(
        a, again,
        "the same key in the same scope is the same object"
    );
    model
        .upsert_in(&ctx, "stage", "review", &ws_2, json!({"label": "Other"}))
        .await
        .unwrap();

    let in_one = model.list_in(&ctx, "stage", &ws_1).await.unwrap();
    assert_eq!(in_one.len(), 1);
    assert_eq!(in_one[0].payload["label"], "Reviewed");
    assert_eq!(
        in_one[0].payload["_scope"],
        Uuid::from_u128(0x31).to_string()
    );

    assert!(
        model.delete(&ctx, &ws_2, &a).await.is_err(),
        "an object is deleted only in its own scope"
    );
    model.delete(&ctx, &ws_1, &a).await.unwrap();
    assert!(
        model
            .list_in(&ctx, "stage", &ws_1)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(model.list_in(&ctx, "stage", &ws_2).await.unwrap().len(), 1);
    assert!(
        model.delete(&ctx, &ws_1, &a).await.is_err(),
        "an object not there is not deleted"
    );
}

#[tokio::test]
async fn each_organization_sees_only_its_own_objects() {
    let model = MemoryObjects::new();
    model
        .upsert(&ctx_in(1), "team", "core", json!({"name": "Core"}))
        .await
        .unwrap();
    assert_eq!(model.list(&ctx_in(1), "team").await.unwrap().len(), 1);
    assert!(model.list(&ctx_in(2), "team").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_query_filters_orders_and_pages_as_the_model_does() {
    let model = MemoryObjects::new();
    let ctx = ctx_in(1);
    model
        .put_objects(
            &ctx,
            "doc",
            vec![
                owned(
                    "doc:a",
                    "p1",
                    json!({"tenant_id": "ws", "path": "b.md", "size": 2}),
                ),
                owned(
                    "doc:b",
                    "p1",
                    json!({"tenant_id": "ws", "path": "a.md", "size": 10}),
                ),
                owned(
                    "doc:c",
                    "p2",
                    json!({"tenant_id": "ws", "path": "c.md", "project_id": "p2"}),
                ),
                owned("doc:d", "p1", json!({"tenant_id": "other", "path": "d.md"})),
            ],
        )
        .await
        .unwrap();

    let (rows, total) = model
        .query(
            &ctx,
            json!({"type": "doc", "where": {"tenant_id": {"_eq": "ws"}},
                "order_by": [{"field": "path"}], "offset": 1, "limit": 1}),
        )
        .await
        .unwrap();
    assert_eq!((ids(&rows), total), (vec!["doc:a"], 3));

    let (rows, _) = model
        .query(
            &ctx,
            json!({"type": "doc", "where": {"_or": [
                {"project_id": {"_is_null": true}, "size": {"_gte": 10}},
                {"id": {"_in": ["doc:c"]}},
            ]}}),
        )
        .await
        .unwrap();
    assert_eq!(ids(&rows), vec!["doc:b", "doc:c"]);

    let (rows, _) = model
        .query(
            &ctx,
            json!({"type": "doc", "project_ids": ["p2"],
                "where": {"_not": {"path": {"_eq": "x.md"}}}}),
        )
        .await
        .unwrap();
    assert_eq!(ids(&rows), vec!["doc:c"]);

    let (rows, _) = model
        .query(
            &ctx,
            json!({"type": "doc", "order_by": [{"field": "size", "direction": "desc"}]}),
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&rows),
        vec!["doc:b", "doc:a", "doc:c", "doc:d"],
        "a missing value comes after the others"
    );
}

#[tokio::test]
async fn an_aggregate_counts_each_group() {
    let model = MemoryObjects::new();
    let ctx = ctx_in(1);
    model
        .put_objects(
            &ctx,
            "binding",
            vec![
                owned("b1", "", json!({"state": "bound", "conforms": true})),
                owned("b2", "", json!({"state": "bound", "conforms": true})),
                owned("b3", "", json!({"state": "needs-review"})),
            ],
        )
        .await
        .unwrap();
    let (groups, total) = model
        .aggregate(
            &ctx,
            json!({"type": "binding", "aggregate": {"group_by": ["state", "conforms"]}, "limit": 0}),
        )
        .await
        .unwrap();
    assert_eq!(total, 3);
    assert_eq!(
        groups,
        vec![
            (vec![json!("bound"), json!(true)], 2),
            (vec![json!("needs-review"), Value::Null], 1),
        ]
    );
    assert!(
        model
            .aggregate(&ctx, json!({"type": "binding"}))
            .await
            .is_err(),
        "an aggregate names its groups"
    );
}

#[tokio::test]
async fn a_gears_write_keeps_the_fields_it_does_not_write_and_links_need_both_ends() {
    let model = MemoryObjects::new();
    let ctx = ctx_in(1);
    model
        .put_objects(
            &ctx,
            "doc",
            vec![owned("d1", "", json!({"title": "A", "note": "kept"}))],
        )
        .await
        .unwrap();
    model
        .put_objects(&ctx, "doc", vec![owned("d1", "", json!({"title": "B"}))])
        .await
        .unwrap();
    let rows = model.list(&ctx, "doc").await.unwrap();
    assert_eq!(rows[0].payload, json!({"title": "B", "note": "kept"}));

    model
        .put_objects(&ctx, "doc", vec![owned("d2", "", json!({}))])
        .await
        .unwrap();
    let (written, skipped) = model
        .link_objects(
            &ctx,
            vec![
                ("doc".into(), "cites".into(), "d1".into(), "d2".into()),
                ("doc".into(), "cites".into(), "d1".into(), "gone".into()),
            ],
        )
        .await
        .unwrap();
    assert_eq!((written, skipped), (1, 1));
    assert_eq!(
        model.relations(&ctx, &["cites"]).await.unwrap(),
        vec![("cites".to_owned(), "d1".to_owned(), "d2".to_owned())]
    );

    assert_eq!(
        model
            .remove_objects(&ctx, "doc", vec!["d1".into(), "d9".into()])
            .await
            .unwrap(),
        1
    );
}

/// A port that writes down whom each call was made as.
#[derive(Default)]
struct Callers(Mutex<Vec<(&'static str, Uuid)>>);

impl Callers {
    fn saw(&self, call: &'static str, ctx: &SecurityContext) {
        self.0.lock().unwrap().push((call, ctx.subject_id()));
    }
}

#[async_trait]
impl OrgObjects for Callers {
    async fn upsert(
        &self,
        ctx: &SecurityContext,
        _: &str,
        _: &str,
        _: Value,
    ) -> anyhow::Result<String> {
        self.saw("upsert", ctx);
        Ok(String::new())
    }
    async fn list(&self, ctx: &SecurityContext, _: &str) -> anyhow::Result<Vec<StoredObject>> {
        self.saw("list", ctx);
        Ok(Vec::new())
    }
    async fn query(
        &self,
        ctx: &SecurityContext,
        _: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)> {
        self.saw("query", ctx);
        Ok((Vec::new(), 0))
    }
    async fn ensure_type(&self, ctx: &SecurityContext, _: &TypeNeed) -> anyhow::Result<()> {
        self.saw("ensure_type", ctx);
        Ok(())
    }
    async fn put_objects(
        &self,
        ctx: &SecurityContext,
        _: &str,
        _: Vec<OwnedObject>,
    ) -> anyhow::Result<usize> {
        self.saw("put_objects", ctx);
        Ok(0)
    }
    async fn remove_objects(
        &self,
        ctx: &SecurityContext,
        _: &str,
        _: Vec<String>,
    ) -> anyhow::Result<usize> {
        self.saw("remove_objects", ctx);
        Ok(0)
    }
    async fn read_access(
        &self,
        ctx: &SecurityContext,
        _: Option<&str>,
    ) -> anyhow::Result<Box<dyn ObjectAccess>> {
        self.saw("read_access", ctx);
        anyhow::bail!("not asked here")
    }
    async fn upsert_in(
        &self,
        ctx: &SecurityContext,
        _: &str,
        _: &str,
        _: &Reached,
        _: Value,
    ) -> anyhow::Result<String> {
        self.saw("upsert_in", ctx);
        Ok(String::new())
    }
    async fn list_in(
        &self,
        ctx: &SecurityContext,
        _: &str,
        _: &Reached,
    ) -> anyhow::Result<Vec<StoredObject>> {
        self.saw("list_in", ctx);
        Ok(Vec::new())
    }
    async fn delete(&self, ctx: &SecurityContext, _: &Reached, _: &str) -> anyhow::Result<()> {
        self.saw("delete", ctx);
        Ok(())
    }
}

#[tokio::test]
async fn the_gear_keeps_its_records_as_itself_but_asks_what_the_caller_may_read() {
    let callers = Arc::new(Callers::default());
    let port = KeptByGear::wrap(callers.clone());
    let ctx = ctx_in(1);
    let ws = reached(&ctx, 0x31);
    port.upsert_in(&ctx, "stage", "k", &ws, json!({}))
        .await
        .unwrap();
    port.list_in(&ctx, "stage", &ws).await.unwrap();
    port.delete(&ctx, &ws, "stage:ws:k").await.unwrap();
    port.put_objects(&ctx, "doc", Vec::new()).await.unwrap();
    let _ = port.read_access(&ctx, None).await;

    let gear = as_gear(&ctx).unwrap().subject_id();
    let seen = callers.0.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            ("upsert_in", gear),
            ("list_in", gear),
            ("delete", gear),
            ("put_objects", gear),
            ("read_access", ctx.subject_id()),
        ]
    );
}

/// The method names of the first `async fn`s in the block `start` opens.
fn methods_of(source: &str, start: &str) -> Vec<String> {
    let at = source.find(start).expect("the block is there");
    let body = &source[at..];
    let end = body.find("\n}\n").expect("the block ends");
    body[..end]
        .split("async fn ")
        .skip(1)
        .filter_map(|rest| rest.split('(').next())
        .map(|name| name.trim().to_owned())
        .collect()
}

/// A method [`KeptByGear`] does not forward falls to the trait's default,
/// which refuses or answers nothing: every method of the port is forwarded.
#[test]
fn the_gears_reach_forwards_every_method_of_the_port() {
    let source = include_str!("objects.rs");
    let mut declared = methods_of(source, "pub trait OrgObjects");
    let mut forwarded = methods_of(source, "impl OrgObjects for KeptByGear");
    declared.sort();
    forwarded.sort();
    assert!(!declared.is_empty());
    assert_eq!(declared, forwarded);
}
