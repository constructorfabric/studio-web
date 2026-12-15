//! The audit port (ADR-0079 §4): who did what, in which organization, and
//! when, as the gears that act say it. An [`AuditEvent`] names the person,
//! the tenant it happened in, the action and what it acted on; it never
//! carries code or a secret. Where events go is an [`AuditRecorder`] the
//! audit kit registers on the ClientHub (`hub.get::<dyn AuditRecorder>()`),
//! resolved when an event is recorded; an assembly without one keeps
//! nothing, and the gear goes on. The core re-exports both from
//! `crate::audit`, beside its `Audit` handle.

use async_trait::async_trait;
use serde_json::Value;
use time::OffsetDateTime;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// One action a person took.
#[derive(Clone, Debug, PartialEq)]
pub struct AuditEvent {
    /// When it happened.
    pub at: OffsetDateTime,
    /// Who acted: the caller's subject.
    pub actor: Uuid,
    /// The tenant it happened in: an organization, a workspace or a project.
    pub tenant: Uuid,
    /// The gear that recorded it (`studio-kits`).
    pub gear: &'static str,
    /// What was done, as `<object>.<verb>` in the past tense
    /// (`kit.installed`).
    pub action: String,
    /// What it was done to, by id or name (`org-costs`), when it names one.
    pub subject: Option<String>,
    /// More about it, as data: never code, never a secret.
    pub detail: Value,
}

impl AuditEvent {
    /// `actor` did `action` in `tenant`, now.
    pub fn new(
        ctx: &SecurityContext,
        tenant: Uuid,
        gear: &'static str,
        action: impl Into<String>,
    ) -> Self {
        Self {
            at: OffsetDateTime::now_utc(),
            actor: ctx.subject_id(),
            tenant,
            gear,
            action: action.into(),
            subject: None,
            detail: Value::Null,
        }
    }

    /// What the action was done to.
    #[must_use]
    pub fn on(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// More about the action.
    #[must_use]
    pub fn with(mut self, detail: Value) -> Self {
        self.detail = detail;
        self
    }
}

/// Where events go: the audit kit's recorder, or a test's.
#[async_trait]
pub trait AuditRecorder: Send + Sync {
    /// Keep `events`, recorded by `ctx`.
    async fn record(&self, ctx: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()>;
}
