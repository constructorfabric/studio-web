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

/// A port that writes down whom each call was made as, and answers its
/// reach as the gear with the port it holds, as the core's does with its own.
#[derive(Default)]
struct Callers(
    Mutex<Vec<(&'static str, Uuid)>>,
    Option<Arc<dyn OrgObjects>>,
);

impl Callers {
    fn saw(&self, call: &'static str, ctx: &SecurityContext) {
        self.0.lock().unwrap().push((call, ctx.subject_id()));
    }
}

#[async_trait]
impl OrgObjects for Callers {
    fn kept_by_gear(&self) -> Option<Arc<dyn OrgObjects>> {
        self.1.clone()
    }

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

/// The gear's reach is the port's own, made by the core; a kit's crate
/// makes no identity, so a port without one is answered as it is.
#[tokio::test]
async fn the_gear_keeps_its_records_through_the_ports_own_reach() {
    let gear = Arc::new(Callers::default());
    let port: Arc<dyn OrgObjects> = Arc::new(Callers(
        Mutex::default(),
        Some(gear.clone() as Arc<dyn OrgObjects>),
    ));
    let kept = KeptByGear::wrap(port);
    let ctx = ctx_in(1);
    kept.put_objects(&ctx, "doc", Vec::new()).await.unwrap();
    assert_eq!(gear.0.lock().unwrap().len(), 1);

    let memory: Arc<dyn OrgObjects> = Arc::new(MemoryObjects::new());
    assert!(Arc::ptr_eq(&KeptByGear::wrap(Arc::clone(&memory)), &memory));
}
