//! The catalogue-graph port (ADR-0079 Amendment 4): the vocabulary every
//! catalogue node and edge is written in ([`gts`]), the store's contract
//! ([`CatalogSink`]) and the store a gear asks for ([`store`]).
//!
//! The components catalogue and the product keep their records in the
//! catalogue graph; each reads and writes only the node types it owns, and
//! names them with [`HeldNodeTypes`]. The
//! stores behind the contract are the core's: graph-storage, and the
//! catalogue kept as domain objects and moved there tenant by tenant
//! (ADR-0066 §8a), which keeps the types and relations each gear registers
//! ([`HeldNodeTypes`], [`HeldRelations`]) and moves them as the gear says
//! ([`HeldMoves`]). The core answers [`store`] once, with
//! `inventory::submit! { CatalogStoresCore { store } }`; in a build that
//! links no core it is a [`MemorySink`].
//!
//! Moved from the core's `catalog_graph` (which keeps the stores), #1201.

use std::sync::Arc;

use toolkit::client_hub::ClientHub;

pub mod gts;
mod sink;

pub use sink::{CatalogNodeView, CatalogSink, GraphNodeType, MemorySink};

/// A catalogue node type, the model type it becomes, and how it is named:
/// `(type id, model entity, name, description)`.
pub type ModelEntity = (&'static str, &'static str, &'static str, &'static str);

/// Node types of the catalogue graph a gear writes, registered by that gear
/// (`inventory::submit!`, ADR-0079 §4): a gear that registers none writes
/// every type no gear registers.
pub struct HeldNodeTypes {
    pub gear: &'static str,
    pub type_ids: &'static [&'static str],
    /// The model types they become, named by the gear that writes them, so
    /// the core names no kit's type.
    pub entities: &'static [ModelEntity],
}

inventory::collect!(HeldNodeTypes);

/// A relation between two catalogue node types, as the model keeps it:
/// `(edge type id, model relation, source model type, target model type,
/// verb)`.
pub type ModelRelation = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

/// What the model keeps of a gear's node types beyond the types themselves
/// ([`HeldNodeTypes`]): the relations between them, and which of their model
/// types a domain search reads. Registered by the gear that writes them
/// (`inventory::submit!`), so the core names none.
pub struct HeldRelations {
    pub gear: &'static str,
    pub relations: &'static [ModelRelation],
    /// Model types (the second element of a [`ModelEntity`]) a search reads.
    pub searchable: &'static [&'static str],
}

inventory::collect!(HeldRelations);

/// How a gear's node types move between the graph store and the model
/// beyond the types themselves ([`HeldNodeTypes`]). The core moves a
/// tenant's catalogue lazily, on its first touch while the gear runs, so
/// what the move must know of a gear's types is that gear's contribution
/// (`inventory::submit!`), and the core names none of them. A gear that
/// registers none has every node moved as a node, and nothing more on an
/// upgrade.
pub struct HeldMoves {
    pub gear: &'static str,
    /// The node type the gear keeps through the store's snapshot calls
    /// ([`CatalogSink::write_snapshots`], [`CatalogSink::snapshots`]) rather
    /// than as nodes, if any: a list of nodes leaves it out, and a move
    /// carries it through those calls.
    pub snapshot_type: Option<&'static str>,
    /// Node types the first version of the move left in the graph store. A
    /// tenant that version finished has these, and only these, moved on its
    /// next touch; a copy the model already holds is kept, since it may be
    /// newer than the one left behind.
    pub moved_on_upgrade: &'static [&'static str],
}

inventory::collect!(HeldMoves);

/// Which store a gear asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreChoice {
    /// Answer every read with the context tenant's own nodes alone, not with
    /// every tenant the caller may see: a catalogue kept per tenant asks for
    /// this.
    pub own_tenant: bool,
    /// Keep the nodes as domain objects (the gear's `storage.catalog`
    /// setting, `records::keeps_in_model`); otherwise in the graph store,
    /// what the model holds moving back.
    pub in_model: bool,
}

/// The core's answer to [`store`], submitted once, by the core.
pub struct CatalogStoresCore {
    pub store: fn(Arc<ClientHub>, &str, StoreChoice) -> Arc<dyn CatalogSink>,
}

inventory::collect!(CatalogStoresCore);

/// The store `gear` keeps its catalogue nodes in, as this deployment keeps
/// them, already registered with the start-up sweep into the model. A
/// [`MemorySink`] in a build that links no core.
pub fn store(hub: Arc<ClientHub>, gear: &str, choice: StoreChoice) -> Arc<dyn CatalogSink> {
    match inventory::iter::<CatalogStoresCore>.into_iter().next() {
        Some(core) => (core.store)(hub, gear, choice),
        None if choice.own_tenant => Arc::new(MemorySink::tenant_scoped()),
        None => Arc::new(MemorySink::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use toolkit_security::SecurityContext;
    use uuid::Uuid;

    fn in_tenant(tenant: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(1))
            .subject_tenant_id(Uuid::from_u128(tenant))
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn without_a_core_an_own_tenant_store_keeps_tenants_apart() {
        let hub = Arc::new(ClientHub::new());
        let sink = store(
            hub,
            "studio-example",
            StoreChoice {
                own_tenant: true,
                in_model: true,
            },
        );
        let node = gts::gear_node("example", json!({ "name": "example" }));
        sink.upsert(&in_tenant(1), &[node], &[]).await.unwrap();
        assert_eq!(sink.list(&in_tenant(1), None).await.unwrap().len(), 1);
        assert!(sink.list(&in_tenant(2), None).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn without_a_core_a_shared_store_answers_every_tenant() {
        let sink = store(
            Arc::new(ClientHub::new()),
            "studio-example",
            StoreChoice::default(),
        );
        let node = gts::gear_node("example", json!({ "name": "example" }));
        sink.upsert(&in_tenant(1), &[node], &[]).await.unwrap();
        assert_eq!(sink.list(&in_tenant(2), None).await.unwrap().len(), 1);
    }
}
