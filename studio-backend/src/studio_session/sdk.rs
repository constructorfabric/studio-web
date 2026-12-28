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

    async fn reach_control_token(
        &self,
        token: &str,
    ) -> Result<Option<(SessionIdentity, studio_kit_ports::reach::Reached)>, StudioSessionError>
    {
        let Some(identity) = self.service.resolve_control_token(token).await else {
            return Ok(None);
        };
        // The token is the credential: the session's tenant, reached by the
        // session itself (no person, no scopes), which is all a kit's gear
        // needs to be made itself there (`reach::as_gear`).
        let unprovable = |e: &dyn std::fmt::Display| {
            toolkit_canonical_errors::CanonicalError::internal(format!(
                "the session's tenant cannot be proven: {e}"
            ))
            .create()
        };
        let session = SecurityContext::builder()
            .subject_id(SESSION_SUBJECT)
            .subject_type("service")
            .subject_tenant_id(identity.tenant_id)
            .build()
            .map_err(|e| unprovable(&e))?;
        let reached = studio_kit_ports::reach::Reached::vouch(
            crate::org_scope::voucher(),
            &session,
            identity.tenant_id,
        )
        .map_err(|e| unprovable(&e))?;
        Ok(Some((identity, reached)))
    }
}

/// The subject a session's own proof is made for
/// ([`StudioSessionDiscoveryClientV1::reach_control_token`]): the session as
/// the core runs it, not any person.
const SESSION_SUBJECT: Uuid = Uuid::from_u128(0x5e55_1000_0000_4000_8000_0000_0000_0001);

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

/// What a session must be told of the code it opens that only a kit knows
/// (the vendor's import revision, #1320); absent, a session is told nothing.
pub use studio_kit_ports::session::SessionCodeOrigin;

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

    /// Take `projects` away from a person whose access there was taken away
    /// or narrowed (#1311): their own sessions end (a session whose owner is
    /// one of `subjects`, the person and each of their sign-ins); on every
    /// shared one only they are disconnected, and refused back, through the
    /// IDE proxy, the session running on for everybody else. The caller was
    /// authorized for the change. Provided as ending nothing.
    async fn end_sessions_reached_by(
        &self,
        subjects: &[String],
        projects: &[Uuid],
    ) -> anyhow::Result<SessionsEnded> {
        let _ = (subjects, projects);
        Ok(SessionsEnded::default())
    }
}

/// What a change of access did to sessions: how many of the person's own
/// it ended, and how many shared ones it cut them off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionsEnded {
    /// The person's own sessions.
    pub own: usize,
    /// Shared sessions of the projects concerned the person was cut off:
    /// their connections closed, the session left running for the others.
    pub shared: usize,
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

    async fn end_sessions_reached_by(
        &self,
        subjects: &[String],
        projects: &[Uuid],
    ) -> anyhow::Result<SessionsEnded> {
        self.service.end_reached_by(subjects, projects).await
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
