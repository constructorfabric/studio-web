//! The ports a Constructor Studio kit's backend uses (ADR-0079, issue #1158).
//!
//! A kit's gears live in a crate of their own that depends on this crate and
//! on external crates only. Everything here is something the core and a kit
//! must both name:
//!
//! - [`access`]: a service identity a gear vouches for in the PDP
//!   ([`access::ServiceRule`]), and the metadata types only a gear writes
//!   ([`access::GearHeldMetadata`]);
//! - [`audit`]: who did what ([`audit::AuditEvent`]), kept by the audit
//!   kit's [`audit::AuditRecorder`];
//! - [`claims`]: the core's check of a kit's claimed write routes
//!   ([`claims::RouteClaims`]);
//! - [`composition`]: which kit a gear belongs to ([`composition::KitGear`]),
//!   the API domain it serves ([`composition::ApiDomain`]), and whether it
//!   starts in this deployment ([`composition::gear_on`],
//!   [`composition::stands_down`]), answered by the core through a hook;
//! - [`tasks`]: the background-work contract (a [`tasks::TaskHandler`] and
//!   its process-wide registry) and the queue's client traits
//!   ([`tasks::TaskQueue`], [`tasks::RecentRuns`]) as the ClientHub has them;
//! - [`git`]: the Git connections a kit reads and writes repositories
//!   through ([`git::GitConnections`]), published on the ClientHub by the
//!   core's studio-connector;
//! - [`metering`]: what Studio meters ([`metering::UsageRecord`]), the
//!   recorder a use goes to ([`metering::UsageRecorder`]), and an
//!   organization's spend as the costs kit says it ([`metering::CostMeter`]);
//! - [`mcp`]: the MCP port -- a gear's tools ([`mcp::ToolSet`]), how a tool
//!   reaches Studio ([`mcp::Api`]), and this backend's API as a caller
//!   ([`mcp::api_as`]);
//! - [`model`]: the domain-model port -- an organization's effective model
//!   as a kit reads it, every piece marked with its layer
//!   ([`model::DomainModel::effective`]), and a kit's own layer brought in
//!   step ([`model::DomainModel::contribute`]), shaped for ADR-0070's
//!   layers;
//! - [`org`]: a caller acting in an organization, whether an organization is
//!   a vendor ([`org::OrganizationVendors`]), its projects
//!   ([`org::ProjectsOf`]) and who may administer it ([`org::OrgAuthority`]);
//! - [`overview`]: the Overview port -- a block a kit puts on an
//!   organization's Overview ([`overview::OverviewBlock`]);
//! - [`pagination`]: the `?offset=&limit=` pair every list takes;
//! - [`records`]: documents a gear keeps on a tenant, as itself
//!   ([`records::KitRecords`]), or through account-management with their
//!   records kept as domain objects ([`records::client_for`]);
//! - [`project`]: a project as a kit reads it -- whether the caller reaches
//!   it ([`project::ProjectReach`]), its sources and their synced files
//!   ([`project::ProjectSources`]), its configuration
//!   ([`project::ProjectConfigs`]) and its sources' history
//!   ([`project::SourceHistory`]);
//! - [`runtime`]: the kit-runtime port -- a built-in kit's function, whose
//!   routes studio-kits mounts ([`runtime::KitFunction`]), and its kit's
//!   state in a project ([`runtime::KitObjects`]).
//!
//! The core re-exports each item from the module it used to live in, so its
//! own code names them as before.
//!
//! **Versions.** A kit in its own repository depends on this crate by a git
//! tag of the Studio repository, `studio-kit-ports-v<version>` (#1200), and
//! names the Studio versions it runs in with `studio` in its `kit.json`.
//! [`VERSION`] is this crate's; `CHANGELOG.md` beside it says what each
//! release changed.

pub mod access;
pub mod audit;
pub mod claims;
pub mod composition;
pub mod git;
pub mod mcp;
pub mod metering;
pub mod model;
pub mod org;
pub mod overview;
pub mod pagination;
pub mod project;
pub mod records;
pub mod runtime;
pub mod tasks;

/// This crate's version, the `<version>` of its release tag
/// (`studio-kit-ports-v<version>`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
