//! The project creation port (ADR-0079 §4): what kits do when a project is
//! created, without the core naming them.
//!
//! The port's shapes are the kits' (`studio_kit_ports::creation`, Amendment
//! 4): a [`CreationStep`] a kit's gear registers for one step of the
//! creation run (`repository`, `scaffold`, `prd`), and a [`CreationField`]
//! the project's configuration starts with. Which steps a plan takes and in
//! what order stays here ([`super::project_create::steps_of`]), because the
//! step keys are the run's recorded progress; so does the proof a step acts
//! on: the organization the project is created in, reached as this gear's
//! service ([`super::project_create::service_ctx`]) and vouched for by the
//! core ([`crate::org_scope::voucher`]).

use studio_kit_ports::reach::Reached;
use toolkit::client_hub::ClientHub;

pub use studio_kit_ports::creation::{CreationField, CreationStep, CreationStepRun, StepDone};

use super::project_create::{MadeRepo, Plan, StepError, service_ctx};

/// The gear that does step `key`, if any in this assembly does.
pub fn step(key: &str) -> Option<&'static CreationStep> {
    inventory::iter::<CreationStep>
        .into_iter()
        .filter(|s| crate::composition::contributes(s.gear))
        .find(|s| s.key == key)
}

/// The core's proof that the run reaches the plan's organization, as this
/// gear's service there: what every step acts on.
fn organization_reached(plan: &Plan) -> Result<Reached, StepError> {
    let ctx = service_ctx(plan.organization_id)?;
    Reached::vouch(crate::org_scope::voucher(), &ctx, plan.organization_id)
        .map_err(|e| StepError::Fail(format!("cannot reach the organization: {e}")))
}

/// Step `key`, by the gear registered for it; a step no gear does is a plan
/// this deployment cannot carry out.
pub async fn run_step(
    hub: &ClientHub,
    key: &str,
    plan: &Plan,
    repo: Option<&MadeRepo>,
) -> Result<StepDone, StepError> {
    match step(key) {
        Some(s) => {
            let org = organization_reached(plan)?;
            s.step.run(hub, plan, &org, repo).await
        }
        None => Err(StepError::Fail(format!(
            "no gear in this deployment does the `{key}` step"
        ))),
    }
}

/// Every registered field, by field name.
pub fn fields() -> Vec<&'static CreationField> {
    let mut out: Vec<&'static CreationField> = inventory::iter::<CreationField>
        .into_iter()
        .filter(|f| crate::composition::contributes(f.gear))
        .collect();
    out.sort_by(|a, b| a.field.cmp(b.field));
    out
}
