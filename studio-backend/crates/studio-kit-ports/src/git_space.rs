//! The Git space port (ADR-0087, ADR-0090 §1): an organization's own place in
//! the installation's Git, provided by a kit.
//!
//! The core keeps the Git space's routes and MCP tools (`/studio-connector/v1/
//! git-space*`, `git_space_*`), the Connections and Admin screens that call
//! them, and the connections a space ends in. What a space *is* on a given Git
//! host -- which organization, user, team and token it is made of, and how --
//! is the providing kit's: the Gitea kit today, another host's kit behind the
//! same port tomorrow. The kit's gear registers one [`GitSpaceProvider`] on the
//! ClientHub (`hub.register::<dyn GitSpaceProvider>(..)`); the core resolves it
//! per call, so an assembly without the kit answers "no installation Git" and
//! its screens hide the Git space.
//!
//! The port is the screens' questions and nothing more: an organization's
//! status and request, the platform administrator's list, decision and
//! settings, and the ready space a kit writes into ([`GitSpaces`]). Every
//! answer is in host-neutral words; the provider's own record of what it made
//! is [`SpaceProgress`].
//!
//! [`GitSpaces`]: crate::git::GitSpaces

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::git::GitSpace;
use crate::reach::Reached;

/// The Git space ledger's type (ADR-0087, kept by ADR-0090 §9): one
/// tenant-metadata document on the platform's root, written only as
/// studio-connector through [`SpaceCatalogue`].
pub const LEDGER_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.connector.git_spaces.v1~";

/// The credstore reference of the admin-scoped token a provider makes spaces
/// with, held by the platform's root (ADR-0087): the one platform secret
/// [`SpaceCatalogue`] reads and keeps.
pub const PROVISIONER_SECRET_REF: &str = "studio-installation-git-provisioner";

/// The credstore reference of the token organizations' CI runners are
/// provisioned with on their cluster (ADR-0090 §5): the bootstrap deployer's,
/// set by a platform administrator and held by the platform's root. Kept and
/// read only through [`SpaceCatalogue`], never answered by a route.
pub const RUNNER_CLUSTER_SECRET_REF: &str = "studio-ci-runner-cluster-token";

/// A request waiting for a platform administrator.
pub const STATUS_PENDING: &str = "pending";
/// Approved; the space is being made.
pub const STATUS_PROVISIONING: &str = "provisioning";
/// The space is made: its connection exists.
pub const STATUS_READY: &str = "ready";
/// Making it stopped; approving it again continues.
pub const STATUS_FAILED: &str = "failed";
/// A platform administrator refused it, saying why.
pub const STATUS_REJECTED: &str = "rejected";

/// Every status a request is in, for a filter that names one.
pub const STATUSES: [&str; 5] = [
    STATUS_PENDING,
    STATUS_PROVISIONING,
    STATUS_READY,
    STATUS_FAILED,
    STATUS_REJECTED,
];

/// What making a space has done so far, in the Git host's own terms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceProgress {
    /// The host's organization (or group) the space's repositories go under.
    pub owner: Option<String>,
    /// The service account that acts in it.
    pub account: Option<String>,
    /// The team that gives the account write on the owner, on a host that
    /// has teams.
    pub team_id: Option<i64>,
    /// The account was put in the team.
    pub member_added: bool,
    /// The organization's Studio connection to its space, the last step.
    pub connection_id: Option<Uuid>,
}

/// One organization's request for a Git space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceRequest {
    pub organization_id: Uuid,
    /// The organization's name when it asked.
    pub organization_name: String,
    /// One of [`STATUSES`].
    pub status: String,
    pub requested_by: String,
    /// RFC 3339.
    pub requested_at: String,
    pub note: Option<String>,
    /// The platform administrator who decided, or `auto`.
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    /// Why it was rejected.
    pub reason: Option<String>,
    /// Why the last attempt to make it stopped.
    pub last_error: Option<String>,
    /// The background run making it, when one was queued.
    pub run_id: Option<Uuid>,
    pub progress: SpaceProgress,
    pub updated_at: String,
}

/// An organization's Git space as it sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceStatus {
    pub organization_id: Uuid,
    /// The platform has an installation Git to make a space in.
    pub available: bool,
    /// The organization holds a connection to the installation Git already
    /// (made by hand, or by its space).
    pub connected: bool,
    pub request: Option<SpaceRequest>,
}

/// The installation Git, as the platform administrator sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceInstallation {
    /// The platform's connection spaces are made through.
    pub connection_id: Uuid,
    /// `deployment_secret` (seeded at start, read-only) or `platform_admin`.
    pub source: String,
    /// The connection's label and address, when it is in the catalogue.
    pub label: Option<String>,
    pub base_url: Option<String>,
    /// The installation's own organization on the host, as the deployment
    /// names it.
    pub org: Option<String>,
    /// Making a space has an administrator's token of its own.
    pub provisioner: bool,
    pub updated_at: Option<String>,
}

/// The platform's settings of Git spaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceSettings {
    pub installation: Option<SpaceInstallation>,
    /// A request is approved the moment it is made.
    pub auto_approve: bool,
}

/// A platform administrator's decision on a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceDecision {
    /// Make the space (a failed one: continue where it stopped).
    Approve,
    /// Refuse it, saying why.
    Reject { reason: Option<String> },
}

/// Why a provider refused, for the core's route to answer with.
#[derive(Debug)]
pub enum SpaceRefusal {
    /// 403 `PLATFORM_ADMIN_REQUIRED`.
    PlatformAdminRequired,
    /// 403 `ORGANIZATION_OWNER_REQUIRED`.
    OwnerRequired,
    /// 404: the caller does not reach the organization.
    NotFound,
    /// 404: the organization has not asked; the words say so.
    RequestNotFound(String),
    /// 400: a note or a reason the rules refuse; the words say why.
    Invalid(String),
    /// 400/409: the rules refuse it in this state, with a stable code
    /// (`NO_INSTALLATION_GIT`, `GIT_SPACE_REQUEST_STATUS`, ...).
    Precondition { code: String, message: String },
    /// 500.
    Failed(anyhow::Error),
}

/// The kit that provides organizations' Git spaces on the installation's Git.
#[async_trait]
pub trait GitSpaceProvider: Send + Sync + 'static {
    fn ci_host(&self) -> Option<Box<dyn crate::ci::CiHost>> {
        None
    }
    async fn protection(
        &self,
        _org: Uuid,
        _connection: Uuid,
        _repo: &str,
        _approvals: Option<u32>,
    ) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("branch protection unavailable")
    }
    async fn ci_runner(
        &self,
        _ctx: &SecurityContext,
        _org: Uuid,
        _action: RunnerAction,
    ) -> Result<RunnerStatus, SpaceRefusal> {
        Err(SpaceRefusal::Invalid(
            "This provider has no CI runners".into(),
        ))
    }
    /// The providing kit's slug: the core answers a space as unavailable to
    /// an organization the kit does not apply to, and opens
    /// [`SpaceCatalogue`] only while the kit runs in this deployment.
    fn kit(&self) -> &str;

    /// The connection provider spaces are made on (`gitea`): the only
    /// provider whose connections [`SpaceCatalogue`] reads, keeps and makes
    /// for this provider.
    fn provider(&self) -> &str;

    /// Organization `org`'s space, as anyone who reaches it reads it.
    async fn status(&self, ctx: &SecurityContext, org: Uuid) -> Result<SpaceStatus, SpaceRefusal>;

    /// Ask for `org`'s space: its owner, or a platform administrator for any
    /// organization (approved at once). Asking again answers the request that
    /// stands.
    async fn request(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        note: Option<&str>,
    ) -> Result<SpaceRequest, SpaceRefusal>;

    /// Every request, newest first; those in `status` when one is named. A
    /// platform administrator only.
    async fn requests(
        &self,
        ctx: &SecurityContext,
        status: Option<&str>,
    ) -> Result<Vec<SpaceRequest>, SpaceRefusal>;

    /// A platform administrator decides `org`'s request.
    async fn decide(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        decision: SpaceDecision,
    ) -> Result<SpaceRequest, SpaceRefusal>;

    /// The platform's settings. A platform administrator only.
    async fn settings(&self, ctx: &SecurityContext) -> Result<SpaceSettings, SpaceRefusal>;

    /// Approve requests automatically or not and, unless the deployment
    /// decides it, pick the platform connection that is the installation Git
    /// (`None` keeps it). A platform administrator only.
    async fn set_settings(
        &self,
        ctx: &SecurityContext,
        installation_connection_id: Option<Uuid>,
        auto_approve: bool,
    ) -> Result<SpaceSettings, SpaceRefusal>;

    /// Organization `org`'s space once it is ready, read as Studio: for the
    /// core's [`GitSpaces`](crate::git::GitSpaces), which a kit writes into.
    async fn space_of(&self, org: Uuid) -> anyhow::Result<Option<GitSpace>>;

    /// A short-lived token of the person `reached` proves (its caller), for
    /// cloning, fetching and pushing in the space of the organization it
    /// reached (#1330): the host account linked to that person, made on
    /// first need, with write in the space while they are a member. The
    /// host then names the person on what they push. `None` when the
    /// provider has no personal accounts, the caller is no person, or the
    /// space is not ready. The core asks it only after it checked the
    /// person reaches the project, for IDE session `session`, whose end
    /// takes the token with it ([`Self::end_session_tokens`]).
    async fn person_token(
        &self,
        _reached: &Reached,
        _session: Uuid,
    ) -> anyhow::Result<Option<String>> {
        Ok(None)
    }

    /// The caller works in project `project` of the tenant `reached` proves:
    /// their own account gets write on the repositories of the space among
    /// `repositories` (the project's clone URLs), and on no other project's.
    /// The core asks it, after it checked the person reaches the project and
    /// opens its sessions, before [`Self::person_token`].
    async fn admit_to_project(
        &self,
        _reached: &Reached,
        _project: Uuid,
        _repositories: &[String],
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// `person`'s access to `projects` was taken away or narrowed: their own
    /// account loses those projects' repositories. Best-effort, asked by the
    /// core.
    async fn leave_projects(&self, _person: Uuid, _projects: &[Uuid]) -> anyhow::Result<()> {
        Ok(())
    }

    /// IDE session `session` ended: the tokens [`Self::person_token`] made
    /// for `person` in it go. Best-effort, asked by the core.
    async fn end_session_tokens(&self, _person: Uuid, _session: Uuid) -> anyhow::Result<()> {
        Ok(())
    }

    /// The Studio person linked to host account `account` (the id the
    /// host's events name), as [`Self::person_token`] linked them; `None`
    /// when the account is nobody's.
    async fn person_of(&self, _org: Uuid, _account: i64) -> anyhow::Result<Option<Uuid>> {
        Ok(None)
    }

    /// Person `person` no longer belongs to organization `org`: their
    /// account loses its access to the space, and its tokens go once it
    /// belongs to no space. Called by the core after the membership ended.
    async fn forget_person(&self, _org: Uuid, _person: Uuid) -> anyhow::Result<()> {
        Ok(())
    }
}

/* ── The core's catalogue, as a provider writes through it ── */

/// A connection in the core's catalogue as a Git space provider sees it:
/// which it is and where it points, never its secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogueConnection {
    pub id: Uuid,
    pub provider: String,
    pub label: String,
    pub base_url: String,
}

/// What a Git space provider asks of the core's connection catalogue
/// (ADR-0090 §1: the connection records, credstore and `url_guard` stay the
/// core's). Published on the ClientHub by the core's studio-connector
/// (`hub.get::<dyn SpaceCatalogue>()`), resolved per call: the provider's
/// gear may start before it.
///
/// Every call is made as studio-connector itself, never as the caller: the
/// provider checked the caller's right first (a platform administrator's
/// decision, an owner's request). A connection created or replaced here is
/// tested and its address checked as a typed one is.
///
/// What it reaches is what a Git space provider needs and nothing else. It
/// answers only while a [`GitSpaceProvider`] is registered and its kit runs
/// in this deployment; it reads and writes one ledger ([`LEDGER_TYPE`]) and
/// the provider's platform secrets ([`PROVISIONER_SECRET_REF`], the runner
/// cluster's token [`RUNNER_CLUSTER_SECRET_REF`], each organization's runner
/// registration and hook secret); it sees the platform's
/// connections of the provider's own kind ([`GitSpaceProvider::provider`])
/// only; and it reaches an organization only through the core's proof that
/// the organization was reached ([`Reached`]: the owner's or a platform
/// administrator's request, or the provisioning run in that organization).
#[async_trait]
pub trait SpaceCatalogue: Send + Sync + 'static {
    async fn keep_runner_registration(&self, _org: &Reached, _token: &str) -> anyhow::Result<()> {
        anyhow::bail!("runner registration is unavailable")
    }
    /// The Git space ledger ([`LEDGER_TYPE`] on the platform's root) and its
    /// version; `None` when it was never written.
    async fn ledger(&self) -> anyhow::Result<Option<(serde_json::Value, i64)>>;

    /// Write the ledger, refused when `expected_version` is no longer the
    /// stored one (`None`: it must not exist yet).
    async fn keep_ledger(
        &self,
        value: serde_json::Value,
        expected_version: Option<i64>,
    ) -> anyhow::Result<()>;

    /// The connections of the provider's kind the platform's root holds
    /// itself.
    async fn platform_connections(&self) -> anyhow::Result<Vec<CatalogueConnection>>;

    /// One connection of the provider's kind the platform's root holds, with
    /// its token; `None` when the root holds none of that kind by that id.
    async fn platform_connection(
        &self,
        id: Uuid,
    ) -> anyhow::Result<Option<(CatalogueConnection, String)>>;

    /// Add or replace the platform connection `id` of the provider's kind
    /// (an installation's seed): the token tested and kept in credstore, the
    /// address checked.
    async fn upsert_platform_connection(
        &self,
        id: Uuid,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<()>;

    /// The provisioning token ([`PROVISIONER_SECRET_REF`]) the platform's
    /// root keeps in credstore; `None` when absent.
    async fn hook_secret(&self, reached: &Reached) -> anyhow::Result<String> {
        let _ = reached;
        anyhow::bail!("Git space hooks are unavailable")
    }

    async fn provisioner_secret(&self) -> anyhow::Result<Option<String>>;

    /// Keep the provisioning token, replacing it.
    async fn keep_provisioner_secret(&self, value: &str) -> anyhow::Result<()>;

    /// The runner cluster's token ([`RUNNER_CLUSTER_SECRET_REF`]) the
    /// platform's root keeps in credstore; `None` when none is kept.
    /// Provided as unavailable.
    async fn runner_cluster_token(&self) -> anyhow::Result<Option<String>> {
        anyhow::bail!("the runner cluster's token is unavailable")
    }

    /// Keep the runner cluster's token, replacing it; `None` removes it (and
    /// is done when none is kept). Provided as unavailable.
    async fn keep_runner_cluster_token(&self, value: Option<&str>) -> anyhow::Result<()> {
        let _ = value;
        anyhow::bail!("the runner cluster's token is unavailable")
    }

    /// The name of the organization `reached` reached; `None` when it is no
    /// organization.
    async fn organization_name(&self, reached: &Reached) -> anyhow::Result<Option<String>>;

    /// The connections of the provider's kind the organization `reached`
    /// reached holds itself.
    async fn organization_connections(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Vec<CatalogueConnection>>;

    /// Add an organization-level connection of the provider's kind to the
    /// organization `reached` reached, its token tested and kept like any
    /// connection's; answers its id.
    async fn create_organization_connection(
        &self,
        reached: &Reached,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Uuid>;

    /// The organization `scope` belongs to, as `ctx` reaches it; `None` when
    /// the caller does not reach it.
    async fn organization_of(&self, ctx: &SecurityContext, scope: Uuid) -> Option<Uuid>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunnerAction {
    Status,
    Provision,
    Remove,
}
/// Exact revisions mirrored before a runner receives work.
pub const MIRRORED_ACTIONS: [(&str, &str); 2] = [
    ("checkout", "11d5960a326750d5838078e36cf38b85af677262"),
    (
        "upload-artifact",
        "ea165f8d65b6e75b540449e92b4886f43607fa02",
    ),
];
#[derive(Debug)]
pub struct RunnerStatus {
    pub namespace: String,
    pub ready: bool,
    pub registered: usize,
}
