//! The recorder this kit puts on the ClientHub (`AuditRecorder`, ADR-0092 D6,
//! D7): what every gear's `Audit` handle hands its events to.
//!
//! - `record` (a gated action's attempt): resolved and kept now, in the
//!   caller's time; the handle holds it to its 2-second deadline.
//! - `note` (everything else, outcomes included): into the buffer, kept by
//!   its flusher ([`crate::buffer`]).
//!
//! Resolving an event is finding its chain, the organization its tenant is
//! or is under (`org::OrganizationOf`), and the person behind its actor
//! (`org::PersonResolver`, ADR-0025). Both are cached a while: an
//! organization's tenants do not move, a sign-in's person does not change.
//! A tenant under no organization is a chain of its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use studio_kit_ports::audit::{AuditEvent, AuditRecorder};
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrganizationOf, PersonResolver};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::buffer::Buffer;
use crate::store::{Keep, Kept};

/// How long a resolved organization or person is reused.
const REMEMBERED: Duration = Duration::from_secs(600);

/// Where the recorder finds an event's organization and person.
#[async_trait]
pub trait Resolve: Send + Sync {
    /// The organization `tenant` is or is under; `None` when it is under
    /// none.
    async fn organization_of(&self, tenant: Uuid) -> anyhow::Result<Option<Uuid>>;
    /// The caller's person; `None` for a gear's own subject, or when there
    /// is no answer.
    async fn person_of(&self, ctx: &SecurityContext) -> Option<String>;
}

/// The core's ports, through the ClientHub.
pub struct HubResolve(pub Arc<ClientHub>);

#[async_trait]
impl Resolve for HubResolve {
    async fn organization_of(&self, tenant: Uuid) -> anyhow::Result<Option<Uuid>> {
        let port = self
            .0
            .get::<dyn OrganizationOf>()
            .map_err(|e| anyhow::anyhow!("no organization port on the ClientHub: {e}"))?;
        port.organization_of(tenant).await
    }

    async fn person_of(&self, ctx: &SecurityContext) -> Option<String> {
        // A person signs in as a user; a gear's own subject, or an IDE
        // session's, is none, and asking would provision one for it.
        if !matches!(ctx.subject_type(), None | Some("user")) {
            return None;
        }
        let port = self
            .0
            .get_scoped::<dyn PersonResolver>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
            .ok()?;
        match port.resolve_caller(ctx).await {
            Ok(person) => Some(person),
            Err(e) => {
                tracing::debug!(error = %e, "audit: the caller's person did not resolve; kept without it");
                None
            }
        }
    }
}

/// Resolution, remembered a while.
pub struct Resolver {
    resolve: Arc<dyn Resolve>,
    organizations: Mutex<HashMap<Uuid, (Uuid, Instant)>>,
    persons: Mutex<HashMap<Uuid, (Option<String>, Instant)>>,
}

impl Resolver {
    pub fn new(resolve: Arc<dyn Resolve>) -> Self {
        Self {
            resolve,
            organizations: Mutex::new(HashMap::new()),
            persons: Mutex::new(HashMap::new()),
        }
    }

    /// The chain `tenant`'s events go into.
    pub async fn chain_of(&self, tenant: Uuid) -> anyhow::Result<Uuid> {
        if let Some(org) = remembered(&self.organizations, tenant) {
            return Ok(org);
        }
        let org = self
            .resolve
            .organization_of(tenant)
            .await?
            .unwrap_or(tenant);
        remember(&self.organizations, tenant, org);
        Ok(org)
    }

    /// The person behind `ctx`'s subject.
    pub async fn person_of(&self, ctx: &SecurityContext) -> Option<String> {
        let subject = ctx.subject_id();
        if let Some(person) = remembered(&self.persons, subject) {
            return person;
        }
        let person = self.resolve.person_of(ctx).await;
        remember(&self.persons, subject, person.clone());
        person
    }

    /// `events`, resolved; an organization that does not resolve fails them
    /// all, to be retried.
    pub async fn all(
        &self,
        ctx: &SecurityContext,
        events: Vec<AuditEvent>,
    ) -> anyhow::Result<Vec<Kept>> {
        let person = self.person_of(ctx).await;
        let mut kept = Vec::with_capacity(events.len());
        for event in events {
            kept.push(Kept {
                organization: self.chain_of(event.tenant).await?,
                person: person.clone(),
                event,
            });
        }
        Ok(kept)
    }
}

fn remembered<V: Clone>(map: &Mutex<HashMap<Uuid, (V, Instant)>>, key: Uuid) -> Option<V> {
    let map = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.get(&key)
        .filter(|(_, at)| at.elapsed() < REMEMBERED)
        .map(|(v, _)| v.clone())
}

fn remember<V>(map: &Mutex<HashMap<Uuid, (V, Instant)>>, key: Uuid, value: V) {
    let mut map = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Bounded by the tenants and subjects seen in ten minutes; dropped whole
    // past that, rather than aged one by one.
    if map.len() > 50_000 {
        map.clear();
    }
    map.insert(key, (value, Instant::now()));
}

/// The audit port's recorder.
pub struct Recorder {
    resolver: Arc<Resolver>,
    store: Arc<dyn Keep>,
    buffer: Arc<Buffer>,
}

impl Recorder {
    pub fn new(resolver: Arc<Resolver>, store: Arc<dyn Keep>, buffer: Arc<Buffer>) -> Self {
        Self {
            resolver,
            store,
            buffer,
        }
    }
}

#[async_trait]
impl AuditRecorder for Recorder {
    async fn record(&self, ctx: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()> {
        let kept = self.resolver.all(ctx, events).await?;
        self.store.keep(kept).await?;
        self.buffer.kept_now();
        Ok(())
    }

    async fn note(&self, ctx: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()> {
        for event in events {
            self.buffer.push(ctx.clone(), event);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
mod tests;
