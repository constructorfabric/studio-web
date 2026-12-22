//! The access-rules port (ADR-0079 §4): a gear vouches for a service identity
//! of its own, and the core's PDP reads the registrations instead of naming
//! the gear; a kit declares the privileges its gears ask ([`Privilege`]), and
//! the core composes the catalogue and the seeded role ladder from them.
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

/// A role a fresh organization is seeded with, other than its owner
/// (ADR-0019 §2). The owner holds every privilege by definition (§7), so a
/// declaration never names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeededRole {
    /// `admin`: runs the organization. It holds every privilege but
    /// `access.manage`.
    Admin,
    /// `editor`: works on the organization's content.
    Editor,
    /// `viewer`: reads. It holds the `.view` privileges.
    Viewer,
}

impl SeededRole {
    /// The role's key in the access config, as a grant's `roleKey` names it.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Editor => "editor",
            Self::Viewer => "viewer",
        }
    }
}

/// A privilege a kit's gears ask (ADR-0019 §2), declared by the kit in its
/// own module. The core composes the privilege catalogue and the role ladder
/// a fresh organization is seeded with from its own privileges and the
/// declarations of the kits that are switched on. A kit that is switched off
/// contributes nothing: its privileges are not offered, and an organization
/// created while it is off is seeded without them.
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::access::Privilege {
///         kit: "acme",
///         id: "widget.manage",
///         order: 950,
///         roles: &[studio_kit_ports::access::SeededRole::Admin],
///         group: "Widgets",
///         label: "Manage widgets",
///     }
/// }
/// ```
///
/// A kit declares each privilege its gears ask, also one another kit
/// declares: the privilege is then offered while either kit is on. Two
/// declarations of one id declare it alike.
#[derive(Debug)]
pub struct Privilege {
    /// The kit that declares it, by slug.
    pub kit: &'static str,
    /// `<resource>.<action>`, as the kit's gears ask it.
    pub id: &'static str,
    /// Where it stands in the catalogue, lowest first; two privileges with
    /// one number stand by id. The core's own are numbered by family: people
    /// 100-120, access 200, connections 300-310, secrets 400-410, sessions
    /// 600, the domain model 700-720, kits 1000. A kit takes a number of its
    /// own among them.
    pub order: u16,
    /// The seeded roles that hold it, besides the owner.
    pub roles: &'static [SeededRole],
    /// The group a screen lists it under, in the kit's words (`Costs`).
    pub group: &'static str,
    /// What a screen calls it, in the kit's words (`View costs and budgets`).
    pub label: &'static str,
}

inventory::collect!(Privilege);

/// Every privilege the linked kits declare, switched on or off, in no fixed
/// order.
pub fn declared_privileges() -> impl Iterator<Item = &'static Privilege> {
    inventory::iter::<Privilege>.into_iter()
}

/// A privilege of the platform's tier a kit declares (ADR-0079 §4): answering
/// the requests of the platform's approval queue
/// (`objects::APPROVAL_REQUEST`) of the kinds it names, which the kit's gears
/// keep (the components catalogue's curators answering an organization's
/// publication request). Not an organization's privilege: no organization's
/// role holds it, and the organizations' access catalogue does not list it.
/// Held by the platform's administrators and by the people a platform
/// administrator named (`reach::TenantReach::set_platform_contributors`, the
/// core's own list); a kit grants it to nobody. The core proves it
/// (`reach::TenantReach::answer_approval`) only while the kit that declares
/// it is switched on.
#[derive(Debug)]
pub struct PlatformPrivilege {
    /// The kit that declares it, by slug.
    pub kit: &'static str,
    /// `<resource>.<action>`.
    pub id: &'static str,
    /// The approval queue's kinds its holders answer.
    pub answers: &'static [&'static str],
    /// What a screen calls it, in the kit's words.
    pub label: &'static str,
}

inventory::collect!(PlatformPrivilege);

/// Every platform privilege the linked kits declare, switched on or off, in
/// no fixed order.
pub fn declared_platform_privileges() -> impl Iterator<Item = &'static PlatformPrivilege> {
    inventory::iter::<PlatformPrivilege>.into_iter()
}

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
