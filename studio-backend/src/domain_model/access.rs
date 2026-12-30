//! Which domain objects a caller may read or write (ADR-0035).
//!
//! The gear is a policy enforcement point for one resource,
//! [`DOMAIN_OBJECT_RESOURCE`]: it asks the PDP once per action per request and
//! applies the answer to every object it is about to return or touch. The
//! answer is a set of constraints on `owner_tenant_id`, and an object's owner is
//! its project when it has one (`_scope` holding a tenant id) and the
//! organization otherwise.
//!
//! Graph-storage cannot do this: its node resource carries only the tenant,
//! and every domain object lives in the organization's tenant. So the tenant
//! arm is already enforced there, and what this adds is the refusal (no
//! privilege) and the project narrowing.
//!
//! Evaluation fails closed. A filter this does not understand, a property it
//! does not send, or a project whose place in the tenant tree cannot be read
//! all exclude the object rather than admit it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use authz_resolver_sdk::pep::{AccessRequest, EnforcerError, PolicyEnforcer, ResourceType};
use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::OnceCell;
use toolkit_security::{AccessScope, ScopeFilter, SecurityContext, pep_properties};
use uuid::Uuid;

use super::store::ObjectNode;

/// The PDP resource a domain object is (ADR-0035 §3). `read` maps to
/// `domain.view`, `write` to `domain.edit`.
pub const DOMAIN_OBJECT_RESOURCE: &str = "gts.cf.studio.domain.object.v1~";

pub const READ: &str = "read";
pub const WRITE: &str = "write";

/// Why a caller may not proceed. Carried through `anyhow` and told apart at
/// the REST edge, so a refusal is a 403 and an outage a 503, never a 500.
#[derive(Debug)]
pub enum AccessError {
    /// The PDP refused: no grant carries the privilege.
    Denied,
    /// The PDP could not be asked. Under the roles model that is not a yes.
    Unavailable(String),
    /// The type's objects are a gear's records: only that gear writes them.
    Held(String),
    /// The type is not in use here (ADR-0070 §4, Amendment 1): its kit left
    /// it dormant (its objects stay, read-only), or the kit is not installed
    /// for the caller. The kit ports' one refusal for it
    /// ([`TypeAbsence`](studio_kit_ports::model::TypeAbsence)), answered at
    /// every edge by `rest::absence_problem`.
    Absent(studio_kit_ports::model::TypeAbsence),
}

impl std::fmt::Display for AccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Denied => f.write_str("not permitted on domain objects"),
            Self::Unavailable(m) => write!(f, "authorization unavailable: {m}"),
            Self::Held(m) => write!(f, "{m}: change it through that gear"),
            Self::Absent(absence) => absence.fmt(f),
        }
    }
}

impl std::error::Error for AccessError {}

/// The `AccessError` an error carries, if it is one.
pub fn access_error(e: &anyhow::Error) -> Option<&AccessError> {
    e.downcast_ref::<AccessError>()
}

/// Asks the PDP what a caller may do with domain objects.
#[async_trait]
pub trait ObjectPolicy: Send + Sync {
    /// What `ctx` may touch for `action`. `entity` names the type the request is
    /// about, sent so a policy can grow per-entity rules without the gear
    /// changing (ADR-0035 §4).
    async fn access(
        &self,
        ctx: &SecurityContext,
        action: &str,
        entity: Option<&str>,
    ) -> Result<Access, AccessError>;
}

/// Every object in the caller's tenant: the behaviour before ADR-0035, and
/// what a build without a PDP (the in-memory store, the tests) runs.
pub struct TenantOnly;

#[async_trait]
impl ObjectPolicy for TenantOnly {
    async fn access(
        &self,
        ctx: &SecurityContext,
        _action: &str,
        _entity: Option<&str>,
    ) -> Result<Access, AccessError> {
        Ok(Access::new(ctx, AccessScope::allow_all(), None))
    }
}

/// A gear acting as itself — a `service` subject minted in this process,
/// which carries no bearer token — keeps its own records (ADR-0066 §8a): it
/// has already decided who may change them, as it did when they were
/// account-management rows only it wrote, so its reads and writes are
/// tenant-scoped only. Every other caller is asked of `inner`. A token from
/// outside always carries its bearer, so no request can pass as a gear. A
/// kit gear's reader of the platform's root
/// (`TenantReach::as_gear_reading_root`) reads there and writes nothing.
pub struct GearsKeepTheirOwn(pub Arc<dyn ObjectPolicy>);

pub(crate) fn is_gear_itself(ctx: &SecurityContext) -> bool {
    ctx.subject_type() == Some("service") && ctx.bearer_token().is_none()
}

#[async_trait]
impl ObjectPolicy for GearsKeepTheirOwn {
    async fn access(
        &self,
        ctx: &SecurityContext,
        action: &str,
        entity: Option<&str>,
    ) -> Result<Access, AccessError> {
        if is_gear_itself(ctx) {
            if action != READ && crate::organizations::reads_root_only(ctx) {
                return Err(AccessError::Denied);
            }
            return TenantOnly.access(ctx, action, entity).await;
        }
        self.0.access(ctx, action, entity).await
    }
}

/// Where a tenant sits in the tree: its parent, if any.
#[async_trait]
pub trait TenantParents: Send + Sync {
    async fn parent_of(&self, ctx: &SecurityContext, tenant: Uuid) -> Option<Uuid>;
}

/// How long a tenant chain read for one caller answers its later requests.
/// The tree changes when a project is created or moved, rarely; a project
/// moved under another parent shows within this.
const CHAIN_KEPT_FOR: Duration = Duration::from_secs(45);

/// Past this age a kept chain is still served, and one background read
/// renews it (studio-web#1351): a caller who keeps working never meets an
/// expired chain, so no request walks the tree in its own time and no
/// stampede of walks starts at expiry. A chain is never older than
/// [`CHAIN_KEPT_FOR`] when served.
const CHAIN_REFRESH_AFTER: Duration = Duration::from_secs(30);

/// How many owners one request checks at once. A query over a hundred
/// projects checked them one after another, each a walk of up to eight
/// account-management reads for a caller with a project grant.
pub(super) const OWNERS_AT_ONCE: usize = 8;

/// The most chains kept at once; past it the oldest goes.
const CHAINS_KEPT_MAX: usize = 4096;

/// Tenant chains read across requests (#1041). A cold project screen asks
/// for objects of some 25 owners in each of several concurrent requests, and
/// each request walked every owner's chain through account-management again.
///
/// Only the ancestry is kept, never a PDP answer: every request still asks
/// the PDP and applies its constraints to the chain. Keyed by the caller
/// (subject and its tenant) as well as the owner, because a parent is read
/// with the caller's context and a tenant the caller cannot read ends its
/// chain: one caller's reading is never another's answer. A chain that found
/// no parent at all is not kept: that may be a failed read, which only
/// excludes, and it is asked again next request rather than excluding for the
/// whole time a chain is kept.
///
/// Concurrent requests that need the same chain share one walk, and a chain
/// past [`CHAIN_REFRESH_AFTER`] is renewed in the background while it is
/// still served (studio-web#1351).
///
/// Nothing here needs telling about a grant or a membership changing: a
/// chain is where a tenant sits in the tree, not what the caller may do
/// there, and the PDP is asked afresh on every request. A revoked grant
/// refuses on the next request whatever chain is kept. The one staleness is
/// the tree's own: a project moved under another parent is seen within
/// [`CHAIN_KEPT_FOR`].
#[derive(Debug)]
pub struct TenantChains {
    kept: Mutex<HashMap<ChainKey, KeptChain>>,
    /// The walk in flight per chain, shared by everyone who needs it.
    walking: Mutex<HashMap<ChainKey, Arc<OnceCell<Vec<Uuid>>>>>,
    kept_for: Duration,
    refresh_after: Duration,
}

impl Default for TenantChains {
    fn default() -> Self {
        Self::with_times(CHAIN_KEPT_FOR, CHAIN_REFRESH_AFTER)
    }
}

/// The caller's subject, the caller's tenant, and the owner tenant.
type ChainKey = (Uuid, Uuid, Uuid);
/// When the chain was read, and the owner's ancestry it found.
type KeptChain = (Instant, Vec<Uuid>);

impl TenantChains {
    fn with_times(kept_for: Duration, refresh_after: Duration) -> Self {
        Self {
            kept: Mutex::new(HashMap::new()),
            walking: Mutex::new(HashMap::new()),
            kept_for,
            refresh_after: refresh_after.min(kept_for),
        }
    }

    fn key(ctx: &SecurityContext, tenant: Uuid) -> (Uuid, Uuid, Uuid) {
        (ctx.subject_id(), ctx.subject_tenant_id(), tenant)
    }

    /// The kept chain and its age, while it may still be served.
    fn get(&self, key: &ChainKey) -> Option<(Duration, Vec<Uuid>)> {
        let kept = self.kept.lock().ok()?;
        kept.get(key)
            .map(|(at, chain)| (at.elapsed(), chain))
            .filter(|(age, _)| *age < self.kept_for)
            .map(|(age, chain)| (age, chain.clone()))
    }

    /// `tenant`'s chain for `ctx`: the kept one, renewed in the background
    /// when it is old; else one walk shared by every concurrent caller.
    async fn chain(
        self: &Arc<Self>,
        ctx: &SecurityContext,
        tenant: Uuid,
        tenants: Option<Arc<dyn TenantParents>>,
    ) -> Vec<Uuid> {
        let key = Self::key(ctx, tenant);
        if let Some((age, chain)) = self.get(&key) {
            if age >= self.refresh_after {
                self.renew(key, ctx, tenant, tenants);
            }
            return chain;
        }
        let (cell, _) = self.walk_cell(key);
        self.walk_into(&cell, key, ctx, tenant, tenants.as_deref())
            .await
    }

    /// Walk the chain again in the background, unless a walk is running.
    fn renew(
        self: &Arc<Self>,
        key: ChainKey,
        ctx: &SecurityContext,
        tenant: Uuid,
        tenants: Option<Arc<dyn TenantParents>>,
    ) {
        let (cell, started) = self.walk_cell(key);
        if !started {
            return;
        }
        let this = Arc::clone(self);
        let ctx = ctx.clone();
        tokio::spawn(async move {
            this.walk_into(&cell, key, &ctx, tenant, tenants.as_deref())
                .await;
        });
    }

    /// The walk to join for `key`, and whether it is a new one.
    fn walk_cell(&self, key: ChainKey) -> (Arc<OnceCell<Vec<Uuid>>>, bool) {
        let Ok(mut walking) = self.walking.lock() else {
            // A poisoned lock: walk alone rather than fail.
            return (Arc::new(OnceCell::new()), true);
        };
        if let Some(cell) = walking.get(&key) {
            return (Arc::clone(cell), false);
        }
        let cell = Arc::new(OnceCell::new());
        walking.insert(key, Arc::clone(&cell));
        (cell, true)
    }

    /// Run (or wait for) the walk in `cell`, keep what it found, and stop
    /// offering the walk to later callers: they find the kept chain.
    async fn walk_into(
        &self,
        cell: &Arc<OnceCell<Vec<Uuid>>>,
        key: ChainKey,
        ctx: &SecurityContext,
        tenant: Uuid,
        tenants: Option<&dyn TenantParents>,
    ) -> Vec<Uuid> {
        let chain = cell
            .get_or_init(|| async {
                let chain = walk(tenants, ctx, tenant).await;
                self.put(key, &chain);
                chain
            })
            .await
            .clone();
        if let Ok(mut walking) = self.walking.lock()
            && walking.get(&key).is_some_and(|c| Arc::ptr_eq(c, cell))
        {
            walking.remove(&key);
        }
        chain
    }

    fn put(&self, key: ChainKey, chain: &[Uuid]) {
        if chain.len() < 2 {
            return;
        }
        let Ok(mut kept) = self.kept.lock() else {
            return;
        };
        if kept.len() >= CHAINS_KEPT_MAX && !kept.contains_key(&key) {
            let kept_for = self.kept_for;
            kept.retain(|_, (at, _)| at.elapsed() < kept_for);
            let oldest = (kept.len() >= CHAINS_KEPT_MAX)
                .then(|| kept.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| *k))
                .flatten();
            if let Some(oldest) = oldest {
                kept.remove(&oldest);
            }
        }
        kept.insert(key, (Instant::now(), chain.to_vec()));
    }
}

/// The PDP-backed policy.
pub struct PdpPolicy {
    enforcer: PolicyEnforcer,
    tenants: Arc<dyn TenantParents>,
    /// Tenant chains shared by this policy's requests, for a while.
    chains: Arc<TenantChains>,
}

impl PdpPolicy {
    pub fn new(enforcer: PolicyEnforcer, tenants: Arc<dyn TenantParents>) -> Self {
        Self {
            enforcer,
            tenants,
            chains: Arc::new(TenantChains::default()),
        }
    }
}

/// Properties the constraints may name: the owner, and the subtree arm over it.
static OBJECT_PROPERTIES: &[&str] = &[pep_properties::OWNER_TENANT_ID];

#[async_trait]
impl ObjectPolicy for PdpPolicy {
    async fn access(
        &self,
        ctx: &SecurityContext,
        action: &str,
        entity: Option<&str>,
    ) -> Result<Access, AccessError> {
        let resource = ResourceType::new(DOMAIN_OBJECT_RESOURCE, OBJECT_PROPERTIES);
        let mut request = AccessRequest::new()
            .resource_property(pep_properties::OWNER_TENANT_ID, ctx.subject_tenant_id())
            .require_constraints(true);
        if let Some(entity) = entity {
            request = request.resource_property("entity", entity.to_string());
        }
        let scope = self
            .enforcer
            .access_scope_with(ctx, &resource, action, None, &request)
            .await
            .map_err(|e| match e {
                EnforcerError::EvaluationFailed(m) => AccessError::Unavailable(m.to_string()),
                _ => AccessError::Denied,
            })?;
        if scope.is_deny_all() {
            return Err(AccessError::Denied);
        }
        let access = Access::new(ctx, scope, Some(self.tenants.clone()));
        Ok(access.sharing_chains(self.chains.clone()))
    }
}

/// What one caller may touch for one action, for the rest of a request.
pub struct Access {
    scope: AccessScope,
    org: Uuid,
    tenants: Option<Arc<dyn TenantParents>>,
    /// Each tenant's chain to the root, itself first, read once per request.
    chains: Mutex<HashMap<Uuid, Vec<Uuid>>>,
    /// Chains read by this caller's earlier requests, when the policy keeps
    /// them ([`TenantChains`]).
    shared: Option<Arc<TenantChains>>,
}

impl Access {
    pub(super) fn new(
        ctx: &SecurityContext,
        scope: AccessScope,
        tenants: Option<Arc<dyn TenantParents>>,
    ) -> Self {
        Self {
            scope,
            org: ctx.subject_tenant_id(),
            tenants,
            chains: Mutex::new(HashMap::new()),
            shared: None,
        }
    }

    /// Read and keep tenant chains in `shared` as well, across requests.
    #[must_use]
    pub(super) fn sharing_chains(mut self, shared: Arc<TenantChains>) -> Self {
        self.shared = Some(shared);
        self
    }

    /// The tenant an object belongs to for authorization: its project when
    /// `_scope` names one, the organization otherwise. A free-form scope from
    /// before ADR-0035 is organization-wide: it loses nothing it had, and gains
    /// no project narrowing.
    pub fn owner_of(&self, value: &Value) -> Uuid {
        self.owner_of_scope(value.get("_scope").and_then(Value::as_str))
    }

    /// [`Self::owner_of`] for an object not written yet.
    pub fn owner_of_scope(&self, scope: Option<&str>) -> Uuid {
        scope
            .and_then(|s| Uuid::parse_str(s.trim()).ok())
            .unwrap_or(self.org)
    }

    /// Everything in the tenant, with nothing to narrow: the common answer,
    /// and one that needs no tenant reads.
    pub fn is_unconstrained(&self) -> bool {
        self.scope.is_unconstrained()
    }

    /// May the caller touch an object owned by `owner`?
    pub async fn admits_owner(&self, ctx: &SecurityContext, owner: Uuid) -> bool {
        if self.is_unconstrained() {
            return true;
        }
        if self.scope.is_deny_all() {
            return false;
        }
        let chain = self.chain(ctx, owner).await;
        self.scope
            .constraints()
            .iter()
            .any(|c| c.filters().iter().all(|f| admits(f, owner, &chain)))
    }

    pub async fn admits(&self, ctx: &SecurityContext, node: &ObjectNode) -> bool {
        self.admits_owner(ctx, self.owner_of(&node.value)).await
    }

    /// The objects the caller may see, in their order. Each distinct owner
    /// is asked once ([`Self::admitted_owners`]).
    pub async fn retain(&self, ctx: &SecurityContext, nodes: Vec<ObjectNode>) -> Vec<ObjectNode> {
        if self.is_unconstrained() {
            return nodes;
        }
        let admitted = self
            .admitted_owners(ctx, nodes.iter().map(|n| self.owner_of(&n.value)))
            .await;
        nodes
            .into_iter()
            .filter(|n| admitted.contains(&self.owner_of(&n.value)))
            .collect()
    }

    /// Which of `owners` the caller may touch: each distinct owner asked once,
    /// [`OWNERS_AT_ONCE`] at a time (studio-web#1351).
    pub async fn admitted_owners(
        &self,
        ctx: &SecurityContext,
        owners: impl IntoIterator<Item = Uuid>,
    ) -> HashSet<Uuid> {
        let distinct: HashSet<Uuid> = owners.into_iter().collect();
        if self.is_unconstrained() {
            return distinct;
        }
        let checks: Vec<_> = distinct
            .into_iter()
            .map(|owner| async move { (owner, self.admits_owner(ctx, owner).await) })
            .collect();
        let answers: Vec<(Uuid, bool)> = futures_util::stream::iter(checks)
            .buffer_unordered(OWNERS_AT_ONCE)
            .collect()
            .await;
        answers
            .into_iter()
            .filter_map(|(owner, admitted)| admitted.then_some(owner))
            .collect()
    }

    /// `tenant` and its ancestors, nearest first: read once per request, and
    /// across requests when the policy keeps chains ([`TenantChains`]).
    async fn chain(&self, ctx: &SecurityContext, tenant: Uuid) -> Vec<Uuid> {
        if let Ok(chains) = self.chains.lock()
            && let Some(c) = chains.get(&tenant)
        {
            return c.clone();
        }
        let chain = match &self.shared {
            Some(shared) => shared.chain(ctx, tenant, self.tenants.clone()).await,
            None => walk(self.tenants.as_deref(), ctx, tenant).await,
        };
        if let Ok(mut chains) = self.chains.lock() {
            chains.insert(tenant, chain.clone());
        }
        chain
    }
}

/// `tenant` and its ancestors, nearest first. Bounded, because a cycle in the
/// tree is a fault and not a reason to hang; an unreadable parent ends the
/// chain, which can only exclude.
async fn walk(
    tenants: Option<&dyn TenantParents>,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Vec<Uuid> {
    let mut chain = vec![tenant];
    if let Some(tenants) = tenants {
        let mut at = tenant;
        for _ in 0..8 {
            match tenants.parent_of(ctx, at).await {
                Some(p) if !chain.contains(&p) => {
                    chain.push(p);
                    at = p;
                }
                _ => break,
            }
        }
    }
    chain
}

/// One filter against one object, failing closed on anything not understood.
fn admits(f: &ScopeFilter, owner: Uuid, chain: &[Uuid]) -> bool {
    if f.property() != pep_properties::OWNER_TENANT_ID {
        return false;
    }
    match f {
        ScopeFilter::Eq(e) => e.value().as_uuid() == Some(owner),
        ScopeFilter::In(i) => i.values().iter().any(|v| v.as_uuid() == Some(owner)),
        ScopeFilter::InTenantSubtree(t) => {
            // A status narrowing is a question about the tenant's row this
            // cannot answer here; excluding is the safe half.
            t.descendant_status().is_empty()
                && t.root_tenant_id()
                    .as_uuid()
                    .is_some_and(|root| chain.contains(&root))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use toolkit_security::{ScopeConstraint, ScopeValue};

    const ORG: Uuid = Uuid::from_u128(0x0a);
    const P1: Uuid = Uuid::from_u128(0x01);
    const P2: Uuid = Uuid::from_u128(0x02);
    const ELSEWHERE: Uuid = Uuid::from_u128(0xee);

    struct Tree;
    #[async_trait]
    impl TenantParents for Tree {
        async fn parent_of(&self, _ctx: &SecurityContext, t: Uuid) -> Option<Uuid> {
            (t == P1 || t == P2).then_some(ORG)
        }
    }

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(1))
            .subject_tenant_id(ORG)
            .build()
            .unwrap()
    }

    fn access(scope: AccessScope) -> Access {
        Access::new(&ctx(), scope, Some(Arc::new(Tree)))
    }

    fn object(scope: Option<Uuid>) -> ObjectNode {
        let value = match scope {
            Some(s) => json!({ "name": "x", "_scope": s.to_string() }),
            None => json!({ "name": "x" }),
        };
        ObjectNode {
            type_id: "t".into(),
            instance_id: "i".into(),
            value,
        }
    }

    fn subtree(root: Uuid) -> ScopeFilter {
        ScopeFilter::InTenantSubtree(toolkit_security::InTenantSubtreeScopeFilter::new(
            pep_properties::OWNER_TENANT_ID,
            ScopeValue::Uuid(root),
        ))
    }

    fn owner_in(ids: &[Uuid]) -> ScopeFilter {
        ScopeFilter::in_uuids(pep_properties::OWNER_TENANT_ID, ids.to_vec())
    }

    #[tokio::test]
    async fn the_clamp_admits_the_organization_and_its_projects() {
        // What the PDP answers on the tenant model, with hierarchy declared.
        let a = access(AccessScope::from_constraints(vec![
            ScopeConstraint::new(vec![owner_in(&[ORG])]),
            ScopeConstraint::new(vec![subtree(ORG)]),
        ]));
        assert!(a.admits(&ctx(), &object(None)).await);
        assert!(a.admits(&ctx(), &object(Some(P1))).await);
        assert!(
            !a.admits(&ctx(), &object(Some(ELSEWHERE))).await,
            "outside the tree"
        );
    }

    #[tokio::test]
    async fn a_project_grant_admits_its_projects_and_nothing_organization_wide() {
        // The narrowed answer: every branch of the clamp ANDed with the projects.
        let a = access(AccessScope::from_constraints(vec![
            ScopeConstraint::new(vec![owner_in(&[ORG]), owner_in(&[P1])]),
            ScopeConstraint::new(vec![subtree(ORG), owner_in(&[P1])]),
        ]));
        assert!(a.admits(&ctx(), &object(Some(P1))).await);
        assert!(
            !a.admits(&ctx(), &object(Some(P2))).await,
            "another project"
        );
        assert!(
            !a.admits(&ctx(), &object(None)).await,
            "organization-wide needs an org grant"
        );
    }

    #[tokio::test]
    async fn a_free_form_scope_is_organization_wide() {
        let a = access(AccessScope::from_constraints(vec![ScopeConstraint::new(
            vec![owner_in(&[ORG])],
        )]));
        let mut legacy = object(None);
        legacy.value["_scope"] = json!("workspace-7");
        assert!(a.admits(&ctx(), &legacy).await);
    }

    #[tokio::test]
    async fn a_filter_on_another_property_excludes() {
        let a = access(AccessScope::from_constraints(vec![ScopeConstraint::new(
            vec![ScopeFilter::eq(
                "owner_id",
                ScopeValue::Uuid(Uuid::from_u128(9)),
            )],
        )]));
        assert!(!a.admits(&ctx(), &object(None)).await);
    }

    /// [`Tree`], counting the parents it is asked for.
    #[derive(Default)]
    struct CountingTree(std::sync::atomic::AtomicUsize);
    #[async_trait]
    impl TenantParents for CountingTree {
        async fn parent_of(&self, ctx: &SecurityContext, t: Uuid) -> Option<Uuid> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Tree.parent_of(ctx, t).await
        }
    }

    impl CountingTree {
        fn asked(&self) -> usize {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn ctx_of(subject: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(subject))
            .subject_tenant_id(ORG)
            .build()
            .unwrap()
    }

    fn org_subtree() -> AccessScope {
        AccessScope::from_constraints(vec![ScopeConstraint::new(vec![subtree(ORG)])])
    }

    #[tokio::test]
    async fn a_chain_is_read_once_across_requests_of_one_caller() {
        let tree = Arc::new(CountingTree::default());
        let shared = Arc::new(TenantChains::default());
        for _ in 0..5 {
            let a = Access::new(&ctx(), org_subtree(), Some(tree.clone()))
                .sharing_chains(shared.clone());
            assert!(a.admits(&ctx(), &object(Some(P1))).await);
        }
        // P1's parent, then ORG's (none): two reads, by the first request.
        assert_eq!(tree.asked(), 2);
    }

    #[tokio::test]
    async fn another_caller_reads_its_own_chain() {
        let tree = Arc::new(CountingTree::default());
        let shared = Arc::new(TenantChains::default());
        for subject in [1, 2] {
            let caller = ctx_of(subject);
            let a = Access::new(&caller, org_subtree(), Some(tree.clone()))
                .sharing_chains(shared.clone());
            assert!(a.admits(&caller, &object(Some(P1))).await);
        }
        assert_eq!(tree.asked(), 4);
    }

    #[tokio::test]
    async fn a_chain_without_a_parent_is_asked_again() {
        // No parent may be a root or a failed read: it is not kept.
        let tree = Arc::new(CountingTree::default());
        let shared = Arc::new(TenantChains::default());
        for _ in 0..3 {
            let a = Access::new(&ctx(), org_subtree(), Some(tree.clone()))
                .sharing_chains(shared.clone());
            assert!(!a.admits(&ctx(), &object(Some(ELSEWHERE))).await);
        }
        assert_eq!(tree.asked(), 3);
    }

    #[tokio::test]
    async fn only_the_chain_is_kept_never_the_pdp_answer() {
        // A grant that shrank between two requests refuses at once, though
        // the owner's chain is kept.
        let tree = Arc::new(CountingTree::default());
        let shared = Arc::new(TenantChains::default());
        let wide =
            Access::new(&ctx(), org_subtree(), Some(tree.clone())).sharing_chains(shared.clone());
        assert!(wide.admits(&ctx(), &object(Some(P1))).await);
        let narrow = Access::new(
            &ctx(),
            AccessScope::from_constraints(vec![ScopeConstraint::new(vec![
                subtree(ORG),
                owner_in(&[P2]),
            ])]),
            Some(tree.clone()),
        )
        .sharing_chains(shared);
        assert!(!narrow.admits(&ctx(), &object(Some(P1))).await);
        assert!(narrow.admits(&ctx(), &object(Some(P2))).await);
    }

    /// [`CountingTree`], taking its time over each parent, so concurrent
    /// requests overlap.
    #[derive(Default)]
    struct SlowTree(CountingTree);
    #[async_trait]
    impl TenantParents for SlowTree {
        async fn parent_of(&self, ctx: &SecurityContext, t: Uuid) -> Option<Uuid> {
            tokio::time::sleep(Duration::from_millis(30)).await;
            self.0.parent_of(ctx, t).await
        }
    }

    #[tokio::test]
    async fn concurrent_requests_walk_each_chain_once() {
        // Twenty requests of one caller arrive together over two projects,
        // as a page's parallel reads do when the kept chains have expired.
        let tree = Arc::new(SlowTree::default());
        let shared = Arc::new(TenantChains::default());
        let mut joins = Vec::new();
        for i in 0..20 {
            let tree = tree.clone();
            let shared = shared.clone();
            joins.push(tokio::spawn(async move {
                let a = Access::new(&ctx(), org_subtree(), Some(tree)).sharing_chains(shared);
                let p = if i % 2 == 0 { P1 } else { P2 };
                a.admits(&ctx(), &object(Some(p))).await
            }));
        }
        for j in joins {
            assert!(j.await.unwrap());
        }
        // Each project's chain is two reads (its parent, then ORG's none),
        // walked once for all twenty requests.
        assert_eq!(tree.0.asked(), 4);
    }

    #[tokio::test]
    async fn an_old_chain_is_served_and_renewed_in_the_background() {
        let tree = Arc::new(SlowTree::default());
        let shared = Arc::new(TenantChains::with_times(
            Duration::from_secs(30),
            Duration::from_millis(200),
        ));
        let request = || {
            Access::new(&ctx(), org_subtree(), Some(tree.clone())).sharing_chains(shared.clone())
        };
        assert!(request().admits(&ctx(), &object(Some(P1))).await);
        assert_eq!(tree.0.asked(), 2);
        tokio::time::sleep(Duration::from_millis(250)).await;
        // Past the refresh age: answered from the kept chain without waiting
        // for a walk (two slow reads would take 60 ms)...
        let started = Instant::now();
        for _ in 0..5 {
            assert!(request().admits(&ctx(), &object(Some(P1))).await);
        }
        assert!(started.elapsed() < Duration::from_millis(30));
        // ...and renewed once behind them.
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(tree.0.asked(), 4);
        // Renewed means fresh again: nothing more is read.
        assert!(request().admits(&ctx(), &object(Some(P1))).await);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(tree.0.asked(), 4);
    }

    #[tokio::test]
    async fn an_expired_chain_is_walked_again() {
        // What a moved project relies on: past the keeping time the tree is
        // read again rather than the old place served.
        let tree = Arc::new(CountingTree::default());
        let shared = Arc::new(TenantChains::with_times(
            Duration::from_millis(30),
            Duration::from_millis(30),
        ));
        for _ in 0..2 {
            let a = Access::new(&ctx(), org_subtree(), Some(tree.clone()))
                .sharing_chains(shared.clone());
            assert!(a.admits(&ctx(), &object(Some(P1))).await);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(tree.asked(), 4);
    }

    #[tokio::test]
    async fn a_revoked_grant_refuses_at_once_though_the_chain_is_kept() {
        // A grant or membership change needs no invalidation here: the PDP
        // answer is asked per request, and the next one carries no project.
        let tree = Arc::new(CountingTree::default());
        let shared = Arc::new(TenantChains::default());
        let granted = Access::new(
            &ctx(),
            AccessScope::from_constraints(vec![ScopeConstraint::new(vec![
                subtree(ORG),
                owner_in(&[P1]),
            ])]),
            Some(tree.clone()),
        )
        .sharing_chains(shared.clone());
        assert!(granted.admits(&ctx(), &object(Some(P1))).await);
        let revoked = Access::new(
            &ctx(),
            AccessScope::from_constraints(vec![ScopeConstraint::new(vec![owner_in(&[ORG])])]),
            Some(tree.clone()),
        )
        .sharing_chains(shared);
        assert!(!revoked.admits(&ctx(), &object(Some(P1))).await);
    }

    #[tokio::test]
    async fn each_distinct_owner_is_checked_once() {
        let tree = Arc::new(CountingTree::default());
        let a = access_with(org_subtree(), tree.clone());
        let owners = [P1, P1, P2, P1, P2, ELSEWHERE, ELSEWHERE];
        let admitted = a.admitted_owners(&ctx(), owners).await;
        assert_eq!(admitted, HashSet::from([P1, P2]));
        // P1: two reads, P2: two, ELSEWHERE: one (no parent) — once each.
        assert_eq!(tree.asked(), 5);
    }

    #[tokio::test]
    async fn retain_asks_each_owner_once_and_keeps_the_order() {
        let tree = Arc::new(CountingTree::default());
        let a = access_with(org_subtree(), tree.clone());
        let mut nodes = Vec::new();
        for (i, owner) in [P1, ELSEWHERE, P2, P1, P2].into_iter().enumerate() {
            let mut n = object(Some(owner));
            n.instance_id = i.to_string();
            nodes.push(n);
        }
        let kept: Vec<String> = a
            .retain(&ctx(), nodes)
            .await
            .into_iter()
            .map(|n| n.instance_id)
            .collect();
        assert_eq!(kept, ["0", "2", "3", "4"]);
        assert_eq!(tree.asked(), 5);
    }

    fn access_with(scope: AccessScope, tree: Arc<CountingTree>) -> Access {
        Access::new(&ctx(), scope, Some(tree))
    }

    #[tokio::test]
    async fn allow_all_needs_no_tree() {
        let a = Access::new(&ctx(), AccessScope::allow_all(), None);
        assert!(a.admits(&ctx(), &object(Some(ELSEWHERE))).await);
    }
}
