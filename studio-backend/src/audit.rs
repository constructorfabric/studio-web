//! The audit port: who did what, in which organization, and when, as the
//! gears that act say it (`docs/glasshouse-plan.md`, "Core adaptations", A5;
//! ADR-0092).
//!
//! An [`AuditEvent`] is one action a person took through Studio: an
//! organization's kit installed, a feature started, a staging deployed. It
//! names the person, the tenant it happened in, the action and what it acted
//! on. It **never carries code or a secret**: what the action touched is named
//! by its id or its path, never copied in.
//!
//! The port, the event, the catalogue ([`AuditAction`]) and the one handle
//! every writer holds ([`Audit`]) are the kits' (`studio_kit_ports::audit`),
//! so the core's gears and a kit's own crate write the same events the same
//! way. Where events go is an [`AuditRecorder`] the audit kit registers in
//! the `ClientHub`, resolved when an event is recorded: an assembly without
//! one records nothing, and a writer goes on. The core never names the kit.
//!
//! Where the deployment's edition guarantees the audit (`guarantees` in its
//! file, ADR-0092 D2), a gated action whose event is not kept is refused
//! ([`AuditUnavailable`], `503 AUDIT_UNAVAILABLE`), and the start fails when
//! no recorder is there once every gear has initialised ([`boot_check`]).

use toolkit::client_hub::ClientHub;

pub use studio_kit_ports::audit::{
    Attempt, Audit, AuditAction, AuditEvent, AuditRecorder, AuditUnavailable, Gate,
};

/// The start's check (ADR-0092 D2): where `edition` guarantees the audit, an
/// `AuditRecorder` is on `hub` once every gear has initialised, or the
/// deployment does not start, saying why. Asked by studio-kits as it
/// registers its routes, which every gear's `init` precedes.
pub fn boot_check(hub: &ClientHub, edition: &str, guaranteed: bool) -> anyhow::Result<()> {
    if !guaranteed || hub.get::<dyn AuditRecorder>().is_ok() {
        return Ok(());
    }
    anyhow::bail!(
        "the {edition} edition guarantees the audit (`guarantees` in editions/{edition}.json, \
         ADR-0092), and no audit recorder is running once every gear has started: the kit that \
         keeps the audit is not linked, is switched off, or has no database. The deployment \
         does not start."
    )
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod tests;
