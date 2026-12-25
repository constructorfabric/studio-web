//! What delivery writes to the organization's audit (ADR-0092, #1308): where
//! a project's code may go (its environments and bindings), each build asked
//! for and how it finished, and each deploy asked for, decided and finished.
//!
//! Changes to where code may run and deploys move code across the
//! organization's boundary, so they are gated (ADR-0092 D5): the attempt is
//! kept before the change, and where the edition guarantees the audit an
//! attempt that cannot be kept refuses the change with `AUDIT_UNAVAILABLE`.
//! A build is noted: it runs in the organization's own cluster and leaves
//! nothing outside it until a deploy.
//!
//! A build or a deploy finishes later, in its run: the run notes how it ended
//! (`build.finished`, `deployment.finished`) as the run's worker, on behalf
//! of the person who asked (the run's facts), so the request and its end read
//! together.
//!
//! Detail is ids and codes only: never an environment's name, a value, a
//! chart or an image reference.

use serde_json::{Value, json};
use studio_kit_ports::audit::{Attempt, Audit, AuditAction, AuditEvent, Gate, Outcome};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{
    Binding, BuildAsked, DeployRequest, Deployment, DeploymentState, Environment, EnvironmentInput,
    EnvironmentKind, EnvironmentService, Refusal, Result,
};

const GEAR: &str = "studio-environments";

pub(super) const ENVIRONMENT_SAVED: &str = "environment.saved";
pub(super) const ENVIRONMENT_REMOVED: &str = "environment.removed";
pub(super) const BINDINGS_SAVED: &str = "environment_bindings.saved";
pub(super) const BUILD_REQUESTED: &str = "build.requested";
pub(super) const DEPLOYMENT_REQUESTED: &str = "deployment.requested";
pub(super) const DEPLOYMENT_DECIDED: &str = "deployment.decided";
pub(super) const BUILD_FINISHED: &str = "build.finished";
pub(super) const DEPLOYMENT_FINISHED: &str = "deployment.finished";

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: ENVIRONMENT_SAVED,
        gate: Gate::Gated,
        routes: &[
            "POST /studio-environments/v1/environments",
            "PUT /studio-environments/v1/environments/{environment_id}",
            "POST /studio-environments/v1/project-environments",
            "PUT /studio-environments/v1/project-environments/{environment_id}",
        ],
        detail: &["scope", "environment_id", "kind", "created"],
        summary: "An environment a project's code may run in was added or changed.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: ENVIRONMENT_REMOVED,
        gate: Gate::Gated,
        routes: &[
            "DELETE /studio-environments/v1/environments/{environment_id}",
            "DELETE /studio-environments/v1/project-environments/{environment_id}",
        ],
        detail: &["scope", "environment_id"],
        summary: "An environment was removed.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: BINDINGS_SAVED,
        gate: Gate::Gated,
        routes: &["PUT /studio-environments/v1/bindings"],
        detail: &["bindings"],
        summary: "Which environment each of a project's profiles deploys to was changed.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: BUILD_REQUESTED,
        gate: Gate::Noted,
        routes: &["POST /studio-environments/v1/builds"],
        detail: &["environment_id", "build_id", "run_id", "planned", "then_deploy"],
        summary: "A build of a project was asked for.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: DEPLOYMENT_REQUESTED,
        gate: Gate::Gated,
        routes: &[
            "POST /studio-environments/v1/deployments",
            "POST /studio-environments/v1/builds/{build_id}/deploy",
        ],
        detail: &["environment_id", "action", "deployment_id", "preview"],
        summary: "A deploy of a project to an environment was asked for.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: DEPLOYMENT_DECIDED,
        gate: Gate::Gated,
        routes: &["POST /studio-environments/v1/deployments/{deployment_id}/decisions"],
        detail: &["approve", "state"],
        summary: "A deploy waiting for approval was approved or declined.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: BUILD_FINISHED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["build_id", "status", "failure_step", "commit", "images"],
        summary: "A build finished in its run, passed or failed; never its log.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: DEPLOYMENT_FINISHED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["deployment_id", "environment_id", "action", "state", "attempt"],
        summary: "A deploy finished in its run, succeeded or failed; never its output.",
    }
}

/// The scope an environment is kept in: the organization's, or one project's.
const ORGANIZATION: &str = "organization";
const PROJECT: &str = "project";

fn environment_saved(scope: &str, id: Uuid, kind: EnvironmentKind, created: bool) -> Value {
    json!({
        "scope": scope,
        "environment_id": id,
        "kind": serde_json::to_value(kind).unwrap_or(Value::Null),
        "created": created,
    })
}

fn environment_removed(scope: &str, id: Uuid) -> Value {
    json!({ "scope": scope, "environment_id": id })
}

fn bindings_saved(count: usize) -> Value {
    json!({ "bindings": count })
}

fn build_requested(environment: Uuid, build_id: &str, run_id: Uuid, then_deploy: bool) -> Value {
    json!({
        "environment_id": environment,
        "build_id": build_id,
        "run_id": run_id,
        "planned": false,
        "then_deploy": then_deploy,
    })
}

fn deployment_requested(environment: Uuid, action: &str, deployment: Uuid, preview: bool) -> Value {
    json!({
        "environment_id": environment,
        "action": action,
        "deployment_id": deployment,
        "preview": preview,
    })
}

fn deployment_decided(approve: bool, state: &DeploymentState) -> Value {
    json!({ "approve": approve, "state": serde_json::to_value(state).unwrap_or(Value::Null) })
}

/// How a build ended, for the audit: `None` while it has not (`running`).
/// Ids and codes only: the failure's text is a log's tail and stays out.
pub(crate) fn build_finished(
    ctx: &SecurityContext,
    project: Uuid,
    outcome: &studio_kit_ports::builds::BuildOutcome,
) -> Option<AuditEvent> {
    if !matches!(outcome.status.as_str(), "passed" | "failed") {
        return None;
    }
    let mut event = AuditEvent::new(ctx, project, GEAR, BUILD_FINISHED)
        .on(outcome.build_id.clone())
        .with(json!({
            "build_id": outcome.build_id,
            "status": outcome.status,
            "failure_step": outcome.failure_step,
            "commit": outcome.commit,
            "images": outcome.images.len(),
        }));
    if outcome.status == "failed" {
        event.outcome = Outcome::Failed;
    }
    Some(event)
}

/// How a deploy's run ended, for the audit: `succeeded` or `failed`.
pub(crate) fn deployment_finished(
    ctx: &SecurityContext,
    project: Uuid,
    deployment: Uuid,
    environment: Uuid,
    action: &str,
    succeeded: bool,
    attempt: i16,
) -> AuditEvent {
    let mut event = AuditEvent::new(ctx, project, GEAR, DEPLOYMENT_FINISHED)
        .on(deployment.to_string())
        .with(json!({
            "deployment_id": deployment,
            "environment_id": environment,
            "action": action,
            "state": if succeeded { "succeeded" } else { "failed" },
            "attempt": attempt,
        }));
    if !succeeded {
        event.outcome = Outcome::Failed;
    }
    event
}

/// A refusal the caller caused (not allowed, not found, invalid, not now)
/// closes the attempt as refused; anything else as failed.
fn caller_caused(r: &Refusal) -> bool {
    matches!(
        r,
        Refusal::Forbidden(_)
            | Refusal::NotFound(..)
            | Refusal::Invalid(_)
            | Refusal::Precondition(..)
            | Refusal::Conflict(..)
            | Refusal::Kit(_)
    )
}

async fn close<T>(attempt: Attempt, result: &Result<T>, done: impl FnOnce(&T) -> Value) {
    match result {
        Ok(v) => attempt.done(done(v)).await,
        Err(r) if caller_caused(r) => attempt.refused(r.line()).await,
        Err(r) => attempt.failed(r.line()).await,
    }
}

impl EnvironmentService {
    fn audit(&self) -> Audit {
        Audit::new(self.hub.clone())
    }

    /// Keep `event`'s attempt before the change; refused where the audit is
    /// guaranteed and the attempt was not kept.
    async fn attempt(&self, ctx: &SecurityContext, event: AuditEvent) -> Result<Attempt> {
        self.audit()
            .attempt(ctx, event)
            .await
            .map_err(|e| Refusal::Unavailable(e.detail()))
    }

    pub async fn put_environment(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        id: Option<Uuid>,
        input: EnvironmentInput,
    ) -> Result<Environment> {
        let mut event = AuditEvent::new(ctx, org, GEAR, ENVIRONMENT_SAVED);
        if let Some(id) = id {
            event = event.on(id.to_string());
        }
        let attempt = self.attempt(ctx, event).await?;
        let result = self.put_environment_unaudited(ctx, org, id, input).await;
        close(attempt, &result, |env| {
            environment_saved(ORGANIZATION, env.id, env.kind, id.is_none())
        })
        .await;
        result
    }

    pub async fn delete_environment(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        id: Uuid,
    ) -> Result<()> {
        let event = AuditEvent::new(ctx, org, GEAR, ENVIRONMENT_REMOVED).on(id.to_string());
        let attempt = self.attempt(ctx, event).await?;
        let result = self.delete_environment_unaudited(ctx, org, id).await;
        close(attempt, &result, |()| environment_removed(ORGANIZATION, id)).await;
        result
    }

    pub async fn put_project_environment(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        id: Option<Uuid>,
        input: EnvironmentInput,
    ) -> Result<Environment> {
        let mut event = AuditEvent::new(ctx, project, GEAR, ENVIRONMENT_SAVED);
        if let Some(id) = id {
            event = event.on(id.to_string());
        }
        let attempt = self.attempt(ctx, event).await?;
        let result = self
            .put_project_environment_unaudited(ctx, project, id, input)
            .await;
        close(attempt, &result, |env| {
            environment_saved(PROJECT, env.id, env.kind, id.is_none())
        })
        .await;
        result
    }

    pub async fn delete_project_environment(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        id: Uuid,
    ) -> Result<()> {
        let event = AuditEvent::new(ctx, project, GEAR, ENVIRONMENT_REMOVED).on(id.to_string());
        let attempt = self.attempt(ctx, event).await?;
        let result = self
            .delete_project_environment_unaudited(ctx, project, id)
            .await;
        close(attempt, &result, |()| environment_removed(PROJECT, id)).await;
        result
    }

    pub async fn put_bindings(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        items: Vec<Binding>,
    ) -> Result<Vec<Binding>> {
        let event = AuditEvent::new(ctx, project, GEAR, BINDINGS_SAVED);
        let attempt = self.attempt(ctx, event).await?;
        let result = self.put_bindings_unaudited(ctx, project, items).await;
        close(attempt, &result, |saved| bindings_saved(saved.len())).await;
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn request_build(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        environment: Uuid,
        profile: &str,
        product_file: Option<&str>,
        git_ref: Option<String>,
        source_refs: &std::collections::BTreeMap<String, String>,
        dry_run: bool,
        then_deploy: bool,
    ) -> Result<BuildAsked> {
        let result = self
            .request_build_unaudited(
                ctx,
                project,
                environment,
                profile,
                product_file,
                git_ref,
                source_refs,
                dry_run,
                then_deploy,
            )
            .await;
        // A plan reads; only a build that starts is noted.
        if let Ok(BuildAsked::Started(started)) = &result {
            let event = AuditEvent::new(ctx, project, GEAR, BUILD_REQUESTED)
                .on(started.build_id.clone())
                .with(build_requested(
                    environment,
                    &started.build_id,
                    started.run_id,
                    then_deploy,
                ));
            self.audit().note(ctx, event).await;
        }
        result
    }

    pub async fn request_deploy(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        req: DeployRequest,
    ) -> Result<Deployment> {
        let (environment, action, preview) =
            (req.environment_id, req.action, req.preview.is_some());
        let event =
            AuditEvent::new(ctx, project, GEAR, DEPLOYMENT_REQUESTED).on(environment.to_string());
        let attempt = self.attempt(ctx, event).await?;
        let result = self.request_deploy_unaudited(ctx, project, req).await;
        close(attempt, &result, |d| {
            deployment_requested(environment, action.as_str(), d.id, preview)
        })
        .await;
        result
    }

    pub async fn decide(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        id: Uuid,
        approve: bool,
        reason: Option<String>,
    ) -> Result<Deployment> {
        let event = AuditEvent::new(ctx, org, GEAR, DEPLOYMENT_DECIDED).on(id.to_string());
        let attempt = self.attempt(ctx, event).await?;
        let result = self.decide_unaudited(ctx, org, id, approve, reason).await;
        close(attempt, &result, |d| deployment_decided(approve, &d.state)).await;
        result
    }
}

#[cfg(test)]
#[path = "audit_trail_tests.rs"]
mod tests;
