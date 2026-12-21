//! The `connector.git_space_provision` task: one organization's Git space,
//! made as a durable run. Every step is recorded on the request as it is
//! done (`GitSpaceService::provision`), so a retry, automatic or a platform
//! administrator's approval again, continues where the last attempt stopped.

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use uuid::Uuid;

use studio_kit_ports::tasks::{TaskContext, TaskHandler, TaskOutcome};

use super::service::GitSpaceService;

/// Task type. A wire contract: stored on every queued run.
pub const TASK_TYPE: &str = "connector.git_space_provision";

#[derive(Debug, Deserialize)]
struct Payload {
    organization_id: Uuid,
}

pub struct ProvisionTask(pub Arc<GitSpaceService>);

/// Whether an error is worth another attempt: Gitea or the network failing,
/// not Gitea refusing (a 4xx) nor the request's own rules.
pub fn transient(error: &str) -> bool {
    !(error.starts_with("Gitea 4")
        || error.contains(": Gitea 4")
        || error.contains("Git space request")
        || error.contains("no installation Git")
        || error.contains("no free Gitea")
        || error.contains("taken by somebody else"))
}

#[async_trait]
impl TaskHandler for ProvisionTask {
    fn task_type(&self) -> &'static str {
        TASK_TYPE
    }

    async fn run(&self, ctx: &TaskContext) -> TaskOutcome {
        let payload: Payload = match serde_json::from_value(ctx.payload.clone()) {
            Ok(p) => p,
            Err(e) => {
                return TaskOutcome::Failed(format!(
                    "studio-connector: this run's payload is not a Git space ({e})"
                ));
            }
        };
        // The run's own organization, which the core vouched for when it
        // dispatched the run: a space is made only in the run's tenant.
        let Some(reached) = ctx
            .reach
            .as_ref()
            .map(|run| run.home())
            .filter(|home| home.tenant() == payload.organization_id)
        else {
            return TaskOutcome::Failed(
                "studio-connector: this run is not the organization's own: a Git space is made \
                 only in its organization's run"
                    .to_owned(),
            );
        };
        match self.0.provision(reached).await {
            Ok(r) => TaskOutcome::done_with(
                format!(
                    "Git space {} ready",
                    r.progress.gitea_org.as_deref().unwrap_or_default()
                ),
                serde_json::to_value(&r.progress).unwrap_or_default(),
            ),
            Err(e) => {
                let error = format!("{e:#}");
                if transient(&error) {
                    TaskOutcome::Retry(error)
                } else {
                    TaskOutcome::Failed(error)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::transient;

    #[test]
    fn a_refusal_is_final_and_an_outage_is_retried() {
        assert!(!transient("Gitea 403 Forbidden: token does not have scope"));
        assert!(!transient("the Git space request is rejected"));
        assert!(transient("Gitea 502 Bad Gateway: upstream"));
        assert!(transient("error sending request for url"));
    }
}
