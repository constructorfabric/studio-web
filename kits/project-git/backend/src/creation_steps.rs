//! The Project Git kit's step of a project's creation (the core's project
//! creation port, ADR-0079 §4 and Amendment 4): the `repository` step, a
//! repository made through the organization's connection or an existing one
//! attached, recorded as the project's source marked `gears_here`.
//!
//! It was the Product kit's until 2026-12-28. It moved here so a project is
//! created with a new repository in every edition that has Git, the
//! Glasshouse edition among them, which has no Product. What it hands the
//! steps after it, a [`MadeRepo`], is the port's: the Product kit's
//! `scaffold` writes its starter gear into it, as before.
//!
//! Everything it does goes through the core's ports, on the core's proof of
//! the organization the project is created in ([`Reached`]): the connection
//! is checked and the repository made through `repositories::Repositories`,
//! the connection's host read through `git::GitConnections`, and the
//! project's config written through `sources`.

use async_trait::async_trait;
use serde_json::{Value, json};
use studio_kit_ports::creation::{
    CreationStep, CreationStepRun, MadeRepo, Plan, RepositoryPlan, StepDone, StepError, retry,
};
use studio_kit_ports::project::RepositoryTarget;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::repositories::Repositories;
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use account_management_sdk::AccountManagementClient;

inventory::submit! {
    CreationStep {
        gear: "studio-git",
        key: "repository",
        step: &RepositoryStep,
    }
}

/// The provider a project's repository is made on and its ownership checked
/// for, as the step always named it.
const PROVIDER: &str = "github";

pub(crate) struct RepositoryStep;

#[async_trait]
impl CreationStepRun for RepositoryStep {
    async fn run(
        &self,
        hub: &ClientHub,
        plan: &Plan,
        org: &Reached,
        _repo: Option<&MadeRepo>,
    ) -> Result<StepDone, StepError> {
        let Some(r) = plan.repository.as_ref() else {
            return Err(StepError::Fail("the plan names no repository".to_string()));
        };
        let repos = hub
            .get::<dyn Repositories>()
            .map_err(|_| StepError::Fail("connectors service unavailable".to_string()))?;
        let am = hub
            .get::<dyn AccountManagementClient>()
            .map_err(|_| StepError::Fail("account management is unavailable".to_string()))?;
        let project = ProjectRepository {
            hub,
            repos: repos.as_ref(),
            am: am.as_ref(),
            org,
            project: plan.project_id,
        };
        let made_from = |t: RepositoryTarget, clone_url: Option<String>| MadeRepo {
            clone_url: clone_url.unwrap_or_else(|| format!("https://github.com/{}", t.repo)),
            full_name: t.repo,
            default_branch: t.base_branch,
            connection_id: r.connection_id,
            holder: r.holder,
        };
        // A repository an earlier attempt recorded is the one.
        if let Some(t) = project.recorded().await {
            return Ok(StepDone::Repository(made_from(t, None)));
        }
        if r.mode == "existing" {
            let target = existing_target(r);
            project
                .attach(&target)
                .await
                .map_err(|e| retry("the repository could not be attached", e))?;
            return Ok(StepDone::Repository(made_from(target, r.clone_url.clone())));
        }
        project
            .create(r)
            .await
            .map(StepDone::Repository)
            .map_err(|e| retry("the repository could not be created", e))
    }
}

/// An existing repository the plan names, as a target in the plan's holder.
fn existing_target(r: &RepositoryPlan) -> RepositoryTarget {
    RepositoryTarget {
        tenant: r.holder,
        connection_id: Some(r.connection_id),
        repo: r.full_path.clone().unwrap_or_default(),
        base_branch: r
            .default_branch
            .clone()
            .unwrap_or_else(|| "main".to_string()),
    }
}

/// The project being created, as far as its repository goes.
struct ProjectRepository<'a> {
    hub: &'a ClientHub,
    repos: &'a dyn Repositories,
    am: &'a dyn AccountManagementClient,
    org: &'a Reached,
    project: Uuid,
}

impl ProjectRepository<'_> {
    /// The source marked `gears_here`, when one is recorded and its
    /// connection is found.
    async fn recorded(&self) -> Option<RepositoryTarget> {
        let sources = studio_kit_ports::sources::read(self.am, self.org.acting(), self.project)
            .await
            .unwrap_or_default();
        let source = studio_kit_ports::source_roles::gears_source(&sources)?.clone();
        let connection_id = source.connection_id?;
        let tenant = self
            .repos
            .locate(self.org, self.project, connection_id)
            .await?;
        Some(RepositoryTarget {
            tenant,
            connection_id: Some(connection_id),
            repo: source.full_path,
            base_branch: source
                .branch
                .filter(|b| !b.trim().is_empty())
                .unwrap_or_else(|| "main".to_owned()),
        })
    }

    /// Refuse a write through a connection the organization does not own:
    /// one held by the platform's root or another organization, which a
    /// project sees because connections are inherited downwards
    /// (`cpt-studio-constraint-connector-own-connections`).
    async fn ensure_owned(&self, tenant: Uuid, connection_id: Option<Uuid>) -> anyhow::Result<()> {
        if let Err(refused) = self
            .repos
            .ensure_owned(self.org, tenant, connection_id, PROVIDER)
            .await
        {
            let scope = self.org.tenant();
            tracing::warn!(%scope, %tenant, holder = %refused.holder, "studio-git: a project's repository through a connection the organization does not own is refused");
            return Err(refused.into());
        }
        Ok(())
    }

    /// Record an existing repository as the source marked `gears_here`.
    async fn attach(&self, target: &RepositoryTarget) -> anyhow::Result<()> {
        self.ensure_owned(target.tenant, target.connection_id)
            .await?;
        self.mark_gears_here(target).await
    }

    /// Make a new repository through the plan's connection and record it.
    async fn create(&self, r: &RepositoryPlan) -> anyhow::Result<MadeRepo> {
        // Not through a connection the organization only inherits: the
        // repository would be created with the platform's rights, and every
        // later write to it would go through the same token.
        self.ensure_owned(r.holder, Some(r.connection_id)).await?;
        let created = self
            .repos
            .create(
                self.org,
                r.holder,
                Some(r.connection_id),
                PROVIDER,
                r.owner.as_deref(),
                r.is_org,
                r.name.as_deref().unwrap_or_default(),
                r.private,
            )
            .await?;
        self.mark_gears_here(&RepositoryTarget {
            tenant: r.holder,
            connection_id: Some(r.connection_id),
            repo: created.full_name.clone(),
            base_branch: created.default_branch.clone(),
        })
        .await?;
        Ok(MadeRepo {
            full_name: created.full_name,
            clone_url: created.html_url,
            default_branch: created.default_branch,
            connection_id: r.connection_id,
            holder: r.holder,
        })
    }

    /// Mark the source that is `target` `gears_here` -- adding it to the
    /// project's sources when it is not one -- and clear the flag on every
    /// other.
    async fn mark_gears_here(&self, target: &RepositoryTarget) -> anyhow::Result<()> {
        let host = match target.connection_id {
            Some(c) => self.clone_host(c).await,
            None => None,
        };
        let value = json!({
            "tenant": target.tenant,
            "connection_id": target.connection_id,
            "repo": target.repo,
            "branch": target.base_branch,
            "project_id": self.project.to_string(),
        });
        let url = format!(
            "{}/{}.git",
            host.as_deref().unwrap_or("https://github.com"),
            target.repo
        );
        studio_kit_ports::sources::update_config(
            self.am,
            self.org.acting(),
            self.project,
            |config: &mut Value| {
                studio_kit_ports::source_roles::set_gears_here(
                    config,
                    &value,
                    &url,
                    host.as_deref(),
                )
            },
        )
        .await
        .map(|_| ())
    }

    /// The host a connection's repositories are cloned from
    /// (`https://github.com`), when the connection says.
    async fn clone_host(&self, connection: Uuid) -> Option<String> {
        let tenant = self
            .repos
            .locate(self.org, self.project, connection)
            .await?;
        let git = self
            .hub
            .get::<dyn studio_kit_ports::git::GitConnections>()
            .ok()?;
        let url = git
            .open(self.org.acting(), tenant, connection)
            .await
            .ok()?
            .clone_url("o/r")
            .ok()?;
        url.strip_suffix("/o/r.git")
            .or_else(|| url.strip_suffix("/o/r"))
            .map(str::to_owned)
    }
}

#[cfg(test)]
#[path = "creation_steps_tests.rs"]
mod tests;
