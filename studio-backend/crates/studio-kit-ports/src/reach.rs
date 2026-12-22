//! The reachability proof (ADR-0079 Amendment 3): what a port that acts in a
//! tenant takes instead of a bare tenant id.
//!
//! A [`Reached`] says that a subject reaches one tenant (an organization, a
//! workspace, a project): the core read the tenant as that subject, through
//! the PDP and the subject's memberships, before it made the value. It
//! carries the subject as the request had it and the same subject acting in
//! that tenant ([`Reached::acting`]), which is what a read or write there is
//! made as. A kit gets one from the core's check, published on the ClientHub
//! ([`TenantReach`], or [`reach`] and [`reach_organization_of`] over it), and
//! hands it to the ports that act in a tenant: the organization directory,
//! the people of an organization, an organization's Git space, the project a
//! kit creates, a kit's state in a project.
//!
//! Only the core makes one. Making a proof takes the [`Voucher`], and there is
//! one voucher in a process: the core takes it when it starts, before any
//! gear does ([`Voucher::take`]). A proof has no public field, no `Default`
//! and no `Deserialize`, so a kit's code cannot write one; it can only pass on
//! a proof the core gave it. A background run gets its tenant's proof from the
//! core's task queue ([`RunReach`], in [`crate::tasks::TaskContext::reach`]).
//!
//! The proof is a contract between linked code, not a sandbox: a kit linked
//! into Studio is reviewed code that could build any `SecurityContext`. What
//! the proof removes is the port that trusts a kit's id: every such port now
//! answers for what the core checked, and a kit that never forges a context
//! cannot reach past its caller through one.

use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::{SecurityContext, SecurityContextBuildError};
use uuid::Uuid;

/// The right to make a proof ([`Reached::vouch`], [`RunReach::vouch`],
/// [`crate::runtime::KitScope::new`]). One per process, taken by the core
/// before any gear starts.
#[derive(Debug)]
pub struct Voucher {
    _sealed: (),
}

static VOUCHER: Voucher = Voucher { _sealed: () };
static TAKEN: AtomicBool = AtomicBool::new(false);

impl Voucher {
    /// The process's one voucher, the first time this is called; `None`
    /// every time after. The core takes it as it starts and fails to start
    /// when it finds it taken. A test binary takes it once and keeps it.
    pub fn take() -> Option<&'static Voucher> {
        if TAKEN.swap(true, Ordering::SeqCst) {
            None
        } else {
            Some(&VOUCHER)
        }
    }
}

/// The caller, acting in `tenant`: the same subject, token and scopes, with
/// `tenant` as the tenant everything downstream reads and writes in. The
/// caller's own context when that is its home already.
fn acting_in(
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Result<SecurityContext, SecurityContextBuildError> {
    if ctx.subject_tenant_id() == tenant {
        return Ok(ctx.clone());
    }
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

/// A subject reaches a tenant: the core checked it, and only the core makes
/// one. See the module's note.
#[derive(Debug, Clone)]
pub struct Reached {
    caller: SecurityContext,
    tenant: Uuid,
    acting: SecurityContext,
}

impl Reached {
    /// The core's word that `caller` reaches `tenant`, said after it checked.
    pub fn vouch(
        voucher: &Voucher,
        caller: &SecurityContext,
        tenant: Uuid,
    ) -> Result<Self, SecurityContextBuildError> {
        let _ = voucher;
        Ok(Self {
            caller: caller.clone(),
            tenant,
            acting: acting_in(caller, tenant)?,
        })
    }

    /// The tenant reached: an organization, a workspace or a project.
    pub fn tenant(&self) -> Uuid {
        self.tenant
    }

    /// The subject as the request (or the run) had it.
    pub fn caller(&self) -> &SecurityContext {
        &self.caller
    }

    /// The subject acting in [`Self::tenant`]: what a read or write there is
    /// made as.
    pub fn acting(&self) -> &SecurityContext {
        &self.acting
    }
}

/// The core's word that a person may contribute to the platform's gear
/// repositories (ADR-0042 §4): a platform administrator, or a person a
/// platform administrator named for it
/// ([`TenantReach::set_platform_contributors`]). Narrower than a proof of the
/// root: it opens one of the platform's gear repositories
/// (`repositories::Repositories::open_platform_gear_repository`) and nothing
/// else there. Made by the core only, with the process's [`Voucher`].
#[derive(Debug, Clone)]
pub struct PlatformContribution {
    caller: SecurityContext,
}

impl PlatformContribution {
    /// The core's word for `caller`.
    pub fn vouch(voucher: &Voucher, caller: &SecurityContext) -> Self {
        let _ = voucher;
        Self {
            caller: caller.clone(),
        }
    }

    /// The person contributing, as the request had them.
    pub fn caller(&self) -> &SecurityContext {
        &self.caller
    }
}

/// The core's word that the caller answers one open request of the
/// platform's approval queue (`objects::APPROVAL_REQUEST`): the request of
/// `kind` for `key` that `organization` asked, as the core holds it, on a
/// platform privilege a switched-on kit declared for that kind
/// (`access::PlatformPrivilege`), which the caller holds: a platform
/// administrator, or a person a platform administrator named
/// ([`TenantReach::set_platform_contributors`]). Narrower than a proof of the
/// organization: the caller does not reach it by this, and it is no proof of
/// the platform's root. What the answer reads and writes in the organization
/// is the kit gear's, as itself ([`TenantReach::reach_answering`]), and the
/// core takes the request out of the queue
/// (`objects::OrgObjects::close_answered`). Made by the core only
/// ([`TenantReach::answer_approval`]), with the process's [`Voucher`].
#[derive(Debug, Clone)]
pub struct ApprovalAnswer {
    caller: SecurityContext,
    privilege: String,
    kind: String,
    organization: Uuid,
    key: String,
}

impl ApprovalAnswer {
    /// The core's word for `caller`, answering `organization`'s request of
    /// `kind` for `key` on `privilege`.
    pub fn vouch(
        voucher: &Voucher,
        caller: &SecurityContext,
        privilege: &str,
        kind: &str,
        organization: Uuid,
        key: &str,
    ) -> Self {
        let _ = voucher;
        Self {
            caller: caller.clone(),
            privilege: privilege.to_owned(),
            kind: kind.to_owned(),
            organization,
            key: key.to_owned(),
        }
    }

    /// The person answering, as the request had them.
    pub fn caller(&self) -> &SecurityContext {
        &self.caller
    }

    /// The platform privilege they answer on.
    pub fn privilege(&self) -> &str {
        &self.privilege
    }

    /// The request's kind.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The organization that asked.
    pub fn organization(&self) -> Uuid {
        self.organization
    }

    /// What the request is about, as the organization asked it.
    pub fn key(&self) -> &str {
        &self.key
    }
}

/// What the core vouches for a background run (`studio-tasks`): the run's
/// tenant, which the run's worker acts in, and the person who asked for the
/// run, whom [`TenantReach::reach_for_run`] checks again for any other
/// tenant. Made by the core's dispatcher only.
#[derive(Debug, Clone)]
pub struct RunReach {
    home: Reached,
    asked_by: Option<Uuid>,
    kept_for: Option<Uuid>,
}

impl RunReach {
    /// The core's word for a run: `home`, its tenant reached by its worker,
    /// and the subject who asked for it (`None` for a run nobody asked for).
    pub fn vouch(voucher: &Voucher, home: Reached, asked_by: Option<Uuid>) -> Self {
        let _ = voucher;
        Self {
            home,
            asked_by,
            kept_for: None,
        }
    }

    /// The core's word for a run a schedule fired or handed on, which nobody
    /// asked for: `home`, the run's own tenant reached as the schedule
    /// itself, and `kept_for`, the tenant the schedule is kept for
    /// (`tasks::SCHEDULE_TENANT_KEY`): such a run is handed to it and to the
    /// tenants under it, and to no other ([`TenantReach::reach_for_run`]).
    /// What it queues on its proofs is the schedule's too.
    pub fn vouch_scheduled(voucher: &Voucher, home: Reached, kept_for: Uuid) -> Self {
        let _ = voucher;
        Self {
            home,
            asked_by: None,
            kept_for: Some(kept_for),
        }
    }

    /// The tenant the schedule that fired this run (or handed it on) is
    /// kept for, when a schedule did.
    pub fn kept_for(&self) -> Option<Uuid> {
        self.kept_for
    }

    /// The run's tenant, as its worker reaches it.
    pub fn home(&self) -> &Reached {
        &self.home
    }

    /// The subject who asked for the run, when a person did.
    pub fn asked_by(&self) -> Option<Uuid> {
        self.asked_by
    }
}

/// Why no proof was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotReached {
    /// The subject does not reach the tenant, or there is no such tenant:
    /// one answer, so a caller learns nothing about a tenant not theirs
    /// (a 404).
    Refused(Uuid),
    /// Whether it does could not be told now (the core's check is not
    /// running, or a read failed): try again.
    Unavailable(String),
}

impl std::fmt::Display for NotReached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(tenant) => write!(f, "{tenant} is not reached by this caller"),
            Self::Unavailable(why) => write!(f, "whether the caller reaches it is unknown: {why}"),
        }
    }
}

impl std::error::Error for NotReached {}

/// The core's check, the one place a [`Reached`] comes from. Published on the
/// ClientHub by the core's studio-organizations
/// (`hub.get::<dyn TenantReach>()`), resolved per use.
#[async_trait]
pub trait TenantReach: Send + Sync + 'static {
    /// `tenant`, read as `ctx` (the PDP's tenant rule and `ctx`'s
    /// memberships): the proof that `ctx` reaches it.
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached>;

    /// The organization `scope` (a project, a workspace, an organization) is
    /// or hangs under, once `ctx` is shown to reach `scope`: the proof for
    /// that organization, where a project's records live in its model
    /// (ADR-0066 §8a). A scope under no organization answers for itself.
    async fn reach_organization_of(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached>;

    /// `tenant` for a background run: once the person who asked for `run`
    /// is shown to reach it now, the run's worker acting there. Its own
    /// tenant answers [`RunReach::home`]; a run nobody asked for reaches
    /// nothing else, but a scheduled run the tenant its schedule is kept for
    /// and the ones under it (an organization's workspaces and projects,
    /// [`RunReach::kept_for`]), as the schedule itself.
    async fn reach_for_run(&self, run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached>;

    /// `tenant` for the person who asked for `run`, as that person: the
    /// proof's caller and `acting` are the person, not the run's worker
    /// (ADR-0079 Amendment 3, "A run acting as the person who asked"). What
    /// a run reads that only its person may, such as their own sign-in. The
    /// person is the subject the core recorded when it queued the run
    /// ([`RunReach::asked_by`]), never one a kit names, and the core reads
    /// `tenant` as that person again now: a run nobody asked for, or whose
    /// person no longer reaches `tenant`, is refused. Provided as refused.
    async fn reach_asker(&self, run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        let _ = run;
        Err(NotReached::Refused(tenant))
    }

    /// The platform's root tenant ([`crate::connectors::PLATFORM_ROOT_TENANT`])
    /// for a platform administrator (the core's studio-user answers who is
    /// one, [`crate::org::OrgAuthority::may_administer_platform`]): the same
    /// subject acting there, wherever its token's home is. What a kit's gear
    /// acts in for the platform's own records and connections -- the
    /// platform's catalogue, a contribution into the platform's gear
    /// repositories (ADR-0042 §4). Nobody else reaches the root this way: an
    /// organization's member, or a role a kit keeps, does not. Provided as
    /// refused, so a check written before it still builds and admits nobody.
    async fn reach_platform(&self, ctx: &SecurityContext) -> Result<Reached, NotReached> {
        let _ = ctx;
        Err(NotReached::Refused(crate::connectors::PLATFORM_ROOT_TENANT))
    }

    /// Kit gear `gear` acting as itself, on its own authority rather than
    /// its caller's, in `tenant`: the tenant `within` proves, or one under it
    /// (a project of the organization proven). What a kit's gear reads and
    /// writes there once its own rules decided its caller may -- the shared
    /// connection an environment deploys with, a secret it keeps for an
    /// environment -- where a caller's own context would be refused. The core
    /// makes it, for a kit's gear (`composition::KitGear`) only, as a service
    /// subject of that gear's own (so an audit says which gear acted); a
    /// kit's crate builds no context of its own. Its documents go through
    /// [`crate::records::KitRecords`] instead. The platform's root is
    /// admitted only on a proof of the root itself (a platform
    /// administrator's, [`Self::reach_platform`]); what every organization
    /// reads there is read through [`Self::as_gear_reading_root`]. Provided
    /// as refused.
    async fn as_gear(
        &self,
        within: &Reached,
        gear: &str,
        tenant: Uuid,
    ) -> Result<SecurityContext, NotReached> {
        let _ = (within, gear);
        Err(NotReached::Refused(tenant))
    }

    /// Kit gear `gear` reading the platform's root as itself, for the
    /// platform's tier, which every organization reads (ADR-0042 §1), on any
    /// proof of its caller (`within`). A reading identity, not
    /// [`Self::as_gear`]'s: a subject the core makes for reading the root
    /// only, which the core's stores refuse to write as (the catalogue
    /// graph's stores, a domain object's write). Writing the platform's tier
    /// takes a platform administrator's proof ([`Self::reach_platform`]). The
    /// core makes it for a kit's gear only. Provided as refused.
    async fn as_gear_reading_root(
        &self,
        within: &Reached,
        gear: &str,
    ) -> Result<SecurityContext, NotReached> {
        let _ = (within, gear);
        Err(NotReached::Refused(crate::connectors::PLATFORM_ROOT_TENANT))
    }

    /// May `ctx`'s subject contribute to the platform's gear repositories?
    /// A platform administrator, or a person the core's own list names
    /// ([`Self::set_platform_contributors`]); never a list a kit keeps.
    /// Provided as refused.
    async fn contribute_to_platform(
        &self,
        ctx: &SecurityContext,
    ) -> Result<PlatformContribution, NotReached> {
        let _ = ctx;
        Err(NotReached::Refused(crate::connectors::PLATFORM_ROOT_TENANT))
    }

    /// The people the platform named to contribute to its gear repositories
    /// (the gear curators of ADR-0042 §4), by their Studio person id
    /// (`org::PersonResolver::resolve_caller`). Provided as none.
    async fn platform_contributors(&self) -> Result<Vec<String>, NotReached> {
        Ok(Vec::new())
    }

    /// Name them, replacing the list: a platform administrator only, and
    /// anybody else is refused with nothing written. Provided as refused.
    async fn set_platform_contributors(
        &self,
        ctx: &SecurityContext,
        people: &[String],
    ) -> Result<(), NotReached> {
        let _ = (ctx, people);
        Err(NotReached::Refused(crate::connectors::PLATFORM_ROOT_TENANT))
    }

    /// May `ctx`'s subject answer the open request of `kind` for `key` that
    /// `organization` asked (ADR-0042 §4's curators answering an
    /// organization's publication request)? Only a kind a switched-on kit's
    /// platform privilege answers (`access::PlatformPrivilege`); only its
    /// holder, a platform administrator or a person a platform administrator
    /// named ([`Self::set_platform_contributors`]), never a list a kit
    /// keeps; and only while the core holds the request open in the
    /// platform's approval queue. A caller who may not is refused with the
    /// platform's root (`NotReached::Refused`), a request that is not open
    /// with the organization. Provided as refused.
    async fn answer_approval(
        &self,
        ctx: &SecurityContext,
        kind: &str,
        organization: Uuid,
        key: &str,
    ) -> Result<ApprovalAnswer, NotReached> {
        let _ = (ctx, kind, key);
        Err(NotReached::Refused(organization))
    }

    /// The kit gear `gear`, as itself, proven in `tenant` for the answer
    /// `answer`: the organization that asked, or a tenant under it, while
    /// the request is still open. What the answer reads there (what the
    /// request is about, through the organization's own connection) and
    /// writes onto the organization's record of it. Made for a gear of the
    /// kit that declared the privilege only, as the gear's own service
    /// subject (as [`Self::as_gear`] makes it), never as the caller, who does
    /// not reach the organization by it; never the platform's root. Provided
    /// as refused.
    async fn reach_answering(
        &self,
        answer: &ApprovalAnswer,
        gear: &str,
        tenant: Uuid,
    ) -> Result<Reached, NotReached> {
        let _ = (answer, gear);
        Err(NotReached::Refused(tenant))
    }
}

/// The core's check, as `hub` has it.
fn check(hub: &ClientHub) -> Result<std::sync::Arc<dyn TenantReach>, NotReached> {
    hub.get::<dyn TenantReach>().map_err(|_| {
        NotReached::Unavailable("the core's reachability check is not running".to_owned())
    })
}

/// [`TenantReach::reach`] over `hub`.
pub async fn reach(
    hub: &ClientHub,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Result<Reached, NotReached> {
    check(hub)?.reach(ctx, tenant).await
}

/// [`TenantReach::reach_organization_of`] over `hub`.
pub async fn reach_organization_of(
    hub: &ClientHub,
    ctx: &SecurityContext,
    scope: Uuid,
) -> Result<Reached, NotReached> {
    check(hub)?.reach_organization_of(ctx, scope).await
}

/// [`TenantReach::reach_platform`] over `hub`.
pub async fn reach_platform(hub: &ClientHub, ctx: &SecurityContext) -> Result<Reached, NotReached> {
    check(hub)?.reach_platform(ctx).await
}

/// [`TenantReach::as_gear`] over `hub`.
pub async fn as_gear(
    hub: &ClientHub,
    within: &Reached,
    gear: &str,
    tenant: Uuid,
) -> Result<SecurityContext, NotReached> {
    check(hub)?.as_gear(within, gear, tenant).await
}

/// [`TenantReach::as_gear_reading_root`] over `hub`.
pub async fn as_gear_reading_root(
    hub: &ClientHub,
    within: &Reached,
    gear: &str,
) -> Result<SecurityContext, NotReached> {
    check(hub)?.as_gear_reading_root(within, gear).await
}

/// [`TenantReach::contribute_to_platform`] over `hub`.
pub async fn contribute_to_platform(
    hub: &ClientHub,
    ctx: &SecurityContext,
) -> Result<PlatformContribution, NotReached> {
    check(hub)?.contribute_to_platform(ctx).await
}

/// [`TenantReach::platform_contributors`] over `hub`.
pub async fn platform_contributors(hub: &ClientHub) -> Result<Vec<String>, NotReached> {
    check(hub)?.platform_contributors().await
}

/// [`TenantReach::set_platform_contributors`] over `hub`.
pub async fn set_platform_contributors(
    hub: &ClientHub,
    ctx: &SecurityContext,
    people: &[String],
) -> Result<(), NotReached> {
    check(hub)?.set_platform_contributors(ctx, people).await
}

/// [`TenantReach::answer_approval`] over `hub`.
pub async fn answer_approval(
    hub: &ClientHub,
    ctx: &SecurityContext,
    kind: &str,
    organization: Uuid,
    key: &str,
) -> Result<ApprovalAnswer, NotReached> {
    check(hub)?
        .answer_approval(ctx, kind, organization, key)
        .await
}

/// [`TenantReach::reach_answering`] over `hub`.
pub async fn reach_answering(
    hub: &ClientHub,
    answer: &ApprovalAnswer,
    gear: &str,
    tenant: Uuid,
) -> Result<Reached, NotReached> {
    check(hub)?.reach_answering(answer, gear, tenant).await
}

/// [`TenantReach::reach_asker`] over `hub`.
pub async fn reach_asker(
    hub: &ClientHub,
    run: &RunReach,
    tenant: Uuid,
) -> Result<Reached, NotReached> {
    check(hub)?.reach_asker(run, tenant).await
}

/// [`TenantReach::reach_for_run`] over `hub`.
pub async fn reach_for_run(
    hub: &ClientHub,
    run: &RunReach,
    tenant: Uuid,
) -> Result<Reached, NotReached> {
    if tenant == run.home().tenant() {
        return Ok(run.home().clone());
    }
    check(hub)?.reach_for_run(run, tenant).await
}

#[cfg(test)]
#[path = "reach_tests.rs"]
pub(crate) mod tests;
