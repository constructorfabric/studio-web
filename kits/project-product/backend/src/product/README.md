# studio-product

What a project builds out of gears: the repository its gears live in, the
gears picked for its product, and what the Gearbox engine says about them. It
also writes a new gear's skeleton into the project's repository and relays the
gear corpus to IDEs that cannot clone it themselves.

The design — why this split from the catalogue, the engine shared with the IDE,
the deprecated paths, the REST surface and the two node types — is
[`docs/design/studio-product.md`](../../../../../docs/design/studio-product.md).
This README is what you need to work in the directory.

## In the assembly

- Gear `studio-product`, capabilities `[db, rest]`, deps `types_registry`,
  `account_management`. A `database:` section (`studio_product`) keeps a
  product's description by revision (ADR-0053; `descriptions.rs`,
  `description_service.rs`, `descriptions_rest.rs`); otherwise the `STUDIO_GEARBOX_*` variables
  are read in [`gearbox.rs`](gearbox.rs); Gearbox is off unless
  `STUDIO_GEARBOX_WORKDIR` is set (the chart's `backend.gearbox`).
- One record per project, `project_product`, kept in the catalogue graph
  through the catalogue-graph port (`studio_kit_ports::catalog_graph::store`),
  in the vocabulary of [`kits/shared/catalog-graph`](../../../../shared/catalog-graph); the old `project_gear_repo`
  is still read, and folded into the project's sources (ADR-0060). Their type
  ids keep the `gts.cf.studio.catalog.` prefix, because stored nodes carry them;
  this gear registers them (`catalog_graph::gts::product_type_schemas`).
- A project's repositories are its one list of sources (`project.config`
  `sources[]`, [`project_sources.rs`](../../../../../studio-backend/src/project_sources.rs)), with no
  hidden main one (ADR-0060). `gears_here` marks where "Create a gear" writes,
  `publish_here` where a published `product.gdl` goes (none: Studio keeps the
  revisions only), and the description travels with its *home* source (the
  `publish_here` one, else the first with a connection), where its `path(...)`
  sources resolve.
- Routes under `/studio-product/v1`. Three old paths under
  `/studio-components-catalog/v1/gearbox/` (`catalogue` and the two corpus
  relay routes) are registered here too, deprecated, for IDEs and desktop
  clones from before the move: `register_legacy_routes` in [`rest.rs`](rest.rs).
- [`port.rs`](port.rs) answers the contracts between kits another kit reads
  gears through (`studio_kit_ports::gears`, ADR-0079 Amendment 4): the
  Gearbox engine published at `init` (`GearEngine`), a project's gear
  repository and picks (`ProjectGears`) and the gear writes (`GearWrites`:
  Declare it, Create a gear, Publish, a tag), which
  [`components_catalog`](../../../../components/backend/src/components_catalog) asks for. The catalogue's
  answer this gear reads, an organization's gear repository, is the same
  port's `OrganizationGearRepository`; no kit's crate names the other's.
- An organization's plain explanations of gears (`/gear-explanations`) are
  one account-management metadata row on the organization,
  `cf.studio.product.gear_explanations.v1~`, declared in every
  `config/*.yaml` and written only by this gear, as the service
  (`studio_authz_plugin::GEAR_HELD_METADATA`). A generated one comes from
  `studio_kit_ports::models::ModelProviders::complete` on the caller's key.
- Repository reads and writes go through the core's repository port
  (`studio_kit_ports::repositories::Repositories`, answered by
  [`connectors`](../../../../../studio-backend/src/connectors)), always on
  the core's proof that the caller or the run reaches the project's
  organization (`studio_kit_ports::reach::Reached`); the corpus checkout is
  `studio_kit_ports::git_checkout`; the corpus relay is
  [`git_relay.rs`](git_relay.rs), a copy of the Project Git kit's
  smart-HTTP plumbing, so this gear names no kit's crate (ADR-0079).

## The files

- `service.rs` — `ProductService`: the project's product record; its sources
  as write targets -- `home_target` (the source the description travels
  with), `publish_target` (the one marked `publish_here`), `gears_target` (the
  one marked `gears_here`; the old gear repository folded in by
  `fold_legacy_gear_repo`); create a repository.
- `sources_lock.rs` — what a description says about its sources: the
  `source(...)` scan, the refusal of one repository named twice (ADR-0060
  §2), and the lock a revision keeps -- each source's commit at save -- with
  the refs a dev or a protected build takes (`build_refs`, §3).
- `save_guard.rs` — a save composes from the whole record, and is refused
  when it would still drop a picked gear or the frontend the latest revision
  had (§4).
- `skeleton.rs` — the canonical starter gear. `scaffold.rs` — one branch, one
  commit, and optionally a pull request, through the connection's
  `connectors::sdk::Repository`; the provider API is the driver's
  (`connectors/github_write.rs`).
- `project_roots.rs` — the gears an organization's projects keep in their own
  repositories: each project's `product.gdl` (at its repository's root) is
  read from a clone of the source it is already connected by; its
  `source(id, at = path("…"))` directories become roots of the
  organization's corpus, after its gear repositories, and the gears it names
  are the project's product (`GET …/projects/{id}/product` answers them, with
  `from_file`). No second "gear repository" connection for a project that
  holds its gears. Read with the organization's roots (`gear_roots::scope_for`).
- `gearbox.rs` — the corpus checkout, the engine catalogue, extension points,
  completion, the preview, the corpus relay's upstream. The preview is two
  steps: `describe` renders the text from the catalogue alone, `check` runs
  the engine on it (one at a time). A save keeps what `describe` made before
  `check` runs, and `rest.rs` runs the check on a task of its own that keeps
  the verdict under `checks.<profile>`; a save answers within
  `SAVE_ANSWERS_WITHIN` (20 s), inside the gateway's fixed 30 s, with
  `checking: true` if the check is still running (ADR-0053, amendment
  2026-11-04). The same text saved again is the latest revision, never a
  conflict (`descriptions::settled`), so a client may resend a lost save.
  The project's own repository (the home) is one root of the check: every
  corpus root of the same repository gives way to it (`of_home`), and the
  description's copy of it is that root, so the engine scans it once. A
  request reads the server's clone of it as it is (`home_with(.., false)`);
  only a queued check fetches.
- `check_task.rs` (a child of `rest.rs`) — `product.check` on studio-tasks:
  `POST product-check-runs` queues the check of the latest saved revision and
  answers at once; the run keeps the verdict under `checks.<profile>` (with
  `checked_at`, the revision, the home commit, the first diagnostics) and its
  own state under `check_runs.<profile>` (with the cause when it failed). The
  Product page shows the kept verdict and queues a check only when it is
  about another text, or on Check now.
- `explanations.rs` — gears in plain words: the stored row, the model's
  question and the cleanup of its answer, and the rule that a model never
  writes over a person's words unless asked. `explanations_rest.rs` (a child of
  `rest.rs`) — its three routes.
- `gear_match/` and `gear_match_rest.rs` — which gears the gears-matcher
  service reads in a project's specifications: its client and config
  (`config.gears_matcher`, optional: 503 without it), the
  `product.gear_match` run on studio-tasks, the matches and the members'
  decisions and answers in `studio_product_gear_matches` / `_notes` (`m0003`),
  and the report read per requirement. Design:
  [`docs/design/product-gear-match.md`](../../../../../docs/design/product-gear-match.md).
  The code is this gear's; the Gears matcher kit (`gears-matcher`, opt-in)
  claims its writes and tools, so they answer `KIT_NOT_INSTALLED` where the
  kit does not apply (ADR-0072).
- `assembly.rs` and `assembly_rest.rs` — how a product is assembled
  (ADR-0072, ADR-0074): the strategies the installed kits provide
  (`spec_mapping` from Spec mapping, `gears_matcher` from Gears matcher; by
  hand, `manual`, with neither), the organization's default and a project's
  choice in `studio_product_assembly_strategies` (`m0004`), and the rule that
  falls back where a chosen strategy's kit does not apply or the service is
  not configured.
- `gear_match/usage.rs` and `gear_match_usage_rest.rs` — how the
  organization's projects use the matcher (`GET gear-match-usage`), counted in
  SQL, with a live check of the service's `/v1/info` kept 30 s.
- `gear_match/settings.rs` and `gear_match_settings_rest.rs` — the
  service's run settings (`GET`/`PUT gears-matcher-settings`): provider,
  models and call bounds passed through to its `/v1/settings`; the
  organization's own service is its administrator's to change, the
  deployment's shared one a platform administrator's. Never a key.
- `rest.rs` — the routes, including where a new `product.gdl` is written
  (`product_path_for`: `products/<id>/product.gdl`, or where it already is).

## Working here

- The engine is a CLI read as JSON (`--format json`); the backend, session and
  desktop images download it from the same constructorfabric/gearbox release
  (`STUDIO_GEARBOX_RELEASE`, its commit `STUDIO_GEARBOX_REF`, each archive's
  SHA-256 pinned). Bump them together, then run the ignored
  `the_pinned_engine_reads_the_corpus_and_resolves_what_studio_writes` with the
  new binary and the corpus: the parsers default what they do not find, so a
  changed output shape shows up only there.
- The deprecated paths go once no supported desktop release reads them; the IDE
  already asks `/studio-product/v1/gearbox/catalogue` first.
- `ComponentCatalog::engine_completion`, which spec-mapping calls, still lives
  on the catalogue's port and calls this engine; it is to move here.
