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
}
