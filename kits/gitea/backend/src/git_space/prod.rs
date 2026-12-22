//! The Git space's ports over the real thing: the ledger (an
//! account-management metadata row on the platform's root) and the
//! connections through the core's catalogue
//! (`studio_kit_ports::git_space::SpaceCatalogue`), studio-user's answers
//! about the caller (`studio_kit_ports::org::OrgAuthority`), the core's
//! proof that the caller reaches an organization
//! (`studio_kit_ports::reach`), and studio-tasks' queue
//! (`studio_kit_ports::tasks::TaskQueue`).
//!
//! The kit's gear starts before studio-connector does, so the catalogue is
//! resolved from the ClientHub at each call, never held.

use std::sync::{Arc, OnceLock, Weak};

use anyhow::anyhow;
use async_trait::async_trait;
use studio_kit_ports::git_space::{CatalogueConnection, SpaceCatalogue};
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use studio_kit_ports::reach::Reached;
use studio_kit_ports::tasks::{NewRun, TASK_QUEUE_INSTANCE_ID, TaskQueue};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use tracing::warn;
use uuid::Uuid;

use super::model::{Installation, Ledger};
use super::service::{AdminAccess, Authority, Backing, ConnectionRef, GitSpaceService, Runner};
use super::task;

fn connection_ref(c: CatalogueConnection) -> ConnectionRef {
    ConnectionRef {
        id: c.id,
        provider: c.provider,
        label: c.label,
        base_url: c.base_url,
    }
}

/// studio-connector's catalogue, resolved when used.
pub fn catalogue(hub: &ClientHub) -> anyhow::Result<Arc<dyn SpaceCatalogue>> {
    hub.get::<dyn SpaceCatalogue>()
        .map_err(|_| anyhow!("studio-connector has not started: no connection catalogue"))
}

pub struct ServiceBacking(pub Arc<ClientHub>);

impl ServiceBacking {
    fn catalogue(&self) -> anyhow::Result<Arc<dyn SpaceCatalogue>> {
        catalogue(&self.0)
    }
}

#[async_trait]
impl Backing for ServiceBacking {
    async fn keep_runner_registration(&self, org: &Reached, token: &str) -> anyhow::Result<()> {
        self.catalogue()?.keep_runner_registration(org, token).await
    }
    async fn runner_cluster_token(&self) -> anyhow::Result<Option<String>> {
        self.catalogue()?.runner_cluster_token().await
    }
    async fn keep_runner_cluster_token(&self, value: Option<&str>) -> anyhow::Result<()> {
        self.catalogue()?.keep_runner_cluster_token(value).await
    }
    async fn reconcile_hook(
        &self,
        reached: &Reached,
        admin: &super::gitea_admin::GiteaAdmin,
        org: &str,
    ) -> anyhow::Result<()> {
        let Ok(root) = std::env::var("STUDIO_GIT_HOOK_BASE_URL") else {
            return Ok(());
        };
        let root = root.trim_end_matches('/');
        anyhow::ensure!(
            root.starts_with("https://"),
            "Git hook base URL requires HTTPS"
        );
        let url = format!(
            "{root}/studio-connector/v1/git-space/events?organization_id={}",
            reached.tenant()
        );
        let secret = self.catalogue()?.hook_secret(reached).await?;
        admin.ensure_hook(org, &url, &secret).await
    }
    async fn load(&self) -> anyhow::Result<(Ledger, Option<i64>)> {
        match self
            .catalogue()?
            .ledger()
            .await
            .map_err(|e| anyhow!("cannot read the Git space ledger: {e:#}"))?
        {
            Some((value, version)) => {
                let ledger = serde_json::from_value(value)
                    .map_err(|e| anyhow!("the Git space ledger is unreadable: {e}"))?;
                Ok((ledger, Some(version)))
            }
            None => Ok((Ledger::default(), None)),
        }
    }

    async fn save(&self, ledger: &Ledger, version: Option<i64>) -> anyhow::Result<()> {
        self.catalogue()?
            .keep_ledger(serde_json::to_value(ledger)?, version)
            .await
            .map_err(|e| anyhow!("cannot write the Git space ledger: {e:#}"))
    }

    async fn platform_connections(&self) -> anyhow::Result<Vec<ConnectionRef>> {
        Ok(self
            .catalogue()?
            .platform_connections()
            .await?
            .into_iter()
            .map(connection_ref)
            .collect())
    }

    async fn admin_access(&self, installation: &Installation) -> anyhow::Result<AdminAccess> {
        let catalogue = self.catalogue()?;
        let (connection, connection_token) = catalogue
            .platform_connection(installation.connection_id)
            .await?
            .ok_or_else(|| anyhow!("the installation Git connection is gone from the platform"))?;
        let token = if installation.provisioner {
            catalogue.provisioner_secret().await?.ok_or_else(|| {
                anyhow!("the installation Git's provisioning token is not kept; restart to seed it")
            })?
        } else {
            connection_token
        };
        Ok(AdminAccess {
            base_url: connection.base_url,
            token,
        })
    }

    async fn organization_name(&self, reached: &Reached) -> anyhow::Result<Option<String>> {
        self.catalogue()?.organization_name(reached).await
    }

    async fn organization_connections(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Vec<ConnectionRef>> {
        Ok(self
            .catalogue()?
            .organization_connections(reached)
            .await?
            .into_iter()
            .map(connection_ref)
            .collect())
    }

    async fn create_organization_connection(
        &self,
        reached: &Reached,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Uuid> {
        self.catalogue()?
            .create_organization_connection(reached, label, base_url, token)
            .await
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
        match self.authority() {
            Some(authority) => authority.may_administer_platform(ctx).await,
            None => false,
        }
    }

    async fn owns(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        match self.authority() {
            Some(authority) => authority.may_dispose(ctx, org).await,
            None => false,
        }
    }

    async fn reach(&self, ctx: &SecurityContext, org: Uuid) -> Option<Reached> {
        // The organization itself, never one a workspace or project hangs
        // under: the proof is the core's (`studio_kit_ports::reach`).
        studio_kit_ports::reach::reach_organization_of(&self.hub, ctx, org)
            .await
            .ok()
            .filter(|r| r.tenant() == org)
    }
}

impl HubAuthority {
    /// studio-user's authority (the organization port's `OrgAuthority`).
    fn authority(&self) -> Option<Arc<dyn OrgAuthority>> {
        self.hub
            .get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
            .ok()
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
    async fn start(&self, reached: &Reached) -> anyhow::Result<Option<Uuid>> {
        let org = reached.tenant();
        if let Ok(queue) = self
            .hub
            .get_scoped::<dyn TaskQueue>(&ClientScope::gts_id(TASK_QUEUE_INSTANCE_ID))
        {
            let partition = org.to_string();
            let run = queue
                .enqueue(
                    reached,
                    NewRun {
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
        let reached = reached.clone();
        tokio::spawn(async move {
            if let Err(e) = service.provision(&reached).await {
                warn!(organization = %org, "studio-connector: Git space provisioning failed: {e:#}");
            }
        });
        Ok(None)
    }
}
