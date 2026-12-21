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
use studio_kit_ports::git::{
    GitConnection, GitConnections, GitSpace, GitSpaces, RepositoryFile, RepositoryFiles,
};
use studio_kit_ports::git_space::{
    CatalogueConnection, GitSpaceProvider, LEDGER_TYPE, PROVISIONER_SECRET_REF, SpaceCatalogue,
};
use studio_kit_ports::reach::Reached;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use account_management_sdk::UpsertMetadataRequest;
use gts::GtsTypeId;
use toolkit_canonical_errors::CanonicalError;

use super::driver::{ConnectionAuth, ConnectorDriver};
use super::ownership::PLATFORM_ROOT_TENANT;
use super::service::ConnectorService;

/// Publish `service` as a kit's [`GitConnections`], [`RepositoryFiles`] and
/// [`ConnectionCatalog`].
pub(super) fn publish(hub: &ClientHub, service: Arc<ConnectorService>) {
    hub.register::<dyn ConnectionCatalog>(Arc::new(ServiceCatalog(Arc::clone(&service))));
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
        crate::organizations::vendor::admits(self.service.account_management(), reached, org).await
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
/// ledger, one platform secret; the platform's connections of the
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
