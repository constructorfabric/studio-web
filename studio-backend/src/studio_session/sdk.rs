//! studio-session SDK — the in-process discovery contract for the IDE
//! backend bridge (ADR-0022, ADR-0080).
//!
//! The IDE bridge gear consumes [`StudioSessionDiscoveryClientV1`] from
//! `ClientHub` to turn a workspace into a dial-able IDE control endpoint +
//! per-session S2S token, with the session's IDE runtime (its path, its token
//! header, what it can do). Registered unconditionally by the studio-session
//! gear; dormant (resolves to `None`) unless `ide_control_enabled`.

// Consumed only by the opt-in bridge gear; until a live caller (the
// portal REST slice) drives it, this reads as dead code under `-D warnings`.
#![allow(dead_code)]

use std::sync::Arc;

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::service::SessionService;

// The discovery contract is the IDE port's (`studio_kit_ports::ide`), which
// the IDE kit's crate names; re-exported here, where the core always named it.
pub use studio_kit_ports::ide::{
    DesktopSessionsClientV1, IdeControlEndpoint, SessionIdentity, StudioSessionDiscoveryClientV1,
    StudioSessionError,
};

/// In-process implementation backed by the live [`SessionService`] registry.
pub struct StudioSessionDiscoveryLocalClient {
    service: Arc<SessionService>,
}

impl StudioSessionDiscoveryLocalClient {
    pub fn new(service: Arc<SessionService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl StudioSessionDiscoveryClientV1 for StudioSessionDiscoveryLocalClient {
    async fn resolve_ide_control(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Result<Option<IdeControlEndpoint>, StudioSessionError> {
        Ok(self.service.control_endpoint(ctx, workspace_id).await)
    }

    async fn resolve_control_token(
        &self,
        token: &str,
    ) -> Result<Option<SessionIdentity>, StudioSessionError> {
        Ok(self.service.resolve_control_token(token).await)
    }
}

/// The model names a session's agents ask for when their calls go out on a
/// model gateway with an allow-list: the model-provider port's
/// (`studio_kit_ports::models`), contributed by the kit that proxies model
/// calls; absent, a session sets none.
pub use studio_kit_ports::models::SessionModelNames;

/// Where a session's agents reach their models (the model proxy's route on
/// the session's workspace): the model-provider port's
/// (`studio_kit_ports::models`), contributed by the kit that proxies model
/// calls; absent, a session names no model route.
pub use studio_kit_ports::models::SessionEnv;

/// The sessions of a project that is being deleted, for studio-organizations:
/// every IDE session of it ends before its tenant goes, so nothing keeps
/// running — and keeps a clone of its repositories — in a project nobody can
/// reach any more. Registered only where container sessions run; absent, there
/// is nothing to end.
#[async_trait]
pub trait ProjectSessionsClientV1: Send + Sync {
    /// End every session of `project_id`, whoever it is for. The caller has
    /// already been authorized for the project's deletion. Answers how many.
    async fn end_project_sessions(&self, project_id: Uuid) -> anyhow::Result<usize>;
}

/// In-process implementation over the live [`SessionService`].
pub struct ProjectSessionsLocalClient {
    service: Arc<SessionService>,
}

impl ProjectSessionsLocalClient {
    pub fn new(service: Arc<SessionService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl ProjectSessionsClientV1 for ProjectSessionsLocalClient {
    async fn end_project_sessions(&self, project_id: Uuid) -> anyhow::Result<usize> {
        self.service.end_all_of(project_id).await
    }
}

/// In-process implementation over the gear's lease registry.
pub struct DesktopSessionsLocalClient {
    leases: Arc<super::desktop::DesktopLeases>,
}

impl DesktopSessionsLocalClient {
    pub fn new(leases: Arc<super::desktop::DesktopLeases>) -> Self {
        Self { leases }
    }
}

#[async_trait]
impl DesktopSessionsClientV1 for DesktopSessionsLocalClient {
    async fn resolve_own_desktop_session(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
    ) -> Option<SessionIdentity> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.leases
            .held_by(
                now,
                id,
                &ctx.subject_id().to_string(),
                ctx.subject_tenant_id(),
            )
            .map(|lease| SessionIdentity {
                session_id: lease.id,
                tenant_id: lease.tenant_id,
                workspace_id: lease.workspace_id,
                ide: None,
            })
    }
}

pub(crate) use super::access::{TenantMembership, WorkspaceAccess};
pub(crate) use super::config::StudioSessionConfig;
