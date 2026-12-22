//! Reconcile current host state on every attempt. Webhook fields are hints.
//! Use queue backoff between CI, BuildKit and deploy, never hold a queue
//! partition waiting for a task queued behind this one.
use super::*;

use anyhow::{Context, ensure};
use studio_kit_ports::{
    ci::{PREVIEW_TASK, PreviewEvent},
    tasks::{TaskContext, TaskHandler, TaskOutcome},
};

pub(crate) struct ReviewPreview;

#[async_trait::async_trait]
impl TaskHandler for ReviewPreview {
    fn task_type(&self) -> &'static str {
        PREVIEW_TASK
    }
    fn max_attempts(&self) -> i16 {
        40
    }
    async fn run(&self, ctx: &TaskContext) -> TaskOutcome {
        let Some(service) = crate::images_sink::service() else {
            return TaskOutcome::Retry("delivery unavailable".into());
        };
        let event: PreviewEvent = match serde_json::from_value(ctx.payload.clone()) {
            Ok(e) => e,
            Err(e) => return TaskOutcome::Failed(e.to_string()),
        };
        match service.review_preview(ctx, event).await {
            Ok(Some(note)) => TaskOutcome::done(note),
            Ok(None) => TaskOutcome::Retry(
                "Waiting for build, deployment or previous preview removal".into(),
            ),
            Err(e) => TaskOutcome::Retry(format!("{e:#}")),
        }
    }
}
fn preview_key(repo: &str, n: i64) -> String {
    let hash = hex::encode(Sha256::digest(format!("{}#{n}", repo.to_lowercase())));
    format!("pr-{}", &hash[..14])
}
fn refused(r: Refusal) -> anyhow::Error {
    anyhow::anyhow!(r.line())
}
impl EnvironmentService {
    async fn review_preview(
        &self,
        task: &TaskContext,
        event: PreviewEvent,
    ) -> anyhow::Result<Option<String>> {
        let PreviewEvent {
            org,
            project,
            repo,
            number,
            connection,
        } = event;
        let within = crate::build::run_reached(&self.hub, task, org).await?;
        let ctx = &task.security;
        ensure!(
            self.organization_of_project(ctx, project)
                .await
                .map_err(refused)?
                == org,
            "wrong preview organization"
        );
        let provider = self
            .hub
            .get::<dyn studio_kit_ports::git_space::GitSpaceProvider>()
            .map_err(|_| anyhow::anyhow!("Git space unavailable"))?;
        let space = provider
            .space_of(org)
            .await?
            .context("Git space unavailable")?;
        ensure!(
            space.connection_id == connection
                && repo
                    .split_once('/')
                    .is_some_and(|(o, _)| o.eq_ignore_ascii_case(&space.owner)),
            "unexpected preview source"
        );
        let (host, auth) = crate::ci::open(&self.hub, ctx, org, connection).await?;
        let pr = host.pull(&auth, &repo, number).await?;
        let name = preview_key(&repo, number);
        let history = self
            .deployments(ctx, org, Some(project), None)
            .await
            .map_err(refused)?;
        let existing = history
            .iter()
            .find(|d| d.is_live_preview() && d.preview.as_ref().is_some_and(|p| p.name == name));
        if let Some(old) = existing {
            if !pr.open || !pr.local || old.commit.as_ref() != Some(&pr.sha) {
                self.remove_preview(ctx, project, old.id)
                    .await
                    .map_err(refused)?;
                return Ok(if pr.open && pr.local {
                    None
                } else {
                    Some("Preview removal scheduled".into())
                });
            }
            return match old.state {
                DeploymentState::Succeeded => {
                    let url = format!(
                        "https://{}",
                        old.preview
                            .as_ref()
                            .and_then(|p| p.host.as_deref())
                            .context("no preview host")?
                    );
                    host.status(&auth, &repo, &pr.sha, "success", Some(&url))
                        .await?;
                    host.link(&auth, &repo, number, &url).await?;
                    Ok(Some(url))
                }
                DeploymentState::Failed
                | DeploymentState::Cancelled
                | DeploymentState::Declined => Ok(Some("Preview did not deploy".into())),
                _ => Ok(None),
            };
        }
        if !pr.open || !pr.local {
            return Ok(Some("No local open request".into()));
        }
        let row = self
            .store
            .load::<BindingList>(&within, project, BINDINGS_METADATA_TYPE)
            .await?
            .0;
        let ci = match row.build_configuration.build_on.as_ref() {
            Some(p) => p.kind == "ci",
            None => self.build_on_default(ctx, project).await == "ci",
        };
        let Some(env) = row
            .build_configuration
            .publish_to
            .as_ref()
            .and_then(|p| p.environment_id)
            .filter(|_| ci)
        else {
            return Ok(Some("No configured CI publish environment".into()));
        };
        let target = self
            .hub
            .get::<dyn studio_kit_ports::project::ProjectRepository>()
            .map_err(|_| anyhow::anyhow!("repository unavailable"))?
            .repository(ctx, &project.to_string())
            .await?;
        if target.connection_id != Some(connection) || !target.repo.eq_ignore_ascii_case(&repo) {
            return Ok(Some("Not the project home repository".into()));
        }
        let environment = self
            .project_environment(ctx, org, project, env)
            .await
            .map_err(refused)?;
        let previewable = !environment.protected
            && environment
                .previews
                .as_ref()
                .is_some_and(|s| !s.domain.is_empty());
        let profile = row
            .items
            .iter()
            .find(|b| b.environment_id == env)
            .context("missing CI environment binding")?
            .profile
            .clone();
        let Some(run) = row.ci_runs.iter().find(|r| {
            r.connection == connection
                && r.proposal.repo.eq_ignore_ascii_case(&repo)
                && r.sha == pr.sha
        }) else {
            ensure!(
                host.resolve(&auth, &repo, &pr.branch).await? == pr.sha,
                "head moved"
            );
            host.status(&auth, &repo, &pr.sha, "pending", None).await?;
            self.request_build(
                ctx,
                project,
                env,
                &profile,
                None,
                Some(pr.branch),
                &Default::default(),
                false,
                false,
            )
            .await
            .map_err(refused)?;
            return Ok(None);
        };
        let record = crate::build_records::OrgBuilds::of(&self.hub, org)?
            .build(ctx, &project.to_string(), &run.build)
            .await?
            .context("build not recorded yet")?;
        if record.status == "running" {
            return Ok(None);
        }
        if record.status != "passed" || record.commit.as_ref() != Some(&pr.sha) {
            host.status(&auth, &repo, &pr.sha, "failure", None).await?;
            return Ok(Some("Build did not prove this revision".into()));
        }
        let current = host.pull(&auth, &repo, number).await?;
        if !current.open || !current.local || current.sha != pr.sha {
            return Ok(None);
        }
        host.status(&auth, &repo, &pr.sha, "success", None).await?;
        if !previewable {
            return Ok(Some("Build passed, no preview environment".into()));
        }
        self.request_deploy(
            ctx,
            project,
            DeployRequest {
                environment_id: env,
                profile,
                product: run.proposal.product.clone(),
                commit: Some(pr.sha),
                lock_hash: None,
                build: Some(run.build.clone()),
                images: Vec::new(),
                chart: None,
                chart_ref: None,
                chart_version: None,
                action: DeploymentAction::Install,
                redeploy_of: None,
                preview: Some(PreviewAsk {
                    name: Some(name),
                    ttl_hours: None,
                }),
                components: Vec::new(),
            },
        )
        .await
        .map_err(refused)?;
        Ok(None)
    }
}
#[test]
fn preview_key_is_stable_and_separates_repositories() {
    assert_eq!(preview_key("a/b", 42), preview_key("A/B", 42));
    assert_ne!(preview_key("a/b", 42), preview_key("a/c", 42));
    assert_ne!(preview_key("a/b", 42), preview_key("a/b", 43));
    assert!(model::preview_name(Some(&preview_key("a/b", i64::MAX)), Uuid::nil()).is_ok());
}
