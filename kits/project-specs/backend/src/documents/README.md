# studio-documents

Document management: the types a document can be, the templates and checklists
that shape it, and the documents themselves.

The design — why the gear exists, how workspaces own documents and projects
inherit them, how the catalogue overlays organization on workspace, how a
repository file is classified and analysed, the REST surface and the tables —
is [`docs/design/studio-documents.md`](../../../../../docs/design/studio-documents.md).
This README is what you need to work in the directory.

## In the assembly

- Gear `studio-documents`, capabilities `[db, rest]`, deps `account_management`,
  `types_registry`: a module of the Specs kit's crate (`project-specs-kit`,
  beside studio-spec-quality), which names the core only through
  `studio_kit_ports` (#1201). The other kits it works with (the product
  kit's proposals, the catalogue's vocabulary) are contracts between kits in
  the ports; its step of a project's creation is the creation-step port
  (`studio_kit_ports::creation`).
- Config section `gears.studio-documents`; no `database:` block means the gear
  stands down (no routes, no ports). Document types are also registered in the
  platform types-registry, so a profile that gives this gear no database also
  has no `doc.*` types — the `gts-audit` command names them rather than leaving
  you to notice an empty screen.
- `config.analyze_on_sync` (default `true`) has a source sync queue Spec
  Quality over the documents it found new or changed;
  `config.analyze_on_sync_max_documents` (default `50`) caps one sync. Neither
  does anything while studio-spec-quality ([`kits/project-specs/backend`](../..)) has no key.
- Storage is the gear's own database (`toolkit_db`/sea-orm + migrations);
  tenant access is authorized through account-management, and the records
  kept in the organization's model go through the objects port
  (`studio_kit_ports::objects`).
- The built-in templates are in [`templates/`](templates/) and the vendored
  review criteria in [`review/`](review/README.md) — refresh those from their
  source, do not edit them here.
- The project domain model (what a project's documents say; not the Studio
  domain model, [`studio-backend/src/domain_model`](../../../../../studio-backend/src/domain_model)) is served under
  `/studio-documents/v1/project-domain-model*`. The same routes under
  `/studio-documents/v1/spec-model*` are deprecated aliases, kept for the old
  prototype until 2027-03-31. Its Issues queue and readiness
  (`GET /project-domain-model/issues`, `GET /project-domain-model/readiness`) are computed in
  [`spec_model/resolve.rs`](spec_model/resolve.rs), and every fact the model
  returns carries its review key from
  [`spec_model/fact_key.rs`](spec_model/fact_key.rs). Both moved from the
  portal; the fact key must stay bit-for-bit the browser's, because stored
  reviews carry it — its tests pin keys the old browser code computed.
- The MCP tools over those routes are in [`mcp.rs`](mcp.rs)
  (`project_domain_model_issues`, `project_domain_model_readiness`,
  `project_domain_model_facts`, `project_domain_model_fact_review`,
  `project_domain_model_finding_decide`; `docs/mcp.md`).
- What would make the documentation better (`GET
  /project-domain-model/doc-quality`, the Issues table's "improves the docs"
  rows) is [`spec_model/doc_quality.rs`](spec_model/doc_quality.rs): the
  portal's entity folding (`entitiesOf`), layers, drafts and similar glossary
  pairs, moved with their tests. It folds names as the browser did
  (`fact_key::subject_key`), over the facts members did not reject. MCP tools
  `project_domain_model_doc_quality`, `project_domain_model_entity_save`,
  `project_domain_model_sentence_propose`.
- `repo_tests.rs` runs against the shared test PostgreSQL (the crate's
  `test_pg.rs`, behind the `test-support` feature, which the Studio backend
  turns on from its dev-dependencies: CI tests this crate beside it);
  `sync_analysis_tests.rs` covers what a sync queues. `data_tests.rs` keeps
  the records in the objects port's in-memory double (`MemoryObjects`).
