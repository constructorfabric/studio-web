use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use account_management_sdk::AccountManagementClient;
use anyhow::{Context, anyhow};
use async_trait::async_trait;
use credstore_sdk::{CredStoreClientV1, SecretRef};
use tokio::sync::RwLock;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::access::{NotReachable, TermsPending, WorkspaceAccess};
use super::config::StudioSessionConfig;
use super::driver::{AdoptedSession, LaunchSpec, LocalBind, SessionAddress, SessionDriver};
use super::presence::{BrowserPresence, Presence};

#[derive(Debug)]
pub(crate) struct SizeUnavailable;

impl std::fmt::Display for SizeUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unknown or disallowed session size")
    }
}

impl std::error::Error for SizeUnavailable {}

/// The edition guarantees closed session egress (#1224) and the runtime does
/// not confine it: no session starts until it does.
#[derive(Debug)]
pub(crate) struct EgressNotClosed;

/// A listed session as the cache keeps it. `Running` is carried over from
/// `previous` only (see `refresh`).
fn adopted(a: AdoptedSession, previous: &HashMap<Uuid, Session>) -> Session {
    let id = session_id_for_owner(a.workspace_id, a.owner.as_deref());
    let was_running = previous
        .get(&id)
        .is_some_and(|p| p.state == SessionState::Running);
    Session {
        id,
        workspace_id: a.workspace_id,
        tenant_id: a.tenant_id,
        handle: a.handle,
        address: a.address,
        state: match (a.running, was_running) {
            (false, _) => SessionState::Stopped,
            (true, true) => SessionState::Running,
            (true, false) => SessionState::Starting,
        },
        created_at_epoch_secs: if a.created_at_epoch_secs == 0 {
            now_secs()
        } else {
            a.created_at_epoch_secs
        },
        launch_id: a.launch_id,
        sources: a.sources,
        session_token: a.session_token,
        control_token: a.control_token,
        ide: crate::ide_runtime::of_label(a.ide.as_deref()),
        owner: a.owner,
        limit_org: a.limit_org,
        size: a.size,
    }
}

impl std::fmt::Display for EgressNotClosed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "this installation guarantees closed session egress and the session runtime \
             does not confine it",
        )
    }
}

impl std::error::Error for EgressNotClosed {}

/// `url` as the session should reach it: the first `<from> <to>` pair of
/// `rules` (`;` or newline separated) whose `<from>` starts it puts `<to>` in
/// its place; otherwise `url` itself (#1224).
pub(crate) fn rewrite_git_url(url: &str, rules: &str) -> String {
    rules
        .split([';', '\n'])
        .filter_map(|pair| {
            let mut parts = pair.split_whitespace();
            match (parts.next(), parts.next(), parts.next()) {
                (Some(from), Some(to), None) => Some((from, to)),
                _ => None,
            }
        })
        .find_map(|(from, to)| url.strip_prefix(from).map(|rest| format!("{to}{rest}")))
        .unwrap_or_else(|| url.to_owned())
}

const SESSION_LABEL: &str = "cf.studio.session";
const WS_LABEL: &str = "cf.studio.workspace_id";
const TENANT_LABEL: &str = "cf.studio.tenant_id";
/// The member privilege opening a session needs on the roles model (#1311).
const SESSION_OPEN: &str = "session.open";
const PORT_LABEL: &str = "cf.studio.port";
const LAUNCH_LABEL: &str = "cf.studio.launch_id";
/// Who a session is, for an IDE that runs one person per session
/// (ADR-0080 §7): the subject id. Absent on a shared session.
pub(crate) const OWNER_LABEL: &str = "cf.studio.owner";
/// The organization whose limits count a session (ADR-0085): set only when a
/// unit of `studio.sessions.running` was held for it, so whoever ends the
/// session -- a stop, a reaper, another replica -- knows what to give back.
pub(crate) const LIMIT_ORG_LABEL: &str = "cf.studio.limit_org";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Starting,
    Running,
    Stopped,
}

impl SessionState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopped => "stopped",
        }
    }
}

/// One workspace source: a git repository cloned on first launch, or a
/// backend-host folder bind-mounted into the workspace.
#[derive(Debug, Clone)]
pub struct RepoSpec {
    /// Directory name under /workspace — `[a-z0-9_-]+`.
    pub name: String,
    pub kind: RepoKind,
    /// Clone URL (kind = Git).
    pub url: Option<String>,
    /// Host directory (kind = Local).
    pub path: Option<String>,
    /// Mount/clone target relative to the workspace root (defaults to
    /// `name`). Lets a live working copy shadow a materialized source,
    /// e.g. `.workspace-sources/hypotheses/csh_hypotheses_back`.
    pub target: Option<String>,
    pub branch: Option<String>,
    /// Resolved PAT (kind = Git, private repos). Never persisted.
    pub token: Option<String>,
    /// In the organization's Git space, in a shared session: the session's
    /// credential helper asks each window's person's own token for it
    /// (#1330), and falls back to `token`.
    pub person_token: bool,
    /// `token` is the launching person's own, fetched for a one-person
    /// session. The launch decides whose the session is; a shared one never
    /// carries it, and the source is marked [`Self::person_token`] instead.
    pub own_token: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoKind {
    Git,
    Local,
}

/// What one reaping pass did. Reported as a `session.reap` run's summary, so
/// "nothing expired" and "three stopped, one refused" are told apart in the
/// history rather than only in a log line.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct ReapOutcome {
    /// Sessions the runtime showed as past their maximum age.
    #[serde(default)]
    pub expired: usize,
    #[serde(default)]
    pub stopped: usize,
    /// Ones the driver refused to stop. They stay, and the next pass tries
    /// again.
    #[serde(default)]
    pub failed: usize,
    /// Sessions stopped because no browser had them open for
    /// `idle_session_secs` — mostly ones the portal started ahead of a click
    /// that never came. Counted apart from `expired`, which is age alone.
    #[serde(default)]
    pub idle: usize,
}

/// Asks a running session how long it has been without a browser.
///
/// The session is the one that knows: on Kubernetes every replica proxies
/// some of its traffic and none sees all of it, and on Docker the browser
/// talks to it directly. A seam rather than a call in place so the reaper's
/// rule can be tested without an IDE.
#[async_trait]
pub trait SessionActivity: Send + Sync {
    /// Seconds since a browser last had the IDE open (0 while one has), or
    /// `None` when the session cannot say: it is unreachable, it has no
    /// control API, or it is an image from before it reported this. `None`
    /// is never a reason to stop anything.
    ///
    /// `control` is the session's IDE runtime's endpoint (ADR-0080): the path
    /// and the header the token goes on are the runtime's, not the core's.
    async fn idle_secs(
        &self,
        base_url: &str,
        control: &crate::ide_runtime::IdeControl,
        token: &str,
    ) -> Option<u64>;
}

/// [`SessionActivity`] over the session's control API (`getRuntimeStatus`,
/// the same call the IDE bridge makes).
pub struct ControlApiActivity {
    http: reqwest::Client,
}

impl ControlApiActivity {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap_or_default(),
        }
    }
}

impl Default for ControlApiActivity {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl SessionActivity for ControlApiActivity {
    async fn idle_secs(
        &self,
        base_url: &str,
        control: &crate::ide_runtime::IdeControl,
        token: &str,
    ) -> Option<u64> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Status {
            idle_secs: Option<u64>,
        }
        let response = self
            .http
            .post(format!("{base_url}{}/getRuntimeStatus", control.path))
            .header(control.header, token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        response.json::<Status>().await.ok()?.idle_secs
    }
}

/// UUIDv5 namespace for a session's deterministic id.
const SESSION_NS: Uuid = Uuid::from_u128(0x4a1e_63b8_0d57_4c92_8f3a_e05d_71c4_9b26);

/// The id of the session for a workspace.
///
/// Derived rather than drawn at random, because the workspace already
/// identifies the session: the service admits one live session per workspace,
/// and the runtime names it after the workspace too
/// (`cf-studio-session-<workspace>`). A random id was a third name for the
/// same thing, and one that only the process which drew it knew — a restart
/// re-drew it on adoption, and a second replica would draw a different one for
/// the same container. Deriving it means every process, before or after a
/// restart, calls that session by the same name.
pub fn session_id_for(workspace_id: Uuid) -> Uuid {
    Uuid::new_v5(&SESSION_NS, workspace_id.as_bytes())
}

/// The id of a session for a workspace and, when its IDE runs one person per
/// session (no `shared_session`, ADR-0080 §7), the person it is for.
///
/// A shared session (`owner` = `None`) keeps [`session_id_for`]'s id, so every
/// Theia session is called what it always was. A person's own session is
/// derived from both, the same way and for the same reason: every replica,
/// before or after a restart, calls it by the same name.
pub fn session_id_for_owner(workspace_id: Uuid, owner: Option<&str>) -> Uuid {
    match owner {
        None => session_id_for(workspace_id),
        Some(owner) => {
            let mut name = workspace_id.as_bytes().to_vec();
            name.push(b'/');
            name.extend_from_slice(owner.as_bytes());
            Uuid::new_v5(&SESSION_NS, &name)
        }
    }
}

/// What a session is called on the runtime and on disk: the container or Pod
/// name, and its directory under the workspaces root. A shared session is
/// named after its workspace, as always; a person's own session adds eight
/// hex digits of its id, which keeps a Pod name within 63 characters.
fn session_names(workspace_id: Uuid, owner: Option<&str>) -> (String, String) {
    match owner {
        None => (
            format!("cf-studio-session-{workspace_id}"),
            workspace_id.to_string(),
        ),
        Some(_) => {
            let id = session_id_for_owner(workspace_id, owner)
                .simple()
                .to_string();
            let dir = format!("{workspace_id}-{}", &id[..8]);
            (format!("cf-studio-session-{dir}"), dir)
        }
    }
}

#[derive(Debug, Clone)]
pub struct Session {
    pub size: Option<super::driver::SessionSize>,
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub tenant_id: Uuid,
    /// Driver handle: container id (Docker) or Pod name (Kubernetes).
    pub handle: String,
    /// Where the driver exposes this session.
    pub address: SessionAddress,
    pub state: SessionState,
    pub created_at_epoch_secs: u64,
    /// One per launch, carried by the runtime as `cf.studio.launch_id`; `None`
    /// for a session launched by a backend that did not write it.
    pub launch_id: Option<Uuid>,
    /// Human-readable source summaries, e.g. "docs (git)".
    pub sources: Vec<String>,
    /// Per-session access token: the in-container gate only serves requests
    /// carrying it (first visit `?token=…` → HttpOnly cookie). Scoped to
    /// this one session; NOT the caller's platform token. Empty for
    /// sessions adopted from an older image (gate disabled there anyway).
    pub session_token: String,
    /// Per-session S2S control token for the IDE bridge (ADR-0022).
    /// Minted only when `ide_control_enabled`; empty otherwise and for
    /// adopted sessions. Never handed to the browser — distinct from
    /// `session_token`.
    pub control_token: String,
    /// The IDE it runs, kept for its life (ADR-0080 §6): from the launch, or
    /// from the runtime's [`crate::ide_runtime::LABEL`] label on adoption.
    /// `None` for a runtime this build no longer has: such a session can be
    /// listed and stopped, and nothing else.
    pub ide: Option<&'static crate::ide_runtime::IdeRuntime>,
    /// The person a one-person session is for (their subject id, the
    /// [`OWNER_LABEL`] label); `None` for a shared session. Only its owner
    /// reads it, so only its owner is handed its gate token.
    pub owner: Option<String>,
    /// The organization whose limits count it ([`LIMIT_ORG_LABEL`]); `None`
    /// when nothing was held for it.
    pub limit_org: Option<Uuid>,
}

impl Session {
    /// Whether `ctx`'s person may have this session: anyone who reaches its
    /// workspace for a shared one, its owner alone for a one-person one.
    pub fn is_for(&self, ctx: &SecurityContext) -> bool {
        self.owner
            .as_deref()
            .is_none_or(|owner| owner == ctx.subject_id().to_string())
    }
}

impl Session {
    /// The readiness probe's idempotency key: one per launch of this session.
    /// Not the gate token — the key is stored in the clear.
    pub fn readiness_key(&self) -> String {
        match self.launch_id {
            Some(launch) => format!("{}:{launch}", self.id),
            // Launched before the label existed: its creation time is the best there is.
            None => format!("{}:{}", self.id, self.created_at_epoch_secs),
        }
    }
}

/// What the runtime last said its sessions were, and when it said it.
///
/// This is a cache, not a registry. The Docker daemon and the Kubernetes API
/// are what know which sessions exist — they create them, they outlive this
/// process, and they are the same answer for every replica. Keeping a copy
/// here only spares the IDE proxy a driver call per request.
#[derive(Default)]
struct SessionCache {
    /// `None` until the first listing: an empty map and "never asked" are
    /// different answers, and only the second one must go and ask.
    listed_at: Option<Instant>,
    by_id: HashMap<Uuid, Session>,
}

/// A session's people's own Git space tokens: per person, the token and the
/// second it was made.
type PeopleGitTokens = HashMap<Uuid, (String, u64)>;

pub struct SessionService {
    cfg: StudioSessionConfig,
    driver: Arc<dyn SessionDriver>,
    sessions: RwLock<SessionCache>,
    /// Resolves repo access tokens (PATs) stored as credstore secrets.
    credstore: RwLock<Option<Arc<dyn CredStoreClientV1>>>,
    /// Reads the caller's IdP record, for a session's commit authorship.
    /// Wired the same way and just as optionally as `credstore`: a backend
    /// without it still launches sessions, their commits just keep the
    /// product's name.
    account_management: RwLock<Option<Arc<dyn AccountManagementClient>>>,
    /// Answers whether a caller reaches a workspace at all. Wired from the same
    /// account-management client beside it, behind a trait so the rule can be
    /// tested without one (see `access.rs`). `None` means unwired, and an
    /// authorization question nobody can answer is refused rather than waved
    /// through.
    access: RwLock<Option<Arc<dyn WorkspaceAccess>>>,
    /// Where studio-user's platform-access port is found, per launch
    /// (ADR-0081 §3): the terms a caller has yet to accept. Unwired, or no
    /// port in the hub, gates nothing.
    hub: RwLock<Option<Arc<toolkit::client_hub::ClientHub>>>,
    /// Whose key a model call goes out on, for the model names a session's
    /// agents ask for ([`SessionService::agent_model_env`]). `None`: the
    /// [`super::sdk::SessionModelNames`] from the hub.
    model_names: RwLock<Option<Arc<dyn super::sdk::SessionModelNames>>>,
    /// An organization's narrowing of the IDE boundary (#1146). `None`: the
    /// [`studio_kit_ports::ide_boundary::OrganizationBoundary`] from the hub.
    org_boundary: RwLock<Option<Arc<dyn studio_kit_ports::ide_boundary::OrganizationBoundary>>>,
    /// Where a session's agents reach their models
    /// ([`SessionService::agent_proxy_env`]). `None`: the
    /// [`super::sdk::SessionEnv`] from the hub.
    session_env: RwLock<Option<Arc<dyn super::sdk::SessionEnv>>>,
    /// Wakes the background image keeper (see [`Self::image_keeper`]) for a
    /// refresh pull. Launch requests never pull inline: a registry pull of a
    /// ~1.5 GB image takes minutes and the gateway deadline is 30 s.
    pull_notify: tokio::sync::Notify,
    /// How the reaper learns a session has gone without a browser.
    activity: Arc<dyn SessionActivity>,
    /// The browser traffic the IDE proxy has passed, per session: the
    /// reaper's other witness, and the one that sees every Kubernetes session
    /// whatever its IDE (see `presence.rs`).
    presence: Arc<BrowserPresence>,
    /// Each shared session's people on the IDE proxy, and the people cut off
    /// one (#1311, `persons.rs`).
    persons: Arc<super::persons::PersonConnections>,
    /// One launch at a time per session id. The portal starts a project's
    /// session in the background when the project is opened, and the person
    /// may click Open IDE before that answer is back: two creates racing for
    /// one name used to end with the second launch destroying the first's
    /// Pod (the driver clears the name before it creates). Held from the
    /// reuse check to the cache write, so the second create finds the first's
    /// session and reuses it. Per process — the chart runs one replica while
    /// sessions are on.
    launching: std::sync::Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
    /// The people's own Git space tokens handed out per session (#1330):
    /// reused for an hour, and taken back when the session ends. Per process,
    /// like `launching`.
    git_tokens: std::sync::Mutex<HashMap<Uuid, PeopleGitTokens>>,
    /// The admission port a test counts with, in place of the hub's.
    #[cfg(test)]
    admission: std::sync::Mutex<Option<(crate::admission::Admission, Uuid)>>,
}

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl SessionService {
    pub fn new(cfg: StudioSessionConfig, driver: Arc<dyn SessionDriver>) -> Arc<Self> {
        Self::with_activity(cfg, driver, Arc::new(ControlApiActivity::new()))
    }

    pub fn with_activity(
        cfg: StudioSessionConfig,
        driver: Arc<dyn SessionDriver>,
        activity: Arc<dyn SessionActivity>,
    ) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            driver,
            sessions: RwLock::new(SessionCache::default()),
            credstore: RwLock::new(None),
            account_management: RwLock::new(None),
            access: RwLock::new(None),
            hub: RwLock::new(None),
            model_names: RwLock::new(None),
            org_boundary: RwLock::new(None),
            session_env: RwLock::new(None),
            pull_notify: tokio::sync::Notify::new(),
            activity,
            presence: Arc::new(BrowserPresence::since(now_secs())),
            persons: Arc::default(),
            launching: std::sync::Mutex::new(HashMap::new()),
            git_tokens: std::sync::Mutex::new(HashMap::new()),
            #[cfg(test)]
            admission: std::sync::Mutex::new(None),
        })
    }

    /// What the IDE proxy records of each session's browsers.
    pub fn presence(&self) -> &Arc<BrowserPresence> {
        &self.presence
    }

    /// Each shared session's people on the IDE proxy (`persons.rs`).
    pub fn persons(&self) -> &Arc<super::persons::PersonConnections> {
        &self.persons
    }

    /// The person ticket for the caller on `session` (`persons.rs`): for a
    /// shared session behind the IDE proxy, to a caller holding
    /// `session.open` in its project; `None` otherwise (a personal session's
    /// gate token is its owner's alone). Handing one admits the caller back
    /// onto a session they were cut off: their access was checked just now.
    pub async fn person_ticket(&self, ctx: &SecurityContext, session: &Session) -> Option<String> {
        if session.owner.is_some()
            || session.session_token.is_empty()
            || !matches!(session.address, SessionAddress::Service { .. })
        {
            return None;
        }
        if !self.may_open_in(ctx, session.workspace_id).await {
            return None;
        }
        let person = ctx.subject_id();
        self.persons.admit(session.id, person);
        Some(super::persons::mint(
            &session.session_token,
            session.id,
            person,
        ))
    }

    /// May `person` connect to a session of `workspace_id` now: do they
    /// reach it and hold `session.open` in it? Asked by the IDE proxy on each
    /// websocket upgrade to a shared session, as the person, the way a signed
    /// person's context is built for a run (`org_scope`).
    pub async fn person_may_connect(&self, person: Uuid, workspace_id: Uuid) -> bool {
        let Ok(ctx) = SecurityContext::builder()
            .subject_id(person)
            .subject_type("user")
            .subject_tenant_id(workspace_id)
            .token_scopes(vec!["*".to_owned()])
            .build()
        else {
            return false;
        };
        self.may_reach(&ctx, workspace_id).await && self.may_open_in(&ctx, workspace_id).await
    }

    /// How long the IDE proxy lets a spliced websocket go without a byte
    /// moving, or a write stay blocked, before it closes both sides; `None`
    /// when `ide_proxy_ws_idle_secs` is 0.
    pub fn proxy_ws_idle(&self) -> Option<Duration> {
        (self.cfg.ide_proxy_ws_idle_secs != 0)
            .then(|| Duration::from_secs(self.cfg.ide_proxy_ws_idle_secs))
    }

    /// The lock one session's launches take turns on (see `launching`).
    fn launch_lock(&self, session_id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .launching
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(locks.entry(session_id).or_default())
    }

    /// Every session the runtime has, keyed by id.
    ///
    /// Asks the driver when the cached listing is older than
    /// `registry_ttl_secs`, and otherwise hands back what it already had.
    /// A driver that cannot be listed leaves the previous answer standing:
    /// a momentary API hiccup should not make live sessions disappear from
    /// the portal, and the next read tries again.
    async fn snapshot(&self) -> HashMap<Uuid, Session> {
        let ttl = Duration::from_secs(self.cfg.registry_ttl_secs);
        {
            let cache = self.sessions.read().await;
            if let Some(listed_at) = cache.listed_at
                && listed_at.elapsed() < ttl
            {
                return cache.by_id.clone();
            }
        }
        match self.refresh().await {
            Ok(sessions) => sessions,
            Err(e) => {
                tracing::warn!(
                    "studio-session: cannot list the runtime's sessions ({e:#}) — \
                     serving the last listing"
                );
                self.sessions.read().await.by_id.clone()
            }
        }
    }

    /// Re-read the sessions from the runtime, replacing the cache.
    ///
    /// The runtime decides what exists: anything it does not list is gone from
    /// the cache, whoever put it there. Only `Running` is carried over, and
    /// only for a session the runtime still has — that state is not the
    /// runtime's to report (a Pod is `Running` well before Theia accepts a
    /// connection), so it is established once by the reachability probe in
    /// [`Self::get`] and would otherwise flap back to `Starting` on every
    /// refresh.
    ///
    /// A listing only in part ([`super::routing::PartialListing`]: one
    /// runtime answered) is still an error, so nothing acts on it as complete;
    /// what it did list is added to the cache, so a VM session is found after
    /// a restart while the cluster cannot answer, and nothing is dropped.
    async fn refresh(&self) -> anyhow::Result<HashMap<Uuid, Session>> {
        let listed = match self.driver.list_adoptable().await {
            Ok(listed) => listed,
            Err(e) => {
                if let Some(partial) = e.downcast_ref::<super::routing::PartialListing>() {
                    let mut cache = self.sessions.write().await;
                    for a in partial.listed.clone() {
                        let session = adopted(a, &cache.by_id);
                        cache.by_id.insert(session.id, session);
                    }
                }
                return Err(e);
            }
        };
        let mut cache = self.sessions.write().await;
        let previous = std::mem::take(&mut cache.by_id);

        cache.by_id = listed
            .into_iter()
            .map(|a| {
                let session = adopted(a, &previous);
                (session.id, session)
            })
            .collect();
        cache.listed_at = Some(Instant::now());
        Ok(cache.by_id.clone())
    }

    /// Put a session into the cache without waiting for the next listing.
    ///
    /// Used right after a launch: the caller is told the session exists, so
    /// the very next read must agree, and `Starting` is a state the runtime
    /// cannot report anyway.
    async fn cache_put(&self, session: Session) {
        self.sessions
            .write()
            .await
            .by_id
            .insert(session.id, session);
    }

    /// Drop a session from the cache after its runtime is destroyed, so a
    /// listing that is still inside its TTL does not resurrect it.
    async fn cache_forget(&self, id: Uuid) {
        self.sessions.write().await.by_id.remove(&id);
        self.persons.forget(id);
        self.end_git_tokens(id).await;
    }

    /// Session `id` ended: the people's own Git space tokens handed out for
    /// it go too (#1330), best-effort and in the background.
    async fn end_git_tokens(&self, id: Uuid) {
        let people: Vec<Uuid> = match self.git_tokens.lock() {
            Ok(mut tokens) => tokens.remove(&id).map(|m| m.into_keys().collect()),
            Err(_) => None,
        }
        .unwrap_or_default();
        self.drop_git_tokens(id, people).await;
    }

    /// `people` were cut off shared session `id`: the Git space tokens it
    /// handed them go (#1330), best-effort and in the background.
    async fn end_people_git_tokens(&self, id: Uuid, people: &[Uuid]) {
        let gone: Vec<Uuid> = match self.git_tokens.lock() {
            Ok(mut tokens) => tokens.get_mut(&id).map(|m| {
                people
                    .iter()
                    .filter(|p| m.remove(p).is_some())
                    .copied()
                    .collect()
            }),
            Err(_) => None,
        }
        .unwrap_or_default();
        self.drop_git_tokens(id, gone).await;
    }

    /// `people`'s access to `projects` went: their own Git space accounts
    /// lose those projects' repositories (#1330), best-effort and in the
    /// background.
    async fn leave_git_projects(&self, people: &[Uuid], projects: &[Uuid]) {
        if people.is_empty() || projects.is_empty() {
            return;
        }
        let Some(hub) = self.hub.read().await.clone() else {
            return;
        };
        let Ok(provider) = hub.get::<dyn studio_kit_ports::git_space::GitSpaceProvider>() else {
            return;
        };
        let (people, projects) = (people.to_vec(), projects.to_vec());
        tokio::spawn(async move {
            for person in people {
                if let Err(e) = provider.leave_projects(person, &projects).await {
                    tracing::warn!(
                        "studio-session: a person whose access went keeps a project's \
                         repositories in the Git space: {e:#}"
                    );
                }
            }
        });
    }

    /// Delete `people`'s Git space tokens made for session `id`.
    async fn drop_git_tokens(&self, id: Uuid, people: Vec<Uuid>) {
        if people.is_empty() {
            return;
        }
        let Some(hub) = self.hub.read().await.clone() else {
            return;
        };
        let Ok(provider) = hub.get::<dyn studio_kit_ports::git_space::GitSpaceProvider>() else {
            return;
        };
        tokio::spawn(async move {
            for person in people {
                if let Err(e) = provider.end_session_tokens(person, id).await {
                    tracing::warn!(
                        session = %id,
                        "studio-session: a person's Git space token outlives its session: {e:#}"
                    );
                }
            }
        });
    }

    pub async fn set_credstore(&self, client: Arc<dyn CredStoreClientV1>) {
        *self.credstore.write().await = Some(client);
    }

    pub async fn set_workspace_access(&self, access: Arc<dyn WorkspaceAccess>) {
        *self.access.write().await = Some(access);
    }

    /// Where a launch reads the model names its agents ask for
    /// ([`Self::agent_model_env`]). Unset, the hub's
    /// [`super::sdk::SessionModelNames`], if any kit contributes one.
    #[allow(dead_code)] // the tests' seam; production reads the hub
    pub async fn set_model_names(&self, names: Arc<dyn super::sdk::SessionModelNames>) {
        *self.model_names.write().await = Some(names);
    }

    /// Where a launch reads an organization's boundary narrowing (#1146).
    /// Unset, the hub's, if the IDE kit contributes one.
    #[allow(dead_code)] // the tests' seam; production reads the hub
    pub async fn set_org_boundary(
        &self,
        boundary: Arc<dyn studio_kit_ports::ide_boundary::OrganizationBoundary>,
    ) {
        *self.org_boundary.write().await = Some(boundary);
    }

    /// The installation's IDE boundary policy (#1146), the ceiling an
    /// organization may only narrow: `None` when it has none or it is not a
    /// JSON object.
    pub fn boundary_ceiling(&self) -> Option<serde_json::Value> {
        match read_ceiling(&self.cfg.ide_boundary) {
            Ceiling::Policy(policy) => Some(policy),
            Ceiling::None | Ceiling::Unreadable => None,
        }
    }

    /// `STUDIO_IDE_BOUNDARY=…` for a session on `workspace_id` (#1146): the
    /// installation's policy, narrowed by the workspace's organization.
    async fn boundary_env_for(&self, ctx: &SecurityContext, workspace_id: Uuid) -> String {
        let boundary = match self.org_boundary.read().await.clone() {
            Some(boundary) => Some(boundary),
            None => self.hub.read().await.clone().and_then(|hub| {
                hub.get::<dyn studio_kit_ports::ide_boundary::OrganizationBoundary>()
                    .ok()
            }),
        };
        let narrowing = match boundary {
            None => Ok(None),
            Some(boundary) => boundary
                .settings(ctx, workspace_id)
                .await
                .map_err(|e| format!("{e:#}")),
        };
        boundary_env(
            &self.cfg.ide_boundary,
            crate::composition::guaranteed(studio_kit_ports::composition::IDE_BOUNDARY),
            narrowing,
        )
    }

    /// Where a launch reads its agents' model route
    /// ([`Self::agent_proxy_env`]). Unset, the hub's
    /// [`super::sdk::SessionEnv`], if any kit contributes one.
    #[allow(dead_code)] // the tests' seam; production reads the hub
    pub async fn set_session_env(&self, env: Arc<dyn super::sdk::SessionEnv>) {
        *self.session_env.write().await = Some(env);
    }

    /// May this caller reach this workspace?
    ///
    /// The one question every surface here asks, and the reason `access.rs`
    /// exists — read its header for what this replaced and what that cost.
    ///
    /// FAILS CLOSED. The account-management client this is wired from is
    /// optional in `gear.rs` because commit attribution can do without it; an
    /// authorization guard cannot. An assembly that did not wire it refuses
    /// sessions rather than hands them out unchecked, and says which of the two
    /// it is rather than failing silently.
    pub async fn may_reach(&self, ctx: &SecurityContext, workspace_id: Uuid) -> bool {
        // Cloned out of the lock: the answer is a call into another gear and
        // must not hold this one's read guard while it waits.
        let access = {
            let guard = self.access.read().await;
            guard.as_ref().map(Arc::clone)
        };
        match access {
            Some(access) => access.may_reach(ctx, workspace_id).await,
            None => {
                tracing::warn!(
                    workspace_id = %workspace_id,
                    "studio-session: no workspace-access client wired — refusing, because an unanswerable authorization question is not a yes"
                );
                false
            }
        }
    }

    /// Where the platform-access port is resolved from, per launch.
    pub async fn set_client_hub(&self, hub: Arc<toolkit::client_hub::ClientHub>) {
        *self.hub.write().await = Some(hub);
    }

    /// The terms the caller has yet to accept in `workspace_id`'s
    /// organization (ADR-0081 §3), as `audience vN`. Empty when studio-user
    /// publishes no port here, when the organization cannot be found, or when
    /// nothing is pending. A port that fails is an error: whether the caller
    /// accepted the terms is then unknown, and unknown is not a yes.
    pub async fn pending_terms(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> anyhow::Result<Option<TermsPending>> {
        let Some(hub) = self.hub.read().await.as_ref().map(Arc::clone) else {
            return Ok(None);
        };
        let Ok(port) = hub.get_scoped::<dyn crate::user_profile::port::PlatformAccessPort>(
            &toolkit::client_hub::ClientScope::gts_id(crate::user_profile::IDENTITY_INSTANCE_ID),
        ) else {
            return Ok(None);
        };
        let am = self
            .account_management
            .read()
            .await
            .as_ref()
            .map(Arc::clone);
        let Some(am) = am else {
            return Ok(None);
        };
        let Some(org) =
            crate::organizations::sdk::organization_of(am.as_ref(), ctx, workspace_id).await
        else {
            tracing::debug!(%workspace_id, "studio-session: no organization above the workspace; no terms to check");
            return Ok(None);
        };
        let pending = port
            .pending_terms(ctx, org)
            .await
            .context("whether the caller accepted the organization's terms")?;
        Ok((!pending.is_empty()).then(|| TermsPending {
            organization_id: org,
            pending: pending
                .into_iter()
                .map(|t| format!("{} v{}", t.audience, t.version))
                .collect(),
        }))
    }

    pub async fn set_account_management(&self, client: Arc<dyn AccountManagementClient>) {
        *self.account_management.write().await = Some(client);
    }

    /// Resolve a UTF-8 secret from credstore (tenant-scoped by ctx). Used
    /// for repo access tokens and for the agent provider keys below.
    /// Missing/inaccessible secret is an error: a private clone would fail
    /// later with a far less helpful message.
    pub async fn resolve_git_token(
        &self,
        ctx: &SecurityContext,
        token_ref: &str,
    ) -> anyhow::Result<String> {
        let guard = self.credstore.read().await;
        let client = guard
            .as_ref()
            .ok_or_else(|| anyhow!("credstore client not wired"))?;
        let key = SecretRef::new(token_ref).map_err(|e| anyhow!("bad token_ref: {e}"))?;
        let secret = client
            .get(ctx, &key)
            .await
            .map_err(|e| anyhow!("credstore error: {e}"))?
            .ok_or_else(|| anyhow!("secret '{token_ref}' not found or not accessible"))?;
        String::from_utf8(secret.value.as_bytes().to_vec())
            .map_err(|_| anyhow!("secret '{token_ref}' is not valid UTF-8"))
    }

    /// Whether a launch of `size` (`None`: the default) counted against `org`
    /// is one person's, as [`Self::create_sized`] decides it.
    fn one_person_sessions(&self, size: Option<&str>, org: Option<Uuid>) -> bool {
        self.driver.per_person_for(size, org)
            || crate::ide_runtime::resolve(self.cfg.ide.as_deref())
                .is_ok_and(|r| !r.can(crate::ide_runtime::Capability::SharedSession))
    }

    /// The secret reference of the connection of the Git space of the
    /// project's organization, and the organization (#1330); `None` without
    /// a providing kit or a ready space.
    pub async fn git_space_ref(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Option<(String, Uuid)> {
        let hub = self.hub.read().await.clone()?;
        let provider = hub
            .get::<dyn studio_kit_ports::git_space::GitSpaceProvider>()
            .ok()?;
        let am = self.account_management.read().await.clone()?;
        let org = crate::org_scope::org_of(am.as_ref(), ctx, workspace_id).await;
        let space = provider.space_of(org).await.ok()??;
        let in_org = crate::org_scope::acting_in_org(ctx, org).ok()?;
        let (_, connection) = crate::connectors::sdk::connection_by_id(
            am.as_ref(),
            &in_org,
            workspace_id,
            space.connection_id,
        )
        .await?;
        Some((connection.secret_ref, org))
    }

    /// The person's own token for the Git space of the project's
    /// organization in session `session` (#1330), made by the providing kit
    /// and reused for an hour; the caller checked the person reaches the
    /// workspace. Before it is made, the person's account is given the
    /// project's repositories in the space (those of its sources that lend
    /// the space's connection, `space_ref`), and no other project's.
    async fn person_space_token(
        &self,
        ctx: &SecurityContext,
        (org, space_ref): (Uuid, &str),
        workspace_id: Uuid,
        session: Uuid,
    ) -> Option<String> {
        let person = ctx.subject_id();
        let now = now_secs();
        if let Ok(tokens) = self.git_tokens.lock()
            && let Some((token, made)) = tokens.get(&session).and_then(|m| m.get(&person))
            && made + 3600 > now
        {
            return Some(token.clone());
        }
        let hub = self.hub.read().await.clone()?;
        let provider = hub
            .get::<dyn studio_kit_ports::git_space::GitSpaceProvider>()
            .ok()?;
        let reached = crate::tasks::core_reached(ctx, org).ok()?;
        let repositories: Vec<String> = self
            .project_git_sources(ctx, workspace_id)
            .await
            .into_iter()
            .filter(|s| s.token_ref.as_deref().map(str::trim) == Some(space_ref))
            .map(|s| s.url)
            .collect();
        if let Err(e) = provider
            .admit_to_project(&reached, workspace_id, &repositories)
            .await
        {
            tracing::warn!(
                project = %workspace_id,
                "studio-session: the person's Git space account was not given the project's \
                 repositories ({e:#}) — the space's token is used"
            );
            return None;
        }
        match provider.person_token(&reached, session).await {
            Ok(Some(token)) => {
                if let Ok(mut tokens) = self.git_tokens.lock() {
                    tokens
                        .entry(session)
                        .or_default()
                        .insert(person, (token.clone(), now));
                }
                Some(token)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(
                    session = %session,
                    "studio-session: the person's own Git space token is unavailable ({e:#}) — \
                     the space's token is used"
                );
                None
            }
        }
    }

    /// At launch: the person's own token for the Git space of the project's
    /// organization (#1330), with the secret reference of the space's
    /// connection it stands in for, so the installation Git names the person
    /// on what they push. Only for a one-person session, whose container
    /// carries nobody else's work, and only once the person is checked to
    /// reach the workspace. For a shared session, the space's reference
    /// alone (no token): its sources are marked for the credential helper to
    /// ask each window's person's token ([`Self::session_git_token`]).
    ///
    /// `size` is the launch's: with VMs beside Pods it decides whose the
    /// session is. The launch decides again, and drops the token if the
    /// session turns out shared ([`RepoSpec::own_token`]).
    pub async fn person_git_token(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        size: Option<&str>,
    ) -> Option<(String, Option<String>)> {
        if !self.may_reach(ctx, workspace_id).await {
            return None;
        }
        let (space_ref, org) = self.git_space_ref(ctx, workspace_id).await?;
        self.driver.reload().await;
        let limit_org = self.limits_org(ctx, workspace_id).await;
        if !self.one_person_sessions(size, limit_org) {
            return Some((space_ref, None));
        }
        let owner = ctx.subject_id().to_string();
        let session = session_id_for_owner(workspace_id, Some(&owner));
        let token = self
            .person_space_token(ctx, (org, &space_ref), workspace_id, session)
            .await;
        Some((space_ref, token))
    }

    /// The window's person's own token for the Git space in session
    /// `session_id` (#1330): asked by the session's credential helper
    /// through its IDE backend with that person's bearer, with the
    /// organization. `None` when the session is not theirs to reach or has
    /// no space.
    pub async fn session_git_token(
        &self,
        ctx: &SecurityContext,
        session_id: Uuid,
    ) -> Option<(String, Uuid)> {
        let session = self.probe(session_id).await?;
        if !session.is_for(ctx) || !self.may_reach(ctx, session.workspace_id).await {
            return None;
        }
        // A shared session's person must still open the project's sessions,
        // and not be one cut off this session (#1311), as the IDE proxy asks.
        if session.owner.is_none()
            && (self.persons.is_cut_off(session_id, ctx.subject_id())
                || !self.may_open_in(ctx, session.workspace_id).await)
        {
            return None;
        }
        let (space_ref, org) = self.git_space_ref(ctx, session.workspace_id).await?;
        let token = self
            .person_space_token(ctx, (org, &space_ref), session.workspace_id, session_id)
            .await?;
        Some((token, org))
    }

    /// Where a session's agents reach their models: the model proxy's route
    /// under the gateway as the container sees it (ADR-0030), on this
    /// session's workspace, as the kit that proxies model calls names it
    /// ([`super::sdk::SessionEnv`]). No key: each window hands its agents its
    /// own person's token, and the proxy answers with that person's key.
    /// Nothing when no kit contributes one.
    async fn agent_proxy_env(&self, workspace_id: Uuid) -> Vec<String> {
        let env = match self.session_env.read().await.clone() {
            Some(env) => env,
            None => {
                let Some(hub) = self.hub.read().await.clone() else {
                    return Vec::new();
                };
                match hub.get::<dyn super::sdk::SessionEnv>() {
                    Ok(env) => env,
                    Err(_) => return Vec::new(),
                }
            }
        };
        env.session_env(self.cfg.gateway_url.trim_end_matches('/'), workspace_id)
    }

    /// What the session must be told of the code it opens that only a kit
    /// knows, for every repository it opens (the workspace root's and each
    /// git source's, #1333): the vendor's import revisions, which the
    /// Glasshouse answers filter reads (#1320), as the kit that knows answers
    /// it ([`super::sdk::SessionCodeOrigin`]). Nothing when no kit answers or
    /// the session opens no repository.
    async fn code_origin_env(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        repository_urls: &[String],
    ) -> Vec<String> {
        if repository_urls.is_empty() {
            return Vec::new();
        }
        let Some(hub) = self.hub.read().await.clone() else {
            return Vec::new();
        };
        match hub.get::<dyn super::sdk::SessionCodeOrigin>() {
            Ok(origin) => origin.origin_env(ctx, workspace_id, repository_urls).await,
            Err(_) => Vec::new(),
        }
    }

    /// The model names the session's agents ask for, when their calls go out
    /// on a model gateway with an allow-list: Claude Code's
    /// `ANTHROPIC_MODEL` / `ANTHROPIC_SMALL_FAST_MODEL` and aliases for a
    /// gateway speaking Anthropic's API, Codex's `STUDIO_CODEX_MODEL` for one
    /// speaking OpenAI's, as the kit that proxies model calls answers them
    /// ([`super::sdk::SessionModelNames`]).
    ///
    /// Whose key decides it is the launcher's, resolved in the proxy's own
    /// order (profile key, personal, workspace, organization, the platform's
    /// gateway): the container is shared, but a gateway is set once for an
    /// organization or the whole installation, so it is the same for everyone
    /// in it. A person whose own key goes elsewhere asks for a name the
    /// agent's settings pick. Nothing is set when the key is not a gateway's,
    /// the gateway lets every model through, or nothing answers. Only names
    /// go into the container, never a key.
    async fn agent_model_env(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Vec<String> {
        let names = match self.model_names.read().await.clone() {
            Some(names) => names,
            None => {
                let Some(hub) = self.hub.read().await.clone() else {
                    return Vec::new();
                };
                match hub.get::<dyn super::sdk::SessionModelNames>() {
                    Ok(names) => names,
                    Err(_) => return Vec::new(),
                }
            }
        };
        names.model_env(ctx, workspace_id).await
    }

    /// Provider keys for the session container, read from credstore under
    /// the caller's identity. Best-effort by design: a reference that is
    /// absent or unreadable is logged and skipped, because a workspace
    /// without an Anthropic key should still get an IDE (and a working
    /// Codex agent), just without that one provider.
    ///
    /// No longer called at launch (ADR-0030): a shared container must not
    /// carry one person's keys. Kept for the one-person desktop and for the
    /// connection-scoped path that replaces it.
    #[allow(dead_code)]
    async fn agent_env(&self, ctx: &SecurityContext) -> Vec<String> {
        let mut out = Vec::new();
        for spec in &self.cfg.agent_secrets {
            match self.resolve_git_token(ctx, &spec.secret_ref).await {
                Ok(value) if !value.trim().is_empty() => {
                    tracing::info!(
                        env = %spec.env,
                        reference = %spec.secret_ref,
                        "studio-session: agent key provisioned into the session"
                    );
                    out.push(format!("{}={}", spec.env, value.trim()));
                }
                Ok(_) => tracing::warn!(
                    env = %spec.env,
                    reference = %spec.secret_ref,
                    "studio-session: agent key is empty — agent stays unauthenticated"
                ),
                Err(e) => tracing::warn!(
                    env = %spec.env,
                    reference = %spec.secret_ref,
                    "studio-session: agent key unavailable ({e}) — agent stays unauthenticated"
                ),
            }
        }
        out
    }

    /// The project's own repositories, as its config records them
    /// (`project_sources`): what every session of it clones, whichever portal
    /// launched it. Empty when the config cannot be read or the
    /// account-management client is not wired yet.
    pub async fn project_git_sources(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Vec<crate::project_sources::Source> {
        let client = {
            let guard = self.account_management.read().await;
            match guard.as_ref() {
                Some(client) => Arc::clone(client),
                None => return Vec::new(),
            }
        };
        crate::project_sources::git_sources(client.as_ref(), ctx, workspace_id)
            .await
            .unwrap_or_default()
    }

    /// The caller acting in the organization project `workspace_id` belongs
    /// to: where its sources' connection tokens live. Credstore answers an
    /// organization's connection token only in that organization, and a
    /// member's home may be another one (the project's sources were read as
    /// the caller just before, so the caller reaches it).
    pub async fn in_project_org(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> SecurityContext {
        let client = {
            let guard = self.account_management.read().await;
            match guard.as_ref() {
                Some(client) => Arc::clone(client),
                None => return ctx.clone(),
            }
        };
        crate::org_scope::in_org_of(client.as_ref(), ctx, workspace_id).await
    }

    /// Commit authorship for a session, read from the caller's IdP record.
    ///
    /// Without it the entrypoint falls back to `Constructor Studio
    /// <studio@constructor.tech>`, so every commit from every session is
    /// authored by the product rather than by the person who made it — and a
    /// repository that insists on a real author (a DCO check, say) rejects the
    /// result. Pushes are already attributed, because the token is the
    /// caller's; the commit was the half still missing.
    ///
    /// Best-effort, like [`Self::agent_env`]: a service account, a lookup that
    /// fails, or a user with no email address leaves that fallback in place
    /// rather than failing the launch — a session must still start, and the
    /// person can always set both in its own git config.
    ///
    /// No longer called at launch (ADR-0030): in a shared container it made
    /// every member's commits the launcher's. The author has to come from the
    /// connection that commits; this is what that lookup will reuse.
    #[allow(dead_code)]
    async fn git_identity_env(&self, ctx: &SecurityContext) -> Vec<String> {
        // A service account has no IdP user record to read.
        if let Some(kind) = ctx.subject_type()
            && kind != "user"
        {
            return Vec::new();
        }
        // Cloned out of the lock: the lookup below is a call into another
        // gear and must not hold this one's read guard while it waits.
        let client = {
            let guard = self.account_management.read().await;
            match guard.as_ref() {
                Some(client) => Arc::clone(client),
                None => {
                    tracing::warn!(
                        "studio-session: account-management client unwired — \
                         session commits stay unattributed"
                    );
                    return Vec::new();
                }
            }
        };
        let user = match client
            .get_user(ctx, ctx.subject_tenant_id(), ctx.subject_id())
            .await
        {
            Ok(user) => user,
            Err(e) => {
                tracing::warn!(
                    "studio-session: cannot read the caller's user record ({e}) — \
                     session commits stay unattributed"
                );
                return Vec::new();
            }
        };
        let email = user
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty());
        let Some(email) = email else {
            tracing::warn!(
                "studio-session: the caller has no email address — \
                 session commits stay unattributed"
            );
            return Vec::new();
        };
        let name = git_author_name(
            user.display_name.as_deref(),
            user.first_name.as_deref(),
            user.last_name.as_deref(),
            &user.username,
        );
        if name.is_empty() {
            tracing::warn!(
                "studio-session: the caller has no usable name — \
                 session commits stay unattributed"
            );
            return Vec::new();
        }
        vec![
            format!("STUDIO_GIT_AUTHOR_NAME={name}"),
            format!("STUDIO_GIT_AUTHOR_EMAIL={email}"),
        ]
    }

    /// Whether an IDE opens only from Construct Browser (`device.rs`): this
    /// gear's own setting, or the installation-wide `STUDIO_REQUIRES_CONSTRUCT`,
    /// which implies it.
    pub fn requires_construct_browser(&self) -> bool {
        self.cfg.require_construct_browser || super::device::requires_construct_everywhere()
    }

    /// The URL the portal opens for a session, from its driver address.
    /// Loopback (Docker): the published host port directly. Service
    /// (Kubernetes): the backend's authenticated proxy path — the browser
    /// never reaches the Pod except through a token check.
    pub fn session_url(&self, session: &Session) -> String {
        match &session.address {
            SessionAddress::Loopback { port } => {
                format!("http://{}:{port}/", self.cfg.public_host)
            }
            SessionAddress::Service { .. } => {
                format!("/studio/{}/", session.id)
            }
        }
    }

    /// Background image keeper: refreshes the session image at boot and on
    /// demand (`pull_notify`, fired after each launch when `always_pull` — the
    /// CURRENT launch uses the local copy, the NEXT one gets the refreshed
    /// mutable tag). Retries every 30 s while the image is absent. Launch
    /// requests never wait on this: a multi-minute pull inside a request would
    /// trip the 30 s gateway deadline (HTTP 504). A no-op for drivers whose
    /// runtime pulls images itself (Kubernetes).
    pub async fn image_keeper(svc: Arc<Self>) {
        loop {
            let present = svc.driver.image_present().await;
            tracing::info!(image = %svc.cfg.image, refresh = present, "studio-session: refreshing session image");
            match svc.driver.refresh_image().await {
                Ok(()) => {
                    tracing::info!(image = %svc.cfg.image, "studio-session: image up to date");
                }
                Err(e) if present => {
                    tracing::warn!(
                        image = %svc.cfg.image,
                        "studio-session: refresh failed ({e}) — the local copy stays in use"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        image = %svc.cfg.image,
                        "studio-session: image not available yet ({e}) — retrying in 30s. For the \
                         private ghcr image set STUDIO_REGISTRY_USER + STUDIO_REGISTRY_TOKEN \
                         (PAT with read:packages), or pull once manually (docker pull), or \
                         build the session image locally"
                    );
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    continue;
                }
            }
            // Image usable — sleep until a launch asks for a refresh.
            svc.pull_notify.notified().await;
        }
    }

    /// Launch-path image check: instant, never pulls inline. A missing image
    /// means the keeper is still downloading — tell the user to retry.
    pub async fn ensure_image(&self) -> anyhow::Result<()> {
        if self.driver.image_present().await {
            if self.cfg.always_pull {
                // Freshness for the NEXT launch; this one starts immediately.
                self.pull_notify.notify_one();
            }
            return Ok(());
        }
        self.pull_notify.notify_one();
        Err(anyhow!(
            "the IDE image '{}' is still being downloaded in the background \
             (first run after boot) — retry the launch in a minute; progress \
             is logged by studio-session",
            self.cfg.image
        ))
    }

    /// Create (or return the existing) session for a workspace.
    /// Idempotency key: (tenant, workspace).
    ///
    /// The workspace root is always the managed per-workspace directory;
    /// `repos` are its *sources*: local ones are bind-mounted as
    /// `/workspace/<name>`, git ones are cloned there by the entrypoint on
    /// first launch. The gear materializes the canonical
    /// `.cf-workspace.toml` (`[sources.<id>]`, the format the Theia Studio
    /// extension owns) unless the file already exists.
    /// `root_path`: an existing Studio workspace folder on the backend host
    /// (e.g. created by the Studio CLI, with its own `.cf-workspace.toml`)
    /// mounted as /workspace INSTEAD of the managed directory. The gear
    /// never writes into such a root unless the manifest is missing.
    /// `root_repo`: clone URL of the workspace repository itself (a Studio
    /// workspace created by the CLI is a git repo: manifest, docs, and
    /// `.workspace-sources/` for its sources). Cloned into the managed
    /// directory on first launch; `root_path` takes precedence when both are
    /// given.
    #[cfg(test)]
    pub async fn create(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        root_path: Option<String>,
        root_repo: Option<RepoSpec>,
        repos: Vec<RepoSpec>,
    ) -> anyhow::Result<(Session, bool /* already_existed */)> {
        self.create_sized(ctx, workspace_id, root_path, root_repo, repos, None)
            .await
    }

    /// The driver `session` runs on: with VMs beside Pods (ADR-0096
    /// amendment) the one its recorded runtime names.
    pub fn driver_name_of(&self, session: &Session) -> String {
        self.driver
            .driver_of(&session.handle)
            .unwrap_or_else(|| self.cfg.driver.clone())
    }

    pub async fn sizes(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Vec<super::driver::SessionSize> {
        // The platform's runtime choice applies without a restart.
        self.driver.reload().await;
        self.driver.sizes(self.limits_org(ctx, workspace_id).await)
    }

    pub async fn create_sized(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        root_path: Option<String>,
        root_repo: Option<RepoSpec>,
        mut repos: Vec<RepoSpec>,
        requested_size: Option<String>,
    ) -> anyhow::Result<(Session, bool /* already_existed */)> {
        // Both come from the caller's context — passing them separately
        // only invites a mismatch between the identity we authorize with
        // and the one we record.
        let tenant_id = ctx.subject_tenant_id();
        // Before anything is read or launched: this is the whole access
        // decision, and it is about the WORKSPACE (see `access.rs`).
        if !self.may_reach(ctx, workspace_id).await {
            return Err(NotReachable { workspace_id }.into());
        }
        // On the roles model a person opens a project's session only with
        // `session.open` there (#1311), checked before a running shared
        // session's gate token is handed out too.
        if !self.may_open_in(ctx, workspace_id).await {
            return Err(NotReachable { workspace_id }.into());
        }
        // No IDE, so no code, until the organization's terms are accepted
        // (ADR-0081 §3). Nothing published, nothing pending: a deployment
        // that publishes no terms launches as before.
        if let Some(pending) = self.pending_terms(ctx, workspace_id).await? {
            return Err(pending.into());
        }
        // The IDE this launch runs: the deployment's (ADR-0080 §6). One that
        // cannot share a session among people runs one per person (§7), so
        // the session is keyed by (workspace, person) instead of the
        // workspace alone.
        let runtime = crate::ide_runtime::resolve(self.cfg.ide.as_deref())?;
        // Where this launch runs is decided by the platform's current choice
        // (ADR-0096 amendment), re-read now rather than at boot.
        self.driver.reload().await;
        // The organization the launch is counted against: the sizes on offer,
        // so the runtime a size runs on, are that organization's.
        let size_org = self.limits_org(ctx, workspace_id).await;
        let owner = (self
            .driver
            .per_person_for(requested_size.as_deref(), size_org)
            || !runtime.can(crate::ide_runtime::Capability::SharedSession))
        .then(|| ctx.subject_id().to_string());
        // A shared session never carries a person's own Git token, whatever
        // was decided when the sources were prepared: its windows ask their
        // own person's (#1330).
        if owner.is_none() {
            for r in repos.iter_mut().filter(|r| r.own_token) {
                r.token = None;
                r.own_token = false;
                r.person_token = true;
            }
        }
        // Until this create has reused or launched: a second one for the same
        // session waits here, then finds this one's session (`launching`).
        let launch_lock = self.launch_lock(session_id_for_owner(workspace_id, owner.as_deref()));
        let _launching = launch_lock.lock().await;
        {
            // Keyed by the workspace ALONE, because that is what a session is
            // keyed by everywhere else that decides: `session_id_for` derives
            // its id from the workspace, the runtime names the Pod
            // `cf-studio-session-<workspace>`, and this endpoint's own contract
            // says "idempotent per workspace". Adding the caller's tenant here
            // never isolated two sessions — one name admits one Pod — it only
            // ever missed a live one and sent the driver off to destroy it.
            //
            // A session the caller may have is reused: their own, else a
            // shared one (a session keeps its IDE for its life, so a Theia
            // session started before a deployment switched to VS Code is
            // still the workspace's). Somebody else's own session is not.
            let existing = self.reusable(ctx, workspace_id).await;
            if let Some(existing) = existing {
                // Reuse only when the runtime is actually alive. The listing
                // can be up to `registry_ttl_secs` old, and a container removed
                // out of band (docker rm -f, host cleanup) is still in it —
                // reusing then hands the portal a dead address.
                if self.driver.is_running(&existing.handle).await {
                    // Listed `starting` after a restart or on another replica:
                    // one probe tells a live IDE from one still coming up.
                    let id = existing.id;
                    return Ok((self.probe(id).await.unwrap_or(existing), true));
                }
                tracing::warn!(
                    session_id = %existing.id,
                    handle = %existing.handle,
                    "studio-session: listed session has no live runtime — discarding it and launching fresh"
                );
                // What is left of it may still hold the name the replacement
                // needs (a `Failed` Pod, or one stuck unready), and the launch
                // would then fail on `AlreadyExists`. Best effort: a runtime
                // that is already gone answers NotFound, which is success.
                if let Err(error) = self.driver.destroy(&existing.handle).await {
                    tracing::warn!(
                        %error,
                        handle = %existing.handle,
                        "studio-session: the dead session's runtime could not be removed"
                    );
                }
                self.give_back(&existing).await;
                self.cache_forget(existing.id).await;
            }
        }

        // A VM boots its own cloud image: the cluster's is not asked for.
        if self
            .driver
            .uses_cluster_image(requested_size.as_deref(), size_org)
        {
            self.ensure_image().await?;
        }

        // Validate sources: sane unique names; local paths must exist.
        let mut seen = std::collections::HashSet::new();
        for r in &repos {
            if r.name.is_empty()
                || !r
                    .name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            {
                return Err(anyhow!("source name '{}' must match [a-z0-9_-]+", r.name));
            }
            if !seen.insert(r.name.clone()) {
                return Err(anyhow!("duplicate source name '{}'", r.name));
            }
            if let Some(t) = r.target.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                let ok = !t.starts_with('/')
                    && t.split('/').all(|seg| {
                        !seg.is_empty()
                            && seg != ".."
                            && seg
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                    });
                if !ok {
                    return Err(anyhow!(
                        "source '{}': target '{t}' must be a relative path without '..'",
                        r.name
                    ));
                }
            }
            match r.kind {
                RepoKind::Local => {
                    let p = r.path.as_deref().unwrap_or("").trim();
                    if !std::path::Path::new(p).is_dir() {
                        return Err(anyhow!(
                            "source '{}': path '{p}' is not a directory on the backend host \
                             (for WSL use /mnt/c/... style paths)",
                            r.name
                        ));
                    }
                }
                RepoKind::Git => {
                    if r.url.as_deref().unwrap_or("").trim().is_empty() {
                        return Err(anyhow!("source '{}': git source needs a url", r.name));
                    }
                }
            }
        }

        // Workspace root: an existing Studio workspace folder (CLI-created,
        // bring-your-own) or the managed per-workspace directory.
        let ws_dir = match root_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            Some(p) => {
                if !std::path::Path::new(p).is_dir() {
                    return Err(anyhow!(
                        "root_path '{p}' is not a directory on the backend host \
                         (for WSL use /mnt/c/... style paths)"
                    ));
                }
                p.to_string()
            }
            None => {
                // A person's own session has a checkout of its own
                // (`session_names`): two people's IDEs never write one tree.
                let root = self.cfg.workspaces_root_expanded();
                let dir = format!("{root}/{}", session_names(workspace_id, owner.as_deref()).1);
                std::fs::create_dir_all(&dir)
                    .with_context(|| format!("cannot create workspace dir {dir}"))?;
                dir
            }
        };
        // A workspace backed by its own repository owns its manifest — never
        // write a stub next to it (a generated stub is exactly what used to
        // make the directory non-empty and block the clone; the entrypoint
        // now adopts the repo either way, but the stub would still shadow the
        // real file until the first checkout).
        // A managed workspace (no bring-your-own folder, no root repo) is ours
        // to keep tidy: rewrite the manifest to exactly the current sources and
        // delete any stale source clones left behind by previously-detached
        // sources, so the IDE's Source Control only shows what the project
        // selects. A bring-your-own folder is never rewritten or pruned.
        let managed = root_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .is_none();
        if root_repo.is_none() {
            if managed {
                self.rewrite_workspace_toml(&ws_dir, &repos)?;
                self.prune_stale_sources(&ws_dir, &repos);
            } else {
                // No-op when .cf-workspace.toml already exists (CLI workspaces).
                self.materialize_workspace_toml(&ws_dir, &repos)?;
            }
        }

        let port = self.allocate_port().await?;
        let session_id = session_id_for_owner(workspace_id, owner.as_deref());
        let (name, workspace_dir) = session_names(workspace_id, owner.as_deref());

        // Session gate token: random 256-bit, hex. The container's entry
        // proxy refuses requests without it, so a guessed/leaked address on
        // the loopback no longer means a free IDE.
        let session_token = {
            let a = Uuid::new_v4().simple().to_string();
            let b = Uuid::new_v4().simple().to_string();
            format!("{a}{b}")
        };
        // Distinct per-session token for the IDE's control bridge
        // (ADR-0022). Only minted when the bridge is enabled; empty otherwise.
        let control_token = if self.cfg.ide_control_enabled {
            let a = Uuid::new_v4().simple().to_string();
            let b = Uuid::new_v4().simple().to_string();
            format!("{a}{b}")
        } else {
            String::new()
        };

        let mut env = vec![
            format!("STUDIO_WORKSPACE_ID={workspace_id}"),
            // Which session an event came from, for the organization's audit:
            // the IDE's relay names it on what it sends (`X-Studio-Session`,
            // #1308). An id, not a credential.
            format!("STUDIO_SESSION_ID={session_id}"),
            // Not the launcher (ADR-0030): several people work in this
            // container, and each window knows its own. The container as a
            // whole is Studio's service identity — a subject the directory
            // names "Constructor Studio (service)" and that holds no rights.
            format!("STUDIO_ACTOR_ID={}", self.cfg.service_actor),
            format!("STUDIO_GIT_MODE={}", self.cfg.git_mode),
            format!("STUDIO_SESSION_TOKEN={session_token}"),
            // Gateway URL as seen FROM the container — the session gate
            // proxies /studio-api/* here so the IDE frontend can call the
            // gears same-origin (no CORS, no token storage server-side).
            // The /cf path is the api-gateway prefix_path: the gate prepends
            // it when forwarding, so in-IDE clients use gateway-rooted paths.
            format!("STUDIO_GATEWAY_URL={}", self.cfg.gateway_url),
        ];
        if managed && root_repo.is_none() {
            // Kubernetes gives the IDE Pod a fresh /workspace emptyDir. Tell
            // the entrypoint to materialize the canonical, token-free source
            // manifest from STUDIO_SOURCES inside that runtime filesystem.
            env.push("STUDIO_MANAGED_WORKSPACE=1".to_string());
        }
        // Who may frame the IDE and talk to it (#324). Unset = its own origin.
        let allowed_origins = self.cfg.allowed_origins.trim();
        if !allowed_origins.is_empty() {
            env.push(format!("STUDIO_ALLOWED_ORIGINS={allowed_origins}"));
        }
        // The IDE's boundary policy (#1146), always set: `off` tells the IDE
        // this installation has none, where an unset variable would mean a
        // backend from before the policy was data.
        env.push(self.boundary_env_for(ctx, workspace_id).await);
        // Hand the container its S2S control token so the IDE can
        // authenticate studio-backend's control calls (ADR-0022), in the env
        // its runtime reads it from (ADR-0080).
        if self.cfg.ide_control_enabled {
            env.push(format!("{}={control_token}", runtime.control.token_env));
        }
        env.extend(runtime.launch_env.iter().map(|pair| (*pair).to_owned()));
        // Nothing personal (ADR-0030). Several people type into this container,
        // and it used to carry the launcher's provider keys (private ones
        // first) and git author, so everybody's agents and commits were the
        // launcher's. The agents now reach their models through Studio's
        // provider proxy, each window with its own person's token, and the
        // proxy uses that person's key. What goes here is only where the proxy
        // is. Commits carry the entrypoint's neutral author until the author
        // comes from the connection.
        env.extend(self.agent_proxy_env(workspace_id).await);
        // The gateway's model names, when the calls go out on one with an
        // allow-list, or on an installation's gateway: no key, only names.
        env.extend(opencode_only(
            self.agent_model_env(ctx, workspace_id).await,
            studio_kit_ports::composition::guaranteed(studio_kit_ports::composition::OPENCODE_ONLY),
        ));
        // Orca runtime for the IDE's Agents panel. Container-local: the
        // entrypoint starts `orca serve` beside Theia and the panel's backend
        // shells out to `orca` in the same container, so nothing is published
        // and no pairing secret ever reaches a browser.
        if self.cfg.orca_enabled {
            env.push("STUDIO_ORCA_ENABLED=1".to_string());
            env.push(format!("STUDIO_ORCA_PORT={}", self.cfg.orca_port));
        }
        // Workspace root repository (cloned by the entrypoint into an empty
        // /workspace on first launch).
        if let Some(root) = &root_repo {
            env.push(format!(
                "STUDIO_ROOT_URL={}",
                rewrite_git_url(
                    root.url.as_deref().unwrap_or("").trim(),
                    &self.cfg.git_url_rewrites
                )
            ));
            if let Some(b) = root
                .branch
                .as_deref()
                .map(str::trim)
                .filter(|b| !b.is_empty())
            {
                env.push(format!("STUDIO_ROOT_BRANCH={b}"));
            }
            if let Some(t) = &root.token {
                env.push(format!("STUDIO_ROOT_TOKEN={t}"));
            }
        }
        // Git sources for the entrypoint to clone (JSON; tokens included —
        // env-only, never persisted in the registry or the toml).
        let git_sources: Vec<serde_json::Value> = repos
            .iter()
            .filter(|r| r.kind == RepoKind::Git)
            .map(|r| {
                serde_json::json!({
                    "name": r.name,
                    "dir": r.target.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&r.name),
                    "url": rewrite_git_url(r.url.as_deref().unwrap_or("").trim(), &self.cfg.git_url_rewrites),
                    "branch": r.branch.as_deref().map(str::trim).filter(|b| !b.is_empty()),
                    "token": r.token,
                    "person": r.person_token,
                })
            })
            .collect();
        if !git_sources.is_empty() {
            env.push(format!(
                "STUDIO_SOURCES={}",
                serde_json::Value::Array(git_sources)
            ));
        }
        // The repositories the session opens, as configured (before any URL
        // rewrite), so the kit that copied a vendor's code into one of them
        // can name its import revisions (#1320, #1333).
        let repository_urls: Vec<String> = root_repo
            .iter()
            .filter_map(|root| root.url.as_deref())
            .chain(
                repos
                    .iter()
                    .filter(|r| r.kind == RepoKind::Git)
                    .filter_map(|r| r.url.as_deref()),
            )
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_owned)
            .collect();
        env.extend(
            self.code_origin_env(ctx, workspace_id, &repository_urls)
                .await,
        );

        // Per launch, and on the runtime so every replica and every listing agree.
        let launch_id = Uuid::new_v4();
        let sizes = self.sizes(ctx, workspace_id).await;
        let mut size = match requested_size {
            Some(id) => match sizes.into_iter().find(|s| s.id == id) {
                Some(size) => Some(size),
                // A VM size missing because the VM settings are at fault says
                // that fault (503), not "choose another size".
                None => {
                    return Err(match self.driver.size_refusal(&id) {
                        Some(off) => off.into(),
                        None => SizeUnavailable.into(),
                    });
                }
            },
            None => sizes.into_iter().find(|s| s.default),
        };
        // The Pod runtime's entry of a `both` catalogue stands for the
        // cluster's own quantities (ADR-0085), as an unsized launch has them.
        if size.as_ref().is_some_and(|s| {
            s.id == super::routing::POD_SIZE
                && s.runtime.as_deref() == Some(super::driver::RUNTIME_POD)
        }) {
            size = None;
        }
        // Closed session egress (#1224): where the edition guarantees it, no
        // session starts on a runtime that does not confine it. Asked before
        // anything is reserved, so a refusal holds nothing back.
        // The session's calls to Studio go through the session API listener
        // there (#1330), so a launch without one is refused too.
        if studio_kit_ports::composition::guaranteed(
            studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE,
        ) && (self.cfg.session_api_bind.trim().is_empty()
            || !self.driver.egress_closed_for(size.as_ref()).await)
        {
            return Err(EgressNotClosed.into());
        }
        // One running session of the organization's limit (ADR-0085), held
        // from here to the launch's outcome. Refused: 429; unanswerable: 503.
        let leases = self
            .reserve_session(ctx, workspace_id, session_id, launch_id, size.as_ref())
            .await?;
        let limit_org = leases.iter().find(|l| l.holds()).map(|l| l.allocation.org);
        if let Some(size) = &mut size {
            size.held = leases
                .iter()
                .filter(|l| l.holds())
                .map(|l| l.allocation.resource.clone())
                .collect();
        }
        let mut labels: HashMap<String, String> = HashMap::from([
            (SESSION_LABEL.into(), "1".into()),
            (WS_LABEL.into(), workspace_id.to_string()),
            (TENANT_LABEL.into(), tenant_id.to_string()),
            (PORT_LABEL.into(), port.to_string()),
            (LAUNCH_LABEL.into(), launch_id.to_string()),
            (crate::ide_runtime::LABEL.into(), runtime.id.into()),
        ]);
        if let Some(size) = &size {
            labels.insert("cf.studio.size".into(), size.id.clone());
        }
        if let Some(owner) = &owner {
            labels.insert(OWNER_LABEL.into(), owner.clone());
        }
        if let Some(org) = limit_org {
            labels.insert(LIMIT_ORG_LABEL.into(), org.to_string());
        }

        let local_binds: Vec<LocalBind> = repos
            .iter()
            .filter(|r| r.kind == RepoKind::Local)
            .map(|r| {
                let target = r
                    .target
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .unwrap_or(&r.name);
                LocalBind {
                    host_path: r.path.as_deref().unwrap_or("").trim().to_string(),
                    target: target.to_string(),
                }
            })
            .collect();

        let spec = LaunchSpec {
            size: size.clone(),
            image: self.cfg.image_for(runtime),
            runtime,
            workspace_dir,
            env,
            workspace_host_dir: ws_dir,
            local_binds,
            labels,
            name,
            port,
        };
        let launched = match self.driver.launch(&spec).await {
            Ok(launched) => launched,
            Err(e) => {
                // The runtime names a session after its workspace, so two
                // launches racing for one workspace are two attempts at one
                // name and the loser is refused (a Kubernetes 409). Whoever
                // won has a session running with its own tokens, and that is
                // the session to hand back — the ones minted here reach
                // nothing. Ask the runtime rather than trust the reason.
                if let Some(existing) = self
                    .refresh()
                    .await
                    .unwrap_or_default()
                    .into_values()
                    .find(|s| s.id == session_id && s.state != SessionState::Stopped)
                {
                    tracing::info!(
                        session_id = %existing.id,
                        "studio-session: launch lost a race for this workspace — \
                         reusing the session that won ({e:#})"
                    );
                    // The winner holds its own unit; this one launched nothing.
                    self.release_session(&leases).await;
                    let id = existing.id;
                    return Ok((self.probe(id).await.unwrap_or(existing), true));
                }
                self.release_session(&leases).await;
                return Err(e);
            }
        };

        let session = Session {
            id: session_id,
            workspace_id,
            tenant_id,
            handle: launched.handle,
            address: launched.address,
            state: SessionState::Starting,
            created_at_epoch_secs: now_secs(),
            launch_id: Some(launch_id),
            session_token,
            control_token,
            ide: Some(runtime),
            owner,
            limit_org,
            size,
            sources: root_repo
                .iter()
                .map(|_| "workspace root (git)".to_string())
                .chain(repos.iter().map(|r| {
                    format!(
                        "{} ({})",
                        r.name,
                        match r.kind {
                            RepoKind::Git => "git",
                            RepoKind::Local => "local",
                        }
                    )
                }))
                .collect(),
        };
        // It runs: the held unit stays counted until it ends. A commit that
        // fails leaves it uncounted, so it does not stay (fail closed).
        for (index, lease) in leases.iter().enumerate() {
            let admission = self.admission().await;
            if let Err(e) = admission.commit(lease).await {
                if let Err(error) = self.driver.destroy(&session.handle).await {
                    tracing::warn!(%error, handle = %session.handle, "studio-session: the uncounted session could not be stopped");
                }
                for committed in &leases[..index] {
                    if committed.holds() {
                        let _ = admission.give_back(&committed.allocation).await;
                    }
                }
                self.release_session(&leases[index..]).await;
                return Err(crate::admission::LimitsUnavailable(format!("{e:#}")).into());
            }
        }
        self.cache_put(session.clone()).await;
        Ok((session, false))
    }

    /// The admission port: the hub's (the kit's that counts limits, when it
    /// runs), else one that admits everything.
    async fn admission(&self) -> crate::admission::Admission {
        #[cfg(test)]
        if let Some((admission, _)) = self
            .admission
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            return admission.clone();
        }
        match self.hub.read().await.as_ref().map(Arc::clone) {
            Some(hub) => crate::admission::Admission::new(hub),
            None => crate::admission::Admission::none(),
        }
    }

    /// Count with `admission`, every launch in organization `org`: what a
    /// test reads back.
    #[cfg(test)]
    pub(crate) fn set_admission(&self, admission: crate::admission::Admission, org: Uuid) {
        *self
            .admission
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((admission, org));
    }

    /// The organization whose limits count a session in `workspace_id`;
    /// `None` when there is none above it (nothing to count against), or no
    /// account-management client to ask.
    async fn limits_org(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Option<Uuid> {
        #[cfg(test)]
        if let Some((_, org)) = self
            .admission
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            return Some(*org);
        }
        let am = self
            .account_management
            .read()
            .await
            .as_ref()
            .map(Arc::clone)?;
        crate::organizations::sdk::organization_of(am.as_ref(), ctx, workspace_id).await
    }

    /// Hold one running session of the organization's limit for this launch.
    /// `Ok(None)`: no organization to count against. An error is a
    /// [`crate::admission::Refusal`] or [`crate::admission::LimitsUnavailable`].
    async fn reserve_session(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        session_id: Uuid,
        launch_id: Uuid,
        size: Option<&super::driver::SessionSize>,
    ) -> anyhow::Result<Vec<crate::admission::Lease>> {
        let Some(org) = self.limits_org(ctx, workspace_id).await else {
            if size.is_some() {
                return Err(crate::admission::LimitsUnavailable(
                    "session organization unavailable".into(),
                )
                .into());
            }
            return Ok(vec![]);
        };
        // The port acts in the organization on the core's proof: `create`
        // checked that the caller reaches the workspace, and the
        // organization above it was just read as the caller.
        let within = studio_kit_ports::reach::Reached::vouch(crate::org_scope::voucher(), ctx, org)
            .map_err(|e| {
                crate::admission::LimitsUnavailable(format!(
                    "the organization {org} could not be acted in: {e}"
                ))
            })?;
        let mut leases = Vec::new();
        let admission = self.admission().await;
        for allocation in session_allocations(org, session_id, launch_id, size) {
            let gpu = allocation.resource == crate::admission::resources::SESSION_GPUS;
            match admission.reserve(&within, allocation).await.into_lease() {
                Ok(lease) if !gpu || lease.holds() => leases.push(lease),
                Ok(_) => {
                    self.release_session(&leases).await;
                    return Err(
                        crate::admission::LimitsUnavailable("GPU quota required".into()).into(),
                    );
                }
                Err(e) => {
                    self.release_session(&leases).await;
                    return Err(e);
                }
            }
        }
        Ok(leases)
    }

    async fn release_session(&self, leases: &[crate::admission::Lease]) {
        for lease in leases {
            if let Err(e) = self.admission().await.release(lease).await {
                tracing::warn!(key=%lease.allocation.key,"session reservation release failed ({e:#})");
            }
        }
    }

    async fn give_back(&self, session: &Session) {
        self.release_allocations(
            session.id,
            session.limit_org,
            session.launch_id,
            session.size.as_ref(),
        )
        .await;
    }

    async fn release_allocations(
        &self,
        id: Uuid,
        org: Option<Uuid>,
        launch: Option<Uuid>,
        size: Option<&super::driver::SessionSize>,
    ) {
        let (Some(org), Some(launch)) = (org, launch) else {
            return;
        };
        for allocation in session_allocations(org, id, launch, size) {
            if size.is_some_and(|s| !s.held.contains(&allocation.resource)) {
                continue;
            }
            if let Err(e) = self.admission().await.give_back(&allocation).await {
                tracing::warn!(key=%allocation.key,"session quota return failed ({e:#})");
            }
        }
    }

    /// Materialize the canonical `.cf-workspace.toml` (`[sources.<id>]`
    /// sections — the format owned by the Theia Studio extension's Workspace
    /// Sources). A missing file is created from scratch; an existing file
    /// (e.g. a CLI-created workspace) is APPENDED with sources it does not
    /// list yet — existing content is never modified or reordered.
    fn materialize_workspace_toml(&self, ws_dir: &str, repos: &[RepoSpec]) -> anyhow::Result<()> {
        let path = format!("{ws_dir}/.cf-workspace.toml");
        let existing = std::fs::read_to_string(&path).ok();
        let missing: Vec<&RepoSpec> = match &existing {
            Some(content) => repos
                .iter()
                .filter(|r| {
                    !content.contains(&format!("[sources.{}]", r.name))
                        && !content.contains(&format!("[sources.\"{}\"]", r.name))
                })
                .collect(),
            None => repos.iter().collect(),
        };
        if existing.is_some() && missing.is_empty() {
            return Ok(());
        }
        let mut toml = match existing {
            Some(content) => {
                let mut c = content;
                if !c.ends_with('\n') {
                    c.push('\n');
                }
                c
            }
            None => String::from("version = \"1.0\"\n"),
        };
        for r in missing {
            let target = r
                .target
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or(&r.name);
            toml.push_str(&format!("\n[sources.{}]\nrole = \"codebase\"\n", r.name));
            if r.kind == RepoKind::Git {
                toml.push_str(&format!(
                    "url = \"{}\"\n",
                    r.url.as_deref().unwrap_or("").trim()
                ));
                if let Some(b) = r.branch.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
                    toml.push_str(&format!("branch = \"{b}\"\n"));
                }
            }
            // Cloned by the entrypoint / bind-mounted by the session manager.
            toml.push_str(&format!("path = \"{target}\"\n"));
        }
        std::fs::write(&path, toml).with_context(|| format!("cannot write {path}"))?;
        Ok(())
    }

    /// Rewrite `.cf-workspace.toml` to exactly the current sources (managed
    /// workspaces only). Authoritative: a source detached in the portal is
    /// dropped here, so the Theia Workspace Sources panel stops listing it.
    fn rewrite_workspace_toml(&self, ws_dir: &str, repos: &[RepoSpec]) -> anyhow::Result<()> {
        let path = format!("{ws_dir}/.cf-workspace.toml");
        let mut toml = String::from("version = \"1.0\"\n");
        for r in repos {
            let target = r
                .target
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or(&r.name);
            toml.push_str(&format!("\n[sources.{}]\nrole = \"codebase\"\n", r.name));
            if r.kind == RepoKind::Git {
                toml.push_str(&format!(
                    "url = \"{}\"\n",
                    r.url.as_deref().unwrap_or("").trim()
                ));
                if let Some(b) = r.branch.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
                    toml.push_str(&format!("branch = \"{b}\"\n"));
                }
            }
            toml.push_str(&format!("path = \"{target}\"\n"));
        }
        std::fs::write(&path, toml).with_context(|| format!("cannot write {path}"))?;
        Ok(())
    }

    /// Delete source clones in a managed workspace that no longer belong to any
    /// current source — the "junk" the IDE's Source Control was showing. Only
    /// top-level directories that are actual git clones (`.git` present) and are
    /// not a current source are removed; dotfiles and non-repo content are left
    /// untouched. Best-effort: a failure to remove one is logged, not fatal.
    fn prune_stale_sources(&self, ws_dir: &str, repos: &[RepoSpec]) {
        let mut expected: std::collections::HashSet<String> = std::collections::HashSet::new();
        for r in repos {
            let dir = r
                .target
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or(&r.name);
            // The first path segment is the top-level dir under the workspace.
            if let Some(top) = dir.split('/').next().filter(|s| !s.is_empty()) {
                expected.insert(top.to_string());
            }
        }
        let base = std::path::Path::new(ws_dir);
        let read = match std::fs::read_dir(base) {
            Ok(r) => r,
            Err(_) => return,
        };
        let mut removed: Vec<String> = Vec::new();
        for entry in read.flatten() {
            let path = entry.path();
            let name = match path.file_name().and_then(|n| n.to_str()) {
                Some(n) => n.to_string(),
                None => continue,
            };
            if name.starts_with('.') {
                continue; // .git of a root repo, .cf-workspace.toml, dotdirs
            }
            if !path.is_dir() || expected.contains(&name) {
                continue;
            }
            // Only prune actual clones — never arbitrary content the user made.
            if !path.join(".git").exists() {
                continue;
            }
            match std::fs::remove_dir_all(&path) {
                Ok(()) => removed.push(name),
                Err(e) => tracing::warn!(
                    dir = %path.display(),
                    error = %e,
                    "studio-session: could not remove stale source clone"
                ),
            }
        }
        if !removed.is_empty() {
            tracing::info!(
                removed = ?removed,
                workspace_dir = %ws_dir,
                "studio-session: removed stale source clones from the workspace"
            );
        }
    }

    /// Refresh state: Starting → Running once the session port accepts a
    /// connection (driver probe).
    pub async fn get(&self, ctx: &SecurityContext, id: Uuid) -> Option<Session> {
        let session = self.snapshot().await.remove(&id)?;
        // Somebody else's own session is not there either (ADR-0080 §7).
        if !session.is_for(ctx) || !self.may_reach(ctx, session.workspace_id).await {
            return None; // not yours == not there; saying which would say it exists
        }
        self.probe(id).await
    }

    /// The live session of `workspace_id` the caller may have: their own
    /// first, else a shared one. `None` when there is neither.
    async fn reusable(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Option<Session> {
        let mut candidates: Vec<Session> = self
            .snapshot()
            .await
            .into_values()
            .filter(|s| {
                s.workspace_id == workspace_id && s.state != SessionState::Stopped && s.is_for(ctx)
            })
            .collect();
        // Own (`Some` owner) before shared (`None`).
        candidates.sort_by_key(|s| s.owner.is_none());
        candidates.into_iter().next()
    }

    /// A session by id with NO access decision.
    ///
    /// For the caller that cannot make one: the scheduled `await_ready` run
    /// holds a `TaskContext`, not a `SecurityContext`, and it exists only
    /// because [`Self::create`] already authorized this very launch. Everything
    /// a person reaches goes through [`Self::get`].
    pub async fn probe(&self, id: Uuid) -> Option<Session> {
        let mut session = self.snapshot().await.remove(&id)?;
        if session.state != SessionState::Starting {
            return Some(session);
        }
        // Whether the IDE is answering yet is the one thing the runtime cannot
        // tell us — a Pod is `Running` well before Theia binds — so it is
        // probed here, outside the cache lock, and remembered so the next
        // refresh keeps it (see [`Self::refresh`]).
        if !self
            .driver
            .is_reachable_at(&session.handle, &session.address)
            .await
        {
            return Some(session);
        }
        session.state = SessionState::Running;
        let mut cache = self.sessions.write().await;
        match cache.by_id.get_mut(&id) {
            Some(cached) => {
                cached.state = SessionState::Running;
                Some(cached.clone())
            }
            // Destroyed while we probed. It is gone, and saying so is better
            // than re-inserting it.
            None => None,
        }
    }

    /// A terminal provider error the readiness run can show to the caller.
    pub async fn launch_fault(&self, id: Uuid) -> Option<String> {
        let handle = self.snapshot().await.get(&id)?.handle.clone();
        self.driver.launch_fault(&handle).await
    }

    /// How far a starting session's runtime has come, for the readiness run's
    /// phase; `None` when the session is unknown or its driver cannot say.
    pub async fn launch_stage(&self, id: Uuid) -> Option<super::driver::LaunchStage> {
        let handle = self.snapshot().await.get(&id)?.handle.clone();
        self.driver.launch_stage(&handle).await
    }

    /// How long a starting session may take where its runtime says it needs
    /// longer than the readiness run's default, with when it was launched
    /// (seconds since the epoch); `None` keeps the default.
    pub async fn start_wait(&self, id: Uuid) -> Option<(super::driver::StartWait, u64)> {
        let (handle, created) = {
            let sessions = self.snapshot().await;
            let session = sessions.get(&id)?;
            (session.handle.clone(), session.created_at_epoch_secs)
        };
        Some((self.driver.start_wait(&handle).await?, created))
    }

    /// Proxy lookup by session id ALONE. The browser opens the IDE in an
    /// iframe and cannot carry the caller's platform token, so the tenant
    /// check the REST API does is impossible here — the per-session gate token
    /// (256-bit, handed only to the owner by the create call, enforced by the
    /// session container's own entry gate) is the capability instead. This
    /// returns the session to proxy to, as the runtime last listed it: its
    /// address, what the proxy holds a transfer to (#1305), and a shared one
    /// also asks for a person ticket (`persons.rs`).
    pub async fn proxy_session(&self, id: Uuid) -> Option<Session> {
        self.snapshot().await.get(&id).cloned()
    }

    /// Resolve the internal IDE control endpoint for the caller's live
    /// session on `workspace_id` (ADR-0022). `None` unless the bridge is
    /// enabled, a live session exists for this tenant+workspace, it carries
    /// a control token, and this build has its IDE runtime. The control API is
    /// served behind the session's gate on its own port, under the path and
    /// token header its runtime names (ADR-0080); a dedicated internal port /
    /// Service is the production hardening.
    #[allow(dead_code)]
    pub async fn control_endpoint(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Option<crate::studio_session::sdk::IdeControlEndpoint> {
        if !self.cfg.ide_control_enabled {
            return None;
        }
        if !self.may_reach(ctx, workspace_id).await {
            return None;
        }
        let session = self.reusable(ctx, workspace_id).await?;
        if session.control_token.is_empty() {
            return None;
        }
        Some(crate::studio_session::sdk::IdeControlEndpoint {
            session_id: session.id,
            base_url: self.control_base_url(&session.address),
            token: session.control_token.clone(),
            runtime: session.ide?,
        })
    }

    /// Where a session's control API answers: behind its gate, on the
    /// session's own port.
    fn control_base_url(&self, address: &SessionAddress) -> String {
        match address {
            SessionAddress::Loopback { port } => {
                format!("http://{}:{port}", self.cfg.control_reach_host)
            }
            SessionAddress::Service { host, port } => format!("http://{host}:{port}"),
        }
    }

    /// Reverse-resolve a per-session S2S control token to its session's
    /// trusted `(tenant, workspace)` coordinates. The token is minted per
    /// session (256 random bits, carried on `X-CFS-Theia-Token`), so this is
    /// the studio-theia ingress's authentication primitive: it bypasses
    /// `SecurityContext` because it is what mints one. `None` for an empty,
    /// unknown, stopped, or forged token, or when the bridge is disabled.
    /// (Plain `==` matches repo style; a constant-time compare is a cheap
    /// future hardening.)
    pub async fn resolve_control_token(
        &self,
        token: &str,
    ) -> Option<crate::studio_session::sdk::SessionIdentity> {
        if !self.cfg.ide_control_enabled || token.is_empty() {
            return None;
        }
        self.snapshot()
            .await
            .into_values()
            .find(|s| s.state != SessionState::Stopped && s.control_token == token)
            .map(|s| crate::studio_session::sdk::SessionIdentity {
                session_id: s.id,
                tenant_id: s.tenant_id,
                workspace_id: s.workspace_id,
                ide: s.ide.map(|runtime| runtime.id),
            })
    }

    /// The sessions this caller reaches.
    ///
    /// One access question per session, in sequence rather than concurrently:
    /// the runtime admits one session per workspace and a namespace holds a
    /// handful, so this is a short loop, and fanning it out would trade
    /// readability for a saving nobody can measure.
    pub async fn list(&self, ctx: &SecurityContext) -> Vec<Session> {
        let mut reachable = Vec::new();
        for session in self.snapshot().await.into_values() {
            if session.is_for(ctx) && self.may_reach(ctx, session.workspace_id).await {
                reachable.push(session);
            }
        }
        reachable
    }

    pub async fn stop(&self, ctx: &SecurityContext, id: Uuid) -> anyhow::Result<bool> {
        let Some(session) = self.snapshot().await.remove(&id) else {
            return Ok(false);
        };
        if !session.is_for(ctx) || !self.may_reach(ctx, session.workspace_id).await {
            return Ok(false); // not yours == not there, as in `get`
        }
        self.driver.destroy(&session.handle).await?;
        self.give_back(&session).await;
        self.cache_forget(id).await;
        Ok(true)
    }

    /// End a launch its readiness run gave up on (`session.await_ready`): the
    /// runtime is destroyed while the session is still the launch the run
    /// watched (`handle`) and still not answering.
    ///
    /// Without this nothing ended it. The reaper stops a session past its
    /// maximum age (hours) or one a browser left, and a launch that never came
    /// up has had no browser to leave — so a VM that missed its wait kept its
    /// server and its boot volume until somebody launched again. The driver's
    /// `destroy` is what `stop` uses: on OpenStack the boot volume goes with
    /// the server and the workspace volume stays, so the work survives.
    ///
    /// A different handle is a newer launch of the same session id, and a
    /// running one came up after all: neither is touched. Answers whether a
    /// runtime was destroyed.
    pub async fn abandon_launch(&self, id: Uuid, handle: &str) -> anyhow::Result<bool> {
        let Some(session) = self.snapshot().await.remove(&id) else {
            return Ok(false);
        };
        if session.handle != handle || session.state == SessionState::Running {
            return Ok(false);
        }
        self.driver.destroy(&session.handle).await?;
        self.give_back(&session).await;
        self.cache_forget(id).await;
        Ok(true)
    }

    /// End every session of `workspace_id` — the shared one and each person's
    /// own — because the project itself is being deleted. Not a person's
    /// action on their session: whoever asked was authorized for the deletion
    /// by the gear that deletes it, so no session is "not yours" here.
    ///
    /// Listed fresh from the runtime, not from the cache, so a session another
    /// replica launched a moment ago is not left running in a deleted project.
    /// Answers how many were ended; a session the runtime refuses to stop is an
    /// error, and the deletion it was for does not go ahead.
    pub async fn end_all_of(&self, workspace_id: Uuid) -> anyhow::Result<usize> {
        let mut ended = 0;
        for session in self.refresh().await?.into_values() {
            if session.workspace_id != workspace_id {
                continue;
            }
            self.driver.destroy(&session.handle).await?;
            self.give_back(&session).await;
            self.cache_forget(session.id).await;
            ended += 1;
        }
        Ok(ended)
    }

    /// Take `projects` away from somebody who lost access there (#1311):
    /// their own sessions (owner one of `subjects`) end; on every shared one
    /// they are cut off — their IDE connections through the proxy close and
    /// their ticket is refused there — while everybody else stays
    /// (`persons.rs`). Listed fresh from the runtime, as [`Self::end_all_of`]
    /// does. `shared` counts the shared sessions they were cut off.
    pub async fn end_reached_by(
        &self,
        subjects: &[String],
        projects: &[Uuid],
    ) -> anyhow::Result<super::sdk::SessionsEnded> {
        let mut ended = super::sdk::SessionsEnded::default();
        if projects.is_empty() {
            return Ok(ended);
        }
        let people: Vec<Uuid> = subjects
            .iter()
            .filter_map(|s| Uuid::parse_str(s).ok())
            .collect();
        self.leave_git_projects(&people, projects).await;
        for session in self.refresh().await?.into_values() {
            if !projects.contains(&session.workspace_id) {
                continue;
            }
            match session.owner.as_deref() {
                None => {
                    let closed = self.persons.cut_off(session.id, &people);
                    self.end_people_git_tokens(session.id, &people).await;
                    tracing::info!(
                        session = %session.id,
                        connections = closed,
                        "studio-session: a person lost access; cut off the shared session"
                    );
                    ended.shared += 1;
                    continue;
                }
                Some(owner) if subjects.iter().any(|s| s == owner) => ended.own += 1,
                Some(_) => continue,
            }
            self.driver.destroy(&session.handle).await?;
            self.give_back(&session).await;
            self.cache_forget(session.id).await;
        }
        Ok(ended)
    }

    /// May the caller open (or be handed) a session of `workspace_id`: do
    /// they hold `session.open` there (#1311)? On the `tenant` model every
    /// member does; on the roles model a grant on the organization or on
    /// this project carries it. No identity port or no organization above
    /// the workspace answers yes, as before the check.
    async fn may_open_in(&self, ctx: &SecurityContext, workspace_id: Uuid) -> bool {
        let Some(hub) = self.hub.read().await.as_ref().map(Arc::clone) else {
            return true;
        };
        let Ok(authority) = hub.get_scoped::<dyn studio_kit_ports::org::OrgAuthority>(
            &toolkit::client_hub::ClientScope::gts_id(crate::user_profile::IDENTITY_INSTANCE_ID),
        ) else {
            return true;
        };
        let am = self
            .account_management
            .read()
            .await
            .as_ref()
            .map(Arc::clone);
        let Some(am) = am else {
            return true;
        };
        let Some(org) =
            crate::organizations::sdk::organization_of(am.as_ref(), ctx, workspace_id).await
        else {
            return true;
        };
        authority
            .may_use_in_project(ctx, org, workspace_id, SESSION_OPEN)
            .await
    }

    /// Next free port in the configured range (not used by known sessions).
    /// Only the Docker driver publishes it; the Kubernetes driver targets the
    /// fixed in-container port and ignores the value.
    async fn allocate_port(&self) -> anyhow::Result<u16> {
        let used: Vec<u16> = self
            .snapshot()
            .await
            .into_values()
            .filter_map(|s| match s.address {
                SessionAddress::Loopback { port } => Some(port),
                SessionAddress::Service { .. } => None,
            })
            .collect();
        (self.cfg.port_range_start..=self.cfg.port_range_end)
            .find(|p| !used.contains(p))
            .ok_or_else(|| anyhow!("no free session ports in the configured range"))
    }

    /// Take stock of the sessions left over from a previous backend run, so a
    /// restart does not orphan running IDE sessions.
    ///
    /// Nothing is adopted any more in the sense of being taken into a registry
    /// this process owns — the runtime keeps its sessions whether or not the
    /// backend asks. This is the first listing, done at boot so the count can
    /// be logged rather than discovered on the first request.
    pub async fn adopt_existing(&self) -> anyhow::Result<usize> {
        Ok(self.refresh().await?.len())
    }

    /// The usage records of every running session's completed windows, as of
    /// `now` (see [`super::metering`]). Listed from the driver, like
    /// [`Self::reap_expired`], so one pass covers what every replica launched.
    ///
    /// # Errors
    ///
    /// Only when the runtime cannot be listed.
    pub async fn usage_of_running(
        &self,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<Vec<crate::metering::UsageRecord>> {
        use super::metering::{Running, mebibytes, millicores, records_of};
        let size = crate::metering::Runtime {
            seconds: 0,
            gpus: 0,
            cpu_millicores: millicores(&self.cfg.k8s_session_cpu_request).unwrap_or(0),
            memory_mib: mebibytes(&self.cfg.k8s_session_memory_request).unwrap_or(0),
        };
        let mut out = Vec::new();
        for session in self.driver.list_adoptable().await? {
            // Unknown age: no window can be told, and none is guessed.
            if !session.running || session.created_at_epoch_secs == 0 {
                continue;
            }
            let Ok(created_at) = time::OffsetDateTime::from_unix_timestamp(
                i64::try_from(session.created_at_epoch_secs).unwrap_or(i64::MAX),
            ) else {
                continue;
            };
            let launch = match session.launch_id {
                Some(id) => id.to_string(),
                None => format!("{}@{}", session.handle, session.created_at_epoch_secs),
            };
            let running = Running {
                tenant_id: session.workspace_id,
                launch,
                created_at,
            };
            let actual = session
                .size
                .as_ref()
                .map_or(size, |s| crate::metering::Runtime {
                    seconds: 0,
                    gpus: s.gpus,
                    cpu_millicores: u32::from(s.vcpus) * 1000,
                    memory_mib: s.memory_gib.saturating_mul(1024),
                });
            let driver = self
                .driver
                .driver_of(&session.handle)
                .unwrap_or_else(|| self.cfg.driver.clone());
            out.extend(records_of(&running, now, &driver, actual));
        }
        Ok(out)
    }

    /// One reaping pass: stop every session past `max_session_secs` (a hard
    /// cap: a browser on it does not save it), and every one no browser has
    /// had open for `idle_session_secs`.
    ///
    /// The list comes from the **driver**, not from this process's session map.
    /// That map only holds what this replica launched, plus what it adopted when
    /// it booted — a session launched by another replica afterwards is not in
    /// it. Asking the runtime instead makes one pass enough for everything the
    /// driver can see, which is what lets a schedule fire this in one replica
    /// (see [`super::reap_task`]) rather than every replica running its own
    /// timer over its own partial view.
    ///
    /// # Errors
    ///
    /// Only when the runtime cannot be listed at all. A single session the
    /// driver refuses to stop is counted in [`ReapOutcome::failed`] and left
    /// for the next pass.
    pub async fn reap_expired(&self) -> anyhow::Result<ReapOutcome> {
        // Idle is told by either witness: the IDE proxy's record of a
        // Kubernetes session's browsers (always), or the session's own report
        // (with the bridge on).
        let idle_reaping = self.cfg.idle_session_secs != 0;
        if self.cfg.max_session_secs == 0 && !idle_reaping {
            return Ok(ReapOutcome::default());
        }
        let now = now_secs();
        // 0 is before every creation time: with no maximum age, nothing expires.
        let cutoff = if self.cfg.max_session_secs == 0 {
            0
        } else {
            now.saturating_sub(self.cfg.max_session_secs)
        };
        let (expired, rest): (Vec<AdoptedSession>, Vec<AdoptedSession>) = self
            .driver
            .list_adoptable()
            .await?
            .into_iter()
            // A session whose creation time the runtime did not report reads
            // as epoch 0 — "created in 1970" — and every cutoff is after that,
            // so the worst possible reading of "I do not know how old this is"
            // used to be "destroy it". A Pod that has just been created is
            // exactly the one most likely to be listed without a timestamp,
            // and it is the one a person is waiting on.
            //
            // The cache already refuses to believe a zero (see `refresh`);
            // this is the same refusal on the path that acts on it.
            .partition(|s| s.created_at_epoch_secs != 0 && s.created_at_epoch_secs < cutoff);

        // Idle: asked only of a session old enough to have been idle that
        // long, so a Pod still starting is never even probed. Its creation is
        // also where its idle clock starts — one nobody opened is idle since
        // boot — so a younger one cannot have been idle long enough anyway.
        let mut idle = Vec::new();
        if idle_reaping {
            let window = self.cfg.idle_session_secs;
            let old_enough = now.saturating_sub(window);
            for session in rest {
                if !session.running
                    || session.created_at_epoch_secs == 0
                    || session.created_at_epoch_secs > old_enough
                {
                    continue;
                }
                // A Kubernetes session is reached only through the IDE proxy,
                // so the proxy's record answers first: an open websocket or a
                // recent request keeps it, whatever the IDE reports; nothing
                // for the whole window stops it. Only a record too young to
                // tell (this process just started) falls through to the IDE.
                if matches!(session.address, SessionAddress::Service { .. }) {
                    let id = session_id_for_owner(session.workspace_id, session.owner.as_deref());
                    match self.presence.presence(id, now, window) {
                        Presence::Attached => continue,
                        Presence::Away => {
                            idle.push(session);
                            continue;
                        }
                        Presence::Unknown => {}
                    }
                }
                if !self.cfg.ide_control_enabled || session.control_token.is_empty() {
                    continue;
                }
                // Only an IDE that reports it is asked (ADR-0080): one that
                // cannot see the browser has no answer, and no answer never
                // stops a session.
                let Some(runtime) = crate::ide_runtime::of_label(session.ide.as_deref())
                    .filter(|r| r.can(crate::ide_runtime::Capability::IdleReport))
                else {
                    continue;
                };
                let base_url = self.control_base_url(&session.address);
                let idle_for = self
                    .activity
                    .idle_secs(&base_url, &runtime.control, &session.control_token)
                    .await;
                if idle_for.is_some_and(|secs| secs >= self.cfg.idle_session_secs) {
                    idle.push(session);
                }
            }
        }

        let mut outcome = ReapOutcome {
            expired: expired.len(),
            idle: idle.len(),
            ..ReapOutcome::default()
        };
        for session in expired.into_iter().chain(idle) {
            match self.driver.destroy(&session.handle).await {
                Ok(()) => {
                    outcome.stopped += 1;
                    let id = session_id_for_owner(session.workspace_id, session.owner.as_deref());
                    self.release_allocations(
                        id,
                        session.limit_org,
                        session.launch_id,
                        session.size.as_ref(),
                    )
                    .await;
                    // Drop it from the cache too, so a listing still inside
                    // its TTL does not keep offering a session that is gone.
                    self.cache_forget(id).await;
                    self.presence.forget(id);
                }
                Err(e) => {
                    outcome.failed += 1;
                    tracing::warn!(
                        handle = %session.handle,
                        workspace_id = %session.workspace_id,
                        "studio-session: could not stop an expired or idle session: {e:#}"
                    );
                }
            }
        }
        Ok(outcome)
    }
}

/// What one launch of a session holds of its organization's limit: one
/// `studio.sessions.running`, keyed by the session and the launch, so the
/// same launch is the same allocation in every process that ends it.
fn session_allocations(
    org: Uuid,
    id: Uuid,
    launch: Uuid,
    size: Option<&super::driver::SessionSize>,
) -> Vec<crate::admission::Allocation> {
    use crate::admission::resources;
    let mut allocations = vec![session_allocation(org, id, launch)];
    if let Some(size) = size {
        for (resource, amount) in [
            (resources::SESSION_VCPUS, u64::from(size.vcpus)),
            (resources::SESSION_MEMORY_GIB, u64::from(size.memory_gib)),
            (resources::SESSION_GPUS, u64::from(size.gpus)),
        ] {
            if amount > 0 {
                allocations.push(crate::admission::Allocation {
                    org,
                    resource: resource.into(),
                    amount,
                    key: format!("studio-session:{id}:{launch}:{resource}"),
                });
            }
        }
    }
    allocations
}

fn session_allocation(
    org: Uuid,
    session_id: Uuid,
    launch_id: Uuid,
) -> crate::admission::Allocation {
    crate::admission::Allocation {
        org,
        resource: crate::admission::resources::SESSIONS_RUNNING.to_owned(),
        amount: 1,
        key: format!("studio-session:{session_id}:{launch_id}"),
    }
}

/// The name a person recognizes as their own: the display name, then the two
/// name parts, then the username. Never a blank string — git accepts one and
/// the commit then reads as authored by nobody at all, which is worse than
/// the `Constructor Studio` fallback because it looks deliberate.
fn git_author_name(
    display_name: Option<&str>,
    first_name: Option<&str>,
    last_name: Option<&str>,
    username: &str,
) -> String {
    // A named function, not a closure: as a closure the nested `filter` makes
    // the borrow checker tie the argument's lifetime to the closure itself.
    fn present(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|v| !v.is_empty())
    }
    if let Some(display) = present(display_name) {
        return display.to_string();
    }
    match (present(first_name), present(last_name)) {
        (Some(first), Some(last)) => format!("{first} {last}"),
        (Some(one), None) | (None, Some(one)) => one.to_string(),
        (None, None) => username.trim().to_string(),
    }
}

/// What the installation's `ide_boundary` says.
enum Ceiling {
    /// Nothing configured: the installation has no boundary.
    None,
    Policy(serde_json::Value),
    /// Configured, but not a JSON object.
    Unreadable,
}

fn read_ceiling(configured: &str) -> Ceiling {
    let raw = configured.trim();
    if raw.is_empty() {
        return Ceiling::None;
    }
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(policy @ serde_json::Value::Object(_)) => Ceiling::Policy(policy),
        _ => Ceiling::Unreadable,
    }
}

/// `STUDIO_IDE_BOUNDARY=…` for a session (#1146): the installation's policy
/// (`configured`) narrowed by the organization's (`narrowing`), as compact
/// JSON, or `off` for no boundary. The IDE applies it and decides nothing.
///
/// Fails closed: a policy that is configured and unreadable, one that is
/// owed (`guaranteed`, the edition's `ide-boundary`) and not configured, and
/// an organization's narrowing that cannot be read where a policy applies,
/// each give the strictest policy, never none.
fn boundary_env(
    configured: &str,
    guaranteed: bool,
    narrowing: Result<Option<serde_json::Value>, String>,
) -> String {
    use studio_kit_ports::ide_boundary::{narrow, strictest};
    let line = |policy: serde_json::Value| format!("STUDIO_IDE_BOUNDARY={policy}");
    let ceiling = match read_ceiling(configured) {
        Ceiling::Policy(policy) => Some(policy),
        Ceiling::None if !guaranteed => None,
        Ceiling::None => {
            tracing::error!(
                "studio-session: the edition guarantees an IDE boundary and ide_boundary is \
                 not set; sessions get the strictest policy"
            );
            return line(strictest(None));
        }
        Ceiling::Unreadable => {
            tracing::error!(
                "studio-session: ide_boundary is not a JSON object; sessions get the strictest \
                 policy"
            );
            return line(strictest(None));
        }
    };
    match narrowing {
        Ok(narrowing) => narrow(ceiling.as_ref(), narrowing.as_ref())
            .map_or_else(|| "STUDIO_IDE_BOUNDARY=off".to_owned(), line),
        Err(why) if ceiling.is_some() || guaranteed => {
            tracing::warn!(
                "studio-session: the organization's IDE boundary could not be read ({why}); \
                 the session gets the strictest policy"
            );
            line(strictest(ceiling.as_ref()))
        }
        Err(why) => {
            tracing::warn!(
                "studio-session: the organization's IDE boundary could not be read ({why}); \
                 the installation has none, so the session has none"
            );
            "STUDIO_IDE_BOUNDARY=off".to_owned()
        }
    }
}

/// The model names a session is told, where only OpenCode runs as its agent
/// (the edition guarantees `opencode-only`, ADR-0094 D11, #1321): without the
/// entries only Codex and Claude Code read (`STUDIO_CODEX_*`,
/// `ANTHROPIC_MODEL`, `ANTHROPIC_SMALL_FAST_MODEL`, `ANTHROPIC_DEFAULT_*`),
/// whose harnesses that image does not carry. Elsewhere, every entry.
fn opencode_only(env: Vec<String>, only_opencode: bool) -> Vec<String> {
    const HARNESS_ONLY: [&str; 4] = [
        "STUDIO_CODEX_",
        "ANTHROPIC_MODEL=",
        "ANTHROPIC_SMALL_FAST_MODEL=",
        "ANTHROPIC_DEFAULT_",
    ];
    if !only_opencode {
        return env;
    }
    env.into_iter()
        .filter(|entry| !HARNESS_ONLY.iter().any(|prefix| entry.starts_with(prefix)))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_git_address_is_rewritten_by_the_first_pair_that_starts_it() {
        let rules = "https://portal.example/gitea/ http://gitea.ns.svc.cluster.local/gitea/;\n\
                     https://other.example/ http://other.ns.svc/ ; broken";
        assert_eq!(
            super::rewrite_git_url("https://portal.example/gitea/acme/app.git", rules),
            "http://gitea.ns.svc.cluster.local/gitea/acme/app.git"
        );
        assert_eq!(
            super::rewrite_git_url("https://other.example/x.git", rules),
            "http://other.ns.svc/x.git"
        );
        assert_eq!(
            super::rewrite_git_url("https://github.com/acme/app.git", rules),
            "https://github.com/acme/app.git"
        );
        assert_eq!(
            super::rewrite_git_url("https://a/b.git", ""),
            "https://a/b.git"
        );
    }

    use uuid::Uuid;

    use super::{boundary_env, git_author_name, session_id_for};

    #[test]
    fn sized_allocations_are_reproducible_per_launch_and_skip_unused_devices() {
        let mut size = super::super::driver::SessionSize {
            id: "large".into(),
            vcpus: 4,
            memory_gib: 16,
            gpus: 2,
            default: false,
            held: vec![],
            runtime: None,
        };
        let org = Uuid::from_u128(1);
        let id = Uuid::from_u128(2);
        let launch = Uuid::from_u128(3);
        let allocations = super::session_allocations(org, id, launch, Some(&size));
        assert_eq!(
            allocations.iter().map(|a| a.amount).collect::<Vec<_>>(),
            [1, 4, 16, 2]
        );
        size.gpus = 0;
        let cpu = super::session_allocations(org, id, launch, Some(&size));
        assert_eq!(cpu.len(), 3);
        for (before, after) in allocations.iter().zip(cpu) {
            assert_eq!(before.key, after.key);
        }
        let next = super::session_allocations(org, id, Uuid::from_u128(4), Some(&size));
        assert!(
            next.iter()
                .all(|a| allocations.iter().all(|b| a.key != b.key))
        );
    }

    /// THE IDE BOUNDARY IS DATA (#1146). An installation without one says so
    /// (`off`), because an unset variable means a backend from before the
    /// policy, and the IDE keeps its old Glasshouse lists for that case.
    #[test]
    fn the_boundary_policy_reaches_the_session_as_compact_json_or_off() {
        let none = || Ok(None);
        assert_eq!(boundary_env("", false, none()), "STUDIO_IDE_BOUNDARY=off");
        assert_eq!(
            boundary_env("  \n", false, none()),
            "STUDIO_IDE_BOUNDARY=off"
        );
        let line = boundary_env(
            "{ \"shellAllow\": [\"go test*\"],\n \"terminal\": false }",
            false,
            none(),
        );
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(
            policy_of(&line),
            serde_json::json!({
                "enabled": true, "locked": false, "protectedPaths": [],
                "shellAllow": ["go test*"], "terminal": false, "textFiles": [],
            })
        );
    }

    fn policy_of(line: &str) -> serde_json::Value {
        serde_json::from_str(line.strip_prefix("STUDIO_IDE_BOUNDARY=").unwrap()).unwrap()
    }

    /// FAILS CLOSED (#1146): where a policy is owed or configured and cannot
    /// be read, the session gets the strictest one, never none.
    #[test]
    fn an_unreadable_or_missing_owed_policy_is_the_strictest() {
        for line in [
            boundary_env("[1]", false, Ok(None)),
            boundary_env("", true, Ok(None)),
            boundary_env(r#"{"shellAllow":["npm test*"]}"#, false, Err("down".into())),
            boundary_env("", true, Err("down".into())),
        ] {
            let policy = policy_of(&line);
            assert_eq!(policy["locked"], true, "{line}");
            assert_eq!(policy["shellAllow"], serde_json::json!([]), "{line}");
            assert_eq!(policy["terminal"], false, "{line}");
        }
        // No boundary configured nor owed: an unreadable narrowing changes nothing.
        assert_eq!(
            boundary_env("", false, Err("down".into())),
            "STUDIO_IDE_BOUNDARY=off"
        );
    }

    /// The organization narrows the installation's policy, never widens it.
    #[test]
    fn the_organization_narrows_the_installation_s_policy() {
        let line = boundary_env(
            r#"{"shellAllow":["npm run *","cargo test*"],"terminal":true,"textFiles":["md","txt"]}"#,
            true,
            Ok(Some(serde_json::json!({
                "shellAllow": ["npm run test*", "go test*"],
                "terminal": false,
                "textFiles": ["md", "rs"],
            }))),
        );
        let policy = policy_of(&line);
        assert_eq!(policy["shellAllow"], serde_json::json!(["npm run test*"]));
        assert_eq!(policy["terminal"], false);
        assert_eq!(policy["textFiles"], serde_json::json!(["md"]));
    }

    /// The property the whole change rests on: two processes — a restart, or a
    /// second replica — reach the same id for the same workspace without ever
    /// talking to each other.
    #[test]
    fn the_same_workspace_always_gets_the_same_session_id() {
        let ws = Uuid::parse_str("6f9619ff-8b86-d011-b42d-00cf4fc964ff").unwrap();
        assert_eq!(session_id_for(ws), session_id_for(ws));
        // Pinned, not just self-consistent: a change here renames every live
        // session, so it has to be a deliberate edit rather than a refactor.
        assert_eq!(
            session_id_for(ws).to_string(),
            "a7dc39c6-a484-5da8-b975-d085ad65f208"
        );
    }

    #[test]
    fn different_workspaces_get_different_session_ids() {
        assert_ne!(
            session_id_for(Uuid::from_u128(1)),
            session_id_for(Uuid::from_u128(2))
        );
    }

    #[test]
    fn prefers_the_display_name() {
        assert_eq!(
            git_author_name(Some("Ada Lovelace"), Some("Augusta"), Some("King"), "ada"),
            "Ada Lovelace"
        );
    }

    #[test]
    fn falls_back_to_the_name_parts() {
        assert_eq!(
            git_author_name(None, Some("Ada"), Some("Lovelace"), "ada"),
            "Ada Lovelace"
        );
        assert_eq!(git_author_name(None, Some("Ada"), None, "ada"), "Ada");
        assert_eq!(
            git_author_name(None, None, Some("Lovelace"), "ada"),
            "Lovelace"
        );
    }

    #[test]
    fn falls_back_to_the_username_last() {
        assert_eq!(git_author_name(None, None, None, "ada"), "ada");
    }

    /// An IdP that stores an empty string is the common case this has to
    /// survive: it is not `None`, and used as-is it authors the commit to an
    /// empty name.
    #[test]
    fn treats_blank_fields_as_absent() {
        assert_eq!(
            git_author_name(Some("  "), Some(""), Some(" "), "ada"),
            "ada"
        );
        assert_eq!(git_author_name(Some(" Ada "), None, None, "ada"), "Ada");
        assert!(git_author_name(None, None, None, "   ").is_empty());
    }

    // ── The runtime is the registry ───────────────────────────────────────
    //
    // A fake runtime stands in for the Docker daemon / Kubernetes API. What
    // these tests are about is that the service asks it rather than
    // remembering — which is what lets two replicas agree.

    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use anyhow::anyhow;
    use async_trait::async_trait;

    use super::super::access::WorkspaceAccess;
    use super::super::driver::{
        AdoptedSession, LaunchSpec, LaunchedSession, SessionAddress, SessionDriver,
    };
    use super::{Arc, SecurityContext, SessionService, SessionState, StudioSessionConfig};
    use crate::ide_runtime::testing;

    #[derive(Default)]
    struct FakeRuntime {
        listed: Mutex<Vec<AdoptedSession>>,
        listings: AtomicUsize,
        fails: Mutex<bool>,
        reachable: Mutex<bool>,
    }

    impl FakeRuntime {
        fn with(sessions: Vec<AdoptedSession>) -> Arc<Self> {
            Arc::new(Self {
                listed: Mutex::new(sessions),
                reachable: Mutex::new(true),
                ..Self::default()
            })
        }
        fn set(&self, sessions: Vec<AdoptedSession>) {
            *self.listed.lock().unwrap() = sessions;
        }
        fn start_failing(&self) {
            *self.fails.lock().unwrap() = true;
        }
        fn listings(&self) -> usize {
            self.listings.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl SessionDriver for FakeRuntime {
        async fn image_present(&self) -> bool {
            true
        }
        async fn refresh_image(&self) -> anyhow::Result<()> {
            Ok(())
        }
        async fn launch(&self, _spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
            unimplemented!("these tests never launch")
        }
        async fn is_running(&self, handle: &str) -> bool {
            self.listed
                .lock()
                .unwrap()
                .iter()
                .any(|s| s.handle == handle && s.running)
        }
        async fn is_reachable(&self, _address: &SessionAddress) -> bool {
            *self.reachable.lock().unwrap()
        }
        async fn destroy(&self, handle: &str) -> anyhow::Result<()> {
            self.listed.lock().unwrap().retain(|s| s.handle != handle);
            Ok(())
        }
        async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
            self.listings.fetch_add(1, Ordering::SeqCst);
            if *self.fails.lock().unwrap() {
                return Err(anyhow!("the runtime is unreachable"));
            }
            Ok(self.listed.lock().unwrap().clone())
        }
    }

    const TENANT: Uuid = Uuid::from_u128(0x11);

    /// Reachability, faked at the seam `access.rs` exists to provide. The real
    /// answer is account-management resolving the workspace tenant under the
    /// caller's own context; what these tests are about is what this gear does
    /// with a yes and with a no.
    struct Reachable(bool);

    #[async_trait]
    impl WorkspaceAccess for Reachable {
        async fn may_reach(&self, _ctx: &SecurityContext, _workspace_id: Uuid) -> bool {
            self.0
        }
    }

    /// A caller in a given home tenant. The home tenant is exactly what these
    /// lookups used to key on and now must not: two of these differing is the
    /// state that used to destroy a live session.
    fn caller(tenant: Uuid) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xC0))
            .subject_type("user")
            .subject_tenant_id(tenant)
            .build()
            .expect("security context")
    }

    fn ctx() -> SecurityContext {
        caller(TENANT)
    }

    /// The launch every listed test session is: fixed, so two listings agree.
    const LISTED_LAUNCH: Uuid = Uuid::from_u128(0x1A);

    fn running_session(workspace: Uuid, port: u16) -> AdoptedSession {
        AdoptedSession {
            workspace_id: workspace,
            tenant_id: TENANT,
            handle: format!("pod-{workspace}"),
            address: SessionAddress::Loopback { port },
            running: true,
            created_at_epoch_secs: 1_700_000_000,
            launch_id: Some(LISTED_LAUNCH),
            session_token: "gate".into(),
            control_token: "s2s".into(),
            ide: None,
            owner: None,
            limit_org: None,
            size: None,
            sources: vec!["docs (git)".into()],
        }
    }

    /// `registry_ttl_secs: 0` — every read asks the runtime, which is what
    /// most of these tests want to observe.
    fn config() -> StudioSessionConfig {
        StudioSessionConfig {
            registry_ttl_secs: 0,
            ide_control_enabled: true,
            ..StudioSessionConfig::default()
        }
    }

    /// A service every caller reaches, which is the uninteresting half of the
    /// access question and the right default for tests about everything else.
    async fn service(runtime: Arc<FakeRuntime>) -> Arc<SessionService> {
        let service = SessionService::new(config(), runtime);
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        service
    }

    /// The property the whole change is for: two services sharing a runtime
    /// and sharing nothing else answer identically. That is two replicas.
    #[tokio::test]
    async fn two_services_over_one_runtime_agree() {
        let ws = Uuid::from_u128(0xA1);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let (one, two) = (
            service(runtime.clone()).await,
            service(runtime.clone()).await,
        );

        let from_one = one.list(&ctx()).await;
        let from_two = two.list(&ctx()).await;
        assert_eq!(from_one.len(), 1);
        assert_eq!(from_one[0].id, from_two[0].id);
        assert_eq!(from_one[0].handle, from_two[0].handle);

        // Including by id — the one lookup a process-local registry could not
        // answer for a session another replica had launched.
        let id = from_one[0].id;
        assert!(two.get(&ctx(), id).await.is_some());
        assert!(two.proxy_session(id).await.is_some());
    }

    /// A deleted project leaves nothing running: its shared session and every
    /// person's own end, whoever they are for, and another project's stay.
    #[tokio::test]
    async fn ending_a_project_ends_every_session_of_it_and_no_other() {
        let gone = Uuid::from_u128(0xD1);
        let kept = Uuid::from_u128(0xD2);
        let mut own = running_session(gone, 41001);
        own.owner = Some("someone-else".into());
        own.handle = format!("pod-{gone}-own");
        let runtime = FakeRuntime::with(vec![
            running_session(gone, 41000),
            own,
            running_session(kept, 41002),
        ]);
        let service = service(runtime.clone()).await;

        assert_eq!(service.end_all_of(gone).await.unwrap(), 2);
        let left = runtime.listed.lock().unwrap().clone();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].workspace_id, kept);
        // Nothing of it is left to end a second time.
        assert_eq!(service.end_all_of(gone).await.unwrap(), 0);
    }

    /// A launch the readiness run gave up on is ended, not left holding its
    /// runtime (a VM's server and boot volume) until somebody launches again;
    /// a newer launch of the same session and one that came up stay.
    #[tokio::test]
    async fn a_launch_the_readiness_run_gave_up_on_is_ended() {
        let (starting, up) = (Uuid::from_u128(0xE1), Uuid::from_u128(0xE2));
        let runtime = FakeRuntime::with(vec![
            running_session(starting, 41000),
            running_session(up, 41001),
        ]);
        let service = service(runtime.clone()).await;
        let (starting_id, up_id) = (super::session_id_for(starting), super::session_id_for(up));

        // One came up after all: the run's verdict came too late to stop it.
        assert_eq!(
            service.probe(up_id).await.unwrap().state,
            SessionState::Running
        );
        assert!(
            !service
                .abandon_launch(up_id, &format!("pod-{up}"))
                .await
                .unwrap()
        );

        // The other is still starting.
        *runtime.reachable.lock().unwrap() = false;
        assert_eq!(
            service.probe(starting_id).await.unwrap().state,
            SessionState::Starting
        );
        // A newer launch of it answers to another handle: not the one the run
        // watched, so it stays.
        assert!(
            !service
                .abandon_launch(starting_id, "pod-older")
                .await
                .unwrap()
        );
        assert_eq!(runtime.listed.lock().unwrap().len(), 2);

        // The launch the run watched: its runtime is destroyed, the session gone.
        let handle = format!("pod-{starting}");
        assert!(service.abandon_launch(starting_id, &handle).await.unwrap());
        let left = runtime.listed.lock().unwrap().clone();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].workspace_id, up);
        assert!(service.probe(starting_id).await.is_none());
    }

    /// THE REGRESSION THIS GUARD EXISTS FOR: two people, one project.
    ///
    /// These two differ in exactly the way the dev stand's two accounts did — a
    /// member of the workspace's tenant and a platform administrator, whose
    /// home tenant is the platform root. Keyed on the home tenant, neither
    /// found the other's session; `create` answered that miss by destroying the
    /// live container to launch a replacement, and the person typing in it was
    /// thrown out. Keyed on the workspace, there is one session and both reach
    /// it.
    #[tokio::test]
    async fn two_callers_reach_one_workspace_session() {
        let ws = Uuid::from_u128(0xB3);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = service(runtime.clone()).await;

        let member = caller(TENANT);
        let administrator = caller(Uuid::from_u128(1));
        let id = service.list(&member).await[0].id;

        assert!(service.get(&member, id).await.is_some());
        assert!(
            service.get(&administrator, id).await.is_some(),
            "a session is reached through its workspace, not through whose home \
             tenant happened to launch it"
        );
    }

    /// One launched container: its workspace, its environment, its launch id.
    type Launched = (Uuid, Vec<String>, Option<Uuid>);

    /// A runtime that launches: it keeps the environment each container was
    /// started with, and lists the container afterwards the way Docker does.
    #[derive(Default)]
    struct LaunchingRuntime {
        launched: Mutex<Vec<Launched>>,
        /// Handles listed but no longer alive: a dead gate, a `Failed` Pod.
        dead: Mutex<Vec<String>>,
        destroyed: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl SessionDriver for LaunchingRuntime {
        async fn image_present(&self) -> bool {
            true
        }
        async fn refresh_image(&self) -> anyhow::Result<()> {
            Ok(())
        }
        async fn launch(&self, spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
            // A real launch waits on the runtime: give a racing create its turn.
            tokio::task::yield_now().await;
            let workspace = spec.labels[super::WS_LABEL].parse()?;
            let launch = spec
                .labels
                .get(super::LAUNCH_LABEL)
                .and_then(|v| v.parse().ok());
            self.launched
                .lock()
                .unwrap()
                .push((workspace, spec.env.clone(), launch));
            Ok(LaunchedSession {
                handle: spec.name.clone(),
                address: SessionAddress::Loopback { port: spec.port },
            })
        }
        async fn is_running(&self, handle: &str) -> bool {
            !self.dead.lock().unwrap().iter().any(|h| h == handle)
                && self
                    .launched
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(ws, _, _)| handle == format!("cf-studio-session-{ws}"))
        }
        async fn is_reachable(&self, _address: &SessionAddress) -> bool {
            true
        }
        async fn destroy(&self, handle: &str) -> anyhow::Result<()> {
            self.destroyed.lock().unwrap().push(handle.to_string());
            self.dead.lock().unwrap().retain(|h| h != handle);
            self.launched
                .lock()
                .unwrap()
                .retain(|(ws, _, _)| handle != format!("cf-studio-session-{ws}"));
            Ok(())
        }
        async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
            Ok(self
                .launched
                .lock()
                .unwrap()
                .iter()
                .map(|(ws, _, launch)| AdoptedSession {
                    handle: format!("cf-studio-session-{ws}"),
                    launch_id: *launch,
                    ..running_session(*ws, 41000)
                })
                .collect())
        }
    }

    fn person(subject: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(subject))
            .subject_type("user")
            .subject_tenant_id(TENANT)
            .build()
            .expect("security context")
    }

    /// A credstore that holds a private key of the launcher's for every
    /// reference: exactly what used to end up in a shared container.
    struct LaunchersKeys;

    #[async_trait]
    impl credstore_sdk::CredStoreClientV1 for LaunchersKeys {
        async fn get(
            &self,
            _ctx: &SecurityContext,
            key: &credstore_sdk::SecretRef,
        ) -> Result<Option<credstore_sdk::GetSecretResponse>, credstore_sdk::CredStoreError>
        {
            Ok(Some(credstore_sdk::GetSecretResponse {
                value: credstore_sdk::SecretValue::new(
                    format!("private-{}", key.as_ref()).into_bytes(),
                ),
                id: Uuid::nil(),
                owner_tenant_id: credstore_sdk::TenantId(TENANT),
                sharing: credstore_sdk::SharingMode::Private,
                is_inherited: false,
                version: 1,
                secret_type: String::new(),
                expires_at: None,
            }))
        }
    }

    /// NOTHING PERSONAL IN A SHARED CONTAINER (ADR-0030). The launcher keeps
    /// private provider keys; none of them may reach a container other
    /// people type into. What the container gets instead is only where
    /// Studio's provider proxy is, and the switch that makes the agents send
    /// each window's own token there.
    #[tokio::test]
    async fn a_session_carries_no_key_of_its_launcher() {
        let root = std::env::temp_dir().join(format!("studio-session-keys-{}", Uuid::new_v4()));
        let runtime = Arc::new(LaunchingRuntime::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                gateway_url: "http://gateway.test/cf/".into(),
                ..config()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        service.set_credstore(Arc::new(LaunchersKeys)).await;
        service.set_session_env(Arc::new(ProxyRoute)).await;

        service
            .create(&person(0x7A5), Uuid::from_u128(0xD2), None, None, vec![])
            .await
            .expect("Vasil opens the workspace");
        let env = runtime.launched.lock().unwrap()[0].1.clone();
        let _ = std::fs::remove_dir_all(&root);

        let leaked: Vec<&String> = env.iter().filter(|v| v.contains("private-")).collect();
        assert!(
            leaked.is_empty(),
            "the launcher's keys reached the container: {leaked:?}"
        );
        for personal in [
            "ANTHROPIC_API_KEY=",
            "OPENAI_API_KEY=",
            "STUDIO_GIT_AUTHOR_NAME=",
            "STUDIO_GIT_AUTHOR_EMAIL=",
        ] {
            assert!(
                !env.iter().any(|v| v.starts_with(personal)),
                "{personal} is set in a shared container"
            );
        }
        // Where the model proxy is, as its kit names it: under the gateway
        // the container reaches, on the session's workspace.
        let wanted = "MODEL_ROUTE=http://gateway.test/cf|00000000-0000-0000-0000-0000000000d2";
        assert!(env.iter().any(|v| v == wanted), "missing {wanted}");
    }

    /// The model route as the kit that proxies model calls would name it.
    struct ProxyRoute;

    impl super::super::sdk::SessionEnv for ProxyRoute {
        fn session_env(&self, gateway: &str, workspace_id: Uuid) -> Vec<String> {
            vec![format!("MODEL_ROUTE={gateway}|{workspace_id}")]
        }
    }

    /// The names as the model-proxy kit would answer them for a gateway key.
    struct GatewayNames;

    #[async_trait]
    impl super::super::sdk::SessionModelNames for GatewayNames {
        async fn model_env(&self, _ctx: &SecurityContext, workspace_id: Uuid) -> Vec<String> {
            assert_eq!(workspace_id, Uuid::from_u128(0xD2), "the session's");
            vec![
                "ANTHROPIC_MODEL=tf-sonnet".into(),
                "ANTHROPIC_SMALL_FAST_MODEL=tf-haiku".into(),
                "ANTHROPIC_DEFAULT_HAIKU_MODEL=tf-haiku".into(),
            ]
        }
    }

    /// A GATEWAY'S NAMES. When the session's model calls go out on a
    /// gateway with an allow-list, the agents ask for the gateway's names,
    /// not their own defaults; a provider reached directly sets nothing.
    #[tokio::test]
    async fn a_session_asks_a_gateway_for_its_allowed_models() {
        let root = std::env::temp_dir().join(format!("studio-session-models-{}", Uuid::new_v4()));
        let runtime = Arc::new(LaunchingRuntime::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                gateway_url: "http://gateway.test/cf/".into(),
                ..config()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        service.set_model_names(Arc::new(GatewayNames)).await;

        service
            .create(&person(0x7A5), Uuid::from_u128(0xD2), None, None, vec![])
            .await
            .expect("the session opens");
        let env = runtime.launched.lock().unwrap()[0].1.clone();
        let _ = std::fs::remove_dir_all(&root);

        for wanted in [
            "ANTHROPIC_MODEL=tf-sonnet",
            "ANTHROPIC_SMALL_FAST_MODEL=tf-haiku",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL=tf-haiku",
        ] {
            assert!(env.iter().any(|v| v == wanted), "missing {wanted}");
        }
        assert!(
            !env.iter().any(|v| v.starts_with("STUDIO_CODEX_MODEL=")),
            "OpenAI is reached directly: Codex keeps its own model"
        );
        assert!(
            !env.iter().any(|v| v.ends_with("=k")),
            "no key reaches the container"
        );
    }

    /// A session whose runtime died is removed before its replacement is
    /// launched. Its Pod keeps the name the replacement needs, so without the
    /// removal the launch fails on `AlreadyExists` and the IDE never opens.
    #[tokio::test]
    async fn a_dead_session_is_removed_before_it_is_replaced() {
        let root = std::env::temp_dir().join(format!("studio-session-dead-{}", Uuid::new_v4()));
        let runtime = Arc::new(LaunchingRuntime::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                ..config()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        let workspace = Uuid::from_u128(0xDEAD);
        let handle = format!("cf-studio-session-{workspace}");

        service
            .create(&person(0x7A5), workspace, None, None, vec![])
            .await
            .expect("first open");
        runtime.dead.lock().unwrap().push(handle.clone());
        service
            .create(&person(0x7A5), workspace, None, None, vec![])
            .await
            .expect("the IDE opens again");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(*runtime.destroyed.lock().unwrap(), vec![handle]);
        assert_eq!(
            runtime.launched.lock().unwrap().len(),
            1,
            "one live runtime, the new one"
        );
    }

    /// WHO A SHARED SESSION IS. One session per workspace is deliberate (the
    /// test above), and a session is launched once — its environment is built
    /// from whoever launched it: `STUDIO_ACTOR_ID`, the git author, and the
    /// agent keys read from credstore under that person's identity, their
    /// private secrets first. So the second member to open the workspace types
    /// into a container that commits, pushes and calls agents as the first.
    ///
    /// This is "signed in as Vasil, and it was not Vasil" without any login
    /// going wrong: both tokens were right, and the IDE still was not.
    ///
    /// What holds now (ADR-0030): the container names no person. Its actor is
    /// Studio's service identity, the keys and the author are gone (the test
    /// above), and each window carries its own person.
    #[tokio::test]
    async fn the_second_member_of_a_workspace_does_not_work_as_the_first() {
        let root = std::env::temp_dir().join(format!("studio-session-actor-{}", Uuid::new_v4()));
        let runtime = Arc::new(LaunchingRuntime::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                ..config()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;

        let vasil = Uuid::from_u128(0x7A5);
        let colleague = Uuid::from_u128(0xC011);
        let ws = Uuid::from_u128(0xD1);

        let (_, existed) = service
            .create(&person(0x7A5), ws, None, None, vec![])
            .await
            .expect("Vasil opens the workspace");
        assert!(!existed);
        let (_, reused) = service
            .create(&person(0xC011), ws, None, None, vec![])
            .await
            .expect("a colleague opens the same workspace");

        let launched = runtime.launched.lock().unwrap().clone();
        let actor = |env: &[String]| {
            env.iter()
                .find_map(|v| v.strip_prefix("STUDIO_ACTOR_ID=").map(str::to_owned))
                .unwrap_or_default()
        };
        let actor_of_the_colleagues_ide = actor(&launched.last().expect("a launch").1);
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            reused,
            "one session per workspace: the colleague joins Vasil's"
        );
        assert_ne!(
            actor_of_the_colleagues_ide,
            vasil.to_string(),
            "the colleague ({colleague}) was handed the session Vasil ({vasil}) launched, \
             and it runs as Vasil: commits, pushes and agent calls from their keyboard \
             are Vasil's"
        );
        assert_eq!(
            actor_of_the_colleagues_ide,
            crate::user_profile::STUDIO_SERVICE_SUBJECT,
            "a shared container acts as Studio's service identity, not as a person"
        );
    }

    /// WHO MAY FRAME THE IDE (#324). The list reaches the container as it is
    /// configured, and an unset one sets nothing, so the IDE falls back to its
    /// own origin rather than to an empty list.
    #[tokio::test]
    async fn the_portal_origins_reach_the_container_only_when_configured() {
        async fn launch(allowed_origins: &str) -> Vec<String> {
            let root =
                std::env::temp_dir().join(format!("studio-session-origins-{}", Uuid::new_v4()));
            let runtime = Arc::new(LaunchingRuntime::default());
            let service = SessionService::new(
                StudioSessionConfig {
                    workspaces_root: root.to_string_lossy().into_owned(),
                    allowed_origins: allowed_origins.to_owned(),
                    ..config()
                },
                runtime.clone(),
            );
            service
                .set_workspace_access(Arc::new(Reachable(true)))
                .await;
            service
                .create(&person(0x7A5), Uuid::from_u128(0xD3), None, None, vec![])
                .await
                .expect("the workspace opens");
            let env = runtime.launched.lock().unwrap()[0].1.clone();
            let _ = std::fs::remove_dir_all(&root);
            env
        }

        let listed = launch(" http://localhost:5173,http://localhost:8080 ").await;
        let wanted = "STUDIO_ALLOWED_ORIGINS=http://localhost:5173,http://localhost:8080";
        assert!(listed.iter().any(|v| v == wanted), "{listed:?}");

        let unset = launch("").await;
        assert!(
            !unset
                .iter()
                .any(|v| v.starts_with("STUDIO_ALLOWED_ORIGINS="))
        );
        // No boundary configured: the session is told there is none (#1146).
        assert!(
            unset.iter().any(|v| v == "STUDIO_IDE_BOUNDARY=off"),
            "{unset:?}"
        );
    }

    /// The other half: reachability is a question, not a formality.
    #[tokio::test]
    async fn a_workspace_the_caller_does_not_reach_has_no_session() {
        let ws = Uuid::from_u128(0xAA);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = SessionService::new(config(), runtime);
        service
            .set_workspace_access(Arc::new(Reachable(false)))
            .await;

        assert!(service.list(&ctx()).await.is_empty());
        assert!(service.get(&ctx(), session_id_for(ws)).await.is_none());
        assert!(!service.stop(&ctx(), session_id_for(ws)).await.unwrap());
    }

    /// And an assembly that wired no client at all refuses, rather than
    /// treating a question nobody can answer as a yes.
    #[tokio::test]
    async fn an_unwired_access_client_reaches_nothing() {
        let ws = Uuid::from_u128(0xAB);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = SessionService::new(config(), runtime);

        assert!(service.list(&ctx()).await.is_empty());
        assert!(service.get(&ctx(), session_id_for(ws)).await.is_none());
    }

    #[tokio::test]
    async fn a_session_the_runtime_dropped_is_gone() {
        let ws = Uuid::from_u128(0xA2);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = service(runtime.clone()).await;
        let id = service.list(&ctx()).await[0].id;

        runtime.set(Vec::new());
        assert!(service.list(&ctx()).await.is_empty());
        assert!(service.get(&ctx(), id).await.is_none());
    }

    /// A container that stopped on its own reads as stopped, without anyone
    /// having told this process about it.
    #[tokio::test]
    async fn a_stopped_runtime_reads_as_stopped() {
        let ws = Uuid::from_u128(0xA3);
        let mut stopped = running_session(ws, 41000);
        stopped.running = false;
        let service = service(FakeRuntime::with(vec![stopped])).await;
        assert_eq!(service.list(&ctx()).await[0].state, SessionState::Stopped);
    }

    /// A session the runtime listed without a creation time is NOT an expired
    /// session. Epoch 0 is before every cutoff, so the reaper used to read "I
    /// do not know how old this is" as "it is ancient, destroy it" — and the
    /// Pod most likely to be listed without a timestamp is the one that was
    /// just created, which is the one somebody is waiting on.
    #[tokio::test]
    async fn a_session_of_unknown_age_is_not_reaped() {
        let ws = Uuid::from_u128(0xB1);
        let mut ageless = running_session(ws, 41000);
        ageless.created_at_epoch_secs = 0;
        let runtime = FakeRuntime::with(vec![ageless]);
        let service = service(runtime.clone()).await;

        let outcome = service.reap_expired().await.expect("the pass runs");

        assert_eq!(outcome.expired, 0, "an unknown age is not an expiry");
        assert_eq!(outcome.stopped, 0);
        assert!(
            runtime
                .is_running("pod-00000000-0000-0000-0000-0000000000b1")
                .await
        );
    }

    /// And the guard does not save a session that really is too old.
    #[tokio::test]
    async fn a_session_past_its_maximum_age_is_still_reaped() {
        let ws = Uuid::from_u128(0xB2);
        let mut old = running_session(ws, 41000);
        old.created_at_epoch_secs = 1; // 1970, but stated rather than missing
        let runtime = FakeRuntime::with(vec![old]);
        let service = service(runtime.clone()).await;

        let outcome = service.reap_expired().await.expect("the pass runs");

        assert_eq!(outcome.expired, 1);
        assert_eq!(outcome.stopped, 1);
    }

    // ── Idle sessions ─────────────────────────────────────────────────────
    //
    // The portal starts a project's session before anyone opens the IDE, so
    // most sessions are never opened. These are about stopping those, and
    // nothing else.

    /// What the session says about its browsers, fixed; counts the asks.
    struct Idle {
        answer: Option<u64>,
        asked: AtomicUsize,
    }

    impl Idle {
        fn says(answer: Option<u64>) -> Arc<Self> {
            Arc::new(Self {
                answer,
                asked: AtomicUsize::new(0),
            })
        }
    }

    #[async_trait]
    impl super::SessionActivity for Idle {
        async fn idle_secs(
            &self,
            _base_url: &str,
            _control: &crate::ide_runtime::IdeControl,
            _token: &str,
        ) -> Option<u64> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            self.answer
        }
    }

    /// A session an hour old: past the idle threshold, inside the maximum age.
    fn an_hour_old(workspace: Uuid) -> AdoptedSession {
        AdoptedSession {
            created_at_epoch_secs: super::now_secs() - 3600,
            ..running_session(workspace, 41000)
        }
    }

    async fn reap_with(session: AdoptedSession, idle: Arc<Idle>) -> super::ReapOutcome {
        let runtime = FakeRuntime::with(vec![session]);
        let service = SessionService::with_activity(config(), runtime, idle);
        service.reap_expired().await.expect("the pass runs")
    }

    #[tokio::test]
    async fn a_session_no_browser_has_had_open_is_stopped() {
        let outcome = reap_with(an_hour_old(Uuid::from_u128(0xD1)), Idle::says(Some(3600))).await;
        assert_eq!((outcome.idle, outcome.expired, outcome.stopped), (1, 0, 1));
    }

    #[tokio::test]
    async fn a_session_a_browser_has_open_is_kept() {
        let outcome = reap_with(an_hour_old(Uuid::from_u128(0xD2)), Idle::says(Some(0))).await;
        assert_eq!((outcome.idle, outcome.stopped), (0, 0));
    }

    /// An image from before the session reported this, or one that does not
    /// answer: not knowing is never a reason to stop it.
    #[tokio::test]
    async fn a_session_that_cannot_say_is_kept() {
        let outcome = reap_with(an_hour_old(Uuid::from_u128(0xD3)), Idle::says(None)).await;
        assert_eq!((outcome.idle, outcome.stopped), (0, 0));
    }

    /// One younger than the threshold cannot have been idle that long, and a
    /// Pod still starting is exactly that — so it is not even asked.
    #[tokio::test]
    async fn a_session_younger_than_the_threshold_is_not_asked() {
        let young = AdoptedSession {
            created_at_epoch_secs: super::now_secs() - 60,
            ..running_session(Uuid::from_u128(0xD4), 41000)
        };
        let idle = Idle::says(Some(u64::MAX));
        let outcome = reap_with(young, idle.clone()).await;
        assert_eq!(outcome.stopped, 0);
        assert_eq!(idle.asked.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn idle_reaping_off_asks_nothing() {
        let runtime = FakeRuntime::with(vec![an_hour_old(Uuid::from_u128(0xD5))]);
        let idle = Idle::says(Some(u64::MAX));
        let cfg = StudioSessionConfig {
            idle_session_secs: 0,
            ..config()
        };
        let service = SessionService::with_activity(cfg, runtime, idle.clone());
        let outcome = service.reap_expired().await.expect("the pass runs");
        assert_eq!(outcome.stopped, 0);
        assert_eq!(idle.asked.load(Ordering::SeqCst), 0);
    }

    // ── The proxy's witness ───────────────────────────────────────────────
    //
    // A Kubernetes session is reached only through the IDE proxy, which
    // records its browsers (`presence.rs`). That record decides first.

    /// A Kubernetes session an hour old, reached through the proxy.
    fn proxied_an_hour_old(workspace: Uuid) -> AdoptedSession {
        AdoptedSession {
            address: SessionAddress::Service {
                host: "studio-session.test.svc".into(),
                port: 3003,
            },
            ..an_hour_old(workspace)
        }
    }

    /// A service whose proxy has been watching for a day: long enough to
    /// say a session nothing passed for is idle.
    fn watched_for_a_day(
        session: AdoptedSession,
        idle: Arc<Idle>,
        cfg: StudioSessionConfig,
    ) -> (Arc<SessionService>, Arc<FakeRuntime>) {
        let runtime = FakeRuntime::with(vec![session]);
        let service = SessionService::with_activity(cfg, runtime.clone(), idle);
        service.presence().backdate(super::now_secs() - 86_400);
        (service, runtime)
    }

    /// No browser traffic for the whole window stops it, with no bridge to ask.
    #[tokio::test]
    async fn a_proxied_session_nothing_passed_for_is_stopped_without_the_bridge() {
        let idle = Idle::says(None);
        let cfg = StudioSessionConfig {
            ide_control_enabled: false,
            ..config()
        };
        let (service, _) = watched_for_a_day(
            proxied_an_hour_old(Uuid::from_u128(0xE1)),
            idle.clone(),
            cfg,
        );
        let outcome = service.reap_expired().await.expect("the pass runs");
        assert_eq!((outcome.idle, outcome.stopped), (1, 1));
        assert_eq!(idle.asked.load(Ordering::SeqCst), 0);
    }

    /// A request through the proxy within the window keeps it, whatever the
    /// IDE says, and the IDE is not asked.
    #[tokio::test]
    async fn a_proxied_session_with_recent_traffic_is_kept() {
        let ws = Uuid::from_u128(0xE2);
        let idle = Idle::says(Some(3600));
        let (service, _) = watched_for_a_day(proxied_an_hour_old(ws), idle.clone(), config());
        service
            .presence()
            .touch(session_id_for(ws), super::now_secs() - 60);
        let outcome = service.reap_expired().await.expect("the pass runs");
        assert_eq!((outcome.idle, outcome.stopped), (0, 0));
        assert_eq!(idle.asked.load(Ordering::SeqCst), 0);
    }

    /// An open websocket keeps it however long it has been quiet.
    #[tokio::test]
    async fn a_proxied_session_with_a_browser_attached_is_kept() {
        let ws = Uuid::from_u128(0xE3);
        let (service, _) =
            watched_for_a_day(proxied_an_hour_old(ws), Idle::says(Some(3600)), config());
        let _socket = service
            .presence()
            .attach(session_id_for(ws), super::now_secs() - 7_200);
        let outcome = service.reap_expired().await.expect("the pass runs");
        assert_eq!((outcome.idle, outcome.stopped), (0, 0));
    }

    /// Right after this process started, the proxy cannot tell: the IDE's
    /// own report decides, as before.
    #[tokio::test]
    async fn a_proxy_too_young_to_tell_leaves_it_to_the_ide() {
        for (answer, stopped) in [(Some(3600), 1), (None, 0)] {
            let runtime = FakeRuntime::with(vec![proxied_an_hour_old(Uuid::from_u128(0xE4))]);
            let service = SessionService::with_activity(config(), runtime, Idle::says(answer));
            let outcome = service.reap_expired().await.expect("the pass runs");
            assert_eq!(outcome.stopped, stopped, "{answer:?}");
        }
    }

    /// `max_session_secs` is a hard cap: a browser on it does not save it.
    #[tokio::test]
    async fn the_maximum_age_stops_a_session_with_a_browser_attached() {
        let ws = Uuid::from_u128(0xE5);
        let old = AdoptedSession {
            created_at_epoch_secs: super::now_secs() - 13 * 3600,
            ..proxied_an_hour_old(ws)
        };
        let (service, runtime) = watched_for_a_day(old, Idle::says(Some(0)), config());
        let _socket = service
            .presence()
            .attach(session_id_for(ws), super::now_secs());
        let outcome = service.reap_expired().await.expect("the pass runs");
        assert_eq!((outcome.expired, outcome.stopped), (1, 1));
        assert!(!runtime.is_running(&format!("pod-{ws}")).await);
    }

    /// A working day fits under the default cap; the old four hours did not.
    #[tokio::test]
    async fn a_proxied_session_in_use_for_a_working_day_is_kept() {
        let ws = Uuid::from_u128(0xE6);
        let day = AdoptedSession {
            created_at_epoch_secs: super::now_secs() - 9 * 3600,
            ..proxied_an_hour_old(ws)
        };
        let (service, _) = watched_for_a_day(day, Idle::says(Some(0)), config());
        let _socket = service
            .presence()
            .attach(session_id_for(ws), super::now_secs());
        let outcome = service.reap_expired().await.expect("the pass runs");
        assert_eq!((outcome.expired, outcome.idle, outcome.stopped), (0, 0, 0));
    }

    /// Whether the IDE answers is the one thing the runtime cannot report, so
    /// it is probed once and must then survive every later listing.
    #[tokio::test]
    async fn running_survives_the_next_listing() {
        let ws = Uuid::from_u128(0xA4);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = service(runtime.clone()).await;
        let id = service.list(&ctx()).await[0].id;

        assert_eq!(
            service.list(&ctx()).await[0].state,
            SessionState::Starting,
            "a listed session starts out only started"
        );
        assert_eq!(
            service.get(&ctx(), id).await.unwrap().state,
            SessionState::Running,
            "the reachability probe promotes it"
        );
        assert_eq!(
            service.list(&ctx()).await[0].state,
            SessionState::Running,
            "and a fresh listing does not undo that"
        );
    }

    #[tokio::test]
    async fn a_listing_is_reused_until_its_ttl_runs_out() {
        let ws = Uuid::from_u128(0xA5);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = SessionService::new(
            StudioSessionConfig {
                registry_ttl_secs: 300,
                ..StudioSessionConfig::default()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;

        for _ in 0..5 {
            assert_eq!(service.list(&ctx()).await.len(), 1);
        }
        assert_eq!(
            runtime.listings(),
            1,
            "five reads inside the TTL are one call to the runtime"
        );
    }

    /// A momentary API failure must not empty the portal.
    #[tokio::test]
    async fn a_runtime_that_cannot_be_listed_leaves_the_last_answer_standing() {
        let ws = Uuid::from_u128(0xA6);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = service(runtime.clone()).await;
        assert_eq!(service.list(&ctx()).await.len(), 1);

        runtime.start_failing();
        assert_eq!(service.list(&ctx()).await.len(), 1);
    }

    /// Stopping must take effect at once, not when the listing next expires.
    #[tokio::test]
    async fn stopping_takes_effect_before_the_next_listing() {
        let ws = Uuid::from_u128(0xA7);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        let service = SessionService::new(
            StudioSessionConfig {
                registry_ttl_secs: 300,
                ..StudioSessionConfig::default()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        let id = service.list(&ctx()).await[0].id;

        assert!(service.stop(&ctx(), id).await.unwrap());
        assert!(service.list(&ctx()).await.is_empty());
    }

    /// The bridge's authentication primitive, resolved on a service that never
    /// minted the token — the studio-theia ingress can land on any replica.
    #[tokio::test]
    async fn a_control_token_resolves_on_a_service_that_never_minted_it() {
        let ws = Uuid::from_u128(0xA9);
        let elsewhere = service(FakeRuntime::with(vec![running_session(ws, 41000)])).await;

        let identity = elsewhere.resolve_control_token("s2s").await.unwrap();
        assert_eq!(identity.workspace_id, ws);
        assert_eq!(identity.tenant_id, TENANT);
        assert!(elsewhere.resolve_control_token("forged").await.is_none());
    }

    /// EACH LAUNCH ITS OWN PROBE (#322). Keyed by the session id alone, a
    /// relaunch was handed the first launch's run, ended long ago. And the key
    /// has to survive the next listing, which replaces everything but the labels.
    #[tokio::test]
    async fn a_relaunch_gets_its_own_readiness_key() {
        let root = std::env::temp_dir().join(format!("studio-session-relaunch-{}", Uuid::new_v4()));
        let runtime = Arc::new(LaunchingRuntime::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                ..config()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        let ws = Uuid::from_u128(0xD4);

        let (first, existed) = service
            .create(&ctx(), ws, None, None, vec![])
            .await
            .expect("the first launch");
        assert!(!existed);
        let listed = service.list(&ctx()).await;
        assert_eq!(
            listed[0].readiness_key(),
            first.readiness_key(),
            "the listing reads the launch back from the runtime"
        );

        assert!(service.stop(&ctx(), first.id).await.unwrap());
        let (second, existed) = service
            .create(&ctx(), ws, None, None, vec![])
            .await
            .expect("the relaunch");
        let _ = std::fs::remove_dir_all(&root);

        assert!(!existed, "a stopped session is launched again, not reused");
        assert_eq!(first.id, second.id, "one session per workspace, by name");
        assert_ne!(first.readiness_key(), second.readiness_key());
    }

    /// The portal's background start and the person's Open IDE can arrive
    /// together: one launch, and the second create reuses it rather than
    /// launching over it.
    #[tokio::test]
    async fn two_creates_at_once_launch_one_session() {
        let root = std::env::temp_dir().join(format!("studio-session-race-{}", Uuid::new_v4()));
        let runtime = Arc::new(LaunchingRuntime::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                ..config()
            },
            runtime.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        let ws = Uuid::from_u128(0xD6);

        let (first_caller, second_caller) = (ctx(), ctx());
        let (one, two) = tokio::join!(
            service.create(&first_caller, ws, None, None, vec![]),
            service.create(&second_caller, ws, None, None, vec![]),
        );
        let _ = std::fs::remove_dir_all(&root);
        let (one, existed_one) = one.expect("the first create");
        let (two, existed_two) = two.expect("the second create");

        assert_eq!(runtime.launched.lock().unwrap().len(), 1);
        assert!(runtime.destroyed.lock().unwrap().is_empty());
        assert_eq!(one.id, two.id);
        assert!(existed_one != existed_two, "one launched, the other reused");
        assert_eq!(one.readiness_key(), two.readiness_key());
    }

    /// Repeated launches while one is starting follow the same probe.
    #[tokio::test]
    async fn two_launches_of_one_starting_session_share_a_readiness_key() {
        let ws = Uuid::from_u128(0xD5);
        let runtime = FakeRuntime::with(vec![running_session(ws, 41000)]);
        *runtime.reachable.lock().unwrap() = false;
        let service = service(runtime).await;

        let (one, reused_one) = service
            .create(&ctx(), ws, None, None, vec![])
            .await
            .expect("the first launch");
        let (two, reused_two) = service
            .create(&ctx(), ws, None, None, vec![])
            .await
            .expect("the second launch");

        assert!(reused_one && reused_two);
        assert_eq!(one.state, SessionState::Starting);
        assert_eq!(one.readiness_key(), two.readiness_key());
    }

    /// The launch id is the runtime's, so every listing — this replica's next
    /// one, another replica's, one after a restart — keys the same probe. A
    /// session from a backend without the label falls back to its creation time.
    #[tokio::test]
    async fn a_listed_session_keeps_its_launch_id_across_refreshes() {
        let ws = Uuid::from_u128(0xD7);
        let legacy_ws = Uuid::from_u128(0xD8);
        let mut legacy = running_session(legacy_ws, 41001);
        legacy.launch_id = None;
        let service = service(FakeRuntime::with(vec![running_session(ws, 41000), legacy])).await;
        let id = session_id_for(ws);
        let key_of = |sessions: &[super::Session], id: Uuid| {
            sessions
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.readiness_key())
        };

        let first = service.list(&ctx()).await;
        let second = service.list(&ctx()).await;

        assert_eq!(key_of(&first, id), Some(format!("{id}:{LISTED_LAUNCH}")));
        assert_eq!(key_of(&second, id), key_of(&first, id));
        let legacy_id = session_id_for(legacy_ws);
        assert_eq!(
            key_of(&second, legacy_id),
            Some(format!("{legacy_id}:1700000000"))
        );
    }

    /// A LIVE IDE IS NOT MADE TO WAIT (#322). Listed `starting` after a restart
    /// or on another replica; one probe on reuse answers `running`, so the
    /// handler queues no run.
    #[tokio::test]
    async fn a_reused_starting_session_that_answers_is_running() {
        let ws = Uuid::from_u128(0xD6);
        let service = service(FakeRuntime::with(vec![running_session(ws, 41000)])).await;

        let (session, reused) = service
            .create(&ctx(), ws, None, None, vec![])
            .await
            .expect("the launch reuses the listed session");

        assert!(reused);
        assert_eq!(session.state, SessionState::Running);
    }

    /// Lists nothing until its one launch is refused, then lists the session
    /// that won the name: a launch that lost a race.
    struct LostRace {
        winner: AdoptedSession,
        lost: Mutex<bool>,
    }

    #[async_trait]
    impl SessionDriver for LostRace {
        async fn image_present(&self) -> bool {
            true
        }
        async fn refresh_image(&self) -> anyhow::Result<()> {
            Ok(())
        }
        async fn launch(&self, _spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
            *self.lost.lock().unwrap() = true;
            Err(anyhow!("409: the name is taken"))
        }
        async fn is_running(&self, _handle: &str) -> bool {
            true
        }
        async fn is_reachable(&self, _address: &SessionAddress) -> bool {
            true
        }
        async fn destroy(&self, _handle: &str) -> anyhow::Result<()> {
            Ok(())
        }
        async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
            Ok(if *self.lost.lock().unwrap() {
                vec![self.winner.clone()]
            } else {
                vec![]
            })
        }
    }

    /// The other reuse path gets the same one probe.
    #[tokio::test]
    async fn a_launch_that_lost_a_race_answers_running_when_the_winner_does() {
        let ws = Uuid::from_u128(0xD9);
        let root = std::env::temp_dir().join(format!("studio-session-race-{}", Uuid::new_v4()));
        let runtime = Arc::new(LostRace {
            winner: running_session(ws, 41000),
            lost: Mutex::new(false),
        });
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                ..config()
            },
            runtime,
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;

        let (session, reused) = service
            .create(&ctx(), ws, None, None, vec![])
            .await
            .expect("the loser is handed the winner");
        let _ = std::fs::remove_dir_all(&root);

        assert!(reused);
        assert_eq!(session.state, SessionState::Running);
    }

    // ── The IDE is a runtime behind a port (ADR-0080) ─────────────────────
    //
    // The runtimes are the tests' own (`ide_runtime::testing`): the core
    // sees no IDE kit's here, so these say what the core does with whichever
    // runtime a kit registers.

    // A runtime no kit ships and with no capability: everything a launch of
    // it carries is either the core's or this, so anything Theia-shaped in
    // its spec came from the core.
    inventory::submit! {
        crate::ide_runtime::IdeRuntime {
            id: "fake-ide",
            label: "Fake IDE",
            default_image: "example.test/fake-ide:1",
            container_port: 4444,
            container_name: "fake",
            launch_env: &["FAKE_IDE=1"],
            control: crate::ide_runtime::IdeControl {
                path: "/fake/v9",
                header: "X-Fake-Token",
                token_env: "FAKE_IDE_TOKEN",
            },
            adopt_token_envs: &["FAKE_IDE_TOKEN"],
            capabilities: &[],
            default: false,
        }
    }

    /// One launch as the driver saw it.
    #[derive(Clone)]
    struct SeenSpec {
        image: String,
        env: Vec<String>,
        labels: std::collections::HashMap<String, String>,
        runtime: &'static crate::ide_runtime::IdeRuntime,
        port: u16,
        name: String,
        workspace_dir: String,
        workspace_host_dir: String,
    }

    /// A runtime that keeps every spec it launched and lists each launch back
    /// the way Docker does: with its labels and the env its tokens are in.
    #[derive(Default)]
    struct SpecRecorder {
        seen: Mutex<Vec<SeenSpec>>,
    }

    #[async_trait]
    impl SessionDriver for SpecRecorder {
        async fn image_present(&self) -> bool {
            true
        }
        async fn refresh_image(&self) -> anyhow::Result<()> {
            Ok(())
        }
        async fn launch(&self, spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
            self.seen.lock().unwrap().push(SeenSpec {
                image: spec.image.clone(),
                env: spec.env.clone(),
                labels: spec.labels.clone(),
                runtime: spec.runtime,
                port: spec.port,
                name: spec.name.clone(),
                workspace_dir: spec.workspace_dir.clone(),
                workspace_host_dir: spec.workspace_host_dir.clone(),
            });
            Ok(LaunchedSession {
                handle: spec.name.clone(),
                address: SessionAddress::Loopback { port: spec.port },
            })
        }
        async fn is_running(&self, _handle: &str) -> bool {
            true
        }
        async fn is_reachable(&self, _address: &SessionAddress) -> bool {
            true
        }
        async fn destroy(&self, _handle: &str) -> anyhow::Result<()> {
            Ok(())
        }
        async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
            Ok(self
                .seen
                .lock()
                .unwrap()
                .iter()
                .map(|seen| {
                    let ws = seen.labels[super::WS_LABEL].parse().unwrap();
                    let ide = seen.labels.get(crate::ide_runtime::LABEL).cloned();
                    let owner = seen.labels.get(super::OWNER_LABEL).cloned();
                    let env_value = |name: &str| {
                        let prefix = format!("{name}=");
                        seen.env.iter().find_map(|kv| kv.strip_prefix(&prefix))
                    };
                    AdoptedSession {
                        control_token: super::super::driver::adopted_control_token(
                            ide.as_deref(),
                            env_value,
                        ),
                        ide,
                        owner,
                        handle: seen.name.clone(),
                        ..running_session(ws, seen.port)
                    }
                })
                .collect())
        }
    }

    /// A launch under a deployment that names `ide` (or none), and what the
    /// driver was handed.
    async fn launch_under(ide: Option<&str>) -> (Arc<SessionService>, SeenSpec, Uuid) {
        let root = std::env::temp_dir().join(format!("cf-session-ide-{}", Uuid::new_v4()));
        let driver = Arc::new(SpecRecorder::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                gateway_url: "http://gateway.test/cf/".into(),
                ide: ide.map(str::to_owned),
                ..config()
            },
            driver.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        let ws = Uuid::from_u128(0xE1);
        service
            .create(&ctx(), ws, None, None, vec![])
            .await
            .expect("the session launches");
        let _ = std::fs::remove_dir_all(&root);
        let seen = driver.seen.lock().unwrap()[0].clone();
        (service, seen, ws)
    }

    fn has_env(seen: &SeenSpec, prefix: &str) -> bool {
        seen.env.iter().any(|kv| kv.starts_with(prefix))
    }

    /// A deployment that names no IDE launches the default runtime, as the
    /// runtime describes it: its image, its gate port and container, its own
    /// token env, and nothing another runtime needs.
    #[tokio::test]
    async fn no_ide_named_launches_the_default_runtime() {
        let (service, seen, ws) = launch_under(None).await;
        assert_eq!(seen.runtime.id, testing::DEFAULT);
        assert_eq!(seen.runtime.container_port, 4400);
        assert_eq!(seen.runtime.container_name, "fake-default");
        assert_eq!(seen.image, "example.test/fake-default:1");
        assert!(has_env(&seen, "FAKE_V1_TOKEN="));
        assert!(!has_env(&seen, "STUDIO_IDE_CONTROL_TOKEN="));
        assert!(!has_env(&seen, "FAKE_IDE="));
        assert_eq!(seen.labels[crate::ide_runtime::LABEL], testing::DEFAULT);

        let endpoint = service.control_endpoint(&ctx(), ws).await.expect("bridged");
        assert_eq!(endpoint.runtime.control, testing::FAKE_V1);
        assert!(has_env(&seen, &format!("FAKE_V1_TOKEN={}", endpoint.token)));
    }

    /// A deployment that names a v2 runtime: its image, the v2 token env,
    /// its own env, and the v2 endpoint for every control call. The session
    /// remembers its IDE on the runtime, so a later listing (another
    /// replica, a restart) agrees.
    #[tokio::test]
    async fn a_deployment_that_names_a_v2_ide_launches_it_on_v2() {
        let (service, seen, ws) = launch_under(Some(testing::MINIMAL)).await;
        assert_eq!(seen.runtime.id, testing::MINIMAL);
        assert_eq!(seen.image, "example.test/fake-minimal:1");
        assert!(has_env(&seen, "STUDIO_IDE_CONTROL_TOKEN="));
        assert!(has_env(&seen, "FAKE_IDE=minimal"));
        assert!(!has_env(&seen, "FAKE_V1_TOKEN="));
        assert_eq!(seen.labels[crate::ide_runtime::LABEL], testing::MINIMAL);

        let endpoint = service.control_endpoint(&ctx(), ws).await.expect("bridged");
        assert_eq!(endpoint.runtime.id, testing::MINIMAL);
        assert_eq!(endpoint.runtime.control, crate::ide_runtime::CONTROL_V2);
        assert!(has_env(
            &seen,
            &format!("STUDIO_IDE_CONTROL_TOKEN={}", endpoint.token)
        ));
        let identity = service
            .resolve_control_token(&endpoint.token)
            .await
            .expect("the token is the session's");
        assert_eq!(identity.ide, Some(testing::MINIMAL));
    }

    /// The Confirmation of ADR-0080: launched with a runtime no kit ships,
    /// the spec holds no `3003`, no `theia` and no Theia token that the
    /// runtime did not give it. Everything IDE-shaped is the runtime's.
    #[tokio::test]
    async fn the_core_adds_nothing_theia_shaped_to_a_launch() {
        let (service, seen, ws) = launch_under(Some("fake-ide")).await;
        assert_eq!(seen.runtime.id, "fake-ide");
        assert_eq!(seen.runtime.container_port, 4444);
        assert_eq!(seen.image, "example.test/fake-ide:1");
        assert!(has_env(&seen, "FAKE_IDE=1"));
        assert!(has_env(&seen, "FAKE_IDE_TOKEN="));
        let everything = std::iter::once(seen.image.clone())
            .chain(seen.env.iter().cloned())
            .chain(seen.labels.iter().map(|(k, v)| format!("{k}={v}")))
            .chain(std::iter::once(seen.runtime.container_name.to_owned()));
        for item in everything {
            let lower = item.to_lowercase();
            assert!(
                !lower.contains("theia") && !item.contains("3003"),
                "the core put `{item}` into a launch of an IDE that is not Theia"
            );
        }
        let endpoint = service.control_endpoint(&ctx(), ws).await.expect("bridged");
        assert_eq!(endpoint.runtime.control.path, "/fake/v9");
    }

    /// An IDE the build does not have is a sentence at launch, not a
    /// container started from somebody's guess.
    #[tokio::test]
    async fn an_ide_the_build_lacks_is_refused_at_launch() {
        let root = std::env::temp_dir().join(format!("cf-session-ide-{}", Uuid::new_v4()));
        let driver = Arc::new(SpecRecorder::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                ide: Some("emacs".into()),
                ..config()
            },
            driver.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        let err = service
            .create(&ctx(), Uuid::from_u128(0xE2), None, None, vec![])
            .await
            .expect_err("no such IDE");
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            format!("{err:#}").contains("no IDE called `emacs`"),
            "{err:#}"
        );
        assert!(driver.seen.lock().unwrap().is_empty());
    }

    /// A session keeps the IDE it started with: one launched on the default
    /// runtime is still bridged as it under a deployment that now names
    /// another.
    #[tokio::test]
    async fn a_running_session_keeps_its_ide_when_the_deployment_switches() {
        let ws = Uuid::from_u128(0xE3);
        let runtime = FakeRuntime::with(vec![AdoptedSession {
            ide: Some(testing::DEFAULT.into()),
            ..running_session(ws, 41000)
        }]);
        let service = SessionService::new(
            StudioSessionConfig {
                ide: Some(testing::MINIMAL.into()),
                ..config()
            },
            runtime,
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        let endpoint = service.control_endpoint(&ctx(), ws).await.expect("bridged");
        assert_eq!(endpoint.runtime.id, testing::DEFAULT);
        assert_eq!(endpoint.runtime.control, testing::FAKE_V1);
    }

    /// An IDE that cannot see the browser has no idle answer to give, so the
    /// reaper does not ask it; it is never stopped for being idle.
    #[tokio::test]
    async fn an_ide_that_cannot_report_idleness_is_not_asked() {
        let idle = Idle::says(Some(99_999));
        let session = AdoptedSession {
            ide: Some(testing::MINIMAL.into()),
            ..an_hour_old(Uuid::from_u128(0xE4))
        };
        let outcome = reap_with(session, idle.clone()).await;
        assert_eq!((outcome.idle, outcome.stopped), (0, 0));
        assert_eq!(idle.asked.load(Ordering::SeqCst), 0);
    }

    // ── One session per person in an IDE that cannot share one (ADR-0080 §7)

    /// A service under a deployment that names `ide`, over a recorder.
    async fn recorded(
        ide: Option<&str>,
    ) -> (Arc<SessionService>, Arc<SpecRecorder>, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("cf-session-owner-{}", Uuid::new_v4()));
        let driver = Arc::new(SpecRecorder::default());
        let service = SessionService::new(
            StudioSessionConfig {
                workspaces_root: root.to_string_lossy().into_owned(),
                ide: ide.map(str::to_owned),
                ..config()
            },
            driver.clone(),
        );
        service
            .set_workspace_access(Arc::new(Reachable(true)))
            .await;
        (service, driver, root)
    }

    /// Two people opening one workspace in an IDE that cannot share a
    /// session (VS Code's flavour) get a session each: their own id,
    /// container, checkout and owner label.
    #[tokio::test]
    async fn two_people_get_two_sessions_of_an_ide_that_cannot_share() {
        let (service, driver, root) = recorded(Some(testing::MINIMAL)).await;
        let ws = Uuid::from_u128(0xF1);
        let (ada, bob) = (person(0xA1), person(0xB1));
        let (mine, reused) = service.create(&ada, ws, None, None, vec![]).await.unwrap();
        assert!(!reused);
        let (theirs, reused) = service.create(&bob, ws, None, None, vec![]).await.unwrap();
        assert!(!reused);
        let _ = std::fs::remove_dir_all(&root);

        assert_ne!(mine.id, theirs.id);
        assert_ne!(mine.session_token, theirs.session_token);
        assert_eq!(
            mine.owner.as_deref(),
            Some(ada.subject_id().to_string().as_str())
        );
        assert_eq!(
            theirs.owner.as_deref(),
            Some(bob.subject_id().to_string().as_str())
        );

        let seen = driver.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert_ne!(seen[0].name, seen[1].name);
        assert_ne!(seen[0].workspace_dir, seen[1].workspace_dir);
        assert_ne!(seen[0].workspace_host_dir, seen[1].workspace_host_dir);
        for spec in &seen {
            assert!(spec.name.len() <= 63, "{} is too long for a Pod", spec.name);
            assert!(spec.workspace_dir.starts_with(&ws.to_string()));
        }
        assert_eq!(
            seen[0].labels[super::OWNER_LABEL],
            ada.subject_id().to_string()
        );
        assert_eq!(
            seen[1].labels[super::OWNER_LABEL],
            bob.subject_id().to_string()
        );

        // Each finds their own, and the bridge reaches their own.
        let ada_sees: Vec<Uuid> = service.list(&ada).await.iter().map(|s| s.id).collect();
        assert_eq!(ada_sees, [mine.id]);
        let bob_sees: Vec<Uuid> = service.list(&bob).await.iter().map(|s| s.id).collect();
        assert_eq!(bob_sees, [theirs.id]);
        assert_eq!(
            service.control_endpoint(&ada, ws).await.unwrap().session_id,
            mine.id
        );
        assert_eq!(
            service.control_endpoint(&bob, ws).await.unwrap().session_id,
            theirs.id
        );

        // Opening again is the same person's same session.
        let (again, reused) = service.create(&ada, ws, None, None, vec![]).await.unwrap();
        assert!(reused);
        assert_eq!(again.id, mine.id);
        assert_eq!(driver.seen.lock().unwrap().len(), 2);
    }

    /// One person cannot reach another's own session: not by id, not to stop
    /// it, and never with its gate token.
    #[tokio::test]
    async fn one_person_cannot_reach_anothers_own_session() {
        let (service, _driver, root) = recorded(Some(testing::MINIMAL)).await;
        let ws = Uuid::from_u128(0xF2);
        let (ada, bob) = (person(0xA2), person(0xB2));
        let (mine, _) = service.create(&ada, ws, None, None, vec![]).await.unwrap();
        let _ = std::fs::remove_dir_all(&root);

        assert!(service.get(&bob, mine.id).await.is_none());
        assert!(service.list(&bob).await.is_empty());
        assert!(service.control_endpoint(&bob, ws).await.is_none());
        assert!(!service.stop(&bob, mine.id).await.unwrap());
        // Still there for its owner.
        assert!(service.get(&ada, mine.id).await.is_some());
        assert!(service.stop(&ada, mine.id).await.unwrap());
    }

    /// An IDE that shares a session (Theia's flavour) is as it was: one
    /// session per workspace, whoever opens it, with the workspace's own id,
    /// name and checkout, and no owner.
    #[tokio::test]
    async fn a_shared_ide_stays_one_session_per_workspace() {
        let (service, driver, root) = recorded(None).await;
        let ws = Uuid::from_u128(0xF3);
        let (ada, bob) = (person(0xA3), person(0xB3));
        let (first, _) = service.create(&ada, ws, None, None, vec![]).await.unwrap();
        let (second, reused) = service.create(&bob, ws, None, None, vec![]).await.unwrap();
        let _ = std::fs::remove_dir_all(&root);

        assert!(reused);
        assert_eq!(first.id, second.id);
        assert_eq!(first.id, super::session_id_for(ws));
        assert_eq!(first.owner, None);
        let seen = driver.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].name, format!("cf-studio-session-{ws}"));
        assert_eq!(seen[0].workspace_dir, ws.to_string());
        assert!(seen[0].workspace_host_dir.ends_with(&ws.to_string()));
        assert!(!seen[0].labels.contains_key(super::OWNER_LABEL));
        assert!(service.get(&bob, first.id).await.is_some());
    }

    /// A shared id is the one every Theia session always had; an owner's id
    /// is stable and differs per person.
    #[test]
    fn a_persons_session_id_is_derived_like_the_shared_one() {
        let ws = Uuid::from_u128(0xF4);
        assert_eq!(
            super::session_id_for_owner(ws, None),
            super::session_id_for(ws)
        );
        let a = super::session_id_for_owner(ws, Some("a"));
        assert_eq!(a, super::session_id_for_owner(ws, Some("a")));
        assert_ne!(a, super::session_id_for_owner(ws, Some("b")));
        assert_ne!(a, super::session_id_for(ws));
    }

    /// Only OpenCode runs in Glasshouse (#1321): the entries only Codex and
    /// Claude Code read stay out of its sessions, OpenCode's stay; elsewhere
    /// nothing is taken out.
    #[test]
    fn an_opencode_only_session_is_told_no_other_harness_s_model() {
        let env = || {
            vec![
                "STUDIO_OPENCODE_PROVIDER=gw".to_owned(),
                "STUDIO_OPENCODE_MODEL=m".to_owned(),
                "STUDIO_CODEX_PROVIDER=gw".to_owned(),
                "STUDIO_CODEX_MODEL=m".to_owned(),
                "ANTHROPIC_MODEL=c".to_owned(),
                "ANTHROPIC_SMALL_FAST_MODEL=h".to_owned(),
                "ANTHROPIC_DEFAULT_OPUS_MODEL=c".to_owned(),
            ]
        };
        assert_eq!(
            super::opencode_only(env(), true),
            ["STUDIO_OPENCODE_PROVIDER=gw", "STUDIO_OPENCODE_MODEL=m"]
        );
        assert_eq!(super::opencode_only(env(), false), env());
    }
}
