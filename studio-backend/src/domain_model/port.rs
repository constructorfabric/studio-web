//! What the domain model offers another gear in the assembly: write an object
//! by key, and read a type's objects. The reports gear mirrors a roadmap
//! plan's units, teams, people and memberships through it.
//!
//! Narrow on purpose. Both calls go through the same path as `POST /objects`
//! and `GET /objects` -- the caller's `SecurityContext`, the PDP's answer for
//! `domain.edit` and `domain.view` (ADR-0035), validation in `warn` -- so a
//! gear can do through here exactly what its caller could do over REST, and
//! nothing more.
//!
//! A gear whose own records move into the model (ADR-0066: the process
//! catalogue first) also writes and reads them in one tenant's scope, deletes
//! them, and makes sure the model has the type and fields they need
//! ([`DomainObjects::ensure_type`]) -- the one model change offered, and only
//! ever additive.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;

/// The policy behind what a caller may read (ADR-0035), as a test puts it
/// behind the model, and why a read was refused.
#[cfg(test)]
pub use super::access::AccessError;
pub use super::access::ObjectPolicy;
/// A kit's model overlay and what applying it changed (ADR-0067 §6): the
/// format another gear (studio-kits) reads from a kit's manifest.
pub use super::kit_overlay::{
    KitModelChange, KitModelError, KitOverlay, OverlayType, PROJECT_ENTITY, kit_entity_id,
    kit_type_gts, validate as validate_kit_overlay,
};
use super::service::{DomainModelService, WriteOptions};
use super::validate::ValidateMode;

/// A type a gear needs in the model, one object a gear writes with its own
/// id, and one stored object: the objects port's
/// (`studio_kit_ports::objects`), so a kit's own crate names them too.
pub use studio_kit_ports::objects::{OwnedObject, TypeNeed};

/// What [`DomainObjects::retype_in`] stores: the payload, from what is
/// stored now (`None`: nothing yet) and the entity the new type is.
pub type Retype = Box<dyn FnOnce(Option<&Value>, &str) -> Value + Send>;

pub use studio_kit_ports::objects::StoredObject;

#[async_trait]
pub trait DomainObjects: Send + Sync {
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

    /// What `ctx` may read of `entity`'s objects: the domain-object policy's
    /// answer to `domain.view`, the one `POST /query` asks (ADR-0035). For a
    /// gear that reads its records as itself ([`KeptByGear`]) but answers a
    /// caller: it applies this to what it returns, so the caller sees what
    /// the query would show them. `Err` carries an
    /// [`AccessError`](super::access::AccessError): `Denied` without a grant,
    /// `Unavailable` when the PDP cannot be asked. A port without a policy
    /// answers what a build without a PDP reads: the caller's tenant.
    async fn read_access(
        &self,
        ctx: &SecurityContext,
        entity: Option<&str>,
    ) -> anyhow::Result<super::access::Access> {
        use super::access::ObjectPolicy as _;
        Ok(super::access::TenantOnly
            .access(ctx, super::access::READ, entity)
            .await?)
    }

    /// Create or replace the object of `entity` keyed by `key` in one
    /// tenant's scope (`scope` is its id: a project, a workspace, an
    /// organization). Written unchecked: the gear owns the shape.
    async fn upsert_in(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _key: &str,
        _scope: &str,
        _payload: Value,
    ) -> anyhow::Result<String> {
        anyhow::bail!("scoped writes are not offered here")
    }

    /// The objects of `entity` in one tenant's scope the caller may read.
    async fn list_in(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _scope: &str,
    ) -> anyhow::Result<Vec<StoredObject>> {
        anyhow::bail!("scoped reads are not offered here")
    }

    /// Delete an object (it is marked, see `store::DELETED_FIELD`).
    async fn delete(&self, _ctx: &SecurityContext, _instance_id: &str) -> anyhow::Result<()> {
        anyhow::bail!("deletes are not offered here")
    }

    /// Store the object of `from` keyed `key` in `scope` as `to`, a type that
    /// is a `from` (a kit's Project subtype of `project`, ADR-0073
    /// amendment): `make` answers its payload from what is stored now. The
    /// object gets the new type's id, keeps its relations, and the old one is
    /// marked deleted. Answers the new id and whether anything was written.
    async fn retype_in(
        &self,
        _ctx: &SecurityContext,
        _from: &str,
        _to: &str,
        _key: &str,
        _scope: &str,
        _make: Retype,
    ) -> anyhow::Result<(String, bool)> {
        anyhow::bail!("retyping is not offered here")
    }

    /// Make sure the caller's model has the type and its fields, adding what
    /// is missing. Never changes or removes what is there.
    async fn ensure_type(&self, _ctx: &SecurityContext, _need: &TypeNeed) -> anyhow::Result<()> {
        anyhow::bail!("model changes are not offered here")
    }

    /// Store Studio's own model for the caller's organization and register
    /// its types: what a new organization gets before anything is written in
    /// it. A model already stored only gains the Studio types it lacks.
    async fn prepare_model(&self, _ctx: &SecurityContext) -> anyhow::Result<()> {
        Ok(())
    }

    /// Write a gear's objects of `entity` under the ids it chose, in batches
    /// (ADR-0066 §8a): the target scheme, where the gear keeps no store of
    /// its own.
    async fn put_objects(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _objects: Vec<OwnedObject>,
    ) -> anyhow::Result<usize> {
        anyhow::bail!("batch writes are not offered here")
    }

    /// Would [`Self::put_objects`] of `entity` in these scopes (empty is
    /// organization-wide) be admitted for the caller? Writes nothing. A gear
    /// about to read a large set in order to write it asks first, so a
    /// refusal costs no read. The default admits: a port that cannot tell
    /// leaves the answer to the write.
    async fn check_put(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _scopes: &[String],
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// Create one object only if its id is free: `false` when it is taken.
    /// A gear serializes concurrent writers with it.
    async fn claim(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _id: &str,
        _payload: Value,
    ) -> anyhow::Result<bool> {
        anyhow::bail!("claims are not offered here")
    }

    /// Delete a gear's objects by id; writing an id again brings it back.
    async fn remove_objects(
        &self,
        _ctx: &SecurityContext,
        _entity: &str,
        _ids: Vec<String>,
    ) -> anyhow::Result<usize> {
        anyhow::bail!("batch deletes are not offered here")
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

    /// Run a query (the body `POST /query` takes) without the screen's page
    /// bound, answering the rows as stored objects and how many matched.
    async fn query(
        &self,
        _ctx: &SecurityContext,
        _body: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)> {
        anyhow::bail!("queries are not offered here")
    }

    /// Run a query for its counts: the body `POST /query` takes, with an
    /// `aggregate`, answered as the groups `(key, count)` and how many
    /// matched. Send `"limit": 0` to read no rows at all: the read model then
    /// answers with one `GROUP BY` over the matches.
    ///
    /// What a gear counts with instead of fetching the rows to count them.
    async fn aggregate(
        &self,
        _ctx: &SecurityContext,
        _body: Value,
    ) -> anyhow::Result<(Vec<(Vec<Value>, u64)>, usize)> {
        anyhow::bail!("aggregates are not offered here")
    }

    /// [`Self::aggregate`] with each group's folds (`sum`, `avg`, `min`,
    /// `max`), as the objects port hands them to a kit's crate
    /// (`studio_kit_ports::objects::OrgObjects::aggregate_folds`).
    async fn aggregate_folds(
        &self,
        _ctx: &SecurityContext,
        _body: Value,
    ) -> anyhow::Result<(Vec<studio_kit_ports::objects::ObjectGroup>, usize)> {
        anyhow::bail!("aggregate folds are not offered here")
    }

    /// Every type of the tenant's model, and whether it is abstract.
    async fn entity_types(&self, _ctx: &SecurityContext) -> anyhow::Result<Vec<(String, bool)>> {
        Ok(Vec::new())
    }

    /// The relations of `names` in the tenant, as `(relation, from, to)`.
    async fn relations(
        &self,
        _ctx: &SecurityContext,
        _names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        anyhow::bail!("relation reads are not offered here")
    }

    /// [`Self::relations`] narrowed to the relations whose both ends are
    /// among `ids`, read from those objects' edges. Defaulted to the
    /// tenant's relations narrowed here.
    async fn relations_among(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
        ids: &[String],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        let among: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        Ok(self
            .relations(ctx, names)
            .await?
            .into_iter()
            .filter(|(_, from, to)| among.contains(from.as_str()) && among.contains(to.as_str()))
            .collect())
    }

    /// Make the caller's organization's model carry exactly kit `slug`'s
    /// overlay at `version` (ADR-0067 §6): install or upgrade with an
    /// overlay, uninstall with `None`. A conflict or a malformed overlay is a
    /// [`KitModelError`] the error can be downcast to.
    async fn sync_kit_model(
        &self,
        _ctx: &SecurityContext,
        _slug: &str,
        _version: &str,
        _overlay: Option<&KitOverlay>,
    ) -> anyhow::Result<KitModelChange> {
        anyhow::bail!("kit models are not offered here")
    }

    /// The `kit-rename` sweep (ADR-0071 §8): move the caller's
    /// organization's kit marks of Studio's own kits to the kits that bring
    /// the pieces now, as one version with no inverse. Answers what moved.
    async fn rename_kit_marks(&self, _ctx: &SecurityContext) -> anyhow::Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// The kits the caller's organization's model carries, with the version
    /// each overlay was applied at.
    async fn kit_models(
        &self,
        _ctx: &SecurityContext,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        Ok(Default::default())
    }

    /// The caller's organization's model as it stands, whole: every type
    /// with its properties and the marks of the kit that brought each piece
    /// (what studio-kits reads the effective model of the domain-model kit
    /// port from, `studio_kit_ports::model`).
    async fn model_document(&self, _ctx: &SecurityContext) -> anyhow::Result<Value> {
        anyhow::bail!("model reads are not offered here")
    }

    /// Objects of `entities` the text finds, best first, with their node type.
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

/// The objects port a kit's own crate reaches the model through
/// (`studio_kit_ports::objects::OrgObjects`): this port, narrowed to what it
/// offers there. Registered beside [`DomainObjects`] on the ClientHub.
///
/// A type not in use here (ADR-0070 §4, Amendment 1) is handed on as the
/// port's own [`TypeAbsence`](studio_kit_ports::model::TypeAbsence), which a
/// kit's crate can downcast to, since it cannot name the core's
/// [`AccessError`](super::access::AccessError); every other error unchanged.
///
/// A scoped call carries the core's proof of its scope (ADR-0079 Amendment
/// 3), admitted only in the organization the call acts in: the scope is that
/// organization, or hangs under it as account-management (the second field)
/// reads it as the proof's caller. Without account-management only the
/// organization itself is admitted.
pub struct KitObjectsPort(
    pub Arc<dyn DomainObjects>,
    pub Option<Arc<dyn account_management_sdk::AccountManagementClient>>,
);

impl KitObjectsPort {
    /// `scope`'s id, once it is shown to be in the organization `ctx` acts
    /// in.
    async fn scope_in(
        &self,
        ctx: &SecurityContext,
        scope: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<String> {
        let org = ctx.subject_tenant_id();
        let tenant = scope.tenant();
        let inside = tenant == org
            || match &self.1 {
                Some(am) => {
                    crate::org_scope::org_of(am.as_ref(), scope.acting(), tenant).await == org
                }
                None => false,
            };
        anyhow::ensure!(
            inside,
            "{tenant} is not in the organization {org} this call acts in"
        );
        Ok(tenant.to_string())
    }
}

impl KitObjectsPort {
    /// The organization `org` proves, for the platform's approval queue: its
    /// tenant, once account-management (the second field), read as the
    /// proof's caller, shows it is an organization -- not a project or a
    /// workspace under one, nor the platform's root. Without
    /// account-management, the tenant proven, unless it is the root.
    async fn organization_proven(
        &self,
        org: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<uuid::Uuid> {
        let tenant = org.tenant();
        let organization = tenant != studio_kit_ports::connectors::PLATFORM_ROOT_TENANT
            && match &self.1 {
                Some(am) => {
                    crate::org_scope::org_of(am.as_ref(), org.acting(), tenant).await == tenant
                }
                None => true,
            };
        if !organization {
            return Err(
                anyhow::Error::new(studio_kit_ports::reach::NotReached::Refused(tenant)).context(
                    "the platform's approval queue takes an organization's own requests only",
                ),
            );
        }
        Ok(tenant)
    }
}

/// The core keeping the platform's approval queue
/// (`OrgObjects::submit_approval`, `withdraw_approval`; ADR-0079 Amendment
/// 3): the gear's own identity ([`as_gear`]) in the platform's root, made
/// here for those two writes only, never handed to a kit.
fn approval_writer() -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(GEAR_SUBJECT)
        .subject_type("service")
        .subject_tenant_id(studio_kit_ports::connectors::PLATFORM_ROOT_TENANT)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow::anyhow!("cannot build the approval queue's writer: {e}"))
}

/// Whether the platform's approval queue holds the request of `kind` for
/// `key` of `organization` open, read as the core that wrote it
/// ([`approval_writer`]): what the core's word that a curator answers it
/// stands on (`reach::TenantReach::answer_approval`).
pub(crate) async fn approval_open(
    objects: &dyn DomainObjects,
    kind: &str,
    organization: uuid::Uuid,
    key: &str,
) -> anyhow::Result<bool> {
    use studio_kit_ports::objects::{APPROVAL_REQUEST, approval_id};
    let id = approval_id(kind, organization, key);
    match objects.list(&approval_writer()?, APPROVAL_REQUEST).await {
        Ok(open) => Ok(open.iter().any(|o| o.instance_id == id)),
        // The queue's type not in the root's model: nothing was ever asked.
        Err(e) if type_absence(&e).is_some() => Ok(false),
        Err(e) => Err(e),
    }
}

fn kit_error(e: anyhow::Error) -> anyhow::Error {
    match type_absence(&e) {
        Some(absence) => anyhow::Error::new(absence.clone()),
        None => e,
    }
}

#[async_trait]
impl studio_kit_ports::objects::OrgObjects for KitObjectsPort {
    fn kept_by_gear(&self) -> Option<Arc<dyn studio_kit_ports::objects::OrgObjects>> {
        // The same port over the model reached as the gear ([`KeptByGear`]):
        // the scope checks stay the caller's, the reads and writes the gear's.
        Some(Arc::new(KitObjectsPort(
            KeptByGear::wrap(Arc::clone(&self.0)),
            self.1.clone(),
        )))
    }

    async fn upsert(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        payload: Value,
    ) -> anyhow::Result<String> {
        self.0
            .upsert(ctx, entity, key, payload)
            .await
            .map_err(kit_error)
    }

    async fn list(&self, ctx: &SecurityContext, entity: &str) -> anyhow::Result<Vec<StoredObject>> {
        self.0.list(ctx, entity).await.map_err(kit_error)
    }

    async fn query(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)> {
        self.0.query(ctx, body).await.map_err(kit_error)
    }

    async fn ensure_type(&self, ctx: &SecurityContext, need: &TypeNeed) -> anyhow::Result<()> {
        self.0.ensure_type(ctx, need).await.map_err(kit_error)
    }

    async fn put_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        objects: Vec<OwnedObject>,
    ) -> anyhow::Result<usize> {
        self.0
            .put_objects(ctx, entity, objects)
            .await
            .map_err(kit_error)
    }

    async fn remove_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        ids: Vec<String>,
    ) -> anyhow::Result<usize> {
        self.0
            .remove_objects(ctx, entity, ids)
            .await
            .map_err(kit_error)
    }

    async fn submit_approval(
        &self,
        org: &studio_kit_ports::reach::Reached,
        kind: &str,
        key: &str,
        payload: Value,
    ) -> anyhow::Result<String> {
        use studio_kit_ports::objects::{APPROVAL_REQUEST, approval_id, approval_payload};
        // The organization proven, and its own request only: the id and the
        // organization the request names are the proof's, never the
        // payload's. Written as the core in the root, the one write in the
        // platform's tier an organization's proof makes.
        let organization = self.organization_proven(org).await?;
        let id = approval_id(kind, organization, key);
        let object = OwnedObject {
            id: id.clone(),
            scope: String::new(),
            payload: approval_payload(kind, organization, payload)?,
        };
        self.0
            .put_objects(&approval_writer()?, APPROVAL_REQUEST, vec![object])
            .await
            .map_err(kit_error)?;
        Ok(id)
    }

    async fn withdraw_approval(
        &self,
        org: &studio_kit_ports::reach::Reached,
        kind: &str,
        key: &str,
    ) -> anyhow::Result<()> {
        use studio_kit_ports::objects::{APPROVAL_REQUEST, approval_id};
        let organization = self.organization_proven(org).await?;
        self.0
            .remove_objects(
                &approval_writer()?,
                APPROVAL_REQUEST,
                vec![approval_id(kind, organization, key)],
            )
            .await
            .map_err(kit_error)?;
        Ok(())
    }

    async fn close_answered(
        &self,
        answer: &studio_kit_ports::reach::ApprovalAnswer,
    ) -> anyhow::Result<()> {
        use studio_kit_ports::objects::{APPROVAL_REQUEST, approval_id};
        // The core's word that the caller answers this request: the one
        // request it names, removed as the core wrote it, and nothing else.
        self.0
            .remove_objects(
                &approval_writer()?,
                APPROVAL_REQUEST,
                vec![approval_id(
                    answer.kind(),
                    answer.organization(),
                    answer.key(),
                )],
            )
            .await
            .map_err(kit_error)?;
        Ok(())
    }

    async fn read_access(
        &self,
        ctx: &SecurityContext,
        entity: Option<&str>,
    ) -> anyhow::Result<Box<dyn studio_kit_ports::objects::ObjectAccess>> {
        use super::access::AccessError;
        match self.0.read_access(ctx, entity).await {
            Ok(access) => Ok(Box::new(KitAccess(access))),
            Err(e) => Err(match super::access::access_error(&e) {
                Some(AccessError::Denied | AccessError::Held(_)) => {
                    anyhow::Error::new(studio_kit_ports::objects::ObjectAccessDenied)
                }
                Some(AccessError::Absent(absence)) => anyhow::Error::new(absence.clone()),
                Some(AccessError::Unavailable(m)) => anyhow::anyhow!("{m}"),
                None => e,
            }),
        }
    }

    async fn check_put(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scopes: &[String],
    ) -> anyhow::Result<()> {
        self.0
            .check_put(ctx, entity, scopes)
            .await
            .map_err(kit_error)
    }

    async fn link_objects(
        &self,
        ctx: &SecurityContext,
        links: Vec<(String, String, String, String)>,
    ) -> anyhow::Result<(usize, usize)> {
        self.0.link_objects(ctx, links).await.map_err(kit_error)
    }

    async fn aggregate(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<(Vec<Value>, u64)>, usize)> {
        self.0.aggregate(ctx, body).await.map_err(kit_error)
    }

    async fn aggregate_folds(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<studio_kit_ports::objects::ObjectGroup>, usize)> {
        self.0.aggregate_folds(ctx, body).await.map_err(kit_error)
    }

    async fn relations(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        self.0.relations(ctx, names).await.map_err(kit_error)
    }

    async fn relations_among(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
        ids: &[String],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        self.0
            .relations_among(ctx, names, ids)
            .await
            .map_err(kit_error)
    }

    async fn search(
        &self,
        ctx: &SecurityContext,
        text: &str,
        entities: &[&str],
        limit: u32,
    ) -> anyhow::Result<Vec<(String, StoredObject)>> {
        self.0
            .search(ctx, text, entities, limit)
            .await
            .map_err(kit_error)
    }

    async fn upsert_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        scope: &studio_kit_ports::reach::Reached,
        payload: Value,
    ) -> anyhow::Result<String> {
        let scope = self.scope_in(ctx, scope).await?;
        self.0
            .upsert_in(ctx, entity, key, &scope, payload)
            .await
            .map_err(kit_error)
    }

    async fn list_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scope: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<Vec<StoredObject>> {
        let scope = self.scope_in(ctx, scope).await?;
        self.0.list_in(ctx, entity, &scope).await.map_err(kit_error)
    }

    async fn delete(
        &self,
        ctx: &SecurityContext,
        scope: &studio_kit_ports::reach::Reached,
        instance_id: &str,
    ) -> anyhow::Result<()> {
        self.scope_in(ctx, scope).await?;
        self.0.delete(ctx, instance_id).await.map_err(kit_error)
    }
}

/// The policy's answer as the objects port hands it to a kit's crate.
struct KitAccess(super::access::Access);

#[async_trait]
impl studio_kit_ports::objects::ObjectAccess for KitAccess {
    fn is_unconstrained(&self) -> bool {
        self.0.is_unconstrained()
    }

    fn owner_of_scope(&self, scope: Option<&str>) -> uuid::Uuid {
        self.0.owner_of_scope(scope)
    }

    async fn admits_owner(&self, ctx: &SecurityContext, owner: uuid::Uuid) -> bool {
        self.0.admits_owner(ctx, owner).await
    }
}

/// The domain model's answer to [`DomainObjects`].
pub struct Objects(pub Arc<DomainModelService>);

/// Whether `e` is the domain-object PDP refusing the caller, or a gear's
/// record refusing a generic write: a 403, not a failure.
pub fn is_refusal(e: &anyhow::Error) -> bool {
    super::access::access_error(e).is_some_and(|a| {
        matches!(
            a,
            super::access::AccessError::Denied
                | super::access::AccessError::Held(_)
                | super::access::AccessError::Absent(_)
        )
    })
}

/// The type a refusal says is not in use here (ADR-0070 §4, Amendment 1):
/// dormant, or its kit not installed. What a gear holding an error from this
/// port asks before it answers anything else, so the refusal reaches the
/// caller as the domain model's own ([`absence_problem`]) and not as its
/// gear's "access denied" or a failure.
pub fn type_absence(e: &anyhow::Error) -> Option<&studio_kit_ports::model::TypeAbsence> {
    match super::access::access_error(e)? {
        super::access::AccessError::Absent(absence) => Some(absence),
        _ => None,
    }
}

/// The one REST answer to a [`TypeAbsence`](studio_kit_ports::model::TypeAbsence),
/// whichever gear refuses: a write to a dormant type is a failed
/// precondition whose violation carries `DOMAIN_TYPE_DORMANT` and names the
/// kit; a type not installed for the caller is a not-found whose resource is
/// `DOMAIN_TYPE_NOT_INSTALLED:<kit>`.
pub use super::rest::absence_problem;

/// The port over a model kept in memory: what another gear's tests write to
/// and query, with the real query and write rules.
#[cfg(test)]
pub fn in_memory() -> Arc<dyn DomainObjects> {
    Arc::new(Objects(Arc::new(DomainModelService::new(Arc::new(
        super::store::InMemoryDomainStore::default(),
    )))))
}

/// [`in_memory`] behind the policy production runs on an organization on the
/// `roles` model where the caller holds no grant: every caller is refused,
/// and a gear acting as itself keeps its own records.
#[cfg(test)]
pub fn in_memory_without_grants() -> Arc<dyn DomainObjects> {
    struct NoGrant;

    #[async_trait]
    impl super::access::ObjectPolicy for NoGrant {
        async fn access(
            &self,
            _ctx: &SecurityContext,
            _action: &str,
            _entity: Option<&str>,
        ) -> Result<super::access::Access, super::access::AccessError> {
            Err(super::access::AccessError::Denied)
        }
    }

    Arc::new(Objects(Arc::new(
        DomainModelService::new(Arc::new(super::store::InMemoryDomainStore::default()))
            .with_policy(Arc::new(super::access::GearsKeepTheirOwn(Arc::new(
                NoGrant,
            )))),
    )))
}

#[async_trait]
impl DomainObjects for Objects {
    async fn upsert(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        payload: Value,
    ) -> anyhow::Result<String> {
        let options = WriteOptions {
            scope: None,
            if_absent: false,
            validate: ValidateMode::Warn,
        };
        Ok(self
            .0
            .create_object(ctx, entity, key, options, payload)
            .await?
            .instance_id)
    }

    async fn list(&self, ctx: &SecurityContext, entity: &str) -> anyhow::Result<Vec<StoredObject>> {
        Ok(self
            .0
            .list_objects(ctx, Some(entity), None)
            .await?
            .into_iter()
            .map(|n| StoredObject {
                instance_id: n.instance_id,
                payload: n.value,
            })
            .collect())
    }

    async fn read_access(
        &self,
        ctx: &SecurityContext,
        entity: Option<&str>,
    ) -> anyhow::Result<super::access::Access> {
        Ok(self.0.read_access(ctx, entity).await?)
    }

    async fn upsert_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        scope: &str,
        payload: Value,
    ) -> anyhow::Result<String> {
        let options = WriteOptions {
            scope: Some(scope),
            if_absent: false,
            validate: ValidateMode::Off,
        };
        Ok(self
            .0
            .create_object(ctx, entity, key, options, payload)
            .await?
            .instance_id)
    }

    async fn list_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scope: &str,
    ) -> anyhow::Result<Vec<StoredObject>> {
        Ok(self
            .0
            .list_objects(ctx, Some(entity), Some(scope))
            .await?
            .into_iter()
            .map(|n| StoredObject {
                instance_id: n.instance_id,
                payload: n.value,
            })
            .collect())
    }

    async fn delete(&self, ctx: &SecurityContext, instance_id: &str) -> anyhow::Result<()> {
        self.0.delete_object(ctx, instance_id).await
    }

    async fn retype_in(
        &self,
        ctx: &SecurityContext,
        from: &str,
        to: &str,
        key: &str,
        scope: &str,
        make: Retype,
    ) -> anyhow::Result<(String, bool)> {
        self.0
            .retype_object(ctx, from, to, key, Some(scope), make)
            .await
    }

    async fn prepare_model(&self, ctx: &SecurityContext) -> anyhow::Result<()> {
        self.0.prepare_model(ctx).await
    }

    async fn ensure_type(&self, ctx: &SecurityContext, need: &TypeNeed) -> anyhow::Result<()> {
        self.0.ensure_gear_type(ctx, need).await?;
        if let Some(gear) = &need.held_by {
            crate::data_places::held(gear, &need.id);
        }
        Ok(())
    }

    async fn put_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        objects: Vec<OwnedObject>,
    ) -> anyhow::Result<usize> {
        self.0
            .put_objects_trusted(
                ctx,
                entity,
                objects
                    .into_iter()
                    .map(|o| (o.id, o.scope, o.payload))
                    .collect(),
            )
            .await
    }

    async fn check_put(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scopes: &[String],
    ) -> anyhow::Result<()> {
        self.0.check_put_trusted(ctx, entity, scopes).await
    }

    async fn remove_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        ids: Vec<String>,
    ) -> anyhow::Result<usize> {
        self.0.remove_objects_trusted(ctx, entity, ids).await
    }

    async fn link_objects(
        &self,
        ctx: &SecurityContext,
        links: Vec<(String, String, String, String)>,
    ) -> anyhow::Result<(usize, usize)> {
        self.0.link_objects_trusted(ctx, links).await
    }

    async fn query(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)> {
        let q = super::query::Query::from_json(body).map_err(|e| anyhow::anyhow!(e))?;
        let out = self.0.query_bulk(ctx, &q).await.map_err(|e| match e {
            super::query::QueryError::Invalid(m) => anyhow::anyhow!(m),
            super::query::QueryError::Failed(e) => e,
        })?;
        Ok((
            out.rows
                .items
                .into_iter()
                .map(|r| StoredObject {
                    instance_id: r.id,
                    payload: r.value,
                })
                .collect(),
            out.rows.total,
        ))
    }

    async fn aggregate(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<(Vec<Value>, u64)>, usize)> {
        let q = super::query::Query::from_json(body).map_err(|e| anyhow::anyhow!(e))?;
        if q.aggregate.is_none() {
            anyhow::bail!("an aggregate query names its `aggregate`");
        }
        let out = self.0.query_bulk(ctx, &q).await.map_err(|e| match e {
            super::query::QueryError::Invalid(m) => anyhow::anyhow!(m),
            super::query::QueryError::Failed(e) => e,
        })?;
        Ok((
            out.groups
                .unwrap_or_default()
                .into_iter()
                .map(|g| (g.key, g.count))
                .collect(),
            out.rows.total,
        ))
    }

    async fn aggregate_folds(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<studio_kit_ports::objects::ObjectGroup>, usize)> {
        let q = super::query::Query::from_json(body).map_err(|e| anyhow::anyhow!(e))?;
        if q.aggregate.is_none() {
            anyhow::bail!("an aggregate query names its `aggregate`");
        }
        let out = self.0.query_bulk(ctx, &q).await.map_err(|e| match e {
            super::query::QueryError::Invalid(m) => anyhow::anyhow!(m),
            super::query::QueryError::Failed(e) => e,
        })?;
        Ok((
            out.groups
                .unwrap_or_default()
                .into_iter()
                .map(|g| studio_kit_ports::objects::ObjectGroup {
                    key: g.key,
                    count: g.count,
                    folds: g.folds,
                })
                .collect(),
            out.rows.total,
        ))
    }

    async fn relations(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        self.0.relations_named(ctx, names).await
    }

    async fn relations_among(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
        ids: &[String],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        self.0.relations_named_among(ctx, names, ids).await
    }

    async fn entity_types(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<(String, bool)>> {
        self.0.entity_kinds(ctx).await
    }

    async fn sync_kit_model(
        &self,
        ctx: &SecurityContext,
        slug: &str,
        version: &str,
        overlay: Option<&KitOverlay>,
    ) -> anyhow::Result<KitModelChange> {
        self.0.sync_kit_model(ctx, slug, version, overlay).await
    }

    async fn rename_kit_marks(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<String>> {
        self.0.rename_kit_marks(ctx).await
    }

    async fn kit_models(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        self.0.kit_models(ctx).await
    }

    async fn model_document(&self, ctx: &SecurityContext) -> anyhow::Result<Value> {
        self.0.model_document(ctx).await
    }

    async fn claim(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        id: &str,
        payload: Value,
    ) -> anyhow::Result<bool> {
        self.0.claim_trusted(ctx, entity, id, payload).await
    }

    async fn search(
        &self,
        ctx: &SecurityContext,
        text: &str,
        entities: &[&str],
        limit: u32,
    ) -> anyhow::Result<Vec<(String, StoredObject)>> {
        Ok(self
            .0
            .search_objects(ctx, text, entities, limit)
            .await?
            .into_iter()
            .map(|n| {
                (
                    n.type_id,
                    StoredObject {
                        instance_id: n.instance_id,
                        payload: n.value,
                    },
                )
            })
            .collect())
    }
}

/// The identity a gear reaches its own records with: a `service` subject with
/// no bearer token, which the core's policy admits to the records a gear
/// keeps (ADR-0066 §8a).
const GEAR_SUBJECT: uuid::Uuid = uuid::Uuid::from_u128(0x5ee7_0000_0000_4000_8000_0000_0066_08a0);

/// `ctx`'s tenant, reached by the gear itself rather than by the caller: what
/// a gear reads and writes its **own** records with (ADR-0066 §8a), never
/// anything a caller could also read over REST. The core's alone: a kit's
/// crate reaches it through the objects port's `kept_by_gear`
/// (ADR-0079 Amendment 3).
pub fn as_gear(ctx: &SecurityContext) -> anyhow::Result<SecurityContext> {
    // A kit gear's reader of the platform's root stays the reader: re-made
    // as the gear, it could write the platform's tier it only reads.
    if crate::organizations::reads_root_only(ctx) {
        return Ok(ctx.clone());
    }
    SecurityContext::builder()
        .subject_id(GEAR_SUBJECT)
        .subject_type("service")
        .subject_tenant_id(ctx.subject_tenant_id())
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow::anyhow!("cannot build the gear's own context: {e}"))
}

/// The port a gear reaches its **own** records through (ADR-0066 §8a): every
/// call is made as the gear, in the tenant the caller's context names (#1080).
///
/// Those records were the gear's tables before they moved into the model,
/// and the gear still decides who may see them: its routes authorize the
/// project or workspace first. Through the caller's context instead, the
/// domain-object PDP asked again, and on the `roles` model a member without
/// a grant on the project got an empty project model with no error.
///
/// Never wrap the port for anything a caller could also read over REST — the
/// reports gear's mirror, for one: that path must stay the caller's.
pub struct KeptByGear(pub Arc<dyn DomainObjects>);

impl KeptByGear {
    /// `port`, reached as the gear.
    pub fn wrap(port: Arc<dyn DomainObjects>) -> Arc<dyn DomainObjects> {
        Arc::new(Self(port))
    }
}

#[async_trait]
impl DomainObjects for KeptByGear {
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

    /// The one call made as the caller, not as the gear: the question is
    /// what the caller may read, and the gear itself may read everything.
    async fn read_access(
        &self,
        ctx: &SecurityContext,
        entity: Option<&str>,
    ) -> anyhow::Result<super::access::Access> {
        self.0.read_access(ctx, entity).await
    }

    async fn upsert_in(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        scope: &str,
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
        scope: &str,
    ) -> anyhow::Result<Vec<StoredObject>> {
        self.0.list_in(&as_gear(ctx)?, entity, scope).await
    }

    async fn delete(&self, ctx: &SecurityContext, instance_id: &str) -> anyhow::Result<()> {
        self.0.delete(&as_gear(ctx)?, instance_id).await
    }

    async fn retype_in(
        &self,
        ctx: &SecurityContext,
        from: &str,
        to: &str,
        key: &str,
        scope: &str,
        make: Retype,
    ) -> anyhow::Result<(String, bool)> {
        self.0
            .retype_in(&as_gear(ctx)?, from, to, key, scope, make)
            .await
    }

    async fn ensure_type(&self, ctx: &SecurityContext, need: &TypeNeed) -> anyhow::Result<()> {
        self.0.ensure_type(&as_gear(ctx)?, need).await
    }

    async fn prepare_model(&self, ctx: &SecurityContext) -> anyhow::Result<()> {
        self.0.prepare_model(&as_gear(ctx)?).await
    }

    async fn put_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        objects: Vec<OwnedObject>,
    ) -> anyhow::Result<usize> {
        self.0.put_objects(&as_gear(ctx)?, entity, objects).await
    }

    async fn check_put(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        scopes: &[String],
    ) -> anyhow::Result<()> {
        self.0.check_put(&as_gear(ctx)?, entity, scopes).await
    }

    async fn claim(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        id: &str,
        payload: Value,
    ) -> anyhow::Result<bool> {
        self.0.claim(&as_gear(ctx)?, entity, id, payload).await
    }

    async fn remove_objects(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        ids: Vec<String>,
    ) -> anyhow::Result<usize> {
        self.0.remove_objects(&as_gear(ctx)?, entity, ids).await
    }

    async fn link_objects(
        &self,
        ctx: &SecurityContext,
        links: Vec<(String, String, String, String)>,
    ) -> anyhow::Result<(usize, usize)> {
        self.0.link_objects(&as_gear(ctx)?, links).await
    }

    async fn query(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<StoredObject>, usize)> {
        self.0.query(&as_gear(ctx)?, body).await
    }

    async fn aggregate(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<(Vec<Value>, u64)>, usize)> {
        self.0.aggregate(&as_gear(ctx)?, body).await
    }

    async fn aggregate_folds(
        &self,
        ctx: &SecurityContext,
        body: Value,
    ) -> anyhow::Result<(Vec<studio_kit_ports::objects::ObjectGroup>, usize)> {
        self.0.aggregate_folds(&as_gear(ctx)?, body).await
    }

    async fn entity_types(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<(String, bool)>> {
        self.0.entity_types(&as_gear(ctx)?).await
    }

    async fn relations(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        self.0.relations(&as_gear(ctx)?, names).await
    }

    async fn relations_among(
        &self,
        ctx: &SecurityContext,
        names: &[&str],
        ids: &[String],
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        self.0.relations_among(&as_gear(ctx)?, names, ids).await
    }

    async fn sync_kit_model(
        &self,
        ctx: &SecurityContext,
        slug: &str,
        version: &str,
        overlay: Option<&KitOverlay>,
    ) -> anyhow::Result<KitModelChange> {
        self.0
            .sync_kit_model(&as_gear(ctx)?, slug, version, overlay)
            .await
    }

    async fn rename_kit_marks(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<String>> {
        self.0.rename_kit_marks(&as_gear(ctx)?).await
    }

    async fn kit_models(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        self.0.kit_models(&as_gear(ctx)?).await
    }

    async fn model_document(&self, ctx: &SecurityContext) -> anyhow::Result<Value> {
        self.0.model_document(&as_gear(ctx)?).await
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
}

#[cfg(test)]
mod kit_error_tests {
    use super::kit_error;
    use studio_kit_ports::model::TypeAbsence;

    #[test]
    fn a_type_its_kit_left_reaches_a_kit_crate_as_the_ports_refusal() {
        let dormant = TypeAbsence::Dormant {
            entity: "team".into(),
            kit: crate::kit_registry::testing::BOARD.into(),
        };
        let refused =
            anyhow::Error::from(super::super::access::AccessError::Absent(dormant.clone()))
                .context("upsert team");
        let handed_on = kit_error(refused);
        assert_eq!(handed_on.downcast_ref::<TypeAbsence>(), Some(&dormant));

        // Any other error is handed on unchanged.
        let denied = kit_error(anyhow::Error::from(
            super::super::access::AccessError::Denied,
        ));
        assert!(super::is_refusal(&denied));
        assert!(denied.downcast_ref::<TypeAbsence>().is_none());
    }
}
