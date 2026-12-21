//! An organization's domain objects as a kit's gear writes and reads them
//! (ADR-0066 §8a): the objects it keeps itself, and the ones it mirrors from
//! its own data so the rest of Studio sees them.
//!
//! The core's studio-domain-model fills [`OrgObjects`] on the ClientHub
//! (`hub.get::<dyn OrgObjects>()`); absent, the deployment has no model and
//! a gear keeps its data where it did before. Every call takes the caller
//! and goes through the same rules as the model's own REST routes -- the
//! PDP's answer for `domain.view` and `domain.edit`, a held type refused to
//! anyone but the gear that keeps it -- so a gear does through here what its
//! caller could do, and nothing more. No store is named: ADR-0070's layered
//! model fits behind it.
//!
//! [`TypeNeed`], [`OwnedObject`] and [`StoredObject`] moved from the core's
//! `domain_model::port`, which re-exports them.
//!
//! A gear keeping its **own** records reaches the port as itself
//! ([`KeptByGear`]); a gear's tests write to and query an organization's
//! objects kept in memory ([`MemoryObjects`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::Reached;

/// A type a gear needs in the model, with the fields it writes.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TypeNeed {
    /// The linked gear declaring this need, also for types it leaves open.
    pub declared_by: String,
    pub id: String,
    pub name: String,
    pub description: String,
    /// The type it extends, when it has to be created.
    pub extends: Option<String>,
    pub bucket: Option<String>,
    /// `(name, type expression, description)` of each field.
    pub fields: Vec<(String, String, String)>,
    /// `(name, target entity, verb)` of each relation the type declares.
    pub relations: Vec<(String, String, String)>,
    /// The gear that keeps this type's objects: the generic object writes
    /// refuse them (ADR-0066 §8a). `None` leaves the type open.
    pub held_by: Option<String>,
    /// Whether people search these records by meaning: a held type is not
    /// embedded otherwise — an embedding costs memory and time on every
    /// write, and a deployment or a budget is found by its fields.
    pub searchable: bool,
}

/// One object a gear writes with its own id.
#[derive(Clone, Debug)]
pub struct OwnedObject {
    pub id: String,
    /// The tenant it belongs to (a project, a workspace); empty is the
    /// organization.
    pub scope: String,
    pub payload: Value,
}

/// One stored object.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredObject {
    pub instance_id: String,
    pub payload: Value,
}

/// The caller's organization's domain objects, on the ClientHub.
#[async_trait]
pub trait OrgObjects: Send + Sync + 'static {
    /// Create or replace the object of `entity` (`team`, `org-unit`, …) keyed
    /// by `key`, organization-wide. Answers its instance id, the same for the
    /// same key every time.
    async fn upsert(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        payload: Value,
    ) -> anyhow::Result<String>;

    /// The objects of `entity` the caller may read.
    async fn list(&self, ctx: &SecurityContext, entity: &str) -> anyhow::Result<Vec<StoredObject>>;

    /// Run a query (the body `POST /query` takes) without the screen's page
    /// bound, answering the rows and how many matched.
    async fn query(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)>;

    /// Make sure the caller's model has the type and its fields, adding what
    /// is missing. Never changes or removes what is there.
    async fn ensure_type(&self, ctx: &SecurityContext, need: &TypeNeed) -> anyhow::Result<()>;

    /// Write a gear's objects of `entity` under the ids it chose. Answers how
    /// many were written.
    async fn put_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        objects: Vec<OwnedObject>,
    ) -> anyhow::Result<usize>;

    /// Delete a gear's objects by id; writing an id again brings it back.
    async fn remove_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        ids: Vec<String>,
    ) -> anyhow::Result<usize>;

    /* What a gear that reads its own records as itself asks (#1201: the
    sync in the Project Git kit's crate keeps its artifacts here). Each
    default is the core's port's. */

    /// What `ctx` may read of `entity`'s objects (`None`: any type), as the
    /// model's policy answers `domain.view` for the caller: for a gear that
    /// reads its records as itself ([`as_gear`]) but answers a caller.
    /// `Err` carries [`ObjectAccessDenied`] without a grant, the port's
    /// `TypeAbsence` for a type not in use; any other error means the policy
    /// could not be asked.
    async fn read_access(
        &self,
        _ctx: &SecurityContext,
        _entity: Option<&str>,
    ) -> anyhow::Result<Box<dyn ObjectAccess>> {
        anyhow::bail!("read access is not offered here")
    }

    /// Would [`Self::put_objects`] of `entity` in these scopes (empty is
    /// organization-wide) be admitted? Writes nothing. The default admits.
    async fn check_put(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _scopes: &[String],
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// Relate a gear's objects: `(source entity, relation, from id, to id)`.
    /// Answers `(written, skipped)`; an edge whose end is missing is skipped.
    async fn link_objects(
        &self,
        _ctx: &SecurityContext,
        _links: Vec<(String, String, String, String)>,
    ) -> anyhow::Result<(usize, usize)> {
        anyhow::bail!("batch links are not offered here")
    }

    /// Run a query for its counts (a body with an `aggregate`), answered as
    /// the groups `(key, count)` and how many matched.
    async fn aggregate(
        &self,
        _ctx: &SecurityContext,
        _body: Value,
    ) -> anyhow::Result<(Vec<(Vec<Value>, u64)>, usize)> {
        anyhow::bail!("aggregates are not offered here")
    }

    /// The relations of `names` in the tenant, as `(relation, from, to)`.
    async fn relations(
        &self,
        _ctx: &SecurityContext,
        _names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        anyhow::bail!("relation reads are not offered here")
    }

    /// Objects of `entities` the text finds, best first, with their type.
    async fn search(
        &self,
        _ctx: &SecurityContext,
        _text: &str,
        _entities: &[&str],
        _limit: u32,
    ) -> anyhow::Result<Vec<(String, StoredObject)>> {
        Ok(Vec::new())
    }

    /* What a gear that keeps its records per project or workspace asks
    (#1201: studio-documents' process catalogue). Each default is the core's
    port's. */

    /// Create or replace the object of `entity` keyed by `key` in one
    /// tenant's scope, written unchecked: the gear owns the shape. `scope` is
    /// the core's proof that the caller reaches that tenant (a project, a
    /// workspace, the organization; ADR-0079 Amendment 3), and the core's
    /// port refuses one that is not in the organization `ctx` acts in.
    /// Answers its instance id, the same for the same key and scope every
    /// time.
    async fn upsert_in(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _key: &str,
        _scope: &Reached,
        _payload: Value,
    ) -> anyhow::Result<String> {
        anyhow::bail!("scoped writes are not offered here")
    }

    /// The objects of `entity` in one tenant's scope the caller may read,
    /// `scope` proven as for [`Self::upsert_in`].
    async fn list_in(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _scope: &Reached,
    ) -> anyhow::Result<Vec<StoredObject>> {
        anyhow::bail!("scoped reads are not offered here")
    }

    /// Delete one object of a tenant's scope by its instance id, `scope`
    /// proven as for [`Self::upsert_in`]; writing its key again brings it
    /// back.
    async fn delete(
        &self,
        _ctx: &SecurityContext,
        _scope: &Reached,
        _instance_id: &str,
    ) -> anyhow::Result<()> {
        anyhow::bail!("deletes are not offered here")
    }
}

/// What a caller may read of a gear's objects, as [`OrgObjects::read_access`]
/// answers it.
#[async_trait]
pub trait ObjectAccess: Send + Sync {
    /// Everything in the tenant, with nothing to narrow.
    fn is_unconstrained(&self) -> bool;

    /// The tenant that owns what `scope` (a project or workspace id) names:
    /// the scope itself, else the caller's organization.
    fn owner_of_scope(&self, scope: Option<&str>) -> Uuid;

    /// May the caller touch an object owned by `owner`?
    async fn admits_owner(&self, ctx: &SecurityContext, owner: Uuid) -> bool;
}

/// [`OrgObjects::read_access`] refused: no grant carries the privilege.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectAccessDenied;

impl std::fmt::Display for ObjectAccessDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("access to domain objects is denied")
    }
}

impl std::error::Error for ObjectAccessDenied {}

/// The identity a gear reaches its own records with: a `service` subject with
/// no bearer token, which the core's policy admits to the records a gear
/// keeps (ADR-0066 §8a).
const GEAR_SUBJECT: Uuid = Uuid::from_u128(0x5ee7_0000_0000_4000_8000_0000_0066_08a0);

/// `ctx`'s tenant, reached by the gear itself rather than by the caller: what
/// a gear reads and writes its **own** records with (ADR-0066 §8a), never
/// anything a caller could also read over REST. Moved from the core's
/// `domain_model::port`, which re-exports it (#1201).
pub fn as_gear(ctx: &SecurityContext) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(GEAR_SUBJECT)
        .subject_type("service")
        .subject_tenant_id(ctx.subject_tenant_id())
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow::anyhow!("cannot build the gear's own context: {e}"))
}

/// The objects port reached as the gear itself (ADR-0066 §8a): every call is
/// made as the gear ([`as_gear`]), in the tenant the caller's context names,
/// but [`OrgObjects::read_access`], which asks what the caller may read. What
/// a gear wraps the port in to keep its **own** records; the core's
/// `domain_model::port::KeptByGear`, over this port (#1201).
pub struct KeptByGear(pub Arc<dyn OrgObjects>);

impl KeptByGear {
    /// `port`, reached as the gear.
    pub fn wrap(port: Arc<dyn OrgObjects>) -> Arc<dyn OrgObjects> {
        Arc::new(Self(port))
    }
}

#[async_trait]
impl OrgObjects for KeptByGear {
    async fn upsert(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        payload: Value,
    ) -> anyhow::Result<String> {
        self.0.upsert(&as_gear(ctx)?, entity, key, payload).await
    }

    async fn list(&self, ctx: &SecurityContext, entity: &str) -> anyhow::Result<Vec<StoredObject>> {
        self.0.list(&as_gear(ctx)?, entity).await
    }

    async fn query(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)> {
        self.0.query(&as_gear(ctx)?, body).await
    }

    async fn ensure_type(&self, ctx: &SecurityContext, need: &TypeNeed) -> anyhow::Result<()> {
        self.0.ensure_type(&as_gear(ctx)?, need).await
    }

    async fn put_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        objects: Vec<OwnedObject>,
    ) -> anyhow::Result<usize> {
        self.0.put_objects(&as_gear(ctx)?, entity, objects).await
    }

    async fn remove_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        ids: Vec<String>,
    ) -> anyhow::Result<usize> {
        self.0.remove_objects(&as_gear(ctx)?, entity, ids).await
    }

    /// The one call made as the caller, not as the gear: the question is
    /// what the caller may read, and the gear itself may read everything.
    async fn read_access(
        &self,
        ctx: &SecurityContext,
        entity: Option<&str>,
    ) -> anyhow::Result<Box<dyn ObjectAccess>> {
        self.0.read_access(ctx, entity).await
    }

    async fn check_put(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scopes: &[String],
    ) -> anyhow::Result<()> {
        self.0.check_put(&as_gear(ctx)?, entity, scopes).await
    }

    async fn link_objects(
        &self,
        ctx: &SecurityContext,
        links: Vec<(String, String, String, String)>,
    ) -> anyhow::Result<(usize, usize)> {
        self.0.link_objects(&as_gear(ctx)?, links).await
    }

    async fn aggregate(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<(Vec<Value>, u64)>, usize)> {
        self.0.aggregate(&as_gear(ctx)?, body).await
    }

    async fn relations(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        self.0.relations(&as_gear(ctx)?, names).await
    }

    async fn search(
        &self,
        ctx: &SecurityContext,
        text: &str,
        entities: &[&str],
        limit: u32,
    ) -> anyhow::Result<Vec<(String, StoredObject)>> {
        self.0.search(&as_gear(ctx)?, text, entities, limit).await
    }

    async fn upsert_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        scope: &Reached,
        payload: Value,
    ) -> anyhow::Result<String> {
        self.0
            .upsert_in(&as_gear(ctx)?, entity, key, scope, payload)
            .await
    }

    async fn list_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scope: &Reached,
    ) -> anyhow::Result<Vec<StoredObject>> {
        self.0.list_in(&as_gear(ctx)?, entity, scope).await
    }

    async fn delete(
        &self,
        ctx: &SecurityContext,
        scope: &Reached,
        instance_id: &str,
    ) -> anyhow::Result<()> {
        self.0.delete(&as_gear(ctx)?, scope, instance_id).await
    }
}

/// An organization's objects kept in memory: a double of the core's port for
/// a gear's tests, with no model and no policy behind it. Objects are kept
/// per organization (the caller's context's tenant) and every caller reaches
/// all of them; a scope's proof is taken as it is, not checked against the
/// organization as the core's port checks it.
///
/// Its rules, which a test may lean on:
///
/// - an object written by [`OrgObjects::upsert`] has the instance id
///   `<entity>:<key>`, one by [`OrgObjects::upsert_in`] `<entity>:<scope>:<key>`,
///   one by [`OrgObjects::put_objects`] the id the gear chose; a scoped
///   object's payload carries its scope as `_scope`, as the model's does;
/// - [`OrgObjects::put_objects`] keeps a field the gear does not write;
/// - a query takes the model's body: `type`, `where` (a field, or `id` for
///   the instance id, with `_eq`, `_neq`, `_in`, `_nin`, `_is_null`, `_gt`,
///   `_gte`, `_lt`, `_lte`, a bare value for equality, and `_and`, `_or`,
///   `_not`), `project_ids` (only objects scoped to one of them),
///   `order_by` (`[{"field", "direction"}]`, a missing value last either way),
///   `offset`, `limit`, and for [`OrgObjects::aggregate`] `aggregate.group_by`;
///   `fields` is ignored (whole payloads are answered). Without `order_by`,
///   objects come in the order first written; groups come by their key;
/// - a link is kept when both its ends are there, and skipped otherwise.
#[derive(Default)]
pub struct MemoryObjects {
    held: Mutex<MemoryHeld>,
}

#[derive(Default)]
struct MemoryHeld {
    /// By `(organization, instance id)`.
    objects: BTreeMap<(Uuid, String), Held>,
    /// The types asked for, per organization, first ask first.
    needs: Vec<(Uuid, TypeNeed)>,
    /// `(organization, relation, from, to)`.
    links: Vec<(Uuid, String, String, String)>,
    /// The order objects were first written in.
    written: u64,
}

struct Held {
    entity: String,
    scope: String,
    payload: Value,
    written: u64,
}

impl MemoryObjects {
    pub fn new() -> Self {
        Self::default()
    }

    /// The types gears asked for ([`OrgObjects::ensure_type`]), in every
    /// organization, first ask first.
    pub fn needs(&self) -> Vec<TypeNeed> {
        self.lock().needs.iter().map(|(_, n)| n.clone()).collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryHeld> {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Keep `payload` as `id` of `entity` in `scope`, its fields over the ones
    /// kept when `merge`.
    fn keep(
        &self,
        org: Uuid,
        id: String,
        entity: &str,
        scope: &str,
        mut payload: Value,
        merge: bool,
    ) {
        let mut held = self.lock();
        if let Some(obj) = payload.as_object_mut()
            && !scope.is_empty()
        {
            obj.insert("_scope".to_owned(), Value::String(scope.to_owned()));
        }
        let key = (org, id);
        let written = match held.objects.get(&key) {
            Some(old) => {
                if merge
                    && let (Some(new), Some(old)) =
                        (payload.as_object_mut(), old.payload.as_object())
                {
                    for (k, v) in old {
                        new.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                old.written
            }
            None => {
                held.written += 1;
                held.written
            }
        };
        held.objects.insert(
            key,
            Held {
                entity: entity.to_owned(),
                scope: scope.to_owned(),
                payload,
                written,
            },
        );
    }

    /// The organization's objects `body` selects, in its order, and how many
    /// there are before its page.
    fn select(&self, org: Uuid, body: &Value) -> (Vec<StoredObject>, usize) {
        let held = self.lock();
        let entity = body.get("type").and_then(Value::as_str);
        let scopes: Option<Vec<String>> =
            body.get("project_ids").and_then(Value::as_array).map(|a| {
                a.iter()
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                    .collect()
            });
        let empty = Value::Object(serde_json::Map::new());
        let where_ = body.get("where").unwrap_or(&empty);
        let mut rows: Vec<(&String, &Held)> = held
            .objects
            .iter()
            .filter(|((o, _), _)| *o == org)
            .filter(|(_, h)| entity.is_none_or(|e| h.entity == e))
            .filter(|(_, h)| scopes.as_ref().is_none_or(|s| s.contains(&h.scope)))
            .filter(|((_, id), h)| meets(where_, id, &h.payload))
            .map(|((_, id), h)| (id, h))
            .collect();
        rows.sort_by_key(|(_, h)| h.written);
        if let Some(order) = body.get("order_by").and_then(Value::as_array) {
            rows.sort_by(|(a_id, a), (b_id, b)| {
                for o in order {
                    let Some(field) = o.get("field").and_then(Value::as_str) else {
                        continue;
                    };
                    let desc = o.get("direction").and_then(Value::as_str) == Some("desc");
                    let a = field_of(field, a_id, &a.payload).filter(|v| !v.is_null());
                    let b = field_of(field, b_id, &b.payload).filter(|v| !v.is_null());
                    let ord = order_of(a.as_ref(), b.as_ref());
                    // A missing value comes last either way.
                    let ord = if desc && a.is_some() && b.is_some() {
                        ord.reverse()
                    } else {
                        ord
                    };
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
                std::cmp::Ordering::Equal
            });
        }
        let total = rows.len();
        let offset = body.get("offset").and_then(Value::as_u64).unwrap_or(0);
        let limit = body.get("limit").and_then(Value::as_u64);
        let page = rows
            .into_iter()
            .skip(usize::try_from(offset).unwrap_or(usize::MAX))
            .take(limit.map_or(usize::MAX, |l| usize::try_from(l).unwrap_or(usize::MAX)))
            .map(|(id, h)| StoredObject {
                instance_id: id.clone(),
                payload: h.payload.clone(),
            })
            .collect();
        (page, total)
    }
}

/// `field` of an object: `id` is its instance id.
fn field_of(field: &str, id: &str, payload: &Value) -> Option<Value> {
    if field == "id" {
        Some(Value::String(id.to_owned()))
    } else {
        payload.get(field).cloned()
    }
}

/// Two JSON values equal, a number by its value.
#[allow(clippy::float_cmp)]
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) if a.is_number() && b.is_number() => x == y,
        _ => a == b,
    }
}

/// How two field values order: numbers by value, strings by text, a missing
/// or null value after any other.
fn order_of(a: Option<&Value>, b: Option<&Value>) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let a = a.filter(|v| !v.is_null());
    let b = b.filter(|v| !v.is_null());
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => match (a, b) {
            (Value::Number(x), Value::Number(y)) => x
                .as_f64()
                .partial_cmp(&y.as_f64())
                .unwrap_or(Ordering::Equal),
            (Value::String(x), Value::String(y)) => x.cmp(y),
            (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
            _ => a.to_string().cmp(&b.to_string()),
        },
    }
}

/// Whether an object meets a query's `where`.
fn meets(where_: &Value, id: &str, payload: &Value) -> bool {
    let Some(conditions) = where_.as_object() else {
        return true;
    };
    conditions.iter().all(|(key, cond)| match key.as_str() {
        "_and" => cond
            .as_array()
            .is_some_and(|all| all.iter().all(|w| meets(w, id, payload))),
        "_or" => cond
            .as_array()
            .is_some_and(|any| any.iter().any(|w| meets(w, id, payload))),
        "_not" => !meets(cond, id, payload),
        field => field_matches(cond, field_of(field, id, payload).as_ref()),
    })
}

/// Whether a field's value meets its condition.
fn field_matches(cond: &Value, at: Option<&Value>) -> bool {
    use std::cmp::Ordering;
    let Some(ops) = cond.as_object() else {
        return at.is_some_and(|v| same(v, cond));
    };
    let present = at.filter(|v| !v.is_null());
    let ordered = |want: &Value| present.map(|v| order_of(Some(v), Some(want)));
    ops.iter().all(|(op, want)| match op.as_str() {
        "_eq" => present.is_some_and(|v| same(v, want)),
        "_neq" => !present.is_some_and(|v| same(v, want)),
        "_in" => want
            .as_array()
            .is_some_and(|list| present.is_some_and(|v| list.iter().any(|w| same(v, w)))),
        "_nin" => !want
            .as_array()
            .is_some_and(|list| present.is_some_and(|v| list.iter().any(|w| same(v, w)))),
        "_is_null" => present.is_none() == want.as_bool().unwrap_or(true),
        "_gt" => ordered(want) == Some(Ordering::Greater),
        "_gte" => matches!(ordered(want), Some(Ordering::Greater | Ordering::Equal)),
        "_lt" => ordered(want) == Some(Ordering::Less),
        "_lte" => matches!(ordered(want), Some(Ordering::Less | Ordering::Equal)),
        _ => false,
    })
}

/// What [`MemoryObjects::read_access`] answers: everything in the tenant.
struct Everything(Uuid);

#[async_trait]
impl ObjectAccess for Everything {
    fn is_unconstrained(&self) -> bool {
        true
    }

    fn owner_of_scope(&self, scope: Option<&str>) -> Uuid {
        scope
            .and_then(|s| Uuid::parse_str(s).ok())
            .unwrap_or(self.0)
    }

    async fn admits_owner(&self, _ctx: &SecurityContext, _owner: Uuid) -> bool {
        true
    }
}

#[async_trait]
impl OrgObjects for MemoryObjects {
    async fn upsert(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        payload: Value,
    ) -> anyhow::Result<String> {
        let id = format!("{entity}:{key}");
        self.keep(
            ctx.subject_tenant_id(),
            id.clone(),
            entity,
            "",
            payload,
            false,
        );
        Ok(id)
    }

    async fn list(&self, ctx: &SecurityContext, entity: &str) -> anyhow::Result<Vec<StoredObject>> {
        Ok(self
            .select(
                ctx.subject_tenant_id(),
                &serde_json::json!({"type": entity}),
            )
            .0)
    }

    async fn query(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)> {
        Ok(self.select(ctx.subject_tenant_id(), &body))
    }

    async fn ensure_type(&self, ctx: &SecurityContext, need: &TypeNeed) -> anyhow::Result<()> {
        let org = ctx.subject_tenant_id();
        let mut held = self.lock();
        if !held.needs.iter().any(|(o, n)| *o == org && n.id == need.id) {
            held.needs.push((org, need.clone()));
        }
        Ok(())
    }

    async fn put_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        objects: Vec<OwnedObject>,
    ) -> anyhow::Result<usize> {
        let n = objects.len();
        for o in objects {
            self.keep(
                ctx.subject_tenant_id(),
                o.id,
                entity,
                &o.scope,
                o.payload,
                true,
            );
        }
        Ok(n)
    }

    async fn remove_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        ids: Vec<String>,
    ) -> anyhow::Result<usize> {
        let org = ctx.subject_tenant_id();
        let mut held = self.lock();
        let before = held.objects.len();
        held.objects
            .retain(|(o, id), h| !(*o == org && h.entity == entity && ids.contains(id)));
        Ok(before - held.objects.len())
    }

    async fn read_access(
        &self,
        ctx: &SecurityContext,
        _entity: Option<&str>,
    ) -> anyhow::Result<Box<dyn ObjectAccess>> {
        Ok(Box::new(Everything(ctx.subject_tenant_id())))
    }

    async fn link_objects(
        &self,
        ctx: &SecurityContext,
        links: Vec<(String, String, String, String)>,
    ) -> anyhow::Result<(usize, usize)> {
        let org = ctx.subject_tenant_id();
        let mut held = self.lock();
        let (mut written, mut skipped) = (0, 0);
        for (_, relation, from, to) in links {
            let there = |id: &String| held.objects.contains_key(&(org, id.clone()));
            if !there(&from) || !there(&to) {
                skipped += 1;
                continue;
            }
            let link = (org, relation, from, to);
            if !held.links.contains(&link) {
                held.links.push(link);
            }
            written += 1;
        }
        Ok((written, skipped))
    }

    async fn aggregate(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<(Vec<Value>, u64)>, usize)> {
        let Some(group_by) = body
            .get("aggregate")
            .and_then(|a| a.get("group_by"))
            .and_then(Value::as_array)
        else {
            anyhow::bail!("an aggregate query names its `aggregate`");
        };
        let fields: Vec<String> = group_by
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let mut unpaged = body.clone();
        if let Some(obj) = unpaged.as_object_mut() {
            obj.remove("limit");
            obj.remove("offset");
        }
        let (rows, total) = self.select(ctx.subject_tenant_id(), &unpaged);
        let mut groups: BTreeMap<String, (Vec<Value>, u64)> = BTreeMap::new();
        for row in rows {
            let key: Vec<Value> = fields
                .iter()
                .map(|f| field_of(f, &row.instance_id, &row.payload).unwrap_or(Value::Null))
                .collect();
            groups
                .entry(Value::Array(key.clone()).to_string())
                .or_insert((key, 0))
                .1 += 1;
        }
        Ok((groups.into_values().collect(), total))
    }

    async fn relations(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        let org = ctx.subject_tenant_id();
        Ok(self
            .lock()
            .links
            .iter()
            .filter(|(o, relation, _, _)| *o == org && names.contains(&relation.as_str()))
            .map(|(_, relation, from, to)| (relation.clone(), from.clone(), to.clone()))
            .collect())
    }

    async fn upsert_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        scope: &Reached,
        payload: Value,
    ) -> anyhow::Result<String> {
        let scope = scope.tenant().to_string();
        let id = format!("{entity}:{scope}:{key}");
        self.keep(
            ctx.subject_tenant_id(),
            id.clone(),
            entity,
            &scope,
            payload,
            false,
        );
        Ok(id)
    }

    async fn list_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scope: &Reached,
    ) -> anyhow::Result<Vec<StoredObject>> {
        Ok(self
            .select(
                ctx.subject_tenant_id(),
                &serde_json::json!({"type": entity, "project_ids": [scope.tenant().to_string()]}),
            )
            .0)
    }

    async fn delete(
        &self,
        ctx: &SecurityContext,
        scope: &Reached,
        instance_id: &str,
    ) -> anyhow::Result<()> {
        let mut kept = self.lock();
        let at = (ctx.subject_tenant_id(), instance_id.to_owned());
        let in_scope = kept
            .objects
            .get(&at)
            .is_some_and(|o| o.scope == scope.tenant().to_string());
        if !in_scope {
            anyhow::bail!("there is no object {instance_id} in {}", scope.tenant());
        }
        kept.objects.remove(&at);
        Ok(())
    }
}

#[cfg(test)]
#[path = "objects_tests.rs"]
mod tests;
