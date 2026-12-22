//! Studio AuthZ plugin — the Studio PDP (ADR-0009).
//!
//! Reads the org access config from AM tenant metadata
//! (`cf.studio.access.config.v1`) and switches on `model`:
//!   - `tenant` (or no config / unreadable) → tenant clamp (behaviour == static);
//!   - `roles` → for a Studio resource it maps (resource_type, action) to a
//!     privilege, matches the subject's MEMBER grants, expands roles → privileges,
//!     and allows iff an in-scope grant carries the privilege; else denies.
//!
//! Roles sit ON TOP OF the tenant model, they do not replace it (ADR-0009). The
//! tenant clamp is the invariant outer boundary: every allow the role path emits
//! is AND-ed with tenant isolation, so a grant can only ever NARROW access within
//! the caller's tenant subtree — never widen it or reach across tenants. An
//! org-scoped grant resolves to the full tenant clamp; a project-scoped grant
//! intersects the clamp with the granted scope ids (owner-tenant), which the
//! subtree bound keeps inside the tenant. A mapped Studio resource with no
//! matching grant is denied — membership alone does not confer Work access.
//!
//! Safety: only Studio resources we explicitly map are role-gated. Every other
//! resource (AM tenants/metadata, RG, …) takes the tenant clamp, so selecting
//! this PDP — even with `model = "roles"` — never breaks platform operations.
//! One exception: a family of resources a kit reserves to one service of its
//! own (`access::ServiceOnlyResources`) is refused to every person, whatever
//! their roles or token scopes; the service itself still gets only the tenant
//! clamp.
//!
//! A request about a tenant the PEP names (`context_tenant_id`; graph-storage
//! does it for `?tenant=`) is answered for that tenant alone, and only when
//! the caller reaches it: the target, or a tenant above it, is one of their
//! organizations, or a service's home when that is not a root. Before this, the
//! named target was taken as the caller's own tenant, so any token reached any
//! tenant's graph by naming it. A service a gear vouches for (`rules`, the
//! ADR-0079 access-rules port) is answered by its rule alone.
//!
//! The home a person's token names (`tenant_id`) is a claim the identity
//! provider carries, not a membership. It joins what the person reaches only
//! while an active membership of it, or of an organization above it, says it
//! is theirs; or when it is the shared sandbox, which holds nothing of anybody
//! else's. Leaving an organization, being removed from it or suspended in it
//! ends its reach on the next request, whatever the token still names.
//!
//! The metadata read is itself PEP-gated, so a recursion guard short-circuits
//! authorizing reads of AM tenant-metadata to the tenant clamp.
//!
//! Patterns (client fetch, `GtsTypeId::new(<&str>)`, `resolve_metadata`) mirror
//! the in-crate `connectors` gear, which already reads tenant metadata.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use authz_resolver_sdk::plugin_api::{BatchConcurrency, evaluate_batch_concurrently};
use authz_resolver_sdk::{
    AuthZResolverError, AuthZResolverPluginClient, AuthZResolverPluginSpecV1, Capability,
    Constraint, EvaluationBatchRequest, EvaluationRequest, EvaluationResponse,
    EvaluationResponseContext, InPredicate, InTenantSubtreePredicate, Predicate,
};
use gts::GtsTypeId;
use serde::Deserialize;
use toolkit::Gear;
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit::context::GearCtx;
use toolkit::gts::PluginV1;
use toolkit::gts_publication::GtsPublicationInputs;
use toolkit::plugins::bind_plugin_instances;
use toolkit_security::SecurityContext;
use toolkit_security::pep_properties;
use tracing::{info, warn};
use types_registry_sdk::GtsId;
use uuid::Uuid;

mod rules;
pub use rules::{GearHeldMetadata, ServiceOnlyResources};

pub(crate) const INSTANCE_ID: &str = "cf.studio.authz_resolver.plugin.v1";
/// AM tenant-metadata type holding the org access config (portal writes it).
pub(crate) const ACCESS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.access.config.v1~";

/* ── Config ── */

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StudioAuthZPluginConfig {
    pub vendor: String,
    pub priority: i16,
    /// The shared sandbox tenant (`organizations::sandbox`): the home the
    /// realm's brokers give a person, and the one home that counts without a
    /// membership. The same value as `studio-organizations.sandbox_tenant_id`
    /// (chart value `global.sandboxTenantId`). Blank: no home counts without
    /// a membership.
    pub sandbox_tenant_id: String,
}
impl Default for StudioAuthZPluginConfig {
    fn default() -> Self {
        Self {
            vendor: "constructorfabric".to_owned(),
            priority: 40,
            sandbox_tenant_id: crate::organizations::DEFAULT_SANDBOX_TENANT_ID.to_string(),
        }
    }
}

/* ── Gear ── */

/// The plugin instance is published from configuration (`entities`), the way
/// the platform's own plugins are, and `init` runs only once it is admitted.
///
/// It used to be written with `TypesRegistryClient::register` from `init`.
/// Since types-registry 0.6 that legacy path is not what the authz resolver
/// lists: it selects from the persisted registry, which held only the static
/// plugin, so every decision went to the static tenant clamp. A person could
/// then reach only the tenant their token names, never an organization they
/// joined by invitation, and none of the decisions below (roles, the access
/// config's owner rule, the resources reserved to one service) were made at
/// all.
#[toolkit::gear(
    name = "studio-authz-plugin",
    deps = [types_registry, account_management],
    gts_publication(entities = Self::plugin_instance),
)]
pub struct StudioAuthZPlugin {
    service: OnceLock<Arc<Service>>,
}
impl Default for StudioAuthZPlugin {
    fn default() -> Self {
        Self {
            service: OnceLock::new(),
        }
    }
}

impl StudioAuthZPlugin {
    /// The publication's config-only documents: the plugin instance.
    fn plugin_instance(
        inputs: &GtsPublicationInputs<'_>,
    ) -> anyhow::Result<Vec<(GtsId, serde_json::Value)>> {
        let cfg: StudioAuthZPluginConfig = inputs.config_or_default()?;
        let (id, document) = PluginV1::<AuthZResolverPluginSpecV1>::build_registration(
            INSTANCE_ID,
            cfg.vendor,
            cfg.priority,
        )?;
        Ok(vec![(GtsId::try_new(id.as_ref())?, document)])
    }
}

#[async_trait]
impl Gear for StudioAuthZPlugin {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        let cfg: StudioAuthZPluginConfig = ctx.config_or_default()?;
        info!(vendor = %cfg.vendor, priority = cfg.priority, "Loaded Studio AuthZ plugin config");

        let am = ctx.client_hub().get::<dyn AccountManagementClient>()?;
        // A value that does not parse is no sandbox: every home then needs a
        // membership, which reaches less, never more.
        let sandbox =
            crate::organizations::configured_sandbox_tenant(&cfg.sandbox_tenant_id, PLATFORM_ROOT)
                .unwrap_or_else(|error| {
                    warn!("studio-authz: no home counts without a membership: {error:#}");
                    None
                });
        let service = Arc::new(Service::new(am, ctx.client_hub()).with_sandbox(sandbox));
        self.service
            .set(service.clone())
            .map_err(|_| anyhow::anyhow!("{} gear already initialized", Self::MODULE_NAME))?;

        // The instance was admitted before `init`: bind the scoped client to
        // it, as the admitted manifest lists it.
        let api: Arc<dyn AuthZResolverPluginClient> = service;
        bind_plugin_instances::<AuthZResolverPluginSpecV1, _>(
            &ctx.client_hub(),
            ctx.gts_publication_manifest()?.documents(),
            &api,
        )?;
        info!("Studio AuthZ plugin registered");
        Ok(())
    }
}

/* ── Access config (mirrors the portal's access.ts) ── */

#[derive(Debug, Clone, Deserialize, Default)]
struct AccessConfig {
    #[serde(default)]
    model: String,
    #[serde(default)]
    roles: Vec<RoleDef>,
    #[serde(default)]
    grants: Vec<GrantDef>,
}
#[derive(Debug, Clone, Deserialize)]
struct RoleDef {
    key: String,
    #[serde(default)]
    privileges: Vec<String>,
}

impl AccessConfig {
    /// Does the person behind `subjects` hold the organization-wide owner grant?
    fn owns(&self, subjects: &[String]) -> bool {
        self.grants.iter().any(|g| {
            g.subject_type == "member"
                && subjects.contains(&g.subject_id)
                && g.role_key == crate::access_config::ROLE_OWNER
                && g.scope_type == "org"
        })
    }

    /// Does a role the caller's membership projects carry `privilege` here?
    /// See [`crate::access_config::projected_role_carries`].
    fn membership_carries(&self, role: &str, privilege: &str) -> bool {
        let defined = self
            .roles
            .iter()
            .find(|r| r.key == role)
            .map(|r| r.privileges.as_slice());
        crate::access_config::projected_role_carries(defined, role, privilege)
    }

    /// Does anybody own this organization?
    fn has_an_owner(&self) -> bool {
        self.grants.iter().any(|g| {
            g.subject_type == "member"
                && g.role_key == crate::access_config::ROLE_OWNER
                && g.scope_type == "org"
        })
    }

    /// Does `subject` hold `privilege` across the whole organization?
    ///
    /// Organization-scoped grants only: a project-scoped grant narrows which
    /// rows somebody may touch inside one project and confers no authority over
    /// the organization. The owner arm mirrors [`decide`] and the gear's
    /// `grants_privilege_to` — an owner's authority is definitional, never
    /// looked up (ADR-0019 §7).
    fn grants_org_privilege(&self, subjects: &[String], privilege: &str) -> bool {
        self.grants.iter().any(|g| {
            g.subject_type == "member"
                && subjects.contains(&g.subject_id)
                && g.scope_type == "org"
                && (g.role_key == crate::access_config::ROLE_OWNER
                    || self
                        .roles
                        .iter()
                        .find(|r| r.key == g.role_key)
                        .is_some_and(|r| crate::access_config::carries(&r.privileges, privilege)))
        })
    }
}
#[derive(Debug, Clone, Deserialize)]
struct GrantDef {
    #[serde(rename = "subjectType")]
    subject_type: String,
    #[serde(rename = "subjectId")]
    subject_id: String,
    #[serde(rename = "roleKey")]
    role_key: String,
    #[serde(rename = "scopeType")]
    scope_type: String,
    #[serde(rename = "scopeId", default)]
    scope_id: Option<String>,
}

/* ── Service ── */

/// How long a person's organization list is reused before it is read again.
///
/// This runs on every authorization decision, so reading memberships per
/// request would put an indexed `SELECT` in front of every call through the
/// gateway. Memberships change rarely and the window is short, so the cost of
/// the staleness is bounded and stated: a membership granted takes effect
/// within this long, and one revoked stops working within this long — which
/// still satisfies ADR-0011 §7's "without waiting for a new external login".
const MEMBERSHIP_TTL: Duration = Duration::from_secs(10);

/// A subject's organizations, with when and against which generation they were
/// read.
type MembershipCache = HashMap<Uuid, CachedMemberships>;

struct CachedMemberships {
    read_at: Instant,
    generation: u64,
    organizations: Arc<Vec<Uuid>>,
}

pub struct Service {
    am: Arc<dyn AccountManagementClient>,
    /// Held rather than resolved at construction: `studio-user` publishes the
    /// reader in its own `init`, and this plugin does not depend on that gear,
    /// so init order guarantees nothing. Looked up once, on first use.
    hub: Arc<ClientHub>,
    organizations: OnceLock<Option<Arc<dyn crate::user_profile::OrganizationReader>>>,
    cache: Mutex<MembershipCache>,
    /// Organization access configs the role path read, by organization.
    configs: Mutex<HashMap<Uuid, CachedConfig>>,
    /// Each tenant's parent, as account-management answered it. A tenant does
    /// not move, so an answer is kept; a failed read is not.
    parents: Mutex<HashMap<Uuid, Option<Uuid>>>,
    /// Whether a service rule's kit applies where a target tenant is, by
    /// (tenant, kit). Short-lived: an uninstall stops the service within it.
    kits: crate::ttl_cache::TtlCache<(Uuid, &'static str), Option<bool>>,
    /// The shared sandbox tenant, when this installation has one: the one
    /// home a person's token names that counts without a membership.
    sandbox: Option<Uuid>,
    batch: BatchConcurrency,
}

/// How long a kit's presence in a tenant is reused for a service rule.
const KIT_PRESENCE_TTL: Duration = Duration::from_secs(30);

/// The platform root: a membership of it is a platform administrator's, and
/// projects no role into an organization's access config.
const PLATFORM_ROOT: Uuid = Uuid::from_u128(1);

/// How many tenants up a target is followed looking for one the caller
/// reaches: a project sits under a workspace, an organization and the root.
const MAX_TENANT_DEPTH: usize = 8;

/// More parents than this and the map starts over.
const MAX_PARENTS_KEPT: usize = 10_000;

/// How long an organization's access config is reused by the role path.
///
/// The same bound memberships have, for the same reason: the role path runs on
/// every request to a mapped resource, and a config read is a call into
/// account-management. A write this PDP authorizes moves
/// [`ACCESS_CONFIG_GENERATION`], so a change made through Studio is seen at
/// once; this bounds one made around it.
const ACCESS_CONFIG_TTL: Duration = Duration::from_secs(10);

/// Moved by every access-config write this PDP allows (ADR-0019 §8).
///
/// Moved when the write is authorized, which is just before it commits: a read
/// in between can cache the old document, and [`ACCESS_CONFIG_TTL`] bounds
/// how long that lasts.
static ACCESS_CONFIG_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn access_config_generation() -> u64 {
    ACCESS_CONFIG_GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

struct CachedConfig {
    read_at: Instant,
    generation: u64,
    read: ConfigRead,
}

impl CachedConfig {
    /// Still the answer: young enough, and no allowed write since.
    fn is_fresh(&self, now: Instant, generation: u64) -> bool {
        self.generation == generation && now.duration_since(self.read_at) < ACCESS_CONFIG_TTL
    }
}

impl Service {
    #[must_use]
    pub fn new(am: Arc<dyn AccountManagementClient>, hub: Arc<ClientHub>) -> Self {
        Self {
            am,
            hub,
            organizations: OnceLock::new(),
            cache: Mutex::new(HashMap::new()),
            configs: Mutex::new(HashMap::new()),
            parents: Mutex::new(HashMap::new()),
            kits: crate::ttl_cache::TtlCache::new(KIT_PRESENCE_TTL, 1024),
            sandbox: None,
            batch: BatchConcurrency::default(),
        }
    }

    /// The shared sandbox tenant ([`StudioAuthZPluginConfig::sandbox_tenant_id`]).
    #[must_use]
    pub fn with_sandbox(mut self, sandbox: Option<Uuid>) -> Self {
        self.sandbox = sandbox;
        self
    }

    /// The tenants the clamp admits for this request. A request that names a
    /// target tenant other than the caller's home (`?tenant=` on
    /// graph-storage) is about that tenant alone; [`Self::evaluate`] has
    /// already checked the caller reaches it.
    async fn clamp_tenants(&self, request: &EvaluationRequest, tid: Uuid) -> Vec<Uuid> {
        if foreign_target(request).is_some() {
            return vec![tid];
        }
        self.reachable_tenants(request, tid).await
    }

    /// Does the caller reach `target`: is it, or one of the tenants above it,
    /// an organization they are a member of, or a home that counts on its own
    /// ([`home_in_reach`])?
    ///
    /// This is the platform's own visibility rule, the one account-management
    /// answers `get_tenant` by (a tenant sees its subtree). Before it, the
    /// target a request named was taken as the caller's tenant, so any token
    /// reached any tenant's graph by naming it.
    async fn reaches_target(&self, request: &EvaluationRequest, target: Uuid) -> bool {
        let Some(home) = home_tenant(request) else {
            return false;
        };
        let mut reach: Vec<Uuid> = self.memberships(request).await.to_vec();
        // A person's home adds nothing here: one a membership vouches for lies
        // under that membership already, and one none does is not theirs. A
        // service's counts, and the shared sandbox, which has nothing under
        // it. Never a root (no parent, or unreadable): every service account's
        // token names the platform root, whose subtree is every tenant. A
        // platform administrator reaches through their membership of the
        // root instead; a service through a rule (`rules`), or not at all.
        if !reach.contains(&home)
            && home_in_reach(
                home,
                request.subject.subject_type.as_deref(),
                false,
                self.sandbox,
            )
            && self.parent_of(request, home).await.is_some()
        {
            reach.push(home);
        }
        target_reached(target, &reach, |t| self.parent_of(request, t)).await
    }

    /// `tenant`'s parent; `None` for the root, or when it cannot be read.
    ///
    /// Read as a service scoped to that tenant: the read is about the tree,
    /// not about what the caller may see, and the caller is not yet known to
    /// reach it.
    async fn parent_of(&self, request: &EvaluationRequest, tenant: Uuid) -> Option<Uuid> {
        if let Ok(parents) = self.parents.lock()
            && let Some(parent) = parents.get(&tenant)
        {
            return *parent;
        }
        let ctx = SecurityContext::builder()
            .subject_id(request.subject.id)
            .subject_type("service")
            .subject_tenant_id(tenant)
            .token_scopes(vec!["*".to_owned()])
            .build()
            .ok()?;
        match self.am.get_tenant(&ctx, tenant).await {
            Ok(info) => {
                let parent = info.parent_id.map(|p| p.0);
                if let Ok(mut parents) = self.parents.lock() {
                    if parents.len() >= MAX_PARENTS_KEPT {
                        parents.clear();
                    }
                    parents.insert(tenant, parent);
                }
                parent
            }
            Err(error) => {
                warn!(%tenant, %error, "studio-authz: cannot read a tenant's parent");
                None
            }
        }
    }

    /// A service rule's answer: the target alone, where the rule's kit
    /// applies; nothing anywhere else.
    async fn decide_service_rule(
        &self,
        request: &EvaluationRequest,
        rule: &'static rules::ServiceRule,
    ) -> EvaluationResponse {
        let target = foreign_target(request);
        let rules::RuleDecision::IfKit { target } = rules::decide(rule, request, target) else {
            info!(
                gear = rule.gear,
                resource_type = %request.resource.resource_type,
                action = %request.action.name,
                "studio-authz: refused a service outside its rule (resource, or no target tenant)"
            );
            return deny();
        };
        if self.kit_applies(target, rule.kit).await {
            tenant_clamp(request, &[target])
        } else {
            info!(
                gear = rule.gear,
                %target,
                kit = rule.kit,
                "studio-authz: refused a service where its kit does not apply"
            );
            deny()
        }
    }

    /// Whether `kit` applies where `tenant` is, as studio-kits reads it.
    /// Unreadable is a refusal, retried by the next request.
    async fn kit_applies(&self, tenant: Uuid, kit: &'static str) -> bool {
        let hub = Arc::clone(&self.hub);
        self.kits
            .get_or_compute(
                (tenant, kit),
                0,
                || async move {
                    let presence = hub.get::<dyn crate::kit_registry::port::KitPresence>().ok()?;
                    let ctx = SecurityContext::builder()
                        .subject_id(Uuid::nil())
                        .subject_type("service")
                        .subject_tenant_id(tenant)
                        .token_scopes(vec!["*".to_owned()])
                        .build()
                        .ok()?;
                    match presence.applies(&ctx, tenant, kit).await {
                        Ok(applies) => Some(applies),
                        Err(error) => {
                            warn!(%tenant, kit, %error, "studio-authz: cannot read a kit's presence");
                            None
                        }
                    }
                },
                Option::is_some,
            )
            .await
            .unwrap_or(false)
    }

    /// The reader, looked up once.
    ///
    /// `None` when `studio-user` is not in this assembly or has no database. A
    /// person then reaches no organization: nothing can say which home is
    /// theirs. That is the safe direction: it reaches less, never more.
    fn organization_reader(&self) -> Option<&Arc<dyn crate::user_profile::OrganizationReader>> {
        self.organizations
            .get_or_init(|| {
                let reader = self
                    .hub
                    .get_scoped::<dyn crate::user_profile::OrganizationReader>(
                        &ClientScope::gts_id(crate::user_profile::IDENTITY_INSTANCE_ID),
                    )
                    .ok();
                if reader.is_none() {
                    warn!(
                        "studio-authz: studio-user is not available — no membership can vouch \
                         for a home, so a person reaches no organization"
                    );
                }
                reader
            })
            .as_ref()
    }

    /// Every tenant this request may reach.
    ///
    /// The organizations the caller is an active member of, and the tenant the
    /// request arrived with when it counts ([`Self::home_counts`]): a service's
    /// and the artifact sync's always, the shared sandbox, and a person's home
    /// while a membership vouches for it. Service accounts have a tenant and
    /// no memberships, so theirs is the one their token names.
    ///
    /// The platform root's subtree is every organization: as the home of
    /// anyone but a service it counts only through a membership of the root,
    /// which a platform administrator holds.
    async fn reachable_tenants(&self, request: &EvaluationRequest, tid: Uuid) -> Vec<Uuid> {
        let memberships = self.memberships(request).await;
        let mut tids = Vec::new();
        if self.home_counts(request, tid, &memberships).await {
            tids.push(tid);
        }
        extend_unique(&mut tids, &memberships);
        tids
    }

    /// Does the tenant the request arrived with join what the caller reaches?
    ///
    /// For a service and the artifact sync, and for the shared sandbox, on its
    /// own word ([`home_in_reach`]). For anyone else it is the identity
    /// provider's `tenant_id` claim, which a membership has to vouch for
    /// ([`home_vouched`]): it, or an organization above it, is one the caller
    /// is an active member of. A home a person left, was removed from or is
    /// suspended in reaches nothing from the next request on.
    async fn home_counts(
        &self,
        request: &EvaluationRequest,
        tid: Uuid,
        memberships: &[Uuid],
    ) -> bool {
        // A reserved service's token arrives untyped through the gateway
        // (see `could_be_its_service`); only then is it worth asking who the
        // services are.
        let is_reserved_service = tid == PLATFORM_ROOT
            && !memberships.contains(&tid)
            && request.subject.subject_type.is_none()
            && self.is_a_reserved_service(request.subject.id).await;
        if home_in_reach(
            tid,
            request.subject.subject_type.as_deref(),
            is_reserved_service,
            self.sandbox,
        ) {
            return true;
        }
        home_vouched(tid, memberships, |t| self.parent_of(request, t)).await
    }

    /// The organizations the caller is an active member of; none when
    /// `studio-user` is not here or the read fails.
    async fn memberships(&self, request: &EvaluationRequest) -> Arc<Vec<Uuid>> {
        let Some(reader) = self.organization_reader() else {
            return Arc::default();
        };
        let subject = request.subject.id;
        let generation = reader.membership_generation();
        if let Some(cached) = self.cached(subject, generation) {
            return cached;
        }
        match reader.organizations_of(&subject.to_string()).await {
            Ok(orgs) => {
                let orgs = Arc::new(orgs);
                if let Ok(mut cache) = self.cache.lock() {
                    cache.insert(
                        subject,
                        CachedMemberships {
                            read_at: Instant::now(),
                            generation,
                            organizations: orgs.clone(),
                        },
                    );
                }
                orgs
            }
            Err(error) => {
                // Not cached, so the next request asks again. Until it reads,
                // the caller reaches what needs no membership (a service's
                // tenant, the shared sandbox) and nothing a membership would
                // have to vouch for: an unreadable membership is not one.
                warn!(%subject, "studio-authz: cannot read memberships: {error:#}");
                Arc::default()
            }
        }
    }

    /// A cached answer is good while it is young *and* nothing has changed
    /// membership since it was taken. The generation is what makes a write
    /// visible immediately; the age is only a backstop.
    fn cached(&self, subject: Uuid, generation: u64) -> Option<Arc<Vec<Uuid>>> {
        let mut cache = self.cache.lock().ok()?;
        match cache.get(&subject) {
            Some(entry)
                if entry.generation == generation && entry.read_at.elapsed() < MEMBERSHIP_TTL =>
            {
                Some(entry.organizations.clone())
            }
            Some(_) => {
                cache.remove(&subject);
                None
            }
            None => None,
        }
    }

    fn tenant_of(request: &EvaluationRequest) -> Option<Uuid> {
        request
            .context
            .tenant_context
            .as_ref()
            .and_then(|t| t.root_id)
            .or_else(|| {
                request
                    .subject
                    .properties
                    .get("tenant_id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
            })
    }

    /// SecurityContext for the metadata read. Forwards the caller's identity +
    /// bearer token; the read is authorized by this same plugin's tenant clamp
    /// (see the recursion guard), so a caller-scoped context is sufficient.
    fn read_ctx(request: &EvaluationRequest, tid: Uuid) -> SecurityContext {
        let mut b = SecurityContext::builder()
            .subject_id(request.subject.id)
            .subject_tenant_id(tid)
            .token_scopes(request.context.token_scopes.clone());
        if let Some(tok) = request.context.bearer_token.as_ref() {
            b = b.bearer_token(tok.clone());
        }
        b.build().unwrap_or_else(|_| SecurityContext::anonymous())
    }

    /// The role the caller's active membership of the organization `tenant`
    /// lies in projects into its access config, if any
    /// ([`crate::access_config::projected_role`]). Read at every decision,
    /// never kept: a demotion or a membership that ends takes the role away
    /// on the next request. A membership of the platform root projects
    /// nothing into an organization's document — a platform administrator's
    /// reach is their own arm, not an organization's role.
    async fn membership_role_in(
        &self,
        request: &EvaluationRequest,
        tenant: Uuid,
    ) -> Option<String> {
        let reader = self.organization_reader()?;
        let subject = request.subject.id.to_string();
        let memberships = match reader.memberships_of_subject(&subject).await {
            Ok(m) => m,
            Err(error) => {
                // Not a denial of what explicit grants allow: the projection
                // only adds, so an unreadable membership adds nothing.
                warn!(%subject, "studio-authz: cannot read memberships for the role projection: {error:#}");
                return None;
            }
        };
        projected_membership_role(&memberships, tenant, |t| self.parent_of(request, t))
            .await
            .map(str::to_owned)
    }

    /// Every key a grant may name the caller's person by — the person id and
    /// every sign-in subject of theirs, the caller's own among them
    /// (`OrganizationReader::grant_keys_of`, ADR-0040 §5).
    ///
    /// Resolved once per decision and matched as a set, so a grant naming the
    /// person, or one naming any of their logins, is theirs whichever way they
    /// signed in today. Without
    /// `studio-user`, or when the lookup fails, the caller is their own set —
    /// which is exactly the behaviour that existed before this, so a database
    /// hiccup narrows nothing it did not already narrow.
    async fn subjects_of_caller(&self, subject: &str) -> Vec<String> {
        let own = vec![subject.to_owned()];
        let Some(reader) = self.organization_reader() else {
            return own;
        };
        match reader.grant_keys_of(subject).await {
            Ok(subjects) if !subjects.is_empty() => subjects,
            Ok(_) => own,
            Err(error) => {
                warn!(%subject, %error, "could not resolve the caller's other sign-in methods");
                own
            }
        }
    }

    /// Who may change the document that decides who owns this organization.
    ///
    /// An owner may. A platform administrator may, because appointing an
    /// organization's first owner is a platform act (ADR-0011 §4) and repairing
    /// one that has wedged itself has to be possible from somewhere. Under the
    /// roles model, `access.manage` may. Nobody else — and in particular not
    /// "anyone who is in this tenant", which is what the clamp would have said.
    ///
    /// Two openings, both narrow and both necessary:
    ///
    /// * **No document yet.** An organization is being created and has no owner
    ///   to ask about; `set_owner_grant` is the writer, and it is the call that
    ///   makes the creator the owner.
    /// * **A document nobody owns.** Ownership cannot be the gate when there is
    ///   no owner, and refusing here would leave an organization nothing could
    ///   ever repair. The last-owner rule is what keeps this state from
    ///   arising in the first place.
    ///
    /// An unreadable document refuses: we cannot tell who owns it, and this is
    /// the write that would decide.
    async fn decide_access_config_write(
        &self,
        request: &EvaluationRequest,
        tid: Uuid,
        organization: Uuid,
    ) -> EvaluationResponse {
        let subject = request.subject.id.to_string();

        if let Some(reader) = self.organization_reader()
            && reader.is_platform_admin(&subject).await.unwrap_or(false)
        {
            let tids = self.clamp_tenants(request, tid).await;
            return tenant_clamp(request, &tids);
        }

        let subjects = self.subjects_of_caller(&subject).await;
        let sec = Service::read_ctx(request, organization);
        let allowed = match self.read_access_config(&sec, organization).await {
            ConfigRead::Absent => true,
            ConfigRead::Unreadable => false,
            ConfigRead::Found(cfg) if !cfg.has_an_owner() => true,
            ConfigRead::Found(cfg) => {
                let membership = self.membership_role_in(request, organization).await;
                let eligible = cfg.owns(&subjects)
                    || (cfg.model == "roles"
                        && (cfg.grants_org_privilege(&subjects, "access.manage")
                            || membership
                                .as_deref()
                                .is_some_and(|r| cfg.membership_carries(r, "access.manage"))));
                if !eligible {
                    false
                } else if let Some(reader) = self.organization_reader() {
                    reader
                        .organizations_of(&subject)
                        .await
                        .is_ok_and(|orgs| orgs.contains(&organization))
                } else {
                    false
                }
            }
        };

        if allowed {
            ACCESS_CONFIG_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            let tids = self.clamp_tenants(request, tid).await;
            tenant_clamp(request, &tids)
        } else {
            warn!(
                organization = %organization,
                %subject,
                "refused a write to the organization's access config: not an owner"
            );
            deny()
        }
    }

    /// Whether `subject` is the service some linked family of resources is
    /// reserved to ([`ServiceOnlyResources`]).
    ///
    /// Looked up per request rather than held: a kit's gear publishes its
    /// service in its REST phase, after this gear has initialized.
    async fn is_a_reserved_service(&self, subject: Uuid) -> bool {
        for family in rules::service_only() {
            if (family.subject)(&self.hub).await == Some(subject) {
                return true;
            }
        }
        false
    }

    /// [`Self::read_access_config`] through the cache. An unreadable answer is
    /// never kept: it means "ask again", and keeping it would deny for the
    /// whole window after account-management recovered.
    async fn access_config_cached(&self, sec: &SecurityContext, tid: Uuid) -> ConfigRead {
        let generation = access_config_generation();
        if let Ok(configs) = self.configs.lock()
            && let Some(hit) = configs.get(&tid)
            && hit.is_fresh(Instant::now(), generation)
        {
            return hit.read.clone();
        }
        let read = self.read_access_config(sec, tid).await;
        if !matches!(read, ConfigRead::Unreadable)
            && let Ok(mut configs) = self.configs.lock()
        {
            configs.insert(
                tid,
                CachedConfig {
                    read_at: Instant::now(),
                    generation,
                    read: read.clone(),
                },
            );
        }
        read
    }

    async fn read_access_config(&self, sec: &SecurityContext, tid: Uuid) -> ConfigRead {
        match self
            .am
            .resolve_metadata(sec, tid, GtsTypeId::new(ACCESS_METADATA_TYPE))
            .await
        {
            Ok(Some(e)) => match serde_json::from_value::<AccessConfig>(e.value) {
                Ok(cfg) => ConfigRead::Found(cfg),
                // A document we cannot parse is not a document that says
                // "tenant". We do not know what it says.
                Err(error) => {
                    warn!(tenant = %tid, %error, "organization access config did not parse");
                    ConfigRead::Unreadable
                }
            },
            Ok(None) => ConfigRead::Absent,
            Err(error) => {
                warn!(tenant = %tid, %error, "organization access config could not be read");
                ConfigRead::Unreadable
            }
        }
    }
}

/// What a read of an organization's access config found.
///
/// "This organization has no access config" and "we could not find out what its
/// access config says" are different answers, and collapsing them into one is
/// the way this change goes wrong quietly (ADR-0019 §4).
///
/// The first is a choice: an organization that never opted into roles gets
/// tenant behaviour, which is correct and is what every organization has today.
/// The second is an outage — and answering it with tenant behaviour hands
/// `access.manage` to anybody who merely reaches the organization, for as long
/// as account-management is unwell.
#[derive(Clone)]
enum ConfigRead {
    /// The document exists and parsed.
    Found(AccessConfig),
    /// There is no document: this organization never opted into roles.
    Absent,
    /// The read failed, or the document did not parse.
    Unreadable,
}

/// What the role path decides, before the answer is shaped into constraints.
#[derive(Debug, PartialEq, Eq)]
enum RoleDecision {
    /// Keep the legacy membership-based reach outside the roles model.
    Clamp,
    /// An organization-wide grant covers only the subtree under evaluation.
    Tenant,
    /// Refuse.
    Deny,
    /// Narrow the clamp to these project scopes.
    Narrow(Vec<Uuid>),
}

/// Decide the role path from a config read and the subject's identity.
///
/// Pure on purpose. The role path used to live inline in `evaluate`, where
/// testing it meant standing up an account-management double — so it had no
/// tests at all, while the helpers around it had many. Everything here is a
/// decision; the caller does the I/O and builds the response.
#[cfg(test)]
fn decide(
    subjects: &[String],
    read: &ConfigRead,
    subject_teams: &[String],
    privilege: &str,
) -> RoleDecision {
    decide_as(subjects, read, subject_teams, privilege, None)
}

/// [`decide`], with the role the caller's active membership of the
/// organization projects (`crate::access_config::projected_role`): an
/// `admin` member holds the `admin` role organization-wide without a stored
/// grant, and loses it the moment the membership changes.
fn decide_as(
    subjects: &[String],
    read: &ConfigRead,
    subject_teams: &[String],
    privilege: &str,
    membership: Option<&str>,
) -> RoleDecision {
    let cfg = match read {
        // We do not know what this organization decided, so we do not act on a
        // guess: allowing would hand the privilege to anybody who reaches the
        // organization for as long as the read keeps failing (ADR-0019 §4).
        ConfigRead::Unreadable => return RoleDecision::Deny,
        // No document: never opted into roles, so tenant behaviour.
        ConfigRead::Absent => return RoleDecision::Clamp,
        ConfigRead::Found(cfg) => cfg,
    };
    if cfg.model != "roles" {
        return RoleDecision::Clamp;
    }
    if membership.is_some_and(|role| cfg.membership_carries(role, privilege)) {
        return RoleDecision::Tenant;
    }

    // Walk the subject's grants that carry this privilege. An org-scoped grant
    // means "the whole tenant" (== the tenant clamp); project-scoped grants
    // collect the specific scope ids to narrow to.
    let mut project_scopes: Vec<Uuid> = Vec::new();
    for g in &cfg.grants {
        let subject_matches = match g.subject_type.as_str() {
            "member" => subjects.contains(&g.subject_id),
            "team" => subject_teams.iter().any(|t| t == &g.subject_id),
            _ => false,
        };
        if !subject_matches {
            continue;
        }
        // An owner's authority is definitional, not looked up (ADR-0019 §7).
        // Resolving it through the document would mean a document whose `roles`
        // array does not define `owner` — which is every document written
        // before the ladder was seeded — strips its owner of every privilege,
        // `access.manage` included, leaving nobody able to repair it. The
        // ladder is for editing; it never decides whether an owner is an owner.
        let role_has = if g.role_key == crate::access_config::ROLE_OWNER {
            g.subject_type == "member" && g.scope_type == "org"
        } else {
            cfg.roles
                .iter()
                .find(|r| r.key == g.role_key)
                .is_some_and(|r| crate::access_config::carries(&r.privileges, privilege))
        };
        if !role_has {
            continue;
        }
        match g.scope_type.as_str() {
            "org" => return RoleDecision::Tenant,
            "project" => {
                if let Some(pid) = g
                    .scope_id
                    .as_deref()
                    .and_then(|id| Uuid::parse_str(id.trim()).ok())
                {
                    project_scopes.push(pid);
                }
            }
            _ => {}
        }
    }

    // No grant at all → deny. Roles NARROW: tenant membership by itself does
    // not confer access to a mapped resource.
    if project_scopes.is_empty() {
        RoleDecision::Deny
    } else {
        RoleDecision::Narrow(project_scopes)
    }
}

/// The account-management type families whose authorization must never depend
/// on reading the access config, because that read is one of them.
///
/// All three, not just the metadata one: the previous spelling of this guard
/// matched `am.tenant` as a substring, which caught tenants, tenant metadata
/// and tenant types alike, and the breadth is deliberate — an AM resource is
/// never a Studio Work resource, so clamping it costs nothing.
const RECURSION_GUARDED_FAMILIES: [&str; 3] = [
    "gts.cf.core.am.tenant.v1",
    "gts.cf.core.am.tenant_metadata.v1",
    "gts.cf.core.am.tenant_type.v1",
];

/// Account-management's PEP attribute carrying the chained metadata schema id.
///
/// The resource type on the wire is AM's BASE metadata type
/// (`gts.cf.core.am.tenant_metadata.v1~`) for every document it stores; which
/// document this is travels as a resource property. Matching on the resource
/// type alone would catch every tenant metadata document in the assembly.
const AM_TYPE_ID_PROPERTY: &str = "type_id";

/// The account-management metadata actions that change a document.
///
/// AM's vocabulary is `read | list | write | delete`; `write` covers PUT and
/// PATCH alike, which AM leaves to the PDP to tell apart if it ever needs to.
fn is_mutating_metadata_action(action: &str) -> bool {
    matches!(action, "write" | "delete")
}

/// Is this request an attempt to CHANGE an organization's Studio access config?
///
/// That document names the organization's owners, and it is written through
/// account-management's generic metadata route — which the recursion guard
/// below answers with the tenant clamp, i.e. with "are you in this tenant at
/// all". Every member is. So every member could write themselves an owner
/// grant and then administer, and delete, the organization.
///
/// The guard has to stay for READS: deciding who may read this document means
/// reading it, and that is the recursion it exists to stop. Writes have no such
/// problem — the decision reads the document, and the read is still clamped —
/// so they are the half that can be defended.
fn is_access_config_write(request: &EvaluationRequest) -> bool {
    is_mutating_metadata_action(&request.action.name)
        && family_of(request.resource.resource_type.as_str()) == family_of(ACCESS_METADATA_TYPE)
        && request
            .resource
            .properties
            .get(AM_TYPE_ID_PROPERTY)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|type_id| type_id == ACCESS_METADATA_TYPE)
}

// Metadata documents only their gear writes: it checks who may change them,
// then writes as the service. The generic metadata route answers a write
// with the tenant clamp -- "you are a member" -- so without this a member
// could unprotect a production environment, or forge a deployment record,
// by writing the document directly (ADR-0043).
//
// The core's own documents are listed here; a kit's gear registers its own
// in its module (`GearHeldMetadata`, ADR-0079 §4), and
// `rules::is_gear_held` reads every registration.
inventory::submit! {
    GearHeldMetadata {
        gear: "studio-core",
        type_ids: &[
            crate::organizations::LOGO_METADATA_TYPE,
            // Whether an organization is a vendor: a platform administrator's
            // (ADR-0073 Amendment 4).
            crate::organizations::VENDOR_METADATA_TYPE,
            // Who contributes to the platform's gear repositories: a
            // platform administrator's (ADR-0079 Amendment 4).
            crate::organizations::PLATFORM_CONTRIBUTORS_METADATA_TYPE,
            // An organization's CI: its administrator's, checked against
            // the kits that apply (ADR-0090).
            crate::organizations::CI_METADATA_TYPE,
            // Whether a project is archived: its organization's
            // administrator's, as deleting it is.
            crate::organizations::ARCHIVE_METADATA_TYPE,
            // Base kits (on the root) and an organization's kits (ADR-0069 §4).
            crate::kit_registry::KITS_INSTALLED_METADATA_TYPE,
        ],
    }
}

/// Is this a caller's own write to a document only its gear writes?
fn is_gear_held_write(request: &EvaluationRequest) -> bool {
    is_mutating_metadata_action(&request.action.name)
        && family_of(request.resource.resource_type.as_str()) == family_of(ACCESS_METADATA_TYPE)
        && request
            .resource
            .properties
            .get(AM_TYPE_ID_PROPERTY)
            .and_then(serde_json::Value::as_str)
            .is_some_and(rules::is_gear_held)
}

/// The tenant that OWNS the resource under decision, as the PEP declared it.
///
/// Deliberately not [`Service::tenant_of`], which answers with the tenant the
/// caller's TOKEN names. On this request the two differ — the token names the
/// person's home tenant and the resource is the organization being written —
/// and taking the token's answer reads the platform root's access config,
/// finds none, and allows the write. That was the first version of this
/// barrier, and the stand caught it.
fn resource_owner_tenant(request: &EvaluationRequest) -> Option<Uuid> {
    request
        .resource
        .properties
        .get(pep_properties::OWNER_TENANT_ID)
        .and_then(serde_json::Value::as_str)
        .and_then(|id| Uuid::parse_str(id).ok())
}

/* ── Resources one service alone reaches ── */

/// The subject type the identity provider's client-credentials exchange gives
/// a service (`s2s_oauth.default_subject_type` in every profile).
const SERVICE_SUBJECT_TYPE: &str = "gts.cf.core.security.subject_service.v1~";

/// A family of resources one service alone reaches, as a [`Plan`] carries
/// it: the registration itself, compared by identity.
#[derive(Clone, Copy)]
struct Reserved(&'static ServiceOnlyResources);

impl PartialEq for Reserved {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for Reserved {}

impl std::fmt::Debug for Reserved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Reserved").field(&self.0.prefix).finish()
    }
}

/// Could this caller be `family`'s service at all, before asking who the
/// service is?
///
/// A service subject, or one with no type: a service's token reaches the
/// gear through the gateway, whose JWT mapping reads no subject-type claim,
/// so the type the exchange gave it is not there any more. A subject typed as
/// a user, or as anything else, is not the service whoever it is. And only
/// for an action the family lists.
fn could_be_its_service(request: &EvaluationRequest, family: &ServiceOnlyResources) -> bool {
    matches!(
        request.subject.subject_type.as_deref(),
        None | Some(SERVICE_SUBJECT_TYPE)
    ) && family.actions.contains(&request.action.name.as_str())
}

/// What the PDP answers for a resource one service alone reaches.
#[derive(Debug, PartialEq, Eq)]
enum ServiceOnlyDecision {
    /// The service: the tenant clamp, which stays the outer bound.
    Clamp,
    /// Everybody else.
    Deny,
}

/// What such a family holds is no one person's to read or to refresh: only
/// its service reaches it. A person is refused whatever their roles or token
/// scopes.
///
/// `service` is the subject the family's service resolves to; `None` when
/// there is none or it cannot be resolved, and then nobody is the service.
fn decide_service_only(
    request: &EvaluationRequest,
    family: &ServiceOnlyResources,
    service: Option<Uuid>,
) -> ServiceOnlyDecision {
    if could_be_its_service(request, family) && service == Some(request.subject.id) {
        ServiceOnlyDecision::Clamp
    } else {
        ServiceOnlyDecision::Deny
    }
}

/// The family a GTS type id belongs to: everything before the first `~`.
///
/// A GTS id is a `~`-terminated chain in which the first segment names the base
/// type and each later one narrows it, so
/// `gts.cf.core.am.tenant_metadata.v1~cf.studio.access.config.v1~` *is* a
/// tenant-metadata type and comparing families is how you say so.
fn family_of(type_id: &str) -> &str {
    type_id.split_once('~').map_or(type_id, |(base, _)| base)
}

/// Is this the read that would recurse?
///
/// It compares the family rather than looking for a substring. The two are the
/// same for every id in use today and diverge on the ones that matter: a
/// substring search exempts anything whose id merely *contains* the words —
/// another vendor's `gts.acme.am.tenant.v1~`, or a Studio type that grows a
/// `tenant_metadata` segment of its own — from a role gate it was never meant
/// to escape. Nothing is role-gated yet, so that is latent rather than live,
/// which is exactly the kind of thing to fix while it still costs nothing.
fn is_recursion_guarded(type_id: &str) -> bool {
    RECURSION_GUARDED_FAMILIES.contains(&family_of(type_id))
}

/// What a request can be answered with before anything is read.
///
/// Reading the org access config is a call into account-management, and the
/// only thing that consumes it is the role path. Deciding the shape of the
/// answer first means a request that cannot reach that path never pays for it
/// — which is every request until [`privilege_for`] maps a resource type.
///
/// It is a type rather than an early return so the property is structural: a
/// future edit that wants the config a little sooner has to move it into a
/// branch that says it needs one.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// Nothing identifies the caller's tenant, so nothing can be allowed.
    Deny,
    /// Answerable from the request alone: scope the caller to their tenant.
    Clamp(Uuid),
    /// A resource this deployment role-gates. Only this needs the config.
    Roles { tid: Uuid, privilege: &'static str },
    /// A write to the document that decides who owns an organization.
    /// Answered by ownership of `organization` rather than by the clamp — see
    /// [`is_access_config_write`].
    AccessConfigWrite { tid: Uuid, organization: Uuid },
    /// A resource one service alone reaches, never a person
    /// ([`ServiceOnlyResources`]). See [`decide_service_only`].
    ServiceOnly { tid: Uuid, family: Reserved },
}

impl Plan {
    fn for_request(request: &EvaluationRequest) -> Self {
        let Some(tid) = Service::tenant_of(request) else {
            return Self::Deny;
        };
        if tid == Uuid::default() {
            return Self::Deny;
        }

        // Before the service backstop, and deliberately: the portal's and the
        // desktop's tokens are first-party, so a person signed in there carries
        // `*` too, and the backstop would hand them a family of resources a
        // kit reserved to its service.
        if let Some(family) = rules::service_only_for(&request.resource.resource_type) {
            return Self::ServiceOnly {
                tid,
                family: Reserved(family),
            };
        }

        let unrestricted = request.context.token_scopes.iter().any(|s| s == "*");
        let service_subject = matches!(
            request.subject.subject_type.as_deref(),
            Some("service" | SERVICE_SUBJECT_TYPE)
        );
        // The portal can also have "*" scopes. Protected metadata needs an
        // explicitly typed service principal to take the service path.
        if unrestricted && service_subject {
            return Self::Clamp(tid);
        }

        // After the service backstop, so the gear's own write goes through;
        // before the guard, which would answer it with the clamp.
        if is_gear_held_write(request) {
            return Self::Deny;
        }

        // Before the guard, and deliberately: the one metadata document whose
        // writes the clamp must not answer, because the clamp's answer is
        // "you are a member", and that is how a member appoints themselves
        // owner.
        if is_access_config_write(request) {
            // WHICH organization's ownership decides is the tenant that OWNS
            // the document, not the tenant the caller's token names. Those
            // differ on exactly the request that matters: the token names the
            // person's home tenant, so asking it reads the ROOT's access
            // config, finds none, and allows the write. Without a resource
            // tenant there is no ownership to check, and refusing is the only
            // safe answer.
            let Some(organization) = resource_owner_tenant(request) else {
                return Self::Deny;
            };
            return Self::AccessConfigWrite { tid, organization };
        }

        // RECURSION GUARD: authorizing a read of AM tenant-metadata must not
        // read the config to decide (that read is itself PEP-gated → would
        // recurse).
        let rt = request.resource.resource_type.as_str();
        if is_recursion_guarded(rt) {
            return Self::Clamp(tid);
        }

        // Only Studio resources we map are role-gated; everything else keeps
        // tenant scoping, so the platform is never denied.
        match privilege_for(rt, &request.action.name) {
            Some(privilege) => Self::Roles { tid, privilege },
            None => Self::Clamp(tid),
        }
    }
}

#[async_trait]
impl AuthZResolverPluginClient for Service {
    async fn evaluate(
        &self,
        request: EvaluationRequest,
    ) -> Result<EvaluationResponse, AuthZResolverError> {
        // A service a gear vouches for answers by its rule and nothing else:
        // its token's tenant is the root, whose subtree is everything.
        if let Some(rule) = rules::rule_for(&request) {
            return Ok(self.decide_service_rule(&request, rule).await);
        }
        // A target tenant the caller named is theirs only if they reach it.
        if let Some(target) = foreign_target(&request)
            && !self.reaches_target(&request, target).await
        {
            info!(
                subject = %request.subject.id,
                %target,
                resource_type = %request.resource.resource_type,
                "studio-authz: refused a request about a tenant the caller does not reach"
            );
            return Ok(deny());
        }
        let (tid, privilege) = match Plan::for_request(&request) {
            Plan::Deny => return Ok(deny()),
            Plan::Clamp(tid) => {
                let tids = self.clamp_tenants(&request, tid).await;
                return Ok(tenant_clamp(&request, &tids));
            }
            Plan::AccessConfigWrite { tid, organization } => {
                return Ok(self
                    .decide_access_config_write(&request, tid, organization)
                    .await);
            }
            Plan::ServiceOnly {
                tid,
                family: Reserved(family),
            } => {
                // Resolving the service's identity may cost an exchange with
                // the identity provider, so only a caller who could be it asks.
                let service = if could_be_its_service(&request, family) {
                    (family.subject)(&self.hub).await
                } else {
                    None
                };
                return Ok(match decide_service_only(&request, family, service) {
                    ServiceOnlyDecision::Clamp => {
                        let tids = self.clamp_tenants(&request, tid).await;
                        tenant_clamp(&request, &tids)
                    }
                    ServiceOnlyDecision::Deny => {
                        warn!(
                            subject = %request.subject.id,
                            resource_type = %request.resource.resource_type,
                            action = %request.action.name,
                            kit = family.kit,
                            "refused a request for {}: only its service reaches it",
                            family.what
                        );
                        deny()
                    }
                });
            }
            Plan::Roles { tid, privilege } => {
                // The role path answers from the access config of the
                // organization the home names. A home the caller does not
                // reach names none of theirs: answered as for a home that is
                // the root, by the organizations they are a member of.
                if foreign_target(&request).is_none() {
                    let memberships = self.memberships(&request).await;
                    if !self.home_counts(&request, tid, &memberships).await {
                        return Ok(tenant_clamp(&request, &memberships));
                    }
                }
                (tid, privilege)
            }
        };

        // Read the org access config and decide from it. The decision itself is
        // a pure function so it can be tested without an account-management
        // double — the reason the role path had no tests of its own.
        let sec = Service::read_ctx(&request, tid);
        let read = self.access_config_cached(&sec, tid).await;
        let subject_id = request.subject.id.to_string();
        let subjects = self.subjects_of_caller(&subject_id).await;
        // TODO(step 4): resolve the subject's Teams (RG groups) for team grants.
        let subject_teams: Vec<String> = Vec::new();

        let membership = self.membership_role_in(&request, tid).await;
        let project_scopes = match decide_as(
            &subjects,
            &read,
            &subject_teams,
            privilege,
            membership.as_deref(),
        ) {
            RoleDecision::Clamp => {
                let tids = self.clamp_tenants(&request, tid).await;
                return Ok(tenant_clamp(&request, &tids));
            }
            RoleDecision::Tenant => return Ok(tenant_clamp(&request, &[tid])),
            RoleDecision::Deny => return Ok(deny()),
            RoleDecision::Narrow(scopes) => scopes,
        };

        // Project-scoped grants: start from the tenant clamp (the invariant
        // outer boundary) and AND the granted scope ids into every branch of it.
        // Because the clamp already bounds owner-tenant to `tid` + its subtree,
        // intersecting with the scope ids can only keep those that live inside
        // the tenant — a scope id outside the subtree drops out at evaluation,
        // so a grant can never reach across tenants.
        // The grant's own tenant, not the caller's whole reach: this branch
        // narrows to the scopes one grant names, and starting from a wider set
        // would let a project-scoped grant pull in an organization the grant
        // says nothing about.
        let mut constraints = tenant_constraints(&request, &[tid]);
        // A grant narrows by owner tenant; a PEP that cannot filter on it
        // cannot be narrowed, and an unfiltered allow would widen the grant.
        if !request
            .context
            .supported_properties
            .iter()
            .any(|p| p == pep_properties::OWNER_TENANT_ID)
        {
            return Ok(deny());
        }
        for c in &mut constraints {
            c.predicates.push(Predicate::In(InPredicate::new(
                pep_properties::OWNER_TENANT_ID,
                project_scopes.clone(),
            )));
        }
        Ok(EvaluationResponse {
            decision: true,
            context: EvaluationResponseContext {
                constraints,
                ..Default::default()
            },
        })
    }

    async fn evaluate_batch(
        &self,
        batch: &EvaluationBatchRequest,
    ) -> Result<Vec<EvaluationResponse>, AuthZResolverError> {
        evaluate_batch_concurrently(batch, &self.batch, |request| self.evaluate(request)).await
    }
}

/* ── Helpers ── */

/// The caller's home tenant: the one their token names
/// (`subject.properties["tenant_id"]`, put there by every PEP).
fn home_tenant(request: &EvaluationRequest) -> Option<Uuid> {
    request
        .subject
        .properties
        .get("tenant_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
}

/// The tenant a request is about when the PEP named one that is not the
/// caller's home (`AccessRequest::context_tenant_id`; graph-storage does it
/// for `?tenant=`). `None` for the ordinary request, about the caller's own.
fn foreign_target(request: &EvaluationRequest) -> Option<Uuid> {
    let target = request.context.tenant_context.as_ref()?.root_id?;
    (home_tenant(request) != Some(target)).then_some(target)
}

/// Is `target`, or a tenant above it, one of `reach`? `parent_of` walks up;
/// a tenant it cannot place ends the walk, and the answer is no.
async fn target_reached<F, Fut>(target: Uuid, reach: &[Uuid], parent_of: F) -> bool
where
    F: Fn(Uuid) -> Fut,
    Fut: std::future::Future<Output = Option<Uuid>>,
{
    let mut tenant = target;
    for _ in 0..MAX_TENANT_DEPTH {
        if reach.contains(&tenant) {
            return true;
        }
        match parent_of(tenant).await {
            Some(parent) if parent != tenant => tenant = parent,
            _ => return false,
        }
    }
    false
}

/// The role the nearest organization at or above `tenant` that `memberships`
/// holds actively projects ([`crate::access_config::projected_role`]). The
/// platform root never counts. `parent_of` walks up; a tenant it cannot
/// place ends the walk with nothing.
async fn projected_membership_role<F, Fut>(
    memberships: &[crate::user_profile::SubjectMembership],
    tenant: Uuid,
    parent_of: F,
) -> Option<&'static str>
where
    F: Fn(Uuid) -> Fut,
    Fut: std::future::Future<Output = Option<Uuid>>,
{
    let root = PLATFORM_ROOT;
    let mut at = tenant;
    for _ in 0..MAX_TENANT_DEPTH {
        if at == root {
            return None;
        }
        if let Some(m) = memberships.iter().find(|m| m.org_id == at) {
            return crate::access_config::projected_role(&m.role, &m.status);
        }
        match parent_of(at).await {
            Some(parent) if parent != at => at = parent,
            _ => return None,
        }
    }
    None
}

/// The tenant-isolation constraint set: owner-tenant is `tid`, plus the
/// hierarchy subtree branches when the caller supports them. Returned as a bare
/// `Vec<Constraint>` so the role path can AND further narrowing into each branch
/// (constraints are OR-combined; predicates within one are AND-combined).
/// The clamp, over every tenant the caller may reach.
///
/// Constraints in a response are OR-ed and predicates inside one are AND-ed
/// (`authz_resolver_sdk::constraints`), so "any of these tenants" is a list of
/// constraints and nothing more exotic. `InTenantSubtree` carries a single
/// root, which is why the subtree arms are one per tenant rather than one with
/// a list.
///
/// `tids` may be empty (a person whose home no membership vouches for, and
/// who is a member of nothing): [`tenant_clamp`] answers that with a refusal
/// before it gets here.
///
/// Only properties the PEP declared (`context.supported_properties`). The
/// PEP compiler fails a constraint naming anything else, and when that is the
/// only constraint the whole answer fails closed — which is how every request
/// for a platform-global resource that declares no tenant property was lost:
/// usage-collector's usage-type catalogue was refused with "unsupported
/// property: owner_tenant_id" (issue #787). An empty set leaves the decision to
/// the PEP compiler: no row filter, or a deny when it required constraints.
/// static-authz made the same change for the same reason.
fn tenant_constraints(request: &EvaluationRequest, tids: &[Uuid]) -> Vec<Constraint> {
    let supports = |prop: &str| {
        request
            .context
            .supported_properties
            .iter()
            .any(|p| p == prop)
    };
    let mut constraints = Vec::new();
    if supports(pep_properties::OWNER_TENANT_ID) {
        constraints.push(Constraint {
            predicates: vec![Predicate::In(InPredicate::new(
                pep_properties::OWNER_TENANT_ID,
                tids.to_vec(),
            ))],
        });
    }
    let hierarchy = request
        .context
        .capabilities
        .iter()
        .any(|c| matches!(c, Capability::TenantHierarchy));
    if hierarchy {
        for prop in [pep_properties::OWNER_TENANT_ID, pep_properties::RESOURCE_ID] {
            if supports(prop) {
                for tid in tids {
                    constraints.push(Constraint {
                        predicates: vec![Predicate::InTenantSubtree(
                            InTenantSubtreePredicate::new(prop, *tid),
                        )],
                    });
                }
            }
        }
    }
    constraints
}

/// Does the tenant a request arrived with join the clamp on its own word,
/// without a membership to vouch for it?
///
/// A service's does, whichever tenant it names — a gear acting as itself, a
/// client-credentials token — and the service a kit reserved a family of
/// resources to (`is_reserved_service`), which has a tenant and no
/// memberships. So does the shared sandbox (`sandbox`), the home the
/// realm's brokers give everybody: no tenant type admits it as a parent, so
/// its reach is itself, which holds only what credstore keeps private to each
/// person. Never the platform root for anyone else: its subtree is every
/// organization.
///
/// Any other home is a claim the token carries, and counts only through
/// [`home_vouched`].
fn home_in_reach(
    tid: Uuid,
    subject_type: Option<&str>,
    is_reserved_service: bool,
    sandbox: Option<Uuid>,
) -> bool {
    is_reserved_service
        || matches!(subject_type, Some("service" | SERVICE_SUBJECT_TYPE))
        || (tid != PLATFORM_ROOT && sandbox == Some(tid))
}

/// Does a membership vouch for `home`: is it, or a tenant above it, an
/// organization the caller is an active member of? The platform root only
/// through a membership of the root itself. `parent_of` walks up; a tenant it
/// cannot place ends the walk, and the answer is no.
async fn home_vouched<F, Fut>(home: Uuid, memberships: &[Uuid], parent_of: F) -> bool
where
    F: Fn(Uuid) -> Fut,
    Fut: std::future::Future<Output = Option<Uuid>>,
{
    if memberships.contains(&home) {
        return true;
    }
    if home == PLATFORM_ROOT || memberships.is_empty() {
        return false;
    }
    target_reached(home, memberships, parent_of).await
}

/// Append the ones that are not already there, preserving order.
fn extend_unique(into: &mut Vec<Uuid>, more: &[Uuid]) {
    for id in more {
        if !into.contains(id) {
            into.push(*id);
        }
    }
}

fn tenant_clamp(request: &EvaluationRequest, tids: &[Uuid]) -> EvaluationResponse {
    // No tenant at all reaches nothing a tenant owns; a resource that
    // declares no tenant property is not narrowed by one either way.
    if tids.is_empty() && !tenant_constraints(request, &[Uuid::nil()]).is_empty() {
        return deny();
    }
    EvaluationResponse {
        decision: true,
        context: EvaluationResponseContext {
            constraints: tenant_constraints(request, tids),
            ..Default::default()
        },
    }
}

fn deny() -> EvaluationResponse {
    EvaluationResponse {
        decision: false,
        context: EvaluationResponseContext::default(),
    }
}

/// The privilege a resource type and action need, when this deployment
/// role-gates them.
///
/// Only domain object reads and writes are mapped here (ADR-0035).
/// Administrative privileges are checked by the gears that own each operation.
fn privilege_for(resource_type: &str, action: &str) -> Option<&'static str> {
    match (resource_type, action) {
        // Domain objects (ADR-0035): which rows a person may read or write is
        // a row question, so it is this PDP's. Changing the model is not here:
        // that is administration, answered in the gear (ADR-0019 §3).
        (crate::domain_model::DOMAIN_OBJECT_RESOURCE, "read") => Some("domain.view"),
        (crate::domain_model::DOMAIN_OBJECT_RESOURCE, "write") => Some("domain.edit"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    //! What the PDP can answer before it reads anything.
    //!
    //! Every request through the gateway reaches this plugin, and the org
    //! access config it may need is a call into account-management. So the
    //! question worth pinning is not only what the answer is, but whether
    //! arriving at it costs a round trip.

    use std::collections::HashMap;

    use authz_resolver_sdk::{Action, EvaluationRequestContext, Resource, Subject, TenantContext};

    use super::*;

    const TENANT: Uuid = Uuid::from_u128(0x7e1a);
    const SUBJECT: Uuid = Uuid::from_u128(0x5ab1);

    pub(super) fn request(resource_type: &str) -> EvaluationRequest {
        EvaluationRequest {
            subject: Subject {
                id: SUBJECT,
                subject_type: Some("user".to_string()),
                properties: HashMap::new(),
            },
            action: Action {
                name: "list".to_string(),
            },
            resource: Resource {
                resource_type: resource_type.to_string(),
                id: None,
                properties: HashMap::new(),
            },
            context: EvaluationRequestContext {
                tenant_context: Some(TenantContext {
                    root_id: Some(TENANT),
                    ..TenantContext::default()
                }),
                token_scopes: Vec::new(),
                require_constraints: true,
                capabilities: Vec::new(),
                // What every tenant-scoped PEP in this deployment declares.
                supported_properties: vec![pep_properties::OWNER_TENANT_ID.to_string()],
                bearer_token: None,
            },
        }
    }

    /// A platform-global resource declares no tenant property (usage-collector's
    /// usage-type catalogue): the clamp sends nothing the PEP compiler would
    /// fail, rather than an `owner_tenant_id` constraint that turns every
    /// request into a deny.
    #[test]
    fn a_resource_without_a_tenant_property_gets_no_tenant_constraint() {
        let mut r = request("gts.cf.core.uc.usage_type.v1~");
        r.context.supported_properties = Vec::new();
        r.context.require_constraints = false;
        let answer = tenant_clamp(&r, &[TENANT]);
        assert!(answer.decision);
        assert!(answer.context.constraints.is_empty());

        // With the hierarchy capability but still no property, still nothing.
        r.context.capabilities = vec![Capability::TenantHierarchy];
        assert!(tenant_constraints(&r, &[TENANT]).is_empty());
    }

    /// Every resource type this deployment actually serves, near enough: one
    /// per gear that has a REST surface worth authorizing.
    const STUDIO_RESOURCES: [&str; 6] = [
        "gts.cf.studio.doc.document.v1~",
        "gts.cf.studio.session.session.v1~",
        "gts.cf.studio.connector.connection.v1~",
        "gts.cf.studio.artifact.issue.v1~",
        "gts.cf.core.rg.group.v1~",
        "gts.cf.core.users.user.v1~",
    ];

    const ORG_A: Uuid = Uuid::from_u128(0xa1);
    const ORG_B: Uuid = Uuid::from_u128(0xb2);

    /// A request that can express the subtree predicates, so the clamp's
    /// hierarchy arms are actually built.
    fn hierarchical(resource_type: &str) -> EvaluationRequest {
        let mut r = request(resource_type);
        r.context.capabilities = vec![Capability::TenantHierarchy];
        r.context.supported_properties = vec![
            pep_properties::OWNER_TENANT_ID.to_string(),
            pep_properties::RESOURCE_ID.to_string(),
        ];
        r
    }

    fn owner_tenant_values(constraints: &[Constraint]) -> Vec<Uuid> {
        constraints
            .iter()
            .flat_map(|c| &c.predicates)
            .filter_map(|p| match p {
                Predicate::In(inp) => Some(inp),
                _ => None,
            })
            .flat_map(|inp| inp.values.iter())
            .filter_map(|v| v.as_str().and_then(|s| Uuid::parse_str(s).ok()))
            .collect()
    }

    fn subtree_roots(constraints: &[Constraint]) -> Vec<Uuid> {
        constraints
            .iter()
            .flat_map(|c| &c.predicates)
            .filter_map(|p| match p {
                // The root is carried as a JSON value, so the test reads it the
                // same way the PEP compiler does.
                Predicate::InTenantSubtree(t) => t
                    .root_tenant_id
                    .as_str()
                    .and_then(|s| Uuid::parse_str(s).ok()),
                _ => None,
            })
            .collect()
    }

    /// The point of reading memberships: a person reaches the organizations
    /// they belong to, not only the one their token names.
    #[test]
    fn the_clamp_covers_every_tenant_the_caller_may_reach() {
        let c = tenant_constraints(&hierarchical(STUDIO_RESOURCES[0]), &[TENANT, ORG_A, ORG_B]);
        let mut owners = owner_tenant_values(&c);
        owners.sort();
        let mut expected = vec![TENANT, ORG_A, ORG_B];
        expected.sort();
        assert_eq!(owners, expected, "every reachable tenant is in the IN arm");

        // One subtree arm per tenant per supported property: `InTenantSubtree`
        // carries a single root, so a set is a list of arms.
        let roots = subtree_roots(&c);
        for tid in [TENANT, ORG_A, ORG_B] {
            assert_eq!(
                roots.iter().filter(|r| **r == tid).count(),
                2,
                "{tid} needs a subtree arm for the owner tenant and one for the resource"
            );
        }
    }

    /// With one tenant the clamp is what it always was — this change widens and
    /// never narrows, which is what makes it safe to land before the things
    /// that still read the token's tenant are gone.
    #[test]
    fn one_tenant_produces_the_clamp_it_always_did() {
        let c = tenant_constraints(&hierarchical(STUDIO_RESOURCES[0]), &[TENANT]);
        assert_eq!(owner_tenant_values(&c), vec![TENANT]);
        assert_eq!(subtree_roots(&c), vec![TENANT, TENANT]);
    }

    /// A gear that cannot express subtrees still gets the flat arm, and it
    /// still lists every reachable tenant.
    #[test]
    fn without_the_hierarchy_capability_the_flat_arm_still_covers_the_set() {
        let c = tenant_constraints(&request(STUDIO_RESOURCES[0]), &[TENANT, ORG_A]);
        assert!(
            subtree_roots(&c).is_empty(),
            "no capability, no subtree arms"
        );
        let mut owners = owner_tenant_values(&c);
        owners.sort();
        let mut expected = vec![TENANT, ORG_A];
        expected.sort();
        assert_eq!(owners, expected);
    }

    /// Duplicates never reach the clamp: a person whose token already names one
    /// of their organizations gets it once.
    #[test]
    fn a_tenant_already_present_is_not_added_twice() {
        let mut tids = vec![TENANT];
        extend_unique(&mut tids, &[ORG_A, TENANT, ORG_A]);
        assert_eq!(tids, vec![TENANT, ORG_A]);
    }

    /// The read that would recurse must be guarded, or the PDP asks itself
    /// whether it may ask itself.
    #[test]
    fn the_access_config_read_is_guarded() {
        assert!(
            is_recursion_guarded(ACCESS_METADATA_TYPE),
            "authorizing the config read must not require the config"
        );
        for family in RECURSION_GUARDED_FAMILIES {
            assert!(is_recursion_guarded(&format!("{family}~")));
        }
    }

    /// The point of comparing families rather than searching for a substring.
    /// Each of these contains the words the old guard looked for, and none of
    /// them is an account-management type — so each would have been exempted
    /// from a role gate it was never meant to escape.
    #[test]
    fn a_type_that_merely_contains_the_words_is_not_guarded() {
        for impostor in [
            // Another vendor's tenant type.
            "gts.acme.am.tenant.v1~",
            // A Studio type that grows a metadata segment of its own.
            "gts.cf.studio.doc.tenant_metadata.v1~",
            // A near-miss on the family name itself.
            "gts.cf.core.am.tenanted.v1~",
        ] {
            assert!(
                !is_recursion_guarded(impostor),
                "{impostor} is not an account-management type and must stay gateable"
            );
        }
    }

    #[test]
    fn a_derived_type_belongs_to_its_base_family() {
        assert_eq!(
            family_of("gts.cf.core.am.tenant_metadata.v1~cf.studio.access.config.v1~"),
            "gts.cf.core.am.tenant_metadata.v1"
        );
        // An id with no chain at all is its own family.
        assert_eq!(
            family_of("gts.cf.studio.doc.document.v1"),
            "gts.cf.studio.doc.document.v1"
        );
    }

    #[test]
    fn a_request_with_no_tenant_is_denied() {
        let mut req = request(STUDIO_RESOURCES[0]);
        req.context.tenant_context = None;
        assert_eq!(Plan::for_request(&req), Plan::Deny);
    }

    /// The nil uuid is what an unset tenant deserialises to, and it addresses
    /// nothing — treating it as a tenant would clamp to a scope that matches
    /// every row whose tenant was never set.
    #[test]
    fn the_nil_tenant_is_denied() {
        let mut req = request(STUDIO_RESOURCES[0]);
        req.context.tenant_context = Some(TenantContext {
            root_id: Some(Uuid::nil()),
            ..TenantContext::default()
        });
        assert_eq!(Plan::for_request(&req), Plan::Deny);
    }

    #[test]
    fn a_wildcard_scope_preserves_service_access_and_still_checks_user_roles() {
        let mut req = request(crate::domain_model::DOMAIN_OBJECT_RESOURCE);
        req.action.name = "read".to_owned();
        req.context.token_scopes = vec!["*".to_string()];
        assert_eq!(
            Plan::for_request(&req),
            Plan::Roles {
                tid: TENANT,
                privilege: "domain.view"
            }
        );
        req.subject.subject_type = None;
        assert_eq!(
            Plan::for_request(&req),
            Plan::Roles {
                tid: TENANT,
                privilege: "domain.view"
            }
        );
        req.subject.subject_type = Some(SERVICE_SUBJECT_TYPE.to_owned());
        assert_eq!(Plan::for_request(&req), Plan::Clamp(TENANT));
    }

    /// The recursion guard. Reading the access config is itself an
    /// account-management metadata read, which this plugin authorizes — so
    /// deciding that read by reading the config would not terminate.
    #[test]
    fn a_tenant_metadata_read_is_answered_without_reading_the_config() {
        for resource_type in [
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.access.config.v1~",
            "gts.cf.core.am.tenant.v1~",
        ] {
            assert_eq!(
                Plan::for_request(&request(resource_type)),
                Plan::Clamp(TENANT),
                "{resource_type} must not need the config to be authorized"
            );
        }
    }

    /* ── The access-config barrier ── */

    const ORG: Uuid = Uuid::from_u128(0x09a);

    /// One login, the way every caller looked before a person could have two.
    fn one(subject: &str) -> Vec<String> {
        vec![subject.to_owned()]
    }

    /// A request shaped the way account-management shapes one: the resource
    /// type is its BASE metadata type and the document is named by the
    /// `type_id` property.
    fn metadata_request(action: &str, type_id: &str, owner: Option<Uuid>) -> EvaluationRequest {
        let mut r = request("gts.cf.core.am.tenant_metadata.v1~");
        r.action.name = action.to_string();
        r.resource.properties.insert(
            AM_TYPE_ID_PROPERTY.to_string(),
            serde_json::Value::String(type_id.to_string()),
        );
        if let Some(owner) = owner {
            r.resource.properties.insert(
                pep_properties::OWNER_TENANT_ID.to_string(),
                serde_json::Value::String(owner.to_string()),
            );
        }
        r
    }

    /// The escalation this barrier exists to close: the access config names the
    /// organization's owners and is written through account-management's
    /// generic metadata route, which the recursion guard answers with the
    /// tenant clamp — "are you in this tenant". Every member is, so every
    /// member could write themselves an owner grant, then administer and
    /// delete the organization.
    #[test]
    fn a_write_to_the_access_config_is_not_answered_by_the_clamp() {
        for action in ["write", "delete"] {
            let mut request = metadata_request(action, ACCESS_METADATA_TYPE, Some(ORG));
            for scopes in [vec![], vec!["*".to_owned()]] {
                request.context.token_scopes = scopes;
                assert_eq!(
                    Plan::for_request(&request),
                    Plan::AccessConfigWrite {
                        tid: TENANT,
                        organization: ORG
                    },
                    "{action} on the access config fell through to the clamp"
                );
            }
        }
    }

    /// Reads must keep the guard: deciding who may read this document means
    /// reading it, which is the recursion the guard exists to stop.
    #[test]
    fn reads_of_the_access_config_keep_the_recursion_guard() {
        for action in ["read", "list"] {
            assert_eq!(
                Plan::for_request(&metadata_request(action, ACCESS_METADATA_TYPE, Some(ORG))),
                Plan::Clamp(TENANT),
                "{action} lost the recursion guard"
            );
        }
    }

    /// Environments, deployment records and a project's bindings are written
    /// by their gear alone: a member's write is refused, the gear's (a
    /// service token) goes through, and reading them stays a member's right.
    #[test]
    fn environments_and_deployments_are_written_by_their_gear_alone() {
        // Every document that was gear-held before the access-rules port
        // (ADR-0079 §4), whether the core or a kit's gear registers it now,
        // and a project's bindings, which the delivery kit's gear writes as
        // the service once it has checked the caller reaches the project.
        let held = [
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.environment.list.v1~",
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.environment.bindings.v1~",
            // The Costs kit's price list and budgets (`kits/org-costs`).
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.usage.prices.v1~",
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.usage.budgets.v1~",
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.environment.deployments.v1~",
            crate::organizations::LOGO_METADATA_TYPE,
            crate::organizations::VENDOR_METADATA_TYPE,
            crate::organizations::PLATFORM_CONTRIBUTORS_METADATA_TYPE,
            crate::organizations::CI_METADATA_TYPE,
            crate::organizations::ARCHIVE_METADATA_TYPE,
            gitea_kit::GIT_SPACES_METADATA_TYPE,
            project_product_kit::product::EXPLANATIONS_METADATA_TYPE,
            crate::kit_registry::KITS_INSTALLED_METADATA_TYPE,
        ];
        for type_id in held {
            for action in ["write", "delete"] {
                assert_eq!(
                    Plan::for_request(&metadata_request(action, type_id, Some(ORG))),
                    Plan::Deny,
                    "a member's {action} of {type_id} was let through"
                );
            }
            assert_eq!(
                Plan::for_request(&metadata_request("read", type_id, Some(ORG))),
                Plan::Clamp(TENANT)
            );
            let mut service = metadata_request("write", type_id, Some(ORG));
            service.context.token_scopes = vec!["*".to_owned()];
            assert_eq!(Plan::for_request(&service), Plan::Deny);
            service.subject.subject_type = Some(SERVICE_SUBJECT_TYPE.to_owned());
            assert_eq!(Plan::for_request(&service), Plan::Clamp(TENANT));
        }
    }

    /// A test gear's registration, to prove the PDP reads registrations
    /// rather than a list of its own.
    const TEST_HELD_TYPE: &str =
        "gts.cf.core.am.tenant_metadata.v1~cf.studio.test.authz_port_held.v1~";
    inventory::submit! {
        GearHeldMetadata {
            gear: "studio-authz-port-test",
            type_ids: &[TEST_HELD_TYPE],
        }
    }

    /// A gear-held type registered by a gear the core does not name is
    /// consulted: a member's write is refused, a read is clamped, and the
    /// gear's service write goes through.
    #[test]
    fn a_gear_registered_held_type_is_consulted() {
        assert!(rules::is_gear_held(TEST_HELD_TYPE));
        for action in ["write", "delete"] {
            assert_eq!(
                Plan::for_request(&metadata_request(action, TEST_HELD_TYPE, Some(ORG))),
                Plan::Deny
            );
        }
        assert_eq!(
            Plan::for_request(&metadata_request("read", TEST_HELD_TYPE, Some(ORG))),
            Plan::Clamp(TENANT)
        );
        let mut service = metadata_request("write", TEST_HELD_TYPE, Some(ORG));
        service.context.token_scopes = vec!["*".to_owned()];
        service.subject.subject_type = Some(SERVICE_SUBJECT_TYPE.to_owned());
        assert_eq!(Plan::for_request(&service), Plan::Clamp(TENANT));
        assert!(!rules::is_gear_held(
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.test.unregistered.v1~"
        ));
    }

    /// The barrier is for one document, not for tenant metadata at large.
    #[test]
    fn another_metadata_document_is_untouched() {
        let other = "gts.cf.core.am.tenant_metadata.v1~cf.studio.connector.catalog.v1~";
        assert_eq!(
            Plan::for_request(&metadata_request("write", other, Some(ORG))),
            Plan::Clamp(TENANT)
        );
    }

    /// Without the resource's tenant there is no ownership to check. Falling
    /// back to the caller's tenant is what the first version of this did, and
    /// it read the platform root's config, found none, and allowed the write.
    #[test]
    fn a_write_with_no_resource_tenant_is_refused() {
        assert_eq!(
            Plan::for_request(&metadata_request("write", ACCESS_METADATA_TYPE, None)),
            Plan::Deny
        );
    }

    #[test]
    fn the_resource_tenant_is_read_from_the_resource_not_the_token() {
        let r = metadata_request("write", ACCESS_METADATA_TYPE, Some(ORG));
        assert_eq!(resource_owner_tenant(&r), Some(ORG));
        assert_ne!(
            resource_owner_tenant(&r),
            Service::tenant_of(&r),
            "the caller's tenant and the resource's must not be confused"
        );
    }

    fn config(json: serde_json::Value) -> AccessConfig {
        serde_json::from_value(json).expect("valid access config")
    }

    fn owner_grant(subject: &str, role: &str) -> serde_json::Value {
        serde_json::json!({
            "subjectType": "member", "subjectId": subject,
            "roleKey": role, "scopeType": "org", "scopeId": ""
        })
    }

    #[test]
    fn only_an_owner_owns() {
        let cfg = config(serde_json::json!({ "grants": [owner_grant("ada", "owner")] }));
        assert!(cfg.owns(&one("ada")));
        assert!(!cfg.owns(&one("bob")));
        assert!(cfg.has_an_owner());

        let admins = config(serde_json::json!({ "grants": [owner_grant("ada", "admin")] }));
        assert!(!admins.owns(&one("ada")));
        assert!(
            !admins.has_an_owner(),
            "an admin grant is not an ownership grant"
        );
    }

    /// A project-scoped grant is about rows inside one project; it confers no
    /// authority over the organization, least of all over who owns it.
    #[test]
    fn a_project_scoped_grant_cannot_rewrite_the_access_config() {
        let cfg = config(serde_json::json!({
            "roles": [{ "key": "admin", "privileges": ["access.manage"] }],
            "grants": [{
                "subjectType": "member", "subjectId": "ada",
                "roleKey": "admin", "scopeType": "project", "scopeId": ""
            }]
        }));
        assert!(!cfg.grants_org_privilege(&one("ada"), "access.manage"));
    }

    #[test]
    fn access_manage_reaches_the_config_and_the_other_privileges_do_not() {
        let cfg = config(serde_json::json!({
            "roles": [
                { "key": "admin", "privileges": ["people.manage"] },
                { "key": "steward", "privileges": ["access.manage"] },
            ],
            "grants": [owner_grant("ada", "admin"), owner_grant("eve", "steward")]
        }));
        assert!(!cfg.grants_org_privilege(&one("ada"), "access.manage"));
        assert!(cfg.grants_org_privilege(&one("eve"), "access.manage"));
    }

    /* ── The role path (ADR-0019) ── */

    fn found(model: &str, roles: serde_json::Value, grants: serde_json::Value) -> ConfigRead {
        ConfigRead::Found(
            serde_json::from_value(serde_json::json!({
                "model": model, "roles": roles, "grants": grants
            }))
            .expect("valid access config"),
        )
    }

    fn org_grant(subject: &str, role: &str) -> serde_json::Value {
        serde_json::json!({
            "subjectType": "member", "subjectId": subject,
            "roleKey": role, "scopeType": "org", "scopeId": ""
        })
    }

    /// ADR-0019 §4. The defect this split exists to close: a failing read used
    /// to be answered with the tenant clamp, which is permission — so an
    /// account-management outage handed every privilege, `access.manage`
    /// included, to anybody who merely reached the organization.
    #[test]
    fn a_config_we_cannot_read_denies_rather_than_falling_back_to_the_clamp() {
        assert_eq!(
            decide(&one("ada"), &ConfigRead::Unreadable, &[], "access.manage"),
            RoleDecision::Deny
        );
    }

    /// The other half of §4: "no document" is a choice, not an outage, and it
    /// is the state every organization is in today.
    #[test]
    fn an_organization_with_no_config_keeps_tenant_behaviour() {
        assert_eq!(
            decide(&one("ada"), &ConfigRead::Absent, &[], "access.manage"),
            RoleDecision::Clamp
        );
    }

    /// Opting out explicitly is the same answer as never opting in.
    #[test]
    fn the_tenant_model_keeps_tenant_behaviour_whatever_the_grants_say() {
        let cfg = found("tenant", serde_json::json!([]), serde_json::json!([]));
        assert_eq!(
            decide(&one("ada"), &cfg, &[], "access.manage"),
            RoleDecision::Clamp
        );
    }

    /// ADR-0019 §7, the lockout. Every document written before the ladder was
    /// seeded has `roles: []` and an owner grant naming a role that is not
    /// there. Resolving the owner through the document would deny its owner
    /// `access.manage` — the one privilege that could repair the document.
    #[test]
    fn an_owner_holds_every_privilege_even_when_the_ladder_is_missing() {
        let cfg = found(
            "roles",
            serde_json::json!([]),
            serde_json::json!([org_grant("ada", "owner")]),
        );
        for privilege in crate::access_config::privileges() {
            assert_eq!(
                decide(&one("ada"), &cfg, &[], privilege),
                RoleDecision::Tenant,
                "an owner was denied {privilege} because the document does not define the role"
            );
        }
    }

    #[test]
    fn a_legacy_org_grant_can_omit_the_scope_id() {
        let cfg = found(
            "roles",
            serde_json::json!([]),
            serde_json::json!([{
                "subjectType": "member", "subjectId": "ada", "roleKey": "owner", "scopeType": "org"
            }]),
        );
        assert_eq!(
            decide(&one("ada"), &cfg, &[], "access.manage"),
            RoleDecision::Tenant
        );
    }

    #[test]
    fn ownership_requires_an_organization_wide_member_grant() {
        let cfg = found(
            "roles",
            serde_json::json!([{"key": "owner", "privileges": ["*"]}]),
            serde_json::json!([
                {"subjectType": "team", "subjectId": "team", "roleKey": "owner", "scopeType": "org"},
                {"subjectType": "member", "subjectId": "ada", "roleKey": "owner", "scopeType": "project",
                 "scopeId": "11111111-1111-1111-1111-111111111111"}
            ]),
        );
        assert_eq!(
            decide(&one("ada"), &cfg, &one("team"), "people.manage"),
            RoleDecision::Deny
        );
        assert!(matches!(&cfg, ConfigRead::Found(config) if !config.has_an_owner()));
    }

    /// A role that IS defined is still resolved through the document, so the
    /// ladder decides everything that is not ownership.
    #[test]
    fn a_role_is_denied_the_privileges_its_definition_omits() {
        let cfg = found(
            "roles",
            serde_json::json!([{ "key": "admin", "privileges": ["people.manage"] }]),
            serde_json::json!([org_grant("ada", "admin")]),
        );
        assert_eq!(
            decide(&one("ada"), &cfg, &[], "people.manage"),
            RoleDecision::Tenant
        );
        assert_eq!(
            decide(&one("ada"), &cfg, &[], "access.manage"),
            RoleDecision::Deny,
            "ADR-0011 §7: a role is denied operations outside its privilege set"
        );
    }

    /// Dev 2026-11-26: an `admin` member of an organization on the `roles`
    /// model held no stored grant and was refused every domain object (kits,
    /// the domain query, the gear documents). Their membership projects the
    /// `admin` role; demoted to `member`, it projects nothing again.
    #[test]
    fn an_admin_membership_reads_and_writes_domain_objects_until_it_is_demoted() {
        // The organization's own ladder, as Dev's c31da936 has it: `admin`
        // carries `*.view` and `*.edit` privileges, which imply the domain's.
        let cfg = found(
            "roles",
            serde_json::json!([{ "key": "admin", "privileges": ["project.view", "project.edit", "people.view"] }]),
            serde_json::json!([org_grant("someone-else", "owner")]),
        );
        let admin = crate::access_config::projected_role("admin", "active");
        for privilege in ["domain.view", "domain.edit"] {
            assert_eq!(
                decide_as(&one("ada"), &cfg, &[], privilege, admin),
                RoleDecision::Tenant,
                "{privilege}"
            );
            let demoted = crate::access_config::projected_role("member", "active");
            assert_eq!(
                decide_as(&one("ada"), &cfg, &[], privilege, demoted),
                RoleDecision::Deny,
                "{privilege} after demotion"
            );
            let suspended = crate::access_config::projected_role("admin", "suspended");
            assert_eq!(
                decide_as(&one("ada"), &cfg, &[], privilege, suspended),
                RoleDecision::Deny,
                "{privilege} while suspended"
            );
        }
        // What the organization's ladder leaves out, the administrator lacks.
        assert_eq!(
            decide_as(&one("ada"), &cfg, &[], "access.manage", admin),
            RoleDecision::Deny
        );
        // The tenant model is untouched by the projection.
        let tenant = found("tenant", serde_json::json!([]), serde_json::json!([]));
        assert_eq!(
            decide_as(&one("ada"), &tenant, &[], "domain.view", admin),
            RoleDecision::Clamp
        );
    }

    /// Roles narrow. Being in the tenant is not itself a grant.
    #[test]
    fn a_member_with_no_grant_is_denied_rather_than_clamped() {
        let cfg = found(
            "roles",
            serde_json::json!([{ "key": "admin", "privileges": ["access.manage"] }]),
            serde_json::json!([org_grant("bob", "admin")]),
        );
        assert_eq!(
            decide(&one("ada"), &cfg, &[], "access.manage"),
            RoleDecision::Deny
        );
    }

    /// Only what is mapped reaches the role path, so only it pays for the
    /// config read. This replaced the tripwire that said nothing was mapped:
    /// the first mapping (ADR-0035) came with the cache in front of that read.
    #[test]
    fn only_mapped_resources_reach_the_config() {
        for resource_type in STUDIO_RESOURCES {
            for action in ["list", "get", "create", "update", "delete"] {
                let mut req = request(resource_type);
                req.action.name = action.to_string();
                assert_eq!(
                    Plan::for_request(&req),
                    Plan::Clamp(TENANT),
                    "{action} on {resource_type} reached the role path without a mapping"
                );
            }
        }
        for (action, privilege) in [("read", "domain.view"), ("write", "domain.edit")] {
            let mut req = request(crate::domain_model::DOMAIN_OBJECT_RESOURCE);
            req.action.name = action.to_string();
            assert_eq!(
                Plan::for_request(&req),
                Plan::Roles {
                    tid: TENANT,
                    privilege
                },
                "{action} on a domain object is a row question for the role path"
            );
        }
        // Changing the model is administration, never the PDP's (ADR-0019 §3).
        let mut req = request(crate::domain_model::DOMAIN_OBJECT_RESOURCE);
        req.action.name = "admin".to_string();
        assert_eq!(Plan::for_request(&req), Plan::Clamp(TENANT));
    }

    /// A cached config is the answer until it ages out or a write is allowed.
    #[test]
    fn a_cached_config_lasts_until_it_ages_or_a_write_moves_the_generation() {
        let t0 = Instant::now();
        let cached = CachedConfig {
            read_at: t0,
            generation: 7,
            read: ConfigRead::Absent,
        };
        assert!(cached.is_fresh(t0 + Duration::from_secs(1), 7));
        assert!(!cached.is_fresh(t0 + ACCESS_CONFIG_TTL, 7), "aged out");
        assert!(
            !cached.is_fresh(t0, 8),
            "an allowed write moved the generation"
        );
    }

    /* ── Resources one service alone reaches ── */

    /// A test kit's family, in place of the linked ones
    /// ([`rules::testing::hold`]): the PDP decides on the registration, not on
    /// a list of its own.
    const RESERVED_RESOURCES: [&str; 4] = [
        "authz_fixture_reserved.sync",
        "authz_fixture_reserved.sync_session",
        "authz_fixture_reserved.repo",
        "authz_fixture_reserved.issue",
    ];

    /// The family's actions.
    const RESERVED_ACTIONS: [&str; 3] = ["list", "get", "sync"];

    /// The subject the family's service resolves to.
    const SERVICE: Uuid = Uuid::from_u128(0x5c);

    fn the_service(
        _hub: &ClientHub,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Uuid>> + Send + '_>> {
        Box::pin(async { Some(SERVICE) })
    }

    static RESERVED: ServiceOnlyResources = ServiceOnlyResources {
        kit: "authz-fixture",
        what: "the fixture's resources",
        prefix: "authz_fixture_reserved.",
        actions: &RESERVED_ACTIONS,
        subject: the_service,
    };

    static ALL_RESERVED: [&ServiceOnlyResources; 1] = [&RESERVED];

    fn reserved() -> rules::testing::Reset {
        rules::testing::hold(&ALL_RESERVED)
    }

    fn reserved_request(resource_type: &str, action: &str) -> EvaluationRequest {
        let mut r = request(resource_type);
        r.action.name = action.to_string();
        r
    }

    /// The service's call as the gateway sees it: its subject, with no type
    /// (the gateway maps no subject-type claim) or typed as a service (the
    /// client-credentials exchange).
    fn from_the_service(resource_type: &str, action: &str, typed: bool) -> EvaluationRequest {
        let mut r = reserved_request(resource_type, action);
        r.subject.id = SERVICE;
        r.subject.subject_type = typed.then(|| SERVICE_SUBJECT_TYPE.to_string());
        r
    }

    /// Every request for a reserved family, whoever makes it, takes that path
    /// -- the first-party backstop included, because a person signed in to
    /// the portal carries `*` too.
    #[test]
    fn every_reserved_resource_takes_its_path_even_with_an_unrestricted_token() {
        let _held = reserved();
        let plan = Plan::ServiceOnly {
            tid: TENANT,
            family: Reserved(&RESERVED),
        };
        for resource_type in RESERVED_RESOURCES {
            for action in RESERVED_ACTIONS.into_iter().chain(["delete"]) {
                let mut req = reserved_request(resource_type, action);
                assert_eq!(Plan::for_request(&req), plan);
                req.context.token_scopes = vec!["*".to_string()];
                assert_eq!(
                    Plan::for_request(&req),
                    plan,
                    "{resource_type}/{action} must not fall to the backstop"
                );
            }
        }
    }

    /// A person's request for a reserved family is refused, whatever they
    /// hold -- even a subject id that happened to equal the service's.
    #[test]
    fn a_person_is_refused_every_reserved_resource_and_action() {
        for resource_type in RESERVED_RESOURCES {
            for action in RESERVED_ACTIONS {
                let mut req = reserved_request(resource_type, action);
                req.context.token_scopes = vec!["*".to_string()];
                assert!(!could_be_its_service(&req, &RESERVED));
                assert_eq!(
                    decide_service_only(&req, &RESERVED, Some(SERVICE)),
                    ServiceOnlyDecision::Deny,
                    "{resource_type}/{action}"
                );
                for person in ["user", "gts.cf.core.security.subject_user.v1~"] {
                    req.subject.id = SERVICE;
                    req.subject.subject_type = Some(person.to_string());
                    assert_eq!(
                        decide_service_only(&req, &RESERVED, Some(SERVICE)),
                        ServiceOnlyDecision::Deny,
                        "a {person} subject is a person, whatever its id"
                    );
                }
            }
        }
    }

    /// The family's service is allowed -- with the tenant clamp, not more.
    #[test]
    fn the_service_is_allowed_every_reserved_resource_and_action() {
        for resource_type in RESERVED_RESOURCES {
            for action in RESERVED_ACTIONS {
                for typed in [false, true] {
                    let req = from_the_service(resource_type, action, typed);
                    assert!(could_be_its_service(&req, &RESERVED));
                    assert_eq!(
                        decide_service_only(&req, &RESERVED, Some(SERVICE)),
                        ServiceOnlyDecision::Clamp,
                        "{resource_type}/{action}, typed: {typed}"
                    );
                }
            }
        }
    }

    /// Another service is not the family's, nobody is when none is
    /// configured, and an action the family does not list is refused to all.
    #[test]
    fn only_the_configured_service_and_a_listed_action_pass() {
        let mut other = from_the_service("authz_fixture_reserved.issue", "list", true);
        other.subject.id = Uuid::from_u128(0x0c1);
        assert_eq!(
            decide_service_only(&other, &RESERVED, Some(SERVICE)),
            ServiceOnlyDecision::Deny
        );

        let sync = from_the_service("authz_fixture_reserved.sync", "sync", true);
        assert_eq!(
            decide_service_only(&sync, &RESERVED, None),
            ServiceOnlyDecision::Deny
        );

        let unknown = from_the_service("authz_fixture_reserved.repo", "delete", true);
        assert!(!could_be_its_service(&unknown, &RESERVED));
        assert_eq!(
            decide_service_only(&unknown, &RESERVED, Some(SERVICE)),
            ServiceOnlyDecision::Deny
        );
    }

    /// Only the family is caught: a Studio type whose name mentions it keeps
    /// the clamp, and with no family registered nothing is.
    #[test]
    fn only_a_registered_family_is_caught() {
        {
            let _held = reserved();
            for resource_type in STUDIO_RESOURCES {
                assert!(rules::service_only_for(resource_type).is_none());
            }
            assert!(rules::service_only_for("gts.cf.studio.authz_fixture_reserved.v1~").is_none());
            assert_eq!(
                Plan::for_request(&request("gts.cf.studio.authz_fixture_reserved.v1~")),
                Plan::Clamp(TENANT)
            );
        }
        let _none = rules::testing::hold(&[]);
        assert_eq!(
            Plan::for_request(&reserved_request("authz_fixture_reserved.repo", "list")),
            Plan::Clamp(TENANT)
        );
    }
}

#[cfg(test)]
mod selection_tests {
    //! Whether the authz resolver can pick this PDP at all.
    //!
    //! It picks among the instances the persisted registry lists and that are
    //! bound by then, lowest priority first, and keeps its pick for the life
    //! of the process. This PDP was invisible to that listing and lost to the
    //! static tenant clamp on every boot, and nothing failed: a person simply
    //! could not reach an organization they had joined by invitation.

    use super::*;

    struct NoConfig;
    impl toolkit::config::ConfigProvider for NoConfig {
        fn get_gear_config(&self, _gear: &str) -> Option<&serde_json::Value> {
            None
        }
    }

    /// The shipped deployment profiles, embedded so the test needs no cwd.
    const PROFILES: [(&str, &str); 6] = [
        ("dev.yaml", include_str!("../../config/dev.yaml")),
        ("docker.yaml", include_str!("../../config/docker.yaml")),
        ("oidc.yaml", include_str!("../../config/oidc.yaml")),
        ("postgres.yaml", include_str!("../../config/postgres.yaml")),
        ("k8s.yaml", include_str!("../../config/k8s.yaml")),
        (
            "stand-product.yaml",
            include_str!("../../config/stand-product.yaml"),
        ),
    ];

    #[test]
    fn the_instance_is_published_from_configuration() {
        let inputs = GtsPublicationInputs::new("studio-authz-plugin", &NoConfig);
        let documents = StudioAuthZPlugin::plugin_instance(&inputs).expect("the instance builds");
        assert_eq!(documents.len(), 1);
        let (id, document) = &documents[0];
        let id: &str = id.as_ref();
        assert!(id.ends_with(&format!("~{INSTANCE_ID}")), "{id}");
        assert_eq!(document["id"], id);
        assert_eq!(document["vendor"], "constructorfabric");
        assert_eq!(document["priority"], 40);
    }

    /// The resolver's vendor has exactly one authz plugin in every profile:
    /// this one. A second (the static clamp) wins whenever a PDP call comes
    /// before this gear's `init` binds it, and keeps winning until restart.
    #[test]
    fn every_profile_leaves_the_studio_pdp_alone_in_its_vendor() {
        for (name, text) in PROFILES {
            let yaml: serde_yaml::Value = serde_yaml::from_str(text).expect(name);
            let gears = &yaml["gears"];
            let vendor_of =
                |gear: &str| gears[gear]["config"]["vendor"].as_str().map(str::to_owned);
            let resolver = vendor_of("authz-resolver")
                .unwrap_or_else(|| panic!("{name}: no authz-resolver vendor"));
            let studio = vendor_of("studio-authz-plugin")
                .unwrap_or_else(|| StudioAuthZPluginConfig::default().vendor);
            assert_eq!(
                studio, resolver,
                "{name}: the Studio PDP is not the resolver's vendor"
            );
            assert_ne!(
                vendor_of("static-authz-plugin").as_deref(),
                Some(resolver.as_str()),
                "{name}: the static clamp competes with the Studio PDP"
            );
        }
    }
}

/// A target tenant the request names (`?tenant=`), and service rules.
#[cfg(test)]
mod target_tests {
    use authz_resolver_sdk::{EvaluationRequest, TenantContext};
    use uuid::Uuid;

    use super::tests::request;
    use super::*;

    /* ── A target tenant the request names (`?tenant=`) ── */

    const HOME: Uuid = Uuid::from_u128(0x40e);
    const ORG: Uuid = Uuid::from_u128(0x0e6);
    const WORKSPACE: Uuid = Uuid::from_u128(0x3e5);
    const PROJECT: Uuid = Uuid::from_u128(0x9e0);
    const ROOT: Uuid = Uuid::from_u128(1);

    fn with_home(mut r: EvaluationRequest, home: Uuid, target: Option<Uuid>) -> EvaluationRequest {
        r.subject
            .properties
            .insert("tenant_id".into(), serde_json::json!(home.to_string()));
        r.context.tenant_context = target.map(|t| TenantContext {
            root_id: Some(t),
            ..TenantContext::default()
        });
        r
    }

    /// root ← org ← workspace ← project; HOME hangs off the root on its own.
    async fn parent(t: Uuid) -> Option<Uuid> {
        match t {
            t if t == PROJECT => Some(WORKSPACE),
            t if t == WORKSPACE => Some(ORG),
            t if t == ORG || t == HOME => Some(ROOT),
            _ => None,
        }
    }

    fn membership(org: Uuid, role: &str, status: &str) -> crate::user_profile::SubjectMembership {
        crate::user_profile::SubjectMembership {
            org_id: org,
            role: role.to_owned(),
            status: status.to_owned(),
        }
    }

    /// The projection finds the organization a project or workspace lies in,
    /// and nothing else: not another organization's membership, not a
    /// suspended one, not the platform root's.
    #[tokio::test]
    async fn a_membership_projects_its_role_into_the_tenants_of_its_organization_only() {
        let admin = [membership(ORG, "admin", "active")];
        for at in [ORG, WORKSPACE, PROJECT] {
            assert_eq!(
                projected_membership_role(&admin, at, parent).await,
                Some("admin")
            );
        }
        assert_eq!(projected_membership_role(&admin, HOME, parent).await, None);
        let elsewhere = [membership(HOME, "admin", "active")];
        assert_eq!(
            projected_membership_role(&elsewhere, PROJECT, parent).await,
            None
        );
        let suspended = [membership(ORG, "admin", "suspended")];
        assert_eq!(
            projected_membership_role(&suspended, PROJECT, parent).await,
            None
        );
        let member = [membership(ORG, "member", "active")];
        assert_eq!(
            projected_membership_role(&member, PROJECT, parent).await,
            None
        );
        let platform = [membership(ROOT, "owner", "active")];
        assert_eq!(
            projected_membership_role(&platform, PROJECT, parent).await,
            None
        );
    }

    #[test]
    fn a_target_is_foreign_only_when_it_is_not_the_callers_home() {
        let node = "gts.cf.core.graph.node.v1~";
        assert_eq!(foreign_target(&with_home(request(node), HOME, None)), None);
        assert_eq!(
            foreign_target(&with_home(request(node), HOME, Some(HOME))),
            None
        );
        assert_eq!(
            foreign_target(&with_home(request(node), HOME, Some(PROJECT))),
            Some(PROJECT)
        );
    }

    /// The hole this closes: a token reached any tenant's graph by naming it.
    /// A member of the organization reaches its projects; nobody else does.
    #[tokio::test]
    async fn a_target_is_reached_only_through_a_tenant_above_it() {
        assert!(target_reached(PROJECT, &[HOME, ORG], parent).await);
        assert!(target_reached(ORG, &[HOME, ORG], parent).await);
        assert!(!target_reached(PROJECT, &[HOME], parent).await);
        // A home under the root does not reach its siblings.
        assert!(!target_reached(ORG, &[HOME], parent).await);
        // A tenant nobody can place is not reached.
        assert!(!target_reached(Uuid::from_u128(0xdead), &[HOME], parent).await);
        // The root's subtree is everything, as account-management says.
        assert!(target_reached(PROJECT, &[ROOT], parent).await);
    }

    #[tokio::test]
    async fn a_cycle_in_the_tree_ends_in_no() {
        let looped = |t: Uuid| async move { Some(if t == ORG { PROJECT } else { ORG }) };
        assert!(!target_reached(PROJECT, &[HOME], looped).await);
    }

    /* ── Service rules (ADR-0079 access-rules port) ── */

    const SERVICE: Uuid = Uuid::from_u128(0x5e6a);

    static RULE: rules::ServiceRule = rules::ServiceRule {
        gear: "test",
        subject: || Some(SERVICE),
        resource_types: &["gts.cf.core.graph.node.v1~"],
        kit: "test-kit",
    };

    #[test]
    fn a_service_rule_admits_its_resources_in_a_named_target_only() {
        let node = "gts.cf.core.graph.node.v1~";
        let r = with_home(request(node), ROOT, Some(PROJECT));
        assert_eq!(
            rules::decide(&RULE, &r, foreign_target(&r)),
            rules::RuleDecision::IfKit { target: PROJECT }
        );
        // Its home is the root: without a target it has nothing to do.
        let r = with_home(request(node), ROOT, None);
        assert_eq!(
            rules::decide(&RULE, &r, foreign_target(&r)),
            rules::RuleDecision::Deny
        );
        // Anything the rule does not list, AM tenants included, is refused.
        let r = with_home(request("gts.cf.core.am.tenant.v1~"), ROOT, Some(PROJECT));
        assert_eq!(
            rules::decide(&RULE, &r, foreign_target(&r)),
            rules::RuleDecision::Deny
        );
    }
}

#[cfg(test)]
#[path = "root_home_tests.rs"]
mod root_home_tests;
