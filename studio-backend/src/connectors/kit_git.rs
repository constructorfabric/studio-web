//! The Git-connections port a kit's crate uses (`studio_kit_ports::git`),
//! and the catalogue a Git space provider writes through
//! (`studio_kit_ports::git_space::SpaceCatalogue`), over the one
//! [`ConnectorService`] of the process. What acts as this gear in an
//! organization takes the core's proof that the organization was reached
//! (`studio_kit_ports::reach::Reached`, ADR-0079 Amendment 3).
//!
//! Published on the ClientHub beside the service, so a kit resolves it the
//! way a core gear resolves `sdk::Connectors`: per use, `None` (an `Err`)
//! before studio-connector has started or in an assembly without it.

use std::sync::Arc;

use async_trait::async_trait;
use studio_kit_ports::connectors::{ConnectionCatalog, ConnectionInfo};
use studio_kit_ports::connectors::{NotOwned, ProviderDriver};
use studio_kit_ports::git::{
    GitConnection, GitConnections, GitSpace, GitSpaces, RepositoryFile, RepositoryFiles,
};
use studio_kit_ports::git_host::{
    CreatedRepository, DownloadTarget, GitHostDriver, PullRequestThreads, RemoteBuildArtifact,
    RemoteComment, RemoteCommit, RemoteFileList, RemoteFileText, RemoteIssue, RemotePullRequest,
    RemoteRelease, RemoteRepo, RemoteWorkflow, RemoteWorkflowJob, RemoteWorkflowRun, RepoTree,
    SourceHosts, WrittenFile,
};
use studio_kit_ports::git_space::{
    CatalogueConnection, GitSpaceProvider, LEDGER_TYPE, PROVISIONER_SECRET_REF,
    RUNNER_CLUSTER_SECRET_REF, SpaceCatalogue,
};
use studio_kit_ports::reach::Reached;
use studio_kit_ports::references::ReferenceSyntax;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use account_management_sdk::UpsertMetadataRequest;
use gts::GtsTypeId;
use toolkit_canonical_errors::CanonicalError;

use super::driver::{ConnectionAuth, ConnectorDriver};
use super::ownership::PLATFORM_ROOT_TENANT;
use super::service::ConnectorService;

/// Publish `service` as a kit's [`GitConnections`], [`RepositoryFiles`],
/// [`ConnectionCatalog`] and [`SourceHosts`].
pub(super) fn publish(hub: &Arc<ClientHub>, service: Arc<ConnectorService>) {
    hub.register::<dyn SourceHosts>(Arc::new(ServiceHosts {
        hub: Arc::clone(hub),
        service: Arc::clone(&service),
    }));
    hub.register::<dyn ConnectionCatalog>(Arc::new(ServiceCatalog(Arc::clone(&service))));
    // The repositories a kit's crate writes code through.
    super::kit_repositories::publish(hub, Arc::clone(&service));
    hub.register::<dyn RepositoryFiles>(Arc::new(ServiceFiles(Arc::clone(&service))));
    hub.register::<dyn GitConnections>(Arc::new(ServiceGit(service)));
}

/// One file read through a connection, for a kit (the Reports kit's plan).
struct ServiceFiles(Arc<ConnectorService>);

#[async_trait]
impl RepositoryFiles for ServiceFiles {
    async fn check_connection(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> anyhow::Result<()> {
        self.0
            .named_or_default(ctx, tenant, connection_id, provider)
            .await
            .map(|_| ())
    }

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
    ) -> anyhow::Result<Option<RepositoryFile>> {
        let repo = super::repository::Repository::open(
            &self.0,
            ctx,
            tenant,
            connection_id,
            provider,
            repository,
            git_ref,
        )
        .await?;
        Ok(repo.read_file(path).await?.map(|found| RepositoryFile {
            text: found.text,
            sha: found.sha,
        }))
    }
}

/// The catalogue as a kit's crate reads it: the connection functions every
/// core gear calls (`sdk::connection_by_id`, `own_connection`, `check_owned`,
/// `ConnectorService::driver_and_auth`), over the service's own
/// account-management client.
struct ServiceCatalog(Arc<ConnectorService>);

fn info(located: Uuid, c: &super::service::Connection) -> ConnectionInfo {
    ConnectionInfo {
        id: c.id,
        provider: c.provider.clone(),
        label: c.label.clone(),
        scope: c.scope.clone(),
        base_url: c.base_url.clone(),
        created_at_epoch_secs: c.created_at_epoch_secs,
        located,
        holder: super::service::holder_of_row(c, located),
    }
}

#[async_trait]
impl ConnectionCatalog for ServiceCatalog {
    async fn find(&self, ctx: &SecurityContext, from: Uuid, id: Uuid) -> Option<ConnectionInfo> {
        super::service::connection_by_id(self.0.am().as_ref(), ctx, from, id)
            .await
            .map(|(at, c)| info(at, &c))
    }

    async fn own(
        &self,
        ctx: &SecurityContext,
        from: &[Uuid],
        provider: &str,
    ) -> Option<ConnectionInfo> {
        super::service::own_connection(self.0.am().as_ref(), ctx, from, provider)
            .await
            .map(|(at, c)| info(at, &c))
    }

    async fn check_owned(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
        tenant: Uuid,
        holder: Option<Uuid>,
    ) -> Result<(), String> {
        super::service::check_owned(self.0.am().as_ref(), ctx, scope, tenant, holder)
            .await
            .map_err(|e| e.to_string())
    }

    async fn open(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
    ) -> anyhow::Result<(ConnectionInfo, ConnectionAuth)> {
        let (_, auth, c) = self.0.driver_and_auth(ctx, tenant, id).await?;
        // `driver_and_auth` found it from `tenant` without saying where.
        let located = if c.owner_tenant_id.is_nil() {
            tenant
        } else {
            c.owner_tenant_id
        };
        Ok((info(located, &c), auth))
    }

    async fn list(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Vec<(ConnectionInfo, std::collections::BTreeMap<String, String>)>> {
        Ok(self
            .0
            .list(ctx, tenant)
            .await?
            .into_iter()
            .map(|c| {
                // Listed from `tenant` without saying which catalogue it was.
                let located = if c.owner_tenant_id.is_nil() {
                    tenant
                } else {
                    c.owner_tenant_id
                };
                (info(located, &c), c.options.clone())
            })
            .collect())
    }
}

struct ServiceGit(Arc<ConnectorService>);

#[async_trait]
impl GitConnections for ServiceGit {
    async fn open(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Uuid,
    ) -> anyhow::Result<Box<dyn GitConnection>> {
        let (driver, auth, _) = self.0.driver_and_auth(ctx, tenant, connection_id).await?;
        Ok(Box::new(OpenGit { driver, auth }))
    }
}

/// A connection's driver and credential, as one connection.
struct OpenGit {
    driver: Arc<dyn ConnectorDriver>,
    auth: ConnectionAuth,
}

#[async_trait]
impl GitConnection for OpenGit {
    fn clone_url(&self, repository: &str) -> anyhow::Result<String> {
        self.driver.clone_url(&self.auth.base_url, repository)
    }

    fn clone_credentials(&self) -> (String, String) {
        let (user, token) = self.driver.clone_credentials(&self.auth.token);
        (user.to_owned(), token.to_owned())
    }

    async fn create_empty_repository(
        &self,
        owner: Option<&str>,
        owner_is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<String> {
        self.driver
            .create_empty_repository(&self.auth, owner, owner_is_org, name, private)
            .await
            .map(|made| made.full_name)
    }
}

/// Publish the organizations' Git spaces as a kit's [`GitSpaces`], over
/// whichever kit provides them ([`GitSpaceProvider`], resolved per call): none
/// is ready where no kit does.
pub(super) fn publish_spaces(hub: &Arc<ClientHub>, service: Arc<ConnectorService>) {
    hub.register::<dyn SpaceCatalogue>(Arc::new(ServiceCatalogue {
        service: Arc::clone(&service),
        hub: Arc::clone(hub),
    }));
    hub.register::<dyn GitSpaces>(Arc::new(ServiceSpaces {
        service,
        hub: Arc::clone(hub),
    }));
}

struct ServiceSpaces {
    service: Arc<ConnectorService>,
    hub: Arc<ClientHub>,
}

impl ServiceSpaces {
    async fn ready(&self, org: Uuid) -> anyhow::Result<Option<GitSpace>> {
        match self.hub.get::<dyn GitSpaceProvider>() {
            Ok(provider) => provider.space_of(org).await,
            Err(_) => Ok(None),
        }
    }

    /// Whether `reached` admits `org`'s space (ADR-0079 Amendment 3): its
    /// subject reaches `org`, or the proof is of a vendor organization.
    async fn admits(&self, reached: &Reached, org: Uuid) -> anyhow::Result<bool> {
        crate::organizations::vendor_admits(self.service.account_management(), reached, org).await
    }
}

#[async_trait]
impl GitSpaces for ServiceSpaces {
    async fn space_of(&self, reached: &Reached, org: Uuid) -> anyhow::Result<Option<GitSpace>> {
        if !self.admits(reached, org).await? {
            return Ok(None);
        }
        self.ready(org).await
    }

    async fn open_space(
        &self,
        reached: &Reached,
        org: Uuid,
    ) -> anyhow::Result<Box<dyn GitConnection>> {
        if !self.admits(reached, org).await? {
            anyhow::bail!(
                "the organization's Git space is not this caller's to open: it reaches neither \
                 the organization nor a vendor's"
            );
        }
        let Some(space) = self.ready(org).await? else {
            anyhow::bail!("the organization has no Git space");
        };
        let ctx = super::service::gear_context(org)?;
        let (driver, auth, _) = self
            .service
            .driver_and_auth(&ctx, org, space.connection_id)
            .await?;
        Ok(Box::new(OpenGit { driver, auth }))
    }
}

/// The catalogue a Git space provider writes through (ADR-0090 §1): the
/// connection records, credstore and `url_guard` stay this gear's, and every
/// call is made as this gear, after the provider checked the caller.
///
/// What it reaches is a provider's need and no more (ADR-0079 Amendment 3):
/// nothing while no provider is registered or its kit does not run here; one
/// ledger, the provider's platform secrets (its provisioning token, the
/// runner cluster's token, each organization's runner registration and hook
/// secret); the platform's connections of the
/// provider's kind; an organization only through the core's proof.
struct ServiceCatalogue {
    service: Arc<ConnectorService>,
    hub: Arc<ClientHub>,
}

fn catalogue_connection(c: super::service::Connection) -> CatalogueConnection {
    CatalogueConnection {
        id: c.id,
        provider: c.provider,
        label: c.label,
        base_url: c.base_url,
    }
}

impl ServiceCatalogue {
    /// The connection provider of the registered Git space provider, whose
    /// kit runs in this deployment; refused otherwise.
    fn provider_kind(&self) -> anyhow::Result<String> {
        let provider = self.hub.get::<dyn GitSpaceProvider>().map_err(|_| {
            anyhow::anyhow!("no kit provides Git spaces here: the catalogue answers nobody")
        })?;
        if !studio_kit_ports::composition::kit_on(provider.kit()) {
            anyhow::bail!(
                "the {} kit does not run in this deployment: the catalogue answers nobody",
                provider.kit()
            );
        }
        Ok(provider.provider().to_owned())
    }
}

#[async_trait]
impl SpaceCatalogue for ServiceCatalogue {
    async fn ledger(&self) -> anyhow::Result<Option<(serde_json::Value, i64)>> {
        self.provider_kind()?;
        let ctx = super::service::gear_context(PLATFORM_ROOT_TENANT)?;
        match self
            .service
            .account_management()
            .get_metadata(&ctx, PLATFORM_ROOT_TENANT, GtsTypeId::new(LEDGER_TYPE))
            .await
        {
            Ok(entry) => Ok(Some((entry.value, entry.version))),
            Err(CanonicalError::NotFound { .. }) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("account-management: {e}")),
        }
    }

    async fn keep_ledger(
        &self,
        value: serde_json::Value,
        expected_version: Option<i64>,
    ) -> anyhow::Result<()> {
        self.provider_kind()?;
        let ctx = super::service::gear_context(PLATFORM_ROOT_TENANT)?;
        let mut request = UpsertMetadataRequest::new(GtsTypeId::new(LEDGER_TYPE), value);
        if let Some(v) = expected_version {
            request = request.with_expected_version(v);
        }
        self.service
            .account_management()
            .upsert_metadata(&ctx, PLATFORM_ROOT_TENANT, request)
            .await
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("account-management: {e}"))
    }

    async fn platform_connections(&self) -> anyhow::Result<Vec<CatalogueConnection>> {
        let kind = self.provider_kind()?;
        Ok(self
            .service
            .platform_connections()
            .await?
            .into_iter()
            .filter(|c| c.provider == kind)
            .map(catalogue_connection)
            .collect())
    }

    async fn platform_connection(
        &self,
        id: Uuid,
    ) -> anyhow::Result<Option<(CatalogueConnection, String)>> {
        let kind = self.provider_kind()?;
        Ok(self
            .service
            .platform_connection(id)
            .await?
            .filter(|(c, _)| c.provider == kind)
            .map(|(c, auth)| (catalogue_connection(c), auth.token)))
    }

    async fn upsert_platform_connection(
        &self,
        id: Uuid,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<()> {
        let kind = self.provider_kind()?;
        self.service
            .upsert_platform_connection(id, &kind, label, base_url, token)
            .await
            .map(|_| ())
    }

    async fn keep_runner_registration(&self, org: &Reached, token: &str) -> anyhow::Result<()> {
        self.provider_kind()?;
        self.service
            .keep_platform_secret(&format!("studio-ci-runner-{}", org.tenant()), token)
            .await
    }
    async fn hook_secret(&self, reached: &Reached) -> anyhow::Result<String> {
        self.provider_kind()?;
        let key = format!("studio-git-hook-{}", reached.tenant());
        if let Some(secret) = self.service.platform_secret(&key).await? {
            return Ok(secret);
        }
        let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        self.service.keep_platform_secret(&key, &secret).await?;
        Ok(secret)
    }
    async fn provisioner_secret(&self) -> anyhow::Result<Option<String>> {
        self.provider_kind()?;
        self.service.platform_secret(PROVISIONER_SECRET_REF).await
    }

    async fn keep_provisioner_secret(&self, value: &str) -> anyhow::Result<()> {
        self.provider_kind()?;
        self.service
            .keep_platform_secret(PROVISIONER_SECRET_REF, value)
            .await
    }

    async fn runner_cluster_token(&self) -> anyhow::Result<Option<String>> {
        self.provider_kind()?;
        self.service
            .platform_secret(RUNNER_CLUSTER_SECRET_REF)
            .await
    }

    async fn keep_runner_cluster_token(&self, value: Option<&str>) -> anyhow::Result<()> {
        self.provider_kind()?;
        match value {
            Some(token) => {
                self.service
                    .keep_platform_secret(RUNNER_CLUSTER_SECRET_REF, token)
                    .await
            }
            None => {
                self.service
                    .forget_platform_secret(RUNNER_CLUSTER_SECRET_REF)
                    .await
            }
        }
    }

    async fn organization_name(&self, reached: &Reached) -> anyhow::Result<Option<String>> {
        self.provider_kind()?;
        let org = reached.tenant();
        match self
            .service
            .account_management()
            .get_tenant(&super::service::gear_context(org)?, org)
            .await
        {
            Ok(t) => Ok(Some(t.name)),
            Err(CanonicalError::NotFound { .. }) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("cannot read the organization: {e}")),
        }
    }

    async fn organization_connections(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Vec<CatalogueConnection>> {
        let kind = self.provider_kind()?;
        Ok(self
            .service
            .own_connections_of(reached.tenant())
            .await?
            .into_iter()
            .filter(|c| c.provider == kind)
            .map(catalogue_connection)
            .collect())
    }

    async fn create_organization_connection(
        &self,
        reached: &Reached,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Uuid> {
        let kind = self.provider_kind()?;
        Ok(self
            .service
            .create_for_organization(reached.tenant(), &kind, label, base_url, token)
            .await?
            .id)
    }

    async fn organization_of(&self, ctx: &SecurityContext, scope: Uuid) -> Option<Uuid> {
        self.service.organization_of(ctx, scope).await
    }
}

/* ── The source hosts a sync reads through (#1201) ── */

/// One of this gear's source hosts as the Git-host driver port reads it: how
/// the sync in the Project Git kit's crate reads every host, the core's own
/// and a kit's alike. Everything is forwarded.
pub(crate) struct CoreHostDriver(pub(crate) Arc<dyn ConnectorDriver>);

#[async_trait]
impl ProviderDriver for CoreHostDriver {
    fn provider(&self) -> &'static str {
        self.0.provider()
    }

    fn display_name(&self) -> &'static str {
        self.0.display_name()
    }

    fn default_base_url(&self) -> &'static str {
        self.0.default_base_url()
    }

    fn base_url_rule(&self) -> studio_kit_ports::url_guard::HostRule {
        self.0.base_url_rule()
    }

    fn category(&self) -> studio_kit_ports::connectors::ConnectorCategory {
        self.0.category()
    }

    fn credential_label(&self) -> &'static str {
        self.0.credential_label()
    }

    fn credential_hint(&self) -> &'static str {
        self.0.credential_hint()
    }

    fn check_options(
        &self,
        base_url: &str,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        self.0.check_options(base_url, options)
    }

    fn form_fields(&self) -> Vec<studio_kit_ports::connectors::FormField> {
        self.0.form_fields()
    }

    async fn test(
        &self,
        auth: &ConnectionAuth,
    ) -> anyhow::Result<studio_kit_ports::connectors::DriverIdentity> {
        self.0.test(auth).await
    }

    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<studio_kit_ports::connectors::DriverIdentity> {
        self.0.test_with_options(auth, options).await
    }
}

#[async_trait]
impl GitHostDriver for CoreHostDriver {
    fn review_host(&self) -> Option<&dyn studio_kit_ports::pull::ReviewHost> {
        self.0.review_host()
    }

    async fn list_repositories(
        &self,
        auth: &ConnectionAuth,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteRepo>> {
        self.0.list_repositories(auth, search, limit).await
    }

    async fn list_issues(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteIssue>> {
        self.0
            .list_issues(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_pull_requests(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemotePullRequest>> {
        self.0
            .list_pull_requests(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RemoteFileList> {
        self.0.list_files(auth, repo_full_path, git_ref).await
    }

    fn clone_url(&self, base_url: &str, repo_full_path: &str) -> anyhow::Result<String> {
        self.0.clone_url(base_url, repo_full_path)
    }

    fn clone_credentials<'a>(&self, token: &'a str) -> (&'static str, &'a str) {
        self.0.clone_credentials(token)
    }

    async fn repo_tree(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RepoTree> {
        self.0.repo_tree(auth, repo_full_path, git_ref).await
    }

    async fn read_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<RemoteFileText>> {
        self.0.read_file(auth, repo_full_path, path, git_ref).await
    }

    async fn read_file_bytes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        self.0
            .read_file_bytes(auth, repo_full_path, path, git_ref)
            .await
    }

    async fn list_tags(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<String>> {
        self.0.list_tags(auth, repo_full_path, page, per_page).await
    }

    async fn default_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<String> {
        self.0.default_branch(auth, repo_full_path).await
    }

    async fn branch_head(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
    ) -> anyhow::Result<Option<String>> {
        self.0.branch_head(auth, repo_full_path, branch).await
    }

    async fn branches_with_prefix(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        prefix: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        self.0
            .branches_with_prefix(auth, repo_full_path, prefix)
            .await
    }

    async fn create_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        self.0
            .create_repository(auth, owner, is_org, name, private)
            .await
    }

    async fn list_workflow_runs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: Option<i64>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteWorkflowRun>> {
        self.0
            .list_workflow_runs(auth, repo_full_path, workflow, page, per_page)
            .await
    }

    async fn list_workflow_jobs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        run_id: i64,
    ) -> anyhow::Result<Vec<RemoteWorkflowJob>> {
        self.0
            .list_workflow_jobs(auth, repo_full_path, run_id)
            .await
    }

    async fn workflow_job_log(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        job_id: i64,
    ) -> anyhow::Result<String> {
        self.0.workflow_job_log(auth, repo_full_path, job_id).await
    }

    async fn list_build_artifacts(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteBuildArtifact>> {
        self.0
            .list_build_artifacts(auth, repo_full_path, page, per_page)
            .await
    }

    async fn download_link(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<String> {
        self.0.download_link(auth, repo_full_path, target).await
    }

    async fn download(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<reqwest::Response> {
        self.0.download(auth, repo_full_path, target).await
    }

    async fn put_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: Option<&str>,
        path: &str,
        content: &str,
        message: &str,
    ) -> anyhow::Result<WrittenFile> {
        self.0
            .put_file(auth, repo_full_path, branch, path, content, message)
            .await
    }

    async fn dispatch_workflow(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: &str,
        git_ref: &str,
    ) -> anyhow::Result<()> {
        self.0
            .dispatch_workflow(auth, repo_full_path, workflow, git_ref)
            .await
    }

    async fn create_empty_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        self.0
            .create_empty_repository(auth, owner, is_org, name, private)
            .await
    }

    fn reference_syntax(&self) -> ReferenceSyntax {
        self.0.reference_syntax()
    }

    async fn list_issue_page(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<(Vec<RemoteIssue>, bool)> {
        self.0
            .list_issue_page(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn pull_request_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        number: i64,
    ) -> anyhow::Result<Vec<String>> {
        self.0
            .pull_request_files(auth, repo_full_path, number)
            .await
    }

    fn item_read_concurrency(&self) -> usize {
        self.0.item_read_concurrency()
    }

    fn comments_per_item(&self) -> bool {
        self.0.comments_per_item()
    }

    async fn list_item_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        is_pull_request: bool,
        number: i64,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        self.0
            .list_item_comments(auth, repo_full_path, since, is_pull_request, number)
            .await
    }

    async fn list_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        self.0
            .list_comments(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_commits(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteCommit>> {
        self.0
            .list_commits(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_workflows(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<RemoteWorkflow>> {
        self.0.list_workflows(auth, repo_full_path).await
    }

    async fn list_releases(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteRelease>> {
        self.0
            .list_releases(auth, repo_full_path, page, per_page)
            .await
    }

    async fn open_review_threads(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        max_pulls: u32,
    ) -> anyhow::Result<Option<Vec<PullRequestThreads>>> {
        self.0
            .open_review_threads(auth, repo_full_path, max_pulls)
            .await
    }

    async fn graphql(
        &self,
        auth: &ConnectionAuth,
        body: &serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        self.0.graphql(auth, body).await
    }

    async fn set_commit_status(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        sha: &str,
        status: &studio_kit_ports::git_host::CommitStatus,
    ) -> anyhow::Result<()> {
        self.0
            .set_commit_status(auth, repo_full_path, sha, status)
            .await
    }
}

/// The source hosts and their connections as the sync reads them
/// ([`SourceHosts`]): the drivers by the instance ids studio-connector looks
/// them up by, resolved when asked, and the connections through the one
/// service.
struct ServiceHosts {
    hub: Arc<ClientHub>,
    service: Arc<ConnectorService>,
}

#[async_trait]
impl SourceHosts for ServiceHosts {
    fn drivers(&self) -> Vec<Arc<dyn GitHostDriver>> {
        super::source_driver_ids()
            .into_iter()
            .filter_map(|id| {
                self.hub
                    .get_scoped::<dyn ConnectorDriver>(&toolkit::client_hub::ClientScope::gts_id(
                        id,
                    ))
                    .ok()
            })
            .map(|d| Arc::new(CoreHostDriver(d)) as Arc<dyn GitHostDriver>)
            .collect()
    }

    async fn ensure_owned(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Result<(), NotOwned> {
        self.service
            .ensure_owned(ctx, scope, tenant, connection_id, provider)
            .await
    }

    async fn ensure_secret_owned(
        &self,
        ctx: &SecurityContext,
        caller: Uuid,
        tenant: Uuid,
        secret_ref: &str,
    ) -> Result<Option<Uuid>, NotOwned> {
        self.service
            .ensure_secret_owned(ctx, caller, tenant, secret_ref)
            .await
    }

    async fn platform_auth(&self, ctx: &SecurityContext, tenant: Uuid, secret_ref: &str) -> bool {
        self.service.platform_auth(ctx, tenant, secret_ref).await
    }

    async fn open(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> anyhow::Result<(Arc<dyn GitHostDriver>, ConnectionAuth)> {
        let (driver, auth, _) = self
            .service
            .named_or_default(ctx, tenant, connection_id, provider)
            .await?;
        Ok((Arc::new(CoreHostDriver(driver)), auth))
    }
}
