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
//! - Where the edition guarantees the audit (Glasshouse), the attempt is
//!   kept before the call leaves, and a call whose attempt is not kept does
//!   not leave (`AUDIT_UNAVAILABLE`, 503). Everywhere else the event is
//!   written beside the call, on a task of its own: no wait, no refusal.

use std::time::Instant;

use serde_json::json;
use studio_kit_ports::audit::{
    Attempt, Audit, AuditAction, AuditEvent, AuditUnavailable, Gate, RequestFacts,
};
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

/// How a call's attempt stands.
enum Pending {
    /// No audit (a test's proxy).
    Nothing,
    /// Kept before the call left: where the edition guarantees the audit.
    Kept(Box<Attempt>),
    /// Being kept beside the call: everywhere else, so the call never waits.
    Beside(tokio::task::JoinHandle<Option<Attempt>>),
}

/// One call's record: its attempt, and its outcome by [`Self::answered`] or
/// [`Self::unreachable`].
pub struct ModelCall {
    pending: Pending,
    started: Instant,
}

/// How an attempt is closed.
enum Close {
    Done(serde_json::Value),
    Failed(String),
}

impl Close {
    async fn on(self, attempt: Attempt) {
        match self {
            Self::Done(detail) => attempt.done(detail).await,
            Self::Failed(reason) => attempt.failed(reason).await,
        }
    }
}

impl ModelCall {
    /// The attempt of a call on `route` (`agent`, `chat`, `studio`) to
    /// `provider`'s `model`, `request_bytes` long, in `workspace` (the
    /// caller's own tenant when none). `audit` `None`: nothing is kept (a
    /// test's proxy).
    ///
    /// Where the edition guarantees the audit, the attempt is kept before
    /// this returns (up to the audit's 2-second deadline) and a call whose
    /// attempt is not kept is refused. Everywhere else it is written on a
    /// task of its own: the call neither waits for it nor is refused.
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
                pending: Pending::Nothing,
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
        let pending = if audit.is_guaranteed() {
            Pending::Kept(Box::new(audit.attempt(ctx, event).await?))
        } else {
            // The request's facts are task-local: carried onto the task, so
            // the event still names the session, client and channel.
            let (audit, ctx) = (audit.clone(), ctx.clone());
            let facts = RequestFacts::current();
            Pending::Beside(tokio::spawn(async move {
                let attempt = audit.attempt(&ctx, event);
                let kept = match facts {
                    Some(facts) => facts.scope(attempt).await,
                    None => attempt.await,
                };
                kept.ok()
            }))
        };
        Ok(Self { pending, started })
    }

    fn duration_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    async fn close(self, close: Close) {
        match self.pending {
            Pending::Nothing => {}
            Pending::Kept(attempt) => close.on(*attempt).await,
            // Closed on the attempt's own task's heels, never waited for.
            Pending::Beside(handle) => {
                tokio::spawn(async move {
                    if let Ok(Some(attempt)) = handle.await {
                        close.on(attempt).await;
                    }
                });
            }
        }
    }

    /// The provider answered with `status`: done when it is a success,
    /// failed with the status otherwise.
    pub async fn answered(self, status: u16) {
        let duration_ms = self.duration_ms();
        let close = if (200..300).contains(&status) {
            Close::Done(json!({ "status": status, "duration_ms": duration_ms }))
        } else {
            Close::Failed(format!(
                "the provider answered {status} after {duration_ms} ms"
            ))
        };
        self.close(close).await;
    }

    /// The provider could not be reached.
    pub async fn unreachable(self) {
        self.close(Close::Failed("the provider could not be reached".into()))
            .await;
    }
}
