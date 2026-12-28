//! The Git space's rules over its ports: who may ask, decide and read, the
//! ledger's changes, and the provisioning run's steps.
//!
//! Everything the service touches is behind a port, so the rules and the
//! provisioning are tested with a fake ledger, a fake catalogue and a fake
//! Gitea (`service_tests.rs`): [`Backing`] keeps the ledger and reaches the
//! connection catalogue, [`Authority`] answers who the caller is, [`Runner`]
//! starts a provisioning run.

use std::sync::Arc;

use anyhow::anyhow;
use async_trait::async_trait;
use serde_json::{Value, json};
use studio_kit_ports::audit::{Attempt, Audit, AuditAction, AuditEvent, Gate};
use studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
use studio_kit_ports::reach::Reached;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::gitea_admin::{
    Created, GiteaAdmin, SERVICE_TOKEN_SCOPES, one_time_password, service_email,
};
use super::model::{
    self, AUTO_APPROVED_BY, GitSpaceRequest, Installation, Ledger, MAX_CANDIDATES, PersonAccount,
    Progress, Refusal, RunnerSettings, SOURCE_PLATFORM_ADMIN, STATUS_FAILED, STATUS_PENDING,
    STATUS_PROVISIONING, STATUS_READY, STATUS_REJECTED,
};
use super::runner_config::{self, RunnerConfig};

/// The team the service user is a member of.
pub const TEAM_NAME: &str = "studio";
/// The name of the service user's access token.
pub const TOKEN_NAME: &str = "studio-git-space";
/// The label of the organization's connection.
pub const CONNECTION_LABEL: &str = "Git space";
/// The provider the installation Git and every Git space connection are.
pub const PROVIDER: &str = "gitea";

/// A connection as the Git space sees one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionRef {
    pub id: Uuid,
    pub provider: String,
    pub label: String,
    pub base_url: String,
}

/// The installation Git's address and the token provisioning calls Gitea's
/// admin API with.
pub struct AdminAccess {
    pub base_url: String,
    pub token: String,
}

/// Where the ledger is kept and the catalogue reached; every call as the
/// gear (the caller's right was checked by the service before). What acts in
/// one organization takes the core's proof of it.
#[async_trait]
pub trait Backing: Send + Sync {
    async fn keep_runner_registration(&self, _org: &Reached, _token: &str) -> anyhow::Result<()> {
        anyhow::bail!("runner registration unavailable")
    }
    /// The runner cluster's token the platform keeps in credstore; `None`
    /// when none is kept.
    async fn runner_cluster_token(&self) -> anyhow::Result<Option<String>> {
        anyhow::bail!("the runner cluster's token is unavailable")
    }
    /// Keep the runner cluster's token, replacing it; `None` removes it.
    async fn keep_runner_cluster_token(&self, _value: Option<&str>) -> anyhow::Result<()> {
        anyhow::bail!("the runner cluster's token is unavailable")
    }
    /// The ledger and its version; the default ledger and `None` when never
    /// written.
    async fn load(&self) -> anyhow::Result<(Ledger, Option<i64>)>;
    /// Write the ledger, refused when `version` is no longer the stored one.
    async fn save(&self, ledger: &Ledger, version: Option<i64>) -> anyhow::Result<()>;
    /// The root's own connections.
    async fn platform_connections(&self) -> anyhow::Result<Vec<ConnectionRef>>;
    /// The installation Git's address and the admin token provisioning uses.
    async fn reconcile_hook(
        &self,
        _reached: &Reached,
        _admin: &GiteaAdmin,
        _org: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    async fn admin_access(&self, installation: &Installation) -> anyhow::Result<AdminAccess>;
    /// The name of the organization `reached` reached; `None` when there is
    /// no such organization.
    async fn organization_name(&self, reached: &Reached) -> anyhow::Result<Option<String>>;
    /// The connections the organization `reached` reached holds itself.
    async fn organization_connections(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Vec<ConnectionRef>>;
    /// Add an organization-level Gitea connection to the organization
    /// `reached` reached.
    async fn create_organization_connection(
        &self,
        reached: &Reached,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Uuid>;
}

/// Who the caller is.
#[async_trait]
pub trait Authority: Send + Sync {
    async fn is_platform_admin(&self, ctx: &SecurityContext) -> bool;
    /// The organization's owner (a platform administrator may answer yes
    /// too; `request` does not ask it of one).
    async fn owns(&self, ctx: &SecurityContext, org: Uuid) -> bool;
    /// The core's proof that the caller reaches the organization `org` at
    /// all; `None` when it does not, or `org` is no organization.
    async fn reach(&self, ctx: &SecurityContext, org: Uuid) -> Option<Reached>;
}

/// Starts a provisioning run for the organization `reached` reached, asked
/// by its caller; answers its run id when a durable run was queued.
#[async_trait]
pub trait Runner: Send + Sync {
    async fn start(&self, reached: &Reached) -> anyhow::Result<Option<Uuid>>;
}

/// Why a call was refused, for the route to answer with.
#[derive(Debug)]
pub enum Denied {
    /// 403: only a platform administrator may.
    PlatformAdminRequired,
    /// 403: only the organization's owner may.
    OwnerRequired,
    /// 404: the caller does not reach the organization.
    NotFound,
    /// 400/409: the rules refuse it.
    Refused(Refusal),
    /// 503: a gated change whose audit event was not kept where the edition
    /// guarantees the audit (`AUDIT_UNAVAILABLE`); nothing was changed.
    Unavailable(String),
    /// 500.
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Denied {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast::<Refusal>() {
            Ok(r) => Self::Refused(r),
            Err(e) => Self::Failed(e),
        }
    }
}

impl From<Refusal> for Denied {
    fn from(r: Refusal) -> Self {
        Self::Refused(r)
    }
}

/// An organization's view: whether it can ask, and its request.
#[derive(Clone, Debug)]
pub struct Status {
    pub organization_id: Uuid,
    /// The platform has an installation Git to make a space in.
    pub available: bool,
    /// The organization holds a Gitea connection to the installation Git
    /// already (made by hand, or by its Git space).
    pub connected: bool,
    pub request: Option<GitSpaceRequest>,
}

/// The platform's settings as the administrator sees them.
#[derive(Clone, Debug)]
pub struct SettingsView {
    pub installation: Option<Installation>,
    /// The installation connection's label and address, when it is there.
    pub connection: Option<ConnectionRef>,
    pub auto_approve: bool,
}

/// The runner settings as a platform administrator reads them: what is
/// stored, never the token, only whether one is kept.
#[derive(Clone, Debug)]
pub struct RunnerSettingsView {
    pub stored: Option<RunnerSettings>,
    pub token_set: bool,
    /// The deployment's `STUDIO_RUNNER_CLUSTER_*` variables are set: the
    /// fallback while nothing is stored.
    pub environment: bool,
}

impl RunnerSettingsView {
    /// Where provisioning reads its settings now.
    pub fn source(&self) -> &'static str {
        runner_config::source(self.stored.is_some(), self.environment)
    }
}

/// What a platform administrator sets; the token only when it changes.
#[derive(Clone, Debug, Default)]
pub struct RunnerSettingsInput {
    pub cluster_url: String,
    pub cluster_ca: String,
    /// Write-only: `None` keeps the one kept.
    pub cluster_token: Option<String>,
    pub runner_image: String,
    pub job_image: String,
}

/// The gear the runner settings' audit events are written as: the kit's
/// gear whose routes and tools change them.
pub const RUNNER_GEAR: &str = "studio-gitea";
/// A platform administrator set the runner settings.
pub const RUNNER_SETTINGS_CHANGED: &str = "ci_runner_settings.changed";
/// A platform administrator cleared them.
pub const RUNNER_SETTINGS_CLEARED: &str = "ci_runner_settings.cleared";

inventory::submit! {
    AuditAction {
        gear: RUNNER_GEAR,
        action: RUNNER_SETTINGS_CHANGED,
        gate: Gate::Gated,
        routes: &["PUT /studio-gitea/v1/runner-settings"],
        detail: &["token_replaced"],
        summary: "A platform administrator set the cluster and images organizations' CI runners are provisioned with.",
    }
}

inventory::submit! {
    AuditAction {
        gear: RUNNER_GEAR,
        action: RUNNER_SETTINGS_CLEARED,
        gate: Gate::Gated,
        routes: &["DELETE /studio-gitea/v1/runner-settings"],
        detail: &[],
        summary: "A platform administrator cleared the stored runner settings and the runner cluster's token.",
    }
}

/// A person was put in a project's team in the installation Git (#1330).
pub const PROJECT_ADMITTED: &str = "git_project_access.granted";

inventory::submit! {
    AuditAction {
        gear: RUNNER_GEAR,
        action: PROJECT_ADMITTED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["repositories"],
        summary: "A person's own installation Git account was given write on a project's repositories, as they work in it.",
    }
}

pub struct GitSpaceService {
    backing: Arc<dyn Backing>,
    authority: Arc<dyn Authority>,
    runner: Arc<dyn Runner>,
    http: reqwest::Client,
    /// The audit of the runner settings' changes: none in a test that does
    /// not ask for it.
    audit: Option<Audit>,
}

fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

/// How long a person's session token lives before the next one made for
/// them deletes it: a day, longer than a session runs by default.
const PERSON_TOKEN_TTL_SECS: u64 = 24 * 60 * 60;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How many times a ledger write is tried against concurrent writers.
const WRITE_ATTEMPTS: usize = 4;

fn same_host(a: &str, b: &str) -> bool {
    let root = |u: &str| super::super::driver::instance_root(u).to_ascii_lowercase();
    root(a) == root(b)
}

impl GitSpaceService {
    pub fn new(
        backing: Arc<dyn Backing>,
        authority: Arc<dyn Authority>,
        runner: Arc<dyn Runner>,
        http: reqwest::Client,
    ) -> Self {
        Self {
            backing,
            authority,
            runner,
            http,
            audit: None,
        }
    }

    /// Write the runner settings' changes to `audit`.
    pub fn with_audit(mut self, audit: Audit) -> Self {
        self.audit = Some(audit);
        self
    }

    /// Change the ledger with `f`, retried when somebody wrote in between.
    async fn mutate<T>(
        &self,
        mut f: impl FnMut(&mut Ledger) -> Result<T, Denied>,
    ) -> Result<T, Denied> {
        let mut last = None;
        for _ in 0..WRITE_ATTEMPTS {
            let (mut ledger, version) = self.backing.load().await?;
            let out = f(&mut ledger)?;
            match self.backing.save(&ledger, version).await {
                Ok(()) => return Ok(out),
                Err(e) => last = Some(e),
            }
        }
        Err(Denied::Failed(
            last.unwrap_or_else(|| anyhow!("the ledger was not written")),
        ))
    }

    async fn installation(&self) -> anyhow::Result<Option<Installation>> {
        Ok(self.backing.load().await?.0.settings.installation)
    }

    async fn require_admin(&self, ctx: &SecurityContext) -> Result<(), Denied> {
        if self.authority.is_platform_admin(ctx).await {
            Ok(())
        } else {
            Err(Denied::PlatformAdminRequired)
        }
    }

    /// The installation Git connection, when it is still in the root's
    /// catalogue.
    async fn installation_connection(
        &self,
        installation: Option<&Installation>,
    ) -> anyhow::Result<Option<ConnectionRef>> {
        let Some(i) = installation else {
            return Ok(None);
        };
        Ok(self
            .backing
            .platform_connections()
            .await?
            .into_iter()
            .find(|c| c.id == i.connection_id))
    }

    /// The organization's view. Anyone who reaches the organization reads it.
    pub async fn status(&self, ctx: &SecurityContext, org: Uuid) -> Result<Status, Denied> {
        let reached = self
            .authority
            .reach(ctx, org)
            .await
            .ok_or(Denied::NotFound)?;
        let (ledger, _) = self.backing.load().await?;
        let connection = self
            .installation_connection(ledger.settings.installation.as_ref())
            .await?;
        let connected = match &connection {
            Some(c) => self
                .backing
                .organization_connections(&reached)
                .await
                .unwrap_or_default()
                .iter()
                .any(|own| own.provider == PROVIDER && same_host(&own.base_url, &c.base_url)),
            None => false,
        };
        Ok(Status {
            organization_id: org,
            available: connection.is_some(),
            connected,
            request: ledger.request(org).cloned(),
        })
    }

    /// The organization's owner asks for a Git space. Asking again answers
    /// the request that stands; asking after a rejection files a new one.
    /// With `auto_approve` set the request is approved and provisioning starts.
    ///
    /// A platform administrator may create one for any organization, owned
    /// or not (Amendment 1): the request is recorded as theirs and approved
    /// at once, and one already pending (or failed) is approved (retried).
    pub async fn request(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        note: Option<&str>,
    ) -> Result<GitSpaceRequest, Denied> {
        let admin = self.authority.is_platform_admin(ctx).await;
        // A platform administrator reaches every organization (through the
        // root); anybody else only their own.
        let reached = self
            .authority
            .reach(ctx, org)
            .await
            .ok_or(Denied::NotFound)?;
        if !admin && !self.authority.owns(ctx, org).await {
            return Err(Denied::OwnerRequired);
        }
        let note = model::checked_text(note)?;
        let name = self
            .backing
            .organization_name(&reached)
            .await?
            .ok_or(Denied::NotFound)?;
        if self
            .installation_connection(self.installation().await?.as_ref())
            .await?
            .is_none()
        {
            return Err(Refusal::NoInstallation.into());
        }
        let who = ctx.subject_id().to_string();
        let (request, start) = self
            .mutate(|ledger| {
                let auto = ledger.settings.auto_approve;
                let at = now();
                if let Some(existing) = ledger.request_mut(org)
                    && !model::may_file_over(Some(existing))
                {
                    // A platform administrator's ask decides one waiting
                    // (or failed): the same as Approve (or Retry).
                    if admin && matches!(existing.status.as_str(), STATUS_PENDING | STATUS_FAILED) {
                        if existing.status == STATUS_PENDING {
                            existing.decided_by = Some(who.clone());
                            existing.decided_at = Some(at.clone());
                        }
                        existing.status = STATUS_PROVISIONING.to_owned();
                        existing.updated_at = at;
                        return Ok((existing.clone(), true));
                    }
                    return Ok((existing.clone(), false));
                }
                // Approved at once: by the administrator who asked, or by the
                // platform's `auto_approve`.
                let decided_by = if admin {
                    Some(who.clone())
                } else {
                    auto.then(|| AUTO_APPROVED_BY.to_owned())
                };
                let approved = decided_by.is_some();
                let request = GitSpaceRequest {
                    organization_id: org,
                    organization_name: name.clone(),
                    status: if approved {
                        STATUS_PROVISIONING
                    } else {
                        STATUS_PENDING
                    }
                    .to_owned(),
                    requested_by: who.clone(),
                    requested_at: at.clone(),
                    note: note.clone(),
                    decided_by,
                    decided_at: approved.then(|| at.clone()),
                    reason: None,
                    // A space made earlier and rejected since keeps what was
                    // made: provisioning claims it again.
                    progress: ledger
                        .request(org)
                        .map(|r| r.progress.clone())
                        .unwrap_or_default(),
                    last_error: None,
                    run_id: None,
                    updated_at: at,
                };
                ledger.requests.retain(|r| r.organization_id != org);
                ledger.requests.push(request.clone());
                Ok((request, approved))
            })
            .await?;
        if start {
            return self.start(&reached).await;
        }
        Ok(request)
    }

    /// Every request, newest first; only those in `status` when one is named.
    pub async fn list(
        &self,
        ctx: &SecurityContext,
        status: Option<&str>,
    ) -> Result<Vec<GitSpaceRequest>, Denied> {
        self.require_admin(ctx).await?;
        let (ledger, _) = self.backing.load().await?;
        let mut out: Vec<GitSpaceRequest> = ledger
            .requests
            .into_iter()
            .filter(|r| status.is_none_or(|s| r.status == s))
            .collect();
        out.sort_by(|a, b| b.requested_at.cmp(&a.requested_at));
        Ok(out)
    }

    /// A platform administrator approves (or retries) a request: it becomes
    /// `provisioning` and a run makes the space.
    pub async fn approve(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<GitSpaceRequest, Denied> {
        self.require_admin(ctx).await?;
        let reached = self
            .authority
            .reach(ctx, org)
            .await
            .ok_or(Denied::NotFound)?;
        if self
            .installation_connection(self.installation().await?.as_ref())
            .await?
            .is_none()
        {
            return Err(Refusal::NoInstallation.into());
        }
        let who = ctx.subject_id().to_string();
        self.mutate(|ledger| {
            let r = ledger.request_mut(org).ok_or(Refusal::NotFound)?;
            if !model::may_approve(&r.status) {
                return Err(Refusal::WrongStatus(r.status.clone()).into());
            }
            let at = now();
            if r.status == STATUS_PENDING {
                r.decided_by = Some(who.clone());
                r.decided_at = Some(at.clone());
            }
            r.status = STATUS_PROVISIONING.to_owned();
            r.updated_at = at;
            Ok(())
        })
        .await?;
        self.start(&reached).await
    }

    /// Queue (or run) the provisioning of the organization `reached`
    /// reached, and record the run.
    async fn start(&self, reached: &Reached) -> Result<GitSpaceRequest, Denied> {
        let org = reached.tenant();
        let run_id = match self.runner.start(reached).await {
            Ok(id) => id,
            Err(e) => {
                let error = format!("the provisioning could not be started: {e:#}");
                return self.record_failure(org, &error).await;
            }
        };
        self.mutate(|ledger| {
            let r = ledger.request_mut(org).ok_or(Refusal::NotFound)?;
            if run_id.is_some() {
                r.run_id = run_id;
            }
            Ok(r.clone())
        })
        .await
    }

    async fn record_failure(&self, org: Uuid, error: &str) -> Result<GitSpaceRequest, Denied> {
        self.mutate(|ledger| {
            let r = ledger.request_mut(org).ok_or(Refusal::NotFound)?;
            r.status = STATUS_FAILED.to_owned();
            r.last_error = Some(error.chars().take(500).collect());
            r.updated_at = now();
            Ok(r.clone())
        })
        .await
    }

    /// A platform administrator rejects a request, saying why.
    pub async fn reject(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        reason: Option<&str>,
    ) -> Result<GitSpaceRequest, Denied> {
        self.require_admin(ctx).await?;
        let reason = model::checked_text(reason)?
            .ok_or(Refusal::BadText("a rejection says why: give a reason"))?;
        let who = ctx.subject_id().to_string();
        self.mutate(|ledger| {
            let r = ledger.request_mut(org).ok_or(Refusal::NotFound)?;
            if !model::may_reject(&r.status) {
                return Err(Refusal::WrongStatus(r.status.clone()).into());
            }
            let at = now();
            r.status = STATUS_REJECTED.to_owned();
            r.reason = Some(reason.clone());
            r.decided_by = Some(who.clone());
            r.decided_at = Some(at.clone());
            r.updated_at = at;
            Ok(r.clone())
        })
        .await
    }

    /// The platform's settings, for its administrator.
    pub async fn settings(&self, ctx: &SecurityContext) -> Result<SettingsView, Denied> {
        self.require_admin(ctx).await?;
        let (ledger, _) = self.backing.load().await?;
        let connection = self
            .installation_connection(ledger.settings.installation.as_ref())
            .await?;
        Ok(SettingsView {
            installation: ledger.settings.installation,
            connection,
            auto_approve: ledger.settings.auto_approve,
        })
    }

    /// Set whether requests are approved automatically and, unless the
    /// deployment's Secret decides it, which root Gitea connection is the
    /// installation Git (`None` keeps it).
    pub async fn set_settings(
        &self,
        ctx: &SecurityContext,
        connection_id: Option<Uuid>,
        auto_approve: bool,
    ) -> Result<SettingsView, Denied> {
        self.require_admin(ctx).await?;
        if let Some(id) = connection_id {
            let ok = self
                .backing
                .platform_connections()
                .await?
                .iter()
                .any(|c| c.id == id && c.provider == PROVIDER);
            if !ok {
                return Err(Refusal::BadText(
                    "the installation Git is a Gitea connection the platform's root holds",
                )
                .into());
            }
        }
        self.mutate(|ledger| {
            if let Some(id) = connection_id {
                let seeded = ledger
                    .settings
                    .installation
                    .as_ref()
                    .is_some_and(|i| i.source == model::SOURCE_DEPLOYMENT_SECRET);
                let same = ledger
                    .settings
                    .installation
                    .as_ref()
                    .is_some_and(|i| i.connection_id == id);
                if seeded && !same {
                    return Err(Refusal::BadText(
                        "the installation Git comes from the deployment's Secret here; change it there",
                    )
                    .into());
                }
                if !same {
                    ledger.settings.installation = Some(Installation {
                        connection_id: id,
                        source: SOURCE_PLATFORM_ADMIN.to_owned(),
                        seed_hash: None,
                        org: None,
                        provisioner: false,
                        updated_at: Some(now()),
                    });
                }
            }
            ledger.settings.auto_approve = auto_approve;
            Ok(())
        })
        .await?;
        self.settings(ctx).await
    }

    /// Organization `org`'s Git space once it is ready: its connection and
    /// the Gitea organization its repositories go under. Read as this gear,
    /// for a kit that writes into the space after its own rules decided.
    pub async fn ready_space(&self, org: Uuid) -> anyhow::Result<Option<(Uuid, String)>> {
        let (ledger, _) = self.backing.load().await?;
        Ok(ledger
            .request(org)
            .filter(|r| r.status == super::model::STATUS_READY)
            .and_then(|r| Some((r.progress.connection_id?, r.progress.gitea_org.clone()?))))
    }

    /// A short-lived token of the person `reached` proves, for the space of
    /// the organization it reached (#1330): their own Gitea account (made
    /// and linked on first need), put in the space's people team, and a
    /// fresh session token of it for IDE session `session`; their tokens
    /// older than a day go first. `None` for a caller that is no person, or
    /// a space that is not ready.
    pub async fn person_token(
        &self,
        reached: &Reached,
        session: Uuid,
    ) -> anyhow::Result<Option<String>> {
        let caller = reached.caller();
        if caller.subject_type().is_some_and(|t| t != "user") {
            return Ok(None);
        }
        let person = caller.subject_id();
        let org = reached.tenant();
        let (ledger, _) = self.backing.load().await?;
        let Some(gitea_org) = ledger
            .request(org)
            .filter(|r| r.status == STATUS_READY)
            .and_then(|r| r.progress.gitea_org.clone())
        else {
            return Ok(None);
        };
        let Some(installation) = ledger.settings.installation.clone() else {
            return Ok(None);
        };
        let access = self.backing.admin_access(&installation).await?;
        let gitea = GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token);
        let account = self.person_account(&gitea, &ledger, person).await?;
        // Rights follow each project (`admit_to_project`); the space-wide
        // team of before goes from under them.
        if let Some(team) = gitea.team_named(&gitea_org, model::PEOPLE_TEAM).await? {
            gitea.remove_member(team.id, &account.login).await?;
        }
        let login = account.login.clone();
        self.link_person(account, Some(org), None).await?;
        let password = one_time_password();
        gitea.set_password(&login, &password).await?;
        let now = now_secs();
        gitea
            .drop_person_tokens(&login, &password, |made, _| {
                made.saturating_add(PERSON_TOKEN_TTL_SECS) <= now
            })
            .await?;
        let tag = session.simple().to_string();
        Ok(Some(
            gitea.new_person_token(&login, &password, now, &tag).await?,
        ))
    }

    /// The caller works in project `project` (#1330): their own account is
    /// put in the project's team, which is given the repositories of the
    /// space among `repositories` (clone URLs). The core asks it after it
    /// checked the person reaches the project and opens its sessions.
    pub async fn admit_to_project(
        &self,
        reached: &Reached,
        project: Uuid,
        repositories: &[String],
    ) -> anyhow::Result<()> {
        let caller = reached.caller();
        if caller.subject_type().is_some_and(|t| t != "user") {
            return Ok(());
        }
        let person = caller.subject_id();
        let org = reached.tenant();
        let (ledger, _) = self.backing.load().await?;
        let Some(gitea_org) = ledger
            .request(org)
            .filter(|r| r.status == STATUS_READY)
            .and_then(|r| r.progress.gitea_org.clone())
        else {
            return Ok(());
        };
        let Some(installation) = ledger.settings.installation.clone() else {
            return Ok(());
        };
        let repos: Vec<String> = repositories
            .iter()
            .filter_map(|url| model::space_repository(url, &gitea_org))
            .collect();
        let access = self.backing.admin_access(&installation).await?;
        let gitea = GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token);
        let account = self.person_account(&gitea, &ledger, person).await?;
        let team = gitea
            .project_team(&gitea_org, &model::project_team(project))
            .await?;
        for repo in &repos {
            gitea.add_team_repo(team.id, &gitea_org, repo).await?;
        }
        gitea.add_member(team.id, &account.login).await?;
        let seat = model::ProjectSeat { project, org };
        let new = !account.projects.contains(&seat);
        self.link_person(account, Some(org), None).await?;
        self.mutate(|ledger| {
            if let Some(link) = ledger.people.iter_mut().find(|p| p.person == person)
                && !link.projects.contains(&seat)
            {
                link.projects.push(seat);
            }
            Ok(())
        })
        .await
        .map_err(denied_error)?;
        if new && let Some(audit) = &self.audit {
            audit
                .note(
                    caller,
                    AuditEvent::in_reached(reached, RUNNER_GEAR, PROJECT_ADMITTED)
                        .on(project.to_string())
                        .with(serde_json::json!({ "repositories": repos.len() })),
                )
                .await;
        }
        Ok(())
    }

    /// `person` no longer works in `projects` (#1330): their account leaves
    /// those projects' teams. Asked by the core when their access there was
    /// taken away or narrowed; the core's access change is what the audit
    /// keeps.
    pub async fn leave_projects(&self, person: Uuid, projects: &[Uuid]) -> anyhow::Result<()> {
        let (ledger, _) = self.backing.load().await?;
        let Some(link) = ledger.person(person).cloned() else {
            return Ok(());
        };
        let seats: Vec<model::ProjectSeat> = link
            .projects
            .iter()
            .filter(|s| projects.contains(&s.project))
            .copied()
            .collect();
        if seats.is_empty() {
            return Ok(());
        }
        let Some(installation) = ledger.settings.installation.clone() else {
            return Ok(());
        };
        let access = self.backing.admin_access(&installation).await?;
        let gitea = GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token);
        for seat in &seats {
            let Some(gitea_org) = ledger
                .request(seat.org)
                .and_then(|r| r.progress.gitea_org.clone())
            else {
                continue;
            };
            if let Some(team) = gitea
                .team_named(&gitea_org, &model::project_team(seat.project))
                .await?
            {
                gitea.remove_member(team.id, &link.login).await?;
            }
        }
        self.mutate(|ledger| {
            if let Some(link) = ledger.people.iter_mut().find(|p| p.person == person) {
                link.projects.retain(|s| !seats.contains(s));
            }
            Ok(())
        })
        .await
        .map_err(denied_error)
    }

    /// IDE session `session` ended: `person`'s tokens made for it go.
    pub async fn end_session_tokens(&self, person: Uuid, session: Uuid) -> anyhow::Result<()> {
        let (ledger, _) = self.backing.load().await?;
        let (Some(link), Some(installation)) =
            (ledger.person(person), ledger.settings.installation.clone())
        else {
            return Ok(());
        };
        let access = self.backing.admin_access(&installation).await?;
        let gitea = GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token);
        let password = one_time_password();
        gitea.set_password(&link.login, &password).await?;
        let tag = session.simple().to_string();
        gitea
            .drop_person_tokens(&link.login, &password, |_, t| t.starts_with(&tag))
            .await
    }

    /// The person linked to Gitea user `gitea_id`, if any.
    pub async fn person_of(&self, gitea_id: i64) -> anyhow::Result<Option<Uuid>> {
        let (ledger, _) = self.backing.load().await?;
        Ok(ledger
            .people
            .iter()
            .find(|p| p.gitea_id == gitea_id && gitea_id > 0)
            .map(|p| p.person))
    }

    /// Person `person` left organization `org`: their account leaves the
    /// space's people team, and once it is in no space its session tokens
    /// are deleted.
    pub async fn forget_person(&self, org: Uuid, person: Uuid) -> anyhow::Result<()> {
        let (ledger, _) = self.backing.load().await?;
        let Some(link) = ledger.person(person).cloned() else {
            return Ok(());
        };
        let Some(installation) = ledger.settings.installation.clone() else {
            return Ok(());
        };
        let access = self.backing.admin_access(&installation).await?;
        let gitea = GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token);
        if let Some(gitea_org) = ledger
            .request(org)
            .and_then(|r| r.progress.gitea_org.clone())
        {
            if let Some(team) = gitea.team_named(&gitea_org, model::PEOPLE_TEAM).await? {
                gitea.remove_member(team.id, &link.login).await?;
            }
            for seat in link.projects.iter().filter(|s| s.org == org) {
                if let Some(team) = gitea
                    .team_named(&gitea_org, &model::project_team(seat.project))
                    .await?
                {
                    gitea.remove_member(team.id, &link.login).await?;
                }
            }
        }
        let login = link.login.clone();
        let left = self.link_person(link, None, Some(org)).await?;
        if left.is_empty() {
            let password = one_time_password();
            gitea.set_password(&login, &password).await?;
            gitea
                .drop_person_tokens(&login, &password, |_, _| true)
                .await?;
        }
        Ok(())
    }

    /// Person `person`'s own Gitea account: the linked one while Gitea still
    /// has it under the same id, else theirs by name and marker, else a new
    /// restricted one.
    async fn person_account(
        &self,
        gitea: &GiteaAdmin,
        ledger: &Ledger,
        person: Uuid,
    ) -> anyhow::Result<PersonAccount> {
        let linked = ledger.person(person);
        if let Some(link) = linked
            && gitea
                .user(&link.login)
                .await?
                .is_some_and(|u| u.id == link.gitea_id)
        {
            return Ok(link.clone());
        }
        let login = model::person_login(person);
        let marker = model::person_marker(person);
        let user = match gitea.user(&login).await? {
            Some(user) if user.full_name.contains(&marker) => user,
            Some(_) => anyhow::bail!("the Gitea user `{login}` is somebody else's"),
            None => {
                gitea
                    .create_user(
                        &login,
                        &marker,
                        &service_email(&login, gitea.root()),
                        &one_time_password(),
                    )
                    .await?;
                gitea
                    .user(&login)
                    .await?
                    .filter(|u| u.full_name.contains(&marker))
                    .ok_or_else(|| anyhow!("Gitea did not make the user `{login}`"))?
            }
        };
        anyhow::ensure!(user.id > 0, "Gitea did not say the id of `{login}`");
        Ok(PersonAccount {
            person,
            login,
            gitea_id: user.id,
            orgs: linked.map(|l| l.orgs.clone()).unwrap_or_default(),
            projects: linked.map(|l| l.projects.clone()).unwrap_or_default(),
            linked_at: now(),
        })
    }

    /// Keep `account`'s link, with `add` among its organizations and
    /// `remove` not; answers the organizations it is left in.
    async fn link_person(
        &self,
        account: PersonAccount,
        add: Option<Uuid>,
        remove: Option<Uuid>,
    ) -> anyhow::Result<Vec<Uuid>> {
        self.mutate(|ledger| {
            let mut link = account.clone();
            if let Some(kept) = ledger.person(link.person) {
                link.orgs = kept.orgs.clone();
                link.projects = kept.projects.clone();
            }
            if let Some(org) = add
                && !link.orgs.contains(&org)
            {
                link.orgs.push(org);
            }
            if let Some(org) = remove {
                link.orgs.retain(|o| *o != org);
                link.projects.retain(|s| s.org != org);
            }
            let left = link.orgs.clone();
            ledger.people.retain(|p| p.person != link.person);
            ledger.people.push(link);
            Ok(left)
        })
        .await
        .map_err(denied_error)
    }

    /// The installation Git as the ledger names it (for the deployment's seed).
    pub async fn installation_setting(&self) -> anyhow::Result<Option<Installation>> {
        self.installation().await
    }

    /// Record the installation Git the deployment's seed connected; the
    /// caller is the gear itself, at start.
    pub async fn record_installation(&self, mut installation: Installation) -> anyhow::Result<()> {
        installation.updated_at = Some(now());
        self.mutate(|ledger| {
            ledger.settings.installation = Some(installation.clone());
            Ok(())
        })
        .await
        .map_err(denied_error)
    }

    /// Make the organization's Git space: every step checked against Gitea
    /// and recorded when done, so running it again continues where it
    /// stopped. On success the request is `ready`; on failure it is `failed`
    /// with the reason, and the error is returned for the run to retry. The
    /// organization is the one `reached` reached: the run's own.
    pub async fn provision(&self, reached: &Reached) -> anyhow::Result<GitSpaceRequest> {
        let org = reached.tenant();
        match self.provision_steps(reached).await {
            Ok(r) => Ok(r),
            Err(e) => {
                let error = format!("{e:#}");
                let _ = self.record_failure(org, &error).await;
                Err(e)
            }
        }
    }

    async fn record_progress(&self, org: Uuid, progress: &Progress) -> anyhow::Result<()> {
        self.mutate(|ledger| {
            let r = ledger.request_mut(org).ok_or(Refusal::NotFound)?;
            r.progress = progress.clone();
            r.updated_at = now();
            Ok(())
        })
        .await
        .map_err(denied_error)
    }

    pub async fn protection(
        &self,
        org: Uuid,
        connection: Uuid,
        repo: &str,
        approvals: Option<u32>,
    ) -> anyhow::Result<serde_json::Value> {
        let (id, owner) = self.ready_space(org).await?.ok_or(Refusal::NotFound)?;
        anyhow::ensure!(
            id == connection
                && repo
                    .split_once('/')
                    .is_some_and(|(o, name)| o.eq_ignore_ascii_case(&owner)
                        && !name.is_empty()
                        && !name.contains('/')
                        && !matches!(name, "." | "..")),
            "not a repository in this Git space"
        );
        let install = self.installation().await?.ok_or(Refusal::NoInstallation)?;
        let access = self.backing.admin_access(&install).await?;
        GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token)
            .protection(repo, approvals)
            .await
    }
    pub async fn ci_runner(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        action: studio_kit_ports::git_space::RunnerAction,
    ) -> Result<studio_kit_ports::git_space::RunnerStatus, Denied> {
        use studio_kit_ports::git_space::RunnerAction;
        if action != RunnerAction::Status {
            self.require_admin(ctx).await?
        } else if !self.authority.owns(ctx, org).await
            && !self.authority.is_platform_admin(ctx).await
        {
            return Err(Denied::OwnerRequired);
        }
        let reached = self
            .authority
            .reach(ctx, org)
            .await
            .ok_or(Denied::NotFound)?;
        let (_, owner) = self.ready_space(org).await?.ok_or(Refusal::NotFound)?;
        let install = self.installation().await?.ok_or(Refusal::NoInstallation)?;
        let access = self.backing.admin_access(&install).await?;
        let admin = GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token);
        let config = self.runner_config().await?;
        // No stored settings and no deployment variables: an unconfigured
        // installation, answered as such rather than as an internal error.
        if matches!(config, RunnerConfig::Environment) && !runner_config::environment_set() {
            return Err(Refusal::NoRunnerSettings.into());
        }
        Ok(super::runners::reconcile(
            &admin,
            self.backing.as_ref(),
            &reached,
            &owner,
            action,
            &config,
        )
        .await?)
    }

    /// What a runner is provisioned with, read now: the stored settings with
    /// their own token, else the deployment's variables.
    async fn runner_config(&self) -> anyhow::Result<RunnerConfig> {
        Ok(match self.backing.load().await?.0.settings.runners {
            Some(settings) => RunnerConfig::Stored {
                settings,
                token: self.backing.runner_cluster_token().await?,
            },
            None => RunnerConfig::Environment,
        })
    }

    async fn runner_settings_view(&self) -> Result<RunnerSettingsView, Denied> {
        let stored = self.backing.load().await?.0.settings.runners;
        let token_set = self.backing.runner_cluster_token().await?.is_some();
        Ok(RunnerSettingsView {
            stored,
            token_set,
            environment: runner_config::environment_set(),
        })
    }

    /// The runner settings, for a platform administrator.
    pub async fn runner_settings(
        &self,
        ctx: &SecurityContext,
    ) -> Result<RunnerSettingsView, Denied> {
        self.require_admin(ctx).await?;
        self.runner_settings_view().await
    }

    /// Store the runner settings, a platform administrator's: each checked
    /// as provisioning needs it, the token kept in credstore when given (and
    /// required when none is kept). From now on they win over the
    /// deployment's variables.
    pub async fn set_runner_settings(
        &self,
        ctx: &SecurityContext,
        input: RunnerSettingsInput,
    ) -> Result<RunnerSettingsView, Denied> {
        self.require_admin(ctx).await?;
        let bad = |why: &'static str| Denied::Refused(Refusal::BadText(why));
        let cluster_url = runner_config::checked_url(&input.cluster_url).map_err(bad)?;
        let cluster_ca = runner_config::checked_ca(&input.cluster_ca).map_err(bad)?;
        let runner_image = runner_config::checked_image(&input.runner_image).map_err(bad)?;
        let job_image = runner_config::checked_image(&input.job_image).map_err(bad)?;
        let token = input
            .cluster_token
            .as_deref()
            .map(runner_config::checked_token)
            .transpose()
            .map_err(bad)?;
        if token.is_none() && self.backing.runner_cluster_token().await?.is_none() {
            return Err(bad(
                "the runner cluster's token is required: none is kept yet",
            ));
        }
        let attempt = self
            .attempt(
                ctx,
                RUNNER_SETTINGS_CHANGED,
                json!({ "token_replaced": token.is_some() }),
            )
            .await?;
        let settings = RunnerSettings {
            cluster_url,
            cluster_ca,
            runner_image,
            job_image,
            updated_at: Some(now()),
            updated_by: Some(ctx.subject_id().to_string()),
        };
        // The token first: should the ledger then not be written, the new
        // token goes to the address stored before, never the old token to a
        // new address.
        let result = async {
            if let Some(token) = &token {
                self.backing
                    .keep_runner_cluster_token(Some(token))
                    .await
                    .map_err(Denied::from)?;
            }
            self.mutate(|ledger| {
                ledger.settings.runners = Some(settings.clone());
                Ok(())
            })
            .await
        }
        .await;
        close(attempt, &result).await;
        result?;
        self.runner_settings_view().await
    }

    /// Clear the stored runner settings and the runner cluster's token, a
    /// platform administrator's: the deployment's variables count again.
    /// Refused when nothing is stored.
    pub async fn clear_runner_settings(&self, ctx: &SecurityContext) -> Result<(), Denied> {
        self.require_admin(ctx).await?;
        let stored = self.backing.load().await?.0.settings.runners.is_some();
        let token = self.backing.runner_cluster_token().await?.is_some();
        if !stored && !token {
            return Err(Refusal::NoRunnerSettings.into());
        }
        let attempt = self
            .attempt(ctx, RUNNER_SETTINGS_CLEARED, Value::Null)
            .await?;
        // The settings first, so nothing provisions with them while the
        // token goes.
        let result = async {
            self.mutate(|ledger| {
                ledger.settings.runners = None;
                Ok(())
            })
            .await?;
            self.backing
                .keep_runner_cluster_token(None)
                .await
                .map_err(Denied::from)
        }
        .await;
        close(attempt, &result).await;
        result
    }

    /// A gated change of the runner settings, written ahead (ADR-0092 D6) on
    /// the platform's root: refused, nothing changed, where the edition
    /// guarantees the audit and the attempt is not kept.
    async fn attempt(
        &self,
        ctx: &SecurityContext,
        action: &'static str,
        detail: Value,
    ) -> Result<Option<Attempt>, Denied> {
        let Some(audit) = &self.audit else {
            return Ok(None);
        };
        let event = AuditEvent::new(ctx, PLATFORM_ROOT_TENANT, RUNNER_GEAR, action)
            .on("runner-settings")
            .with(detail);
        audit
            .attempt(ctx, event)
            .await
            .map(Some)
            .map_err(|unavailable| Denied::Unavailable(unavailable.detail()))
    }
    async fn provision_steps(&self, reached: &Reached) -> anyhow::Result<GitSpaceRequest> {
        let org = reached.tenant();
        let (ledger, _) = self.backing.load().await?;
        let request = ledger.request(org).cloned().ok_or(Refusal::NotFound)?;
        if request.status == STATUS_READY {
            return Ok(request);
        }
        if !matches!(request.status.as_str(), STATUS_PROVISIONING | STATUS_FAILED) {
            return Err(Refusal::WrongStatus(request.status).into());
        }
        let installation = ledger
            .settings
            .installation
            .clone()
            .ok_or(Refusal::NoInstallation)?;
        let access = self.backing.admin_access(&installation).await?;
        let gitea = GiteaAdmin::new(self.http.clone(), &access.base_url, &access.token);
        let marker = model::marker(org);
        let mut progress = request.progress.clone();

        // 1. The organization, private, marked as this Studio organization's.
        let gitea_org = match progress.gitea_org.clone() {
            Some(name) => {
                if gitea.org(&name).await?.is_none()
                    && gitea
                        .create_org(&name, &request.organization_name, &marker)
                        .await?
                        == Created::Taken
                {
                    anyhow::bail!("the Gitea organization `{name}` was taken by somebody else");
                }
                name
            }
            None => {
                let base = model::base_name(&request.organization_name, org);
                let mut chosen = None;
                for n in 1..=MAX_CANDIDATES {
                    let name = model::candidate(&base, n);
                    match gitea.org(&name).await? {
                        Some(existing) if existing.description.contains(&marker) => {
                            chosen = Some(name);
                            break;
                        }
                        Some(_) => continue,
                        None => {
                            if gitea
                                .create_org(&name, &request.organization_name, &marker)
                                .await?
                                == Created::Made
                            {
                                chosen = Some(name);
                                break;
                            }
                        }
                    }
                }
                chosen.ok_or_else(|| {
                    anyhow!(
                        "no free Gitea organization name after {MAX_CANDIDATES} tries of `{base}`"
                    )
                })?
            }
        };
        if progress.gitea_org.as_deref() != Some(gitea_org.as_str()) {
            progress.gitea_org = Some(gitea_org.clone());
            self.record_progress(org, &progress).await?;
        }

        // 2. The service user: restricted, private, marked. Its password is
        // made here and lives only until its token is made.
        let mut password: Option<String> = None;
        let user = match progress.service_user.clone() {
            Some(name) => {
                if gitea.user(&name).await?.is_none() {
                    let pw = one_time_password();
                    if gitea
                        .create_user(&name, &marker, &service_email(&name, gitea.root()), &pw)
                        .await?
                        == Created::Taken
                    {
                        anyhow::bail!("the Gitea user `{name}` was taken by somebody else");
                    }
                    password = Some(pw);
                }
                name
            }
            None => {
                let base = model::service_user_base(&gitea_org);
                let mut chosen = None;
                for n in 1..=MAX_CANDIDATES {
                    let name = model::candidate(&base, n);
                    match gitea.user(&name).await? {
                        Some(existing) if existing.full_name.contains(&marker) => {
                            chosen = Some(name);
                            break;
                        }
                        Some(_) => continue,
                        None => {
                            let pw = one_time_password();
                            if gitea
                                .create_user(
                                    &name,
                                    &marker,
                                    &service_email(&name, gitea.root()),
                                    &pw,
                                )
                                .await?
                                == Created::Made
                            {
                                password = Some(pw);
                                chosen = Some(name);
                                break;
                            }
                        }
                    }
                }
                chosen.ok_or_else(|| {
                    anyhow!("no free Gitea user name after {MAX_CANDIDATES} tries of `{base}`")
                })?
            }
        };
        if progress.service_user.as_deref() != Some(user.as_str()) {
            progress.service_user = Some(user.clone());
            self.record_progress(org, &progress).await?;
        }

        // 3. The team with write on every repository, which may create them.
        let team = match progress.team_id {
            Some(id) if gitea.team(id).await?.is_some() => id,
            _ => match gitea.team_named(&gitea_org, TEAM_NAME).await? {
                Some(t) => t.id,
                None => gitea.create_team(&gitea_org, TEAM_NAME).await?.id,
            },
        };
        if progress.team_id != Some(team) {
            progress.team_id = Some(team);
            progress.member_added = false;
            self.record_progress(org, &progress).await?;
        }

        // 4. The service user in the team.
        if !progress.member_added {
            gitea.add_member(team, &user).await?;
            progress.member_added = true;
            self.record_progress(org, &progress).await?;
        }

        // 5. The organization's Studio connection, with a token of the
        // service user's. A connection made earlier and still there is kept.
        let own = self.backing.organization_connections(reached).await?;
        let kept = progress
            .connection_id
            .filter(|id| own.iter().any(|c| c.id == *id));
        if kept.is_none() {
            let pw = match password.take() {
                Some(pw) => pw,
                None => {
                    let pw = one_time_password();
                    gitea.set_password(&user, &pw).await?;
                    pw
                }
            };
            let token = gitea
                .issue_token(&user, &pw, TOKEN_NAME, &SERVICE_TOKEN_SCOPES)
                .await?;
            drop(pw);
            let id = self
                .backing
                .create_organization_connection(reached, CONNECTION_LABEL, gitea.root(), &token)
                .await?;
            progress.connection_id = Some(id);
        }

        self.backing
            .reconcile_hook(reached, &gitea, &gitea_org)
            .await?;
        self.mutate(|ledger| {
            let r = ledger.request_mut(org).ok_or(Refusal::NotFound)?;
            r.progress = progress.clone();
            r.status = STATUS_READY.to_owned();
            r.last_error = None;
            r.updated_at = now();
            Ok(r.clone())
        })
        .await
        .map_err(denied_error)
    }
}

/// Close a gated change's attempt with how it ended (never a secret).
async fn close<T>(attempt: Option<Attempt>, result: &Result<T, Denied>) {
    let Some(attempt) = attempt else {
        return;
    };
    match result {
        Ok(_) => attempt.done(Value::Null).await,
        Err(Denied::Refused(r)) => attempt.refused(r.message()).await,
        Err(Denied::Failed(e)) => attempt.failed(format!("{e:#}")).await,
        Err(Denied::Unavailable(why)) => attempt.failed(why.clone()).await,
        Err(Denied::PlatformAdminRequired | Denied::OwnerRequired | Denied::NotFound) => {
            attempt.refused("not allowed").await
        }
    }
}

/// A refusal of the ledger's own as an error, for the provisioning run.
fn denied_error(d: Denied) -> anyhow::Error {
    match d {
        Denied::Refused(r) => r.into(),
        Denied::Failed(e) => e,
        Denied::Unavailable(why) => anyhow!(why),
        Denied::PlatformAdminRequired => anyhow!("only a platform administrator may"),
        Denied::OwnerRequired => anyhow!("only the organization's owner may"),
        Denied::NotFound => anyhow!("no such organization"),
    }
}
