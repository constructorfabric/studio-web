//! The catalogue graph's stores: graph-storage and the catalogue kept as
//! domain objects, behind the catalogue-graph port
//! (`studio_kit_ports::catalog_graph`), which holds the vocabulary of
//! catalogue nodes (`gts`), the store's contract and the in-memory store.
//!
//! Shared code, not a gear. `studio-components-catalog` and `studio-product`
//! both keep records here, each through the port's `store`; each registers
//! the types-registry schemas of the node types it owns
//! (`gts::type_schemas`, `gts::product_type_schemas`) and reads and writes
//! only those.

mod model_sink;
#[cfg(test)]
mod model_sink_tests;
mod sink;

#[cfg(test)]
pub(crate) use model_sink::needs_of;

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
