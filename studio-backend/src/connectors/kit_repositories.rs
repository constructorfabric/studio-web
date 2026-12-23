//! The repository port a kit's crate writes code through
//! (`studio_kit_ports::repositories`): this gear's [`Repository`] and
//! connections, answered on the proof of the tenant a call acts in.

use std::sync::Arc;

use async_trait::async_trait;
use studio_kit_ports::connectors::NotOwned;
use studio_kit_ports::git_host::{CreatedRepository, RemoteCommit, RemoteFileList, RemoteFileText};
use studio_kit_ports::reach::Reached;
use studio_kit_ports::repositories::{
    CreatedIssue, FileToWrite, GearRepositorySource, OpenedPullRequest, Repositories,
    RepositoryAccess,
};
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use super::repository::{Repository, create_repository};
use super::service::ConnectorService;

/// Publish [`Repositories`] over `service`.
pub(super) fn publish(hub: &Arc<ClientHub>, service: Arc<ConnectorService>) {
    hub.register::<dyn Repositories>(Arc::new(ServiceRepositories(service)));
}

/// [`Repositories`] over the connector service: each call read as the
/// proof's [`Reached::acting`].
struct ServiceRepositories(Arc<ConnectorService>);

fn access(repo: Repository) -> Arc<dyn RepositoryAccess> {
    Arc::new(CoreRepository(repo))
}

#[async_trait]
impl Repositories for ServiceRepositories {
    async fn open(
        &self,
        reached: &Reached,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
        repo: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        Repository::open(
            &self.0,
            reached.acting(),
            tenant,
            connection_id,
            provider,
            repo,
            git_ref,
        )
        .await
        .map(access)
    }

    fn public(
        &self,
        provider: &str,
        repo: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        Repository::public(&self.0, provider, repo, git_ref).map(access)
    }

    async fn create(
        &self,
        reached: &Reached,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        create_repository(
            &self.0,
            reached.acting(),
            tenant,
            connection_id,
            provider,
            owner,
            is_org,
            name,
            private,
        )
        .await
    }

    async fn ensure_owned(
        &self,
        reached: &Reached,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Result<(), NotOwned> {
        self.0
            .ensure_owned(
                reached.acting(),
                reached.tenant(),
                tenant,
                connection_id,
                provider,
            )
            .await
    }

    async fn locate(&self, reached: &Reached, from: Uuid, id: Uuid) -> Option<Uuid> {
        self.0.locate(reached.acting(), from, id).await
    }

    async fn gear_repositories(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Vec<GearRepositorySource>> {
        self.0
            .gear_repositories(reached.acting(), reached.tenant())
            .await
    }

    async fn platform_gear_repositories(&self) -> anyhow::Result<Vec<GearRepositorySource>> {
        self.0.platform_gear_repositories().await
    }

    async fn open_platform_gear_repository(
        &self,
        contribution: &studio_kit_ports::reach::PlatformContribution,
        connection_id: Uuid,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        // The core's word for the contributor is the right; the repository
        // is opened as the platform, and only one of its gear repositories.
        let _ = contribution;
        self.0
            .open_platform_gear_repository(connection_id)
            .await
            .map(access)
    }
}

/// A [`Repository`] as the port's [`RepositoryAccess`].
struct CoreRepository(Repository);

#[async_trait]
impl RepositoryAccess for CoreRepository {
    fn connection_id(&self) -> Uuid {
        self.0.connection_id()
    }

    fn repo(&self) -> &str {
        self.0.repo()
    }

    fn git_ref(&self) -> Option<&str> {
        self.0.git_ref()
    }

    async fn default_branch(&self) -> anyhow::Result<String> {
        self.0.default_branch().await
    }

    async fn tree(&self) -> anyhow::Result<RemoteFileList> {
        self.0.tree().await
    }

    async fn read_file(&self, path: &str) -> anyhow::Result<Option<RemoteFileText>> {
        self.0.read_file(path).await
    }

    async fn read_bytes(&self, path: &str) -> anyhow::Result<Option<Vec<u8>>> {
        self.0.read_bytes(path).await
    }

    async fn history(&self, path: &str, limit: u32) -> anyhow::Result<Vec<RemoteCommit>> {
        self.0.history(path, limit).await
    }

    async fn tags(&self, page: u32, per_page: u32) -> anyhow::Result<Vec<String>> {
        self.0.tags(page, per_page).await
    }

    async fn commit_changes(
        &self,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        deleted: &[String],
        message: &str,
    ) -> anyhow::Result<String> {
        self.0
            .commit_changes(base_branch, branch, files, deleted, message)
            .await
    }

    async fn commit_replacing_branch(
        &self,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        message: &str,
    ) -> anyhow::Result<String> {
        self.0
            .commit_replacing_branch(base_branch, branch, files, message)
            .await
    }

    async fn branches_with_prefix(&self, prefix: &str) -> anyhow::Result<Vec<(String, String)>> {
        self.0.branches_with_prefix(prefix).await
    }

    async fn open_pull_request_from(
        &self,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<OpenedPullRequest>> {
        self.0.open_pull_request_from(head, base).await
    }

    async fn head_of(&self, branch: &str) -> anyhow::Result<Option<String>> {
        self.0.head_of(branch).await
    }

    async fn create_tag(&self, tag: &str, sha: &str) -> anyhow::Result<()> {
        self.0.create_tag(tag, sha).await
    }

    async fn open_pull_request(
        &self,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<OpenedPullRequest> {
        self.0.open_pull_request(head, base, title, body).await
    }

    async fn create_issue(
        &self,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<CreatedIssue> {
        self.0.create_issue(title, body, assignees).await
    }

    fn clone_source(&self) -> anyhow::Result<(String, String, String)> {
        self.0.clone_source()
    }
}
