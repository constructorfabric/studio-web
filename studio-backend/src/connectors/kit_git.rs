//! The Git-connections port a kit's crate uses (`studio_kit_ports::git`),
//! over the one [`ConnectorService`] of the process.
//!
//! Published on the ClientHub beside the service, so a kit resolves it the
//! way a core gear resolves `sdk::Connectors`: per use, `None` (an `Err`)
//! before studio-connector has started or in an assembly without it.

use std::sync::Arc;

use async_trait::async_trait;
use studio_kit_ports::git::{
    GitConnection, GitConnections, GitSpace, GitSpaces, RepositoryFile, RepositoryFiles,
};
use studio_kit_ports::git_space::GitSpaceProvider;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::driver::{ConnectionAuth, ConnectorDriver};
use super::service::ConnectorService;

/// Publish `service` as a kit's [`GitConnections`] and [`RepositoryFiles`].
pub(super) fn publish(hub: &ClientHub, service: Arc<ConnectorService>) {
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
}

#[async_trait]
impl GitSpaces for ServiceSpaces {
    async fn space_of(&self, org: Uuid) -> anyhow::Result<Option<GitSpace>> {
        self.ready(org).await
    }

    async fn open_space(&self, org: Uuid) -> anyhow::Result<Box<dyn GitConnection>> {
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
