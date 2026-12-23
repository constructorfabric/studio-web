//! The catalogue graph's stores: graph-storage and the catalogue kept as
//! domain objects, behind the catalogue-graph port
//! (`studio_kit_ports::catalog_graph`), which holds the store's contract and
//! the in-memory store.
//!
//! Shared code, not a gear, and a neutral store: it names no type. A gear
//! keeps records here through the port's `store`, registers the types-registry
//! schemas of the node types it owns and reads and writes only those. What
//! the stores need of the types -- which ones the graph store registers and
//! lists, which ones the model keeps for which gear, the records kept apart
//! from the nodes and how they move -- they read from the port's
//! registrations ([`held`]), which the kits and the vocabulary they share
//! submit.

#[cfg(test)]
mod fixtures;
mod held;
mod model_sink;
#[cfg(test)]
mod model_sink_tests;
mod sink;

/// The types the gears that keep catalogue nodes declare for them
/// (`model_sink::needs_of`), for the kits' claims test and the declared-types
/// snapshot, the assembly's (`domain_model::gear_declared_types`): those gears
/// are the ones that register node types (`HeldNodeTypes`), so none is named
/// here.
#[cfg(feature = "assembly-tests")]
pub(crate) fn declared_needs() -> Vec<crate::domain_model::port::TypeNeed> {
    let gears: std::collections::BTreeSet<&str> =
        held::node_types().into_iter().map(|h| h.gear).collect();
    gears.into_iter().flat_map(model_sink::needs_of).collect()
}

use std::sync::Arc;

use studio_kit_ports::catalog_graph::{CatalogSink, CatalogStoresCore, StoreChoice};
use toolkit::client_hub::ClientHub;

/// The core's answer to the catalogue-graph port's `store`: the graph store
/// (or memory) under the model's, registered with the start-up sweep into
/// the model, which moves a tenant's nodes on first touch, or back when the
/// gear keeps them in the graph store.
fn store(hub: Arc<ClientHub>, gear: &str, choice: StoreChoice) -> Arc<dyn CatalogSink> {
    let graph = sink::build(hub.as_ref(), gear, choice.own_tenant);
    let held = Arc::new(if choice.in_model {
        model_sink::ModelSink::new(graph, hub, gear)
    } else {
        model_sink::ModelSink::returning(graph, hub, gear)
    });
    crate::model_sweep::register(held.clone());
    held
}

inventory::submit! { CatalogStoresCore { store } }
