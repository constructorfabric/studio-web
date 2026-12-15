//! The ports a Constructor Studio kit's backend uses (ADR-0079, issue #1158).
//!
//! A kit's gears live in a crate of their own that depends on this crate and
//! on external crates only. Everything here is something the core and a kit
//! must both name:
//!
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
//! - [`org`]: a caller acting in an organization, and whether an
//!   organization is a vendor ([`org::OrganizationVendors`]);
//! - [`pagination`]: the `?offset=&limit=` pair every list takes.
//!
//! The core re-exports each item from the module it used to live in, so its
//! own code names them as before.

pub mod composition;
pub mod git;
pub mod org;
pub mod pagination;
pub mod tasks;
