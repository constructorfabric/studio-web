//! Every model call in the organization's audit (ADR-0092 D11): `model.called`,
//! gated, written by the proxy (the one way out, ADR-0039) on each route --
//! the agents' provider passthrough, the IDE's chat, Studio's own
//! completions.
//!
//! - The attempt, before the call leaves: the route, the provider, the model
//!   and the request's size. The person, the tenant, the session and the
//!   client come with the event from the request's facts.
//! - The outcome, once the provider answered: its status and how long it
//!   took. The tokens are metered with studio-usage as before
//!   ([`super::usage_tap`]); they are not repeated here.
//! - Never the prompt, never the answer. Transcripts (D11's separate,
//!   restricted store) are not kept yet.
//! - Where the edition guarantees the audit, a call whose attempt is not kept
//!   does not leave (`AUDIT_UNAVAILABLE`, 503).

use std::time::Instant;

use serde_json::json;
use studio_kit_ports::audit::{Attempt, Audit, AuditAction, AuditEvent, AuditUnavailable, Gate};
use toolkit_security::SecurityContext;
use uuid::Uuid;

const GEAR: &str = "studio-llm-proxy";
pub const MODEL_CALLED: &str = "model.called";

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: MODEL_CALLED,
        gate: Gate::Gated,
        routes: &[
            "POST /studio-llm/v1/chat/completions",
            "POST /studio-llm/v1/workspaces/{workspace_id}/chat/completions",
            "POST /studio-llm/v1/providers/{provider}/{rest}",
            "POST /studio-llm/v1/workspaces/{workspace_id}/providers/{provider}/{rest}",
        ],
        detail: &["route", "provider", "model", "request_bytes", "status", "duration_ms"],
        summary: "A model was called through Studio; never the prompt or the answer.",
    }
}

/// One call's record: its attempt, kept before the call left, closed by
/// [`Self::answered`] or [`Self::unreachable`].
pub struct ModelCall {
    attempt: Option<Attempt>,
    started: Instant,
}

impl ModelCall {
    /// Keep the attempt of a call on `route` (`agent`, `chat`, `studio`) to
    /// `provider`'s `model`, `request_bytes` long, in `workspace` (the
    /// caller's own tenant when none). `audit` `None`: nothing is kept (a
    /// test's proxy).
    pub async fn begin(
        audit: Option<&Audit>,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        route: &str,
        provider: &str,
        model: Option<&str>,
        request_bytes: Option<usize>,
    ) -> Result<Self, AuditUnavailable> {
        let started = Instant::now();
        let Some(audit) = audit else {
            return Ok(Self {
                attempt: None,
                started,
            });
        };
        let tenant = workspace.unwrap_or_else(|| ctx.subject_tenant_id());
        let event = AuditEvent::new(ctx, tenant, GEAR, MODEL_CALLED)
            .on(provider.to_owned())
            .with(json!({
                "route": route,
                "provider": provider,
                "model": model,
                "request_bytes": request_bytes,
            }));
        let attempt = audit.attempt(ctx, event).await?;
        Ok(Self {
            attempt: Some(attempt),
            started,
        })
    }

    fn duration_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The provider answered with `status`: done when it is a success,
    /// failed with the status otherwise.
    pub async fn answered(self, status: u16) {
        let duration_ms = self.duration_ms();
        let Some(attempt) = self.attempt else { return };
        if (200..300).contains(&status) {
            attempt
                .done(json!({ "status": status, "duration_ms": duration_ms }))
                .await;
        } else {
            attempt
                .failed(format!(
                    "the provider answered {status} after {duration_ms} ms"
                ))
                .await;
        }
    }

    /// The provider could not be reached.
    pub async fn unreachable(self) {
        if let Some(attempt) = self.attempt {
            attempt.failed("the provider could not be reached").await;
        }
    }
}
