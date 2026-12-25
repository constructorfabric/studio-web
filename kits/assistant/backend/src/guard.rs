//! The proxy's enforcement point for the model request hook (#1223,
//! `studio_kit_ports::model_guard`): every request asks the guard a kit
//! registered before it leaves, and fails closed.
//!
//! - A guard that errs, or does not answer within [`GUARD_TIMEOUT`], refuses
//!   the request (`MODEL_GUARD_FAILED`, 503).
//! - Where the edition guarantees the hook (`model-guard`), a request with no
//!   guard is refused (`MODEL_GUARD_MISSING`, 503); elsewhere it goes.
//! - A guard's refusal reaches the caller with its code (403).
//!
//! Every decision a guard took, and every refusal, is noted in the audit
//! (`model_request.checked`): the route, the provider, the model, the
//! decision and its code, never the request's content.

use std::sync::Arc;
use std::time::Duration;

use studio_kit_ports::audit::{Audit, AuditEvent, Gate};
use studio_kit_ports::model_guard::{
    GUARANTEE, GUARD_FAILED, GUARD_MISSING, GuardDecision, ModelRequest, ModelRequestGuard,
};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;

/// How long a guard may take before the request is refused.
pub const GUARD_TIMEOUT: Duration = Duration::from_secs(10);

const GEAR: &str = "studio-llm-proxy";
const CHECKED: &str = "model_request.checked";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: CHECKED,
        gate: Gate::Noted,
        routes: &[
            "POST /studio-llm/v1/chat/completions",
            "POST /studio-llm/v1/workspaces/{workspace_id}/chat/completions",
            "POST /studio-llm/v1/providers/{provider}/{rest}",
            "POST /studio-llm/v1/workspaces/{workspace_id}/providers/{provider}/{rest}",
        ],
        detail: &["route", "provider", "model", "decision", "code"],
        summary: "A model request was checked by the guard before it left; its content is never kept.",
    }
}

/// Why a request does not go, as the proxy answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// 403 for a guard's own refusal, 503 when the guard could not decide.
    pub status: u16,
    pub code: String,
    pub message: String,
}

/// The guard as the proxy asks it.
#[derive(Clone)]
pub struct Guard {
    hub: Option<Arc<ClientHub>>,
    /// A test's guard, in place of the hub's.
    fixed: Option<Arc<dyn ModelRequestGuard>>,
    /// A test's answer to whether the edition guarantees the hook.
    required: Option<bool>,
    timeout: Duration,
    audit: Option<Audit>,
}

impl Guard {
    /// The guard registered on `hub`, looked up per request; the edition's
    /// guarantee decides what its absence means.
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self {
            audit: Some(Audit::new(hub.clone())),
            hub: Some(hub),
            fixed: None,
            required: None,
            timeout: GUARD_TIMEOUT,
        }
    }

    /// No guard and none required: requests go as before.
    pub fn none() -> Self {
        Self {
            hub: None,
            fixed: None,
            required: Some(false),
            timeout: GUARD_TIMEOUT,
            audit: None,
        }
    }

    /// For a test: `guard` (or none), with the hook `required` or not.
    pub fn fixed(guard: Option<Arc<dyn ModelRequestGuard>>, required: bool) -> Self {
        Self {
            hub: None,
            fixed: guard,
            required: Some(required),
            timeout: GUARD_TIMEOUT,
            audit: None,
        }
    }

    /// The audit this proxy writes to; `None` for a test's guard.
    pub fn audit(&self) -> Option<&Audit> {
        self.audit.as_ref()
    }

    /// For a test: how long the guard may take.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn guard(&self) -> Option<Arc<dyn ModelRequestGuard>> {
        self.fixed.clone().or_else(|| {
            self.hub
                .as_ref()
                .and_then(|h| h.get::<dyn ModelRequestGuard>().ok())
        })
    }

    fn required(&self) -> bool {
        self.required
            .unwrap_or_else(|| studio_kit_ports::composition::guaranteed(GUARANTEE))
    }

    /// Whether a request has to be read whole before it goes: a guard is
    /// there to see it, or the edition requires one (so it is refused).
    pub fn reads_body(&self) -> bool {
        self.required() || self.guard().is_some()
    }

    /// Decide `request`: `Ok` lets it go.
    pub async fn check(
        &self,
        ctx: &SecurityContext,
        request: &ModelRequest<'_>,
    ) -> Result<(), Refusal> {
        let Some(guard) = self.guard() else {
            if !self.required() {
                return Ok(());
            }
            let refusal = Refusal {
                status: 503,
                code: GUARD_MISSING.to_owned(),
                message: "This Studio checks every model request, and nothing is there to check it now; try again later or ask the platform administrator.".to_owned(),
            };
            self.note(ctx, request, "refused", Some(&refusal.code))
                .await;
            return Err(refusal);
        };
        let answer = tokio::time::timeout(self.timeout, guard.check(ctx, request)).await;
        let decision = match answer {
            Ok(Ok(decision)) => decision,
            Ok(Err(error)) => {
                tracing::warn!(error = %format!("{error:#}"), route = request.route.as_str(), "studio-llm-proxy: the model guard failed; the request is refused");
                return self.failed(ctx, request).await;
            }
            Err(_) => {
                tracing::warn!(
                    route = request.route.as_str(),
                    "studio-llm-proxy: the model guard did not answer in time; the request is refused"
                );
                return self.failed(ctx, request).await;
            }
        };
        match decision {
            GuardDecision::Refuse { code, message } => {
                self.note(ctx, request, "refused", Some(&code)).await;
                Err(Refusal {
                    status: 403,
                    code,
                    message,
                })
            }
            // `GuardDecision` is non-exhaustive: only `Allow` lets it go.
            GuardDecision::Allow => {
                self.note(ctx, request, "allowed", None).await;
                Ok(())
            }
            _ => self.failed(ctx, request).await,
        }
    }

    async fn failed(
        &self,
        ctx: &SecurityContext,
        request: &ModelRequest<'_>,
    ) -> Result<(), Refusal> {
        self.note(ctx, request, "refused", Some(GUARD_FAILED)).await;
        Err(Refusal {
            status: 503,
            code: GUARD_FAILED.to_owned(),
            message: "The check every model request goes through could not decide this one, so it was not sent; try again.".to_owned(),
        })
    }

    async fn note(
        &self,
        ctx: &SecurityContext,
        request: &ModelRequest<'_>,
        decision: &str,
        code: Option<&str>,
    ) {
        let Some(audit) = &self.audit else {
            return;
        };
        let tenant = request
            .workspace_id
            .unwrap_or_else(|| ctx.subject_tenant_id());
        let event = AuditEvent::new(ctx, tenant, GEAR, CHECKED).with(serde_json::json!({
            "route": request.route.as_str(),
            "provider": request.provider,
            "model": request.model,
            "decision": decision,
            "code": code,
        }));
        audit.note(ctx, event).await;
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
