//! The source hosts a sync reads through, as the core's studio-connector
//! keeps them (`studio_kit_ports::git_host::SourceHosts`): their drivers,
//! the connections a sync may use, and one repository opened through one.
//! Resolved from the ClientHub when used, so this gear does not care whether
//! studio-connector started first.

use std::sync::Arc;

use studio_kit_ports::connectors::ConnectionAuth;
use studio_kit_ports::git_host::{DownloadTarget, GitHostDriver, SourceHosts};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The source hosts, resolved from the ClientHub when used.
#[derive(Clone)]
pub struct Connectors {
    hub: Arc<ClientHub>,
}

impl Connectors {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self { hub }
    }

    /// The source hosts studio-connector published, or `None` before it has,
    /// or in an assembly without it.
    pub fn get(&self) -> Option<Arc<dyn SourceHosts>> {
        self.hub.get::<dyn SourceHosts>().ok()
    }
}

/// One repository on a source host, opened through a connection.
pub struct Repository {
    driver: Arc<dyn GitHostDriver>,
    auth: ConnectionAuth,
    repo: String,
    git_ref: Option<String>,
}

impl Repository {
    /// `repo` through the `provider` connection `connection_id` names (or
    /// the tenant's default one), found from `tenant` and read as `ctx`.
    pub async fn open(
        hosts: &Arc<dyn SourceHosts>,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
        repo: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Self> {
        let (driver, auth) = hosts.open(ctx, tenant, connection_id, provider).await?;
        Ok(Self {
            driver,
            auth,
            repo: repo.trim().trim_matches('/').to_string(),
            git_ref: git_ref
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_string),
        })
    }

    /// Start `workflow` on `git_ref`, else the ref it was opened at, else
    /// the default branch: the ref it was started on.
    pub async fn dispatch_workflow(
        &self,
        workflow: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<String> {
        let git_ref = match git_ref.map(str::trim).filter(|r| !r.is_empty()) {
            Some(r) => r.to_string(),
            None => match self.git_ref.as_deref() {
                Some(r) => r.to_string(),
                None => self.driver.default_branch(&self.auth, &self.repo).await?,
            },
        };
        self.driver
            .dispatch_workflow(&self.auth, &self.repo, workflow, &git_ref)
            .await?;
        Ok(git_ref)
    }

    /// A short-lived, provider-signed link that downloads a CI artifact or a
    /// release asset of this repository.
    pub async fn download_link(&self, target: DownloadTarget) -> anyhow::Result<String> {
        self.driver
            .download_link(&self.auth, &self.repo, target)
            .await
    }

    /// The file itself, fetched through the connection, for a provider that
    /// gives no signed link.
    pub async fn download(&self, target: DownloadTarget) -> anyhow::Result<reqwest::Response> {
        self.driver.download(&self.auth, &self.repo, target).await
    }
}
