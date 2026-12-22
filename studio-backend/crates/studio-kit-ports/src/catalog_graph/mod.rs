//! The catalogue-graph port (ADR-0079 Amendment 4): the store's contract
//! ([`CatalogSink`]), the shapes it reads and writes ([`GtsNode`],
//! [`GtsEdge`]), and the store a gear asks for ([`store`]).
//!
//! The kits that keep records in the catalogue graph (the components
//! catalogue and the product) write them in a vocabulary of their own: the
//! node and edge types, their deterministic ids and schemas, and the records
//! they keep apart from their nodes. It is the crate they share
//! (`kits/shared/catalog-graph`), not this port's, and the stores name none of
//! it: each gear says what the stores need to know through the registrations
//! here. [`GraphVocabulary`] gives the graph store the types to register and
//! list; [`HeldNodeTypes`] and [`HeldRelations`] give the model the types and
//! relations each gear writes; [`HeldMoves`] says how they move into the model
//! (which records are kept by day, which types a later version of the move
//! carries); an [`Apart`] describes a type of records kept beside the nodes.
//!
//! The stores behind the contract are the core's: graph-storage, and the
//! catalogue kept as domain objects and moved there tenant by tenant
//! (ADR-0066 §8a). The core answers [`store`] once, with
//! `inventory::submit! { CatalogStoresCore { store } }`; in a build that
//! links no core it is a [`MemorySink`].
//!
//! Moved from the core's `catalog_graph` (which keeps the stores), #1201; the
//! vocabulary moved on to the kits' shared crate in wave 3d of
//! `docs/design/core-names-no-kit.md`.

use std::sync::Arc;

use serde_json::Value;
use toolkit::client_hub::ClientHub;

mod nodes;
mod sink;

pub use nodes::{
    GtsEdge, GtsNode, OWNED_NODE_FAMILY, STATIC_EDGE_FAMILY, graph_edge_type_id,
    graph_node_type_id, leaf_type_id,
};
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
    /// The records the gear keeps by day apart from its nodes
    /// ([`Kept::Daily`]), if any: a list of nodes leaves their type out, and
    /// a move carries them through the store's calls for records kept apart
    /// ([`CatalogSink::write_apart`], [`CatalogSink::read_apart`]). Their
    /// type is one of the gear's [`HeldNodeTypes`].
    pub daily: Option<&'static Apart>,
    /// Node types the first version of the move left in the graph store. A
    /// tenant that version finished has these, and only these, moved on its
    /// next touch; a copy the model already holds is kept, since it may be
    /// newer than the one left behind.
    pub moved_on_upgrade: &'static [&'static str],
}

inventory::collect!(HeldMoves);

/// One type of records a gear keeps beside its catalogue nodes but apart
/// from them: a list of nodes leaves them out, nothing in one is embedded,
/// and a read finds them by fields of their payload
/// ([`CatalogSink::write_apart`], [`CatalogSink::read_apart`],
/// [`CatalogSink::delete_apart`]). Described by the crate that defines the
/// type, so the stores name none.
#[derive(Debug)]
pub struct Apart {
    /// Their node type.
    pub type_id: &'static str,
    /// The payload field, a string, a read names a record's subject by.
    pub subject: &'static str,
    /// Where they are kept, and how a read finds them.
    pub kept: Kept,
    /// What the graph store calls one, made from its payload.
    pub name: fn(&Value) -> String,
}

/// Where records kept apart live ([`Apart`]).
#[derive(Debug, Clone, Copy)]
pub enum Kept {
    /// One subject's record of one day: a read asks for a range of days, of
    /// one subject or of every one. Kept where the gear keeps its catalogue,
    /// in the graph store or the model, and moved with it.
    Daily {
        /// The payload field, an integer, that holds the record's day.
        day: &'static str,
        /// The id the first version of the move into the model gave a record
        /// it carried, made from the record's payload. Later versions write a
        /// record under its own id; the ids the first one wrote stay
        /// readable.
        first_move_id: fn(&Value) -> String,
    },
    /// Kept in the graph store whatever the gear's storage: a large payload
    /// (an image, say) that nothing reads through the model. Written one at a
    /// time, read a small page at a time, and only the reading tenant's own.
    InGraph,
}

/// A vocabulary of catalogue node and edge types as graph-storage keeps them,
/// registered by the crate that defines it (`inventory::submit!`). Before a
/// write the graph store registers every linked vocabulary's ontology
/// entries in one batch, and a list of nodes reads every linked
/// vocabulary's node types; the store names none of them.
pub struct GraphVocabulary {
    /// The node types a list of nodes reads: every one but the records kept
    /// apart ([`Apart`]).
    pub node_types: &'static [&'static str],
    /// Its graph-storage ontology entries, every node and edge type, each
    /// derived from its family ([`OWNED_NODE_FAMILY`], [`STATIC_EDGE_FAMILY`]).
    pub schemas: fn() -> Vec<Value>,
}

inventory::collect!(GraphVocabulary);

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

    fn item(name: &str) -> GtsNode {
        GtsNode {
            type_id: "gts.cf.studio.example.item.v1~",
            instance_id: format!("item-{name}"),
            value: json!({ "name": name }),
        }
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
        sink.upsert(&in_tenant(1), &[item("example")], &[])
            .await
            .unwrap();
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
        sink.upsert(&in_tenant(1), &[item("example")], &[])
            .await
            .unwrap();
        assert_eq!(sink.list(&in_tenant(2), None).await.unwrap().len(), 1);
    }
}
