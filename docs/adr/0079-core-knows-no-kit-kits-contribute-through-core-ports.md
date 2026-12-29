---
type: adr
status: accepted
date: 2026-11-25
---

# ADR-0079: The core knows no kit, and kits contribute to it through the core's ports

**ID**: `cpt-studio-adr-core-knows-no-kit`

Status: **accepted** (2026-12-16, Amendment 1; amended 2026-12-17, Amendment 2; amended 2026-12-21, Amendments 3 and 4) · Date: 2026-11-25 · Builds on `cpt-studio-adr-shell-and-kits` (ADR-0068: Studio is a shell), `cpt-studio-adr-domain-model-split` (ADR-0070: the core model), `cpt-studio-adr-kit-claims` (ADR-0071: kits claim gear types, tools and routes), `cpt-studio-adr-kit-gears-at-runtime` (ADR-0077: a kit gear beside Studio)

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [1. The core is an empty Studio](#1-the-core-is-an-empty-studio)
  - [2. Kits bring everything else](#2-kits-bring-everything-else)
  - [3. Dependencies go one way: kit to core](#3-dependencies-go-one-way-kit-to-core)
  - [4. The core's ports](#4-the-cores-ports)
  - [5. Which kits run is a setting](#5-which-kits-run-is-a-setting)
  - [6. Partner kits are services beside Studio](#6-partner-kits-are-services-beside-studio)
  - [7. Where today's gears go](#7-where-todays-gears-go)
- [Migration order](#migration-order)
- [Amendment 1: accepted, with the kit decisions of 2026-12-15](#amendment-1-accepted-with-the-kit-decisions-of-2026-12-15)
- [Amendment 2: the edition's file owns its kit set](#amendment-2-the-editions-file-owns-its-kit-set)
- [Amendment 3: a kit acts in a tenant on the core's proof](#amendment-3-a-kit-acts-in-a-tenant-on-the-cores-proof)
- [Amendment 4: the last three kit gears' ports, and how kits depend on each other](#amendment-4-the-last-three-kit-gears-ports-and-how-kits-depend-on-each-other)
- [Consequences](#consequences)
- [Confirmation](#confirmation)

<!-- /toc -->

## Context and Problem Statement

ADR-0068 made Studio a shell, ADR-0070 split the model into a core and kits,
and ADR-0071 let a kit claim the gear types, tools and routes it stands for.
The backend's code has not followed. Every gear is linked into one binary, and
the gears that would be the core name the kits' gears directly: on 2026-11-25,
11 core-side modules name a kit's gear in 30 places (module → gear pairs,
outside tests and comments). studio-mcp lists seven kits' tools by hand;
organizations, the PDP plugin, studio-kits and studio-session each reach into
three or more.

So no kit can be left out of a build or switched off in a deployment: the
core does not compile, or does not start, without it. And every new kit adds
lines to the core.

## Considered Options

1. **The core knows no kit; kits contribute through the core's ports.** Each
   place where the core lists kits' work becomes a port the core declares and
   kits fill.
2. **Keep the core naming kits, and gate each reference on whether the kit is
   installed.** Simple at first, but every kit keeps a line in the core and
   the core keeps growing.
3. **Split the core and kits into separate crates now.** The final shape, but
   too much in one step; the ports are needed first either way.

## Decision Outcome

Chosen: **1**, with 3 as where it ends.

### 1. The core is an empty Studio

The core works with no kit installed. It holds:

- sign-in, people, organizations, workspaces, projects, members and roles;
- the kit registry and kit installation;
- the domain-model mechanism and `/query`, with no types of its own beyond
  the core model (ADR-0070);
- the MCP endpoint, with no tools of its own;
- connections and secrets storage;
- tasks and events; notifications and presence.

### 2. Kits bring everything else

A kit brings its screens (MFE), its model types, optionally its own backend
gear, and its **contributions to the core through the core's ports** (§4).

### 3. Dependencies go one way: kit to core

A kit's gear may use the core's ports and SDKs. The core never names a kit's
gear: not its types, functions or tables. A test holds the code to this
(see Confirmation).

### 4. The core's ports

Each port is a registration the core reads, not a list the core writes. A
kit's gear registers in its own module, so adding a kit changes no core file.

| Port | What a kit contributes | Today |
|---|---|---|
| **MCP tools** | its tools, in a stable order | studio-mcp lists every gear's tools |
| **Overview blocks** | the blocks on a project's and an organization's Overview | organizations composes them from kits' gears |
| **Access rules** | the PDP's rules for its own resource types | ported: kits register `ServiceRule`, `GearHeldMetadata` and `ServiceOnlyResources` (inventory); studio-authz-plugin names no kit |
| **Connector drivers** | a driver behind a connection kind | studio-connector names llm-proxy |
| **Background work** | task kinds and schedules | studio-session, studio-kits start kits' work |
| **Cost metering** | what it meters and how it is priced | organizations ported: kits register `CostMeter` (inventory, studio-usage); sessions still read usage by name |
| **Project status** | its facts about a project's status and delivery path | ported: kits register `StatusContributor` (inventory) answering a `StatusPart`; organizations merges them in `order` |
| **Project creation** | a step of a project's creation run, or a field its configuration starts with | ported: kits register `CreationStep` and `CreationField` (inventory); the plan keeps the step keys and their order |
| **Rollup counts** | per-project counts for the portfolio and the projects table | ported: organizations declares `DocumentCounter`, `ArtifactCounter` and `RowSignalSource`; kits publish them on the ClientHub |
| **Repository metrics** | the metrics board's git, CI and task half | ported: the analysing kit registers `RepositoryMetricsSource` (inventory, studio-insight) |
| **Kit parts** | which status steps, signals and path stages its tab owns, and the tab a step or signal opens | ported: kits register `ProjectKitParts` (inventory), `opens` names the tab (`("kind", "components")`) |
| **API domains** | the first path segment of its REST API, for the API-contract lint | ported: kits register `ApiDomain` (inventory); `api_contract::DOMAINS` lists only the core's |
| **Command line** | a `studio-backend` subcommand that runs before the configuration is read | ported: kits register `CliCommand` (inventory): the build Job's steps, `research-emulator` |
| **Catalogue model types** | the model types its catalogue node types become | ported: `HeldNodeTypes.entities` (inventory, studio-product's two) |
| **Kit runtime** | a built-in kit's function: its routes on studio-kits, what it registers on the hub | ported: `mna` and `project-lifecycle`, each a crate of its own, register the port's `studio_kit_ports::runtime::KitFunction` and read their kit's state in a project (and, for a project's phase, an organization's projects) through `KitObjects` (#1201); the core's own `KitFunction` (`kit_registry/runtime.rs`) has no registration left; studio-kits mounts a function's routes only where its `kit.json` claims them (a write in its `gears`, a read in `permissions.reads`) and refuses to start otherwise |
| **Domain model** | its layer of an organization's model (ADR-0070), and a read of the effective model | ported: `studio_kit_ports::model::DomainModel` on the ClientHub, filled by studio-kits (#1200): the effective model with every piece marked by its layer, and a kit's layer brought in only as its installed version's manifest records it |

In process a port is a static registration (`inventory`); for a kit's gear
beside Studio it is the directory (ADR-0077 §6).

Two choices in the organizations ports. The rollup counts are ports of
their own, published on the ClientHub, not Overview blocks: blocks answer
an Overview with tiles, while a rollup is one row per project whose JSON
fields are pinned, so the core declares the counts and the kits answer
them. And the delivery path's stage ids and their order (`STAGES` in
`project_path.rs`) stay in the core: they number the stages the same on
every tab. A kit declares only a stage's title, its tab and that the stage
is its own.

### 5. Which kits run is a setting

Our own kits are in the binary and switched on by configuration. A switched-off
kit's gear does not start: no database, no tasks, no routes. Switching it on
needs a restart, not a rebuild. Cost management is a kit for now and its own
gear later.

The setting is `vendor.studio.kits` in the backend's configuration
(`src/composition.rs`):

```yaml
vendor:
  studio:
    kits:
      enabled: all     # default; `none`, or a list of kit slugs
      disabled: []     # default; kit slugs taken out of `enabled`
```

Both keys take a YAML list or one comma-separated string. `config/k8s.yaml`
and `config/docker.yaml` read them from `STUDIO_KITS_ENABLED` (default `all`)
and `STUDIO_KITS_DISABLED` (default empty); the Helm chart renders those from
`backend.kits.enabled` and `backend.kits.disabled`. With neither set every kit
runs, so a deployment that does not mention it behaves as before. A slug no
kit has stops the boot, so a typo cannot leave running a kit that was meant
off.

**Editions (amended 2026-11-27).** A third key, `edition` (`studio`, the
default, or `glasshouse`; `STUDIO_EDITION`, Helm `backend.kits.edition`),
names a set of kits. Each built-in kit lists the editions it runs in
(`editions` in its `kit.json`); a kit that lists none is `studio`'s. `all`
and an unset `enabled` mean every kit of the edition; a list in `enabled`
names kits of any edition, on purpose. Every kit that predates editions is
`studio`'s, so a deployment that names no edition runs what it ran before. An
edition the build does not know stops the boot. Why: Glasshouse is a Studio
installation with its own set of kits (`docs/glasshouse-plan.md`).
*Superseded by Amendment 2:* the edition's file, not each kit, names an
edition's kits.

How it is held:

- A kit's gear registers its kit in its own module
  (`crate::composition::KitGear { gear, kit }`) and asks the composition first
  in `init`, `register_rest` and `migrations`: switched off, it starts nothing,
  mounts no route and runs no migration. A gear no kit registers is the core's
  and always starts. No core gear depends on a kit's gear (`deps`), so the core
  starts with no kit.
- Every port drops the contributions of a switched-off kit's gear: MCP tools
  and instructions, Overview blocks, status contributors, project creation
  steps and fields, cost meters, the repository metrics source, inbox sources,
  service access rules, schedules and catalogue model types.
- A kit without a gear of its own (`gears-matcher` in studio-product,
  `constructor-research` in studio-environments) is switched off through its
  claims (ADR-0071): its claimed MCP tools leave `tools/list`, and its claimed
  routes and tools answer `KIT_NOT_INSTALLED`, saying the deployment does not
  run it. Its status steps and signals are hidden even where every kit
  applies.

### 6. Partner kits are services beside Studio

A partner's kit never enters our binary. It runs as a service beside Studio,
as gears-matcher and spec-graph do, and joins through the directory and the
same ports (ADR-0077).

### 7. Where today's gears go

By folder under `studio-backend/src/`:

- **Core**: `user_profile`, `organizations`, `studio_session`, `kit_registry`,
  `domain_model`, `tasks`, `studio_events`, `scheduler`, `identity_directory`,
  `studio_authz_plugin`, `credstore_pg`, `secrets_bootstrap`, `connectors`,
  `mcp`, `notify`, `presence`, `assembly`, and the shared root modules
  (`org_scope`, `pagination`, `idempotency`, `plural`, `model_metadata`,
  `model_sweep`, `derived_view`, `project_path`, `project_sources`,
  `catalog_graph`, `data_places`, …).
- **Kit gears**: `git_proxy` (project-git), `documents`,
  `spec_quality` (project-specs), `spec_mapping` (spec-mapping), `spec_graph`,
  `environments` (delivery), `product` (project-product),
  `components_catalog` (components), `reports` (org-reports), `usage`
  (org-costs), `insight` (a new kit, insight), `llm_proxy` (assistant),
  `studio_theia` (ide), `gears_matcher` (gears-matcher: the Studio side of
  the gears-matcher service, ADR-0076; its routes and tools are claimed in
  studio-product), `research_emulator` (constructor-research: the stand-in
  for Constructor Research, ADR-0049, contributed as a `CliCommand`).
  `artifact_ingest` (project-git) has left `src/`: it is a module of the
  Project Git kit's crate (`kits/project-git/backend/src/artifact_ingest/`,
  #1201).
- **Kits in their own folder** (`kits/<slug>/`: `kit.json`, `backend/` a
  crate of its own on `studio-kit-ports`, `mfe/`): `vendor-code`
  (studio-vendor-code), `spec-graph` (studio-spec-graph), `mna` (the
  built-in kit's function on the kit-runtime port, the crate `mna-kit`,
  #1201) and `project-lifecycle` (the same, the crate
  `project-lifecycle-kit`, #1201; no MFE of its own: its screens are the
  shell's).
  `delivery` (#1201) is in its folder too (`kits/delivery/`: `kit.json`,
  `mfe/` with `infrastructure-mfe`, and studio-environments with the
  Kubernetes connector plugin as the crate `delivery-kit` in `backend/`,
  studio-kits.md §3.20).

Each kit is described by its built-in `kit.json` (`kit_registry/builtin/`, or
`kits/<slug>/kit.json` for a kit in its own folder: screens, model, inbox,
MCP tools, claims), and reaches the core only through the ports of §4.

## Migration order

1. **MCP tools.** Each gear registers its own tools; studio-mcp collects them.
2. **Overview blocks.** organizations stops composing kits' blocks.
3. **Access rules.** The PDP plugin takes kits' rules from a registry.
4. **The rest**: connector drivers, background work, cost metering, and the
   single references (studio-kits, studio-session, notify, project paths and
   sources, catalog graph, derived views).
5. **The composition switch**: a kit's gear starts only when the
   configuration turns it on (§5: `vendor.studio.kits`, Helm
   `backend.kits`). Built: every kit gear and port asks
   `crate::composition`; `src/composition_tests.rs` starts the core with no
   kit and takes one kit out.
6. **A kit's backend as a crate of its own** (#1158, step 1). The ports a
   kit gear names are a crate, `studio-backend/crates/studio-kit-ports`:
   `KitGear` and `ApiDomain` (the types `inventory` collects), `gear_on` /
   `stands_down` (answered by the core, which submits its `Composition`
   through `inventory`), the task contract, registry and queue traits,
   a narrow `GitConnections` port (studio-connector publishes it on the
   ClientHub), `acting_in_org` and `PageQuery`. The core re-exports each from
   where it was. Done for Vendor code: `kits/vendor-code/backend/` is the
   crate `vendor-code-kit`, which depends on the ports and external crates
   only and is linked by path; `core_kit_tests.rs` holds it to that.
   Done for Spec graph too (#1180): `kits/spec-graph/backend/` is the crate
   `spec-graph-kit`. The ports grew what it needs: the MCP port
   (`studio_kit_ports::mcp`, `ToolSet` and the `Api` a tool calls through,
   `api_as`), the access-rules port (`access::ServiceRule`), the claimed
   routes' check (`claims::RouteClaims`, published by studio-kits) and a
   project as a kit reads it (`project::ProjectReach`, filled by Project
   model's documents gear; `project::ProjectSources`, filled by the core over
   the project's config and the checkout port).
   Done for M&A due diligence too (#1201): `kits/mna/backend/` is the crate
   `mna-kit`, the first built-in kit's *function* out of the core. The ports
   grew the kit-runtime port (`studio_kit_ports::runtime`: `KitFunction`,
   `KitRoutes`, `KitHost`; `KitObjects`, a kit's state in a project behind
   a `KitScope`, its types by their overlay names; `ProjectAccess`;
   `Refusal`, answered as studio-kits answers it) and two project ports
   (`project::ProjectConfigs`, a project's owner and sources;
   `project::SourceHistory`, a source's authors from this server's checkout),
   each taking a caller and ids, so ADR-0070's layers fit behind them.
   Done for Project lifecycle too (#1201): `kits/project-lifecycle/backend/`
   is the crate `project-lifecycle-kit`, and no built-in kit's function is
   left in the core. The ports grew `runtime::KitObjects::projects_where`
   (an organization's project objects whose kit field holds one of some
   values, for every project's phase) and `project::ProjectPhases`, moved
   from the core, which the kit registers and studio-organizations' rollups
   read.

   Done for the delivery kit (#1201): `kits/delivery/` holds its `kit.json`,
   its MFE and studio-environments with the Kubernetes connector plugin, the
   crate `delivery-kit`. The ports grew `composition::kit_on`,
   `claims::KitGate` (whether a kit applies where a call acts, and the one
   `KIT_NOT_INSTALLED` answer) and the schedules port (`tasks::Schedules`),
   then the build records (`builds`), the delivery path (`path`), the
   product's description (`product`), the registry client and URL guard
   (`registry`, `url_guard`), the connection catalogue
   (`connectors::ConnectionCatalog`), a project's source checkouts
   (`project::SourceCheckouts`), the Inbox's tool sources (`inbox`), the
   person resolver (`org::PersonResolver`) and the start-up sweep
   (`records::TenantMover`). Thin core adapters answer them: the core keeps
   the stores and parsers behind them (studio-kits.md §3.20).

## Amendment 1: accepted, with the kit decisions of 2026-12-15

Date: 2026-12-16 · Epic #1197 (wave 0) · #1200, #1201, #1202 · Accepts this record.
Narrows §6 and adds to §7.

- **§6, narrowed** (decision 1). A partner's kit with a backend runs beside Studio only
  as a platform kit: a platform administrator installs it, and one shared instance
  serves the installation (ADR-0077 Amendment 1). A kit an organization adds for itself
  ships no backend until per-organization backends are taken up.
- **§4's ports are the published contract** (decision 2). `studio-kit-ports` is released
  as a tag of this repository, `studio-kit-ports-v<version>`, and a kit in its own
  repository depends on it as a git dependency pinned to that tag. Semver as Cargo reads
  0.x: a change a kit must adapt to raises the minor, an addition or a fix the patch (the
  crate's `CHANGELOG.md`). The shell's side is the shell SDK on GitHub Packages
  (`shell-sdk-v<version>`), and `kit.json` names the Studio range. No registry.
- **The ports are shaped for layers** (decision 3). Every port takes a caller and ids and
  names no store, so ADR-0070's layered model (Amendment 1 there) fits behind them; a kit
  contributes its model as its own layer through the domain-model port.
- **§7, added.** `dependency-map` is a kit in its own folder too: `kits/dependency-map/`,
  the crate in `backend/` on `studio-kit-ports` (ADR-0088, #1220).

**Implemented** (2026-12-16): migration steps 1–5; step 6 for Vendor code
(self-contained since #1199), Spec graph (#1180), M&A due diligence and Dependency map;
Gears matcher (`kits/gears-matcher/`) and Insight (`kits/insight/`, a kit.json of its
own now) are crates on the ports too, and so is Specs' `spec_quality`
(`kits/project-specs/`; its `documents` is still `src/`'s), the IDE kit's studio-theia
(`kits/ide/`, `ide-kit`), Project Git's studio-git and studio-artifact-ingest
(`kits/project-git/`, `project-git-kit`; the sync on the Git-host, sources, checkout and
artifacts ports of the unreleased ports version), Costs' studio-usage (`kits/org-costs/`, `org-costs-kit`), the
Gitea kit's driver and Git spaces (`kits/gitea/`, `gitea-kit`, on the Git-host driver
and Git space catalogue ports), Reports' studio-reports (`kits/org-reports/`,
`org-reports-kit`, on the roadmap, objects and repository-file ports of the unreleased
ports version), Delivery's studio-environments with its Kubernetes connector plugin
(`kits/delivery/`, `delivery-kit`, on the builds, path, product, registry and inbox
ports of the unreleased ports version) and Spec mapping's studio-spec-mapping
(`kits/spec-mapping/`, `spec-mapping-kit`, on the catalogue, document-capability and
reading-hook ports of the unreleased ports version) (#1201); the Audit kit's studio-audit
(`kits/audit/`, `audit-kit`, the recorder of the audit port, ADR-0092) is a crate on the
ports from its start.
`studio-kit-ports-v0.1.0` and `shell-sdk-v0.1.0` are tagged; `shell-sdk-v0.1.0` was cut before
the shell SDK package existed and published only `studio-mfe-shared` and
`studio-frontx-template-shell`, so `shell-sdk-v0.1.1`, which CI tags when its bump merges, is the
first to publish `@constructorfabric/studio-shell-sdk` (#1155). The MCP-registration port
(`mcp::ToolSet`, `mcp::Instruction`) is in 0.1.0. The domain-model port
(`studio_kit_ports::model`, #1252), the kit-runtime port and the project ports are in
0.2.0, which CI tags when its release merges. The kit registry names no kit (#1198), and the core-kit allowlist is empty.

**Pending:** a kit crate taken as a git dependency pinned to a tag and switched on by
`vendor.studio.kits`, and the Studio range checked at load (#1200, #1155); built-in kits
out of `studio-backend/src/` and `mfe_packages`, one per change (#1201); a kit gear
beside Studio (#1202).

## Amendment 2: the edition's file owns its kit set

Date: 2026-12-17 · Epic #1197 · #1222 · Replaces §5's "Editions (amended 2026-11-27)".

- **One source.** An edition's kits are its file,
  `studio-backend/editions/<edition>.json`, compiled into the backend:
  `{ "edition", "kits": { "required": [{slug, version?, reason?}], "default": [slugs],
  "optional": [slugs] } }`. A built-in kit the file does not list is not part of the
  edition and does not run. The slugs are data; the core still names no kit.
- **Levels.** `required`: always on; the boot stops if the deployment switches it off and
  an uninstall that would stop it applying is refused (`KIT_REQUIRED_BY_EDITION`).
  `default`: a base kit of every organization; a deployment may switch it off. `optional`:
  on, a base kit of no organization until somebody installs it (what `opt_in` said).
- **The kit no longer decides.** `editions` and `opt_in` leave the built-in kits'
  `kit.json`. A linked kit (a crate at a tag) that still carries them is read, warned
  about at start, and not heeded. A shelf kit, loaded at run time and listed by no
  edition's file, keeps its own `editions` as the only filter (`KIT_NOT_IN_EDITION`).
- **The deployment narrows, never adds.** `vendor.studio.kits.edition` selects the file;
  `disabled` switches `default` or `optional` kits off and refuses a `required` one;
  `enabled` keeps `all`, `none` and a list, but a list may name only the edition's own
  kits. A Helm edition overlay sets only `edition`.
- **Readable.** `GET /studio-kits/v1/edition` and the MCP tool `kits_edition` answer the
  edition, its levels and each kit's level and state; the Kits screens show the level.

Why: three places said what an edition is (each `kit.json`, Helm values, the first
slice's required-kits file); a kit could place itself in an edition and a deployment
could add a kit to one. The edition is the product, so the edition says what it holds,
reviewed in one file with each Studio release. The resolved kit set of each edition did
not change (`composition_editions_tests`, against a fixture computed from the old
`kit.json` values). Design: `docs/design/studio-kits.md` §3.25.

## Amendment 3: a kit acts in a tenant on the core's proof

Date: 2026-12-21 · Epic #1197 · Narrows Amendment 1's decision 3 ("every port takes a
caller and ids").

- **A proof, not an id.** A port that acts in an organization, workspace or project as
  Studio, or reads its people, takes `studio_kit_ports::reach::Reached`: the core's proof
  that the request's subject reaches that tenant, carrying the subject and the same
  subject acting there. Only the core makes one. The process has one `Voucher`; the core
  takes it as it starts (`run_cli`, before a kit's command line or gear runs) and does
  not start when something took it first. The core's check, `TenantReach` on the
  ClientHub (studio-organizations), reads the tenant as the caller, under the PDP's
  tenant rule and the caller's memberships, and makes the proof where that read passes.
  The kit runtime's `ProjectAccess::reach` answers one for a route; a background run
  carries its tenant's (`TaskContext::reach`), and another tenant is proven for it only
  where the person who asked for the run reaches it now.
- **The ports, each against its proof.** The organization directory names a tenant at or
  under the one proven, any organization to a vendor organization's subject (a vendor
  picks its company by name, ADR-0086), and a vendor organization to anybody. The alias
  resolver, the member aliases and the roster answer the proven organization's active
  members only. An organization's Git space opens, and a kit's project is created, for
  the organization's
  own proof or a vendor organization's (a share's versions land in the company,
  ADR-0073 Amendment 4); the vendor flag is a platform administrator's, and the kits'
  records refuse any gear that is no kit's, so a kit cannot grant it. The Git space
  catalogue keeps one ledger, one secret and its provider's connections, and acts in an
  organization only on a proof. `acting_in`, `acting_in_org`, `org_of` and `in_org_of`
  leave the ports; the core keeps its own.
- **What it is.** A contract between linked code, enforced by the type system: a kit that
  only passes on what the core gave it reaches nothing its caller does not. It is not a
  sandbox. A kit linked into the backend can still build a `SecurityContext` of its own,
  so a kit from another publisher is reviewed before it is linked, as §6 and Amendment 1
  already require; a gear beside Studio (ADR-0077) is held by the directory instead.
  Such a gear makes its proofs only from Studio's answer, and every call it makes is
  checked again on Studio's side (ADR-0077 Amendment 4).

- **Closed in 0.3.0 (residuals).** A run's bookkeeping acts on the proof: the task queue
  queues a run only in the tenant its `Reached` proves (`NewRun::within`), and reads,
  stops and retries a run by id, lists recent runs and runs of a type, only within it
  (`TaskQueue`, `RecentRuns`); a derived view's run is queued on the proof
  (`derived::request`); `Schedules::find` finds only a schedule kept for the proven
  tenant (`kept_for`, `SCHEDULE_TENANT_KEY`), and a run a schedule fired, which nobody
  asked for, is handed by `reach_for_run` to the tenant its schedule is kept for and the
  ones under it, and to no other (`RunReach::kept_for`). Such a run acts as the schedule
  (the scheduler's subject), so what it queues on its proofs, the walk it hands to its
  organization and what that walk queues, is the schedule's and reaches as far. Where a kit picks the tenant of an audit
  or usage record, it is the proof's: `AuditEvent::in_reached`, the IDE agent's noted
  question in the project the core proves, the assistant's usage in the tenant its
  proof acts in. A CI check (`scripts/check-kit-identity.mjs`) fails when a kit's
  crate builds a `SecurityContext`, takes the voucher or vouches outside its tests;
  the Project Git kit's source detach and the audit kit's dropped-events record no
  longer build one.
- **Closed: the kits' records.** `KitRecords` takes the proof besides the tenant a
  document is kept on, and admits that tenant only where the proof sees it, by the
  directory's rule (at or under the proven tenant, any organization for a vendor
  organization's proof, a vendor organization's own for any: a share's ledger is kept
  on both sides). The core writes the document as the gear's own subject, which it
  makes, through the domain model where the type is kept there. The delivery, costs and
  product kits keep their rows this way, and vendor-code threads the proofs of both
  organizations through its share ledger. Where a kit reads as itself what its own
  rules let the caller use (an environment's shared connections, the secrets it keeps),
  the core makes the gear's identity in a tenant at or under a proven one
  (`TenantReach::as_gear`), for a kit's gear only.
- **Closed: a run acting as the person who asked.** `RunReach` proves a run's worker in its
  tenant; what only a person may read (a member's own Research sign-in, ADR-0049 §1)
  needs a proof of that person. The core records the subject of the proof a run is
  queued on, which a kit cannot write, and `TenantReach::reach_asker` makes at run
  time a proof whose caller and `acting` are that person, after reading the tenant as
  the person again. A run nobody asked for (a schedule's), or one whose person has
  since lost the tenant (removed from the organization or the project), is refused:
  the run fails rather than act for somebody who may no longer. The kit names whom it
  expects (the delivery kit's payload keeps its requester), and a run whose payload
  names another subject than the core recorded is refused. A run that queues a
  follow-up for its person (a build that deploys after it) queues it on that proof,
  so the follow-up is asked for by the same person.
- **Closed: schedules and the board sync on a proof.** `Schedules::ensure` takes the
  proof of the tenant a schedule is kept for, and the core refuses a payload naming
  another (`SCHEDULE_TENANT_KEY`): the tenant a scheduled run is handed to is one its
  maker reached. Only the platform's root keeps a schedule whose payload names no
  tenant, the platform's own, on a platform administrator's proof. The catalogue's
  `RoadmapCatalog::sync_board` takes the proof of the board's tenant and queues on it,
  so the reports' refresh run passes on its own (`RunReach::home`).
- **Closed: a gear's own identity is the core's.** The objects port answers its own
  reach as the gear (`OrgObjects::kept_by_gear`, which `KeptByGear::wrap` asks for);
  the core makes the identity, and `objects::as_gear` leaves the ports. The Project Git
  kit's copy of the wrapper goes. The catalogue reads the platform's tier, which every
  organization reads (ADR-0042 §1), through `TenantReach::as_gear_reading_root`: on
  any proof of its caller the core makes the gear a reader of the root, a subject apart
  from the gear's own, and the core's stores refuse it any write (the catalogue graph's
  sink; a domain object's write, also where the port re-makes a caller as the gear).
  `TenantReach::as_gear` admits the proven tenant and the ones under it, and the root
  only on a proof of the root, a platform administrator's: writing the platform's tier
  takes one.
- **Closed: the IDE kit's broker identity.** The broker's producer needs an identity
  in the session's tenant by design (the broker authorizes producers by tenant). The
  core proves that tenant from the session's control token
  (`StudioSessionDiscoveryClientV1::reach_control_token`; for a desktop, the member's
  own proof), and makes the gear itself there (`TenantReach::as_gear`); an event
  without a proof of its tenant is not published.
- **Closed: the catalogue's own acting-in.** The Components kit acts in a tenant
  only on the core's proof, picked in one place (`CatalogService::acting_in`): in
  one of its runs, the run's own tenant, or another the core proves for the run
  (`reach_for_run`); the platform's root on a platform administrator's proof
  (`reach_platform`); any other tenant as the caller reaches it (`reach`). A refusal
  stays one, with no other tenant acted in instead. The hourly registry walk, which
  nobody asks for, reads the projects of the organization its schedule is kept for
  and no other's; a project's own catalogue sync that a walk a person asked for
  queues is queued on that person's proof (`reach_asker`), so it is proven the
  project as they reach it. The platform's
  tier (its sources, its gear curators, a publish through its catalogue source) is
  written only by a platform administrator; every organization reads it as the
  catalogue's reader of the root, which writes nothing. The publication queue is the
  one write there on an organization's proof, and the core makes it: a request joins
  the platform's approval queue, and leaves it, through the objects port
  (`OrgObjects::submit_approval`, `withdraw_approval`) on the core's proof of the
  requesting organization (its administrator's when it asks, deprecates or merges),
  and the core writes it in the root as its own, under that organization only.
  `registry::in_tenant` is gone, and with it the check's last allowlist entry: the
  allowlist is empty.
- A curator answers a request without reaching the organization that asked. A kit
  declares the platform privilege that answers its kinds of the queue
  (`access::PlatformPrivilege`: the components kit's `component.curate` answers
  `gear-publication`); the platform's administrators and the people a platform
  administrator named (the core's own list, `reach::set_platform_contributors`) hold
  it, and no kit grants it. The core's word that a caller answers one open request
  (`reach::ApprovalAnswer`, `TenantReach::answer_approval`) is made only for a kind a
  switched-on kit's privilege answers, for its holder, while the core holds the
  request open. On it the answering kit's own gear, as itself, is proven in the
  organization that asked and the tenants under it (`TenantReach::reach_answering`):
  what reads the request's subject there and writes the answer onto it, never the
  curator and never the platform's root. The core takes the request out
  (`OrgObjects::close_answered`). A curator writes nothing of the platform's tier
  on it: a publish into a gear repository is on their own word as a contributor, and
  one through the platform's catalogue source stays a platform administrator's.

Released as `studio-kit-ports` 0.3.0 (a minor: every kit that calls one of these ports
adapts).

## Amendment 4: the last three kit gears' ports, and how kits depend on each other

Date: 2026-12-21 · Epic #1197 (wave 3) · #1201 · Adds to §3 and §4.

Three kit gears are still in `studio-backend/src/`: studio-documents (the Specs kit,
`project-specs`), studio-components-catalog (`components`) and studio-product
(`project-product`). Each reaches the core through `crate::` paths. Grouped:

| Group | What the gears name | Decision |
|---|---|---|
| Core infrastructure with no port | the derived-view framework (`derived_view`) | **port** `studio_kit_ports::derived` (below) |
| | the catalogue graph's store (`catalog_graph`: its sinks, vocabulary, held node types) | **port** `studio_kit_ports::catalog_graph` (below) |
| | the data-places listing (`data_places::{note, store_name}`) | **port** `records::{note_store, store_name}`, beside `records::keeps_in_model`, which already notes through `StoreNotes` |
| | a type the deployment profile declares for a gear (`gts_inventory::ProfileDeclaredType`) | **port**, moved into `gts_inventory`: a kit's gear submits it |
| Already a port | `tasks::{NewRun, register, RunView, TaskQueue, ...}`, the scheduler's `ScheduleSpec`, `Schedules`, `payload_matches` (`tasks`); `model_sweep::{TenantMover, register}` (`records`); `gts_inventory::{GtsSchemas, TYPES_REGISTRY, entry, ...}`; `studio_events::StudioEventPublisher` (`events`); `user_profile::{PersonResolver, OrgAuthority, IDENTITY_INSTANCE_ID}` (`org`); the Overview blocks, rollup counts, `ProjectsOf`, `ProjectKitParts`, `PathStage`; `pagination`; `mcp::sdk`; `composition`; `ApiDomain`; `GearHeldMetadata` (`access`); `project_sources::{ProjectSource, read, read_config, update_config, read_checked, ShareMode, ...}` (`sources`); `connectors::sdk::git_checkout`, ownership's `NotOwned` and its hints (`git_checkout`, `connectors`); `kit_registry::port::with_claimed_routes` (`claims::RouteClaims`) | the gear names the port's path instead of the core's re-export; a pure rename |
| Not core | `object_store` | studio-documents' own seam to the file-storage gear (an external gear reached over HTTP), used by no other gear: it moves with the gear |
| | `flight_cache`, `idempotency`, `plural`, `gdl_literal`, `test_pg`, `test_env`, `org_scope::{OrgCtx, OrgAccess, PARAM, PARAM_DOC}`, `organizations::sdk::organization_of` | utilities: the kit's crate keeps its own copy, as the Project Git, Delivery and Reports crates do; the core keeps its own for its gears |
| | `billing::sdk`, `crate::x` and the like in the catalogue's tests | not dependencies: fixtures the registry-readiness check reads as text |
| Reached through gears-rust | account-management (`AccountManagementClient`), graph-storage, types-registry, credstore | a kit depends on those crates directly and resolves their clients on the ClientHub; no port. What the core decides on top of them (which store, whether a tenant's records are moved) stays behind the ports above |
| Kit to kit | studio-documents → studio-product (`ProductProposals`, beside the already ported `DeclarationFile`, `PullRequestText`, `ProjectFiles`); studio-components-catalog → studio-product (`Products`, `GearScaffolds`, `GearDeclarations`, `GearContributions`, `NewGear`, `Gearbox`, `CorpusSource`, `GearConfig`, `declaration_manifest`, `engine`, `with_gear_roots`); studio-components-catalog → studio-documents (`CapabilityVocabulary`, `builtin_vocabulary`, `DOCUMENT_TYPE`); studio-product → studio-documents (`SpecTexts`, `SpecText`); studio-product → studio-components-catalog (`Registry`) | neutral contract traits (below) |
| Left for the moves | the project-status contribution (`StatusContributor`, `StatusPart`, `StatusSource`, `FindingFacts`, `ModelFacts`, `spec_queues`, `product_record_facts`); the connector service a gear writes repositories through (`Connectors`, `ConnectorService`, `Repository`, `create_repository`, `FileToWrite`, `GearRepositorySource`, ownership's `Holders`, `Tree`, `within`); the product's writes to a project's configuration (`fold_gear_repo`, `gears_source`, `publish_source`, `set_gears_here`); the domain-model port's scoped list and in-memory double (`DomainObjects::list_in`, `in_memory`); the kit registry's assembly strategies (product); `mcp::tools_by_gear` (catalogue) | ports of their own, each in the change that moves the gear needing it; project creation (`CreationStep` and the rest) is the creation-step port (below) |

**Derived views** (`studio_kit_ports::derived`). The framework stays the core's: how a
view's state and rows are kept (gear-held domain objects, ADR-0066 §8a), the
`studio-tasks` run that computes one, the recompute after every repository sync, a lost
run taken up again. A kit names only the shapes (`ViewSpec`, `ViewInput`,
`ViewStatus`, `ViewState`, `Derived`, `DerivePayload`) and its own `Derive`, and reaches
the mechanism through three functions: `register(hub, derive)` (its run and its
recompute trigger), `request(hub, reached, spec, project)` (queued in the tenant `reached` proves) and `store(hub)`, an
`Arc<dyn ViewStore>` (`ensure_types`, `read`, `mark_computing`, `store`) or `None` where
the deployment keeps no model. A view's records live in the project's organization; a
gear acts there as the core's proof that its caller reaches it carries it
(`reach::reach_organization_of`, Amendment 3), not through an `in_org_of` of its own.
The core answers them as it answers `composition` and `records::client_for`: once, with
`inventory::submit! { DerivedViewsCore(&...) }`, so a kit's `init` may register before
any core gear has started. In a build that links no core, `register` and `request`
refuse and `store` answers `None`: the gear runs without its views.

**The catalogue graph** (`studio_kit_ports::catalog_graph`). The vocabulary every
catalogue node and edge is written in (`gts`: type ids, deterministic instance ids, the
schemas) and the store's contract (`CatalogSink`, `CatalogNodeView`, `GraphNodeType`)
move into the port, with `MemorySink`, the in-memory store a test and a deployment
without graph-storage use, and `HeldNodeTypes`, the node types a gear other than the
catalogue writes (§4's "Catalogue model types"). The core keeps the stores behind the
contract: `GraphSink` on graph-storage and `ModelSink`, the catalogue kept as domain
objects and moved there tenant by tenant. A gear asks for its store with
`catalog_graph::store(hub, gear, StoreChoice { own_tenant, in_model })`; the core builds
the graph or in-memory store, wraps it in the model's, and registers it with the start-up
sweep, so a gear holds one handle and names neither store. With no core linked it is a
`MemorySink`. (Since wave 3d of `docs/design/core-names-no-kit.md` the vocabulary is not
the port's: it is the kits' shared crate `kits/shared/catalog-graph`, which registers its
types with the graph store (`GraphVocabulary`); the store's snapshot and preview calls are
calls for records kept apart, which the caller describes (`Apart`), and the core's stores
name no type.)

**Creation steps** (`studio_kit_ports::creation`). A kit's gear does a step of a
project's creation (`repository`, `scaffold`, `prd`) and fills a field its
configuration starts with (`stages`) through the port, not the core's
`organizations::port`: `CreationStep` and `CreationField` (collected by `inventory`, as
the core's registry already collected them), `CreationStepRun`, `CreationFieldSource`,
the run's plan (`Plan` and its parts), `MadeRepo`, `StepDone`, `StepError` and `retry`
move into the port, and the core re-exports them. The core keeps the order of the
steps (their keys are the run's recorded progress), which gear does each, and the
scope a step acts in: `CreationStepRun::run` takes a `Reached` the core makes for the
organization the project is created in, reached as studio-organizations' service
(Amendment 3), where a step used to build that service context from the plan's ids
(`creation_service_ctx` leaves the port). A field is still read as the caller, with
their bearer.

**Moved: the `repository` creation step** (decided by the owner, 2026-12-28). The
step that makes or attaches a project's repository is the Project Git kit's
(`studio-git`, `kits/project-git/backend/src/creation_steps.rs`), no longer the
Project product kit's: the Glasshouse edition has Git and no Product, and could not
create a project with a new repository. Its plan input, the `MadeRepo` it answers,
its errors and what it records (the project's source marked `gears_here`) are
unchanged; it works through the core's ports only (`repositories`,
`git::GitConnections`, `sources`, `source_roles`), and the product kit's
`ProjectRepositories` contract, which only the step read, is gone. The starter gear
(`scaffold`) stays the product kit's and takes the `MadeRepo` through the port; the
product kit already `requires` `project-git`, so a deployment that can scaffold can
make the repository. No port changed.

**Moved: studio-documents** (2026-12-21). The gear is a module of the Specs kit's
crate (`kits/project-specs/backend/src/documents/`, `project-specs-kit`) and names the
core only through `studio-kit-ports`. `object_store` moved with it; the crate keeps its
own `flight_cache`, `plural` and `test_pg` and reuses its own `idempotency`. The core
reads the crate only in its tests: the types it declares (`declared_types`, for the
model snapshot and the kits' claims) and the event kinds it publishes
(`review_event_kinds`, against the events catalogue).

**How kits depend on each other** (decided by the owner, 2026-12-21; holds for every
kit-to-kit dependency from now on):

- One kit reaches another only through a **neutral contract trait in
  `studio-kit-ports`**, named for what is asked ("read the product's files", "read a
  document"), never for the kit that answers. The providing kit's domain owns its shape.
- The **providing kit registers its implementation** on the ClientHub (or, for a rule
  the consumer runs inline, as `inventory`). The consumer sees only the trait.
- When the provider is off or absent, the consumer gets **no data** and works without
  that feature, as the documents gear does today with the Spec mapping kit's reading hook
  (`spec_reading`) and the catalogue with `spec_needs`.
- So kits stay replaceable: a third-party kit may supply its own implementation of the
  same trait.
- **No crate depends on another kit's crate.** A kit's crate names `studio-kit-ports`
  and external crates only.
- `requires` in `kit.json` is kept for a kit that is meaningless without the other (the
  Gears matcher on `project-product`). None of the three gears is: the Specs kit without
  the product kit loses only the product proposals, the components kit without it only
  the gear scaffolds and declarations, the product kit without the other two only the
  specification texts and the registry's answer. They declare no `requires` on each
  other.

**Implemented for studio-product** (2026-12-21), in ports 0.3.0: the contracts between
the product and components kits, `gears` -- `GearEngine` (the Gearbox engine over the
platform's corpus, with `CorpusSource`), `ProjectGears` (a project's gear repository and
picks) and `GearWrites` (Declare it, Create a gear, Publish, a tag; each write on the
core's proof of the tenant it acts in), answered by studio-product and read by the
catalogue, and `OrganizationGearRepository` (on the organization's proof), answered by
the catalogue and read by studio-product in place of the catalogue's `Registry`; the
roles a project's sources carry and the config edits that move them (`source_roles`:
`description_home`, `gears_source`, `publish_source`, `fold_gear_repo`,
`set_gears_here`), which studio-product writes a project's config with through
`sources`; the assembly strategies the kits provide (`assembly`: `ProvidedStrategy`,
`STRATEGY_CONTRACTS`, the core's `AssemblyStrategies`, answered once through
`inventory`); and the repository port (`repositories`: `Repositories`,
`RepositoryAccess`, `FileToWrite`, `GearRepositorySource`), the core's connector
service a kit writes code through, every call on the core's proof. studio-product keeps
its explanations through `records::client_for` and puts its claimed routes on through
`claims::RouteClaims`. Its service still writes through the core's `Repository`,
`create_repository` and ownership rule, and its creation steps still build the
service's context: both take the core's proof at the move, which threads it from the
routes (`ProjectAccess::reach`), the runs (`reach_for_run`) and the creation run.

**Implemented** (2026-12-21): the `derived` and `catalog_graph` ports with the core's
answers, `records::{note_store, store_name}` and `gts_inventory::ProfileDeclaredType`, in
the unreleased ports version (the same minor raise as the rest of it, `CHANGELOG.md`).
studio-documents, studio-components-catalog and studio-product register, queue and read
their views, build their catalogue store and note their stores through the ports, and
name the tasks, records, GTS-inventory, events, people, scheduler, pagination, MCP,
composition, access and sources items by the port's path. The Overview, rollup, inbox
and connector-ownership items, imported beside core items, follow with the moves; so do
the gears' uses of the core's `acting_in` and `in_org_of`, which give way to the core's
proof (Amendment 3) as each gear leaves the core.

**Implemented for studio-documents** (2026-12-21), in ports 0.3.0: the project status
as a port (`status`: `StatusContributor`, `StatusPart`,
`StatusSource`, the facts, `spec_queues`, `product_record_facts`; the core merges the
parts in order and reads the delivery stages into its own); an organization's objects in
a scope (`OrgObjects::{upsert_in, list_in, delete}`), reached as the gear
(`KeptByGear`) and kept in memory for a gear's tests (`MemoryObjects`); the contracts
studio-documents answers, `spec_texts::SpecTexts` (read by studio-product),
`spec_needs::CapabilityVocabulary` and `documents::DOCUMENT_TYPE` (read by the
catalogue), and the one it reads, `product::ProductProposals` (answered by
studio-product), each that acts in a tenant on the core's proof of it (Amendment 3:
a status source and `SpecTexts` the project's, `CapabilityVocabulary` and `propose` the
organization's, a scoped object call its scope's, which the core's objects port admits
only in the organization the call acts in); and
`GitHostDriver::{graphql, set_commit_status}`, so the gear opens a
source's repository as the Project Git kit's ingest does (`ConnectionCatalog`,
`SourceHosts`). Its Overview block, rollup counts, Inbox source, organization tree,
route claims and source connections come through the ports. studio-documents names the
core only for `object_store` and the utilities its crate copies, project creation's
steps (since moved to the creation-step port) and test fixtures; its records are kept in their organization as the `acting` of
the core's proof (`reach::reach_organization_of`), no longer the core's `in_org_of`.

**Implemented for the studio-product move** (2026-12-21), in ports 0.3.0: studio-product
is a module of the Project product kit's crate (`kits/project-product/backend/`,
`project-product-kit`), which names the core only through the ports and no other kit's
crate. Every repository read and write goes through `repositories::Repositories` on the
core's proof, made at the boundaries: a route's by `reach` or `reach_organization_of`,
a run's from `TaskContext::reach`, a creation step's the one the creation port hands it.
The gear match finds a strategy's service through `ConnectionCatalog::list` (new,
provided) and opens it with `open`, as the caller or the run, where it used a service
subject; whether a caller administers the platform is `org::OrgAuthority`. Its kit no
longer `requires` `components`, `dependency-map` or `project-specs`: it reads them
through the contracts above, and an absent provider is no data. One core rule is new:
the platform root's own gear repositories, the corpus every organization's catalogue
starts from, are `Repositories::platform_gear_repositories` (required), which the core
reads as the platform with no proof. The list is the platform's own and of one kind, a
member reads the catalogue it makes on every engine route, and its tokens stay in the
server's clones; so the kit never acts in the root, and its warm-up no longer builds a
service context there. `repositories::is_source_id` and
`assembly::{SERVICE_PROVIDER, SERVICE_STRATEGY_OPTION}` moved from the core's connector.

**Implemented for studio-components-catalog** (2026-12-21), in ports 0.3.0. The
catalogue reads and writes repositories through the repository port, finds connections
through `ConnectionCatalog` and opens a roadmap's host through `SourceHosts`, each on
the core's proof: on a route, the tenant the work acts in reached as the caller (a
project's token is read from the project, the organization's and the platform's from the
organization); in one of its runs, the run's `RunReach` (`reach_for_run` for another
tenant, the run's own tenant for a run nobody asked for). Which connections an
organization's walk may read is the port's `Repositories::ensure_owned` on that proof,
with the pure rule `connectors::{Tree, within}` moved into the port. Its writes
(Declare, Extract, a gear repository's scaffold) take the core's proof of the tenant
they act in in place of a proof the gear made itself. The node types and relations it
writes to the model are its own `inventory` contribution (`HeldNodeTypes`,
`catalog_graph::HeldRelations`), so the core's model store names no catalogue type. A
kit's passport (`kit.gdl`), a gear's claims and the MCP tools by gear come through
`kit_registry`, answered by the core once (`KitRegistryCore`). Its organization scope
(`?organization_id=`) is its own copy over `reach::reach`; whether a caller is a platform
administrator is `org::OrgAuthority::may_administer_platform`.

**Publishing into the platform** is the one write that acts in the platform's root.
An organization's member does not reach the root, so `reach::reach` refuses it. The
core gives two narrow rules, both provided on `TenantReach` and refusing by default.
`reach_platform` is the root's proof for a platform administrator
(`OrgAuthority::may_administer_platform`) and nobody else: what the platform's own
catalogue acts in. `contribute_to_platform` is narrower than a proof of the root: a
`PlatformContribution`, which opens one of the platform's gear repositories
(`Repositories::open_platform_gear_repository`, by its connection) and nothing else in
the root. The core gives it to a platform administrator, or to a person its own list
names: the gear curators of ADR-0042 §4. That list is the core's, one
account-management metadata row on the root
(`cf.studio.platform.gear_contributors.v1`, by Studio person id), written by the core
as the service for a platform administrator only (`set_platform_contributors`); the PDP
refuses anybody else's write of the row, so no kit names a contributor. The catalogue
keeps its own list of curators, with their names, for its screens; a platform
administrator's change of it, or a platform administrator's read of a list kept before,
hands the ids to the core. The core never reads the catalogue's list. Which gear
repositories the platform holds is read with no proof
(`Repositories::platform_gear_repositories`, as studio-product reads its corpus). A
curator reads, declines and publishes; a publish into the platform's catalogue source,
while the platform has no gear repository, still takes the root's proof, a platform
administrator's.

**Moved: studio-components-catalog** (2026-12-21). The gear is the module of the
Components kit's crate (`kits/components/backend/src/components_catalog/`,
`components-kit`), beside the kit's manifest (`kits/components/kit.json`), and names the
core only through `studio-kit-ports` and no other kit's crate. The crate keeps its own
`gdl_literal` (with what only the catalogue reads of a passport), `idempotency`,
`plural` and `?organization_id=` (`components_catalog::org_scope`), and its tests'
voucher. The core reads the crate only in its tests: the types it declares
(`declared_types`, with the catalogue graph's own through `catalog_graph::needs_of`).
The Components kit `requires` neither the Specs nor the Project product kit.

## Consequences

- Good: a kit can be left out of a deployment, and adding one changes no core
  file.
- Good: the core's size stops following the number of kits.
- Bad: a port is one more indirection to read; the order of contributions has
  to be stated (an `order` key), not read off a list.
- Bad: every kit is still linked into the binary; step 5 decides which start,
  not which are built.

## Confirmation

- `studio-backend/src/assembly/core_kit_tests.rs` fails when a core-side
  module names a kit's gear unless the pair is in
  `studio-backend/src/assembly/core_kit_allowlist.txt`, and fails when a
  listed pair is gone, so the list only shrinks. It is empty when the
  migration is done. On 2026-11-27 it holds two pairs, both the kit
  registry's mna part, which is moving out of the registry.
- `studio-backend/src/composition_tests.rs` holds the switch: the core starts
  with no kit (no kit gear mounts a route or keeps a table, every port answers
  with the core's contributions), and one kit off takes its routes, tools,
  block and meter out while the other kits keep theirs.
- Step 1 leaves `tools/list` unchanged, name for name and in order.
