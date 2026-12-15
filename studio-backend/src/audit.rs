//! The audit port: who did what, in which organization, and when, as the
//! gears that act say it (`docs/glasshouse-plan.md`, "Core adaptations", A5).
//!
//! An [`AuditEvent`] is one action a person took through Studio: an
//! organization's kit installed, a feature started, a staging deployed. It
//! names the person, the tenant it happened in, the action and what it acted
//! on. It **never carries code or a secret**: what the action touched is named
//! by its id or its path, never copied in.
//!
//! A gear that acts holds an [`Audit`] handle. Where events go is an
//! [`AuditRecorder`] the audit kit registers in the `ClientHub`, resolved when
//! an event is recorded, not when the handle is made: Studio gears share one
//! crate, so the toolkit's `deps` cannot order a writer after the recorder. An
//! assembly without one records nothing, and a writer goes on: the core never
//! names the kit. This is the cost-metering port's shape ([`crate::metering`]).

use std::sync::Arc;

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;

/// One action a person took, and where events go: the kits' audit port
/// (`studio_kit_ports::audit`), so a kit's own crate records the same events.
pub use studio_kit_ports::audit::{AuditEvent, AuditRecorder};

/// What a gear holds to record what people do through it.
#[derive(Clone)]
pub struct Audit(Recorder);

#[derive(Clone)]
enum Recorder {
    /// The [`AuditRecorder`] registered in the hub, looked up per event.
    Hub(Arc<ClientHub>),
    /// A given recorder: what a test reads back.
    #[cfg(test)]
    Fixed(Arc<dyn AuditRecorder>),
}

impl Audit {
    /// The recorder registered in the hub, looked up per event.
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self(Recorder::Hub(hub))
    }

    /// A given recorder: what a test reads back.
    #[cfg(test)]
    pub fn fixed(recorder: Arc<dyn AuditRecorder>) -> Self {
        Self(Recorder::Fixed(recorder))
    }

    /// Keep `events`. Without a recorder in this assembly, nothing is kept
    /// and the call succeeds.
    pub async fn record(
        &self,
        ctx: &SecurityContext,
        events: Vec<AuditEvent>,
    ) -> anyhow::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        match &self.0 {
            Recorder::Hub(hub) => {
                let Ok(recorder) = hub.get::<dyn AuditRecorder>() else {
                    tracing::debug!("no audit recorder in this assembly: the audit is not kept");
                    return Ok(());
                };
                recorder.record(ctx, events).await
            }
            #[cfg(test)]
            Recorder::Fixed(recorder) => recorder.record(ctx, events).await,
        }
    }

    /// Keep `event`; a recorder that fails is logged, and the action it
    /// records stands. For actions the audit does not gate.
    pub async fn note(&self, ctx: &SecurityContext, event: AuditEvent) {
        let action = event.action.clone();
        if let Err(error) = self.record(ctx, vec![event]).await {
            tracing::warn!(action, "audit: the event was not kept: {error:#}");
        }
    }
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod tests;
