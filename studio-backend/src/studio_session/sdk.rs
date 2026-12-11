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

/// Error returned by discovery lookups.
pub type StudioSessionError = toolkit_canonical_errors::CanonicalError;

/// The internal IDE control endpoint for one live session (ADR-0022).
#[derive(Debug, Clone)]
pub struct IdeControlEndpoint {
    /// The studio-session id backing this endpoint.
    pub session_id: Uuid,
    /// Base URL studio-backend dials, e.g. `http://127.0.0.1:41007`.
    pub base_url: String,
    /// Per-session S2S token to present on the runtime's control header.
    pub token: String,
    /// The IDE the session runs (ADR-0080): the control path under
    /// `base_url`, the header `token` goes on, and what it can be asked.
    pub runtime: &'static crate::ide_runtime::IdeRuntime,
}

/// Trusted session coordinates recovered from a per-session S2S control
/// token. The token is the credential (256 random bits, minted per session),
/// so this is the primitive the bridge's event ingress uses to MINT a
/// tenant-scoped identity instead of trusting the forwarded request body.
#[derive(Debug, Clone, Copy)]
pub struct SessionIdentity {
    pub session_id: Uuid,
    pub tenant_id: Uuid,
    pub workspace_id: Uuid,
    /// The session's IDE runtime id (ADR-0080); `None` for a desktop lease,
    /// which is the desktop app's, and for a runtime this build lacks.
    pub ide: Option<&'static str>,
}

/// Object-safe discovery client (version 1): resolve a workspace to its live
/// session's IDE control endpoint under the caller's identity.
#[async_trait]
pub trait StudioSessionDiscoveryClientV1: Send + Sync {
    /// Resolve the IDE control endpoint for the caller's live session on
    /// `workspace_id`. `Ok(None)` when the bridge is disabled or there is no
    /// live session for that `(tenant, workspace)`.
    async fn resolve_ide_control(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Result<Option<IdeControlEndpoint>, StudioSessionError>;

    /// Reverse-resolve a per-session S2S control token to its owning session's
    /// trusted coordinates. Unauthenticated by design — the token IS the
    /// credential. `Ok(None)` when no live session carries that token
    /// (rotated, stopped, forged, or the bridge is disabled).
    async fn resolve_control_token(
        &self,
        token: &str,
    ) -> Result<Option<SessionIdentity>, StudioSessionError>;
}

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
/// model gateway with an allow-list: `ANTHROPIC_MODEL=…`,
/// `STUDIO_CODEX_MODEL=…`. Contributed by the kit that proxies model calls;
/// absent, a session sets none. Only names, never a key.
#[async_trait]
pub trait SessionModelNames: Send + Sync {
    async fn model_env(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Vec<String>;
}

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

/// The desktop sessions (ADR-0027 §4–5), for the bridge: a desktop posts its
/// events, and the portal sends it commands, under the member's own token and
/// the lease's id — no S2S token exists for a session the backend never
/// launched. Registered whether or not container sessions are enabled, since a
/// lease needs no driver.
#[async_trait]
pub trait DesktopSessionsClientV1: Send + Sync {
    /// The trusted coordinates of the live desktop session `id`, when the
    /// caller holds it. `None` for an ended lease and for somebody else's.
    async fn resolve_own_desktop_session(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
    ) -> Option<SessionIdentity>;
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
