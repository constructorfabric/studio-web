//! The organization's deploy targets (#1303): the environments its projects
//! may be deployed to, as the IDE boundary policy lists them
//! (`studio_kit_ports::ide_boundary::DEPLOY_TARGETS`: the installation's
//! list, narrowed by the organization's administrators).
//!
//! Checked here, on the server, each time a deploy is asked for, whoever
//! asks: a person in the portal, an agent through MCP, a build that deploys
//! itself. The server cannot tell an agent's request from a person's (the
//! channel a client names is a label, never proof, ADR-0094 D8), so the list
//! holds for both. A deploy outside it is refused with
//! `DEPLOY_TARGET_NOT_ALLOWED` and the refusal is noted in the organization's
//! audit (`deploy_target.refused`): ids and the code only, never the
//! environment's name.

use serde_json::json;
use studio_kit_ports::audit::{Audit, AuditAction, AuditEvent, Gate};
use studio_kit_ports::ide_boundary::{DEPLOY_TARGET_NOT_ALLOWED, deploy_targets};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{EnvironmentService, Refusal, Result};
use crate::model::Environment;

const GEAR: &str = "studio-environments";

/// A deploy was refused: its environment is not one of the organization's
/// deploy targets.
const DEPLOY_TARGET_REFUSED: &str = "deploy_target.refused";

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: DEPLOY_TARGET_REFUSED,
        gate: Gate::Noted,
        routes: &[
            "POST /studio-environments/v1/deployments",
            "POST /studio-environments/v1/builds",
            "POST /studio-environments/v1/builds/{build_id}/deploy",
        ],
        detail: &["environment_id", "code", "asked"],
        summary: "A deploy was refused: its environment is not one of the organization's \
                  deploy targets (the IDE boundary policy's deployTargets).",
    }
}

impl EnvironmentService {
    /// Refuses a deploy of `project` to `env` when the organization does not
    /// list it among its deploy targets, and notes the refusal. `asked`
    /// says what asked for the deploy (`deploy`, `build_then_deploy`,
    /// `deploy_built_images`), for the audit.
    pub(super) async fn ensure_deploy_target(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        env: &Environment,
        asked: &'static str,
    ) -> Result<()> {
        let guaranteed =
            studio_kit_ports::composition::guaranteed(studio_kit_ports::composition::IDE_BOUNDARY);
        let targets = deploy_targets(&self.hub, ctx, project, guaranteed).await;
        if targets.allows(&env.name) {
            return Ok(());
        }
        let event = AuditEvent::new(ctx, project, GEAR, DEPLOY_TARGET_REFUSED)
            .on(env.id.to_string())
            .with(json!({
                "environment_id": env.id,
                "code": DEPLOY_TARGET_NOT_ALLOWED,
                "asked": asked,
            }));
        Audit::new(self.hub.clone()).note(ctx, event).await;
        Err(Refusal::Forbidden(DEPLOY_TARGET_NOT_ALLOWED))
    }
}
