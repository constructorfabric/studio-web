//! Reading the plan file from its repository, through the organization's
//! GitHub connection -- the same one the board is read through.

use std::sync::Arc;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use studio_kit_ports::git::RepositoryFiles;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::source::PlanFile;

/// A file's text and the blob it was.
#[derive(Clone, Debug, PartialEq)]
pub struct FileText {
    pub text: String,
    pub sha: Option<String>,
}

#[async_trait]
pub trait PlanReader: Send + Sync {
    async fn read(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        file: &PlanFile,
    ) -> Result<FileText>;

    /// Whether the connection the board is read through resolves in
    /// `tenant` and its token is readable -- asked before the board sync is
    /// queued, because that sync reads the board on its own time and treats
    /// a board it cannot read as one source of many, so it cannot refuse.
    async fn connection(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
    ) -> Result<()>;
}

pub struct GitHubPlanReader {
    hub: Arc<ClientHub>,
}

impl GitHubPlanReader {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self { hub }
    }

    /// The core's file read through a connection, resolved per use.
    fn files(&self) -> Result<Arc<dyn RepositoryFiles>> {
        self.hub.get::<dyn RepositoryFiles>().map_err(|_| {
            anyhow!("this deployment has no GitHub connector: upload the plan instead")
        })
    }
}

#[async_trait]
impl PlanReader for GitHubPlanReader {
    async fn connection(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
    ) -> Result<()> {
        self.files()?
            .check_connection(ctx, tenant, connection_id, "github")
            .await
            .map_err(|e| anyhow!("the board cannot be read: {e:#}"))
    }

    async fn read(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        file: &PlanFile,
    ) -> Result<FileText> {
        let found = self
            .files()?
            .read_file(
                ctx,
                tenant,
                connection_id,
                "github",
                &format!("{}/{}", file.owner, file.repo),
                file.git_ref.as_deref(),
                &file.path,
            )
            .await?
            .ok_or_else(|| {
                anyhow!(
                    "{} is not visible to this connection (no such file, or the token may not read that repository)",
                    file.display()
                )
            })?;
        Ok(FileText {
            text: found.text,
            sha: found.sha,
        })
    }
}
