//! The domain read model: every live domain object and relation as Postgres
//! rows, so a query is answered by index instead of by reading a type into
//! memory (ADR-0066).
//!
//! ── Why this exists ──────────────────────────────────────────────────────────
//!
//! `POST /query` read at most 5 000 objects of a type out of the graph and
//! filtered, ordered, counted and paged them in the gear, because
//! graph-storage cannot filter on a payload path a type did not declare at
//! its first registration, and has no count, no offset and no traversal
//! direction (`docs/upstream/graph-storage-requests.md`, items 5, 6, 8, 9,
//! 10). Here the same question is one SQL statement, and a relation is read
//! from either end by index.
//!
//! ── How it stays true ────────────────────────────────────────────────────────
//!
//! The graph stays the source of truth. Every domain write goes through
//! [`IndexedDomainStore`], which changes the graph first and then the rows.
//! A tenant is served from here only once a fill has copied its graph in and
//! written its `studio_domain_fill` row; until then, or after a write the rows
//! could not follow, queries read the graph exactly as before and a fill runs
//! in the background. This is the artifact index's protocol
//! (`kits/project-git/backend/src/artifact_ingest/index.rs`), for the same reasons.
//!
//! Only live objects have rows: a write that marks an object deleted
//! ([`super::store::DELETED_FIELD`]) removes its row.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveValue, ColumnTrait, Condition, DbErr, EntityTrait, FromQueryResult, IntoActiveModel,
    Order, QuerySelect,
};
use serde_json::Value;
use toolkit_db::Db;
use toolkit_db::secure::{
    ScopeError, SecureDeleteExt, SecureEntityExt, SecureInsertExt, SecureInsertManyExt,
    SecureOnConflict,
};
use toolkit_security::{AccessScope, SecurityContext};
use tracing::{info, warn};
use uuid::Uuid;

use super::entity::{edge, fill, object};
use super::ontology::{EdgeType, NodeType, Ontology};
use super::store::{
    DomainStore, EdgeRead, EdgeUpsert, EdgeView, Hop, Neighbourhood, NodeUpsert, ObjectNode,
    RelationRemoval, is_live, is_relation_unseen,
};

/// Rows per insert statement, under Postgres's 65 535 bound parameters.
const ROWS_PER_STATEMENT: usize = 500;
/// Ids per `IN (…)` list.
const IDS_PER_STATEMENT: usize = 1_000;
/// How long a tenant whose fill failed waits before a read retries it, the
/// first time; each failure in a row doubles it, up to [`FILL_RETRY_MAX`].
const FILL_RETRY_AFTER: Duration = Duration::from_secs(60);
/// The longest a tenant waits between fills. A fill reads every object and
/// walks every one's edges: on the stand (2026-11-24) an organization of
/// 82 000 objects whose fill could never succeed was refilled every minute,
/// and kept graph-storage's Postgres at 430 % CPU for good.
const FILL_RETRY_MAX: Duration = Duration::from_secs(60 * 60);
/// How long this process trusts that a tenant is filled before it asks the
/// table again. Every query asked, one round trip each, and a pool that could
/// not hand out a connection in time sent a filled tenant to the graph. A
/// withdrawal here forgets it at once; one on another replica is seen within
/// this long.
const FILLED_TTL: Duration = Duration::from_secs(5);
/// How long a tenant stays on the read model when asking the table whether it
/// is filled fails (an error, or no answer within [`FILLED_CHECK_BUDGET`]),
/// provided this process saw it filled no longer ago than this. Falling back
/// to the graph there was the 12–13 s tail of `POST /query` over a hundred
/// projects (studio-web#1350): the check waited the pool's full 10 s and the
/// graph then read every project. A withdrawal in this process still takes
/// the tenant off at once; one on another replica, while the table cannot be
/// read here, shows within twice this.
const FILLED_GRACE: Duration = Duration::from_secs(60);
/// The fill check's whole budget, the wait for a pool connection included.
/// It is one primary-key read: past this the pool is queueing, and waiting
/// longer only makes the request slower without changing the answer.
const FILLED_CHECK_BUDGET: Duration = Duration::from_millis(500);
/// How long a replica waits before trying a tenant whose fill another replica
/// holds.
const FILL_BUSY_WAIT: Duration = Duration::from_secs(30);
/// How far before a fill reads the graph its stamp lies. A row a live write
/// stamped after it is at least as new as what the fill read and is kept;
/// the margin absorbs clock skew between replicas.
const FILL_STAMP_MARGIN_MS: i64 = 5_000;
/// The advisory lock's namespace: one fill per tenant across replicas.
const FILL_LOCK_GEAR: &str = "studio-domain-model-fill";
/// Relation rows per delete statement, each a four-column match.
const EDGES_PER_DELETE: usize = 200;

/// How long a tenant waits after `failures` failed fills in a row.
fn fill_retry_after(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    FILL_RETRY_AFTER
        .saturating_mul(1u32 << doublings)
        .min(FILL_RETRY_MAX)
}

const OBJECT_TYPE_PREFIX: &str = "gts.cf.studio.domain.";
const RELATION_TYPE_PREFIX: &str = "gts.cf.studio.domainrel.";

/// A domain object's node type, not the meta layer's.
fn is_object_type(type_id: &str) -> bool {
    type_id.starts_with(OBJECT_TYPE_PREFIX)
}

/// A relation between objects, not a meta edge.
fn is_relation_type(type_id: &str) -> bool {
    type_id.starts_with(RELATION_TYPE_PREFIX)
}

/// The root of a query, compiled: what the SQL executor asks for.
pub struct RootSelect {
    pub type_ids: Vec<String>,
    /// `_scope` is one of these, as `GET /objects?scope=` has it for one.
    /// Served by the `(tenant_id, type_id, scope)` index.
    pub scopes: Option<Vec<String>>,
    pub filter: Option<Condition>,
    /// Sort keys in order; the executor appends the id tie-break.
    pub order: Vec<(Expr, Order)>,
    /// The owners the caller may read; `None` is everything in the tenant.
    pub owners: Option<Vec<Uuid>>,
}

/// One group of an aggregate: the grouping values in order, how many, and the
/// folds asked for (`{"sum": {"field": 12}, "max": {...}}`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Group {
    pub key: Vec<Value>,
    pub count: u64,
    pub folds: serde_json::Map<String, Value>,
}

#[derive(Debug, FromQueryResult)]
struct OwnerRow {
    owner_id: Uuid,
}

#[derive(Debug, FromQueryResult)]
struct TypeOwnerRow {
    type_id: String,
    owner_id: Uuid,
}

#[derive(Debug, FromQueryResult)]
struct TypeCountRow {
    type_id: String,
    n: i64,
}

#[derive(Debug, FromQueryResult)]
struct ObjectStamp {
    instance_id: String,
    updated_at_ms: i64,
}

/// A relation row's identity: its primary key without the tenant.
type EdgeKey = (String, String, String, String);

fn edge_key(e: &edge::Model) -> EdgeKey {
    (
        e.edge_type_id.clone(),
        e.src.clone(),
        e.dst.clone(),
        e.relation.clone(),
    )
}

/// Whether this replica may fill a tenant now.
enum FillLock {
    /// It holds the tenant's fill lock.
    Held(toolkit_db::DbLockGuard),
    /// Another replica does: this one leaves the tenant to it.
    Busy,
    /// The lock could not be asked for; the fill goes on without it, as it
    /// did before there was one.
    Unlocked,
}

/// What a fill did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FillOutcome {
    /// The rows match the graph and the tenant is served from them.
    Filled,
    /// Another replica holds the tenant's fill.
    Busy,
}

#[derive(Debug, FromQueryResult)]
struct GroupRow {
    key: Value,
    n: i64,
    folds: Value,
}

/// The Postgres half: rows in, answers out. Knows nothing about the graph.
pub struct DomainMirror {
    db: Db,
}

/// The read model's rows of one tenant, as a deleted tenant leaves them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForgottenRows {
    pub objects: u64,
    pub edges: u64,
}

/// Dropping a deleted tenant's rows from the read model: what
/// studio-organizations asks once a project's tenant is gone and its graph
/// offboarded (`organizations/tenant_delete.rs`). Most of a project's records
/// live in its organization's model with the project as their scope; what is
/// keyed by the project's own tenant (the components kit's project catalogue,
/// a write whose organization could not be resolved) would otherwise stay
/// here for good. Idempotent: a second call finds nothing.
#[async_trait]
pub trait TenantReadModel: Send + Sync {
    async fn forget_tenant(&self, tenant: Uuid) -> anyhow::Result<ForgottenRows>;
}

#[async_trait]
impl TenantReadModel for DomainMirror {
    async fn forget_tenant(&self, tenant: Uuid) -> anyhow::Result<ForgottenRows> {
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(tenant);
        // The fill row first: an unfilled tenant is read from the graph, so
        // nothing reads the rows half removed.
        fill::Entity::delete_many()
            .secure()
            .scope_with(&scope)
            .exec(&conn)
            .await?;
        let edges = edge::Entity::delete_many()
            .secure()
            .scope_with(&scope)
            .exec(&conn)
            .await?
            .rows_affected;
        let objects = object::Entity::delete_many()
            .secure()
            .scope_with(&scope)
            .exec(&conn)
            .await?
            .rows_affected;
        Ok(ForgottenRows { objects, edges })
    }
}

impl DomainMirror {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    async fn is_filled(&self, tenant: Uuid) -> anyhow::Result<bool> {
        let conn = self.db.conn()?;
        Ok(fill::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .one(&conn)
            .await?
            .is_some())
    }

    async fn unfill(&self, tenant: Uuid) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        fill::Entity::delete_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .exec(&conn)
            .await?;
        Ok(())
    }

    async fn mark_filled(&self, tenant: Uuid, objects: usize, edges: usize) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        let row = fill::ActiveModel {
            tenant_id: ActiveValue::Set(tenant),
            filled_at_ms: ActiveValue::Set(now_ms()),
            objects: ActiveValue::Set(i64::try_from(objects).unwrap_or(i64::MAX)),
            edges: ActiveValue::Set(i64::try_from(edges).unwrap_or(i64::MAX)),
        };
        let on_conflict = SecureOnConflict::<fill::Entity>::columns([fill::Column::TenantId])
            .update_columns([
                fill::Column::FilledAtMs,
                fill::Column::Objects,
                fill::Column::Edges,
            ])?;
        fill::Entity::insert(row)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(tenant))?
            .on_conflict(on_conflict)
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// The tenant's fill lock, if no other replica holds it.
    async fn lock_fill(&self, tenant: Uuid) -> FillLock {
        match self.db.lock(FILL_LOCK_GEAR, &tenant.to_string()).await {
            Ok(guard) => FillLock::Held(guard),
            Err(toolkit_db::DbError::Lock(toolkit_db::DbLockError::AlreadyHeld { .. })) => {
                FillLock::Busy
            }
            Err(e) => {
                warn!(error = %e, "studio-domain-model: the read model's fill lock is unavailable — filling without it");
                FillLock::Unlocked
            }
        }
    }

    /// Every object row's key and when it was written.
    async fn object_stamps(&self, tenant: Uuid) -> anyhow::Result<Vec<ObjectStamp>> {
        let conn = self.db.conn()?;
        Ok(object::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .project_all(&conn, |q| {
                q.select_only()
                    .column(object::Column::InstanceId)
                    .column(object::Column::UpdatedAtMs)
                    .into_model::<ObjectStamp>()
            })
            .await?)
    }

    /// A fill's objects: new rows are inserted, and a row is rewritten only
    /// when it differs and no live write stamped it at or after `stamp`. A
    /// row that already matches is not touched, so a fill over an unchanged
    /// tenant writes nothing.
    async fn fill_objects(
        &self,
        tenant: Uuid,
        rows: Vec<object::Model>,
        stamp: i64,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(tenant);
        for chunk in rows.chunks(ROWS_PER_STATEMENT) {
            let mut on_conflict = SecureOnConflict::<object::Entity>::columns([
                object::Column::TenantId,
                object::Column::InstanceId,
            ])
            .update_columns([
                object::Column::TypeId,
                object::Column::OwnerId,
                object::Column::Scope,
                object::Column::Payload,
                object::Column::UpdatedAtMs,
            ])?;
            on_conflict
                .inner_mut()
                .action_and_where(sea_orm::sea_query::ExprTrait::and(
                    sea_orm::sea_query::ExprTrait::lt(
                        Expr::col((object::Entity, object::Column::UpdatedAtMs)),
                        stamp,
                    ),
                    Expr::cust(
                        "(studio_domain_objects.type_id, studio_domain_objects.owner_id, \
                          studio_domain_objects.scope, studio_domain_objects.payload) \
                         IS DISTINCT FROM \
                         (excluded.type_id, excluded.owner_id, excluded.scope, excluded.payload)",
                    ),
                ));
            let res = object::Entity::insert_many(chunk.iter().cloned().map(|mut row| {
                row.updated_at_ms = stamp;
                row.into_active_model()
            }))
            .secure()
            .scope_unchecked(&scope)?
            .on_conflict(on_conflict)
            .exec(&conn)
            .await;
            match res {
                Ok(_) | Err(ScopeError::Db(DbErr::RecordNotInserted)) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// Delete object rows the fill did not find, unless a live write stamped
    /// them at or after `stamp` (an object created while the fill ran).
    async fn delete_stale_objects(
        &self,
        tenant: Uuid,
        ids: Vec<String>,
        stamp: i64,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        for chunk in ids.chunks(IDS_PER_STATEMENT) {
            object::Entity::delete_many()
                .secure()
                .scope_with(&AccessScope::for_tenant(tenant))
                .filter(
                    Condition::all()
                        .add(object::Column::InstanceId.is_in(chunk.iter().cloned()))
                        .add(object::Column::UpdatedAtMs.lt(stamp)),
                )
                .exec(&conn)
                .await?;
        }
        Ok(())
    }

    /// Every relation row of the tenant.
    async fn edge_rows(&self, tenant: Uuid) -> anyhow::Result<Vec<edge::Model>> {
        let conn = self.db.conn()?;
        Ok(edge::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .all(&conn)
            .await?)
    }

    /// Delete relation rows the fill did not find, unless a live write
    /// stamped them at or after `stamp`.
    async fn delete_stale_edges(
        &self,
        tenant: Uuid,
        keys: Vec<EdgeKey>,
        stamp: i64,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        for chunk in keys.chunks(EDGES_PER_DELETE) {
            let mut any = Condition::any();
            for (edge_type_id, src, dst, relation) in chunk {
                any = any.add(
                    Condition::all()
                        .add(edge::Column::EdgeTypeId.eq(edge_type_id.as_str()))
                        .add(edge::Column::Src.eq(src.as_str()))
                        .add(edge::Column::Dst.eq(dst.as_str()))
                        .add(edge::Column::Relation.eq(relation.as_str())),
                );
            }
            edge::Entity::delete_many()
                .secure()
                .scope_with(&AccessScope::for_tenant(tenant))
                .filter(
                    Condition::all()
                        .add(any)
                        .add(edge::Column::UpdatedAtMs.lt(stamp)),
                )
                .exec(&conn)
                .await?;
        }
        Ok(())
    }

    /// Upsert object rows, as a live write does: what the graph now holds
    /// replaces the row.
    async fn write_objects(&self, tenant: Uuid, rows: Vec<object::Model>) -> anyhow::Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(tenant);
        for chunk in rows.chunks(ROWS_PER_STATEMENT) {
            let on_conflict = SecureOnConflict::<object::Entity>::columns([
                object::Column::TenantId,
                object::Column::InstanceId,
            ])
            .update_columns([
                object::Column::TypeId,
                object::Column::OwnerId,
                object::Column::Scope,
                object::Column::Payload,
                object::Column::UpdatedAtMs,
            ])?;
            let res = object::Entity::insert_many(
                chunk
                    .iter()
                    .cloned()
                    .map(IntoActiveModel::into_active_model),
            )
            .secure()
            .scope_unchecked(&scope)?
            .on_conflict(on_conflict)
            .exec(&conn)
            .await;
            match res {
                Ok(_) | Err(ScopeError::Db(DbErr::RecordNotInserted)) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    async fn write_edges(&self, tenant: Uuid, rows: Vec<edge::Model>) -> anyhow::Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(tenant);
        for chunk in rows.chunks(ROWS_PER_STATEMENT) {
            // A row that is there stays; only its stamp moves forward, so a
            // fill that started before this write keeps it.
            let mut keep = SecureOnConflict::<edge::Entity>::columns([
                edge::Column::TenantId,
                edge::Column::EdgeTypeId,
                edge::Column::Src,
                edge::Column::Dst,
                edge::Column::Relation,
            ])
            .update_columns([edge::Column::UpdatedAtMs])?;
            keep.inner_mut()
                .action_and_where(sea_orm::sea_query::ExprTrait::lt(
                    Expr::col((edge::Entity, edge::Column::UpdatedAtMs)),
                    Expr::cust("excluded.updated_at_ms"),
                ));
            let res = edge::Entity::insert_many(
                chunk
                    .iter()
                    .cloned()
                    .map(IntoActiveModel::into_active_model),
            )
            .secure()
            .scope_unchecked(&scope)?
            .on_conflict(keep)
            .exec(&conn)
            .await;
            match res {
                Ok(_) | Err(ScopeError::Db(DbErr::RecordNotInserted)) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    async fn delete_objects(&self, tenant: Uuid, ids: Vec<String>) -> anyhow::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let conn = self.db.conn()?;
        for chunk in ids.chunks(IDS_PER_STATEMENT) {
            object::Entity::delete_many()
                .secure()
                .scope_with(&AccessScope::for_tenant(tenant))
                .filter(
                    Condition::all().add(object::Column::InstanceId.is_in(chunk.iter().cloned())),
                )
                .exec(&conn)
                .await?;
        }
        Ok(())
    }

    /// The relations of objects that are gone: a deleted object's edges stay
    /// in the graph (its node does too, marked), but nothing should reach it.
    async fn delete_edges_of(&self, tenant: Uuid, ids: &[String]) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        for chunk in ids.chunks(IDS_PER_STATEMENT) {
            edge::Entity::delete_many()
                .secure()
                .scope_with(&AccessScope::for_tenant(tenant))
                .filter(
                    Condition::any()
                        .add(edge::Column::Src.is_in(chunk.iter().cloned()))
                        .add(edge::Column::Dst.is_in(chunk.iter().cloned())),
                )
                .exec(&conn)
                .await?;
        }
        Ok(())
    }

    async fn delete_edge(
        &self,
        tenant: Uuid,
        edge_type_id: &str,
        from: &str,
        to: &str,
        relations: Option<&[&str]>,
    ) -> anyhow::Result<()> {
        let mut cond = Condition::all()
            .add(edge::Column::EdgeTypeId.eq(edge_type_id))
            .add(edge::Column::Src.eq(from))
            .add(edge::Column::Dst.eq(to));
        // `None`: every row of the pair. An unnamed row is `""`.
        if let Some(r) = relations {
            cond = cond.add(edge::Column::Relation.is_in(r.iter().copied()));
        }
        let conn = self.db.conn()?;
        edge::Entity::delete_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .filter(cond)
            .exec(&conn)
            .await?;
        Ok(())
    }

    fn root_condition(q: &RootSelect) -> Condition {
        let mut cond =
            Condition::all().add(object::Column::TypeId.is_in(q.type_ids.iter().cloned()));
        if let Some(s) = &q.scopes {
            cond = cond.add(object::Column::Scope.is_in(s.iter().cloned()));
        }
        if let Some(owners) = &q.owners {
            cond = cond.add(object::Column::OwnerId.is_in(owners.iter().copied()));
        }
        if let Some(f) = &q.filter {
            cond = cond.add(f.clone());
        }
        cond
    }

    /// Who owns the objects a query could return, before the PDP narrows:
    /// the few tenants whose admission is then asked once each. Narrowed by
    /// the query's scopes, so a read of one project asks about its owner, not
    /// about every project of the organization.
    pub async fn owners(
        &self,
        tenant: Uuid,
        type_ids: &[String],
        scopes: Option<&[String]>,
    ) -> anyhow::Result<Vec<Uuid>> {
        let mut cond = Condition::all().add(object::Column::TypeId.is_in(type_ids.iter().cloned()));
        if let Some(s) = scopes {
            cond = cond.add(object::Column::Scope.is_in(s.iter().cloned()));
        }
        let conn = self.db.conn()?;
        let rows: Vec<OwnerRow> = object::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .filter(cond)
            .project_all(&conn, |q| {
                q.select_only()
                    .column(object::Column::OwnerId)
                    .distinct()
                    .into_model::<OwnerRow>()
            })
            .await?;
        Ok(rows.into_iter().map(|r| r.owner_id).collect())
    }

    /// [`Self::owners`] per type: each `(type_id, owner)` pair the tenant
    /// holds objects of, for a decision per type rather than one for all.
    pub async fn owners_by_type(
        &self,
        tenant: Uuid,
        type_ids: &[String],
    ) -> anyhow::Result<Vec<(String, Uuid)>> {
        let conn = self.db.conn()?;
        let rows: Vec<TypeOwnerRow> = object::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .filter(Condition::all().add(object::Column::TypeId.is_in(type_ids.iter().cloned())))
            .project_all(&conn, |q| {
                q.select_only()
                    .column(object::Column::TypeId)
                    .column(object::Column::OwnerId)
                    .distinct()
                    .into_model::<TypeOwnerRow>()
            })
            .await?;
        Ok(rows.into_iter().map(|r| (r.type_id, r.owner_id)).collect())
    }

    /// One page of a query's root, and how many match across every page.
    /// `after` is the cursor's condition; it narrows the page, not the count.
    pub async fn root(
        &self,
        tenant: Uuid,
        q: &RootSelect,
        after: Option<Expr>,
        offset: u64,
        limit: u64,
    ) -> anyhow::Result<(Vec<ObjectNode>, u64)> {
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(tenant);
        let cond = Self::root_condition(q);
        let counted = cond.clone();
        let cursor = after.is_some();
        let page = match after {
            Some(a) => cond.add(a),
            None => cond,
        };
        let mut select = object::Entity::find()
            .secure()
            .scope_with(&scope)
            .filter(page);
        for (expr, order) in &q.order {
            select = select.order_by(expr.clone(), order.clone());
        }
        let rows = select
            .order_by(object::Column::InstanceId, Order::Asc)
            .offset(offset)
            .limit(limit)
            .all(&conn)
            .await?;
        // A page that is not full, read from the start of the matches (no
        // cursor) and not past their end, already says how many there are.
        // Counting is the expensive half of a scoped read over a large type
        // (a payload filter cannot use an index), so it runs only when the
        // page cannot answer it.
        let n = rows.len() as u64;
        let total = if !cursor && n < limit && (n > 0 || offset == 0) {
            offset + n
        } else {
            object::Entity::find()
                .secure()
                .scope_with(&scope)
                .filter(counted)
                .count(&conn)
                .await?
        };
        Ok((rows.into_iter().map(to_node).collect(), total))
    }

    /// Up to `limit` of a query's matches in no order: what a read of every
    /// match asks, ordering them itself. Postgres sorting the whole rows of a
    /// large read spills them to disk (on the stand, 6,500 bindings of 1 KB
    /// sorted through 6 MB of temporary files, most of the statement's time);
    /// sorting the keys after is a few milliseconds.
    pub async fn matches(
        &self,
        tenant: Uuid,
        q: &RootSelect,
        limit: u64,
    ) -> anyhow::Result<Vec<ObjectNode>> {
        let conn = self.db.conn()?;
        let rows = object::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .filter(Self::root_condition(q))
            .limit(limit)
            .all(&conn)
            .await?;
        Ok(rows.into_iter().map(to_node).collect())
    }

    /// How many objects match a query's root: one `COUNT`, no page.
    pub async fn count(&self, tenant: Uuid, q: &RootSelect) -> anyhow::Result<u64> {
        let conn = self.db.conn()?;
        Ok(object::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .filter(Self::root_condition(q))
            .count(&conn)
            .await?)
    }

    /// How many objects of each type the tenant holds, by stored type id.
    pub async fn counts_by_type(&self, tenant: Uuid) -> anyhow::Result<Vec<(String, u64)>> {
        let conn = self.db.conn()?;
        let rows: Vec<TypeCountRow> = object::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .project_all(&conn, |s| {
                s.select_only()
                    .column(object::Column::TypeId)
                    .column_as(Expr::cust("COUNT(*)"), "n")
                    .group_by(object::Column::TypeId)
                    .into_model::<TypeCountRow>()
            })
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| (r.type_id, u64::try_from(r.n).unwrap_or(0)))
            .collect())
    }

    /// Counts per distinct `key` (a `jsonb_build_array` of the grouped
    /// fields) over a query's root, each with its `folds` (one aggregate
    /// expression over the group's rows): `(key, count, folds)`.
    pub async fn groups(
        &self,
        tenant: Uuid,
        q: &RootSelect,
        key: Expr,
        folds: Expr,
    ) -> anyhow::Result<Vec<(Vec<Value>, u64, Value)>> {
        let conn = self.db.conn()?;
        let rows: Vec<GroupRow> = object::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .filter(Self::root_condition(q))
            .project_all(&conn, |s| {
                // By position: the key binds its field names as parameters,
                // and Postgres does not see `payload -> $1` and `payload -> $3`
                // as the same expression.
                s.select_only()
                    .column_as(key, "key")
                    .column_as(Expr::cust("COUNT(*)"), "n")
                    .column_as(folds, "folds")
                    .group_by(Expr::cust("1"))
                    .into_model::<GroupRow>()
            })
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    match r.key {
                        Value::Array(items) => items,
                        other => vec![other],
                    },
                    u64::try_from(r.n).unwrap_or(0),
                    r.folds,
                )
            })
            .collect())
    }

    /// Every relation of `names` in the tenant, as `(relation, from, to)`.
    pub async fn edges_named(
        &self,
        tenant: Uuid,
        names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        let conn = self.db.conn()?;
        let rows = edge::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(tenant))
            .filter(Condition::all().add(edge::Column::Relation.is_in(names.iter().copied())))
            .all(&conn)
            .await?;
        Ok(rows
            .into_iter()
            .map(|e| (e.relation, e.src, e.dst))
            .collect())
    }

    /// The relations of `names` whose both ends are among `ids`, as
    /// `(relation, from, to)`: read by index on the source end, a chunk of
    /// ids per statement, so a project's graph reads its own relations
    /// rather than every relation of the organization.
    pub async fn edges_named_among(
        &self,
        tenant: Uuid,
        names: &[&str],
        ids: &[String],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(tenant);
        let among: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut out = Vec::new();
        for chunk in ids.chunks(IDS_PER_STATEMENT) {
            let rows = edge::Entity::find()
                .secure()
                .scope_with(&scope)
                .filter(
                    Condition::all()
                        .add(edge::Column::Relation.is_in(names.iter().copied()))
                        .add(edge::Column::Src.is_in(chunk.iter().cloned())),
                )
                .all(&conn)
                .await?;
            out.extend(
                rows.into_iter()
                    .filter(|e| among.contains(e.dst.as_str()))
                    .map(|e| (e.relation, e.src, e.dst)),
            );
        }
        Ok(out)
    }

    /// One hop of a query from the rows: the edges by index on whichever end
    /// the seeds are, then the objects they reach.
    pub async fn hop(
        &self,
        tenant: Uuid,
        seeds: &[String],
        hop: Hop<'_>,
    ) -> anyhow::Result<Neighbourhood> {
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(tenant);
        let mut out = Neighbourhood::default();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        for chunk in seeds.chunks(IDS_PER_STATEMENT) {
            let near = if hop.reverse {
                edge::Column::Dst
            } else {
                edge::Column::Src
            };
            let mut cond = Condition::all()
                .add(edge::Column::EdgeTypeId.eq(hop.edge_type_id))
                .add(near.is_in(chunk.iter().cloned()));
            if let Some(r) = hop.relation {
                cond = cond.add(edge::Column::Relation.is_in([r, ""]));
            }
            let rows = edge::Entity::find()
                .secure()
                .scope_with(&scope)
                .filter(cond)
                .all(&conn)
                .await?;
            for e in rows {
                let (from, to) = if hop.reverse {
                    (e.dst, e.src)
                } else {
                    (e.src, e.dst)
                };
                if seen.insert((from.clone(), to.clone())) {
                    out.edges.push(EdgeView {
                        type_id: e.edge_type_id,
                        from,
                        to,
                        relation: Some(e.relation).filter(|r| !r.is_empty()),
                        key: None,
                    });
                }
            }
        }
        let far: Vec<String> = out
            .edges
            .iter()
            .map(|e| e.to.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for chunk in far.chunks(IDS_PER_STATEMENT) {
            let rows = object::Entity::find()
                .secure()
                .scope_with(&scope)
                .filter(
                    Condition::all()
                        .add(object::Column::InstanceId.is_in(chunk.iter().cloned()))
                        .add(object::Column::TypeId.is_in(hop.node_type_ids.iter().cloned())),
                )
                .all(&conn)
                .await?;
            out.nodes.extend(rows.into_iter().map(to_node));
        }
        Ok(out)
    }
}

/// The rows for written nodes: live domain objects to upsert, and the ids of
/// those now marked deleted.
///
/// One row per key, the batch's last write of it winning, the order the graph
/// applied them in. A key twice in one `INSERT … ON CONFLICT DO UPDATE` fails the whole
/// statement ("cannot affect row a second time"), and the mirror then
/// withdraws the tenant: every query goes back to the graph and the next read
/// starts a full refill.
fn object_rows(tenant: Uuid, nodes: &[NodeUpsert]) -> (Vec<object::Model>, Vec<String>) {
    let mut seen = HashSet::new();
    let mut live = Vec::new();
    let mut gone = Vec::new();
    for n in nodes.iter().rev().filter(|n| is_object_type(&n.type_id)) {
        if !seen.insert(n.node_key.as_str()) {
            continue;
        }
        if is_live(&n.payload) {
            live.push(row_of(tenant, &n.type_id, &n.node_key, n.payload.clone()));
        } else {
            gone.push(n.node_key.clone());
        }
    }
    live.reverse();
    gone.reverse();
    (live, gone)
}

fn row_of(tenant: Uuid, type_id: &str, instance_id: &str, payload: Value) -> object::Model {
    let payload = without_nul(payload);
    let scope = payload
        .get("_scope")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // The same reading as `Access::owner_of`: a scope that is a tenant id is
    // the owner; anything else belongs to the organization.
    let owner_id = Uuid::parse_str(scope.trim()).unwrap_or(tenant);
    object::Model {
        tenant_id: tenant,
        instance_id: instance_id.to_string(),
        type_id: type_id.to_string(),
        owner_id,
        scope,
        payload,
        updated_at_ms: now_ms(),
    }
}

fn edge_row(
    tenant: Uuid,
    type_id: &str,
    from: &str,
    to: &str,
    relation: Option<&str>,
) -> edge::Model {
    edge::Model {
        tenant_id: tenant,
        edge_type_id: type_id.to_string(),
        src: from.to_string(),
        dst: to.to_string(),
        relation: relation.unwrap_or_default().to_string(),
        updated_at_ms: now_ms(),
    }
}

fn to_node(row: object::Model) -> ObjectNode {
    ObjectNode {
        type_id: row.type_id,
        instance_id: row.instance_id,
        value: row.payload,
    }
}

/// Postgres refuses U+0000 in TEXT and JSONB.
fn without_nul(v: Value) -> Value {
    match v {
        Value::String(s) if s.contains('\0') => Value::String(s.replace('\0', "")),
        Value::Array(a) => Value::Array(a.into_iter().map(without_nul).collect()),
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| (k.replace('\0', ""), without_nul(v)))
                .collect(),
        ),
        other => other,
    }
}

fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
    )
    .unwrap_or(0)
}

// ── The store with the mirror behind its writes ───────────────────────────

/// The answer of one fill check, shared by every query that waited for it:
/// filled or not, or why the table could not say.
type FilledAnswer = Result<bool, String>;

/// One fill check per tenant at a time (studio-web#1350). Every query used to
/// ask on its own when [`FILLED_TTL`] ran out, at 25 requests a second that
/// was a queue of identical reads on an eight-connection pool. Nothing is
/// kept here: an answer lives in [`FillState::filled_seen`].
struct FilledChecks(crate::ttl_cache::TtlCache<Uuid, FilledAnswer>);

impl Default for FilledChecks {
    fn default() -> Self {
        Self(crate::ttl_cache::TtlCache::new(Duration::ZERO, 4_096))
    }
}

/// Whether a query may read a tenant from the read model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filled {
    Yes,
    /// The table says no: the graph answers and a fill may start.
    No,
    /// The table could not be asked and this process has not seen the tenant
    /// filled lately: the graph answers, and no fill starts on a guess.
    Unknown,
}

/// What this process knows about fills, beyond the table.
#[derive(Default)]
struct FillState {
    running: Mutex<HashSet<Uuid>>,
    /// When a tenant's last fill failed, and how many failed in a row.
    failed_at: Mutex<HashMap<Uuid, (Instant, u32)>>,
    /// Bumped whenever a mirror write fails or a delete lands: a fill that
    /// started under an older generation may have read the graph before the
    /// change, so it must not declare the tenant complete.
    generation: Mutex<HashMap<Uuid, u64>>,
    /// Until when this process trusts each tenant filled without asking the
    /// table: [`FILLED_TTL`] after the table said so, [`FILLED_GRACE`] after
    /// it could not be asked.
    filled_seen: Mutex<HashMap<Uuid, Instant>>,
    /// When the table (or a fill) last said each tenant is filled.
    filled_confirmed: Mutex<HashMap<Uuid, Instant>>,
    /// The fill check in flight per tenant: concurrent queries share one.
    checks: FilledChecks,
    /// Tenants another replica was filling, and since when
    /// ([`FILL_BUSY_WAIT`]).
    busy_since: Mutex<HashMap<Uuid, Instant>>,
}

impl FillState {
    fn generation(&self, tenant: Uuid) -> u64 {
        self.generation
            .lock()
            .map(|g| g.get(&tenant).copied().unwrap_or(0))
            .unwrap_or(u64::MAX)
    }

    fn bump(&self, tenant: Uuid) {
        if let Ok(mut g) = self.generation.lock() {
            *g.entry(tenant).or_insert(0) += 1;
        }
    }

    /// True while this process trusts the tenant filled without asking.
    fn seen_filled(&self, tenant: Uuid) -> bool {
        self.filled_seen
            .lock()
            .is_ok_and(|f| f.get(&tenant).is_some_and(|until| Instant::now() < *until))
    }

    /// Trust the tenant filled for `long`, without asking the table.
    fn trust_filled(&self, tenant: Uuid, long: Duration) {
        if let Ok(mut f) = self.filled_seen.lock() {
            if f.len() >= 4_096 {
                let now = Instant::now();
                f.retain(|_, until| now < *until);
            }
            f.insert(tenant, Instant::now() + long);
        }
    }

    /// The table, or a fill, said the tenant is filled.
    fn note_filled(&self, tenant: Uuid) {
        self.trust_filled(tenant, FILLED_TTL);
        if let Ok(mut c) = self.filled_confirmed.lock() {
            if c.len() >= 4_096 {
                c.retain(|_, at| at.elapsed() < FILLED_GRACE);
            }
            c.insert(tenant, Instant::now());
        }
    }

    /// True when the tenant was said filled within `long`.
    fn confirmed_within(&self, tenant: Uuid, long: Duration) -> bool {
        self.filled_confirmed
            .lock()
            .is_ok_and(|c| c.get(&tenant).is_some_and(|at| at.elapsed() < long))
    }

    fn forget_filled(&self, tenant: Uuid) {
        if let Ok(mut f) = self.filled_seen.lock() {
            f.remove(&tenant);
        }
        if let Ok(mut c) = self.filled_confirmed.lock() {
            c.remove(&tenant);
        }
    }

    /// May a query read `tenant` from the read model? `check` asks the table;
    /// it runs at most once at a time per tenant, under
    /// [`FILLED_CHECK_BUDGET`], and only when [`Self::seen_filled`] says no.
    /// When it fails, a tenant said filled within [`FILLED_GRACE`] stays on
    /// the read model for another [`FILLED_GRACE`] without asking again
    /// (studio-web#1350).
    async fn filled<F, Fut>(&self, tenant: Uuid, check: F) -> Filled
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<bool>>,
    {
        if self.seen_filled(tenant) {
            return Filled::Yes;
        }
        let epoch = self.generation(tenant);
        let answer = self
            .checks
            .0
            .get_or_compute(
                tenant,
                epoch,
                || async move {
                    match tokio::time::timeout(FILLED_CHECK_BUDGET, check()).await {
                        Ok(Ok(filled)) => Ok(filled),
                        Ok(Err(e)) => Err(format!("{e:#}")),
                        Err(_) => Err(format!(
                            "no answer within {} ms",
                            FILLED_CHECK_BUDGET.as_millis()
                        )),
                    }
                },
                // Kept nowhere: the answer goes to `filled_seen`.
                |_| false,
            )
            .await;
        // A withdrawal while the check ran (a newer generation) wins over
        // what the check read before it.
        let current = self.generation(tenant) == epoch;
        match answer {
            Ok(true) if current => {
                self.note_filled(tenant);
                Filled::Yes
            }
            Ok(true) => Filled::Unknown,
            Ok(false) => Filled::No,
            Err(e) if current && self.confirmed_within(tenant, FILLED_GRACE) => {
                if !self.seen_filled(tenant) {
                    warn!(error = %e, grace_secs = FILLED_GRACE.as_secs(), "studio-domain-model: the read model's fill check failed — the tenant, filled lately, stays on the read model");
                    self.trust_filled(tenant, FILLED_GRACE);
                }
                Filled::Yes
            }
            Err(e) => {
                warn!(error = %e, "studio-domain-model: the read model's fill check failed — querying the graph");
                Filled::Unknown
            }
        }
    }

    fn claim(&self, tenant: Uuid) -> bool {
        if let Ok(failed) = self.failed_at.lock()
            && failed
                .get(&tenant)
                .is_some_and(|(at, n)| at.elapsed() < fill_retry_after(*n))
        {
            return false;
        }
        if let Ok(busy) = self.busy_since.lock()
            && busy
                .get(&tenant)
                .is_some_and(|at| at.elapsed() < FILL_BUSY_WAIT)
        {
            return false;
        }
        self.running
            .lock()
            .map(|mut r| r.insert(tenant))
            .unwrap_or(false)
    }

    fn release(&self, tenant: Uuid, outcome: Option<FillOutcome>) {
        if let Ok(mut r) = self.running.lock() {
            r.remove(&tenant);
        }
        if let Ok(mut b) = self.busy_since.lock() {
            if outcome == Some(FillOutcome::Busy) {
                b.insert(tenant, Instant::now());
            } else {
                b.remove(&tenant);
            }
        }
        if let Ok(mut f) = self.failed_at.lock() {
            match outcome {
                None => {
                    let n = f.get(&tenant).map_or(0, |(_, n)| *n);
                    f.insert(tenant, (Instant::now(), n.saturating_add(1)));
                }
                Some(FillOutcome::Filled) => {
                    f.remove(&tenant);
                }
                // Another replica's fill says nothing about this tenant's
                // chances: the count stays as it was.
                Some(FillOutcome::Busy) => {}
            }
        }
        if outcome == Some(FillOutcome::Filled) {
            self.note_filled(tenant);
        }
    }
}

/// A domain store with the mirror behind its writes and in front of its
/// queries.
pub struct IndexedDomainStore {
    inner: Arc<dyn DomainStore>,
    mirror: Arc<DomainMirror>,
    fills: Arc<FillState>,
}

impl IndexedDomainStore {
    pub fn new(inner: Arc<dyn DomainStore>, mirror: Arc<DomainMirror>) -> Self {
        Self {
            inner,
            mirror,
            fills: Arc::new(FillState::default()),
        }
    }

    /// Stop serving a tenant from the mirror after a change reached the graph
    /// and not the rows.
    async fn withdraw(&self, tenant: Uuid, cause: &anyhow::Error) {
        self.fills.bump(tenant);
        self.fills.forget_filled(tenant);
        warn!(error = %format!("{cause:#}"), "studio-domain-model: the read model missed a graph change — queries read the graph until it is refilled");
        if let Err(e) = self.mirror.unfill(tenant).await {
            warn!(error = %format!("{e:#}"), "studio-domain-model: could not withdraw the read model's fill either");
        }
    }

    /// A node write failed. A refusal stored nothing and leaves the rows as
    /// they are. Any other failure (a deadline, a lost answer) may have come
    /// after the graph committed: the written objects are read back and the
    /// rows made to say what the graph holds now. Only when that read fails
    /// too is the tenant withdrawn.
    ///
    /// It used to be withdrawn at once. On a stand with a slow disk, one
    /// ingest batch past the graph's deadline then cost a refill of 130 000
    /// rows, and every query walked the graph until it finished.
    async fn after_failed_nodes(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
        cause: &anyhow::Error,
    ) {
        if super::store::wrote_nothing(cause) {
            return;
        }
        let tenant = ctx.subject_tenant_id();
        match self.reread_nodes(ctx, nodes).await {
            Ok(read) => {
                info!(
                    objects = read.len(),
                    error = %format!("{cause:#}"),
                    "studio-domain-model: a graph write failed after it may have landed — its objects were read back into the read model"
                );
                self.after_nodes(ctx, &read).await;
            }
            Err(e) => {
                self.withdraw(
                    tenant,
                    &anyhow::anyhow!("{cause:#}; reading the objects back failed: {e:#}"),
                )
                .await;
            }
        }
    }

    /// What the graph holds now for each object `nodes` wrote, as writes:
    /// an object that is not live there comes back marked deleted, so its row
    /// goes.
    async fn reread_nodes(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<Vec<NodeUpsert>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for n in nodes.iter().filter(|n| is_object_type(&n.type_id)) {
            if !seen.insert(n.node_key.as_str()) {
                continue;
            }
            let payload = match self.inner.get_object(ctx, &n.node_key).await? {
                Some(o) => o.value,
                None => serde_json::json!({ super::store::DELETED_FIELD: true }),
            };
            out.push(NodeUpsert {
                expected_version: None,
                type_id: n.type_id.clone(),
                node_key: n.node_key.clone(),
                name: None,
                payload,
            });
        }
        Ok(out)
    }

    /// An edge write failed. As [`Self::after_failed_nodes`]: the edges'
    /// sources are walked and a row written for each asked edge the graph
    /// holds; a walk that fails or is cut withdraws the tenant.
    async fn after_failed_edges(
        &self,
        ctx: &SecurityContext,
        asked: &[(String, String, String, Option<String>)],
        cause: &anyhow::Error,
    ) {
        if super::store::wrote_nothing(cause) {
            return;
        }
        let tenant = ctx.subject_tenant_id();
        let res = async {
            let sources: Vec<String> = asked
                .iter()
                .filter(|(t, ..)| is_relation_type(t))
                .map(|(_, from, ..)| from.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            if sources.is_empty() {
                return Ok(());
            }
            let read = self.inner.read_edges_whole(ctx, &sources).await?;
            if !read.cut.is_empty() {
                anyhow::bail!(
                    "{} sources have more edges than a walk carries",
                    read.cut.len()
                );
            }
            let held: HashSet<(String, String, String, String)> = read
                .edges
                .into_iter()
                .map(|e| (e.type_id, e.from, e.to, e.relation.unwrap_or_default()))
                .collect();
            let rows: Vec<edge::Model> = asked
                .iter()
                .filter(|(t, from, to, r)| {
                    held.contains(&(
                        t.clone(),
                        from.clone(),
                        to.clone(),
                        r.clone().unwrap_or_default(),
                    ))
                })
                .map(|(t, from, to, r)| edge_row(tenant, t, from, to, r.as_deref()))
                .collect();
            self.mirror.write_edges(tenant, rows).await
        }
        .await;
        if let Err(e) = res {
            self.withdraw(
                tenant,
                &anyhow::anyhow!("{cause:#}; reading the relations back failed: {e:#}"),
            )
            .await;
        }
    }

    async fn after_nodes(&self, ctx: &SecurityContext, nodes: &[NodeUpsert]) {
        let tenant = ctx.subject_tenant_id();
        let (live, gone) = object_rows(tenant, nodes);
        if !gone.is_empty() {
            // A fill running now may have read these before they were marked;
            // its insert would bring them back after the delete below.
            self.fills.bump(tenant);
        }
        let mut last = None;
        // A deadlock or a lock timeout against a concurrent batch is worth
        // one more try before the whole tenant is given up.
        for attempt in 0..MIRROR_WRITE_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt))).await;
            }
            let res = async {
                self.mirror.write_objects(tenant, live.clone()).await?;
                self.mirror.delete_edges_of(tenant, &gone).await?;
                self.mirror.delete_objects(tenant, gone.clone()).await
            }
            .await;
            match res {
                Ok(()) => return,
                Err(e) => last = Some(e),
            }
        }
        if let Some(e) = last {
            self.withdraw(tenant, &e).await;
        }
    }
}

/// Tries of a mirror write before the tenant is withdrawn.
const MIRROR_WRITE_ATTEMPTS: u32 = 3;

/// Copy a tenant's live objects and their relations into the mirror, then
/// declare it complete.
///
/// The graph is read whole first, objects and relations, and only then are
/// rows written: a fill that fails on the graph (on a stand, every time, on
/// one walk) writes nothing. The rows are not cleared. The fill inserts what
/// is new, rewrites what differs and deletes what is gone, keeping every row
/// a live write stamped after the fill started; over an unchanged tenant it
/// writes nothing. It used to delete every row and insert them all again
/// before it read the relations, 130 000 rows each time, every few minutes.
///
/// No one transaction: until `mark_filled` no query reads these rows, and
/// each statement leaves them a valid step towards the graph, so a fill cut
/// short is finished by the next. One transaction over every row would hold
/// their locks against live writes for its whole length.
///
/// One replica fills a tenant at a time (an advisory lock): the others would
/// read the same graph for the same rows.
#[cfg(any(test, feature = "assembly-tests"))]
async fn fill_tenant(
    inner: &dyn DomainStore,
    mirror: &DomainMirror,
    fills: &FillState,
    ctx: &SecurityContext,
    ontology: &Ontology,
) -> anyhow::Result<FillOutcome> {
    fill_under_lock(inner, mirror, fills, ctx, ontology, false).await
}

/// [`fill_tenant`], and with `unless_filled` nothing when the tenant is
/// filled by the time the lock is held: another replica filled it while this
/// one waited.
async fn fill_under_lock(
    inner: &dyn DomainStore,
    mirror: &DomainMirror,
    fills: &FillState,
    ctx: &SecurityContext,
    ontology: &Ontology,
    unless_filled: bool,
) -> anyhow::Result<FillOutcome> {
    let tenant = ctx.subject_tenant_id();
    let lock = match mirror.lock_fill(tenant).await {
        FillLock::Busy => return Ok(FillOutcome::Busy),
        FillLock::Held(guard) => Some(guard),
        FillLock::Unlocked => None,
    };
    let res = async {
        if unless_filled && mirror.is_filled(tenant).await? {
            return Ok(());
        }
        fill_locked(inner, mirror, fills, ctx, ontology).await
    }
    .await;
    if let Some(guard) = lock
        && let Err(e) = guard.release().await
    {
        warn!(error = %e, "studio-domain-model: the read model's fill lock was not released");
    }
    res.map(|()| FillOutcome::Filled)
}

async fn fill_locked(
    inner: &dyn DomainStore,
    mirror: &DomainMirror,
    fills: &FillState,
    ctx: &SecurityContext,
    ontology: &Ontology,
) -> anyhow::Result<()> {
    let type_ids: Vec<String> = ontology
        .node_types()
        .into_iter()
        .map(|n| n.type_id)
        .collect();
    let tenant = ctx.subject_tenant_id();
    let generation = fills.generation(tenant);
    let started = Instant::now();
    let stamp = now_ms() - FILL_STAMP_MARGIN_MS;
    let objects = inner.list_objects(ctx, &type_ids, None, None).await?;
    let ids: Vec<String> = objects.iter().map(|o| o.instance_id.clone()).collect();
    let read = inner.read_edges_whole(ctx, &ids).await?;
    if !read.cut.is_empty() {
        // Some objects have more edges than one walk may carry, so the rows
        // would miss relations for good. The tenant stays on the graph, which
        // answers them (as it answers everything) until a fill can read them
        // whole; the fill is tried again after its back-off.
        warn!(
            objects = objects.len(),
            edges_read = read.edges.len(),
            cut_seeds = read.cut.len(),
            sample = ?read.cut.iter().take(5).collect::<Vec<_>>(),
            "studio-domain-model: the read model was not filled — some objects' relations exceed the graph's traversal budget"
        );
        anyhow::bail!(
            "{} objects have more relations than one traversal carries; the read model stays unfilled",
            read.cut.len()
        );
    }
    let rows: Vec<object::Model> = objects
        .into_iter()
        .map(|o| row_of(tenant, &o.type_id, &o.instance_id, o.value))
        .collect();
    let written = rows.len();
    let found: HashSet<String> = ids.into_iter().collect();
    let gone: Vec<String> = mirror
        .object_stamps(tenant)
        .await?
        .into_iter()
        .filter(|r| r.updated_at_ms < stamp && !found.contains(&r.instance_id))
        .map(|r| r.instance_id)
        .collect();
    mirror.fill_objects(tenant, rows, stamp).await?;
    mirror
        .delete_stale_objects(tenant, gone.clone(), stamp)
        .await?;

    let edges: Vec<edge::Model> = read
        .edges
        .into_iter()
        .filter(|e| is_relation_type(&e.type_id))
        .map(|e| {
            let mut row = edge_row(tenant, &e.type_id, &e.from, &e.to, e.relation.as_deref());
            row.updated_at_ms = stamp;
            row
        })
        .collect();
    let related = edges.len();
    let had = mirror.edge_rows(tenant).await?;
    let had_keys: HashSet<EdgeKey> = had.iter().map(edge_key).collect();
    let found_edges: HashSet<EdgeKey> = edges.iter().map(edge_key).collect();
    let stale_edges: Vec<EdgeKey> = had
        .iter()
        .filter(|e| e.updated_at_ms < stamp)
        .map(edge_key)
        .filter(|k| !found_edges.contains(k))
        .collect();
    let new_edges: Vec<edge::Model> = edges
        .into_iter()
        .filter(|e| !had_keys.contains(&edge_key(e)))
        .collect();
    let (inserted, deleted) = (new_edges.len(), stale_edges.len());
    mirror.write_edges(tenant, new_edges).await?;
    mirror
        .delete_stale_edges(tenant, stale_edges, stamp)
        .await?;
    if fills.generation(tenant) != generation {
        anyhow::bail!("the read model missed a write while the fill ran; it will be retried");
    }
    mirror.mark_filled(tenant, written, related).await?;
    info!(
        objects = written,
        objects_deleted = gone.len(),
        edges = related,
        edges_inserted = inserted,
        edges_deleted = deleted,
        elapsed_ms = started.elapsed().as_millis(),
        "studio-domain-model: read model filled from the graph"
    );
    Ok(())
}

#[async_trait]
impl DomainStore for IndexedDomainStore {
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
        let tenant = ctx.subject_tenant_id();
        if let Err(e) = self
            .inner
            .create_relation(ctx, edge_type_id, from, to, discriminator, payload)
            .await
        {
            // A write whose answer was lost may still have landed.
            let asked = [(
                edge_type_id.to_string(),
                from.to_string(),
                to.to_string(),
                discriminator.map(str::to_string),
            )];
            self.after_failed_edges(ctx, &asked, &e).await;
            return Err(e);
        }
        if is_relation_type(edge_type_id) {
            let row = edge_row(tenant, edge_type_id, from, to, discriminator);
            if let Err(e) = self.mirror.write_edges(tenant, vec![row]).await {
                self.withdraw(tenant, &e).await;
            }
        }
        Ok(())
    }

    async fn delete_relation(
        &self,
        ctx: &SecurityContext,
        edge_type_id: &str,
        from: &str,
        to: &str,
        relation: Option<&str>,
    ) -> anyhow::Result<RelationRemoval> {
        let tenant = ctx.subject_tenant_id();
        let removed = match self
            .inner
            .delete_relation(ctx, edge_type_id, from, to, relation)
            .await
        {
            Ok(r) => r,
            // The graph could not see whether the edge is there and removed
            // nothing: the row stays, as the edge does.
            Err(e) if is_relation_unseen(&e) => return Err(e),
            Err(e) => {
                // An edge may have gone before the failure.
                self.withdraw(tenant, &e).await;
                return Err(e);
            }
        };
        self.fills.bump(tenant);
        // Exactly the rows the graph dropped. After the named edge went, an
        // older unnamed row may still stand for the relation in the graph,
        // so it stays here too; when the graph had neither, both rows go.
        let rows: Option<Vec<&str>> = match (removed, relation) {
            (_, None) => None,
            (RelationRemoval::Named, Some(r)) => Some(vec![r]),
            (RelationRemoval::Unnamed | RelationRemoval::Absent, Some(r)) => Some(vec![r, ""]),
        };
        if let Err(e) = self
            .mirror
            .delete_edge(tenant, edge_type_id, from, to, rows.as_deref())
            .await
        {
            self.withdraw(tenant, &e).await;
        }
        Ok(removed)
    }

    async fn get_object(
        &self,
        ctx: &SecurityContext,
        instance_id: &str,
    ) -> anyhow::Result<Option<ObjectNode>> {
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
        let n = match self.inner.upsert_nodes(ctx, nodes).await {
            Ok(n) => n,
            Err(e) => {
                self.after_failed_nodes(ctx, nodes, &e).await;
                return Err(e);
            }
        };
        self.after_nodes(ctx, nodes).await;
        Ok(n)
    }

    async fn upsert_nodes_keeping_vectors(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64> {
        let n = match self.inner.upsert_nodes_keeping_vectors(ctx, nodes).await {
            Ok(n) => n,
            Err(e) => {
                self.after_failed_nodes(ctx, nodes, &e).await;
                return Err(e);
            }
        };
        self.after_nodes(ctx, nodes).await;
        Ok(n)
    }

    async fn upsert_edges(
        &self,
        ctx: &SecurityContext,
        edges: &[EdgeUpsert],
    ) -> anyhow::Result<u64> {
        let tenant = ctx.subject_tenant_id();
        let n = match self.inner.upsert_edges(ctx, edges).await {
            Ok(n) => n,
            Err(e) => {
                let asked: Vec<_> = edges
                    .iter()
                    .map(|e| {
                        (
                            e.type_id.clone(),
                            e.from.clone(),
                            e.to.clone(),
                            e.discriminator.clone(),
                        )
                    })
                    .collect();
                self.after_failed_edges(ctx, &asked, &e).await;
                return Err(e);
            }
        };
        let rows: Vec<edge::Model> = edges
            .iter()
            .filter(|e| is_relation_type(&e.type_id))
            .map(|e| {
                edge_row(
                    tenant,
                    &e.type_id,
                    &e.from,
                    &e.to,
                    e.discriminator.as_deref(),
                )
            })
            .collect();
        if let Err(e) = self.mirror.write_edges(tenant, rows).await {
            self.withdraw(tenant, &e).await;
        }
        Ok(n)
    }

    async fn read_edges(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<Vec<EdgeView>> {
        self.inner.read_edges(ctx, seeds).await
    }

    async fn read_edges_whole(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<EdgeRead> {
        self.inner.read_edges_whole(ctx, seeds).await
    }

    async fn neighbours(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
        hop: Hop<'_>,
    ) -> anyhow::Result<Neighbourhood> {
        self.inner.neighbours(ctx, seeds, hop).await
    }

    async fn search(
        &self,
        ctx: &SecurityContext,
        text: &str,
        type_ids: &[String],
        limit: u32,
    ) -> anyhow::Result<Vec<ObjectNode>> {
        self.inner.search(ctx, text, type_ids, limit).await
    }

    async fn read_model(
        &self,
        ctx: &SecurityContext,
        ontology: &Ontology,
    ) -> Option<Arc<DomainMirror>> {
        let tenant = ctx.subject_tenant_id();
        match self
            .fills
            .filled(tenant, || self.mirror.is_filled(tenant))
            .await
        {
            Filled::Yes => return Some(Arc::clone(&self.mirror)),
            Filled::Unknown => return None,
            Filled::No => {}
        }
        if self.fills.claim(tenant) {
            let inner = Arc::clone(&self.inner);
            let mirror = Arc::clone(&self.mirror);
            let fills = Arc::clone(&self.fills);
            let ctx = ctx.clone();
            let ontology = ontology.clone();
            tokio::spawn(async move {
                let outcome = match fill_under_lock(&*inner, &mirror, &fills, &ctx, &ontology, true)
                    .await
                {
                    Ok(outcome) => Some(outcome),
                    Err(e) => {
                        warn!(error = %format!("{e:#}"), "studio-domain-model: read model fill failed — queries stay on the graph");
                        None
                    }
                };
                fills.release(ctx.subject_tenant_id(), outcome);
            });
        }
        None
    }
}

#[cfg(test)]
#[path = "mirror_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "fill_check_tests.rs"]
mod fill_check_tests;

// The read model as a test of a kit's reads over it needs it: what the
// portal's reads cost the rows (studio-web#1077), tested in the assembly.
#[cfg(feature = "assembly-tests")]
#[path = "read_model_harness.rs"]
pub mod read_model_harness;
