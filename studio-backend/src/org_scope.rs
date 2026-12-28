//! `?organization_id=`: the organization a request is about, when that is not
//! the caller's home tenant.
//!
//! A gear that keys its data on the context's tenant -- the reports gear, the
//! components catalogue -- used to read that tenant straight off the caller's
//! token. That is right for a member, whose home is the organization on screen,
//! and wrong for anyone else: a platform administrator's home is the platform
//! root. On Dev that sent a report configured with Constructor Fabric's GitHub
//! connection to be refreshed in the root, where no such connection exists; the
//! board was never read and nothing said so.
//!
//! [`OrgCtx`] is the extractor such a handler takes instead of
//! `Extension<SecurityContext>`. With no `organization_id` it is the caller's
//! own context, exactly as before. With one, the caller has to reach it --
//! resolved under their own context, the guard documents, kits and sessions
//! already put in front of a tenant a request names -- and the handler gets the
//! same caller acting in that tenant. Refused, it is 404: "not yours" and "not
//! there" are one answer, so a caller learns nothing about an organization they
//! do not belong to.

use std::sync::Arc;

use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use toolkit::api::canonical_prelude::*;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::reach::{
    NotReached, PlatformContribution, Reached, RunReach, TenantReach, Voucher,
};

use crate::studio_session::access::WorkspaceAccess;

#[resource_error(gts_id!("cf.studio._.organizations.v1~"))]
pub struct OrganizationScopeError;

/// The query parameter, as a route documents it.
pub const PARAM: &str = "organization_id";
pub const PARAM_DOC: &str =
    "The organization the request is about; the caller's home tenant when absent";

/// Who reaches an organization, put on a gear's routes as an `Extension`.
#[derive(Clone)]
pub struct OrgAccess(pub Arc<dyn WorkspaceAccess>);

impl OrgAccess {
    /// Membership as account-management answers it, read as the caller,
    /// with a yes kept a few seconds ([`KeptReach`]).
    pub fn membership(am: Arc<dyn account_management_sdk::AccountManagementClient>) -> Self {
        Self(Arc::new(KeptReach::new(Arc::new(
            crate::studio_session::sdk::TenantMembership::new(am),
        ))))
    }
}

/// How long [`KeptReach`] takes "this caller reaches this organization" as
/// known: a few seconds, well inside [`REACH_FOR`], for which [`ScopeOrgs`]
/// already trusts the same answer. A membership revoked shows within this
/// long; one granted shows at once, as a no is never kept.
const ORG_REACH_FOR: std::time::Duration = std::time::Duration::from_secs(5);

/// The most answers [`KeptReach`] keeps before it drops the stale ones.
const ORG_REACH_KEPT_MAX: usize = 10_000;

/// `?organization_id=` asked account-management on every request, as the
/// caller (`get_tenant`): a screen of a dozen concurrent requests read the
/// same tenant a dozen times. This keeps a yes per caller (subject and home
/// tenant) and organization for [`ORG_REACH_FOR`]; a no, or a read that
/// failed, is asked again next time.
pub struct KeptReach {
    inner: Arc<dyn WorkspaceAccess>,
    kept: std::sync::Mutex<std::collections::HashMap<(Uuid, Uuid, Uuid), std::time::Instant>>,
}

impl KeptReach {
    pub fn new(inner: Arc<dyn WorkspaceAccess>) -> Self {
        Self {
            inner,
            kept: std::sync::Mutex::default(),
        }
    }
}

#[async_trait::async_trait]
impl WorkspaceAccess for KeptReach {
    async fn may_reach(&self, ctx: &SecurityContext, id: Uuid) -> bool {
        let key = (ctx.subject_id(), ctx.subject_tenant_id(), id);
        let fresh = self
            .kept
            .lock()
            .ok()
            .and_then(|k| k.get(&key).copied())
            .is_some_and(|at| at.elapsed() < ORG_REACH_FOR);
        if fresh {
            return true;
        }
        let ok = self.inner.may_reach(ctx, id).await;
        if let Ok(mut kept) = self.kept.lock() {
            if ok {
                if kept.len() >= ORG_REACH_KEPT_MAX {
                    kept.retain(|_, at| at.elapsed() < ORG_REACH_FOR);
                }
                kept.insert(key, std::time::Instant::now());
            } else {
                kept.remove(&key);
            }
        }
        ok
    }
}

#[derive(Debug, Default, serde::Deserialize)]
struct OrganizationQuery {
    #[serde(default)]
    organization_id: Option<Uuid>,
}

/// The caller, acting in `tenant`: the same person, token and scopes, with
/// `tenant` as the tenant everything downstream reads and writes in. Only
/// after the caller has been shown to reach it ([`resolve`], [`ScopeOrgs`]).
///
/// The core's own: a kit's gear acts in a tenant only through the core's
/// proof ([`studio_kit_ports::reach::Reached`], ADR-0079 Amendment 3).
pub fn acting_in(
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Result<SecurityContext, toolkit_security::SecurityContextBuildError> {
    let mut b = SecurityContext::builder()
        .subject_id(ctx.subject_id())
        .subject_tenant_id(tenant)
        .token_scopes(ctx.token_scopes().to_vec());
    if let Some(t) = ctx.subject_type() {
        b = b.subject_type(t);
    }
    if let Some(t) = ctx.bearer_token() {
        b = b.bearer_token(t.clone());
    }
    b.build()
}

/// The caller acting in organization `org`: the caller's own context when
/// that is its home already. Only after the caller has been shown to reach
/// what it acts on there.
pub fn acting_in_org(
    ctx: &SecurityContext,
    org: Uuid,
) -> Result<SecurityContext, toolkit_security::SecurityContextBuildError> {
    if ctx.subject_tenant_id() == org {
        return Ok(ctx.clone());
    }
    acting_in(ctx, org)
}

/// The process's one [`Voucher`]: the core's right to make the kits' proofs
/// ([`Reached`], ADR-0079 Amendment 3). Taken at the first call, which
/// [`crate::run_cli`] makes before anything else runs; a process in which
/// something took it first does not start.
pub fn voucher() -> &'static Voucher {
    static TAKEN: std::sync::OnceLock<&'static Voucher> = std::sync::OnceLock::new();
    TAKEN.get_or_init(|| {
        Voucher::take().expect(
            "the kits' proof voucher was taken before the core took it: something linked into \
             this process makes proofs it may not",
        )
    })
}

/// Why [`ScopeOrgs`] gave no organization's context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeError {
    /// The caller does not reach the scope: no tenant it can read.
    NotReached(Uuid),
    /// The scope was read, a tenant above it was not: try again later.
    Unresolved(Uuid, String),
}

impl std::fmt::Display for ScopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotReached(scope) => {
                write!(
                    f,
                    "{scope} is not a project or workspace this caller reaches"
                )
            }
            Self::Unresolved(scope, why) => {
                write!(f, "the organization of {scope} could not be read: {why}")
            }
        }
    }
}

impl std::error::Error for ScopeError {}

/// How long "this caller reaches this scope" is taken as known.
const REACH_FOR: std::time::Duration = std::time::Duration::from_secs(30);

/// Where a project's (or workspace's) records live: the model of the
/// organization it hangs under, whoever asks (ADR-0066 §8a).
///
/// A gear that keyed a project's records on the caller's tenant wrote a
/// platform administrator's into the platform root; the start-up sweep
/// (`studio-domain-model rehome`) then moved them into the organization and
/// marked the root's copies deleted, and every later read in the root found
/// nothing (build records, then artifact ingest, 2026-11-24). A gear asks
/// here instead, with the project, and acts in what it answers.
///
/// Access stays the caller's: the scope is read as the caller, so a caller
/// who does not reach it gets [`ScopeError::NotReached`], never the
/// organization's context. Only the storage scope changes; the subject (who
/// asked, for audit) is kept.
pub struct ScopeOrgs {
    am: Arc<dyn account_management_sdk::AccountManagementClient>,
    /// scope → its organization (`None`: under none, a platform scope). A
    /// tenant does not change organization.
    orgs: std::sync::Mutex<std::collections::HashMap<Uuid, Option<Uuid>>>,
    /// (subject, home tenant, scope) → when the caller was last seen to reach it.
    reached: std::sync::Mutex<std::collections::HashMap<(Uuid, Uuid, Uuid), std::time::Instant>>,
}

impl ScopeOrgs {
    pub fn new(am: Arc<dyn account_management_sdk::AccountManagementClient>) -> Self {
        Self {
            am,
            orgs: std::sync::Mutex::default(),
            reached: std::sync::Mutex::default(),
        }
    }

    fn reach_key(ctx: &SecurityContext, scope: Uuid) -> (Uuid, Uuid, Uuid) {
        (ctx.subject_id(), ctx.subject_tenant_id(), scope)
    }

    fn note_reached(&self, ctx: &SecurityContext, scope: Uuid) {
        if let Ok(mut r) = self.reached.lock() {
            if r.len() > 10_000 {
                r.retain(|_, at| at.elapsed() < REACH_FOR);
            }
            r.insert(Self::reach_key(ctx, scope), std::time::Instant::now());
        }
    }

    /// Whether the caller reaches `scope`: read as the caller.
    pub(crate) async fn reaches(&self, ctx: &SecurityContext, scope: Uuid) -> bool {
        let fresh = self
            .reached
            .lock()
            .ok()
            .and_then(|r| r.get(&Self::reach_key(ctx, scope)).copied())
            .is_some_and(|at| at.elapsed() < REACH_FOR);
        if fresh {
            return true;
        }
        let ok = self.am.get_tenant(ctx, scope).await.is_ok();
        if ok {
            self.note_reached(ctx, scope);
        }
        ok
    }

    /// The organization `scope` hangs under (itself, for an organization),
    /// read as the caller; `None` for a scope under no organization.
    pub async fn organization(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Option<Uuid>, ScopeError> {
        use crate::organizations::sdk::ORGANIZATION_TENANT_TYPE;
        let known = self.orgs.lock().ok().and_then(|o| o.get(&scope).copied());
        if let Some(org) = known {
            // Nothing to check where the caller stays in its own tenant.
            if org.is_none() || org == Some(ctx.subject_tenant_id()) {
                return Ok(org);
            }
            return if self.reaches(ctx, scope).await {
                Ok(org)
            } else {
                Err(ScopeError::NotReached(scope))
            };
        }
        let mut tenant = self
            .am
            .get_tenant(ctx, scope)
            .await
            .map_err(|_| ScopeError::NotReached(scope))?;
        self.note_reached(ctx, scope);
        // The organization is the tenant typed so, else the child of the
        // root the scope hangs under: the tenant whose model the start-up
        // sweep fills and [`org_of`] names. The root itself is none.
        let mut org = None;
        for _ in 0..16 {
            if tenant.id.0 == ROOT {
                break;
            }
            if tenant.tenant_type.as_deref() == Some(ORGANIZATION_TENANT_TYPE) {
                org = Some(tenant.id.0);
                break;
            }
            let Some(parent) = tenant.parent_id.map(|p| p.0) else {
                break;
            };
            if parent == ROOT {
                org = Some(tenant.id.0);
                break;
            }
            tenant = self
                .am
                .get_tenant(ctx, parent)
                .await
                .map_err(|e| ScopeError::Unresolved(scope, e.to_string()))?;
        }
        if let Ok(mut o) = self.orgs.lock() {
            o.insert(scope, org);
        }
        Ok(org)
    }
}

/// The platform's root tenant: an organization is one of its children.
const ROOT: Uuid = Uuid::from_u128(1);

/// The organization `tenant` belongs to (itself, for an organization or the
/// root): where its records live in the domain model, whichever tenant the
/// caller's token names. Cached: a tenant does not change organization.
pub async fn org_of(
    am: &dyn account_management_sdk::AccountManagementClient,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Uuid {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<Uuid, Uuid>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(org) = cache.lock().ok().and_then(|c| c.get(&tenant).copied()) {
        return org;
    }
    let mut at = tenant;
    for _ in 0..16 {
        if at == ROOT {
            break;
        }
        match am.get_tenant(ctx, at).await {
            Ok(t) => match t.parent_id.map(|p| p.0) {
                Some(parent) if parent != ROOT => at = parent,
                _ => break,
            },
            // Unreadable: the tenant itself, which is what the caller named.
            Err(_) => return tenant,
        }
    }
    if let Ok(mut c) = cache.lock() {
        c.insert(tenant, at);
    }
    at
}

/// The caller acting in the organization `tenant` belongs to -- for a gear's
/// records, which live in that organization's model. The gear has already
/// decided the caller may touch them; the domain-object PDP asks again there.
/// The core's own, as [`acting_in`] is.
pub async fn in_org_of(
    am: &dyn account_management_sdk::AccountManagementClient,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> SecurityContext {
    let org = org_of(am, ctx, tenant).await;
    if org == ctx.subject_tenant_id() {
        return ctx.clone();
    }
    acting_in(ctx, org).unwrap_or_else(|_| ctx.clone())
}

/// The core's check, published on the ClientHub for the kits
/// ([`TenantReach`], ADR-0079 Amendment 3): the one place a kit's proof that
/// its caller reaches a tenant is made. Reached is read as the caller
/// through account-management, under the PDP's tenant rule and the caller's
/// memberships, as [`ScopeOrgs`] reads it for the core's gears.
pub struct CoreReach {
    orgs: ScopeOrgs,
    am: Arc<dyn account_management_sdk::AccountManagementClient>,
    /// Where studio-user's authority is resolved, per use, for the
    /// platform's root ([`TenantReach::reach_platform`]); `None`: nobody
    /// reaches the root that way.
    hub: Option<Arc<toolkit::client_hub::ClientHub>>,
}

impl CoreReach {
    pub fn new(am: Arc<dyn account_management_sdk::AccountManagementClient>) -> Self {
        Self {
            orgs: ScopeOrgs::new(Arc::clone(&am)),
            am,
            hub: None,
        }
    }

    /// The same check, answering the platform's root for a platform
    /// administrator as studio-user on `hub` tells one.
    pub fn with_platform(mut self, hub: Arc<toolkit::client_hub::ClientHub>) -> Self {
        self.hub = Some(hub);
        self
    }
}

/// The Studio person `ctx`'s subject is, as studio-user on `hub` resolves
/// it (`PersonResolver::resolve_caller`); the token's subject without
/// studio-user, or when it cannot say.
async fn person_of(hub: Option<&toolkit::client_hub::ClientHub>, ctx: &SecurityContext) -> String {
    let resolver = hub.and_then(|hub| {
        hub.get_scoped::<dyn studio_kit_ports::org::PersonResolver>(
            &toolkit::client_hub::ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
        )
        .ok()
    });
    match resolver {
        Some(people) => people
            .resolve_caller(ctx)
            .await
            .unwrap_or_else(|_| ctx.subject_id().to_string()),
        None => ctx.subject_id().to_string(),
    }
}

/// Whether `ctx`'s subject is a platform administrator, as studio-user on
/// `hub` answers it (`OrgAuthority::may_administer_platform`): nobody
/// without studio-user.
async fn platform_administrator(
    hub: Option<&toolkit::client_hub::ClientHub>,
    ctx: &SecurityContext,
) -> bool {
    let Some(hub) = hub else {
        return false;
    };
    match hub.get_scoped::<dyn studio_kit_ports::org::OrgAuthority>(
        &toolkit::client_hub::ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
    ) {
        Ok(authority) => authority.may_administer_platform(ctx).await,
        Err(_) => false,
    }
}

fn vouched(ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
    Reached::vouch(voucher(), ctx, tenant).map_err(|e| NotReached::Unavailable(e.to_string()))
}

impl CoreReach {
    /// The person `asker` in `tenant`, as a signed-in person's context is,
    /// once their own read of it passes (their memberships, not a worker's
    /// home); refused otherwise.
    async fn person_in(&self, asker: Uuid, tenant: Uuid) -> Result<SecurityContext, NotReached> {
        let person = SecurityContext::builder()
            .subject_id(asker)
            .subject_type("user")
            .subject_tenant_id(tenant)
            .token_scopes(vec!["*".to_owned()])
            .build()
            .map_err(|e| NotReached::Unavailable(e.to_string()))?;
        if self.am.get_tenant(&person, tenant).await.is_err() {
            return Err(NotReached::Refused(tenant));
        }
        Ok(person)
    }

    /// `tenant` for a run nobody asked for, other than its own. A run a
    /// schedule fired or handed on ([`RunReach::kept_for`]) reaches the
    /// tenant its schedule is kept for and the ones under it (that
    /// organization's workspaces and projects, which its maker reached when
    /// the schedule was ensured on the organization's proof), as the schedule
    /// itself (its home's caller); no other tenant. The schedule is kept for
    /// the run's own tenant, or for one under the root, where the scheduler
    /// files what it fires. The root's own schedule reaches the root only;
    /// any other run nobody asked for, nothing but its own tenant.
    async fn reach_for_schedule(
        &self,
        run: &RunReach,
        tenant: Uuid,
    ) -> Result<Reached, NotReached> {
        let root = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
        let home = run.home().tenant();
        let Some(kept_for) = run
            .kept_for()
            .filter(|k| *k == home || home == root)
            .filter(|k| *k != root)
        else {
            return Err(NotReached::Refused(tenant));
        };
        if tenant != kept_for {
            match crate::organizations::kit_records::at_or_under(self.am.as_ref(), tenant, kept_for)
                .await
            {
                Ok(true) => {}
                Ok(false) => return Err(NotReached::Refused(tenant)),
                Err(e) => return Err(NotReached::Unavailable(format!("{e:#}"))),
            }
        }
        vouched(run.home().caller(), tenant)
    }
}

#[async_trait::async_trait]
impl TenantReach for CoreReach {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        if !self.orgs.reaches(ctx, tenant).await {
            return Err(NotReached::Refused(tenant));
        }
        vouched(ctx, tenant)
    }

    async fn reach_organization_of(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached> {
        // The scope read as the caller first, every time (cached a short
        // while): the organization above it is then only looked up.
        if !self.orgs.reaches(ctx, scope).await {
            return Err(NotReached::Refused(scope));
        }
        match self.orgs.organization(ctx, scope).await {
            Ok(Some(org)) => vouched(ctx, org),
            // Under no organization (the platform's root): the scope itself.
            Ok(None) => vouched(ctx, scope),
            Err(ScopeError::NotReached(scope)) => Err(NotReached::Refused(scope)),
            Err(e) => Err(NotReached::Unavailable(e.to_string())),
        }
    }

    async fn reach_for_run(&self, run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        if tenant == run.home().tenant() {
            return Ok(run.home().clone());
        }
        // Another tenant than the run's: only one the person who asked for
        // the run reaches now, read as that person (their memberships, not
        // the worker's home), and then the run's worker acting there.
        let Some(asker) = run.asked_by() else {
            return self.reach_for_schedule(run, tenant).await;
        };
        self.person_in(asker, tenant).await?;
        vouched(run.home().caller(), tenant)
    }

    async fn reach_asker(&self, run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        // The person the queue recorded, read in the tenant as themselves
        // now: removed since they asked, the run acts for nobody.
        let Some(asker) = run.asked_by() else {
            return Err(NotReached::Refused(tenant));
        };
        let person = self.person_in(asker, tenant).await?;
        vouched(&person, tenant)
    }

    async fn as_gear(
        &self,
        within: &Reached,
        gear: &str,
        tenant: Uuid,
    ) -> Result<SecurityContext, NotReached> {
        // A kit's gear only, on its own subject, in the tenant the proof
        // reached or one under it: never a tenant its caller does not reach.
        // The platform's root only on a proof of the root (a platform
        // administrator's): what every organization reads there is read as
        // the gear's reader (`as_gear_reading_root`), which writes nothing.
        use crate::organizations::kit_records;
        if !kit_records::kit_gear(gear) {
            return Err(NotReached::Refused(tenant));
        }
        if tenant == studio_kit_ports::connectors::PLATFORM_ROOT_TENANT && within.tenant() != tenant
        {
            return Err(NotReached::Refused(tenant));
        }
        match kit_records::at_or_under(self.am.as_ref(), tenant, within.tenant()).await {
            Ok(true) => {}
            Ok(false) => return Err(NotReached::Refused(tenant)),
            Err(e) => return Err(NotReached::Unavailable(format!("{e:#}"))),
        }
        kit_records::gear_context(gear, tenant)
            .map_err(|e| NotReached::Unavailable(format!("{e:#}")))
    }

    async fn as_gear_reading_root(
        &self,
        within: &Reached,
        gear: &str,
    ) -> Result<SecurityContext, NotReached> {
        // The platform's tier, which every organization reads (ADR-0042 §1),
        // for any caller the core proved somewhere; read as the gear's
        // reader of the root, which the core's stores refuse any write.
        use crate::organizations::kit_records;
        let _ = within;
        let root = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
        if !kit_records::kit_gear(gear) {
            return Err(NotReached::Refused(root));
        }
        kit_records::root_reader_context(gear)
            .map_err(|e| NotReached::Unavailable(format!("{e:#}")))
    }

    async fn reach_platform(&self, ctx: &SecurityContext) -> Result<Reached, NotReached> {
        // The root's own records and connections, for a platform
        // administrator only: studio-user's answer, never a membership the
        // PDP reads, and never a role a kit keeps.
        let root = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
        if !platform_administrator(self.hub.as_deref(), ctx).await {
            return Err(NotReached::Refused(root));
        }
        vouched(ctx, root)
    }

    async fn contribute_to_platform(
        &self,
        ctx: &SecurityContext,
    ) -> Result<PlatformContribution, NotReached> {
        // A platform administrator, or a person the core's own list names
        // (written for a platform administrator only); never a kit's list.
        let admin = platform_administrator(self.hub.as_deref(), ctx).await;
        let (named, person) = if admin {
            (Vec::new(), String::new())
        } else {
            let named = crate::organizations::platform_contributors::read(&self.am)
                .await
                .map_err(|e| NotReached::Unavailable(format!("{e:#}")))?;
            (named, person_of(self.hub.as_deref(), ctx).await)
        };
        if !crate::organizations::platform_contributors::admitted(admin, &named, &person) {
            return Err(NotReached::Refused(
                studio_kit_ports::connectors::PLATFORM_ROOT_TENANT,
            ));
        }
        Ok(PlatformContribution::vouch(voucher(), ctx))
    }

    async fn platform_contributors(&self) -> Result<Vec<String>, NotReached> {
        crate::organizations::platform_contributors::read(&self.am)
            .await
            .map_err(|e| NotReached::Unavailable(format!("{e:#}")))
    }

    async fn set_platform_contributors(
        &self,
        ctx: &SecurityContext,
        people: &[String],
    ) -> Result<(), NotReached> {
        if !platform_administrator(self.hub.as_deref(), ctx).await {
            return Err(NotReached::Refused(
                studio_kit_ports::connectors::PLATFORM_ROOT_TENANT,
            ));
        }
        crate::organizations::platform_contributors::write(&self.am, people)
            .await
            .map_err(|e| NotReached::Unavailable(format!("{e:#}")))
    }

    async fn answer_approval(
        &self,
        ctx: &SecurityContext,
        kind: &str,
        organization: Uuid,
        key: &str,
    ) -> Result<studio_kit_ports::reach::ApprovalAnswer, NotReached> {
        // A kind a switched-on kit's platform privilege answers; its holder,
        // a platform administrator or a person the core's own list names
        // (written for a platform administrator only), never a kit's list;
        // and a request the core holds open.
        use crate::organizations::platform_contributors;
        let root = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
        let Some(privilege) = platform_contributors::answering(kind) else {
            return Err(NotReached::Refused(root));
        };
        if !platform_administrator(self.hub.as_deref(), ctx).await {
            let named = platform_contributors::read(&self.am)
                .await
                .map_err(|e| NotReached::Unavailable(format!("{e:#}")))?;
            let person = person_of(self.hub.as_deref(), ctx).await;
            if !platform_contributors::admitted(false, &named, &person) {
                return Err(NotReached::Refused(root));
            }
        }
        if organization == root || !self.approval_open(kind, organization, key).await? {
            return Err(NotReached::Refused(organization));
        }
        Ok(studio_kit_ports::reach::ApprovalAnswer::vouch(
            voucher(),
            ctx,
            privilege.id,
            kind,
            organization,
            key,
        ))
    }

    async fn reach_answering(
        &self,
        answer: &studio_kit_ports::reach::ApprovalAnswer,
        gear: &str,
        tenant: Uuid,
    ) -> Result<Reached, NotReached> {
        // The answering kit's own gear, as itself, in the organization that
        // asked or a tenant under it, while the request is open: never the
        // caller, and never the platform's root.
        let root = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
        let organization = answer.organization();
        let declared_by = crate::organizations::platform_contributors::answering(answer.kind())
            .filter(|p| p.id == answer.privilege())
            .map(|p| p.kit);
        let gear_of = inventory::iter::<studio_kit_ports::composition::KitGear>
            .into_iter()
            .find(|g| g.gear == gear)
            .map(|g| g.kit);
        if tenant == root || declared_by.is_none() || gear_of != declared_by {
            return Err(NotReached::Refused(tenant));
        }
        if tenant != organization {
            match crate::organizations::kit_records::at_or_under(
                self.am.as_ref(),
                tenant,
                organization,
            )
            .await
            {
                Ok(true) => {}
                Ok(false) => return Err(NotReached::Refused(tenant)),
                Err(e) => return Err(NotReached::Unavailable(format!("{e:#}"))),
            }
        }
        if !self
            .approval_open(answer.kind(), organization, answer.key())
            .await?
        {
            return Err(NotReached::Refused(organization));
        }
        let acting = crate::organizations::kit_records::gear_context(gear, tenant)
            .map_err(|e| NotReached::Unavailable(format!("{e:#}")))?;
        vouched(&acting, tenant)
    }
}

impl CoreReach {
    /// Whether the platform's approval queue holds `organization`'s request
    /// of `kind` for `key` open, as the core keeps it (the domain model on
    /// the hub); none without the model.
    async fn approval_open(
        &self,
        kind: &str,
        organization: Uuid,
        key: &str,
    ) -> Result<bool, NotReached> {
        let Some(objects) = self.hub.as_deref().and_then(|hub| {
            hub.get::<dyn crate::domain_model::port::DomainObjects>()
                .ok()
        }) else {
            return Ok(false);
        };
        crate::domain_model::port::approval_open(objects.as_ref(), kind, organization, key)
            .await
            .map_err(|e| NotReached::Unavailable(format!("{e:#}")))
    }
}

/// The context a request works in, given the organization it names.
pub async fn resolve(
    access: &dyn WorkspaceAccess,
    ctx: &SecurityContext,
    org: Option<Uuid>,
) -> Result<SecurityContext, CanonicalError> {
    let Some(org) = org.filter(|o| *o != ctx.subject_tenant_id()) else {
        return Ok(ctx.clone());
    };
    if !access.may_reach(ctx, org).await {
        return Err(OrganizationScopeError::not_found(format!(
            "there is no organization {org} for this caller"
        ))
        .with_resource(org.to_string())
        .create());
    }
    acting_in(ctx, org).map_err(|e| CanonicalError::internal(e.to_string()).create())
}

/// [`resolve`] for a tenant the request names, as the kits' proof that the
/// caller reaches it ([`Reached`]): what the kit runtime's project access
/// answers a kit's route. Read as the caller every time, the caller's home
/// too: a home counts only where the PDP lets the caller read it.
pub async fn resolve_reached(
    access: &dyn WorkspaceAccess,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Result<Reached, CanonicalError> {
    if !access.may_reach(ctx, tenant).await {
        return Err(OrganizationScopeError::not_found(format!(
            "there is no organization {tenant} for this caller"
        ))
        .with_resource(tenant.to_string())
        .create());
    }
    Reached::vouch(voucher(), ctx, tenant)
        .map_err(|e| CanonicalError::internal(e.to_string()).create())
}

/// The caller's context in the organization the request names.
pub struct OrgCtx(pub SecurityContext);

impl<S: Send + Sync> FromRequestParts<S> for OrgCtx {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ctx = parts
            .extensions
            .get::<SecurityContext>()
            .cloned()
            .ok_or_else(|| {
                CanonicalError::internal("no security context on an authenticated route")
                    .create()
                    .into_response()
            })?;
        let Query(q) = Query::<OrganizationQuery>::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        if q.organization_id.is_none() {
            return Ok(Self(ctx));
        }
        let access = parts
            .extensions
            .get::<OrgAccess>()
            .cloned()
            .ok_or_else(|| {
                CanonicalError::internal("this gear does not resolve organizations")
                    .create()
                    .into_response()
            })?;
        resolve(access.0.as_ref(), &ctx, q.organization_id)
            .await
            .map(Self)
            .map_err(IntoResponse::into_response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Reach(Vec<Uuid>);

    #[async_trait::async_trait]
    impl WorkspaceAccess for Reach {
        async fn may_reach(&self, _ctx: &SecurityContext, id: Uuid) -> bool {
            self.0.contains(&id)
        }
    }

    fn caller(home: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0x46ac))
            .subject_type("user")
            .subject_tenant_id(Uuid::from_u128(home))
            .token_scopes(vec!["studio".into()])
            .bearer_token("t0ken".to_string())
            .build()
            .unwrap()
    }

    /// Answers from a list that can change, counting the reads.
    struct Counted(std::sync::Mutex<(Vec<Uuid>, usize)>);

    #[async_trait::async_trait]
    impl WorkspaceAccess for Counted {
        async fn may_reach(&self, _ctx: &SecurityContext, id: Uuid) -> bool {
            let mut held = self.0.lock().unwrap();
            held.1 += 1;
            held.0.contains(&id)
        }
    }

    #[tokio::test]
    async fn a_yes_is_kept_per_caller_and_a_no_is_asked_again() {
        let org = Uuid::from_u128(0xc31d);
        let inner = Arc::new(Counted(std::sync::Mutex::new((vec![org], 0))));
        let kept = KeptReach::new(inner.clone());
        assert!(kept.may_reach(&caller(1), org).await);
        assert!(kept.may_reach(&caller(1), org).await);
        assert_eq!(inner.0.lock().unwrap().1, 1, "the second yes is kept");
        // Another caller is asked for itself.
        assert!(kept.may_reach(&caller(2), org).await);
        assert_eq!(inner.0.lock().unwrap().1, 2);
        // A no is never kept: once granted, the next request reaches.
        let other = Uuid::from_u128(0xc31e);
        assert!(!kept.may_reach(&caller(1), other).await);
        inner.0.lock().unwrap().0.push(other);
        assert!(kept.may_reach(&caller(1), other).await);
    }

    #[test]
    fn acting_in_an_organization_is_the_same_caller_in_its_tenant() {
        let c = caller(1);
        let org = Uuid::from_u128(0xc31d);
        let acting = acting_in(&c, org).unwrap();
        assert_eq!(acting.subject_tenant_id(), org);
        assert_eq!(acting.subject_id(), c.subject_id());
        assert_eq!(acting.subject_type(), Some("user"));
        assert_eq!(acting.token_scopes(), c.token_scopes());
        assert!(acting.bearer_token().is_some());
    }

    /// What Dev showed: a platform administrator (home = the root) working in
    /// Constructor Fabric.
    #[tokio::test]
    async fn a_request_works_in_the_organization_it_names_when_the_caller_reaches_it() {
        let admin = caller(1);
        let org = Uuid::from_u128(0xc31d);
        let access = Reach(vec![org]);
        let named = resolve(&access, &admin, Some(org)).await.unwrap();
        assert_eq!(named.subject_tenant_id(), org);
        // Not named, or named as home: the caller's own context.
        let home = resolve(&access, &admin, None).await.unwrap();
        assert_eq!(home.subject_tenant_id(), admin.subject_tenant_id());
        let same = resolve(&Reach(vec![]), &admin, Some(admin.subject_tenant_id()))
            .await
            .unwrap();
        assert_eq!(same.subject_tenant_id(), admin.subject_tenant_id());
        // Out of reach: refused.
        assert!(
            resolve(&access, &admin, Some(Uuid::from_u128(0xbad)))
                .await
                .is_err()
        );
    }

    /// The kits' proof is made where the core's check passes, and only
    /// there: a kit's route learns nothing of a tenant out of reach.
    #[tokio::test]
    async fn the_kits_proof_is_made_for_a_tenant_the_caller_reaches_and_no_other() {
        let admin = caller(1);
        let project = Uuid::from_u128(0x9e7);
        let access = Reach(vec![project]);
        let reached = resolve_reached(&access, &admin, project).await.unwrap();
        assert_eq!(reached.tenant(), project);
        assert_eq!(reached.acting().subject_tenant_id(), project);
        assert_eq!(
            reached.caller().subject_tenant_id(),
            admin.subject_tenant_id()
        );
        // Its own home is read as the caller too, and is the caller itself.
        let home = resolve_reached(
            &Reach(vec![admin.subject_tenant_id()]),
            &admin,
            admin.subject_tenant_id(),
        )
        .await
        .unwrap();
        assert_eq!(home.acting().subject_tenant_id(), admin.subject_tenant_id());
        assert!(
            resolve_reached(&Reach(vec![]), &admin, admin.subject_tenant_id())
                .await
                .is_err()
        );
        assert!(
            resolve_reached(&access, &admin, Uuid::from_u128(0xbad))
                .await
                .is_err()
        );
    }

    /// studio-user's authority, naming subject 7 the platform's
    /// administrator.
    struct Platform;

    #[async_trait::async_trait]
    impl studio_kit_ports::org::OrgAuthority for Platform {
        async fn may_administer(&self, _: &SecurityContext, _: Uuid, _: &str) -> bool {
            true
        }

        async fn may_dispose(&self, _: &SecurityContext, _: Uuid) -> bool {
            true
        }

        async fn may_administer_platform(&self, ctx: &SecurityContext) -> bool {
            ctx.subject_id() == Uuid::from_u128(7)
        }
    }

    /// The platform's root is reached by a platform administrator, from any
    /// home, and by nobody else: not an organization's administrator, and
    /// nobody at all without studio-user.
    #[tokio::test]
    async fn only_a_platform_administrator_reaches_the_root() {
        let hub = toolkit::client_hub::ClientHub::new();
        hub.register_scoped::<dyn studio_kit_ports::org::OrgAuthority>(
            toolkit::client_hub::ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
            Arc::new(Platform),
        );
        let admin = SecurityContext::builder()
            .subject_id(Uuid::from_u128(7))
            .subject_tenant_id(Uuid::from_u128(0x0a6))
            .build()
            .unwrap();
        assert!(platform_administrator(Some(&hub), &admin).await);
        assert!(!platform_administrator(Some(&hub), &caller(1)).await);
        assert!(!platform_administrator(None, &admin).await);
    }

    #[test]
    fn the_core_holds_the_one_voucher() {
        let ours = voucher();
        assert!(std::ptr::eq(ours, voucher()), "the same one, every time");
        assert!(
            Voucher::take().is_none(),
            "nothing else in the process gets it"
        );
    }
}

#[cfg(test)]
#[path = "org_scope_gear_tests.rs"]
mod gear_tests;
