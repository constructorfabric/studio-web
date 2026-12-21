# catalog_graph

The catalogue graph: the GTS vocabulary of catalogue nodes and the store they
are written to. Shared code, not a gear.

[`kits/components`](../../../kits/components/backend/src/components_catalog) (studio-components-catalog)
and [`kits/project-product`](../../../kits/project-product/backend/src/product) (studio-product) both keep their records here.
Each registers the types-registry schemas of the node types it owns and reads
and writes only those: the catalogue registers `gts::type_schemas`, the
product `gts::product_type_schemas` (`project_gear_repo`, `project_product`).
Their designs list the node types:
[studio-components-catalog](../../../docs/design/studio-components-catalog.md#31-domain-model),
[studio-product](../../../docs/design/studio-product.md#31-domain-model).

## The files

- The vocabulary and the contract are the catalogue-graph port's
  (`studio_kit_ports::catalog_graph`, ADR-0079 Amendment 4): `gts` (type ids,
  deterministic instance ids in the catalogue's own uuid5 namespace, the node
  and edge shapes, and the schemas each gear registers), `CatalogSink`, the
  in-memory `MemorySink`, and `HeldNodeTypes`, `HeldRelations` and
  `HeldMoves`, with which each gear names its node types, the model types
  they become, the relations between them, and how they move into the model
  (which type is its snapshots, which types a later version of the move
  carries); the core names none. A gear asks for its store
  with the port's `store(hub, gear, StoreChoice)`.
- `mod.rs` — the core's answer to `store`: the graph store under the model's,
  registered with the start-up sweep.
- `sink.rs` — `GraphSink` over graph-storage (`graph` feature), or a
  `MemorySink` without it.
- `model_sink.rs` — `ModelSink`, the catalogue kept as domain objects.

## Working here

- A type id is data: stored nodes carry it. The product's types keep the
  `gts.cf.studio.catalog.` prefix they had before studio-product split out;
  renaming one needs a migration of the stored nodes.
- A gear that adds a node type registers it in the types-registry from its own
  `init`, not the other gear's. In graph-storage, `GraphSink::register_types`
  registers the whole vocabulary, both gears' types, before each write.
