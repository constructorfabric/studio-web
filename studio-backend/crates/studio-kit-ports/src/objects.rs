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

use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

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
