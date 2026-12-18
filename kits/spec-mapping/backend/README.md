# studio-spec-mapping

From a project's specification to the gears that build it: what the
specification needs, which gears cover each need, what members decided about
the proposals, and where the product runs.

The design — why the specification is read as written, why a contract match
never shares a ranking with a word match, how a decision ranks and expires, and
the REST surface — is
[`docs/design/studio-spec-mapping.md`](../../../docs/design/studio-spec-mapping.md).
This README is what you need to work in the directory.

## In the assembly

- Gear `studio-spec-mapping`, capabilities `[rest]`, no config, no database.
  The Spec mapping kit's crate (`spec-mapping-kit`, #1201): it depends on
  `studio-kit-ports` and external crates only, and the Studio backend links
  it by path.
- It owns rules, not data. Each kind of data is read through its owner's port
  in `studio-kit-ports`, resolved per request from the ClientHub:
  - `spec_needs::SpecNeeds` — a project's workspace, the vocabulary, and
    what the project's documents need (the index the documents gear writes);
  - `catalogue::ComponentCatalog` — the components and their profiles, a
    project's code dependencies and its own gears, the organization's
    registry as it bears on the project, the engine's completion;
  - `spec_needs::MappingDecisionStore` — the decisions (the artifact graph).
- A missing port makes the routes that need it answer 503.
- It gives the documents gear its reading of a document through the reading
  hook (`spec_reading::SpecReader`, submitted in `lib.rs`).

## The files

- `reading.rs` — what a document needs, read as it is written: capabilities
  inferred from its Functional Requirements, and its non-functional statements.
  The documents gear calls it through the reading hook when it indexes a
  document; nothing else does.
- `plan.rs` — the rules: contract → evidence → gap, built first within a step,
  ranked by decisions; `deployment_profile`. Pure functions over JSON values.
- `local.rs` — the project's own gears beside the catalogue's: one candidate
  per gear (the catalogue's entry when it has one), labelled `origin: project`
  with its `path` in the repository.
- `product.rs` — the documents against the code: `product.missing` and
  `product.decided_not_built`, pure over a plan's rows and the code's crates.
- `rest.rs` — the routes, and the assembly of a project's plan from the ports.
- `org_scope.rs` — `?organization_id=`, resolved as the core's `org_scope`
  resolves it.

## Working here

- The rules are unit tests in `plan.rs` and `reading.rs`, over hand-made
  components and documents; the assembly is tested in `rest.rs`.
- `mentions` in `plan.rs` is the one word rule for both a gear's text and a
  document's: a term matches at the start of a word, never inside one.
- A change to `reading.rs` reaches a repository document on its next sync, and a
  Studio document on its next write: the result is stored in the documents
  gear's index, not computed per request.
- Checking it end to end needs the catalogue synced with the Gearbox engine:
  the recipe is in the PR that introduced the gear.
