//! The Git space service as the core's port: its answers in the port's
//! host-neutral words, its refusals as the port's.

use std::sync::Arc;

use async_trait::async_trait;
use studio_kit_ports::git::GitSpace;
use studio_kit_ports::git_space::{
    GitSpaceProvider, SpaceDecision, SpaceInstallation, SpaceProgress, SpaceRefusal, SpaceRequest,
    SpaceSettings, SpaceStatus,
};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::model::{GitSpaceRequest, Progress, Refusal};
use super::service::{Denied, GitSpaceService, SettingsView, Status};

/// Organizations' Git spaces on the installation's Gitea.
pub struct GiteaSpaces(pub Arc<GitSpaceService>);

pub(super) fn progress(p: &Progress) -> SpaceProgress {
    SpaceProgress {
        owner: p.gitea_org.clone(),
        account: p.service_user.clone(),
        team_id: p.team_id,
        member_added: p.member_added,
        connection_id: p.connection_id,
    }
}

pub(super) fn request(r: &GitSpaceRequest) -> SpaceRequest {
    SpaceRequest {
        organization_id: r.organization_id,
        organization_name: r.organization_name.clone(),
        status: r.status.clone(),
        requested_by: r.requested_by.clone(),
        requested_at: r.requested_at.clone(),
        note: r.note.clone(),
        decided_by: r.decided_by.clone(),
        decided_at: r.decided_at.clone(),
        reason: r.reason.clone(),
        last_error: r.last_error.clone(),
        run_id: r.run_id,
        progress: progress(&r.progress),
        updated_at: r.updated_at.clone(),
    }
}

fn status(s: &Status) -> SpaceStatus {
    SpaceStatus {
        organization_id: s.organization_id,
        available: s.available,
        connected: s.connected,
        request: s.request.as_ref().map(request),
    }
}

fn settings(v: &SettingsView) -> SpaceSettings {
    SpaceSettings {
        installation: v.installation.as_ref().map(|i| SpaceInstallation {
            connection_id: i.connection_id,
            source: i.source.clone(),
            label: v.connection.as_ref().map(|c| c.label.clone()),
            base_url: v.connection.as_ref().map(|c| c.base_url.clone()),
            org: i.org.clone(),
            provisioner: i.provisioner,
            updated_at: i.updated_at.clone(),
        }),
        auto_approve: v.auto_approve,
    }
}

pub(super) fn refusal(d: Denied) -> SpaceRefusal {
    match d {
        Denied::PlatformAdminRequired => SpaceRefusal::PlatformAdminRequired,
        Denied::OwnerRequired => SpaceRefusal::OwnerRequired,
        Denied::NotFound => SpaceRefusal::NotFound,
        Denied::Refused(r @ (Refusal::NotFound | Refusal::NoRunnerSettings)) => {
            SpaceRefusal::RequestNotFound(r.message())
        }
        Denied::Refused(r @ Refusal::BadText(_)) => SpaceRefusal::Invalid(r.message()),
        Denied::Refused(r) => SpaceRefusal::Precondition {
            code: r.code().to_owned(),
            message: r.message(),
        },
        Denied::Unavailable(why) => SpaceRefusal::Failed(anyhow::anyhow!(why)),
        Denied::Failed(e) => SpaceRefusal::Failed(e),
    }
}

#[async_trait]
impl GitSpaceProvider for GiteaSpaces {
    fn ci_host(&self) -> Option<Box<dyn studio_kit_ports::ci::CiHost>> {
        Some(Box::new(crate::GiteaDriver::new(
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .ok()?,
        )))
    }
    async fn protection(
        &self,
        org: Uuid,
        connection: Uuid,
        repo: &str,
        approvals: Option<u32>,
    ) -> anyhow::Result<serde_json::Value> {
        self.0.protection(org, connection, repo, approvals).await
    }
    async fn ci_runner(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        action: studio_kit_ports::git_space::RunnerAction,
    ) -> Result<studio_kit_ports::git_space::RunnerStatus, SpaceRefusal> {
        self.0.ci_runner(ctx, org, action).await.map_err(refusal)
    }
    fn kit(&self) -> &str {
        super::super::KIT
    }

    fn provider(&self) -> &str {
        super::service::PROVIDER
    }

    async fn status(&self, ctx: &SecurityContext, org: Uuid) -> Result<SpaceStatus, SpaceRefusal> {
        self.0
            .status(ctx, org)
            .await
            .map(|s| status(&s))
            .map_err(refusal)
    }

    async fn request(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        note: Option<&str>,
    ) -> Result<SpaceRequest, SpaceRefusal> {
        self.0
            .request(ctx, org, note)
            .await
            .map(|r| request(&r))
            .map_err(refusal)
    }

    async fn requests(
        &self,
        ctx: &SecurityContext,
        status: Option<&str>,
    ) -> Result<Vec<SpaceRequest>, SpaceRefusal> {
        self.0
            .list(ctx, status)
            .await
            .map(|items| items.iter().map(request).collect())
            .map_err(refusal)
    }

    async fn decide(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        decision: SpaceDecision,
    ) -> Result<SpaceRequest, SpaceRefusal> {
        match decision {
            SpaceDecision::Approve => self.0.approve(ctx, org).await,
            SpaceDecision::Reject { reason } => self.0.reject(ctx, org, reason.as_deref()).await,
        }
        .map(|r| request(&r))
        .map_err(refusal)
    }

    async fn settings(&self, ctx: &SecurityContext) -> Result<SpaceSettings, SpaceRefusal> {
        self.0
            .settings(ctx)
            .await
            .map(|v| settings(&v))
            .map_err(refusal)
    }

    async fn set_settings(
        &self,
        ctx: &SecurityContext,
        installation_connection_id: Option<Uuid>,
        auto_approve: bool,
    ) -> Result<SpaceSettings, SpaceRefusal> {
        self.0
            .set_settings(ctx, installation_connection_id, auto_approve)
            .await
            .map(|v| settings(&v))
            .map_err(refusal)
    }

    async fn space_of(&self, org: Uuid) -> anyhow::Result<Option<GitSpace>> {
        Ok(self
            .0
            .ready_space(org)
            .await?
            .map(|(connection_id, owner)| GitSpace {
                connection_id,
                owner,
            }))
    }

    async fn person_token(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        session: Uuid,
    ) -> anyhow::Result<Option<String>> {
        self.0.person_token(reached, session).await
    }

    async fn end_session_tokens(&self, person: Uuid, session: Uuid) -> anyhow::Result<()> {
        self.0.end_session_tokens(person, session).await
    }

    async fn admit_to_project(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project: Uuid,
        repositories: &[String],
    ) -> anyhow::Result<()> {
        self.0
            .admit_to_project(reached, project, repositories)
            .await
    }

    async fn leave_projects(&self, person: Uuid, projects: &[Uuid]) -> anyhow::Result<()> {
        self.0.leave_projects(person, projects).await
    }

    async fn person_of(&self, _org: Uuid, account: i64) -> anyhow::Result<Option<Uuid>> {
        self.0.person_of(account).await
    }

    async fn forget_person(&self, org: Uuid, person: Uuid) -> anyhow::Result<()> {
        self.0.forget_person(org, person).await
    }
}
