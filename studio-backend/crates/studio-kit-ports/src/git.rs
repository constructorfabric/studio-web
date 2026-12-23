//! The Git connections a kit reads and writes repositories through.
//!
//! The core keeps the connections, their secrets and the drivers that speak
//! each provider (`studio-connector`). It publishes [`GitConnections`] on the
//! ClientHub (`hub.get::<dyn GitConnections>()`), resolved per use rather than
//! at `init`, so a kit's gear does not depend on the order gears start in. A
//! kit asks for one connection, read with the caller's identity, and gets what
//! a clone, a push and a new repository need -- never the driver itself.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::Reached;

/// The connections of every tenant, as a caller may use them.
#[async_trait]
pub trait GitConnections: Send + Sync + 'static {
    /// Connection `connection_id`, looked up from `tenant` and read with
    /// `ctx`: its provider's driver and its credential, or why it cannot be
    /// used (not there, not the caller's, its token unreadable).
    async fn open(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Uuid,
    ) -> anyhow::Result<Box<dyn GitConnection>>;
}

/// One connection, opened: what a kit does with a Git host through it.
#[async_trait]
pub trait GitConnection: Send + Sync {
    /// Plain HTTPS clone URL (no credentials) of `repository` (`owner/name`,
    /// or a GitLab group path) on this connection's host.
    fn clone_url(&self, repository: &str) -> anyhow::Result<String>;

    /// The username and password a clone authenticates with. Fed to git
    /// through a credential helper, so the token never lands in the URL, the
    /// process arguments or a log line.
    fn clone_credentials(&self) -> (String, String);

    /// Make an empty repository `name` under `owner` (an organization when
    /// `owner_is_org`; the connection's own account when `owner` is `None`),
    /// for content that arrives as its first push. Answers the repository's
    /// full name.
    async fn create_empty_repository(
        &self,
        owner: Option<&str>,
        owner_is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<String>;
}

/// An organization's Git space on the installation's Git (ADR-0087), once it
/// is provisioned: its own connection and the owner its repositories go
/// under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSpace {
    pub connection_id: Uuid,
    /// The Git organization the space's repositories are made under.
    pub owner: String,
}

/// The organizations' Git spaces, published by the core's studio-connector.
/// A kit writes into an organization's space only as Studio, after its own
/// rules decided (a vendor's share version copied into the company's space,
/// ADR-0086).
///
/// Bounded by a proof: a space is answered where `reached`'s subject reaches
/// its organization ([`Reached::tenant`] is `org`), or where the proof is of
/// a vendor organization (ADR-0073 Amendment 4), whose shares go to another
/// organization's space. Anywhere else there is no space to answer.
#[async_trait]
pub trait GitSpaces: Send + Sync + 'static {
    /// Organization `org`'s Git space; `None` while it has none ready, or
    /// when `reached` does not admit it.
    async fn space_of(&self, reached: &Reached, org: Uuid) -> anyhow::Result<Option<GitSpace>>;

    /// The space's connection, opened as Studio; refused when `reached` does
    /// not admit it.
    async fn open_space(
        &self,
        reached: &Reached,
        org: Uuid,
    ) -> anyhow::Result<Box<dyn GitConnection>>;
}

/// Why a source goes upstream without a token. Moved from the core
/// (`project_sources::NoToken`), which re-exports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoToken {
    /// The source names no connection.
    NoConnection,
    /// It names one that is not found from the project.
    ConnectionNotFound,
    /// The connection is one person's, and a shared session does not carry it.
    Personal,
    /// The connection is held outside the project's organization.
    HeldOutside,
}

/// One Git source of a project, as a session or a desktop clones it. Moved
/// from the core (`project_sources::Source`), which re-exports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSource {
    pub name: String,
    /// The source host's clone URL. Never returned to a client.
    pub url: String,
    pub branch: Option<String>,
    /// Where the IDE checks it out, relative to the workspace root.
    pub target: Option<String>,
    /// credstore reference of the source host token. Never returned either.
    pub token_ref: Option<String>,
    /// The tenant holding the source's connection, when that is outside the
    /// project's organization (the platform's root, another organization):
    /// its token is not the organization's to use, so `token_ref` is `None`
    /// and a clone through Studio is refused rather than reach the host as
    /// the platform (`cpt-studio-constraint-connector-own-connections`).
    pub held_outside: Option<Uuid>,
    /// Why `token_ref` is `None`, when it is: what a failed clone names as its
    /// cause when the source host then asks for credentials (#1071).
    pub no_token: Option<NoToken>,
}

/// What a sync of a repository needs of its connection. The token stays
/// behind its reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncUpstream {
    pub provider: String,
    pub base_url: String,
    pub secret_ref: String,
}

/// A source of a project that names a pushed repository
/// ([`ProjectRemotes::pushed_sources`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushedSource {
    /// `owner/repo` (or a GitLab group path).
    pub full_path: String,
    /// Its connection, when it names one the caller finds from the project
    /// and the project's organization owns; `None` otherwise, and then
    /// nothing is synced through it.
    pub upstream: Option<SyncUpstream>,
}

/// The branches of a checkout brought up to the host's heads
/// ([`ProjectRemotes::refresh_heads`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeadsRefreshed {
    /// Branches that appeared or moved.
    pub updated: usize,
    /// Branches gone from the remote, dropped.
    pub dropped: usize,
}

/// A project's Git sources as Studio's Git remote serves them (ADR-0027),
/// published on the ClientHub by the core (`studio-organizations`). Every
/// read is the caller's: reading the project's configuration is the access
/// decision.
#[async_trait]
pub trait ProjectRemotes: Send + Sync + 'static {
    /// The project's sources as Git sources to clone, each with its
    /// connection's token reference unless the connection is personal or held
    /// outside the project's organization. `None` when the caller does not
    /// reach the project's configuration.
    async fn git_sources(&self, ctx: &SecurityContext, project: Uuid) -> Option<Vec<RemoteSource>>;

    /// The project's sources that name the repository at `pushed_url` (any
    /// spelling of the same repository), each with the connection it syncs
    /// through. `None` when the caller does not reach the configuration.
    async fn pushed_sources(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        pushed_url: &str,
    ) -> Option<Vec<PushedSource>>;

    /// The organization `tenant` is, or hangs under, read as the caller.
    async fn organization_of(&self, ctx: &SecurityContext, tenant: Uuid) -> Option<Uuid>;

    /// Bring the branch list of this server's checkout of the project's
    /// source `full_path` up to the host's heads, fetching with `token` (as
    /// user `oauth2`). `Ok(None)` when the source was never synced here.
    async fn refresh_heads(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        full_path: &str,
        token: &str,
    ) -> anyhow::Result<Option<HeadsRefreshed>>;

    /// What `git` is told about a source whose connection `holder` holds,
    /// outside the project's organization: `CONNECTION_NOT_OWNED` and what
    /// to do about it.
    fn not_owned_text(&self, holder: Uuid) -> String;
}

/// A push through Studio's Git remote that went through, as a listener
/// hears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pushed {
    /// The organization of the pushed project.
    pub organization: Uuid,
    /// The project whose source was pushed.
    pub project: Uuid,
}

/// A gear that looks again at a project once a push to one of its sources
/// went through (a component registry reads the project's repositories
/// again), registered in its own module with
/// `inventory::submit! { studio_kit_ports::git::PushListener { … } }`. Heard
/// only while `gear` starts in this deployment, after the push succeeded,
/// best effort: a listener logs what it could not do.
#[allow(clippy::type_complexity)] // the signature is the port: one place, read once
pub struct PushListener {
    /// The listening gear's name; a switched-off gear hears nothing.
    pub gear: &'static str,
    /// Hear one push, as the pusher.
    pub pushed: fn(
        std::sync::Arc<toolkit::client_hub::ClientHub>,
        SecurityContext,
        Pushed,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
}

inventory::collect!(PushListener);

/// The listeners of a push, those whose gear starts in this deployment.
pub fn push_listeners() -> impl Iterator<Item = &'static PushListener> {
    inventory::iter::<PushListener>
        .into_iter()
        .filter(|l| crate::composition::gear_on(l.gear))
}

/// One file of a repository, read through a connection: its text and the
/// blob it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryFile {
    pub text: String,
    pub sha: Option<String>,
}

/// One file read from a repository through a tenant's connection, as the
/// caller: what a kit that keeps a file in an organization's repository (the
/// Reports kit's plan) reads it with. Published on the ClientHub by the
/// core's studio-connector (`hub.get::<dyn RepositoryFiles>()`), resolved per
/// use; absent, the deployment has no connectors.
#[async_trait]
pub trait RepositoryFiles: Send + Sync + 'static {
    /// Whether connection `connection_id` -- the tenant's first of
    /// `provider` when `None` -- resolves in `tenant` for `ctx` and its token
    /// is readable; why not, when it is not.
    async fn check_connection(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> anyhow::Result<()>;

    /// The file at `path` of `repository` (`owner/name`) at `git_ref` (the
    /// default branch when `None`), read through that connection. `None`
    /// when the connection does not see it (no such file, or the token may
    /// not read the repository).
    #[allow(clippy::too_many_arguments)]
    async fn read_file(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
        repository: &str,
        git_ref: Option<&str>,
        path: &str,
    ) -> anyhow::Result<Option<RepositoryFile>>;
}
