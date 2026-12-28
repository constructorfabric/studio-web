//! The product kit's step of a project's creation (the core's project
//! creation port, ADR-0079 §4): a starter gear written into the repository
//! the project's gears go to. That repository, made or attached, is the
//! `repository` step's, which the Project Git kit does
//! (`kits/project-git/backend/src/creation_steps.rs`); it reaches this step
//! as the port's [`MadeRepo`].

use async_trait::async_trait;
use studio_kit_ports::reach::Reached;
use toolkit::client_hub::ClientHub;

use super::port::{GearWrites, NewGear, RepositoryTarget, ScaffoldFailure};
use studio_kit_ports::creation::{
    CreationStep, CreationStepRun, MadeRepo, Plan, StepDone, StepError, retry,
};

inventory::submit! {
    CreationStep {
        gear: "studio-product",
        key: "scaffold",
        step: &ScaffoldStep,
    }
}

struct ScaffoldStep;

#[async_trait]
impl CreationStepRun for ScaffoldStep {
    async fn run(
        &self,
        hub: &ClientHub,
        plan: &Plan,
        org: &Reached,
        repo: Option<&MadeRepo>,
    ) -> Result<StepDone, StepError> {
        let Some(s) = plan.scaffold.as_ref() else {
            return Err(StepError::Fail(
                "the plan names no starter gear".to_string(),
            ));
        };
        let Some(repo) = repo else {
            return Err(StepError::Fail(
                "a starter gear needs the repository step before it".to_string(),
            ));
        };
        let scaffolds = hub
            .get::<dyn GearWrites>()
            .map_err(|_| StepError::Fail("studio-product is not in this deployment".to_string()))?;
        let target = RepositoryTarget {
            tenant: repo.holder,
            connection_id: Some(repo.connection_id),
            repo: repo.full_name.clone(),
            base_branch: repo.default_branch.clone(),
        };
        let gear = NewGear {
            slug: s.slug.clone(),
            app_title: s.app_title.clone().or_else(|| Some(plan.name.clone())),
            problem: s.problem.clone(),
            origin: Some("Scaffolded when the project was created.".to_string()),
            parent_dir: s.parent_dir.clone(),
            gear_kind: s.gear_kind.clone(),
            plugin_host: s.plugin_host.clone(),
            plugin_spec: s.plugin_spec.clone(),
            open_pr: s.open_pr,
            ..NewGear::default()
        };
        match scaffolds.scaffold_into(org, &target, &gear).await {
            Ok(o) => Ok(StepDone::Line(match o.pr_url {
                Some(pr) => format!("on {} ({pr})", o.branch),
                None => format!("on {}", o.branch),
            })),
            Err(ScaffoldFailure::Invalid(why)) => Err(StepError::Fail(why)),
            Err(ScaffoldFailure::Failed(e)) => {
                Err(retry("the starter gear could not be written", e))
            }
        }
    }
}
