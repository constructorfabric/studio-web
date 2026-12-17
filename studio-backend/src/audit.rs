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

pub use studio_kit_ports::audit::{Audit, AuditAction, AuditEvent, Gate};

#[cfg(test)]
pub use studio_kit_ports::audit::AuditRecorder;
