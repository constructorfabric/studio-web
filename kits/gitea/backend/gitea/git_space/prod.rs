//! The Git space's ports over the real thing: the ledger as an
//! account-management metadata row on the platform's root, the catalogue
//! through the core's [`ConnectorService`], studio-user's answers about the
//! caller, and studio-tasks' queue.
//!
//! The kit's gear starts before studio-connector does, so the catalogue is
//! resolved from the ClientHub at each call, never held.

use std::sync::{Arc, OnceLock, Weak};

use account_management_sdk::UpsertMetadataRequest;
use anyhow::anyhow;
use async_trait::async_trait;
use gts::GtsTypeId;
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use tracing::warn;
use uuid::Uuid;

use super::model::{Installation, Ledger};
use super::service::{AdminAccess, Authority, Backing, ConnectionRef, GitSpaceService, Runner};
use super::{GIT_SPACES_METADATA_TYPE, PROVISIONER_SECRET_REF, task};
use crate::connectors::sdk::ownership::PLATFORM_ROOT_TENANT;
use crate::connectors::sdk::{Connection, ConnectorService, gear_context};

fn type_id() -> GtsTypeId {
    GtsTypeId::new(GIT_SPACES_METADATA_TYPE)
}

fn connection_ref(c: Connection) -> ConnectionRef {
    ConnectionRef {
        id: c.id,
        provider: c.provider,
        label: c.label,
        base_url: c.base_url,
    }
}

/// studio-connector's catalogue, resolved when used.
fn connectors(hub: &ClientHub) -> anyhow::Result<Arc<ConnectorService>> {
    hub.get::<ConnectorService>()
        .map_err(|_| anyhow!("studio-connector has not started: no connection catalogue"))
}

pub struct ServiceBacking(pub Arc<ClientHub>);

impl ServiceBacking {
    fn connectors(&self) -> anyhow::Result<Arc<ConnectorService>> {
        connectors(&self.0)
    }
}

#[async_trait]
impl Backing for ServiceBacking {
    async fn load(&self) -> anyhow::Result<(Ledger, Option<i64>)> {
        let ctx = gear_context(PLATFORM_ROOT_TENANT)?;
        match self
            .connectors()?
            .account_management()
            .get_metadata(&ctx, PLATFORM_ROOT_TENANT, type_id())
            .await
        {
            Ok(entry) => {
                let ledger = serde_json::from_value(entry.value)
                    .map_err(|e| anyhow!("the Git space ledger is unreadable: {e}"))?;
                Ok((ledger, Some(entry.version)))
            }
            Err(CanonicalError::NotFound { .. }) => Ok((Ledger::default(), None)),
            Err(e) => Err(anyhow!("cannot read the Git space ledger: {e}")),
        }
    }

    async fn save(&self, ledger: &Ledger, version: Option<i64>) -> anyhow::Result<()> {
        let ctx = gear_context(PLATFORM_ROOT_TENANT)?;
        let mut request = UpsertMetadataRequest::new(type_id(), serde_json::to_value(ledger)?);
        if let Some(v) = version {
            request = request.with_expected_version(v);
        }
        self.connectors()?
            .account_management()
            .upsert_metadata(&ctx, PLATFORM_ROOT_TENANT, request)
            .await
            .map(|_| ())
            .map_err(|e| anyhow!("cannot write the Git space ledger: {e}"))
    }

    async fn platform_connections(&self) -> anyhow::Result<Vec<ConnectionRef>> {
        Ok(self
            .connectors()?
            .platform_connections()
            .await?
            .into_iter()
            .map(connection_ref)
            .collect())
    }

    async fn admin_access(&self, installation: &Installation) -> anyhow::Result<AdminAccess> {
        let connectors = self.connectors()?;
        let (connection, auth) = connectors
            .platform_connection(installation.connection_id)
            .await?
            .ok_or_else(|| anyhow!("the installation Git connection is gone from the platform"))?;
        let token = if installation.provisioner {
            connectors
                .platform_secret(PROVISIONER_SECRET_REF)
                .await?
                .ok_or_else(|| {
                    anyhow!(
                        "the installation Git's provisioning token is not kept; restart to seed it"
                    )
                })?
        } else {
            auth.token
        };
        Ok(AdminAccess {
            base_url: connection.base_url,
            token,
        })
    }

    async fn organization_name(&self, org: Uuid) -> anyhow::Result<Option<String>> {
        match self
            .connectors()?
            .account_management()
            .get_tenant(&gear_context(org)?, org)
            .await
        {
            Ok(t) => Ok(Some(t.name)),
            Err(CanonicalError::NotFound { .. }) => Ok(None),
            Err(e) => Err(anyhow!("cannot read the organization: {e}")),
        }
    }

    async fn organization_connections(&self, org: Uuid) -> anyhow::Result<Vec<ConnectionRef>> {
        Ok(self
            .connectors()?
            .own_connections_of(org)
            .await?
            .into_iter()
            .map(connection_ref)
            .collect())
    }

    async fn create_organization_connection(
        &self,
        org: Uuid,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Uuid> {
        Ok(self
            .connectors()?
            .create_for_organization(org, super::service::PROVIDER, label, base_url, token)
            .await?
            .id)
    }
}

/// studio-user's answers, resolved when asked: it publishes them in its
/// `init`. Absent, nobody is anybody, and every guarded call is refused.
pub struct HubAuthority {
    pub hub: Arc<ClientHub>,
}

#[async_trait]
impl Authority for HubAuthority {
    async fn is_platform_admin(&self, ctx: &SecurityContext) -> bool {
        match self
            .hub
            .get_scoped::<dyn crate::user_profile::OrganizationReader>(&ClientScope::gts_id(
                crate::user_profile::IDENTITY_INSTANCE_ID,
            )) {
            Ok(reader) => reader
                .is_platform_admin(&ctx.subject_id().to_string())
                .await
                .unwrap_or(false),
            Err(_) => false,
        }
    }

    async fn owns(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        match self
            .hub
            .get_scoped::<dyn crate::user_profile::OrgAuthority>(&ClientScope::gts_id(
                crate::user_profile::IDENTITY_INSTANCE_ID,
            )) {
            Ok(authority) => authority.may_dispose(ctx, org).await,
            Err(_) => false,
        }
    }

    async fn reaches(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        match connectors(&self.hub) {
            Ok(c) => c.organization_of(ctx, org).await == Some(org),
            Err(_) => false,
        }
    }
}

/// Queues a `connector.git_space_provision` run; where studio-tasks has no
/// database, provisions in the background of this process instead.
pub struct QueueRunner {
    pub hub: Arc<ClientHub>,
    pub service: OnceLock<Weak<GitSpaceService>>,
}

#[async_trait]
impl Runner for QueueRunner {
    async fn start(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Option<Uuid>> {
        if let Ok(queue) = self
            .hub
            .get_scoped::<dyn crate::tasks::TaskQueue>(&ClientScope::gts_id(
                crate::tasks::TASK_QUEUE_INSTANCE_ID,
            ))
        {
            let partition = org.to_string();
            let run = queue
                .enqueue(
                    ctx,
                    crate::tasks::sdk::NewRun {
                        tenant: org,
                        task_type: task::TASK_TYPE,
                        payload: serde_json::json!({ "organization_id": org }),
                        partition_key: Some(&partition),
                        idempotency_key: None,
                        coalesce_queued: true,
                        notify_workspace_id: None,
                    },
                )
                .await?;
            return Ok(Some(run));
        }
        let service = self
            .service
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| anyhow!("the Git space service is not ready"))?;
        tokio::spawn(async move {
            if let Err(e) = service.provision(org).await {
                warn!(organization = %org, "studio-connector: Git space provisioning failed: {e:#}");
            }
        });
        Ok(None)
    }
}
