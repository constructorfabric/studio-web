---
type: design
status: accepted
owner: studio-team
---

# Technical Design — the core names no kit

- [ ] `p2` - **ID**: `cpt-studio-design-core-names-no-kit`

**What this covers.** The rule is that the core names no kit: with any kit
switched off, the core works and its tests pass
([ADR-0068](../adr/0068-studio-is-a-shell-and-everything-inside-it-comes-from-kits.md),
[ADR-0079](../adr/0079-core-knows-no-kit-kits-contribute-through-core-ports.md)).
This document is the baseline of where the core still names a kit, taken on
2026-12-21, and the waves that remove it. Later waves work from its tables.
The summary, the ratchets and the proof jobs are in
[studio-kits §3.31](studio-kits.md#331-the-core-names-no-kit).

## 1. The ratchets

Three checks hold what is left. Each reads the kits' names from the kits
themselves, so a kit added later is looked for without editing a list.
Each counts, file by file and name by name, and holds the counts to an
allowlist that can only shrink: a count above a line's fails (a new
reference), and so does a count below it or a line the code no longer has
(a stale line).

| ratchet | reads | vocabulary from | allowlist |
|---|---|---|---|
| backend, production | `studio-backend/src/**` outside `#[cfg(test)]` items and test files, and the data files production code compiles in | every `kits/*/kit.json` and `kit_registry/builtin/*.kit.json`; every kit crate's `Cargo.toml` and its production code; the official shelf's slugs (`studio-backend/shelves/official.json`) | `studio-backend/src/assembly/core_kit_allowlist.txt` |
| backend, tests | test files, `#[cfg(test)]` items, the data files only tests read (`mcp/tools_order.txt`, `kit_registry/golden/*`) | the same | `studio-backend/src/assembly/core_kit_allowlist_tests.txt` |
| frontend | `src-app/app/**`, `src-app/mfe_packages/*` (generated `*.gen.ts` aside), `scripts/**`, tests and comments aside | every `kit.json`, every kit MFE's `mfe.json`, the core's `api_contract::DOMAINS` | `studio-frontend/src-app/app/shellNamesNoKit.allowlist.txt` |
| frontend imports | every import in the core's frontend, tests included, and in each kit's packages (`kits/<slug>/{mfe,mfe-*,shell,shared}`) | the kits' package names; each `kit.json` `requires` | `studio-frontend/src-app/app/kitImports.allowlist.txt` |

The backend's reader is `studio-backend/src/assembly/core_kit_names.rs`; its
tests are in `core_kit_tests.rs`, and it reads Rust through the same lexer
as `build.rs` (`studio-backend/build/rust_code.rs`). The frontend's is
`studio-frontend/src-app/app/shellNamesNoKit.test.ts`; the rule on imports
is `studio-frontend/src-app/app/kitImports.test.ts`: the core imports no
kit's package and no kit's folder, and a kit imports another kit's package
only when its `kit.json` requires that kit. Its list is
`file package  # class: reason`, and a line no import needs fails too.

### 1.1 The names, and how each is looked for

A kit's name is looked for in the form that cannot be an ordinary word, so
that `delivery`, `audit` or `components` in a sentence do not flood the
lists.

| name | read from | looked for as |
|---|---|---|
| slug (`project-git`, `ide`) | `kit.json` `slug`; backend only, each `slug` of the official shelf's file | a token inside a string; a one-word slug only as a whole string, and as `kits/<slug>/` or `<slug>.kit.` |
| gear and REST domain (`studio-llm`, `studio-environments`) | the crates' `#[toolkit::gear(name = …)]` and `ApiDomain(…)`, `kit.json` gears, routes, permissions and inbox paths, minus the core's gears and `api_contract::DOMAINS` | a token inside a string (`/studio-llm/v1/…`; not inside `studio-llm-proxy`) |
| crate (`ide_kit`, `ide-kit`) | the kit crate's `[package] name` | an identifier in code; a token inside a string |
| task type (`catalog.sync`) | the crates' `const …TASK_TYPE: &str` and `task_type: "…"` | a token inside a string, not inside a longer dotted name |
| inbox source (`review-requests`) | `kit.json` `inbox[].id` | a token inside a string |
| MCP tool (`deploy_request`) | `kit.json` `mcp_tools` and `gears[].mcp_tools` | a token inside a string; a one-word tool as a whole string |
| screen route and tab (`/space`, `specs`) | `kit.json` `screens[].route`, a kit MFE's `presentation.route` | the route at a string's start; its tab (last segment) as a whole string, unless the shell draws a screen there or it is a level or placement word |
| screen package (`spec-graph-mfe`) | `kit.json` `screens[].mfe`, a kit folder's MFE package | a token inside a string |
| privilege (`cost.*`) | the crates' `const …PRIVILEGE…: &str`, when its resource is a word of that kit's names and of no core gear's | the whole string `<resource>.<action>` |
| type namespace (`cf.studio.kit_mna.`, `cf.studio.usage.`) | the slug and each kit gear's name | the prefix inside a string |
| driver instance id (`cf.studio._.gitea_connector.`) | the crates' `const …INSTANCE_ID: &str` | the prefix inside a string |
| a kit gear's module under `src/` (`crate::quotas`) | `KIT_GEARS` in `core_kit_tests.rs` | a `crate::<module>::…` path (in the crate root, a bare `<module>::…`) |
| model type (`pull-request`, `pullRequest`), GTS namespace (`constructor_studio.releases.`) | frontend only: `kit.json` `model.types`, a kit MFE's ids | a token, or a whole string for a one-word type; the namespace's prefix |

### 1.2 The allowlists

One line per file and name: `file token count  # reason`. The reason is for
the reader and carries the line's class from the tables below; every class C
line has one. A kit's code still in the core's tree (`src/quotas/`) is
class A by default.

Sizes on 2026-12-21: see [studio-kits §3.31](studio-kits.md#331-the-core-names-no-kit).

Other work moves the counts without adding a reference (a line moved, a
file split). After a rebase, rewrite the lists from the code; each line's
reason is kept:

```sh
# studio-backend/
UPDATE_KIT_ALLOWLIST=1 cargo test -p cf-studio-backend --lib assembly::core_kit
# the same from the repository root, where cargo cannot link on the host:
# the check container writes the lists back into the working tree
scripts/backend-gate.sh --raw "UPDATE_KIT_ALLOWLIST=1 cargo test -p cf-studio-backend --lib assembly::core_kit"
# studio-frontend/
UPDATE_KIT_ALLOWLIST=1 npx vitest run --config src-app/vitest.config.ts app/shellNamesNoKit.test.ts
```

The scan reads the files, not the compiled code. Since wave 5a the core
links no kit and has no kit features, so the command takes none; the gate's
own feature set (`theia-bridge,github-mirror`) reaches only the assembly.

A rewrite that adds a line is a new reference: review it as one.

### 1.3 The proof jobs

The ratchets read the code. The proof boots it:
[`scripts/core-boot-proof.mjs`](../../scripts/core-boot-proof.mjs), a
step of `test-backend` in `.github/workflows/studio-delivery.yml`,
blocking since wave 7. It takes the smoke step's binary, starts the graph PostgreSQL
image, runs `bootstrap --apply` and boots `config/postgres.yaml` with
`STUDIO_EDITION=studio STUDIO_KITS_ENABLED=none`. It then checks:

1. no kit gear starts: each kit gear says in the log that it does not
   start, and no kit's REST domain answers;
2. MCP `tools/list` lists no tool a kit declares and no tool of a kit gear;
3. the core's routes answer: organizations, projects, connectors, the kit
   catalogue, the edition, events, sessions, the person;
4. the log has no `ERROR` line;
5. an organization made after boot has none of a kit's model: no type or
   field of origin `kit`, no `shows` tab onto a type a kit declares; and
   `GET /studio-connector/v1/providers` lists no kit's provider (wave 12).
   Where the token may not make an organization, the platform's model is
   read, and the proof says so.

Each failed check is printed with what came back, and the step summary
lists them (or says the proof passed). `CORE_PROOF_PG_EXTERNAL=1` runs it
against a PostgreSQL already listening on `127.0.0.1:5433`. Run it where
`/etc/machine-id` exists, as on CI's runners: without it the toolkit logs
an `ERROR` as it derives the node's id, and check 4 fails. In a container,
mount one.

On 2026-12-21 the core booted with every kit off: no kit REST domain
answered, `tools/list` held 70 tools and none of a kit, and the core's
routes answered. The proof failed on two things: `studio-dependency-map`
did not say in the log that it stands down, and mini-chat logged an error
because its thread-summary model was not in the model catalogue (the
profile named none, and the gear asked for a model of its own choice).
Both were fixed on 2026-12-22: `studio-dependency-map` asks `stands_down`
at `init`, and each profile names the summary model its catalogue lists
(`config_expansion_tests::every_profiles_thread_summary_model_is_in_its_catalogue`
holds them to it). The Gitea kit's `studio-gitea`, a gear of that day,
did not say it stands down either; wave 7 made it ask too and the step
blocking. Since then the proof passes: no kit REST domain answers,
`tools/list` holds 72 tools and none of a kit, the core's routes answer,
each of the 25 kit gears says it does not start, and the log has no
`ERROR` line.

The compile proof is in place since wave 5c: the core
(`cf-studio-backend`) depends on no kit's crate, so no build of the binary
links a kit through it, and `cargo tree -p cf-studio-backend -e
normal,build` names no `-kit` crate
(`assembly::core_kit_tests::the_core_depends_on_no_kit_crate` checks the
manifest, since wave 5a). Its tests link none either: its
dev-dependencies name no kit (`the_core_tests_link_no_kit`), and
`cargo test -p cf-studio-backend` runs with no kit linked (§3, wave 5c).
A test of the core over the kits the binary links is the assembly's
(`sb/assembly/src/core_over_kits/`). The compile proof is tests, so it
blocks with `cargo test`. The frontend proof (a build without the `kits/*/mfe`
workspaces, the shell's and core MFEs' tests, an e2e smoke) is not built
yet. Wave 7 made the boot proof blocking; the allowlists stay as ratchets
until the reworks §3 lists empty them.

## 2. The baseline (2026-12-21)

Paths: `sb/` = `studio-backend/`, `fe/` = `studio-frontend/src-app/`,
`M/` = `fe/mfe_packages/`. Classes:

- A = a kit's code in the core;
- B = the core names a kit but could be neutral;
- C = acceptable;
- D = the owner's decision. Every D item is decided (§2.5); the class
  column shows what it became.

### 2.1 Backend, production code

| file:line | names | class | change | size | depends |
|---|---|---|---|---|---|
| ~~`sb/src/quotas/**`, `kit_registry/builtin/quotas.kit.json`, `lib.rs:58`~~ | quotas kit gear in src | A | **done** (wave 2a): the Limits kit's gear is the crate `quotas-kit` in `kits/quotas/backend`, which names the core only through the ports; the admission port is `studio_kit_ports::admission`, on the core's proof of the organization (`&Reached`); the kit claims `organization_limits` | M | – |
| ~~`sb/src/ide_theia/mod.rs`, `ide_vscode/mod.rs`, `lib.rs:33-34`~~ | ide-theia / ide-vscode runtimes | A | **done** (wave 2b): the runtimes are the ide kit's (`kits/ide/backend/src/runtimes/`), registered through the IDE runtime port; `ide_runtime.rs`, `ide_bridge.rs` stay (port); the core's tests run on runtimes of their own (`ide_runtime::testing`) | M | – |
| ~~`sb/src/ide_bridge.rs:20`, `assembly/manifest.rs:236-240`, `Cargo.toml:30,36`~~ | theia-bridge / theia-event-broker features | B | **done** (wave 2b): the ide kit owns `theia-bridge` and `theia-event-broker`; the core's features of the same names only forward to them, for the builds that pass them to the core; the core asks the ports whether an `IdeBridge` gear is linked (`ide::IdeBridgeGear`) and which kit features the build has (`composition::LinkedFeature`), and compiles nothing on them | S | IDE move |
| ~~`sb/src/connectors/research.rs`, `research_account.rs`, `plugins/research/`, `gts.rs:68`~~ | Research driver | A (was A/D) | **done** (wave 2c): the driver, its two calls of Research and `research-connector-plugin` are the kit's crate's; the kit registers the driver under its slot and stands it down with the kit off; its sign-in comes through the connector-driver port (`ProviderDriver`, `studio_kit_ports::oauth`); delivery reads the connections through `ConnectionCatalog` (§2.5) | M | – |
| `sb/src/connectors/gts.rs:46`, `mod.rs:191-197`, `gts_inventory.rs:187` | Gitea instance id as source host | B | Gitea kit submits a `DriverSlot` marked as a source host | S | – |
| `sb/src/connectors/assembly_service.rs:7-10,147` | `gears-matcher/v1` contract | B | from the kit's `assembly_strategy` | S | – |
| ~~`sb/src/registered_gears.rs:26-48`~~ | `use <kit>_kit as _;` ×20 | B | **done** (wave 1, then 5a): the kits' crates are linked by the assembly (`sb/assembly/build.rs`, `linked_kits.rs`), which the core does not include | S | – |
| `sb/src/studio_session/service.rs:638-645` | assistant's `/studio-llm/...` route and env | B | a "session env" port filled by the assistant kit | S | – |
| ~~`sb/src/access_config.rs:53-84`, `organizations/ci.rs:39`, `M/admin-mfe/src/model/access.ts:76-87`~~ | `document.*`, `component.registry`, `environment.manage`, `cost.*` | B | **done** (wave 3a): each kit declares the privileges its gears ask (`studio_kit_ports::access::Privilege`); the core composes the catalogue and the seeded ladder from its own and the switched-on kits' declarations, and a switched-off kit contributes nothing; who may choose the CI is the delivery kit's registration (`org::CiPrivilege`); the admin MFE names a kit's privilege in the words the access catalogue's `kit_privileges` carry | M | – |
| ~~`sb/src/organizations/status.rs:178-430,634-720`, `project_path.rs:50-60,350-380`, `rest.rs:1846-1890`, `kit_registry/manifest.rs:234`~~ | path steps, signals and stages of 5 kits | B (was D→B) | **done** (wave 3b): each kit words its steps, signals, unread sources and stages from the facts read once (`studio_kit_ports::status::StatusWords`, on its `ProjectKitParts`) and gives each stage its place (`PathStage::number`); the core keeps the shell's own (repositories, a refused connection, Sources) and only assembles; a next step's `done_when` is `repos` or a step a linked kit declares (§2.5) | L | – |
| ~~`sb/src/organizations/rollups.rs:64,176,429-470`, `overview.rs:215-331`, `rest.rs:1204-1513`~~ | `spec_finding`, `open_findings`, `phase` columns | B | **done** (wave 3b): each kit fills its columns of a project's row (`studio_kit_ports::rollups::RowContributor`), asked once per workspace inside the kept rollups: the documents and specs project-specs', the findings and signals project-git's, the phase project-lifecycle's; the wire keeps its columns, null where no running kit fills them (C) (§2.5) | M | – |
| `sb/src/organizations/metrics.rs:308-330,528` | DTO field `insight`; costs | B (was D) | rename `insight` to `repository_metrics`, keeping `insight` as an alias (C) (§2.5) | S | – |
| `sb/src/organizations/ci.rs:46-57`, `mcp.rs:186`, `rest.rs:2212-2241` | `gitea-actions` | B (was B/D) | CI options registered by kits, in line with [ADR-0090](../adr/0090-gitea-is-a-kit-and-an-organization-chooses-its-ci.md) (§2.5) | S | – |
| `sb/src/tasks/service.rs:52` | `SOLO_TASK_TYPES=["catalog.sync"]` | B | a `solo` flag on the handler registration | S | – |
| `sb/src/kit_registry/manifest.rs:1231`, `user_profile/service.rs:461`, `user_profile/mcp.rs:51-79` | inbox `review-requests`, `pull-requests`, `review_request` | B | the `InboxSource` registration carries its id and `moves_on` | S | – |
| ~~`sb/src/kit_registry/manifest.rs:1287-1383`~~ | `include_str!` of 25 kit.json files | B | **done** (wave 5a): every kit's crate registers its own `kit.json` (`composition::LinkedKit`; four manifest-only kits got a crate that does no more), and the library lists the linked ones in the order the assembly's `build.rs` writes from its `Cargo.toml` (`cf_studio_backend::LibraryOrder`), then by slug | M | – |
| ~~`sb/src/kit_registry/service.rs:779-820`, `contents.rs:274-287`, `manifests/*.toml`~~ | official shelf `sdlc`, `compete` | B | **done** (wave 3c): the shelf is `sb/shelves/official.json`, compiled in, with the manifest copies beside it (`shelves/official/`, listed by `build.rs`); the deployment's `kitCatalogue` (`STUDIO_KIT_CATALOGUE`) takes its place; the backend ratchet reads the file's slugs as kit names | M | – |
| `sb/src/kit_registry/project_types.rs:36-49` | `SHELL_ROUTES` `/projects/artifacts`, `/projects/activity` | B | drop after the Artifacts move | S | Artifacts move |
| `sb/src/catalog_graph/sink.rs`, `model_sink.rs:117-143,367-440` | component, snapshot and preview vocabulary; v1→v2 marker | A (was D); the store C | **done (wave 3d)**: a neutral held-records store stays in the core; the vocabulary goes into a shared `catalog-graph` crate (`kits/shared/catalog-graph`) that components and product link; the v1→v2 markers stay, so old ids stay readable (C) (§2.5) | M-L | – |
| `sb/Cargo.toml:79,326`, `registered_gears.rs:99`, `studio_authz_plugin/mod.rs:1118-1354` | GitHub mirror gear and its PDP rule | A (was D) | **done (wave 3d)**: the project-git kit's: linked from the kit (its `github-mirror` feature, which the core forwards), its rule through the access-rules port (`access::ServiceOnlyResources`) (§2.5) | M | – |
| `kit_registry/service.rs:465-469`, `rest.rs:3033`, `notify/service.rs:127`, `notify/rest.rs:225`, `studio_session/rest.rs:582`, `config.rs:262` | "Theia" wording; `theia_control_enabled` alias | B (alias C) | say "the IDE"; keep the alias | S | – |
| ~~`sb/src/connectors/git_space/rest/events.rs`~~ | the signed Git event enqueues `artifact.ingest` | B | **done** (wave 3e): the event reaches the sync through the repository-event port (`studio_kit_ports::repository_events`); the core checks the signature and queues what each running gear's registration asks for, naming no task type or payload | S | – |
| `sb/src/connectors/rest/pulls.rs`, `connectors/mcp.rs` | `pull-requests` | C | a Git host's pull requests are the driver's own resource; the word is also project-git's inbox source | – | – |
| `composition_editions.rs`, `editions/*.json`, `kit_registry/aliases.rs`, `api_contract.rs:59`, `audit.rs`, `ontology.studio.json`, `product.gdl` | edition sets, aliases, neutral model | C | – | – | – |

### 2.2 Backend tests (they block "tests pass with any kit off")

| where | names | class | change | size |
|---|---|---|---|---|
| ~~`kit_registry/mna_kit_tests.rs`, `project_lifecycle_kit_tests.rs`, `project_path_tests.rs:400`, `connectors/research_emulator_tests.rs`~~ | kit routes and paths tested in the core | A | **done**: the Research emulator test in wave 2c (a crate of its own, `kits/constructor-research/e2e`, since it needs the delivery kit's client and the Constructor Research kit's emulator and no kit's crate depends on another's); the rest in wave 4a: the M&A and Project lifecycle kits test their functions in their crates against their own `kit.json` and the crates' in-memory doubles, the delivery kit its path stages; the core keeps the kit-runtime port's side on fixture kits. No installer double was added to the ports: behind `test-support` it would reach mna-kit's normal build through feature unification | M |
| ~~`domain_model/gear_types_snapshot_tests.rs:24-32`, `kit_registry/claims_tests.rs:18-26`~~ | `<kit>::declared_types()` by name | B | **done** (wave 4b): each kit registers the types its gear declares (`studio_kit_ports::objects::DeclaredTypes`); the catalogue's are declared for each gear that registers node types (`HeldNodeTypes`); the snapshot is unchanged. The claims test's other kit names went in wave 4a: its route and conflict cases run on fixture kits, and the types and tools ADR-0071 §6 gives each kit are checked in that kit's crate against its `kit.json` | M |
| ~~`api_contract/events.rs:256-300`~~ | `ide_kit::kinds` (compiled whatever the kit's features since wave 2b), `project_specs_kit::review_event_kinds` | B | **done** (wave 4b): each kit registers the kinds it publishes, by prefix (`studio_kit_ports::events::PublishedKinds`), and the catalogue's check reads the registrations | S |
| ~~`lib.rs:520-621` (`REST_MODULES`)~~ | `include_str!` of 22 kit `rest.rs` | B | **done** (wave 4b): the operation checks walk `kits_layout::rust_source_roots` for every file that starts an operation | S |
| ~~`mcp/tools_order.txt`, `mcp/mod.rs:274,304`~~ | about 150 kit tools | B | **done** (wave 4b): the list holds the core's tools; each kit's served tools are its `kit.json` claims (`gears[].mcp_tools`); the kits' pipeline steps are the kits' tests | S |
| ~~`studio_authz_plugin/mod.rs:2041`, `organizations/kit_records.rs:250-274`, `connectors/gts.rs:274`, `connectors/service.rs:3285`, `domain_model/core_layer.rs:835`, `gts_inventory.rs:560-580`~~ | kit constants in core tests | B | **done** (`access_config.rs`'s in wave 3a, the rest in wave 4a, `gts_inventory.rs`'s in wave 5b): fixture ids, an id taken from the registrations, or the check in the kit's crate (the Gitea kit's default host and ledger, the Costs and Product kits' held documents). `DATABASE_OMISSIONS` keeps the core's gears; a kit's omission is its own, `without_database:` in its config file | S |
| ~~about 40 files (`composition_tests.rs:22-40`, `kit_registry/*_tests.rs`, `user_profile/inbox_tests.rs`, `model_sink_tests.rs`, golden `*.kit.gdl`)~~ | the real built-in kit set | B | **done** (wave 4a): the fake kits of `kit_registry::testing` (`fake_kits()`), which the library, the claims, the owners, the composition switch, the editions and the official shelf read on the test's thread; checks of the real set as a whole name no kit. Left, all assembly-level: `requires_allowlist.txt` (the kits' reads of each other's gears, the check's own data, passed over for a kit not linked), `portal_reads_tests.rs` (a kit's reads over the core's read model; in the assembly's tests since wave 5a, `sb/assembly/tests/portal_reads.rs`), `ontology.core.json`'s `activity` (the model's own type, a kit's tab by the same name) | L |
| ~~`sb/Cargo.toml:360-389`~~ | eight kits' test-support as dev-dependencies | B | **done** (wave 5a): each kit's crate is a workspace member and turns its own test feature on for its tests (a dev-dependency on itself); the portal's reads test, the one core test that ran a kit's code, is the assembly's (`sb/assembly/tests/`, over the core's `assembly-tests` feature) | S |

### 2.3 Config, chart, CI

| where | what | class | change | size |
|---|---|---|---|---|
| ~~`sb/config/{dev,docker,k8s,oidc,postgres,stand-product}.yaml`~~ | kit config blocks | B | **done** (wave 5b): `kits/<slug>/config/<profile>.yaml`, registered by the kit's crate (`composition::KitConfig`) and laid under the profile as it loads (`sb/src/kit_config.rs`). The types-registry's static entities of kit types, a list a kit's section could only replace, went in wave 10: a kit's `types:` | M-L |
| ~~`sb/Cargo.toml:66-78`~~ | `graph` turns on kit features; `theia-bridge` / `theia-event-broker` forward to the ide kit's (wave 2b) | B | **done** (wave 5a): the assembly crate (`sb/assembly/Cargo.toml`) owns `theia-bridge`, `theia-event-broker`, `github-mirror` and the kits' part of `graph`; the same flags reach it | S |
| `deploy/helm/studio-web/values.yaml`, ~~`templates/backend/deployment.yaml`~~, `templates/research-emulator/` | kit env and values | B | the Deployment's kit env **done** (wave 5b): a partial per kit, `templates/kits/_<slug>.tpl`, rendered where the Deployment asks for its place (`studio-web.kitEnv`). Left: the values (Helm reads one values file unless every call passes more), `GITHUB_TOKEN` (two kits read it), the clone and gearbox volumes and claims, and the research-emulator template (moving a manifest changes its `# Source:`) | L |
| `deploy/helm/gears-matcher`, `deploy/glasshouse/gitea`, `deploy/k8s/studio-environments` | kit charts outside `kits/` | B | move under the kit | M |
| ~~`.github/workflows/studio-delivery.yml:290-307,850`~~ | hand-written kit crate lists | B | **done** (wave 5a): one Cargo workspace; CI and the gate lint and test `--workspace`, the paths filter takes `kits/**`, and `Dockerfile.src`'s cargo-chef stages take the members from `cargo metadata` | S |
| `.github/workflows/gears-matcher.yml` | a kit's CI outside `kits/` (GitHub reads workflows only from `.github/`) | C now | when kits get their own repositories (wave 3b, #1323, moved the gears-matcher service and chart, the spec-graph chart and the IDE builds into their kits) | – |

### 2.4 Frontend

| where | what | class | change | size |
|---|---|---|---|---|
| `fe/kits/ide/*`, `fe/kits/project-git/shell.ts:12`, glob `fe/app/main.tsx:74` | kit shell code in the shell tree | A | **done (wave 6a)**: `kits/ide/shell`, `kits/project-git/shell`, globbed as `kits/*/shell`; port types in `@constructor-studio/shell-sdk/ports` | M |
| `fe/app/config/ideLayout.ts:1-31` | Theia `studioLayout` | A | **done (wave 6a)**: the `editor.url` port, filled by the ide kit | S |
| `fe/app/layout/useInboxEntry.ts:66-67`; `fe/app/i18n/{en,ru,ar}.json:183-252,126-144` | `review_request`; kit screen labels; clone codes | B | `moves_on` in kit.json; labels from kit.json/mfe.json. **Labels done (wave 6b)**: a screen's mfe.json carries its label in the other languages (`presentation.labels`), and the 34 labels only kits used left the shell's dictionaries; the clone codes are the `CloneCause` port's own words (class C). **Done (wave 6d)**: an Inbox source names the studio-events subjects that move it (`kit.json` `inbox[].moves_on`, project-specs' `review_request`), which `GET /studio-kits/v1/inbox-sources` answers and the top bar reads; a next step carries its words in other languages (`labels`, `descriptions`), which `project-creation-types` answers and the Overview and the New project wizard show (`stepWords`) | M |
| `M/shared/src/host/hostProperties.ts:38-39`, `schemas/shared_property_space_frame_url.v1.json` | `…space.mfe.frame_url` | B | neutral `editor.frame_url` plus a migration. **Done (wave 6b)**: `…editor.session.frame_url.v1~`; the shell still registers and publishes the old id for a bundle built before, whose constant is a class C line | S-M |
| `M/shared/src/path/stages.ts:80-99`, `M/projects-mfe/src/model/projectStatus.ts:78-90` | stage/tab → kit route maps | B | resolve through kit.json screens. **Done (wave 6b)**: a stage's tab and a step's target are found among the shell's project tabs (`projectTabRoute`), by a name the kit claims (`presentation.holds`), the tab's name in the model or its route; stage ids, numbers and shapes are the server's and the kits' (`StageShape`) | M |
| `M/shared/src/{documents,assembly,builds,components,llm}/**` | kits' API code in mfe-shared | A | **done (wave 6a)**: `kits/<slug>/shared` packages (project-specs, project-product, project-git, components, assistant) and the import rule (`kitImports.test.ts`); `builds/projectArtifacts.ts` went to `artifacts/`, with the sync code it serves; the core MFEs' imports are class B lines of the rule's list | M-L |
| `M/shared/src/artifacts/**`, `people/types.ts:78-156`, projects-mfe `useSources*` | artifact-ingest sync used by Sources, Search, People and Inbox | A (was D) | the project-git kit's; the core offers neutral ports: work signals, a search provider, inbox rows; without the kit, Sources lists the sources with no activity (§2.5). **Partly done** (wave 3e): the ports are there and Search and People use them; Inbox already reads kits' rows through `InboxSource`; Sources lists the sources with no activity where the sync is not here. The sync code itself stays in mfe-shared until the Sources slot (wave 6): moved now, every core import of it would be a new class B line. **Left open (wave 6d)**: the Sources slot is the screen's own rework, not a move. projects-mfe's Sources is built on the sync (its rows, columns, row actions, refusals, runs, the connect dialog's attempts, the project frame's artifact count and the Overview's repositories), and on the project-specs kit's uploads and hand-off (14 class B lines of the import rule); a slot needs the core's Sources to draw a plain list of sources and the kit to bring each part it adds | L |
| `M/admin-mfe/src/api/AdminApiService.ts:341-345,464-493`, `ObjectsSection.tsx:48-117`, `ProfileSection.tsx:513-551` | llm keys; components lens; environments "Used by" | A/B | slots. **Done (wave 6c)**: Profile › Your connections draws `admin.profile.connections`, Objects `admin.objects.content` and Connections `admin.connections.content`; the assistant, components and delivery kits contribute the model keys, the types grid and what deploys with each cluster and registry, with their reads, clients and words; `AdminApiService` lost their calls, and the admin MFE imports no kit package. The repository browser's catalogue sync stays a class B line | M |
| `M/kits-mfe/src/model/kitCategories.ts:13-41`, `HomeScreen.tsx:44-45` | slug → category | B | a `category` field in kit.json; a previews port. **Category done (wave 6d)**: `kit.json` `category` (checked against the library's sections), on the catalogue as `KitDto.category`, the official shelf's kits in `shelves/official.json`; the library files a kit by it and names none. Open: the previews port: the screen previews are the components kit's catalogue read (`PREVIEWS_KIT`, `/studio-components-catalog/v1/screen-previews`), which needs a core route a kit fills | S |
| `M/organization-mfe/src/inbox/**`, `OverviewScreen.tsx:379-402`, `WorkspacesGrid.tsx:67-324`, `settings/model.ts:83` | inbox rows, delivery routes, columns, `gitea-actions` | A/B | slots per source; contributed columns; CI options from kits. **Delivery routes done (wave 6d)**: a failed run's environment opens on the tab a kit claims to hold an `environment`, the project's and the organization's (`claimedTab`), and a row's failing specs on the project tab that claims `failing-specs`. Open: the review and pull request rows and their chips (slots per source), the columns, `gitea-actions` | L |
| `M/people-mfe/src/api/WorkSignalsApiService.ts:17-45`; `M/search-mfe/**` | project-git and insight signals; artifact search | B | **done** (wave 3e) for project-git: the work-signals and search ports (`GET /studio-user/v1/me/{work-signals,search}`, `studio_kit_ports::{signals,search}`); Insight's figures stay a kit-named read (`insight`) until the metrics rename | M |
| `M/projects-mfe/src/api/ProjectStatusApiService.ts:28-60,163-183` | dead phase and delivery services | A | **done (wave 6a)**: deleted | S |
| `M/projects-mfe/src/shared/projectPhase.ts`, `ProjectsGrid.tsx:52-156`, `ProjectSettingsApiService.ts:85-165` | phase column; build setup | B | slots. Open (wave 6d): the projects list's phase and issues columns want contributed columns (the grid has no slot for one), and Settings' build setup (`CiSettings`, the delivery kit's `studio-environments` reads and its Build tab) a settings slot the delivery kit fills, with its words; each is a change of its own | M |
| `fe/app/layout/AvailableScreens.tsx:98-99`, `studio-frontend/scripts/generate-ide-theme-tokens.ts` | `/space`; Theia tokens | B | a `requires_browser` property; the script moves to the ide kit (**done, wave 6a**: `kits/ide/shell/scripts`). **Done (wave 6d)**: a screen asks for Construct Browser in its `mfe.json` (`presentation.requiresBrowser`), and the Overview's Open IDE finds the tab that claims the `editor` (`EDITOR_TAB`); an older editor bundle is read as both (`withLegacyEditorClaims`) | S |

### 2.5 The owner's decisions

Taken on 2026-12-21; each D item above shows what it became.

1. **Status, path and rollups.** Path steps, signals, stages and the rollup
   columns (`spec_finding`, `open_findings`, `phase`) are contributed by the
   kits themselves, through `StatusContributor` and `ProjectKitParts`. The
   core only assembles them.
2. **Repository sync and the GitHub mirror.** Repository sync (artifact
   ingest: Sources, Search, People, Inbox) and the GitHub mirror gear with
   its PDP rule belong to the project-git kit. The core offers neutral
   ports: work signals, a search provider, inbox rows. Without the kit,
   Sources lists the sources with no activity.
3. **The Research driver.** `connectors/research*` and `plugins/research`
   move into the constructor-research kit, which registers the connection
   driver; delivery reads it through a port.
4. **catalog_graph.** A neutral held-records store stays in the core. The
   component, snapshot and preview vocabulary goes into a shared
   `catalog-graph` crate that the components and product kits link. The
   old v1→v2 ids stay readable.
5. **The metrics field.** The metrics DTO field `insight` is renamed to
   `repository_metrics`, and the old name stays as an alias, so nothing
   breaks.
6. **CI options.** Options such as `gitea-actions` are registered by kits,
   in line with ADR-0090.

## 3. The waves

0. **Ratchets first** (this document's §1). The backend and frontend
   ratchets read their vocabulary from the kits and match tokens inside
   strings; the allowlists are seeded with the day's hits. The boot proof
   runs, not blocking.
1. **Backend small B items:**
   - `registered_gears`;
   - the Gitea `DriverSlot` as a source host;
   - `SOLO_TASK_TYPES`;
   - the inbox registration (`moves_on`);
   - the session-env port;
   - the assembly-service contract;
   - the Theia wording;
   - `SHELL_ROUTES` (after the Artifacts move).

   Landed on 2026-12-21, beside the ratchets: `registered_gears` names no
   kit crate; the Gitea kit registers its source host and its CI option;
   a task's solo partition and an inbox source's words are its kit's; the
   session's model route and a strategy's contract come from their kits;
   the core says "the IDE"; the moved tabs left `SHELL_ROUTES`; the
   metrics field is `repository_metrics`, with `insight` beside it for one
   release. The allowlists were seeded after these, so their lines are
   not in them.
2. **Moves:**
   - 2a: the quotas crate plus the admission port. Landed on
     2026-12-22: the Limits kit's gear is its own crate, `quotas-kit` in
     `kits/quotas/backend`. The admission port is
     `studio_kit_ports::admission`: a reservation, a debit and a read of
     the limits take the core's proof of the organization (`&Reached`) in
     place of the caller's context and an id, and an allocation for an
     organization other than the proof's is `Unavailable`, never counted.
     Previews reach admission only through the port. The kit's manifest
     claims `organization_limits`, so for an organization without the kit
     MCP answers `KIT_NOT_INSTALLED` where it answered `applies: false`;
     the wire is otherwise unchanged. The production allowlist went from
     78 lines to 71.
   - 2b: the IDE runtimes and their features into the ide kit. Landed on
     2026-12-22: the Theia and VS Code runtimes are the ide kit's crate's
     (`kits/ide/backend/src/runtimes/`), registered through the IDE
     runtime port, with the tests that pin them; the kit owns
     `theia-bridge` and `theia-event-broker`, and the core's features of
     the same names only forward to them. The core compiles nothing on
     them: it asks the ports whether an `IdeBridge` gear is linked
     (`ide::IdeBridgeGear`) and which kit features to list in the build's
     description (`composition::LinkedFeature`), and its tests run on IDE
     runtimes of their own. The wire is unchanged.
   - 2c: the Research driver into the constructor-research kit (decided).
     Landed on 2026-12-21: the driver, its account calls and
     `research-connector-plugin` are the kit crate's, registered through
     the connector-driver port, which gained the sign-in (ports 0.3.0,
     not yet tagged); the core's tests that used the driver use fakes; the
     end-to-end test of the delivery kit's Research client against the
     emulator is `kits/constructor-research/e2e`. The wire is unchanged.
3. **Ports for the larger B items** (all decided):
   - 3a: privileges from kits. Landed on 2026-12-22: each kit declares
     the privileges its gears ask, with where each stands in the
     catalogue, the seeded roles that hold it and what a screen calls it
     (`studio_kit_ports::access::Privilege`, ports 0.3.0, not yet tagged).
     The core keeps its own thirteen and composes the catalogue and the
     seeded ladder from them and the declarations of the kits that are
     switched on; two kits that ask one privilege (`document.edit`:
     project-specs and ide; `component.registry`: components and
     project-product) both declare it, alike. Who may choose the
     organization's CI is the privilege the delivery kit registers
     (`org::CiPrivilege`); with no such kit on, the owner and a platform
     administrator. With every kit on, the privilege ids, their order, the
     seeded roles (the editor's now listed in catalogue order), the PDP's
     decisions and the CI choice are unchanged; the access catalogue gained
     an optional `kit_privileges`, the kits' words for their privileges,
     which the admin MFE shows in place of its own copy. A switched-off kit
     contributes nothing: its privileges are neither offered nor seeded,
     and an organization seeded while it was off keeps the roles it has
     when the kit is switched on, as with a privilege a later release adds.
     So the Glasshouse edition, which runs neither components nor
     project-product, no longer offers `component.registry`.
   - 3b: status, path and rollups contributed by kits. Landed on
     2026-12-22: each kit words its own parts of a project's status from
     the facts every contributor read once
     (`studio_kit_ports::status::StatusWords`, attached to its
     `ProjectKitParts`, ports 0.3.0, not yet tagged): its steps of the
     status path, its signals, the sources it could not read and its
     stages from the product to running, each stage with its place on the
     path (`PathStage::number`). The core keeps the shell's own (the
     repositories step, a refused connection, the Sources stage, the
     organization's health) and assembles the rest: the steps in their
     stages' order, the signals by level and each kit's order, the
     verdict, the focus. A project's row is filled the same way: every
     running kit's `RowContributor` is asked once per workspace for all
     its projects (project-specs the documents and specs, project-git the
     findings and its signals, project-lifecycle the phase), inside the
     rollups the core keeps for 30 s, so the read budgets hold. A next
     step's `done_when` is `repos` or a step a linked kit declares. With
     every kit on, the REST and MCP answers are unchanged. A switched-off
     kit says no step, signal, unread source or stage, and the other
     stages keep their numbers; its row columns are null, a fixed shape.
   - 3c: the official shelf as data. Landed on 2026-12-22: the shelf is
     `studio-backend/shelves/official.json`, compiled in as an edition's
     file is, in the form the deployment's `STUDIO_KIT_CATALOGUE` (Helm
     `backend.kitCatalogue`) takes, and that value still takes its place;
     the copies of the kits' manifests are beside it,
     `shelves/official/<slug>.cf-studio-kit.toml`, listed by `build.rs`.
     The core reads the file once and refuses to start when it does not
     read, as with an edition's; the core's production code names no
     official kit, and the backend ratchet now reads the file's slugs as kit names.
     The production allowlist has no line for them (66 lines, 122 hits,
     unchanged), so a new one fails; the tests' allowlist lists the core's
     tests that still name them, 15 class B lines and 76 hits for wave 4
     (755 lines, 1732 hits), names that were not looked for before. With no
     `kitCatalogue`, the library, its order, the kits' descriptions,
     contents and manifests, and the REST and MCP answers are unchanged; the
     API contract has no diff;
   - 3d: catalog_graph split into the core's neutral store and a shared
     `catalog-graph` crate; the GitHub mirror into project-git; CI options
     registered by kits; the metrics field renamed with its alias. Landed
     on 2026-12-22 (the CI options and the metrics field had landed with
     wave 1): the catalogue's vocabulary (its type ids, instance ids and
     schemas, the snapshots and the screen previews) is
     `kits/shared/catalog-graph`, a crate the kits share, which the
     components and project-product kits link and no core crate does; it
     is held to a kit crate's rule, and the kit identity check reads it.
     The core's `catalog_graph` names no type: the graph store registers
     and lists the linked vocabularies (`catalog_graph::GraphVocabulary`),
     a record kept apart from the nodes is described by the call
     (`catalog_graph::Apart`: kept by day, or in the graph store whatever
     the storage), and the model store moves a gear's daily records under
     the ids the first move gave them, so stored ids, the retired marker
     and both move markers read as before; its tests run on fixture types.
     The GitHub mirror gear is linked by the project-git kit behind its
     `github-mirror` feature, which the core's feature forwards, and the
     kit reserves the mirror's resources to the artifact sync through
     `access::ServiceOnlyResources`, which the PDP applies to any family a
     kit reserves, where it applied the mirror's; `MirrorSyncSubject` left
     the ports. With every kit on, the gears linked (82, the mirror among
     them) and configured (40 in the postgres profile, 30 in dev), the
     PDP's decisions, REST and MCP are unchanged. The tests' allowlist lost
     the model store's tests, its one class B line and 12 hits (754 lines,
     1720 hits); the production allowlist is unchanged (66 lines, 122
     hits). The API contract has no diff;
   - 3e: repository sync into project-git behind the work-signals,
     search-provider and inbox-row ports. Landed on 2026-12-22: three
     ports (`studio_kit_ports::{repository_events, search, signals}`,
     ports 0.3.0, not yet tagged) that the project-git kit fills
     (`kits/project-git/backend/src/sync_ports.rs`). A Git space's signed
     event no longer names the sync: the core checks the signature and
     queues what each running gear's `RepositoryEventWork` asks for, on
     its own proof of the organization. Search and People read the kits
     through studio-user (`GET /studio-user/v1/me/search`,
     `GET /studio-user/v1/me/work-signals`), which asks only the
     registrations whose gear runs and whose kit applies to the
     organization, as the caller through the kit's own routes; People
     reads up to 40 projects a request where it read two routes per
     project, so no read is added per project or per kit. The inbox
     already read kits' rows through `InboxSource`. Without the kit
     nothing is queued, Search finds places only, People draws from the
     core's own reads, and Sources lists the sources with no activity
     rather than failing. With every kit on, the REST and MCP answers of
     the existing routes are unchanged; the API contract only gains the
     two routes. The production allowlist loses the webhook's line; the
     frontend list loses six lines (nine hits) of Search and People. The
     sync's frontend code stays in mfe-shared until the Sources slot
     (wave 6): moved now, each core import of it would be a new class B
     line of the import rule's list.
4. **Test decoupling:** fake-kit fixtures; kit tests into kit crates;
   `REST_MODULES` walks the tree; the MCP order holds core tools only;
   events and declared types by registration.

   Landed on 2026-12-22 (4b): the core's test machinery finds kit things
   by registration or by walking the tree, never by a kit's name.
   - The REST operation checks (`lib.rs`) walk
     `kits_layout::rust_source_roots` and read every file that starts an
     operation, test files aside: 67 files, where the hand-written list
     read 31 (the 31 among them), and every operation describes itself.
   - `mcp/tools_order.txt` holds the core's 72 tools. A kit's served tools
     are the ones its `kit.json` claims of the gear that serves them
     (`gears[].mcp_tools`), and every tool it claims of a linked gear is
     served; the delivery and Project product kits' tests hold their steps
     of the pipeline. The served order never came from the file: it is
     each `ToolSet`'s `order`. `tools/list` is unchanged, 203 tools in the
     same order.
   - The events catalogue's check reads the kinds each kit registers, by
     prefix (`studio_kit_ports::events::PublishedKinds`), and holds each
     to the section's publisher. The kits' claims test and the
     declared-types snapshot read the types each kit's gear registers
     (`studio_kit_ports::objects::DeclaredTypes`) and the catalogue's node
     types of each gear that registers them (`HeldNodeTypes`). Both ports
     are 0.3.0, not yet tagged. `gear-declared-types.json` and the API
     contract have no diff.
   - The tests' allowlist went from 754 lines and 1719 hits to 546 lines
     and 1394; the production allowlist is unchanged (58 lines, 108 hits).
     The claims test still names kits in its other tests (ADR-0071's list
     of types and their kits, the route and conflict cases): 19 class B
     lines, for the fake-kit fixtures or the kits' crates.

   Landed on 2026-12-22 (4a): the core's tests run on fake kits, and a
   kit's own behaviour is tested in its crate.
   - `kit_registry::testing::fake_kits()` puts a set of eight fixture
     kits (`fx-notes`, `fx-board`, `fx-shared`, `fx-tools`, `fx-deal`,
     `fx-glass`, `fx-guard`, `fx-docs`), both editions' files and a
     two-kit official shelf in place of the built-in kits, for the test's
     thread, until the guard drops. The library, the claims, the owners,
     the composition switch's kit gears, the editions and the official
     shelf with its manifest copies read it, through `#[cfg(test)]` hooks;
     production reads what it read. A test that needs another shape builds
     a `FakeKitSet` of its own and puts it in place with `use_kit_set`.
   - The composition, kit registry, organizations, inbox, tasks, model,
     connector and access tests run on the fixtures. What a test checked
     of the real set as a whole (each kit off stops only its gears, which
     mount no route and keep no table; every kit renders; a retired slug
     applies with its successors; a kit requires the kits whose gears it
     reads) is a check over the linked kits that names none, and passes
     with any kit unlinked.
   - Into the kits' crates: the M&A and Project lifecycle kits' functions
     (their routes are their `kit.json`'s claims, they write their own
     fields), each crate's `KitGear` registrations (ADR-0079 §7, 18
     crates), the types and tools ADR-0071 §6 gives a kit (10 crates), and
     the Gitea, Costs, Product, Project Git, Specs, delivery, Matcher,
     Mapping and Components kits' own facts.
   - The tests' allowlist went from 546 lines and 1394 hits to 53 lines
     and 286 hits; the production allowlist is unchanged (58 lines, 108
     hits). The connectors' `artifacts` is a Git host API's own field,
     now class C. What is left is class C (an edition's kit set,
     retired slugs, the old metrics field), the declared-types snapshot,
     and assembly-level checks:
     `requires_allowlist.txt`, the portal's reads, `gts_inventory.rs`'s
     omissions and `ontology.core.json`'s `activity`.
5. **Build, config, deploy, CI:**
   - a Cargo workspace;
   - a core library with no `*-kit` dependencies, plus an assembly crate
     that links the kits and owns the kit features;
   - `BUILTIN_MANIFESTS` generated by build.rs;
   - per-kit config and chart fragments;
   - workflow kit lists derived from the workspace.

   Landed on 2026-12-22 (5a): the build no longer hard-wires the kits.
   - One Cargo workspace, rooted at `studio-backend/Cargo.toml`, so the one
     `Cargo.lock` and `target/` stay where they were and the binary is still
     `studio-backend/target/<profile>/studio-backend`. Its members are found
     by glob: `assembly`, `crates/*`, `plugins/*`, `../kits/*/backend`,
     `../kits/*/e2e` and `../kits/shared/*` (since then also
     `../kits/*/engine`, a kit's logic apart from Studio); a kit's crate
     points back with `package.workspace`. The default members are the core and the
     assembly, so plain `cargo build`, `cargo run` and `cargo test`, and the
     flags CI, the gate, `backend-check.sh`, `Dockerfile.src` and
     docker-compose pass (`--features theia-bridge,github-mirror`), work as
     before. The kits' and the ports' crates, never linted before (a path
     dependency outside a workspace has its warnings capped), pass clippy.
   - The core, `cf-studio-backend`, keeps its name, its library and its
     gears; it depends on no kit's crate and has no kit feature. The
     assembly, `studio-backend/assembly` (package `studio-backend`), builds
     the binary: it links every `*-kit` dependency of its `Cargo.toml`
     (`assembly/build.rs`, `build/kit_crates.rs`, moved from the core) and
     owns `theia-bridge`, `theia-event-broker`, `github-mirror` and the
     kits' part of `graph`.
   - The built-in manifests come from the linked kits. Every kit's crate
     registers its own `kit.json` (`composition::LinkedKit`); the four kits
     with no backend (`project-tests`, `studio-api-docs`,
     `project-domain-model`, `gears-project`) got a crate that does only
     that. The library lists them in the order the assembly's `Cargo.toml`
     names them, which its `build.rs` registers
     (`cf_studio_backend::LibraryOrder`), then any other by slug.
     `kit_registry/manifest.rs` compiles no `kit.json` in.
   - Each kit's crate tests itself with its own test features (a
     dev-dependency on itself); the portal's reads test, which ran the
     Project Git kit's reads over the core's read model, is the assembly's
     (`assembly/tests/portal_reads.rs`, over the core's `assembly-tests`
     feature).
   - CI and the gate lint and test `--workspace`, with no crate list; the
     backend's paths filter takes `kits/**`; `Dockerfile.src`'s planner
     copies `kits/` and cargo-chef takes the members from `cargo metadata`,
     so no stage lists a kit.
   - The production allowlist went from 58 lines and 108 hits to 33 and
     83 (the 25 `kit_registry/manifest.rs` lines); the tests' from 53 lines
     and 286 hits to 52 and 284 (the portal's reads). `--list-gears` on the
     dev, postgres and k8s profiles and the API contract are byte-identical.
   - Left (done in 5c, below): the core's tests still link every kit the
     assembly links, as dev-dependencies in its order
     (`assembly::core_kit_tests::the_core_tests_link_the_kits_the_assembly_links`).
     85 of them read a real kit's registrations or check the whole
     product, and fail with no kit linked: the organization status's words
     (19), the project path's stages (9), the rollups' rows (9), the
     model's kit lifecycle (8), the editions' files (8), the approval
     queue's answers (4), the aliases (4), the Inbox's sources (4), the
     claims (3), the kit records (3), the API contract (2), and one each in
     the GTS inventory, the declared-types snapshot, `product.gdl`, the MCP
     instructions, the catalogue's root reader, the kit kinds, the platform
     shelf, the portal's MFEs, the organization blocks, the grants, the
     PDP's service rules and the sources' MCP round trip. Each runs on
     fixtures or moves to the assembly; then the core drops the
     dev-dependencies. Per-kit config and chart fragments are wave 5b.

   Landed on 2026-12-22 (5b): the profiles and the backend Deployment
   name no kit.
   - Each kit keeps its gears' sections of a profile in
     `kits/<slug>/config/<profile>.yaml`, and its crate registers them
     (`studio_kit_ports::composition::KitConfig`). Loading
     `config/<name>.yaml` lays, each over the one before: the toolkit's
     defaults, the linked kits' sections for `<name>` in slug order, the
     profile, its `APP__` variables, each `--overlay`
     (`sb/src/kit_config.rs`). A mapping merges, anything else replaces; a
     gear's section comes from one kit; a kit this build does not link
     brings none. Eleven kits moved their sections out of the six
     profiles: assistant, audit, constructor-research, delivery, gitea,
     ide, insight, project-git, project-product, project-specs, quotas.
   - A kit's omission in a profile (a gear given no database there, and
     why) is the kit's, `without_database:` in the same file; the GTS
     inventory's check reads the profile with its kits' files, and
     `DATABASE_OMISSIONS` keeps the seven core gears.
   - The core's tests read the kits' files from disk, so they need no kit
     linked; the assembly's check that a linked kit registers exactly its
     folder's files, and configures only its own gears.
   - The backend Deployment's kit env is a partial per kit,
     `templates/kits/_<slug>.tpl`, rendered at the place the Deployment
     asks for (`studio-web.kitEnv`), in the order `studio-web.kits` lists
     the kits. The values keep their paths, so `edition-values.sh`,
     `deploy-time-values.sh` and `backend.installationGit` are unchanged.
   - The effective configuration is unchanged on every profile, and on
     k8s with the `kit-gears` overlay: `--list-gears` and the API contract
     are byte-identical, `--dump-gears-config` and `--print-config` equal
     as data (they are not byte-stable between two runs of one binary: a
     DSN's query parameters and the printed maps come out of hash maps).
     The chart's renders for dev and test, each for the studio and the
     glasshouse edition, are byte-identical.
   - The tests allowlist went from 52 lines and 284 hits to 49 and 281
     (`gts_inventory.rs`'s three); the production allowlist is unchanged
     (33 lines, 83 hits).
   - Left: the chart's values, `GITHUB_TOKEN`, the volumes and claims,
     and the research-emulator template; the
     types-registry's static entities of kit types in the profiles; kit
     charts outside `kits/`; and the 85 core tests above (5c, below).

   Landed on 2026-12-22 (5c): the core's tests link no kit.
   - The core's `Cargo.toml` lost its 26 kit dev-dependencies, and its
     `build.rs` the `test_linked_kits.rs` it wrote for them;
     `the_core_tests_link_no_kit` (`assembly/core_kit_tests.rs`) holds its
     dev-dependencies to no `-kit` crate and no path under `kits/`, where
     `the_core_tests_link_the_kits_the_assembly_links` held them to the
     assembly's list. `cargo test -p cf-studio-backend` runs with no kit
     linked.
   - 23 of the 85 read the kits as the repository has them, from disk:
     `kit_registry::testing::repository_kits()` puts in place of the
     built-in kits the `kit.json` of each kit the assembly's `Cargo.toml`
     names by path, in its order (read with `build/kit_crates.rs`, whose
     tests moved to the assembly), the editions' files and the official
     shelf: the editions (8), the model's kit lifecycle (8), the aliases
     (4), the claimed routes, the kit kinds and the portal's MFEs. Three
     that passed with no kit by checking nothing read them too: the
     claims' conflicts and moved types, and the editions the built-in
     kits name. What such a `kit.json` names of its crate's registrations
     (a `studio` Inbox source, a next step done by a path step the kit
     declares) is taken at its word, since the crate is not linked; the
     assembly reads the kits it links with every check.
   - 15 run on the fake kits, with what their crates would register
     through the ports linked in their place
     (`kit_registry/testing_ports.rs`: their kit gears, a document the
     notes gear holds, a platform privilege and a seeded role's privilege;
     beside the tests, two Organization blocks, two Inbox sources and a
     source reading): the approval queue's answers (4), the kit records
     (3), the Inbox (3), the catalogue's root reader, the organization
     blocks, the grants, the sources' MCP round trip and the platform
     shelf; the kit gears' owners, which the fixtures broke, too. Two
     check the core's own: the MCP instructions and the Inbox tool's
     kinds.
   - 45 moved to the assembly, as unit tests of its binary
     (`sb/assembly/src/core_over_kits/`, each module named for the core's
     module it tests, so `cargo test api_contract` runs both): the
     organization status's words (19), the project path's stages (9), the
     rollups' rows (9), the API contract's snapshot and rules (2), the
     declared-types claims (2), the GTS inventory's snapshot, the
     declared-types snapshot, `product.gdl` and the PDP's service rules;
     with them three that passed by checking nothing: the rollups of a
     switched-off kit, `product.gdl`'s reader and the registered `studio`
     Inbox sources. They reach the core through its `assembly-tests`
     feature (`cf_studio_backend::assembly_tests`: the status, the path,
     the rollups, the composition switch for one thread, and what the
     binary declares). Beside them, over the linked kits: the product's
     whole MCP instructions, the Inbox tool's kinds, the kit gears'
     owners, and a check that each kit the assembly's `Cargo.toml` names
     registers exactly its folder's `kit.json`, so what the core's tests
     read from disk is what the binary links.
   - Each kit's crate that uses the ports' test constructors
     (`request_of`, `TaskContext::for_tests`, `SyncReporter::detached`)
     takes `studio-kit-ports/test-support` as its own dev-dependency:
     delivery, project-git, project-product and project-specs, so
     `cargo test -p <kit>-kit` builds alone.
6. **Frontend:** move `src-app/kits` and the kit code in mfe-shared
   (repository sync with it, behind the ports of 3e); slots; i18n from
   kit.json; stages and projectStatus from kit.json; `kitCategories`.

   Landed on 2026-12-21 (6a): the kits' shell modules are
   `kits/<slug>/shell` packages, the shell runs them by the pattern
   `kits/*/shell` and their ports' types are the shell SDK's
   (`@constructor-studio/shell-sdk/ports`); the IDE's layout is the ide
   kit's `editor.url`; the kits' code in mfe-shared is in
   `kits/<slug>/shared` packages under the import rule; the theme token
   generator is the ide kit's; projects-mfe's dead phase and delivery
   clients are gone. Repository sync stays in mfe-shared: 3e put
   Search and People on the core's ports, and its code moves with the
   Sources slot.

   Landed on 2026-12-22 (6b): the editor's frame address is the
   shell's `…editor.session.frame_url.v1~`, with the old id kept
   readable; a kit claims the names its project tab holds
   (`presentation.holds`), and the Overview and the path strip find a
   step's or a stage's tab among the shell's project tabs
   (`projectTabRoute`), so `stages.ts` and `projectStatus.ts` name no
   kit's stage, tab or route; a kit's screen brings its label in every
   language (`presentation.labels`) and the shell's dictionaries lost
   the 34 only kits used. Left for a later wave: the admin MFE's model
   keys, components lens and environments "Used by" as slots; and, with
   a server change, `moves_on` for an inbox source, a kit's category and
   its next steps' labels in kit.json.

   Landed on 2026-12-22 (6c): the admin MFE's screens draw anchors
   (`KitContentSlot`) where a kit's section was, and the owning kit
   fills each from an entry of its own MFE: Profile › Your connections
   `admin.profile.connections` (the assistant's model keys), Objects
   `admin.objects.content` below its title (the components kit's types
   and which of them are components) and Connections
   `admin.connections.content` below the list (the delivery kit's
   environments by cluster and registry, which was the Used by column;
   the column is now drawn only where a listed connection is a gear
   repository, the one kind the core says what uses). Without the
   kit, the anchor stays empty. The admin MFE lost the kits' calls,
   types and words, and its two imports of the assistant's shared
   package; the names allowlist went from 72 lines (98 hits) to 69
   (89), the imports allowlist from 37 lines to 35. Left: the
   repository browser's catalogue sync and Profile's API docs link, and
   the server changes above. The delivery kit's card reads when it is
   drawn, so a cluster added on the page shows in it on the next visit:
   nothing tells a contribution that the list changed (the connector
   publishes no studio event for a connection, and a slot passes no
   value of the screen's own). A `connection.*` event on the
   organization's channel would let the card refresh as other screens
   do (`useStudioEventRefresh`).

   Landed on 2026-12-22 (6d): `kit.json` took three fields, read by the
   server with `deny_unknown_fields` and checked there
   (`kit_registry/manifest.rs`): `category`, the kit library's section,
   one of `planning`, `product`, `delivery`, `research`, `reporting` and
   `studio` (absent: `other`), answered on the catalogue as
   `KitDto.category`; an Inbox source's `moves_on`, the studio-events
   subject types that may change it, answered by
   `GET /studio-kits/v1/inbox-sources`; and a next step's `labels` and
   `descriptions` in other languages, answered by `project-creation-types`.
   The 22 built-in kits the library placed by slug name their category,
   and the official shelf's two theirs (audit, gitea, quotas and
   vm-sessions named none and stayed under `other`; since then two more
   sections, `solutions` and `platform`, file audit, quotas and
   vm-sessions under `platform`, gitea under `delivery`, and mna and
   vendor-code under `solutions`);
   project-specs' review source moves on `review_request`, and the four
   project types' next steps have Russian and Arabic words. The library
   files a kit by its category, the top bar's Inbox count reads again on
   the events its sources name, and the Overview and the New project
   wizard show a step in the person's language. A screen asks for
   Construct Browser itself (`presentation.requiresBrowser`), Open IDE
   finds the tab that claims the `editor`, and the Organization Overview
   opens a failed run's environment, and the Workspaces list a project's
   failing specs, on the tab a kit claims for it (`presentation.holds`, on
   any level: `claimedTab`). The names allowlist went from 70 lines (90
   hits) to 44 (54); the imports allowlist is unchanged (27 lines). Left:
   the Sources slot with the repository sync and the project-specs uploads
   (a rework of the screen, the import rule's 14 projects-mfe lines), the
   Inbox's per-source rows and chips, the projects list's phase and
   issues columns, Settings' build setup (a slot the delivery kit fills),
   the kit library's previews port, the admin MFE's catalogue sync and API
   docs link, and Insight's metrics read.
7. **Make the proof jobs blocking** and drop the allowlists.

   Landed on 2026-12-22 (the blocking part): the boot proof is a blocking
   step of `test-backend` (§1.3), its step summary kept. It first found
   `studio-gitea` silent with its kit off, and the gear now says it stands
   down as every kit gear does. The compile proof was already blocking, as
   tests. Left: the allowlists stay as ratchets, since their lines wait on
   larger reworks (the Sources slot, the projects list's columns, Settings'
   build setup, the rest wave 6d lists), and the frontend proof is not
   built yet.
8. **Wave 8 — the core's last kit names** (2026-12-23), five parts:

   - Sources slot: the project frame keeps the sources (its config,
     mfe-shared `projectSources`, `writeProjectSources`), Connect source and
     anchors; project-git fills them. `project.sources.list` takes its
     Sources table, row menu and footer, `project.settings.repositories`
     and `project.overview.repositories` its lists with each source's sync,
     `project.frame` (drawn on every section, not when archived) its first
     import and sync watch; each anchor's `empty` is the frame's plain list.
     mfe-shared's `artifacts/**` and `projectArtifacts` moved to
     project-git-shared (delivery, project-product and project-tests import
     them there, each requiring project-git). The Specs column is
     project-specs': from `project.sources.content` it publishes a column and
     the Uploaded files row (mfe-shared `usePublishSourceFacts`), its counts
     keyed by the source's path (`repo_full_path`, new in
     `specs-per-source`); above project-git's Artifacts list,
     `project.files.content`, it shares the project's documents
     (`useShareProjectDocuments`). Neither kit imports the other; with
     project-specs off there is no column, with project-git off Sources is
     the plain list. "Open specs" goes through the core's hand-off and the
     `source` landing moment, as before.
   - Settings build setup: Project › Settings › CI and build keeps the
     organization's CI and draws an anchor below it, `project.settings.build`,
     which the delivery kit's releases MFE fills (where the project builds,
     the plan's part count, Open Build) with its own `studio-environments`
     calls. Without the kit the card shows the organization's CI alone.
   - Columns and Inbox: the projects list draws the rollup's kit columns
     (phase, open findings, pull requests) only while some row carries one,
     so a switched-off kit's column is not there; an Inbox row and its chip
     are drawn by the item's record (a review request, a pull request
     waiting on somebody, else a kit's title and name), not by its source's
     id; the Overview's unused `workspaceStatus` went.
   - Backend leftovers: a tool's per-person hourly limit is its kit's
     registration (`studio_kit_ports::mcp::ToolLimit`: `spec_check` 60,
     `ide_agent_ask` 30, as before), and a deployment sets another number by
     the tool's name (`gears.studio-mcp.config.tool_calls_per_hour`, in
     place of `spec_checks_per_hour` and `ide_agent_asks_per_hour`); the
     domain model tool's description names no kit's tool;
     `gear-declared-types.json`, the real kit set's snapshot, moved to the
     assembly (`sb/assembly/`); `kit_registry/manifest.rs delivery` is a
     class C line (a library section). Left as §2.2 says:
     `requires_allowlist.txt` and `ontology.core.json`'s `activity`.
     studio-user asks the kits through three ports: the kit library's
     screen pictures (`studio_kit_ports::previews`,
     `GET /studio-user/v1/me/screen-previews`), People's figures
     (`signals::PeopleFigures`, `POST /studio-user/v1/me/people-figures`)
     and a re-read of a tenant's sources after Integrations saved them
     (`sources::SourcesChanged`, `POST /studio-user/v1/me/sources-changed`),
     filled by the components and insight kits; the provider list says
     which hosts read a repository's files (`reads_files`), so the shelf
     picker names no host.
   - Small leftovers and the frontend proof: project-product draws its own
     type glyph, the session test fills clone status from a fake kit, and
     Profile no longer links `/api-docs`. `scripts/core-frontend-proof.mjs`
     builds the frontend from a copy without `kits/*/{mfe,mfe-*,shell}`
     (`kits/*/shared` stays while core MFEs import it) and checks the
     manifests name no kit MFE; it runs in `test-frontend`, advisory until
     it passes on CI.

   | Allowlist | Before (main) | After |
   |---|---|---|
   | Frontend names (`shellNamesNoKit`) | 44 lines (54 hits) | 14 lines (19 hits) |
   | Frontend imports (`kitImports`) | 27 lines | 1 line |
   | Backend production (`core_kit_allowlist.txt`) | 34 lines (84 hits) | 31 lines (81 hits) |
   | Backend tests (`core_kit_allowlist_tests.txt`) | 49 lines (281 hits) | 41 lines (138 hits) |

   Every names line left is class C (a word that is not a kit's name, such
   as search's `comment` or the people types' `check` and `comment`); the
   imports' one line is the session test reading the ide kit's frame
   protocol.
9. **Wave 9 — the last B lines** (2026-12-23):

   - The requires check (ADR-0071 §5) is the core's logic,
     `kit_registry/requires_reads.rs`, which the core's tests run on fake
     kits. Its run over the kits Studio links, and its allowlist of
     reviewed exceptions, are the assembly's
     (`sb/assembly/src/core_over_kits/kit_registry.rs` and
     `requires_allowlist.txt` beside it). Since wave 5c the core's tests
     linked no kit, so the check there passed every listed pair over; in
     the assembly it judges them again.
   - `ontology.core.json`'s `activity` is class C: the model's own type,
     which a kit's tab shares the name of.
   - The editor session test no longer imports `@constructor-studio/ide-shell`:
     a fake kit fills the `editor.connect` port over the port's own shape,
     and the test checks what the shell decides (greetings, opens, theme,
     tokens), not the frame's protocol. The protocol (both versions, holding
     messages until the answer, only the latest open) stays tested in
     `kits/ide/shell/src/frameBridge.test.ts`.
   - The frontend proof (§1.3) blocks `test-frontend`, as the boot proof
     blocks `test-backend`.

   The tests' allowlist goes from 41 lines (138 hits) to 31 (112), all
   class C; the production allowlist stays at 31 lines, all class C; the
   frontend's names list keeps 14 lines, all class C, and its imports list
   is empty: no allowlist holds a class A or B line.
10. **Wave 10 — the kits' types leave the core's profiles** (2026-12-23):

   - A kit's file (`kits/<slug>/config/<profile>.yaml`) may list `types:`,
     the tenant types its gears read. `kit_config.rs` adds them after the
     profile's own in types-registry's `config.entities`, in the kits' slug
     order, instead of a kit's section replacing the list. A `$id` seeded
     twice, by the profile and a kit or by two kits, stops the load, and
     so does a profile with no `types-registry` section when a linked kit
     lists `types:`: such a profile must carry the section.
   - Nine documents moved, unchanged, from `dev`, `docker`, `k8s`, `oidc`
     and `postgres` (`stand-product` had none of them): the Delivery kit's
     `environment.list`, `.bindings` and `.deployments`; the Product kit's
     `product.gear_explanations`; the Costs kit's `usage.prices` and
     `.budgets`; the Vendor code kit's `vendor_code.project_shares`,
     `.share_artifacts` and `.workspace_origin`. The Costs and Vendor code
     kits register a config folder for the first time. The core's code names
     none of the nine; `environment.list` appears in the core only in a
     comment (`url_guard.rs`).
   - The checks (`kit_config_tests.rs`, `gts_inventory.rs`): no core
     profile seeds a tenant type that a kit's code reads and the core's does
     not; a kit seeds only types its own code reads; every profile, with its
     kits' files, still seeds every one of them; the profiles' type sets are
     compared with their kits' files laid. A build that links no kit seeds
     the core's types only.
   - Found on a core-only stand (`STUDIO_KITS_ENABLED=none`): a new
     organization still showed the kits' tabs (Components, Infrastructure,
     Costs, Reports; on a project Releases, Issues, Activity, Product,
     Components, Specs, Tests), empty, and the connection picker a
     "Constructor Research, not set up" tile. The model reconcile
     (`kit_registry/models.rs`) brought every installed base kit's overlay
     and the built-in project types' models in without asking whether the
     deployment runs the kit. It now syncs only the kits
     `composition::kit_available` admits: a switched-off kit stays
     installed and its layer leaves the model as an uninstall's does (a
     type with objects stays dormant), and comes back when the kit is
     switched on. admin-mfe's picker no longer draws a tile for a provider
     the backend does not offer, and the Compute blurb names no platform.
     The names ratchet did not catch the tile: it knows the kit's slug
     (`constructor-research`), not its connector provider's id
     (`research`). A boot-proof check that a new organization's model has
     no kit-origin property came in wave 12.

11. **Wave 11 — a connection only a kit reads is the kit's driver**
    (2026-12-23):

    - The connection picker on the core-only stand still offered Registries
      and Assembly services, though only a kit reads either connection: a
      registry the delivery kit's deploys (`deploy.rs`, `service.rs`), an
      assembly strategy's service the product kit's studio-product
      (`gear_match/services.rs`). Their drivers were the core's.
    - `registry-connector-plugin` moved to the delivery kit's crate
      (`kits/delivery/backend/src/plugins/registry`, the driver
      `registry_driver.rs`), and `assembly-service-connector-plugin` to the
      product kit's (`kits/project-product/backend/src/plugins/assembly_service`,
      `assembly_service_driver.rs`), the way Kubernetes' went: each a
      `ProviderDriver` through the connector-driver port, its instance id a
      `DriverSlot`, its gear a `KitGear` that stands down with its kit. Gear
      names and GTS instance ids are unchanged, so deployed profiles still
      name them. The core's `KNOWN_DRIVERS` and its plugin-instance list name
      neither; `gts-types.json` lists them among the kits' slots.
    - The ports gained `ProviderDriver::holder_fixed` and
      `assembly::builtin_strategy` (both provided), for what the drivers
      asked of the core before.
    - What stays the core's, by who reads the connection: source hosts (the
      core's `GitHost` port and a project's Sources), chat platforms (the
      core's studio-notify and tasks), gear repositories (the core builds
      the list and reads the tokens, while Gears stays a promoted capability).
    - The check: `core_over_kits::connectors` holds every kit's connector
      plugin to standing down with its kit, and all of them with every kit
      off. The frontend names ratchet now reads each kit's connector
      providers from its crate (`ProviderDriver::provider`); two new lines,
      both class C: `registry` in admin-mfe is a connection's category, and
      `llm-gateway` keys connections-mfe's brand glyphs, open on purpose
      (the driver saying its icon would retire the line). The backend
      ratchet does not take the provider ids: `registry` is an ordinary word
      of the core's Rust (`types_registry`, `HostRule::Registry`).

12. **Wave 12 — the tails** (2026-12-24):

    - A provider's driver says its mark: `ProviderDriver::icon` (provided as
      none), one SVG document in `currentColor`, which `GET
      /studio-connector/v1/providers` answers as `icon`. The assistant kit
      brings Anthropic's and OpenAI's (the Simple Icons paths admin-mfe kept,
      CC0) and a sparkle for the model gateways, the Gitea kit a cup of tea.
      connections-mfe and admin-mfe draw a provider's own mark as a CSS mask
      (`providerIconUrl` in mfe-shared), never as markup, and else their own
      marks for the core's providers or the generic one. connections-mfe's
      glyph map and admin-mfe's `ConnectorLogo` name no kit's provider: the
      `llm-gateway` line, the last class B line, is gone.
    - The frontend names ratchet reads the ids a driver is given by
      configuration: a driver whose `provider` is `self.provider` lists the
      ids its kit knows of in its file's `CONFIGURED_PROVIDERS` (the
      assistant kit's `token-factory`, the deprecated variables' gateway),
      and one without that list fails the test. A core string
      `token-factory` is now a kit's name.
    - The boot proof's check 5 (§1.3): an organization made after boot has
      no type or field of origin `kit` and no `shows` tab onto a kit's type,
      and the provider list names no kit's provider (read from the kit
      crates, as the ratchet reads them, and their connector plugin
      instance ids).

### 3.1 What is left before the allowlists go

The boot proof blocks since wave 7. What keeps the allowlists:

- ~~the core's dev-dependencies on every kit's crate~~ (wave 5c: its
  tests run on the repository's files, on fake kits, or in the assembly);
  its normal dependencies, features, `registered_gears.rs`, the
  `include_str!` of kit.json and the CI crate lists went in wave 5a;
- ~~kit config in the core profiles~~ (wave 5b), and ~~the
  types-registry's static entities of kit types~~ (wave 10: a kit's
  `types:`);
- ~~the requires check's allowlist in the core~~ (wave 9: the assembly's)
  and ~~`ontology.core.json`'s `activity`~~ (wave 9: class C);
- ~~the repository sync code in mfe-shared~~ (wave 8: project-git-shared),
  and ~~the core MFEs' imports of kit packages~~ (wave 9:
  `kitImports.allowlist.txt` is empty).

Nothing is left that names a kit in the core's code or profiles, and since
wave 12 no allowlist holds a class B line: the brand glyphs are the
drivers'. The allowlists stay as ratchets of class C lines: they shrink,
never grow.

## 4. Traceability

- **Design**: [studio-kits](studio-kits.md) §3.31
- **ADRs**: [ADR-0068](../adr/0068-studio-is-a-shell-and-everything-inside-it-comes-from-kits.md),
  [ADR-0079](../adr/0079-core-knows-no-kit-kits-contribute-through-core-ports.md),
  [ADR-0090](../adr/0090-gitea-is-a-kit-and-an-organization-chooses-its-ci.md)
- **Code**: [`studio-backend/src/assembly/core_kit_tests.rs`](../../studio-backend/src/assembly/core_kit_tests.rs),
  [`studio-frontend/src-app/app/shellNamesNoKit.test.ts`](../../studio-frontend/src-app/app/shellNamesNoKit.test.ts),
  [`scripts/core-boot-proof.mjs`](../../scripts/core-boot-proof.mjs)
