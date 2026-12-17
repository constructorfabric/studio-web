//! Who asked the IDE's agent, kept through the audit port
//! (`studio_kit_ports::audit`): the audit kit's recorder on the ClientHub,
//! resolved when an event is noted. An assembly without one keeps nothing,
//! and the call goes on.

use std::sync::Arc;

use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;

pub use studio_kit_ports::audit::{AuditEvent, AuditRecorder};

/// The audit, as this gear notes an event.
#[derive(Clone)]
pub struct Audit(Arc<ClientHub>);

impl Audit {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self(hub)
    }

    /// Keep `event`; a failure is logged, never answered.
    pub async fn note(&self, ctx: &SecurityContext, event: AuditEvent) {
        let Ok(recorder) = self.0.get::<dyn AuditRecorder>() else {
            tracing::debug!("no audit recorder in this assembly: the audit is not kept");
            return;
        };
        let action = event.action.clone();
        if let Err(error) = recorder.record(ctx, vec![event]).await {
            tracing::warn!(action, "audit: the event was not kept: {error:#}");
        }
    }
}
