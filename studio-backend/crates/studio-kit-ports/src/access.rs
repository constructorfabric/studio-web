//! The access-rules port (ADR-0079 §4): a gear vouches for a service identity
//! of its own, and the core's PDP reads the registrations instead of naming
//! the gear.
//!
//! A service beside Studio that works in projects' tenants on nobody's behalf
//! (the spec-graph service indexing a project's documents) signs in with a
//! client-credentials token of its own. A [`ServiceRule`] narrows that subject
//! to the resource types it lists, in a target tenant the request names, where
//! the rule's kit applies. The gear registers it in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::access::ServiceRule {
//!         gear: "studio-spec-graph",
//!         subject: config::service_subject,
//!         resource_types: &[...],
//!         kit: "spec-graph",
//!     }
//! }
//! ```

use uuid::Uuid;

/// One service identity a gear vouches for.
pub struct ServiceRule {
    /// The gear that registered it: a switched-off kit's gear vouches for
    /// nobody.
    pub gear: &'static str,
    /// The subject the service's token carries, when this deployment
    /// configures one. `None` means the rule names nobody and admits nothing.
    pub subject: fn() -> Option<Uuid>,
    /// The PDP resource types the service may touch, every action on them.
    pub resource_types: &'static [&'static str],
    /// The kit that has to apply where the service acts.
    pub kit: &'static str,
}

inventory::collect!(ServiceRule);

/// Tenant-metadata documents only one gear writes (ADR-0043, ADR-0079 §4):
/// the gear checks who may change them, then writes as the service, and the
/// core's PDP refuses anybody's own write of them. A kit's gear registers its
/// own in its module; the core's records port
/// ([`crate::records::KitRecords`]) answers a gear only for the types it
/// registered here.
pub struct GearHeldMetadata {
    /// The gear that registered it.
    pub gear: &'static str,
    /// Full GTS ids of the tenant-metadata types only that gear writes.
    pub type_ids: &'static [&'static str],
}

inventory::collect!(GearHeldMetadata);

/// Who the artifact sync is when it reads through the GitHub mirror (#1094).
///
/// The gear that runs the sync registers this in the ClientHub as
/// `dyn MirrorSyncSubject`; the PDP asks it per request. No registration, or
/// `None`, means nobody is the sync and every mirror request is refused.
#[async_trait::async_trait]
pub trait MirrorSyncSubject: Send + Sync {
    /// The subject the sync's client-credentials token carries.
    async fn subject_id(&self) -> Option<Uuid>;
}
