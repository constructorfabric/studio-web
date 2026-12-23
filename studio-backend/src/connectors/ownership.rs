//! Whose connection a tenant may use.
//!
//! Connections are inherited downwards: a project sees its workspace's, its
//! organization's and the platform root's. Seeing one is not owning it. An
//! organization -- and anything under it -- uses only a connection held by
//! itself, one of its workspaces or one of its projects; never one held above
//! it, such as the platform's root, whose token would read (or write) the
//! organization's repositories with the platform's rights, and never another
//! organization's. The root acting for itself (the platform's own catalogue,
//! publishing to the platform's repository) uses the root's connections by
//! design: there the root is the organization.
//!
//! The rule lives here, with the connections, so every gear that acts through
//! one asks the same question: the components catalogue (walk, sources, sync,
//! declare, publish, gear repository), studio-product (scaffold, product
//! writes, repository creation) and studio-git (the proxy's upstream token).
//! `docs/design/studio-connector.md` (`cpt-studio-constraint-connector-own-connections`)
//! states it.
//!
//! The pure rule asks the tree and the connections through [`Tree`] and
//! [`Holders`], so it is tested with tables;
//! [`ConnectorService::ensure_owned`](super::service::ConnectorService::ensure_owned)
//! is the same rule over the real tree and catalogue.

use uuid::Uuid;

/// The platform's root tenant, the reason a use of a connection the
/// organization does not own is refused with, and the refusal: the
/// connector port's (`studio_kit_ports::connectors`), which the sync in the
/// Project Git kit's crate answers with too (#1201).
pub use studio_kit_ports::connectors::{
    CONNECTION_NOT_OWNED, NOT_OWNED_HINT, NotOwned, PLATFORM_ROOT_TENANT, whose,
};
/// The tenant tree as the caller reads it, and whether a tenant is an
/// organization or below it: the connector port's too, which a kit's gear
/// applies the rule's first half with (the components catalogue's sources).
pub use studio_kit_ports::connectors::{Tree, within};

/// Where connections are held. The rule over [`Holders`] is the table the
/// rule is stated and tested in; no gear asks it any more (a kit's gear asks
/// `Repositories::ensure_owned` on the core's proof), so it is compiled for
/// the tests only.
#[cfg(test)]
#[async_trait::async_trait]
pub trait Holders: Send + Sync {
    /// The tenant holding the connection a use from `tenant` would take --
    /// `connection_id`'s, or the default one when none is named. `None` when
    /// there is none.
    async fn holder_of(&self, tenant: Uuid, connection_id: Option<Uuid>) -> Option<Uuid>;
}

/// Whether a use from `tenant` through `connection_id` (or the default
/// connection, when none is named) is `org`'s to make: `tenant` is within the
/// organization and so is the tenant holding the connection. A connection
/// that cannot be found is let through: the use fails on its own, saying so.
#[cfg(test)]
pub async fn connection_is_owned(
    org: Uuid,
    tenant: Uuid,
    connection_id: Option<Uuid>,
    holders: &dyn Holders,
    tree: &dyn Tree,
) -> bool {
    if !within(org, tenant, tree).await {
        return false;
    }
    match holders.holder_of(tenant, connection_id).await {
        Some(holder) => within(org, holder, tree).await,
        None => true,
    }
}

/// The rule as a gear that acts through a connection asks it: may a use,
/// for `scope` (a project, workspace or organization -- or the root, for
/// itself), start from `tenant` through `connection_id` (or the default
/// `provider` connection when none is named)? The connector service answers
/// it over the real tree and catalogue; a test answers it from a table.
#[async_trait::async_trait]
pub trait Ownership: Send + Sync {
    async fn ensure_owned(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: Uuid,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Result<(), NotOwned>;
}

#[cfg(test)]
#[path = "ownership_tests.rs"]
mod tests;
