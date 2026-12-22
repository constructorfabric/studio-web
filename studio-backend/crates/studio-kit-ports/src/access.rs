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
//!
//! The other way round, a kit reserves a family of resource types to one
//! service of its own ([`ServiceOnlyResources`]): the PDP refuses them to
//! everybody else, a person whatever their roles or token scopes.

use std::future::Future;
use std::pin::Pin;

use toolkit::client_hub::ClientHub;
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

/// Who the one service a family of resources is reserved to is, asked on the
/// ClientHub per request ([`ServiceOnlyResources::subject`]): a gear may
/// publish it after the PDP has started.
pub type ServiceSubject =
    for<'a> fn(&'a ClientHub) -> Pin<Box<dyn Future<Output = Option<Uuid>> + Send + 'a>>;

/// A family of PDP resource types one service alone reaches: the resources of
/// a gear a kit links that work on the platform's credential, so what they
/// hold is no one person's to read or refresh. The core's PDP refuses them to
/// everybody but that service -- a person whatever their roles or token
/// scopes, a first-party token's `*` included -- and answers the service with
/// the tenant clamp, no more. A service token reaches them untyped through
/// the gateway, or typed as a service.
///
/// The kit registers it in its own module, whether or not the gear is linked
/// or the kit runs in a deployment: with the kit off nobody is the service,
/// and the family is refused to everybody.
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::access::ServiceOnlyResources {
///         kit: "example",
///         what: "the example mirror",
///         prefix: "example_mirror.",
///         actions: &["list", "get", "sync"],
///         subject: example_service_subject,
///     }
/// }
/// ```
pub struct ServiceOnlyResources {
    /// The kit that registered it.
    pub kit: &'static str,
    /// What the resources are, as the log of a refusal names them.
    pub what: &'static str,
    /// The prefix every resource type of the family starts with. Matched as a
    /// family, so a type a later version of the gear adds is refused to
    /// people from the start.
    pub prefix: &'static str,
    /// The actions the service may take. Any other is refused to everybody,
    /// the service included, until it is looked at.
    pub actions: &'static [&'static str],
    /// The subject the service's token carries; `None` when this deployment
    /// configures none, and then nobody is the service.
    pub subject: ServiceSubject,
}

inventory::collect!(ServiceOnlyResources);
