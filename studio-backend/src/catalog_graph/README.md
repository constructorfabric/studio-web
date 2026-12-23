# catalog_graph

The catalogue graph's stores: graph-storage, and the catalogue kept as domain
objects. Shared code, not a gear, and neutral: it names no node type.

[`kits/components`](../../../kits/components/backend/src/components_catalog) (studio-components-catalog)
and [`kits/project-product`](../../../kits/project-product/backend/src/product) (studio-product) both keep their records here,
in the vocabulary of the kits' shared crate
[`kits/shared/catalog-graph`](../../../kits/shared/catalog-graph) (`catalog_graph::gts`).
Each registers the types-registry schemas of the node types it owns and reads
and writes only those: the catalogue registers `gts::type_schemas`, the
product `gts::product_type_schemas` (`project_gear_repo`, `project_product`).
Their designs list the node types:
[studio-components-catalog](../../../docs/design/studio-components-catalog.md#31-domain-model),
[studio-product](../../../docs/design/studio-product.md#31-domain-model).

## The files

- The contract is the catalogue-graph port's
  (`studio_kit_ports::catalog_graph`, ADR-0079 Amendment 4): the node and edge
  shapes and the graph-storage families, `CatalogSink`, the in-memory
  `MemorySink`, and the registrations the stores read: `GraphVocabulary` (the
  types the graph store registers and lists), `HeldNodeTypes`,
  `HeldRelations` and `HeldMoves`, with which each gear names its node types,
  the model types they become, the relations between them, and how they move
  into the model (which records it keeps by day apart from its nodes, which
  types a later version of the move carries). A record kept apart is
  described by an `Apart` the call carries. A gear asks for its store with
  the port's `store(hub, gear, StoreChoice)`.
- `mod.rs` — the core's answer to `store`: the graph store under the model's,
  registered with the start-up sweep.
- `held.rs` — the registrations the stores read; a test gives its own.
- `sink.rs` — `GraphSink` over graph-storage (`graph` feature), or a
  `MemorySink` without it.
- `model_sink.rs` — `ModelSink`, the catalogue kept as domain objects.

## Working here

- A type id is data: stored nodes carry it. The product's types keep the
  `gts.cf.studio.catalog.` prefix they had before studio-product split out;
  renaming one needs a migration of the stored nodes. So are the markers of
  the move into the model (`catalog-moved-v1`, `catalog-moved-v2`) and the
  ids its first version gave the records it carried, which the gear's
  description of them makes (`Kept::Daily::first_move_id`).
- A gear that adds a node type registers it in the types-registry from its own
  `init`, not the other gear's. In graph-storage, `GraphSink::register_types`
  registers every linked vocabulary, both gears' types, before each write.
- The stores' tests run on types of their own (`held::testing::hold`), not on
  a kit's.
