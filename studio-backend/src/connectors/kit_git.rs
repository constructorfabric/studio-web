//! The Git-connections port a kit's crate uses (`studio_kit_ports::git`),
//! over the one [`ConnectorService`] of the process.
//!
//! Published on the ClientHub beside the service, so a kit resolves it the
//! way a core gear resolves `sdk::Connectors`: per use, `None` (an `Err`)
//! before studio-connector has started or in an assembly without it.

use std::sync::Arc;

use async_trait::async_trait;
use studio_kit_ports::connectors::{ConnectionCatalog, ConnectionInfo};
use studio_kit_ports::git::{GitConnection, GitConnections, GitSpace, GitSpaces};
use studio_kit_ports::git_space::GitSpaceProvider;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::driver::{ConnectionAuth, ConnectorDriver};
use super::service::ConnectorService;

/// Publish `service` as a kit's [`GitConnections`] and [`ConnectionCatalog`].
pub(super) fn publish(hub: &ClientHub, service: Arc<ConnectorService>) {
    hub.register::<dyn ConnectionCatalog>(Arc::new(ServiceCatalog(Arc::clone(&service))));
    hub.register::<dyn GitConnections>(Arc::new(ServiceGit(service)));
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
