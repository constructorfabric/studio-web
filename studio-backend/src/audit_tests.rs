//! The start's check (ADR-0092 D2): under the guarantee, no recorder, no
//! start.

use std::sync::Arc;

use async_trait::async_trait;
use toolkit_security::SecurityContext;

use super::*;

struct Somewhere;

#[async_trait]
impl AuditRecorder for Somewhere {
    async fn record(&self, _: &SecurityContext, _: Vec<AuditEvent>) -> anyhow::Result<()> {
        Ok(())
    }
}

#[test]
fn under_the_guarantee_the_start_needs_a_recorder() {
    let hub = ClientHub::new();
    let err = boot_check(&hub, "glasshouse", true)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("glasshouse") && err.contains("no audit recorder"),
        "{err}"
    );
    hub.register::<dyn AuditRecorder>(Arc::new(Somewhere));
    boot_check(&hub, "glasshouse", true).unwrap();
}

#[test]
fn without_the_guarantee_the_start_needs_nothing() {
    let hub = ClientHub::new();
    boot_check(&hub, "studio", false).unwrap();
    hub.register::<dyn AuditRecorder>(Arc::new(Somewhere));
    boot_check(&hub, "studio", false).unwrap();
}
