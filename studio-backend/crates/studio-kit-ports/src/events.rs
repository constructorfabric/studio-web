//! The publisher seam: what another gear needs to emit a studio event
//! (`studio-events`), for a kit's gear as for the core's. The core's
//! `studio_events` re-exports both.
//!
//! Deliberately free of any producer's vocabulary. A producer states *what
//! happened* (`kind`), *to what* (`subject_type` + `subject_id`) and *who says
//! so* (`source`); the hub owns ordering (`seq`) and time. Nothing here knows
//! about tasks, repositories or IDE sessions — those are payload.
//!
//! A kit's gear also registers the kinds it publishes ([`PublishedKinds`]),
//! so the core checks them against the events catalogue without naming it.

use serde_json::Value;
use uuid::Uuid;

/// One thing that happened, as its producer sees it.
///
/// `seq` and the timestamp are NOT here: they are assigned by the hub on
/// publish, so a producer cannot forge ordering or backdate an event.
#[derive(Debug, Clone)]
pub struct StudioEvent {
    /// Who may see it. The stream never crosses this boundary.
    pub tenant_id: Uuid,
    /// What happened, dotted and past-tense: `task.running`, `task.succeeded`.
    /// Clients filter on the prefix, so keep the first segment stable.
    pub kind: String,
    /// What it happened to — `task`, `repository`, `document`.
    pub subject_type: String,
    /// The subject's id within `subject_type`.
    pub subject_id: String,
    /// The gear that observed it, for debugging and for filtering by origin.
    pub source: String,
    /// Everything type-specific. Shape is the producer's business; the channel
    /// passes it through verbatim.
    pub payload: Value,
}

impl StudioEvent {
    /// A payload-less event. Add one with [`StudioEvent::with_payload`].
    pub fn new(
        tenant_id: Uuid,
        kind: impl Into<String>,
        subject_type: impl Into<String>,
        subject_id: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        Self {
            tenant_id,
            kind: kind.into(),
            subject_type: subject_type.into(),
            subject_id: subject_id.into(),
            source: source.into(),
            payload: Value::Null,
        }
    }

    #[must_use]
    pub fn with_payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self
    }
}

/// Published to the ClientHub by the `studio-events` gear.
///
/// `publish` is deliberately **synchronous and infallible**: producers call it
/// from inside locks and from `Drop`-shaped cleanup paths, and an event that
/// cannot be delivered must never fail the operation that produced it. A
/// future broker-backed implementation spawns its own send; the caller still
/// does not wait and still cannot fail.
pub trait StudioEventPublisher: Send + Sync {
    fn publish(&self, event: StudioEvent);
}

/// The `kind`s a gear publishes under one prefix, registered by the crate
/// that publishes them (`inventory::submit!`), whatever the features it is
/// built with:
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::events::PublishedKinds {
///         gear: "studio-documents",
///         prefix: "review_request.",
///         kinds: review_kinds,
///     }
/// }
/// ```
///
/// The core's check of the events catalogue (`docs/events-catalog.md`) reads
/// every registration and names no producer: together, the registrations of
/// one prefix list exactly the kinds the catalogue lists for it. Nothing reads
/// them at run time.
pub struct PublishedKinds {
    /// The gear that publishes them, for a failure to name.
    pub gear: &'static str,
    /// The prefix every kind starts with, its dot included (`review_request.`).
    pub prefix: &'static str,
    /// Every kind, whole (`review_request.created`).
    pub kinds: fn() -> Vec<String>,
}

inventory::collect!(PublishedKinds);

/// Every registered [`PublishedKinds`].
pub fn published_kinds() -> impl Iterator<Item = &'static PublishedKinds> {
    inventory::iter::<PublishedKinds>.into_iter()
}
