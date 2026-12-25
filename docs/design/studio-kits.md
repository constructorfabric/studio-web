---
type: design
status: accepted
owner: studio-team
---

# Technical Design — studio-kits

- [x] `p3` - **ID**: `cpt-studio-design-kits`

The gear-level design of `cpt-studio-component-kits`. The product-level view,
and how this gear sits among the others, is in
[Constructor Studio's design](constructor-studio.md). The code is
[`studio-backend/src/kit_registry/`](../../studio-backend/src/kit_registry/).

## Table of Contents

- [1. Architecture Overview](#1-architecture-overview)
- [2. Principles & Constraints](#2-principles--constraints)
- [3. Technical Architecture](#3-technical-architecture)
- [4. Additional context](#4-additional-context)
- [5. Traceability](#5-traceability)

## 1. Architecture Overview

### 1.1 Architectural Vision

The catalogue of kits, and which kits a project wants installed. A kit is a
bundle of working material — templates, prompts, checklists — that a project
pulls into its checkout.

The kit's bytes stay in their canonical Git repository. A kit is already
versioned where it lives, and a second copy would be a second thing to keep
current. So this gear owns only what Git cannot answer: the catalogue metadata,
and the per-project record of which kits are desired and where they landed.
`cfs` remains the only component that materializes kit files into a checkout;
this gear says what should be there, not how it gets there.

### 1.2 Architecture Drivers

#### Functional Drivers

| Requirement | Design Response |
|-------------|------------------|
| `cpt-studio-fr-kits` | A built-in catalogue, a desired-installation document per project in account-management tenant metadata, and materialize/reconcile calls that ask the project's running session to run `cfs kit install`. |

#### NFR Allocation

| NFR ID | NFR Summary | Allocated To | Design Response | Verification Approach |
|--------|-------------|--------------|-----------------|----------------------|
| `cpt-studio-nfr-credential-isolation` | No secret in a browser | `cpt-studio-component-kits` | The install goes over the S2S-token-gated bridge; the browser never receives the bridge token and never runs kit code | `kit_registry::service` tests; `kits/ide/theia/studio` kit-installer tests |
| `cpt-studio-nfr-list-pagination` | One paging contract | `cpt-studio-component-kits` | Catalogue, installations and repositories take `offset`/`limit` (1..=200, default 50) and return `total` | `api_contract` drift test |

#### Key ADRs

| ADR ID | Decision Summary |
|--------|------------------|
| `cpt-studio-adr-theia-backend-bridge` | The backend reaches a session's node over the S2S bridge; materialize uses it. |
| `cpt-studio-adr-a-desktop-session-keeps-the-secrets-on-the-server` | The backend cannot call a desktop, so a desktop reports its own installs. |
| `cpt-studio-adr-the-desktop-gets-its-tools-as-extensions` | The desktop's Extensions view lists kits and reports installs to `…/materializations` (§4). |

### 1.3 Architecture Layers

| Layer | Responsibility | Technology |
|-------|---------------|------------|
| REST | Catalogue, installations, repositories, materialize, reconcile, report | `OperationBuilder` routes in `rest.rs` |
| Service | Validate, record desired state, call the session, record outcomes | `service.rs` (`KitRegistryService`) |
| Storage | One installation document per project | account-management tenant metadata |
| Runner | Run `cfs kit install` in the checkout | the session's kit installer, through `TheiaControlClientV1` |

## 2. Principles & Constraints

### 2.1 Design Principles

#### Desired state here, bytes in Git

- [x] `p2` - **ID**: `cpt-studio-principle-kits-desired-state-only`

The gear records intent (`scope`: where a kit belongs) and observation
(`materializations`: where it is, at which version). Removing an installation
deletes the desired-state entry and leaves files already in a checkout alone.

#### The runner decides what it runs

- [x] `p2` - **ID**: `cpt-studio-principle-kits-runner-validates`

Slug, version and install mode are normalized here — a slug is lowercase
letters, digits and hyphens up to 80 characters; a version is a safe Git ref up
to 120 characters with no `..`, `@{`, control characters or trailing `/` or
`.lock`; a mode is `copy` or `register`, and a GitHub kit must use `copy`. The
session's runner validates the kit and the ref again on its own allow-list and
runs `cfs` without a shell. A request cannot name an arbitrary repository URL.

#### Wider scope is asked for, never inferred

- [x] `p2` - **ID**: `cpt-studio-principle-kits-scope-opt-in`

`project` (the project repository alone) is the default; `all-repositories`
writes files into every checkout the IDE has mounted, so it has to be named.
An unknown scope read from a document narrows to the project repository rather
than widening, so a document written by a newer backend cannot make an older
one install into repositories it does not understand the intent for.

### 2.2 Constraints

#### Materializing needs a running session

- [x] `p2` - **ID**: `cpt-studio-constraint-kits-live-session`

The repository set is discovered by the IDE from the workspace on disk, so it
is only knowable while a session runs; it is not stored. `…/repositories`,
`…/materialize` and `…/reconcile` call the session and answer 503 when the
bridge is absent or no session runs, rather than an empty list that would read
as "this project has no repositories". A backend built without the
`theia-bridge` feature cannot materialize at all.

#### The catalogue is the deployment's

- [x] `p2` - **ID**: `cpt-studio-constraint-kits-static-catalogue`

The official shelf is data, not code (wave 3c of
[core-names-no-kit](core-names-no-kit.md)). Studio ships it as
`studio-backend/shelves/official.json`, compiled in as an edition's file is:
a JSON array of kits in the form `STUDIO_KIT_CATALOGUE` takes, in the
library's order. It holds two kits today: `sdlc`
(`constructorfabric/studio-kit-sdlc`) and `compete`
(`constructorfabric/studio-kits-pm`, a multi-kit repository whose root manifest
lists one `[[kits]]` entry per kit, so the slug names the kit and not the
repository). Each pins a default commit and the manifest path
`.cf-studio-kit.toml`. The copies of their manifests, which describe them in
the library, are beside it, `shelves/official/<slug>.cf-studio-kit.toml`,
listed by `build.rs`; a copy is used only while the kit is offered from the
repository and at the commit the file pins. The core's code names none of
these kits: moving a pin or adding a kit is a change to the file (and to the
IDE's installer), and the backend ratchet reads the file's slugs as kit
names (§3.31), so code that names one fails it.

That file is the default, in layers:

| Layer | Where | Read |
|---|---|---|
| Studio's official shelf | `studio-backend/shelves/official.json` | once; a file that does not read stops the gear at start |
| The deployment's catalogue | `STUDIO_KIT_CATALOGUE`, Helm `backend.kitCatalogue` (empty by default) | once at start, in place of the file; a value that does not read stops the gear |

A deployment names its own kits in `STUDIO_KIT_CATALOGUE`, a JSON array of
the same fields (see the gear's README); the shipped file is a value it can
copy. The IDE's installer keeps its own allow-list, slug to repository, which
is the shipped file's list, so the catalogue may drop, reorder, re-describe or
re-pin those kits but not add one or move one to another repository: such an
entry is refused at start too.

## 3. Technical Architecture

### 3.1 Domain Model

- [x] `p2` - **ID**: `cpt-studio-entity-kit-installation`

A **kit** (`KitDescriptor`) is a slug, name, description, publisher,
visibility, source, repository URL, default version and manifest path. An
**installation** (`KitInstallation`) is one kit a project wants: the requested
version, source, repository URL, install mode, `status` (`pending`,
`installing`, `installed` or `failed`), who requested it and when, `scope`,
`installed_at`, `failure_reason` (cut to 2,000 characters) and its
**materializations**. A materialization is one repository the kit was written
into: repository id and label, the version actually written (which can lag the
requested one after a bump), `installed` or `failed`, when, and why it failed.

Materializations are a list because a kit is installed into a project and
materialized in repositories: the project can gain a repository after the kit
was requested, and each target carries its own version and outcome. They are
keyed by repository id — re-running an install replaces that row rather than
growing a history nobody reads.

### 3.2 Component Model

#### Kit registry service

- [x] `p2` - **ID**: `cpt-studio-component-kits-service`

##### Why this component exists

Git answers what a kit contains; something has to remember which kits a
project wants and where each one landed.

##### Responsibility scope

`service.rs`: lists the catalogue; reads and writes the project's installation
document; on request, keeps the existing `materializations` and `installed_at`
so a "Reinstall / update" does not forget where the kit already is; on
materialize, marks the row `installing`, calls the session, and records the
outcome with `record_outcome`; reconciles by materializing each repository the
scope covers that does not already carry the requested version as `installed`,
one at a time, a failure recorded on that repository's row without stopping the
rest; records a desktop's own install through the same `record_outcome`.

##### Responsibility boundaries

Writes no kit files and runs no `cfs`. A materialize failure with no named
target is recorded on the installation only, never on a guessed repository. A
document written before `materializations` existed has its single
`repository_id` promoted to one materialization on read (`upgrade_installation`)
and never written back in the old shape.

##### Related components (by ID)

- `cpt-studio-component-account-management` — owns data in (tenant metadata)
- `cpt-studio-component-theia-bridge` — calls, to list repositories and install
- `cpt-studio-component-theia-studio` — its kit installer runs `cfs`

### 3.3 API Contracts

- [x] `p2` - **ID**: `cpt-studio-interface-kits-rest`

- **Contracts**: `cpt-studio-interface-rest-api`
- **Technology**: REST/OpenAPI through `api_gateway`
- **Location**: [`studio-backend/docs/api-contract.json`](../../studio-backend/docs/api-contract.json)

**Endpoints Overview**:

| Method | Path | Description | Stability |
|--------|------|-------------|-----------|
| `GET` | `/studio-kits/v1/catalog` | Every kit of the library, each with its `shelf` (`builtin`, `official`, `organization`) and `levels`; `?shelf=` filters; `?organization_id=` adds that organization's own kits | unstable |
| `GET` | `/studio-kits/v1/catalog/{kit_slug}` | One kit and what is inside it (`contents` by the sections of a kit manifest, `manifest` = where that came from, `origin` for an organization's own kit, `gdl_rendered_from`, `source_manifest`); 404 for an unknown slug | unstable |
| `GET` | `/studio-kits/v1/catalog/{kit_slug}/kit.gdl` | The kit's manifest as `kit.gdl` text: authored, or rendered by the server (§3.14) | unstable |
| `GET` | `/studio-kits/v1/catalog/{kit_slug}/manifest` | The kit's source manifest as written (`kit.json`, `.cf-studio-kit.toml` or `kit.gdl`); 404 when none describes it (§3.14) | unstable |
| `GET` | `/studio-kits/v1/catalog/{kit_slug}/archive` | A `.tar.gz` of the kit's contents: manifests, model, claims, working material, bundles (§3.14) | unstable |
| `GET` | `/studio-kits/v1/organization-shelf` | The organization's own kits (`?organization_id=`), each described with its `origin`; any member | unstable |
| `POST` | `/studio-kits/v1/organization-shelf/preview` | Read a kit from a repository (`{connection_id, repository, path?, ref?, slug?}`) without keeping it; kit administrators | unstable |
| `POST` | `/studio-kits/v1/organization-shelf` | Read, pin and keep a kit on the shelf; a library slug is 400 `KIT_SLUG_TAKEN` | unstable |
| `POST` | `/studio-kits/v1/organization-shelf/{kit_slug}/refresh` | Read the kit's source again at its ref and re-pin it | unstable |
| `DELETE` | `/studio-kits/v1/organization-shelf/{kit_slug}` | Take it off the shelf; an installed kit is 400 `KIT_INSTALLED` | unstable |
| `GET` | `/studio-kits/v1/project-phase` | Project lifecycle: the project's phase and the moves open (§3.10) | unstable |
| `PUT` | `/studio-kits/v1/project-phase` | Move it along the declared lifecycle | unstable |
| `GET` | `/studio-kits/v1/project-phases` | The organization's projects with their phases | unstable |
| `GET` | `/studio-kits/v1/inbox-sources` | The Inbox sources of the kits installed for the organization (§3.11) | unstable |
| `GET` | `/studio-kits/v1/edition` | The deployment's edition and its kit set from the edition's file: each kit's `level` (`required`, `default`, `optional`), a required kit's `reason`, and whether the deployment `runs` it (§3.25) | unstable |
| `GET` | `/studio-kits/v1/kit-gears` | Platform administrators: whether this backend hosts kit gears (`host`: `on` with the `kit-gears` host profile, else `off`), the namespaces they may register from, whether `gateway_proxy` is on, and the kit gears' instances in the directory with their `reported_state` (§3.23 step 2) | unstable |
| `GET` | `/studio-kits/v1/installed-kits` | The kits that apply to an organization (`?organization_id=`) or a project (`?project_id=`): `base`, `organization`, `project`, `effective` | unstable |
| `PUT` | `/studio-kits/v1/base-kits/{kit_slug}` | Install a kit for every organization (`{version?}`); platform administrators | unstable |
| `DELETE` | `/studio-kits/v1/base-kits/{kit_slug}` | Stop a kit being a base kit; a built-in kit stays removed | unstable |
| `PUT` | `/studio-kits/v1/organization-kits/{kit_slug}` | Install a kit for one organization (`?organization_id=`, `{version?}`); its administrators | unstable |
| `DELETE` | `/studio-kits/v1/organization-kits/{kit_slug}` | Uninstall the organization's own kit; a base kit is 400 `BASE_KIT` | unstable |
| `PUT` | `/studio-kits/v1/project-kits/{kit_slug}` | Install a kit for one project (`?project_id=`, `{version?}`); the organization's kit administrators; only a kit whose `levels` include `project` (`NOT_A_PROJECT_KIT`) | unstable |
| `DELETE` | `/studio-kits/v1/project-kits/{kit_slug}` | Uninstall the project's own kit; an organization or base kit is 400 `ORGANIZATION_KIT` / `BASE_KIT` | unstable |
| `GET` | `/studio-kits/v1/projects/{project_id}/installations` | What the project wants installed | unstable |
| `POST` | `/studio-kits/v1/projects/{project_id}/installations` | Request a kit (`kit_slug`, `version`, `install_mode`, `scope`); recorded as `pending` | unstable |
| `DELETE` | `/studio-kits/v1/projects/{project_id}/installations/{kit_slug}` | Stop wanting one; files in a checkout stay | unstable |
| `GET` | `/studio-kits/v1/projects/{project_id}/repositories` | The repositories the running IDE has mounted, project repository first | unstable |
| `POST` | `/studio-kits/v1/projects/{project_id}/installations/{kit_slug}/materialize` | Install it through the project's running session, into a named repository or the IDE's default | unstable |
| `POST` | `/studio-kits/v1/projects/{project_id}/installations/{kit_slug}/reconcile` | Materialize wherever the scope says it belongs; idempotent | unstable |
| `POST` | `/studio-kits/v1/projects/{project_id}/installations/{kit_slug}/materializations` | Record an install a desktop ran itself; 404 when the kit was never requested | unstable |
| `GET` | `/studio-kits/v1/mfe-manifests` | The micro-frontend packages of the kits effective in a scope (`?organization_id=` or `?project_id=`, as `installed-kits`): each package's `mfe-manifest.json` and its `base_path` (§3.12) | unstable |
| `GET` | `/studio-kits/v1/kits/{kit_slug}/{version}/mfe/{grant}/{package}/{*file}` | One file of a kit's bundle; anonymous, guarded by the `grant` (§3.12) | unstable |

A project route first resolves the project tenant under the caller's
`SecurityContext` (`get_tenant`), which delegates hierarchy authorization to
account-management, the way `cpt-studio-component-documents` authorizes its
project routes. A reported repository id or label is 1..=200 printable
characters.

### 3.4 Internal Dependencies

| Dependency Gear | Interface Used | Purpose |
|-------------------|----------------|----------|
| `account_management` | `account-management-sdk` | Resolve the project tenant; read and upsert its kit-installation metadata |
| `cpt-studio-component-theia-bridge` | `TheiaControlClientV1` from the ClientHub (`theia-bridge` feature) | `get_repositories` and `install_kit` on the project's session |

### 3.5 External Dependencies

None at runtime. The kits' Git repositories are read by `cfs` inside the
session, not by this gear.

### 3.6 Interactions & Sequences

#### Materialize a kit

**ID**: `cpt-studio-seq-kits-materialize`

**Actors**: `cpt-studio-actor-member`, `cpt-studio-actor-session`

```mermaid
sequenceDiagram
    participant P as Portal
    participant K as studio-kits
    participant AM as account-management
    participant T as studio-theia
    participant S as Session
    P->>K: POST …/installations (kit_slug, version, scope)
    K->>AM: upsert kit_installations (pending)
    P->>K: POST …/installations/{kit_slug}/materialize
    K->>AM: upsert (installing)
    K->>T: install_kit(kit_slug, version, repository_id?)
    T->>S: S2S control call
    S->>S: cfs kit install, cfs generate-agents
    S-->>K: repository id and label, or the failure
    K->>AM: upsert (installed / failed, materialization row)
    K-->>P: the installation
```

**Description**: The request is stored first, so the row says `installing`
while the session works. A desktop runs the same install itself and posts the
outcome to `…/materializations`, which updates the same row the same way.

### 3.7 Database schemas & tables

This gear has no database. The installations of one project are one JSON
document `{ "installations": [...] }` in account-management tenant metadata
under `gts.cf.core.am.tenant_metadata.v1~cf.studio.project.kit_installations.v1~`,
sorted by kit slug. The metadata type is declared in the backend's
`config/*.yaml` with `inheritance_policy: override_only`, so a project never
inherits another tenant's list.

Installed kits (ADR-0069 §4) are one document `{ "kits": [...],
"removed_builtin": [...] }` under
`gts.cf.core.am.tenant_metadata.v1~cf.studio.kits.installed.v1~`
(`override_only`): on the platform root for the base kits, on an organization
for its own. Each record is `kit_slug`, `version`, `shelf`, `installed_by`,
`installed_at`. `removed_builtin` (root only) lists the built-in kits a
platform administrator removed; every other built-in kit is a base kit by
default. Only the gear writes the document, as its service identity, after
checking the caller (`studio_authz_plugin::GEAR_HELD_METADATA`).

### 3.8 Deployment Topology

In-process in the one `studio-backend` binary: gear `studio-kits`,
capabilities `[rest]`, deps `account_management`. Materializing needs the
`theia-bridge` feature, which the release image is built with
(`--features graph,theia-bridge`).

### 3.9 An organization's own kits

- [x] `p2` - **ID**: `cpt-studio-design-kits-organization-shelf`

ADR-0068 §4 and phase 7: an organization publishes kits for itself from a
repository it connects. The source is a repository reached through one of the
organization's **own, shared** connections (studio-connector: held by the
organization itself, not personal; the same connections the components
catalogue reads gear repositories through), a directory in it and a ref.

1. Studio pins the source: the newest commit that touched the directory on
   the ref (`GET …/commits?path=`), else the branch's head. The directory
   reads the same at that commit as at the ref.
2. It reads the manifest at that commit: `kit.json` first, else
   `.cf-studio-kit.toml` (`manifest.rs`).
3. It checks it: the slug (and that no built-in or official kit has it,
   `KIT_SLUG_TAKEN`), the name, the levels (`organization`, `workspace`,
   `project`: `platform` is the base kits'), the screens' kinds and levels,
   the functions' runtimes, distinct inbox source ids and each source's kind
   (a `query` names its type; an `endpoint` names a route of Studio's own
   that `permissions.reads` lists). Unknown keys are
   refused, so a typo is a diagnostic before anything is added. An
   organization's kit runs no code of its own (ADR-0077 Amendment 1): one
   with `run_gears`, a `wasm` function or `services` is refused
   (`KIT_RUN_GEARS_NOT_ALLOWED`; an `agent` function is not code it runs).
4. It keeps the manifest as it was at the commit on the organization's
   installed-kits document (`shelf`), so describing the kit reads nothing.

**`kit.json`** is Studio's interim manifest until `kit.gdl` (ADR-0068 §3)
exists. It declares the kit (`slug`, `name`, `description`, `publisher`,
`version`, `levels`, and `category`, the kit library's section it is shown
under: `planning`, `product`, `delivery`, `research`, `reporting`,
`solutions`, `platform` or `studio`; absent, `other`) and the sections a kit brings, under the names
`kit.gdl` will take: `screens` (`{kind: tab|section, level, label, route?,
slot?}`), `model` (the overlay, §3.10), `rules` and `services` and
`mcp_tools` (`{name, description?}`), `functions` (`{name, runtime:
wasm|agent, description?}`), `inbox` (`{id, label, kind?: query|endpoint,
query?, path?, title?, workspace_field?, moves_on?}`, §3.11; `moves_on`
names the studio-events subject types whose events may change what the
source holds, and the portal reads the Inbox count again on one),
`permissions` (`{reads,
writes, listens}`), `material` (`{path, description?}`), `kinds`, `docs`,
`requires` (ADR-0071 §5: the slugs of the kits it cannot work without), and
`gears` (ADR-0071 §2): per gear, `{gear, types?, mcp_tools?, routes?,
sync_only_with_kit?}`, the gear's types, MCP tools and **write** routes the
kit claims. A claimed route is `METHOD /<gear>/v1/…`, never a `GET`, and is
also in `permissions.writes`; nothing is claimed twice in one manifest, and a
shelf kit may not claim what a built-in kit claims, a core gear type or a
shell tool (`KIT_MODEL_CONFLICT`). `kit.gdl` takes the same shape
(`gears = [kit_gear_claim(gear = …, types = […], …)]`). A built-in kit may
name, in `every_organization` (`{inbox?, mcp_tools?}`, ADR-0086 Amendment 4),
what of it reaches every organization while the deployment runs it, whether
the organization installed it or not: ids of its own `endpoint` Inbox
sources, listed for every organization, and tools its `gears` claim, which
answer there instead of `KIT_NOT_INSTALLED`. It is for the answer to what
another organization sent (a vendor's invitation); a shelf kit may not carry
it, and each name is its own and given once. Its micro-frontend marks the
slot contributions that go with it `presentation.everyOrganization`: the
shell shows them wherever the deployment runs the kit, and drops the mark
from a kit's package loaded at run time. A platform shelf
kit or a built-in kit may also run gears beside Studio, `run_gears`
(ADR-0077 §3, §3.23): per gear, `{gear, package: {name, version}, image,
routes?, mcp_tools?: [{name, route}], resources: {memory_mb, cpu_m},
database?}`. `gear` is `kit-<slug>` for the kit's only gear and
`kit-<slug>-<name>` for any (at most 53 characters, the gear's release
name); `package.version` is semver; `image` is the digest the kit's CI
pushed, `sha256:` and 64 lowercase hex digits; each route is `METHOD
/<gear>/v1/…` (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`; literal segments or
`{name}`), once; each tool calls one of its gear's routes and is named once
in the kit, not among the tools its `gears` claim; `memory_mb` is 64..=4096
and `cpu_m` 10..=4000; at most 8 gears, 64 routes and 64 tools each. A
gear's tool may not take a name a built-in kit claims or the shell has
(`KIT_MODEL_CONFLICT`), and a platform shelf kit may not name a gear another
platform shelf or built-in kit runs (`KIT_GEAR_TAKEN`). The rendered
`kit.gdl` writes `run_gears = [kit_gear(…)]`; the passport (`kit_gdl.rs`)
carries no sections. A
kit described only by `.cf-studio-kit.toml` brings working material: its
resources' install paths and its artifact kinds; a manifest that lists
several kits needs `slug` to say which.

A kit is a **project type** when its `model` derives one type of its own from
the core Project type (`{name, extends: "project", label?, description?,
fields?}`, catalogued as
`gts.cf.studio.domain.project.v1~cf.studio.kit_<slug>.project.v1~`; ADR-0073).
`project_type: true` is only a cache of that and is refused without the
subtype; a project type names the `project` level. Only a project type may
carry **`project_creation`**: `mode` (`greenfield` | `modernize`, what
`project.config` starts with), `steps` (the optional creation steps it takes,
of `repository`, `sources`, `scaffold` — which needs `repository` — and
`prd`; absent section: all) and `next_steps` (at most 8, in order: `{id,
label, labels?, description?, descriptions?, route, done_when?}`, `labels`
and `descriptions` the same words in other languages by language code
(`{"ru": …, "ar": …}`), as a screen's `mfe.json` carries its own
(`presentation.labels`), `id` lowercase with `-`, `route` a
shell screen's route, `done_when` a step of the project path that
`project-status` answers — the shell's own `repos`, or a step a kit linked
into the build declares in its `ProjectKitParts` (today `types`, `model`,
`findings`, `kind`, `product`, `build`) — or `field:<name>`, a field of the
kit's own project type, done once the project's object in the model has it
set). The built-in project types' overlays are carried by every
organization's model, so installing one in a single project is not
`MODEL_KIT_NOT_FOR_PROJECT`.

A kit may derive **several** types from Project (ADR-0073 Amendment 3): each
is a project type, catalogued as
`gts.cf.studio.domain.project.v1~cf.studio.kit_<slug>.<name>.v1~`.
**`project_types`** holds, per type by its `type` (its name in the model), its
own `project_creation` (else the kit's); every type is offered to every
organization. A project-level screen of one type names it in
`presentation.projectTypes`.

Whether an organization is a **vendor** is the organization's, not a type's
(ADR-0073 Amendment 4): a platform administrator sets it
(`PUT /studio-organizations/v1/vendor?organization_id=`, MCP
`organization_vendor_set`, Admin › Organizations), and anyone who reaches the
organization reads it (`GET`, MCP `organization_vendor`). A screen that only a
vendor's projects have says `presentation.vendorOnly`: Vendor code's Shared
with, from which any project of a vendor shares its code with companies; the
snapshot route refuses a project of an organization that is no vendor
(`NOT_A_VENDOR`). Vendor code declares two project types, offered to every
organization: "Work on vendor code" and "Existing product" (a project on the
organization's existing repositories: a plain create, then connect the
repositories, check the specs, build the domain model, open the IDE).

Shared with shares the **whole project** with a company organization (ADR-0086
Amendment 1): `GET /studio-vendor-code/v1/share-plan` (MCP `project_share_plan`)
proposes a company repository for every repository of the project's Sources
(`<space owner>/<last segment>`, flattened where two collide, editable per row),
and `POST /studio-vendor-code/v1/project-shares` (MCP `project_share_project`)
starts the share, or reuses the live one with that company, and publishes the
next version: a snapshot run per repository into the company's Git space, a
target that holds no snapshot of the same vendor repository refused
`TARGET_TAKEN`. Once the company's owner accepted and a version is published,
the kit creates the company's "Work on vendor code" project with the same
repositories in the same order through the core's
`studio_kit_ports::project::ProjectCreation` port, under an id derived from
the share, and extends it with each later version's new repositories.

The company's owners answer where they land with or without a workspace
(ADR-0086 Amendments 2 and 4): vendor-code-mfe contributes "Invitations from
vendors" to the `organization.inbox.content` slot (the Inbox, above its
list, where the header's Inbox button leads), to
`organization.workspaces.content` (Organization › Workspaces, above the
list, where Projects leads while the organization has no workspace) and to
`workspace.projects.content` (a workspace's Projects, above the project
list), each from an entry of its own; the shell names no kit. Outside a
workspace the block is told none and accepting assumes none. It reads
`GET /studio-vendor-code/v1/share-invitations?organization_id=` (MCP
`project_share_invitations`) and shows each invitation waiting for an answer
with the vendor, the project, the kinds of parts offered and the day it was
sent; Accept and Decline (asked first) are `POST …/shares/{id}/accept` and
`…/decline` (MCP `project_share_accept`, `project_share_decline`). After an
answer the entry keeps the share's state, the gear's refusal in the person's
language (`NOT_AN_OWNER`, `SHARE_ANSWERED`, `SHARE_REVOKED`; any other in the
gear's words), and on accept the company's project, which opens from there,
and the workspace it went to, each with a way to open it, while the
workspace's project list (and, when the accept made a workspace, the
organization's workspaces) is read again. Anybody but an owner is refused the
read and sees nothing. The Inbox keeps its item (kind `endpoint`,
`GET /studio-vendor-code/v1/share-inbox?organization_id=`, the organization
the Inbox is read for), whose title says where to answer: "… accept or
decline it in Invitations from vendors, at the top of the Inbox". An Inbox
item's `destination.route` may name only the kit's own screens, so the item
opens nothing; the block is above the list it is in. A company need not have
installed the kit (it is `optional` in Glasshouse): the kit's
`every_organization` names the `share-invitations` source and the four
company tools (`project_share_invitations`, `project_share_workspace`,
`project_share_accept`, `project_share_decline`), and the block's three
contributions are marked `everyOrganization`, so the item, the header's
count, the block and the tools reach every organization while the
deployment runs the kit. The company's project then has the kit as its
project type (the creation installs it for the project, and brings its
model into the organization's), so nothing is installed for the
organization on accept.

The company's project goes to the vendor's workspace in the company (ADR-0086
Amendment 3), not the first workspace: the one the gear marked as the
vendor's (a gear-held document on the workspace,
`cf.studio.vendor_code.workspace_origin.v1`, `shared_from_organization_id`),
else the unmarked one named `<vendor> — projects` without case, made and
marked on accept when the company has none. `GET …/shares/{id}/workspace`
(MCP `project_share_workspace`) says which; the accept takes an optional
`workspace_id` (another workspace of the company) or `workspace_name`, and
answers the share after its project was asked for, the `workspace` used
(`created`) and `project_error`. The block says "Goes to the workspace …"
when the company has one, and otherwise asks first: a new workspace named in
the person's language, or one the company has. The gear lists and makes the
workspaces through the platform's account-management client as the caller;
the project goes there through `ProjectCreation::ensure_project_in`.

Which models a share's code may reach (ADR-0086 Amendment 5, #1307): the
vendor sets a list on the share (`PUT …/shares/{id}/models`, MCP
`project_share_models`), the company's owner may narrow it
(`PUT …/shares/{id}/company-models`, MCP `project_share_company_models`, a
company tool every organization reaches), both kept on the share in the
vendor's ledger and both gated in the audit (`project_share.models_set`,
`.models_narrowed`). An entry is a model (`claude-sonnet-4-5`), a prefix
(`claude-*`) or a provider's models (`anthropic/claude-*`); a model must be on
both lists. A share whose vendor set none takes the installation's
`STUDIO_VENDOR_CODE_MODELS`; with that unset, none. The gear registers the
model request guard (`studio_kit_ports::model_guard`, #1223): a request from a
workspace the gear marked as a vendor's goes only to a model every share whose
company project went there allows (`MODEL_NOT_APPROVED` otherwise, from the
assistant kit's proxy); other workspaces and requests outside a workspace go
as before. The guard keeps a workspace's rules 30 s.

An organization's own kit can be a project type too (ADR-0073 Amendment 2).
An organization's project types are the built-in ones plus the kits it
installed from its shelf whose overlay derives a subtype of Project
(`kit_registry/project_types.rs`, `GET project-creation-types?organization_id=`):
installing one is the administrator's trust decision; a kit that is only on
the shelf is no type. Such a kit runs no code at creation: its
`project_creation.steps` are Studio's fixed vocabulary (checked when the
manifest is read, and again at install), and every `next_steps[].route` must
be a screen Studio has -- one of the shell's own sections (`SHELL_ROUTES`, a
test holds them to the portal's `mfe.json` routes), a built-in kit's screen,
or one of the kit's own `screens[].route`. An organization install that fails
either is refused (400 `invalid_argument`, naming the step or the route and
the routes it may use). A project created with it gets the kit at the version
the organization installed (`InstalledRecord.version`, the manifest kept in
`shelf_versions` once the shelf is refreshed), not the shelf's latest commit;
a built-in type the organization installed itself comes at that version too.

The shelf is visible to that organization only: `GET /catalog` lists it
only with `organization_id`, and `GET /catalog/{kit_slug}` finds it in the
caller's (or the named) organization. Adding, refreshing and removing need
`kit.manage`. A shelf kit installs and uninstalls like any other kit, at its
pinned commit only (another version is 400: refresh moves the pin). A
refresh re-pins the shelf; an installation keeps the commit it installed
until it is installed again. The organization's metadata retains the previous
manifest while an organization installation uses it, so a shelf refresh does
not change its model overlay or remove its Inbox sources. A kit the organization has installed stays on
the shelf (`KIT_INSTALLED`). The IDE's installer does not materialize shelf
kits (it allow-lists Constructor's kits); their working material is not
written into checkouts yet.

### 3.10 A kit's model overlay

- [x] `p2` - **ID**: `cpt-studio-design-kits-model-overlay`

ADR-0067 §6, ADR-0068 phase 2: installing a kit for an organization imports
its model overlay into the organization's Studio domain model. The overlay is
`model` in the kit's `kit.json` (a built-in kit's is compiled in:
`kits/<slug>/kit.json`):

```json
{
  "types": [{"name": "phase", "label": "Project phase", "description": "…",
             "extends": null, "bucket": null,
             "fields": [{"name": "order", "type": "integer"}]}],
  "fields": [{"on": "project", "name": "phase", "type": "idea | discovery | build | run"}],
  "relations": [{"on": "project", "name": "phase_of", "target": "phase", "verb": "references", "label": "in"}],
  "tabs": [{"level": "project", "name": "phases", "label": "Phases", "target": "phase"}],
  "lifecycles": [{"on": "project", "field": "phase", "states": ["idea", "discovery", "build", "run"],
                  "initial": "idea",
                  "transitions": [{"name": "discover", "from": ["idea"], "to": "discovery"}]}]
}
```

- A kit's **type** is the entity `<slug>-<name>`, catalogued as
  `gts.cf.studio.kit.<slug>.<name>.v1~` (`meta.gts`, and `types[].gts` in the
  kit's contents). The domain model derives graph types from entity ids, so
  its objects are stored under `gts.cf.studio.domain.<slug>_<name>.v1~`;
  registering the kit namespace itself as the graph type is not done.
- **A kit may declare a type Studio already has**, with `id`:
  `{"name": "milestone", "id": "milestone", "fields": [...]}`. The type
  keeps its entity id and its GTS id (`gts.cf.studio.domain.milestone.v1~`),
  so stored objects keep matching. Where the organization's model already has
  it from Studio's core, the kit adopts it instead of refusing: its other
  fields stay, a field the kit declares with the same type is taken over as
  the kit's (another type is still `KIT_MODEL_CONFLICT`), the earlier origin
  is kept in `meta.adopted_from`, and a gear's hold (`held_by` on the type and
  its fields) is kept: a gear keeps holding a type whose declaration a kit
  brings. Uninstalling removes the kit's fields; the type itself stays,
  dormant, marked `meta.left_by = {kit, version, at}` (ADR-0070 §4), while it has objects or a gear holds it. Another
  kit's type is never adopted. This is how the domain-model split (issue
  #1025) moves a core type into the kit that brings its screens (Milestone,
  Risk, Work Item, Lifecycle Stage into `project-lifecycle`; Document and
  Template into `project-specs`; …): the type leaves `ontology.studio.json`,
  and the kit's `kit.json` declares it with `id`. Nothing in this branch
  moves a type; the format and the adoption rule are what that change needs.
  One thing it must also change: `ensure_studio_types` adds Studio's own
  types back to a stored model, so a moved type has to leave that list in the
  same change.
- `on`, `target` and `level` name a type of the model by id, or one of the
  kit's own by name. A `tab` is a `shows` relation (ADR-0066).
- Everything is marked `origin = "kit"`, `kit = <slug>`, `kit_version`: on
  the type's `meta`, on each property, on each `meta.lifecycles[]` entry.
- The rules of ADR-0067 §6: the format has no way to remove or retype; a
  field, relation or tab a type already has from anybody else (Studio, a
  gear, an administrator, another kit) refuses the install with 400
  `failed_precondition` `KIT_MODEL_CONFLICT`, and nothing is recorded; there
  is no `held_by` to say (unknown keys are refused), so a kit never holds a
  type.
- **Install** applies the overlay before the installation is recorded.
  **Uninstall** removes what carries the kit's origin; a kit type that still
  has objects is kept with its fields, dormant, marked `meta.left_by = {kit, version, at}` (ADR-0070 §4), until an
  administrator removes it, and a later install takes it back. **Upgrade**
  (installing another version) applies the difference: what the new version
  no longer has goes, what changed is replaced, what is new is added. Each is
  one numbered, revertible model version (`op = "kit"`) whose patch names only
  the types it touched.
- It goes through the domain model's port
  (`DomainObjects::sync_kit_model`, `kit_models`), as this gear's service
  identity in the organization, after the installer checked the caller.
- Lifecycles are **declared** in the model (`meta.lifecycles`), not yet
  enforced by `/mutate` (ADR-0067 phase 3 is not built). Project lifecycle's
  function enforces its own (below).

Current implementation (2026-11-10; the layered replacement is required by ADR-0070):

1. **Copied, not layered.** A kit's overlay is written into each
   organization's stored model, marked with its origin. A layered effective
   model — core seed, then base kits' overlays, then the organization's kits',
   then its own edits — would keep overlays out of the stored documents, but
   the domain model stores one whole document per organization and every
   write path depends on that: field edits address properties by index, a
   version's patch and its inverse are JSON Patch over that document, revert
   replays inverses on it, and the read model and graph registration read the
   document. Layering means keeping an organization's edits as a patch set
   over a computed base, and re-deriving all of those; that is a change of
   the domain model's storage, not of the installer. The least copying that
   works: a **base kit** reaches an organization's model when that
   organization's installed kits are next read (`GET /installed-kits`, which
   the shell reads on entering an organization, and the phase routes), not by
   a sweep over every organization, so an organization nobody opens is not
   written. Organizations created later get the base kits' overlays on their
   first read the same way. An organization's own install or uninstall is
   applied at once. A read reconciles only when the kits that apply (slug and
   version) differ from the ones the organization's model was last brought in
   step with in this process, or that was more than 30 minutes ago (5 when
   something could not be applied); otherwise it neither reads the model nor
   writes it (`KitInstaller::models_in_step`). Reconciling on every read made
   `GET /installed-kits` 1 s at the median on Dev (#1077).
2. **A kit that brings a model is not installed for one project.** The model
   is the organization's (ADR-0067 §6, ADR-0068 §5). `PUT /project-kits/…`
   refuses it with 400 `failed_precondition` `MODEL_KIT_NOT_FOR_PROJECT`;
   install it for the organization. (Applying it at the organization level
   from a project's install would change every project's model silently.)
3. **Core changes after the first store.** Studio's own types now compose as
   a pinned core layer under the organization's overrides
   (`studio-domain-model.md`, "The running core as a layer"): a changed core
   field reaches every organization that did not change it. Kit types still
   compose as copies with pinned property layers.

**Against ADR-0070** (Studio keeps a core model, each kit brings its types;
decided after this was built). What already matches: the marks
(`meta.origin = "kit"`, `meta.kit`, `meta.kit_version`, which Admin › Studio
domain model reads); the dormant mark `meta.left_by = {kit, version, at}` on a
type that has objects or that a gear holds, and on its fields; declaring an
existing type with its own ids; a gear's `held_by` kept under a kit's
declaration. What this installer does differently, to be changed by
ADR-0070's phases:

- The overlay is copied into the stored model (decision 1) where ADR-0070 §5
  computes the effective model in layers. Every element a kit brought carries
  its marks, so the migration's split (`organization layer = stored model −
  (core ⊕ gears ⊕ base kits)`) can take the copies back out.
- Kit-contributed properties and lifecycles now have pinned source records and
  named organization overrides/tombstones (`kit_property_layers`). Once the
  source is known, upgrades and reinstalls preserve removals and partial edits.
  Same-version reconciliation adopts a known legacy source; a different unknown
  historical source is refused rather than inferred. Studio's own types have
  the same treatment at type and field level (`core_layer`), with a one-way
  migration and its equality check; kit types' entity attributes remain
  (#1032, with #1000).
- **Dormant is enforced, with one refusal** (ADR-0070 Amendment 1, #1203).
  The rule and its codes are the kit ports' `studio_kit_ports::model::TypeAbsence`
  (`TypeAbsence::on_write`, `on_read`; `ModelType::write_refusal` over the
  effective model): a person's write to a dormant type is refused with
  `DOMAIN_TYPE_DORMANT` naming the kit (400 `failed_precondition`), a type
  not installed for the caller answers `DOMAIN_TYPE_NOT_INSTALLED:<kit>`
  (404), and reinstalling the kit makes the same objects writable again.
  The core answers it one way (`domain_model::port::absence_problem`) on
  every path that writes domain objects: `POST /objects`, `POST /mutate`
  (also for a type the running core moved to a kit not installed here,
  which no longer reads as "unknown"), `POST /relations`, the model's field
  edits (`add_field`, `edit_field`: a dormant type is read-only for its
  administrator too; removing a field or the type stays possible), the
  port's generic writes (`upsert`, `upsert_in`, `delete`, `retype_in`), and
  a gear's trusted writes (`put_objects`, `check_put`, `claim`,
  `remove_objects`, `link_objects`) when the gear passes a person's write
  to a kit's own type on as that person. A gear's writes of a gear's type
  (one it holds, or declared open: `meta.origin = "gear"`) go on, as does
  a gear acting as itself: its sync is not the kit's (ADR-0070 §4, ADR-0071
  §4). A kit's function
  gets it as `runtime::Refusal::TypeAbsent` (before, a dormant write reached
  it as `Forbidden(DOMAIN_EDIT_REQUIRED)`), and studio-kits answers it as
  the domain model does; studio-reports' plan sync, the tenant documents
  kept in the model and the build reads pass it on unchanged. studio-mcp
  says it in the tool's text: `DOMAIN_TYPE_DORMANT: …` from the violation,
  `DOMAIN_TYPE_NOT_INSTALLED (kit k): …` from the not-found, as
  `KIT_NOT_INSTALLED (kit k)` is said. The MCP tools themselves write no
  objects (`domain_model/mcp.rs` offers model edits and reads only); their field
  edits and `domain_model_query` carry the refusal through the same routes.
  **Screens:** the shared `typeAbsence` reads both; Project › Timeline turns
  read-only in its own words when a save or a delete is refused for it (an
  administrator still reads a dormant type's objects), as it already did
  when the read was refused. Still to come with #1203: the kit layers stored
  apart, the effective model computed from them, and kit data migrations;
  and the generic screens a kit's types are shown in beyond the Timeline
  and Admin › Studio domain model.
- A field a kit added to another type, or that an upgrade drops, is taken out
  of the model (its values stay in the objects' payloads) rather than kept
  dormant; only the fields of a kept kit type stay, marked.
- A gear's `ensure_type` stores explicit `gear_declarations` separately and
  projects additive storage needs. A missing type is `origin: gear`, not
  `studio`, and does not install its owning kit. The held/dormant projection is
  retained; state-based member visibility is still phase 4.

**Project lifecycle** is the first built-in kit that brings a model: the type
`project-lifecycle-phase`, the fields `project.phase`
(`idea | discovery | build | run`), `project.phase_owner` and
`project.phase_since`, and the phase lifecycle
(idea → discovery → build → run, back from discovery or build to idea and
from run to build). It brings no project tab: the phase is a field of the
project, shown as the Phase column of the workspace's projects list (each
rollup row carries it, `GET /studio-organizations/v1/rollups`, filled by
the kit's row contributor, `studio_kit_ports::rollups::RowContributor`),
beside a project's name in the
organization's Workspaces tree, and moved on the project's Overview. The
`phases` tab it once brought listed the `phase` type's objects, which nothing
writes; an organization's model that still carries it loses it at its next
reconciliation. Until kit functions run in Studio's function runtime
(ADR-0068 §9), its function is compiled in: the kit lives in
`kits/project-lifecycle/` (#1201), its `kit.json` and its function as the
crate `project-lifecycle-kit` (`kits/project-lifecycle/backend/`, on
`studio-kit-ports` only), served on this gear through the kit-runtime port
(`studio_kit_ports::runtime`, answered by `kit_registry/runtime.rs`). It
reads a project's object through `KitObjects`, every project's phase in an
organization through `KitObjects::projects_where`, and registers the
`ProjectPhases` port (`studio_kit_ports::project`) its row contributor reads
once per workspace for the rollups' Phase column:

| Method | Path | Who |
| --- | --- | --- |
| `GET` | `/studio-kits/v1/project-phase` | any member: `{installed, phase, phase_owner, phase_since, states, next[]}` |
| `PUT` | `/studio-kits/v1/project-phase` | `{phase, owner?}`, only along a declared transition (`NO_SUCH_TRANSITION`); written as the caller, so the PDP's `domain.edit` decides (403 `DOMAIN_EDIT_REQUIRED`); `KIT_NOT_INSTALLED` where the kit does not apply |
| `GET` | `/studio-kits/v1/project-phases?organization_id=` | any member: the organization's projects with a phase |

MCP: `project_phase`, `project_phase_set`, `project_phases`.

### 3.11 Inbox sources from kits

- [x] `p2` - **ID**: `cpt-studio-design-kits-inbox-sources`

ADR-0068 §6, phase 4: the Inbox holds no items of its own; a kit may declare
sources, of three kinds (`kind`, default `query`):

- **`query`**, `{id, label, kind?: "query", query, title?, workspace_field?}`:
  `query` is the body `POST /studio-domain-model/v1/query` takes, over the
  kit's objects, with the string `"$me"` standing for the person whose Inbox
  is read; `title` names an item (`{field}` is a field of the row, the label
  when absent); `workspace_field` is the row's field holding its workspace.
- **`endpoint`**, `{id, label, kind: "endpoint", path, title?}`: for what a
  kit wants to say from records that are not domain objects (a deploy, a
  sign-in). `path` is a gear's own route, `GET`, literal (`/studio-<gear>/v1/…`,
  no query string, parameter, `..` or empty segment, at most 200 characters),
  and the kit's `permissions.reads` must name it as `GET <path>`, so the
  administrator saw it before installing. The route is called **as the
  person** and answers the list envelope `{items, total}`; each item has an
  `id` (a string or a number, stable within the source; an item without one
  is left out) and may have `title`, `workspace_id`, `url`, `due_at`
  (RFC 3339) and `overdue`, and any other field a `title` template names. The
  title is the source's `title` filled from the item, else the item's own
  `title`, else the source's label. The route decides whom an item waits on
  and where the kit applies. A `query` source has no `path`; an `endpoint`
  source has no `query` or `workspace_field`.
- **`studio`**, `{id, label, kind: "studio"}`: one of the two sources
  studio-user's Inbox reads itself — `review-requests` (studio-documents, a
  review waiting on the person's verdict) and `pull-requests` (studio-artifact-
  ingest, a pull request whose next step is theirs) — which a built-in kit
  owns: project-specs declares the first, project-git the second (ADR-0070 §7).
  It names no `query`, `path`, `title` or `workspace_field`; its `id` is one of
  the two. It is listed only while its kit is installed for the whole
  organization (a base kit or its own; a project's own installation does not
  count, because the Inbox reads by workspace), and only from a built-in kit:
  one in an organization's shelf kit brings nothing. Without the kit the Inbox
  reads no such items. Its items keep their `source`, key and record; they
  carry the kit. When the kits' sources cannot be read, both are read as the
  shell's, and `unread` says so.

Any other `kind` is refused.

Either kind may name its **`destination`** (ADR-0068 §6, "which tool answers
it"): `{route?, mcp_tool?}`, the kit's screen that answers an item (one of its
`screens[].route`) and the kit's MCP tool that acts on it (one of its
`mcp_tools`), both checked when the manifest is read. `/inbox-sources` and
each Inbox item carry it; without one an item opens the kit's workspace.

A screen may say which domain types another kit brings it shows,
`screens[].needs`, each by its GTS id (ADR-0071 §5:
`gts.cf.studio.domain.<type>.v1~`, the type's id with `-` as `_`; a bare
entity id is refused when the manifest is read): the kit's detail lists it,
and the shell hides the screen where one is not installed. A section inside
a screen that shows another kit's type declares it the same way (Tests'
open pull requests section `needs` `gts.cf.studio.domain.pull_request.v1~`;
in the portal, `presentation.sectionNeeds`): the screen stays, the section
goes where the type is not installed.

A kit that cannot work without another names it in **`requires`** (ADR-0071
§5, ADR-0068 open question 2): `constructor-research` requires the delivery
kit, `project-domain-model` requires `project-specs`. The installer refuses
an install where a required kit would not apply (`KIT_REQUIRES_KIT`) and an
uninstall that would leave a kit that still applies on that level without it
(`KIT_REQUIRED_BY`), with one violation per kit involved, so a client can
offer to install or uninstall both; it never does either on its own. A base
kit's requirements are base kits; an organization's are met by base and
organization kits; a project's by what applies to it.

`GET /studio-user/v1/me/inbox?organization_id=` reads the organization on
screen (its workspaces from the tenant tree, the walk `/rollups` makes but
none of its counts; its kits' sources with the same scope); without it, the
caller's home. Beside the sources it
answers `members_known` (whether pull requests' accounts were matched to
members) and `workspaces` (how many were read), and the shell's own
`failed-runs` source: the person's background runs that failed in the last 7
days (studio-tasks), an undelivered notification among them. Deploys waiting
for a decision are answered by
`GET /studio-environments/v1/inbox/deploys-awaiting-approval` (an `endpoint`
source for the Releases kit's manifest to declare).

`GET /studio-kits/v1/inbox-sources?organization_id=` (any member) lists the
sources of the kits installed for the whole organization (base kits and its
own; not a project's own `query` sources: those would need the project's PDP
scope), at the version installed, each with its kit's slug, name and version,
its `kind` and its `query` or `path`; the kits' models are brought up to date
first, so the fields a source queries exist. A built-in kit that may be
installed for one project (`levels` names `project`) brings its `endpoint`
sources to every organization: this gear cannot list the projects that have
it, and its route answers only for those. studio-user's
`GET /studio-user/v1/me/inbox` reads that list and reads each source **as the
person**: a `query` source with `"$me"` their subject id (so the PDP decides
what each person sees), an `endpoint` source by calling its route (checked
again to be a route of Studio's own before it is called with the person's
token). It adds the rows as items after its own sources:
`source = kit:<slug>/<id>`, `kit = {slug, name, version}`, the key
`kit:<slug>/<id>:<object or item id>@<fingerprint of the row or item>` (an
item marked done comes back when it changes), done and snooze as for any
item. A source that cannot be read is named in `unread`. MCP:
`kits_inbox_sources`; `me_inbox` carries the kits' items.

Project lifecycle brings one: `phase-waiting`, a project whose
`phase_owner` is the person and whose phase is not `run` — "*Atlas* waits in
its *discovery* phase". Constructor Research brings two `endpoint` sources
(§3.13): a failed Research deploy and a Research sign-in that runs out.

Kit bundles (§3.12) are read from `STUDIO_KIT_BUNDLES_DIR` when it is set; a
deployment with several backend replicas sets `STUDIO_KIT_BUNDLE_KEY` (at
least 16 characters) so that every replica signs the same grants.

### 3.12 Kit micro-frontends at run time

ADR-0068 phase 5: a kit's screens are FrontX micro-frontends the shell loads
when the kit applies, so a new kit needs no portal rebuild. The built-in kits
stay in the portal's build (`generated-mfe-manifests.json`).

**The bundle.** A kit's `kit.gdl` (GDL 1.7) names its bundles,
`mfe = [path("mfe/<package>")]`, and `levels`. Each `mfe/<package>/` is what
`vite build` with Module Federation and the `frontxMfGts` plugin writes:
`mfe-manifest.json` (the FrontX manifest, entries, extensions, schemas — the
same file the portal's build-time generator reads), `remoteEntry.js`,
`assets/…` and `shared/…`. The passport is read by the same literal-only
reader as every `kit.gdl` (`kit_registry/kit_gdl.rs`); `path("…")` reads
as the string it names.

**Where the bytes come from.** A `BundleSource` (`bundles.rs`). Today:
`DirSource`, the directory `STUDIO_KIT_BUNDLES_DIR`, each subdirectory with a
`kit.gdl` that names bundles being one kit at the version it states. Those
kits join the library on the `organization` shelf with `source = bundle-dir`
(never the IDE's `official` list, and never a slug the library already holds),
so they are installed like any other kit. The second source is the
organization shelf (`shelf_bundles.rs`, ADR-0068 phase 7): a shelf kit's
`kit.json` names its bundles (`"mfe": ["mfe/<package>"]`, directories beside
the manifest), and they are read through the organization's own connection at
the commit the kit is pinned to. A package is served only at the version its
source built; an installation at another version lists nothing.

**What the shell is told.** `GET /mfe-manifests` resolves the scope exactly as
`GET /installed-kits` does and lists, for each effective kit with bundles at
its installed version, each package: `kit_slug`, `version`, `package`,
`base_path` = `/cf/studio-kits/v1/kits/{slug}/{version}/mfe/{grant}/{package}/`
(for a shelf kit `version` is the pinned commit and `grant` names the organization)
and `config` (its `mfe-manifest.json`), or `config: null` with `error` when it
does not read (not built, not JSON, not a FrontX build).

**The shell** (`studio-frontend/src-app/app/mfe/runtimeKits.ts`,
`layout/RuntimeKits.tsx`) reads the list after the installed kits, and again
whenever their slugs or versions change, turns each package into the config
the build-time generator would write (the public path from `base_path`, the
manifest inlined into each entry) and registers it into the same registry
through the same `registerMfePackage`: GTS validation, levels, placement,
order and the `kit` gate apply alike. A runtime package may not own a domain,
carry a frame entry, reuse an extension id, a route or a GTS package
(`vendor.package`) a built-in screen has, or redefine a schema the type system
already knows (its own unchanged schemas survive an upgrade); its extensions' `presentation.kit` is always its own slug.
Nor may it be built against another major (for 0.x, another minor) of a
module the shell shares with it, outside the shell SDK's shared-dependency
contract (`studio-frontend/src-app/mfe_packages/shell-sdk/contract.js`:
React, the `@gears-frontx/*` runtime, react-query, redux, each with the
range of versions admitted; #1155): `scripts/kit-pack.mjs`
records `kit_shared: {module: version}` in the packed `kit.json` and at the
top of each bundle's `mfe-manifest.json`, which reaches the shell as the
package's `config`; the shell holds it against the versions it was built with
and against the contract's ranges (`mfe/kitShared.ts`); the pack refuses
such a bundle already, and `scripts/shared-contract.test.mjs` keeps this
repository's own MFEs inside the contract. A package that records nothing is
not checked. A
package refused, not readable, or whose screen does not mount is a tile above
the screen that the person can dismiss; the rest of the shell goes on.

**The lifecycle in the shell** (issue #1006).
- *Desired state.* The list for a scope is what the registry holds for it: a
  package listed at a new revision (its `version` or its `base_path`) replaces
  its registration; a package no longer listed — uninstalled, or not installed
  where the person moved — is unregistered, and the FrontX runtime releases
  whatever of it was mounted. The shell treats `base_path` as opaque, so a
  source that pins a commit into the path makes a re-pin a new revision.
- *Upgrade without a reload.* FrontX's module handler keeps every loaded
  remote for the page's life, keyed by extension id. When an extension comes
  back at another revision the shell forgets that load
  (`mfe/remoteCache.ts`; mfes 0.4 has no public eviction, so it reads the
  handler's private cache and does nothing if it is not there) and the next
  mount loads the new bundle; the screen on display is mounted again.
- *Cold deep links.* Routing starts before the kits' packages are registered.
  An address no registered screen answers to keeps its place: its
  organization, workspace and project are applied, and it waits while the
  loader has `begin`-ed the scope and not yet `settle`-d it (settled after
  `sync`, or when either read fails; at most 20 s). Each registration change
  re-reads the screen groups and applies the address again, so the kit's
  screen opens; when the scope settles without it the screen area says it is
  not available here (naming the kit when it had been loaded in this page) and
  offers the level's home. A screen whose kit is uninstalled while on display
  ends in the same state.
- *Live.* The installed kits are read again on a `kit.*` studio event
  (`kit.installed` / `kit.uninstalled`, published by the installer on the
  organization's channel; a base kit's on the platform's) or
  `domain.model_changed`.

**Slots.** ADR-0068 §2's `section in a screen`: a kit contributes into a named
slot the shell owns, never into a domain of its own (a package naming a domain
the shell has not registered is refused). Each slot is a FrontX extension
domain with the concurrent mount strategy
(`studio-frontend/src-app/app/mfe/slots.ts`); a contribution is an
extension of `gts.frontx.mfes.ext.extension.v1~constructor_studio.shell.slots.contribution.v1~`
whose `presentation` carries `label`, `order` (ascending, then id), `kit`
(set by the shell for a runtime package), and optionally `level` and `screen`
(the route of the item it goes with). A slot passes theme, language,
organization, workspace, project, section, the person, the last studio
event and the screens available. Each contribution mounts on its own action chain into its own shadow
root; one that fails is a small note in its place and on the kit's tile, and
is tried again only when its registration changes.

| Slot | Domain | Drawn |
|---|---|---|
| `project.header.status` | `…shell.slots.project_header_status.v1` | beside the open project in the path bar |
| `screen.toolbar.actions` | `…shell.slots.screen_toolbar_actions.v1` | at the end of the level's tab row |
| `screen.panels` | `…shell.slots.screen_panels.v1` | above the screen, e.g. `screen = "/projects/overview"` |
| `project.overview.lead` | `…shell.slots.project_overview_lead.v1` | Project › Overview, top of the main column (the path) |
| `project.overview.content` | `…shell.slots.project_overview_content.v1` | Project › Overview, main column after What to do now (cards) |
| `project.overview.side` | `…shell.slots.project_overview_side.v1` | Project › Overview, the sidebar after About and Repositories (compact sections drawn with `OverviewSideSection`) |
| `project.overview.repositories` | `…shell.slots.project_overview_repositories.v1` | Project › Overview, the sidebar's Repositories after About (the Git kit's, with each source's last sync; the frame's plain list where none fills it) |
| `project.sources.content` | `…shell.slots.project_sources_content.v1` | Project › Sources, above the list (the Specs kit's Upload documents, and its column of the list through `usePublishSourceFacts`) |
| `project.sources.list` | `…shell.slots.project_sources_list.v1` | Project › Sources, the list (the Git kit's table; the frame's plain list where none fills it) |
| `project.settings.repositories` | `…shell.slots.project_settings_repositories.v1` | Settings › Repositories, the card's list (the Git kit's, with sync and row menu; the frame's plain list where none fills it, and in an archived project) |
| `project.frame` | `…shell.slots.project_frame.v1` | every section of the project frame, drawing nothing; not in an archived project (the Git kit's first import and sync of the sources) |
| `project.files.content` | `…shell.slots.project_files_content.v1` | above the Git kit's Artifacts list (the Specs kit's Upload documents, which shares the project's own documents with the list through `useShareProjectDocuments`) |
| `organization.overview.content` | `…shell.slots.organization_overview_content.v1` | inside Organization › Overview |
| `organization.inbox.content` | `…shell.slots.organization_inbox_content.v1` | inside the Inbox, above its list (Vendor code's "Invitations from vendors") |
| `organization.workspaces.content` | `…shell.slots.organization_workspaces_content.v1` | Organization › Workspaces, above the list, drawn with no workspace too (Vendor code's "Invitations from vendors") |
| `workspace.projects.content` | `…shell.slots.workspace_projects_content.v1` | a workspace's Projects, above the project list (Vendor code's "Invitations from vendors") |
| `admin.profile.connections` | `…shell.slots.admin_profile_connections.v1` | Profile › Your connections, before each organization's (the assistant's model keys) |
| `admin.objects.content` | `…shell.slots.admin_objects_content.v1` | Objects, below its title (the components kit's types and which of them are components) |
| `admin.connections.content` | `…shell.slots.admin_connections_content.v1` | Connections and Admin › Integrations, below the list, never on the profile (the delivery kit's environments by cluster and registry) |
| `admin.git-spaces.content` | `…shell.slots.admin_git_spaces_content.v1` | Admin › Git spaces, below the installation Git's settings (the Gitea kit's runner settings and each organization's runner) |
| `project.settings.build` | `…shell.slots.project_settings_build.v1` | Project › Settings › CI and build, below the organization's CI (the delivery kit's build place and plan) |

Project › Overview is laid out like a repository's home page — a wide main
column and a narrow sidebar — and a kit places its block by the slot it names:
the placement is a slot of its own, since one slot domain mounts into one
container.

`examples/kits/hello-kit` contributes a panel to Project › Overview and a
status chip. A slot inside a micro-frontend's own page is an anchor the page
draws (mfe-shared `KitContentSlot`, by one of the names above): the shell
mounts the slot's contributions into it, and the page itself hosts no domain.
Where a contribution reads the same things the page lists (the delivery
kit's clusters below Connections), the page raises the anchor's `revision`
once it has read its list again after a change, and the contribution, which
counts those with `useKitContentChanges`, reads again too. The shell tells
each anchor how many contributions show there, and the anchor draws the
page's `empty` line where none does (Objects, where no installed kit
describes the organization's objects), a line that names no kit.

**Repository-backed bundles** (issue #1045).
1. *Which bundles.* `kit.json` names them: `"mfe": ["mfe/<package>"]`, as
   `kit.gdl`'s `mfe = [path(...)]`, at most 16, checked when the kit is added.
2. *Whose kit.* A shelf kit's installed version is its pinned commit, and one
   slug can sit on two organizations' shelves, so a `BundleSource` says
   whether it is `per_organization`; such a kit's grant is the organization
   (32 hex digits) followed by an HMAC over the organization, the slug and the
   commit, and the same file route reads the organization back from it. The shelf resolves (organization,
   slug, commit) to the `KitOrigin` (connection, repository, directory),
   from the current shelf entry or one kept for an installation after a
   refresh.
3. *Reading.* `KitSourceReader::read_file` reads a file's bytes at the commit
   through the organization's own shared connection (the same checks as
   adding the kit), as the gear's service identity in the organization: the
   grant proves a member was shown the kit. Files at a commit are immutable,
   so they are kept in memory keyed by connection, repository, commit and
   path, up to 64 MiB (oldest out; a missing file is remembered too), and
   served with `immutable` caching. At most 16 MiB a file, as `DirSource`.
4. The shell needs no change: it uses `base_path` as given and keys a
   registration's revision on it, so a re-pin is a new revision.

**Security.**
- The shell's module loader (`MfeHandlerMF`) fetches a bundle's files itself,
  with no token, so the file route is anonymous (like a person's photo in
  `studio-user`). Its guard is `grant`: HMAC-SHA-256 over the slug and version,
  keyed by `STUDIO_KIT_BUNDLE_KEY` or a key drawn at start, learned only from
  `GET /mfe-manifests`, which answers only a member of the scope and only for
  kits effective there. A wrong grant is the same 404 as a missing file.
  Uninstalling removes the kit from the list; a grant already learned stays
  valid for that version until the key changes, as a cached bundle would.
- Only a bundle's own types are served (scripts, styles, JSON and source maps,
  images, fonts, wasm, text), each with its content type,
  `X-Content-Type-Options: nosniff`, `Cross-Origin-Resource-Policy:
  same-origin` and `Content-Security-Policy: default-src 'none'; sandbox`.
  Never an HTML page, a hidden file (`.vite/…`), a path with `..` or one whose
  real location (after links) is outside the package; at most 16 MiB a file.
- Same origin: the shell loads them through the gateway (`/cf/…`), so neither
  the portal's nginx nor the browser needs another origin allowed.
- Content Security Policy: the portal sets none today
  (`studio-frontend/nginx.conf.template`). One that is added must
  keep `script-src 'self' blob:` (the loader evaluates every chunk, built-in
  or kit, from a `blob:` URL after rewriting its imports), `style-src 'self'
  'unsafe-inline'` (each screen's styles go into its shadow root) and
  `connect-src 'self'` (the chunks are fetched). A kit adds nothing to that.
- A kit's code runs in the portal's origin with the person's session, as a
  built-in screen does: installing a kit is trusting its publisher. The library
  shows who that is; signed kits are ADR-0068 phase 9.

### 3.13 The Constructor Research kit

- [ ] `p2` - **ID**: `cpt-studio-design-kits-constructor-research`

A kit an organization, or one project, installs to build a product in
Constructor Research and run it as one of Research's applications
(`cpt-studio-adr-research-environments`, ADR-0049). The machinery is
studio-environments' and studio-connector's and stays there: the `research`
connection's records and its sign-in's state (ADR-0049 §1; its driver is this
kit's, below), `kind: research` environments on a
Research project (§2), the build Studio prepares and Research compiles (§3),
the deploy as an application of services, status, logs, rollback and
uninstall (§4). The kit is what switches it on, the screen that walks an
organization there, and the Inbox items that say when something there waits
on a person (ADR-0068 §1: a feature that only some organizations need is a
kit's).

It is not ADR-0068 §7's "Research" built-in kit: that row is the portal's
Research tab, discovery research (hypotheses and interviews), a different
thing with a different future kit. This one is named after the product it
integrates with.

**Where it sits.** Slug `constructor-research`, name "Constructor Research",
shelf `builtin`, levels `organization` and `project`. It is the first
**opt-in built-in kit** (`optional` in its edition's file, §3.25; until
2026-12-17 `"opt_in": true` in its `kit.json`): compiled in like
every built-in kit, but not a base kit by default (ADR-0068 §7, "installed only
where someone asks for them"). An organization's administrator installs it
under Organization › Kits, or for one project under Project › Kits (it brings
no model, so `MODEL_KIT_NOT_FOR_PROJECT` does not apply); a platform
administrator may make it a base kit for everyone, and removing that record
leaves nothing marked removed. It needs no other kit; its screen's links into
Infrastructure and Releases lead nowhere when those base kits are removed.
Its folder is `kits/constructor-research/` (#1201): its compiled-in
`kit.json`, and its backend, the crate `constructor-research-kit`
(`backend/`): the Research connector driver with its plugin gear
`research-connector-plugin`, registered under studio-connector's plugin
point through the connector-driver port with its sign-in
(`studio_kit_ports::connectors::ProviderDriver`, `studio_kit_ports::oauth`),
and the Research emulator (`studio-backend research-emulator`, brought
through the command-line port `studio_kit_ports::cli::CliCommand`). With the
kit switched off in a deployment (or outside its edition) the plugin gear
does not start and Research is not offered as a connection. The test of the
delivery kit's Research client against the emulator is a crate of its own,
`e2e/` (`constructor-research-e2e`), since no kit's crate depends on
another's. Its Studio side, the Research client and routes, is still
studio-environments'.

**What it brings** (`GET /studio-kits/v1/catalog/constructor-research`):

| Part | What | Where |
|---|---|---|
| tab | Organization › Constructor Research (`/constructor-research`): the member's own sign-in, the steps sign in → connect a Research project → build and deploy from Releases, and each Research environment with its project and hardware, Test, Change and what each project runs there (status, logs, address) | `infrastructure-mfe` (the delivery kit's package, `kits/delivery/mfe`), second entry `./researchLifecycle` |
| function | the gate: studio-environments asks studio-kits (`KitGate`, `studio_kit_ports::claims`) before it adds or changes a Research environment, lists a connection's Research projects or hardware, or starts a build, deploy or rollback to Research; without the kit, 400 `failed_precondition` `KIT_NOT_INSTALLED` naming the kit, studio-kits' one shared answer (ADR-0071 §4) | `kits/delivery/backend/src/service.rs` `require_research_kit` → `KitGate::require`, which studio-kits answers with `kit_registry::port::require_kit` |
| inbox-source | `deploy-failed` and `sign-in-expires`, both of kind `endpoint` (§3.11) | `GET /studio-environments/v1/research/inbox/deploys`, `…/research/inbox/sign-in` |
| mcp-tool | `research_projects`, `research_hardware`, `research_environment_create`, `research_environment_update`, `research_environment_test`; the build and deploy themselves are `build_start` and `deploy_request` on a Research environment | `kits/delivery/backend/src/mcp.rs` |
| permissions | the routes its screen and its Inbox sources call (`kit.json`) | |

**Where the gate looks.** A request about a project -- a build, a deploy, a
rollback, the project's own Research environment -- asks the project's
effective kits: base ∪ organization ∪ the project's own. A request about the
organization's own environments -- adding or changing one, listing a
connection's Research projects and hardware for that form -- asks the
organization's: base ∪ its own. So a project that installed the kit alone
builds and deploys to Research, also on the organization's Research
environments, while the organization's Constructor Research tab stays hidden
and its administrators cannot add a Research environment for everyone.

**Inbox.**

- `deploy-failed`: each Research deploy the person asked for whose newest
  attempt in its environment failed, newest first, in the projects where the
  kit applies; the title names the project and environment, `detail` says why.
  It leaves when a newer deploy there succeeds (or is marked done; a newer
  failure is a new item).
- `sign-in-expires`: the person's own Research sign-in when its access key
  runs out within 14 days or has run out. The key lasts 90 days from the
  sign-in (ADR-0049 §1), so the end is the connection's `created_at` plus 90
  days; a connection made before the keys (a refresh token) is read the same
  way, which warns it early rather than never. Shown where the kit is in use:
  it applies to the organization, or to a project the person deployed to
  Research.

No types: a Research environment, a build and a deploy are
studio-environments' records, not domain objects (ADR-0070 §1, a kit that
brings only screens) -- which is why its Inbox sources are `endpoint` ones.

**Uninstalling** removes the tab, closes the gate and empties its Inbox
items. Nothing stored moves: Research environments stay in the organization's
list (Infrastructure and Releases still show them), and status, logs, an
uninstall of what runs there and removing the environment stay possible, so an
organization can take its applications out of Research after it removed the
kit. Reinstalling opens the gate on the same environments.

**Not yet**, each for its own change:

- The Research parts of Infrastructure (the Research place, its form fields)
  and of Releases (a Research rung's sign-in and limits) as sections of this
  kit in those screens' slots: sections in another screen's slot are not
  built yet (§3.12). Until then Infrastructure reads `GET /installed-kits` and
  its "Add a place › Constructor Research" opens Organization › Kits where the
  kit is missing.
- A project-level screen: a project that installed the kit alone uses its
  Releases; the Constructor Research tab is the organization's.
- Listing Research projects for a project's own Research environment: the
  listing asks the organization's kits, so a project-only installation types
  the Research project's id.

### 3.14 A kit's type and its files

Every catalogue entry (`GET /catalog`, `kit` of `GET /catalog/{kit_slug}`,
`kits_catalog`, `kits_describe`) carries `kind` and `brings`, computed on the
server from what the kit brings (`kit_registry/kind.rs`), by the tiers of
ADR-0068 §8:

| `kind` | The kit | Classified so today |
| --- | --- | --- |
| `runtime` | brings its own code that runs in Studio: micro-frontend bundles loaded at run time (`mfe`, ADR-0068 phase 5), WebAssembly or agent `functions`, or a kit `services` container | a bundle kit (`STUDIO_KIT_BUNDLES_DIR`, e.g. `hello-kit`); an organization's `kit.json` with `mfe`, `functions` or `services` |
| `gears` | built on Studio's gears: its screens are Studio's own (a built-in kit, or a screen with no bundle of the kit's) and its data is held by gears it claims (`gears`) or calls (`permissions`) | all 18 built-in kits |
| `model` | types, fields, relations, tabs or rules only, no code: the generic screens show its objects | an organization's `kit.json` with only a `model` |
| `material` | working material only: files `cfs` writes into a checkout (`material`, artifact `kinds`) | `sdlc`, `compete` |

`kind` is the strongest tier the kit brings, in the order of the table;
`brings` lists them all, strongest first (a built-in kit with types is
`["gears", "model"]`). A kit nothing describes falls back on its shelf: built-in
`gears`, any other `material`. The portal shows it as the "Kit type" column,
filter and tile line of Platform, Organization and Project › Kits.

**`kit.gdl`.** `GET /catalog/{kit_slug}/kit.gdl` (and the MCP tool `kit_gdl`)
answers the kit's manifest in the GDL 1.7 shape of ADR-0068 §3 with ADR-0071
§2's `gears`: `kit(slug, name, version, description, publisher, icon,
levels, types = [kit_type(gts, id, name, adopts, fields)], model =
path("model/overlay.json"), extends = [kit_field | kit_relation], tabs =
[kit_tab(level, label, route | name, shows)], sections, mfe, rules,
functions, services = [use_service(...)], inbox = [kit_inbox_source(...)],
mcp_tools, gears = [kit_gear_claim(...)], permissions = permissions(reads,
writes, listens), material = [path(...)], kinds, docs)`. `types`, `tabs`,
`mcp_tools`, `permissions` and `material` are always written, the rest only
when non-empty. No kit is authored in that shape yet, so the server renders it
(`kit_registry/gdl.rs`) from the manifest Studio read — a built-in kit's
compiled-in `kit.json` and its screens, an official kit's `.cf-studio-kit.toml`
copy, an organization kit's kept `kit.json` / `.cf-studio-kit.toml` — and says
so in its first line, in the `x-kit-gdl-rendered-from` header and in
`gdl_rendered_from` of the detail. A bundle kit's authored `kit.gdl` is served
as written (its `kit(name = …)` is the passport shape `components_catalog`
reads, where `name` is the slug). Golden files hold the rendering:
`kit_registry/golden/*.kit.gdl` (`UPDATE_GOLDEN=1` rewrites them).

**The source manifest.** `GET /catalog/{kit_slug}/manifest` answers it as
written: the built-in `kit.json`, the official kit's `.cf-studio-kit.toml` copy
at its pin, an organization kit's manifest read at its pinned commit through
its connection (the shelf's kept `kit.json`, marked `x-kit-manifest-copy`, when
the repository does not answer), a bundle kit's `kit.gdl`. 404 when nothing
describes the kit.

**The archive.** `GET /catalog/{kit_slug}/archive` answers
`application/gzip`, `attachment; filename="<slug>-<version>.tar.gz"` (a commit
shortened to 12), every entry under `<slug>/`:

```text
README.md            what is here, where it came from, what is missing ("Partial")
kit.gdl              authored or rendered
kit.json | .cf-studio-kit.toml   the source manifest as written
model/overlay.json   the model overlay as written (types, fields, relations, tabs, lifecycles)
model/contents.json  the types as Studio reads them: gts, id, new/existing, fields; model fields, relations, tabs
claims.json          gear claims, MCP tools with descriptions, Inbox sources, rules, functions, permissions
material/…           each resource's source at the pinned commit, at its install path
mfe/<package>/…      the bundles the kit serves at run time
```

Material and bundles are read where the kit has a repository: an official kit
through the caller's organization's first GitHub connection, an organization's
kit through the connection its shelf names, both as this gear's service
identity in the organization; a bundle kit's from its directory (regular files
only). A built-in kit has none: its README says its screens ship in Studio's
portal image. A read that fails leaves its files out and the README lists
what and why. Limits: 8 MiB a file, 64 MiB and 2000 files in all, 60 s of
repository reads (8 at a time); every entry path is relative, with no `..`,
`.`, empty segment, backslash, drive or control character. The archive is
built in memory within those limits, then sent.

### 3.15 Merged kits and their slug aliases

ADR-0071 §6 cut the built-in kits by function, and step 5 merged four of
them under other slugs. For one release the old slugs are aliases
(`kit_registry/aliases.rs`; the portal keeps no table of its own, it reads
the retired slugs from `effective`, below):

| Retired slug | Resolves to |
| --- | --- |
| `project-issues` | `project-domain-model`, `project-git` |
| `project-activity` | `project-git`, `project-lifecycle` |
| `product-releases` | `project-product`, `delivery` |
| `org-infrastructure` | `delivery` |
| `org-connections`, `project-team`, `project-artifacts` | the shell (no kit; step 6) |

Step 6 gave Connections (Organization › Connections), the project's People
(`/projects/team`) and Artifacts back to the shell: `organization.connectors`,
`project.people` and `project.artifacts` return to the core, and the sweep
adopts them there (`adopted_from` = the old kit, never dormant).
`assignment`, which nothing writes, is in `dropped_from_core`: an
organization with objects of it keeps it dormant, left by Studio; one without
loses it. Catalogue (`components`) writes no connection any more.

- **Installations.** Every installed-kits document is read through the
  table: a base, organization or project installation of a retired slug is
  one of each kit it resolves to. `removed_builtin`: a surviving kit stays
  removed only where it and every slug merged into it were removed; a kit
  the merge brought (`delivery`, `project-product`) where every slug merged
  into it was. Otherwise the merged kit applies, and the document records
  what is shown again (`renamed.shown_again`, answered by
  `GET /installed-kits` as `renamed` and `shown_again`). The first write of
  a document stores it migrated, and the start-up `kit-rename` sweep writes
  every tenant's. A request naming a retired slug acts on what it resolves to.
- **Old clients.** `GET /installed-kits` and `KitPresence` list a retired
  slug in `effective` (`retired: true`) wherever everything it resolves to
  applies. The portal reads it there: a screen whose manifest still names a
  retired slug shows where `effective` lists it (ADR-0079: the shell names
  no kit, so it keeps no alias table).
- **The model.** The `kit-rename` sweep (`DomainObjects::rename_kit_marks`,
  run first and last in every kit reconciliation and once per organization
  at start) moves `meta.kit`, `left_by.kit`, a property's and a lifecycle's
  `kit` of Studio's own kits to the kit that brings the piece now
  (`kit_registry/owners.rs`, read from the built-in manifests), with the
  kit's property source and the organization's overrides, as one model
  version `op = "kit-rename"` with no inverse. The ADR-0070 §5 equality
  check compares marks as the sweep leaves them.
- **Removal (step 7, #1089).** One release after step 5 reached every
  environment — the sweep has run in every organization and no portal,
  desktop, Theia or script reads or sends a retired slug — the table, its
  readers (the store's migration, `with_retired`, the request mapping) and
  the old slugs in tests and docs go. Until then
  `aliases_tests.rs` lists every alias with that
  note, and the backend test fails on a Studio version past `REMOVE_AFTER`;
  `no_code_names_a_retired_slug_outside_the_alias_readers` holds every other
  backend file free of a quoted retired slug, and the portal's contract test
  every `mfe.json`.

  Before step 7, check: every organization's model has a version
  `op = "kit-rename"` or names no retired slug (`domain_model_versions`), and
  no installed-kits document names one (the start-up sweep logs each it
  wrote; `GET /installed-kits` `renamed` shows what a document named). Then
  remove, in one change:

  1. `kit_registry/aliases.rs` (`ALIASES`, `resolve`, `migrate`,
     `with_retired`) and `aliases_tests.rs`; `installed::MigratingStore`
     (the installer keeps the store it is given), `requested()` and the
     `*_one` split in `installed.rs`; `InstalledKit::retired` and the
     `retired`, `renamed`, `shown_again` fields of `GET /installed-kits`
     (an API removal: `api-contract --accept` records it);
     `InstalledDocument::renamed`; `owners.rs`'s retired branch of `rehome`.
  2. Keep the `kit-rename` sweep (`sweep.rs`, `rename_kit_marks`) only if
     another merge is planned; it is idempotent and costs one model read per
     reconciliation.
  3. The retired slugs in tests (`MAY_NAME_A_RETIRED_SLUG`), fixtures and
     docs (this section's table becomes history in ADR-0071).

### 3.16 The M&A due diligence kit

- [ ] `p2` - **ID**: `cpt-studio-design-kits-mna-entry`

The third built-in project type (studio-web#1024): slug `mna`, name "M&A due
diligence", level `project`, opt-in (`optional` in `studio`'s edition file, §3.25). A deal is a project
of its subtype of Project
(`gts.cf.studio.domain.project.v1~cf.studio.kit_mna.project.v1~`: target,
thesis, `deal_phase`, IC date, recommendation, conditions, sign-off), with
findings, risks and open questions as the kit's own types
(`gts.cf.studio.kit.mna.*`). It creates a project in `modernize` mode taking
`sources` only; its next steps connect the target's repositories, fill in the
thesis (`done_when: field:thesis`) and review the evidence. The kit lives in
`kits/mna/` (#1201): its `kit.json`, its function as the crate `mna-kit`
(`kits/mna/backend/`, a kit function on the kit-runtime port,
`studio_kit_ports::runtime`; routes under `/studio-kits/v1/mna/`, MCP
`mna_*`) and its screen, `mna-mfe` (`kits/mna/mfe/`), Project › Deal; the
deal lead who signs off is the project's owner. The design, the
evidence summary and the follow-ups: [`mna-kit.md`](mna-kit.md)
(`cpt-studio-design-kits-mna`).

### 3.17 Kits from their own repository

Issue #1153. A kit kept outside this repository reaches Studio as a commit
of its repository's `kit-dist` branch: `kit.json` plus the built bundles
`mfe/<package>/`. The kit's CI writes it with `scripts/kit-pack.mjs` and
`scripts/kit-publish.sh`, through the reusable workflow `kit-publish.yml`.
The shelves read it as they read any source, and the pinned commit stands in
for a digest until #1159. Three additions make that usable:

- **The platform shelf** (#1156): §3.9's source on the platform root's
  document, `shelf` = `platform`. Every organization is offered it. It
  installs as a base kit or by an organization, and is read through the
  platform's connection. Versions it replaces or removes are kept for
  installations elsewhere. A deployment may name its sources in
  `STUDIO_KIT_PLATFORM_SOURCES`; the gear adds the missing ones at start, as
  itself, and installs those marked `base` as base kits.
  - *Grants.* A platform shelf kit is one source for every organization, so
    its bundle grant names the platform root, not the organization that
    asked (`KitBundles::platform_grant`, `BundleSource::holder`): one URL per
    kit and version, cached once, and the anonymous file route reads the
    platform's shelf. An organization's own kit keeps a grant naming the
    organization (§3.12). A grant issued earlier, naming an organization,
    still reads a platform kit through that organization's view.
  - *One slug, one kit.* A slug is a kit across both shelves, so neither
    shadows the other. An organization adding a slug the platform shelf has
    is refused (`KIT_SLUG_TAKEN`, "the platform shelf offers it"). A platform
    administrator adding a slug that organizations' own shelves have is
    refused too (`KIT_SLUG_TAKEN`, one violation per such organization, its
    id the subject): the organization takes its kit off its shelf first, or
    the platform kit takes another slug. The check lists every organization
    and reads its shelf, once per addition (preview and add, not refresh: a
    kit on the shelf holds its slug already). An organization that cannot be
    read stops the addition. A clash left from before this rule is still
    resolved for the organization's own kit (`installed::kit_for`).
  - *Platform › Kits* (kits-mfe) adds a kit from a repository through a
    connection the platform root holds, and refreshes or removes a platform
    shelf kit on its row; removal is not offered while it is a base kit.
- **Editions** (#1157): a shelf kit's `editions` are held against the
  deployment's (ADR-0079 §5). A kit that names none runs everywhere.
  Otherwise it is refused (`KIT_NOT_IN_EDITION`), not listed and not loaded.
- **The kit API** (#1155): `kit_api` in `kit.json`, against the backend's
  `KIT_API`. `scripts/kit-sdk-pack.mjs` writes the SDK a kit builds against:
  `mfe-shared`, `shell-sdk` (the shared-dependency contract, the `studio`
  range, build and test helpers), the build plugin, and `kit-sdk.json` with
  the shared modules' versions and ranges. A tag `shell-sdk-v<version>`,
  cut by CI when main's `shell-sdk/package.json` version has none
  (`.github/workflows/release-tags.yml`), publishes the packages to GitHub Packages as
  `@constructorfabric/studio-mfe-shared`, `@constructorfabric/studio-shell-sdk`
  and `@constructorfabric/studio-frontx-template-shell`, which a kit names by
  npm alias under their usual names (`.github/workflows/shell-sdk-publish.yml`),
  versioned by the shell SDK's policy (its README.md).
- **The Studio range** (#1200): `studio` in `kit.json`, a semver range held
  against the backend's version (`manifest::STUDIO_VERSION`). A shelf kit
  outside it is not added, not installed, offers no project type and shows
  no screens (`KIT_STUDIO_INCOMPATIBLE`); none named runs in every Studio.
  It is held again at load, so a kit installed while its range admitted
  Studio, and that no longer does after an upgrade, stays installed but
  dormant: `GET /studio-kits/v1/mfe-manifests` lists each of its packages
  with no `config` and the refusal as its `error`, its files are not
  served, and the shell shows that reason as the package's tile in place of
  its screen (§3.12). The shell checks too: `kit-pack.mjs` writes the range
  at the top of each bundle's `mfe-manifest.json` (`kit_studio`), and
  `src-app/app/mfe/kitStudio.ts` holds it against the Studio version the
  shell was built with (studio-backend's `Cargo.toml`), with the same
  message. A linked kit crate (below) whose range does not admit the
  Studio it is built into does not run, whatever `vendor.studio.kits` says,
  and the start says so in the log.
- **The backend's ports by git tag** (#1200): a kit's gears are a crate that
  depends on `studio-kit-ports` and external crates only (ADR-0079 step 6;
  `kits/vendor-code/backend`, `kits/spec-graph/backend`, `kits/mna/backend`,
  `kits/dependency-map/backend`, `kits/project-lifecycle/backend`,
  `kits/constructor-research/backend`,
  `kits/assistant/backend` (studio-llm-proxy and the model providers' drivers,
  through the model-provider, connector-driver and cost-metering ports),
  `kits/gears-matcher/backend` (the Studio
  side of the gears-matcher service, the id mapping so far),
  `kits/insight/backend` (studio-insight: it answers the core's repository
  metrics port, `metrics`, and the component delivery port the components
  catalogue reads, `delivery`, and puts the installation's API gate on its
  router through `gate`), `kits/project-specs/backend` (studio-spec-quality,
  the Specs kit's detectors, and studio-documents, which queues a batch
  that the detectors' runs record through `spec_quality`; §3.29),
  `kits/org-costs/backend` (studio-usage, the Costs kit, §3.21),
  `kits/ide/backend` (the IDE kit: the IDE runtimes a session runs, Theia
  and VS Code, registered through the IDE runtime port, and studio-theia;
  it owns the features `theia-bridge` and `theia-event-broker`, which the
  backend's features of the same names forward to),
  `kits/project-git/backend` (studio-git, the Project Git kit),
  `kits/org-reports/backend` (studio-reports, the Reports kit, §3.22),
  `kits/delivery/backend` (studio-environments and the Kubernetes connector
  plugin, the delivery kit, §3.20),
  `kits/spec-mapping/backend` (studio-spec-mapping, the Spec mapping kit,
  §3.27),
  `kits/quotas/backend` (studio-quotas, the Limits kit: it fills the
  admission port, `admission`, which studio-session asks; ADR-0085);
  a built-in kit's function, mounted on studio-kits, registers the port's
  `runtime::KitFunction` and reads its kit's state in a project through
  `runtime::KitObjects`). The ports crate is
  released as a tag of this repository, `studio-kit-ports-v<version>`, cut
  by CI when main's crate version has none
  (`.github/workflows/release-tags.yml`,
  `.github/workflows/studio-kit-ports-release.yml`, the crate's
  `CHANGELOG.md`), and a kit's repository names it by that tag. A kit's
  backend still runs only at platform level, linked into Studio's build
  (ADR-0077 is the gear beside Studio); the ports take a caller and a
  project, not a layer, so a layered kit model (ADR-0070) fits them.
- **A kit crate by git tag** (#1200): Studio's assembly
  (`studio-backend/assembly`, the crate that builds the `studio-backend`
  binary; the core links no kit) links every dependency named `*-kit` in
  its `Cargo.toml`, a path under `kits/` or a kit in its own repository
  pinned to a tag
  (`partner-kit = { git = "…", tag = "partner-kit-v1.2.0" }`): its
  `build.rs` reads them (`assembly/build/kit_crates.rs`) and writes one
  `use` each, which `assembly/src/main.rs` includes, and the order the
  library lists them in (`cf_studio_backend::LibraryOrder`). Every kit's
  crate registers its own `kit.json`
  (`studio_kit_ports::composition::LinkedKit`), which the registry reads
  as a built-in kit's, in that order, a kit at a git tag after the others
  by slug (`manifest::in_library_order`); the core compiles no kit's
  manifest in. The crate registers its gears too (`KitGear`). From
  then on it is a built-in kit: listed, part of an edition only where the
  edition's file lists it (§3.25), installed by default unless that level is
  `optional`, and switched by `vendor.studio.kits` (edition, `enabled`,
  `disabled`) at start, with no rebuild. Which kits are compiled in is the
  build's (`Cargo.toml` and `Cargo.lock`); which of them run is the
  deployment's. The kit names `studio-kit-ports` by this repository's tag;
  the backend's workspace patches that source to its own copy
  (`[patch."https://github.com/constructorfabric/studio-web"]` in
  `studio-backend/Cargo.toml`, uncommented with the first such kit), so both
  register into the same tables, and a kit
  built against an incompatible ports release fails the build. A git
  dependency is fetched by cargo, so the CI runner and the docker build
  (`Dockerfile.src`'s cargo-chef cook) need network access to the kit's
  repository, and a credential for a private one
  (`CARGO_NET_GIT_FETCH_WITH_CLI=true` with a token). Open: such a kit's
  screens. Its MFE is not in the portal's build, so it comes from the
  kit's `kit-dist` branch, which today means a shelf kit of the same slug,
  which the one-slug rule refuses.
- **The domain-model port** (#1200, `studio_kit_ports::model`, on the
  ClientHub, filled by studio-kits in `kit_registry/model_port.rs`): a kit
  reads an organization's effective model with every type and property
  marked by its layer (the core's, or a kit's at a version), and
  contributes its own layer (`KitLayer`, its `kit.json` `model`). Only the
  layer of the version the kit is installed at, exactly as that version's
  manifest records it, is brought in (`KIT_LAYER_MISMATCH` otherwise), so a
  kit cannot change what an administrator installed. Today the layers are
  read from the marks of the one stored model (§3.10); when ADR-0070 stores
  them apart, only the core's side of the port changes. Its MCP tools a kit
  registers through the MCP port (`mcp::ToolSet`, `mcp::Instruction`).

The guide is `docs/kits-in-their-own-repository.md`.

### 3.18 The Dependency map kit

Issue #1220, ADR-0088. `kits/dependency-map/`: `kit.json`, the
`studio-dependency-map` gear (`backend/`, the crate `dependency-map-kit`) and
`dependency-map-mfe` (`mfe/`). A base kit in both editions, at project level,
requiring `project-git` (the synced checkouts it reads) and `project-specs`
(`ProjectReach`), never `components`. It came out of `project-product`,
which no longer requires it (§3.30); the Product page's Gears composition
overview stays `project-product`'s.

- **What it reads**: each project source at the commit the last sync marked,
  through `ProjectSources::synced_tree` and `synced_texts`
  (`studio-kit-ports` 0.2.0): the file list, then at most 400 files per
  repository -- the README, workspace files, charts and compose files (with
  the `.env` beside), manifests, solutions, Dockerfiles, chart values,
  `appsettings.json`, launch settings, OpenAPI documents, pipelines,
  documents, units' READMEs -- then the local files the pipelines include
  and each front end's endpoint, URL and API files (`map::read_next`). The map is kept per project while the synced
  commits are unchanged.
- **What it answers**: `GET /studio-dependency-map/v1/map?project_id=` --
  a summary from the first README (and a design document's overview), an
  `overview` of the project in a few lines, the repositories (synced or not,
  truncated or not), nodes (`repository`, `service`, `app`, `library`,
  `chart`, `pipeline`, `compose`, and project-wide `ci-definition` and
  `infrastructure`, each with its stack, what building it makes, how it is
  built and deployed, build and deploy files, environments, infrastructure,
  facts and external dependencies) and edges (`contains`, `depends-on`,
  `deployed-by`, `includes`, `uses`, `calls`, each with its `via`, a call
  guessed from a name `inferred`);
  `GET /studio-dependency-map/v1/node?project_id=&id=` -- one node, its edges
  and neighbours. Both are reads in `permissions.reads`: ADR-0086's share
  copies the map through the first (#1214). MCP: `dependency_map`,
  `dependency_map_node`.
- **How**: pure and deterministic (`scan.rs` parses each kind of file,
  `map.rs` links them); no model is asked. The rules are ADR-0088 §2 and its
  Amendment 1. A developer's harness (`local_harness.rs`, an ignored test)
  prints the map of local checkouts from JSON snapshots.
- **The screen**: Project › Dependency map (order 22): the summary and the
  overview, then the architecture diagram (`ArchitectureDiagram.tsx`,
  `model/graph.ts`: a lane per repository and for the shared CI and the
  infrastructure, boxes and links by kind with a legend, pan/zoom/fit,
  filters; libraries, one-off utilities and compose files each collapsed
  into one box a repository; names without their package scope; links
  routed square through the gutters, never across a box; dependencies
  inside a repository drawn for the selected part only; in the shared CI
  lane the definitions that build, release or deploy alone and the checks
  in one box; each part badged with how much infrastructure it uses and
  each infrastructure box saying how many parts use it; a large map drawing
  calls and dependencies only until a part is selected) or, as the second view, the lists: per
  repository what runs, its libraries and what builds and deploys them, then
  what is shared. A node's detail says what building it makes and how it is
  built and deployed, and lists its files, environments, infrastructure and
  relations (calls and called by included).

### 3.19 The Gitea kit

ADR-0090 phase 2. `kits/gitea/`: `kit.json` and the crate `gitea-kit`
(`backend/`), on `studio-kit-ports` and external crates only, like the other
kits' crates (#1201); the Studio backend links it by path. It reaches the
core through three ports: its driver is a source host through the Git-host
driver port (`studio_kit_ports::git_host::GitHostDriver`, registered with
`register_git_host`, which studio-connector answers as one of its own
source hosts, `connectors::plugin::KitGitHost`); what it writes into the
core's catalogue goes through `git_space::SpaceCatalogue`; and whether the
caller is a platform administrator is `org::OrgAuthority::
may_administer_platform`. A base kit in both editions, at organization
level, which an organization administrator may remove for that organization
alone (`organization_removable`). It requires no kit; `vendor-code`
requires it (ADR-0090 §2), so installing Vendor code where it does not apply
is refused with `KIT_REQUIRES_KIT`, and removing it where Vendor code applies
with `KIT_REQUIRED_BY`, as for any `requires` (§3.11).

- **The plugin gear** `gitea-connector-plugin` (`src/plugin/`), registered as
  a `KitGear` of `gitea`: it does not start where the kit is switched off. It
  registers the Gitea driver (`driver.rs`, with its CI half) under
  studio-connector's plugin point, under the plugin id it always had
  (`gitea_kit::INSTANCE_ID`, equal to the core's
  `connectors::gts::GITEA_INSTANCE_ID` by a test there, ADR-0090 §9), and
  starts Git spaces.
- **Git spaces behind a port**: `git_space/` is what a Git space is on Gitea
  (ADR-0087): the ledger row `cf.studio.connector.git_spaces.v1`, the
  `connector.git_space_provision` task, the Gitea admin calls, the seed of
  the installation Git from the deployment's Secret. It is published on the
  ClientHub as `studio_kit_ports::git_space::GitSpaceProvider`. The ledger,
  the installation Git connection, the provisioning token and an
  organization's connection are written through the core's catalogue
  (`SpaceCatalogue`, published by studio-connector's `kit_git.rs`), as
  studio-connector: the connection records, credstore and `url_guard` stay
  the core's (ADR-0090 §1). The core's
  routes (`/studio-connector/v1/git-space*`), MCP tools (`git_space_*`),
  Inbox item and the Connections and Admin screens stay the core's and ask
  that port per call: with no provider, or where the provider's kit does not
  apply to the organization, the status answers `available: false` and a
  request is refused with `KIT_NOT_INSTALLED`. `studio_kit_ports::git::
  GitSpaces` (a company's space, for Vendor code) reads the same port.
- **Gitea Actions**: the kit says which CI it brings, where a project's
  build then starts and what a person reads for it
  (`studio_kit_ports::org::CiKit { ci: "gitea-actions", kit: "gitea",
  build_on: "ci", label: "Gitea Actions" }`), so the organization's `ci`
  setting (`organizations::ci`) names only Studio's own value, `studio`, and
  Organization › Settings shows the label each option comes with; a value no
  linked kit brings is never available, and a stored one reads as `studio`.
- **A source host**: the kit submits its driver's instance id as a
  `studio_kit_ports::connectors::DriverSlot` marked `source_host`, so
  studio-connector looks for the driver and the repository reads take it
  (`connectors::source_driver_ids`) without the core naming its id.
- **What the core still names**, in tests only: the crate
  (`gitea_kit::GiteaDriver` in the address rules' test,
  `GIT_SPACES_METADATA_TYPE` in the gear-held documents' tests).

### 3.20 The delivery kit's folder

Delivery (slug `delivery`, #1201) lives in
`kits/delivery/`: its `kit.json` (compiled in by path), its gear
studio-environments with the Kubernetes connector plugin
(`backend/`, the crate `delivery-kit`) and the Infrastructure screen, `infrastructure-mfe`
(`mfe/`, built and tested with the shell SDK). The same gear and package also
serve the `constructor-research` kit (its Research environments, routes and
the package's second entry, `./researchLifecycle`) and `project-product`
(it reads the infra plans); both name them in their own `kit.json`, and the
gate on Research work is `studio_kit_ports::claims::KitGate`.

The backend is the crate `delivery-kit` in `kits/delivery/backend/` (#1201,
wave 3): it depends on `studio-kit-ports` and external crates only, the
Studio backend links it by path (`Cargo.toml`, `registered_gears.rs`), and
`assembly::core_kit_tests` holds it to that. Its gears' `gear.gdl` name the
crate (`backend/gear.gdl`, `src/plugins/kubernetes/gear.gdl`).

- **What it reaches the core through**, all `studio-kit-ports`:
  composition, tasks, schedules, MCP, metadata types, pagination, route
  claims and the kit gate as before (0.2.0), and now, in the unreleased
  version (0.3.0):
  - `builds`: the build records (`BuildRecords`, `BuildRecord`,
    `BuildOutcome`, moved from `artifact_ingest::port`, which re-exports
    them), and a pipeline's published images, which studio-artifact-ingest
    hands over with `record_published` and the kit answers
    (`PublishedImages`, set with `publish_images_to`);
  - `path`: the delivery path's types (`DeliveryStep`, `StageAction`,
    `ProjectStageDto`, moved from `project_path`). Stages 5-9 stay the
    core's: the kit hands its steps to `DeliveryPath`, which the core's
    studio-organizations answers from the product record and the CI runs.
    The kit registers `ProjectDeliveryStages` and `ProjectDeployments`; the
    core's own status contributor (`organizations::delivery_port`) reads
    them into a project's status, so the status shapes stay the core's;
  - `product`: the description Studio keeps (`ProductDescriptions`: the
    product record, the saved and latest description with the refs a build
    takes, a gear's `config`, the engine's pin) and a file written into the
    project's repository (`ProjectFiles`, moved from `product::port`);
  - `project`: `ProjectRepository` (moved from `project_sources`) and
    `SourceCheckouts`, the project's sources and this server's checkout of
    each, which the kit reads with local `git` (`checkout.rs`, `git.rs`);
  - `connectors::ConnectionCatalog` (find, the caller's own, the ownership
    check, open with the credential) and `git::GitConnections` for a
    clone; the Kubernetes driver is a `ProviderDriver` registered with
    `register_driver`;
  - `registry` and `url_guard`: the registry client (`RegistryAccess`,
    `Oci`, the catalogues, token scopes), moved from `connectors::registry`
    with the URL guard it checks every address with; the core's registry
    driver stays and uses them;
  - `inbox::InboxToolSource` (moved from `user_profile::port`),
    `org::PersonResolver` (moved from `user_profile`), `records::ModelKinds`
    with `client_for` for its documents kept in the model, and
    `records::TenantMover` with `register` for the start-up sweep (moved
    from `model_sweep`).
- **Thin adapters left in the core**, because what is behind them is the
  core's store or parser: `product::port::Descriptions`
  (`ProductDescriptions` over `ProjectProducts` and the description
  parsers), `project_sources::HubSourceCheckouts` (`SourceCheckouts` over
  the recorded sources and `ProjectCheckout`), `connectors::kit_git`'s
  `ServiceCatalog` (`ConnectionCatalog` over the connector service) and
  `organizations::delivery_port` (`DeliveryPath`, and the status part).
- **Copied, not ported**: small pure helpers a port would only wrap -- the
  passport rules a service's `service.gdl` follows (`service_rules.rs`),
  the working-copy commands (`git.rs`), `plural`, `ttl_cache`, the
  `Idempotency-Key` parameter, the `?organization_id=` extractor and
  `organization_of` (`org_scope.rs`, as the Costs kit's), and the test
  PostgreSQL (`test_pg.rs`, behind the `test-support` feature, which the
  Studio backend's dev-dependencies turn on: the kit is tested in the same
  `cargo test` as the core).
- **The Research API client** (`research_api.rs`) moved with the kit. The
  Research connector driver keeps only its sign-in calls; it is the
  Constructor Research kit's since wave 2c of §3.31 (§3.13), and the
  Research emulator test is that kit's `e2e/` crate.
- The routes are behind the installation's trusted-device check
  (`studio_kit_ports::gate::gate_api`), as every kit crate's.

### 3.21 The Costs kit out of the core

Issue #1201 (wave 3 of #1197). `kits/org-costs/`: `kit.json`, the
`studio-usage` gear (`backend/`, the crate `org-costs-kit`) and `costs-mfe`
(`mfe/`, Organization › Costs). The design of the gear itself is
[`studio-usage.md`](studio-usage.md).

- **What stays in the core.** Metering is the metering port's
  (`studio_kit_ports::metering`, re-exported by the core's `crate::metering`):
  studio-llm-proxy (the assistant kit's crate) records every model call and
  studio-session every session window through its `Usage` handle, which looks
  the recorder up on the ClientHub per record and records nothing when no kit
  registered one. The vocabulary (`UsageRecord`, `Payer`, `Source`,
  `TokenCounts`, `Runtime`, `SESSION_ITEM`) and the `UsageRecorder` trait are
  the same port's, so switching Costs off keeps the core starting and its
  gears metering into nothing. The kit declares the `cost.view` and
  `cost.manage` privileges (`studio_kit_ports::access::Privilege`, §3.31),
  so the core offers and seeds them only while it is on; the two metadata
  types in `config/*.yaml` stay core configuration.
- **What the kit uses of the core**, all through `studio-kit-ports` 0.2.0:
  `metering` (the recorder it registers, the `CostMeter` the metrics board
  reads), `overview` (the Spend block, `OverviewBlock`; moved out of
  `organizations::blocks`, which re-exports it), `org` (`ProjectsOf` for the
  organization's tree, `OrgAuthority` for `cost.view` and `cost.manage`),
  `records` (the price list and the budgets kept as domain
  objects through `records::client_for`, their types declared by
  `ModelKinds`), `access::GearHeldMetadata`, `claims::RouteClaims` and
  `composition`. Whether the caller reaches an `?organization_id=` it names,
  and the caller acting there, is the core's proof (`reach`, from 0.3.0;
  ADR-0079 Amendment 3), asked in `org_scope.rs` as the core's `org_scope`
  answers it.
- **Not carried over**: the installation-wide Construct Browser check
  (`studio_session::gate_api`) is not called by the kit crate, as
  vendor-code's is not; the check is a layer every later core gear puts on
  the shared router.

### 3.22 The Reports kit out of the core

Issue #1201 (wave 3 of #1197). `kits/org-reports/`: `kit.json`, the
`studio-reports` gear (`backend/`, the crate `org-reports-kit`) and
`reports-mfe` (`mfe/`, Organization › Reports, built and tested with the
shell SDK). The design of the gear itself is
[`studio-reports.md`](studio-reports.md).

- **What the kit uses of the core**, all through `studio-kit-ports`
  (beyond 0.2.0, the `[Unreleased]` section of its `CHANGELOG.md`):
  - `roadmap`: the components catalogue's roadmap board, `RoadmapCatalog`
    (filled by the catalogue on the ClientHub), `BoardSource` and
    `RoadmapFields`, `unread_boards`, `ComponentValues`, and the pure readings
    `readiness_of` (with `ReferenceReadinessDto` and its parts, one type and
    so one OpenAPI schema name for the catalogue and the report) and
    `group_of`; moved out of `components_catalog`, which re-exports them;
  - `objects`: the organization's domain objects, `OrgObjects` (filled by
    studio-domain-model beside its `DomainObjects`), for the `report-source`
    objects the gear keeps and the plan's units, teams, people and
    memberships it mirrors; `TypeNeed`, `OwnedObject` and `StoredObject`
    moved out of `domain_model::port`;
  - `records::keeps_in_model`: the `storage.sources` setting, noted with the
    core's data places (`records::StoreNotes`);
  - `git::RepositoryFiles`: the plan file read through the organization's
    GitHub connection (filled by studio-connector);
  - `org::AliasResolver` and `org::OrganizationRoster`: the plan's people
    matched to Studio's (moved out of `user_profile`);
  - `gts_inventory`: the report source's GTS documents in the offline
    inventory (moved out of the core's `gts_inventory`, which collects them);
  - `tasks` (the `reports.refresh` task, the queue and the hourly
    `Schedules`), `claims::RouteClaims`, `gate::gate_api` and `composition`,
    there already.
- **Kept in the crate**: `?organization_id=` is resolved by the gear itself
  through account-management (`org_scope.rs`), as the Costs kit does; the
  `Idempotency-Key` rule is the core's, copied as the Specs kit's crate
  copies it; graph-storage's legacy store of report sources is behind the
  crate's `graph` feature, which the Studio backend's `graph` turns on.
- **No MCP tools** are served for reports; the routes are the REST API every
  agent reaches through studio-mcp's API port. Switching the kit off keeps
  the core starting: the gear stands down (`composition::stands_down`).

### 3.23 Wave 4: a platform kit gear beside Studio

Issue #1202 (wave 4 of #1197, step 2 of #1158), under ADR-0077 Amendment 1:
only the platform runs a kit's backend, one shared instance per installation,
installed by a platform administrator. The runtime design is
[`kit-gears-at-runtime.md`](kit-gears-at-runtime.md) (§6 the joined gear, §9
the pilot); this section is what is built, what is missing, what is still to
decide, and the order of the work. (Numbered 3.23 as the next free number on
2026-12-17; a section added meanwhile takes 3.23 and this one moves up.)

**What exists, item by item**

| Wave-4 item | On main | Missing |
|---|---|---|
| Pilot kit in its own repository | The phase function is a crate on the ports, `kits/project-lifecycle/backend` (`project-lifecycle-kit`), mounted on studio-kits through `runtime::KitFunction`; `studio-kit-ports` is tagged (0.3.0, `release-tags.yml`); a kit's repository, `kit-dist` branch and `kit-publish.yml` work for screens (§3.17, `docs/kits-in-their-own-repository.md`); a kit crate can be linked by git tag (`studio-backend/assembly/build/kit_crates.rs`, `composition::LinkedKit`, the commented `[patch."https://github.com/constructorfabric/studio-web"]` in `studio-backend/Cargo.toml`) | An out-of-process entry point and image; remote implementations of the ports the crate reads in process (`runtime::KitObjects`, `ProjectAccess`; `ProjectPhases` is answered on the ClientHub); the kit's own repository; `run_gears` in `kit.json` |
| Install and remove | Platform shelf add, refresh and remove, base install and uninstall, all with MCP tools (`kit_platform_shelf_*`, `kit_base_install`, `kit_base_uninstall`); the run model (studio-tasks, `task_run`, `task_retry`); the Studio range at add, install and load (`KIT_STUDIO_INCOMPATIBLE`, `builtin_outside_studio_range`, `kitStudio.ts`); shared-module ranges at load (`kitShared.ts`); edition checks; dormant and not-installed refusals in the model (`DOMAIN_TYPE_DORMANT`, `DOMAIN_TYPE_NOT_INSTALLED`) and on claims (`KIT_NOT_INSTALLED`) | `run_gears` read and checked; the refusal of a backend in an organization's kit (today `functions` and `services` only classify a kit as `runtime`, `kind.rs`); a deploy run; the host configuration (grpc-hub listens on a Unix socket in every profile, no `gateway_proxy`); MCP tools and Inbox sources on a gear's routes (tools are `&'static` inventory entries, `mcp/mod.rs`; an Inbox `endpoint` must start with `/studio-`, `manifest.rs`) |
| Egress check | `permissions.reads` and `permissions.writes` in `kit.json`, checked against claims and Inbox sources; the installation's API gate as a router layer (`studio_session::gate_api`) | The check itself: a gear's platform-plane identity mapped to its kit and held to its `permissions` on Studio's routes; the NetworkPolicy |
| Upgrade and rollback | A shelf kit is pinned to a `kit-dist` commit; versions a refresh replaces are kept for installations elsewhere | An image digest on the installation, the previous digest kept, a rollback act, the migration rule, signatures (#1159, #1009) |

**Decisions** (1–11 decided as recommended, by ADR-0077 Amendment 2 of
2026-12-17; 5, 7 and 10 changed by Amendment 3 of 2026-12-21, the pilot on
Dev; 12 waits for an ADR of its own)

1. *Pilot slug and gear id.* `run_gears` ids are `kit-<slug>-<name>`; the
   built-in `project-lifecycle` keeps its in-process path for comparison,
   and the one-slug rule refuses a second kit of that slug. Recommended: a
   platform kit `project-lifecycle-phase` whose one gear is
   `kit-project-lifecycle-phase` (the rule becomes `kit-<slug>` for a kit's
   only gear, `kit-<slug>-<name>` otherwise), routes
   `/kit-project-lifecycle-phase/v1/…`.
2. *Where the pilot lives.* Recommended: a public repository of this
   organization, made from the guide's layout, naming `studio-kit-ports` by
   tag. Public means no pull or fetch credential in the first runs.
3. *Who builds the image* (ADR-0077 §4 says Studio, through Gearbox's
   one-gear application). Recommended: the kit's CI, with a reusable
   workflow beside `kit-publish.yml`; `run_gears[].image` carries the digest
   and Studio only pulls. A Studio-side build is needed only for
   organizations' code, which is deferred.
4. *Where images live* (ADR-0077 open question 4). Recommended: ghcr, under
   the publisher's organization, pulled by digest; a cluster registry mirror
   is a deployment's choice, not the kit's.
5. *The person's token before the egress check* (open question 3).
   Recommended: accepted on the stand for the pilot only; the egress check
   is merged before any kit gear runs on Dev or Test. *Superseded*
   (Amendment 3): there is no stand; the egress check merges before the
   pilot gear runs anywhere.
6. *Version coupling* (open question 6). Recommended: a kit gear pins the
   gears-rust versions of the Studio release its `studio` range starts at;
   the range is checked at install and again when the gear registers (a
   label in its registration), and a gear outside it is not routed.
7. *How a gear is deployed.* Recommended: a deployer port in
   studio-environments with two drivers: `kubernetes` (a Helm release by the
   platform's own connection) and `external` (Studio records the desired
   digest and waits for the registration; the stand's compose script reads
   the desired state and starts the container). Studio never runs compose.
   *Changed* (Amendment 3): `kubernetes` first, with the pilot; `external`
   is deferred, and dropped unless a future stand needs it. *Proposed*
   (Amendment 5): `external` stays, for an installation deployed by GitOps
   (step 10).
8. *Which namespace on Dev and Test.* A namespace kept by GitOps prunes a
   release that is not in Git. Recommended: a namespace of its own beside
   Studio's (`<studio>-kits`), outside the GitOps application, named in
   service-discovery's `platform_namespaces` with Studio's.
9. *Rollback across a migration.* A gear's schema migrations are its own
   (`toolkit-db`) and run forward only. Recommended: a gear's migrations are
   expand-only within a kit minor; rollback is offered to a digest of the
   same minor and refused across minors (`KIT_ROLLBACK_ACROSS_MIGRATION`).
10. *The gear's identity on the stand.* `shared_secret` gives every peer
    the same identity, so the egress check cannot tell gears apart there.
    Recommended: enforced with `kube` identities only; on the stand the
    check runs in report mode, unless the toolkit takes a secret per peer
    (a pilot check). *Changed* (Amendment 3): a `kube` identity from the
    start; the check is enforced on Dev, with no report-mode phase.
11. *Ports a kit answers on the ClientHub* (`ProjectPhases`, metering,
    `GitSpaceProvider`). A gear out of process cannot fill them.
    Recommended: not in wave 4; a kit that fills a hub port stays linked
    until the port has a REST projection the core calls through the
    directory. The pilot fills none.
12. *Signatures.* Recommended: cosign with keys the platform lists as
    trusted publishers (works for an installation without internet), one
    scheme for gear images and `kit-dist` bundles (#1159). Needs an ADR of
    its own; until it lands, install by digest is limited to platform
    administrators, which Amendment 1 already requires.

**Step plan.** Each step merges alone and leaves main working. The order
is ADR-0077 Amendment 3's, and the steps keep their numbers: after 0,
steps 1–3 go in parallel; 4 needs 3; 6 needs 1, 2 and 4, and merges
before the pilot gear runs anywhere; 7 needs 6; 5 needs 7 and runs on
Dev; 8 needs 5; 9 needs 8. Step 10 is proposed (Amendment 5) and needs 8.

0. *ADR-0077 Amendment 2* (docs only): decisions 1–11 above, the `run_gears`
   id rule, deployment by the kit's CI image. **Done** (2026-12-17). Acceptance: `check-docs`
   passes; the amendment answers open questions 3, 4 and 6. Touches
   `docs/adr/0077-…`, `kit-gears-at-runtime.md` §6.3–§6.5, §9.
1. *`run_gears` in the manifest.* Read and checked (id rule, routes under
   `/<gear>/v1/`, each MCP tool naming one of its routes, `image` a
   `sha256:` digest, resources); carried by a platform shelf or built-in kit
   only (`KIT_RUN_GEARS_NOT_ALLOWED` on an organization's shelf, and the same
   refusal for an organization's kit with `functions` of kind `wasm` or with
   `services`). Acceptance: manifest and shelf tests; `kits_describe` shows
   the gears. Touches `kit_registry/manifest.rs`, `shelf.rs`, `kind.rs`,
   `kit_gdl.rs`, the errors catalogue. MCP: `kit_shelf_add` and
   `kit_platform_shelf_preview` answer the refusal and the parsed section.
   **Done** (2026-12-21): `run_gears` is read and checked as §3.9 says
   (`manifest.rs`, `check_run_gears`); an organization's shelf refuses a
   kit with code of its own to run (`KIT_RUN_GEARS_NOT_ALLOWED`, `shelf.rs`,
   on preview, add and refresh), and the platform shelf a gear another kit
   runs (`KIT_GEAR_TAKEN`). `kits_describe`, the shelves and both previews
   answer `contents.run_gears` (`KitRunGearDto`, an additive field); the
   kit's `kind` is `runtime`; the rendered `kit.gdl` writes
   `run_gears = [kit_gear(…)]`. The passport `kit.gdl` (`kit_gdl.rs`) is
   unchanged: it carries no sections, and its reader is the ports crate's.
   Nothing deploys a gear yet (steps 5 and 7).
2. *The host profile.* A configuration overlay `kit-gears`: grpc-hub on TCP
   with platform-plane auth enforced, service-discovery limited to the
   namespaces of decision 8, `gateway_proxy` on; a start-time check that
   refuses a TCP listener without enforced auth; the chart's values carry
   the overlay for Dev and Test. The pilot check of one `listen_addr`
   for in-process gears and remote ones is settled here. Acceptance: the
   backend image digest is unchanged; with the overlay, a registration under
   another gear's name is refused; without it, nothing listens on TCP.
   Touches `studio-backend/config/`, the chart's values. MCP: `kit_gears`
   (new, read-only) answers `host: off` or the directory's instances with
   `reported_state`.

   **Implemented** (2026-12-21), off everywhere. The overlay is
   `studio-backend/config/overlays/kit-gears.yaml`, laid over the profile by
   `--overlay kit-gears` (`src/config_overlay.rs`: gear sections only,
   mappings merge, lists and scalars replace, after `APP__`). grpc-hub
   listens on `0.0.0.0:<port>` and advertises the backend Service's name;
   `internal_auth` is `kube` with `verify.audiences`, enforcement
   `required`; service-discovery's `platform_namespaces` are Studio's
   namespace and `<studio>-kits`, `trusted_registrars` empty; the gateway's
   `gateway_proxy` polls the directory over loopback with the backend's own
   projected token. The start-time check (`src/kit_gears_host.rs`, before
   any gear starts) refuses any TCP listener, loopback included, without
   `kube` auth with audiences, `required` enforcement, no exempt methods,
   no `allow_unauthenticated_tcp`, named `platform_namespaces` and no
   trusted registrars. The chart's `backend.kitGears` (`enabled`,
   `namespace`, `grpcPort`, `audience`, `tokenReview.createBinding`) adds
   the flag, the overlay's variables, a `grpc` port on the Pod and Service
   and the projected token, and refuses a second replica or an autoscaler
   (the directory is in one replica's memory); the `system:auth-delegator`
   binding a TokenReview needs is applied by an administrator
   (`deploy/README.md`). `GET /studio-kits/v1/kit-gears` and MCP
   `kit_gears` answer the host and the kit gears' instances.

   *One `listen_addr`: settled, one is enough.* grpc-hub has one listener,
   and no in-process gear dials it: they reach each other through the
   ClientHub and the in-process directory client, and the host's REST
   advertisement goes through the same client. With the overlay the only
   in-process caller is the gateway's proxy polling the directory (every
   5 s, loopback TCP, its own token). A gear the host advertises carries no
   OpenAPI hash, so the proxy does not route to Studio's own gears. The
   Unix socket is not needed, and the risk below does not occur.

   *Proved by tests* (`kit_gears_host.rs`, `config_overlay.rs`): every
   profile alone keeps the directory off TCP; the k8s profile with the
   overlay passes the check, its sections read as grpc-hub 0.5.5 and
   api-gateway 0.7.7 read them, and service-discovery 0.4.5's own
   registration rule refuses another gear's name and another namespace;
   the chart renders off by default for Dev and Test and refuses the
   multi-replica cases. The overlay is configuration in the image, so the
   digest does not change. *Only a deployment shows*: the TokenReview of a
   real token and a token-less or misnamed registration refused end to
   end; the proxy routing a kit gear; reachability from `<studio>-kits`
   (NetworkPolicy, step 7).

   *Before Dev can turn it on (step 7)*: `kube` auth needs the `k8s-auth`
   feature of grpc-hub and api-gateway, which Studio's build does not
   enable; without it both refuse to start with the overlay, so the host
   fails closed. Enabling it is one image change: `cf-gears-toolkit-k8s-auth`
   turns on `k8s-openapi`'s `latest` API version, and Studio pins `v1_32`
   (`studio-backend` and `kits/delivery`), which `k8s-openapi` refuses to
   build together. Studio moves to the version `latest` names, or the
   platform crate stops choosing one.
3. *Ports for a gear out of process.* `studio-kit-ports` 0.3.0, feature
   `remote`: REST implementations of `KitObjects` and `ProjectAccess`, an
   HTTP client that sends the caller's token and the gear's platform-plane
   token, and `oop::run` (the toolkit's out-of-process start with
   authn-resolver linked). studio-kits gets the REST routes those
   implementations call, if any is missing. Acceptance: the pilot crate's
   tests pass against both implementations; the in-process path is
   unchanged; CI cuts `studio-kit-ports-v0.3.0`. Touches
   `crates/studio-kit-ports`, `kit_registry/rest.rs`, the crate's
   `CHANGELOG.md`. MCP: nothing new (ports only).

   **Implemented** (2026-12-21). Released by the owner on 2026-12-22: the
   CHANGELOG's 0.3.0 is no longer marked `not yet tagged`, so CI cuts
   `studio-kit-ports-v0.3.0` on the merge to main. The proof and
   credential design is ADR-0077 Amendment 4.
   - *Routes.* `runtime_api` (no feature) holds both sides of the wire: the
     routes studio-kits serves under `/studio-kits/v1/kit-runtime/`
     (`reach`, `scope`, `project-object` GET/PUT, `objects` GET/PUT/DELETE,
     `projects`), their DTOs (`KitRuntime*Dto`), the gear's header
     `x-studio-kit-gear-token`, and the gear check `KitGearCheck`.
     studio-kits mounts them in `kit_registry/rest.rs` over the ports a
     kit function has in process (`PortObjects`, `PortAccess`). Each route
     proves the caller reaches the tenant (404), holds `kit` to the calling
     gear's (403), and acts as the caller. Studio's gear check refuses
     every call (`KIT_GEAR_UNVERIFIED`) until step 6 maps a verified
     `kube` token to its kit. The routes are for kit gears, not agents, so
     they have no MCP tool.
   - *Feature `remote`.* `remote::{StudioApi, RemoteAccess, RemoteObjects,
     RemoteConfig, GearTokenSource, refused, host}` and `oop::{run,
     Options}`. The client sends the caller's token and the gear's
     platform-plane token, which it reads from the projected file
     (`/var/run/secrets/studio/platform-plane/token`) or a variable, so the
     crate does not link `k8s-auth`. Studio's answers map back to the
     port's refusals: `DOMAIN_EDIT_REQUIRED` and `KIT_NOT_INSTALLED` stay
     variants; anything else is answered as Studio answered it; no answer
     is 503. `oop::run` takes the gear's voucher, then starts the toolkit's
     `run_oop_with_composition` with authn-resolver and its OIDC plugin
     linked, and puts the remote ports on the ClientHub.
   - *Tests.* The ports crate tests the routes and the remote ports against
     each other, over fakes (`runtime_api_tests.rs`, `remote_tests.rs`).
     `project-lifecycle-kit` runs its phase scenarios over both
     implementations; the REST half is behind its feature `remote-tests`.
     studio-backend is no workspace and cannot pass a feature to a path
     dependency, so its dev-dependencies turn on `remote` and
     `remote-tests`, and both crates are tested in the same `cargo test` as
     cf-studio-backend (CI's Test step, the gate's test step).
   - *Still blocked by `k8s-auth` (step 2):* verifying a gear's `kube` token,
     in grpc-hub, the gateway, and Studio's gear check (step 6). A gear's
     own `oop_http.internal_auth: kube` needs its binary to enable
     `cf-gears-toolkit`'s `k8s-auth`, which `studio-kit-ports` does not.
4. *The pilot repository.* The kit `project-lifecycle-phase`: `kit.json`
   with `run_gears`, the gear binary built from `project-lifecycle-kit`'s
   phase logic on ports 0.3.0, its `gts_publication`, an image workflow
   pushing by digest to ghcr, and its `kit-dist` branch. Acceptance: the
   kit's CI builds and pushes the image by digest and its tests pass
   there (the phase routes answer as the in-process ones do,
   `NO_SUCH_TRANSITION`, the PDP's 403); `kit_platform_shelf_preview` reads
   its `kit.json`. *Proposed* (Amendment 5): the pilot is built on the next
   ports release instead, whose `oop::run` has the schema check, and its
   tests show that the image does not start on a database that a later minor
   migrated (`KIT_ROLLBACK_ACROSS_MIGRATION`). The gear runs beside Studio only after step 6, first on
   Dev in step 7. The repository is created at the owner's call (decision
   2). Touches the new
   repository; in this one, `docs/kits-in-their-own-repository.md` (a kit
   with a gear). MCP: `kit_platform_shelf_preview` reads it.
5. *Install and remove a platform kit gear.* A platform shelf add or base
   install of a kit with `run_gears` starts the run `kit_gear.deploy`
   (decision 7's deployer, its `kubernetes` driver from step 7), waits for
   `reported_state = ready`, then turns the kit's contributions on;
   uninstall stops the gear once no organization has the kit and keeps its
   database until `kit_gear_purge`. MCP tools for a gear's routes come from
   `run_gears[].mcp_tools` with schemas from the gear's OpenAPI (an owned
   tool registry beside the inventory's); an Inbox `endpoint` may name a
   `GET /kit-…/v1/…` route the kit's `permissions.reads` lists. Acceptance:
   ADR-0077's confirmation list on Dev (routes, no answer without a
   token, MCP and Inbox through Studio, the type in types-registry, 503 then
   recovery after a kill, routes gone within one proxy sync, p95 overhead
   under 10 ms), with the backend's digest the same throughout. Touches
   `kit_registry/` (install, `mcp.rs`, `inbox.rs`, `manifest.rs`),
   `mcp/mod.rs`.
   MCP: `kit_platform_shelf_add`, `kit_base_install`, `kit_base_uninstall`
   as today, plus `kit_gears`, `kit_gear_log`, `kit_gear_purge`; the run in
   `task_*`.
6. *The kit egress check.* A layer on Studio's shared router: a request
   carrying a gear's platform-plane token is mapped to its kit and refused
   (`KIT_EGRESS_DENIED`, 403) on any route the kit's approved `permissions`
   do not list; a request from the gear's address without its token is
   refused too. Acceptance: the layer's tests: a call carrying a kit gear's
   `kube` identity to a route its kit's `permissions` list passes, to
   another route is refused, and so is a call from its address without the
   token; enforced from the start, with no report mode (Amendment 3). It
   merges before the pilot gear runs anywhere; the pilot's own calls are
   proved on Dev in step 7. Touches a new `kit_registry/egress.rs`,
   the router assembly, `studio-kit-ports` `remote` (the token on every
   call). MCP: `kit_gears` reports each gear's last refusals.
7. *Dev (then Test): `kube` auth and the `kubernetes` deployer.* `kube`
   platform-plane auth, the deployer port with its `kubernetes` driver
   (decision 7), the gear chart (Deployment, service account named after
   the gear, NetworkPolicy allowing the gateway, the directory, Postgres and
   DNS only, limits, a database and role of its own), deployed into the
   `<studio>-kits` namespace of decision 8. Acceptance: on Dev, the
   deployer runs the pilot's digest there, the gear registers under its own
   name with its `kube` identity (another name is refused), and the egress
   check holds it to its kit's `permissions`; the deployer's rights are
   listed in the chart and checked by a test. Touches `deploy/` (chart,
   RBAC), the environments gear, `kits/delivery/backend/src/` (the deployer
   port), `studio-delivery.yml` only for the overlay switch. MCP:
   `kit_gears`; the deploy run in `task_*`.
8. *Upgrade and rollback.* The installation records the gear's digest and
   keeps the previous ones; a platform shelf refresh to a `kit-dist` commit
   with a new digest is an upgrade (a rolling update, contributions switched
   once the new instance is ready); a rollback redeploys the previous digest
   under decision 9's rule. The same record rolls a platform kit's screens
   back to the previous commit. Acceptance: upgrade, rollback, and a refused
   rollback across a minor, each on Dev, with the kit's routes answering
   throughout. Touches `kit_registry/shelf.rs`, `installed.rs`, the deploy
   run. MCP: `kit_platform_shelf_refresh` (upgrade), new
   `kit_platform_shelf_rollback`.
9. *Signatures.* The ADR of decision 12 first; then a gear image and a
   `kit-dist` commit verified against the platform's trusted publishers
   before install, upgrade and rollback (`KIT_SIGNATURE_INVALID`), and the
   publisher shown in the catalogue. Acceptance: an unsigned or foreign
   digest is refused; a signed one installs. Touches `kit_registry/`,
   `kit-publish.yml` and the image workflow (signing). MCP: the refusal on
   the install tools; `kits_describe` shows the publisher and signature.
   Closes the trust half of #1159 and #1009.
10. *The `external` deployer* (proposed, ADR-0077 Amendment 5). The deployer
    port's second driver, chosen by the deployment's configuration: the run
    `kit_gear.deploy` records the desired digest in the gear's installation
    record and ends, since no run can wait for a person
    (`cpt-studio-constraint-tasks-hand-over`). The record waits: a schedule
    compares it with the directory's registrations, and switches the
    contributions on once an instance is `ready` at the desired digest. It
    writes only to the version of the record it read, so an uninstall is not
    undone by a pass under way. The gear's registration carries the digest
    its chart gave it, from the same value that names the image; an instance
    with another digest switches no contribution on, though the gateway still
    routes to it. The operator creates the database and the Secret, which the
    chart takes by name. Uninstall also removes the gear's registrations, and
    the directory refuses new ones of a gear no record asks for (a change in
    service-discovery, for both drivers). The directory answers when it last
    refused each gear, and the schedule writes `silent, removal not
    confirmed` in the record once ten minutes have passed without an attempt, counted from the uninstall or
    the directory's start, whichever is later. The schema check the gear
    needs is already in it (step 4). The deployment may name another registry and repository for the image, with either
    driver. The gear chart is published with a Studio release.
    Acceptance: with `external`, Studio's service account has no right to
    create a release; install, upgrade and rollback each complete once the
    chart is applied by hand and the gear is registered, `ready`, at the
    desired digest, a day after the request as well as a minute after it,
    with no run left open or dead-lettered; uninstall switches the
    contributions off at once, the gear's routes are gone within one proxy
    sync and stay gone while its pod still runs, with the record at `waiting
    for removal`, and the record becomes `silent, removal not confirmed`
    within fifteen minutes of the release being removed by hand or of the
    directory's last start, whichever is later; a reinstall brings them back without a
    restart; on a first install a wrong digest leaves the contributions off,
    and on an upgrade they stay on while the replaced instance is ready and
    go off when only the wrong digest is left; in both cases the instance's
    REST routes still answer and `kit_gears` shows both digests; an image copied by digest to another registry is
    accepted; a digest of an earlier minor applied by hand does not start,
    and one of the same minor does; no secret's value is in the chart's
    values or in Studio.
    Touches the deployer port in `kits/delivery/backend/src/`,
    `kit_registry/` (the record, the schedule), `deploy/` (the chart's
    publishing and values). MCP: `kit_gears`
    answers the desired and the reported digest, the Secret the gear needs,
    and what waits for the operator; the run in `task_*`.

Platform › Kits shows each gear's state, digest and log after steps 5 and 8,
through the same routes the tools call; no step has a screen without a tool.

**Risks**

- *The platform evidence is old.* `kit-gears-at-runtime.md` §2 was read at
  gears-rust `36e51d81` against toolkit 0.13.1; Studio now pins 0.16.0.
  Step 2 re-reads the rows it relies on (proxy, registration auth,
  `oop_serve`) before building on them. Re-read for the proxy and
  registration auth (api-gateway 0.7.7, service-discovery 0.4.5, grpc-hub
  0.5.5): they hold, with the `k8s-auth` gap step 2 records.
- *One `listen_addr`.* If grpc-hub cannot keep the Unix socket for the
  in-process gears while serving TCP, every in-process call moves to TCP
  with platform auth: a latency and configuration change for the whole
  backend, found in step 2. Settled in step 2: in-process gears do not
  call grpc-hub, so nothing moves.
- *A shared instance sees every organization.* Its tenant isolation is its
  own code and the PDP's; until step 6 it can call any Studio route as the
  person.
- *Availability.* A killed gear is routed for up to a lease (30 s + 30 s
  grace); the gateway's fixed 30 s timeout bounds every proxied call.
- *Deployer rights in Studio's cluster.* Deploying from Studio into its own
  cluster widens the deployer's service account (the session Role's RBAC
  needed a fix in #1243); decision 8's separate namespace keeps the grant
  narrow.
- *Two meanings of "switched on".* `vendor.studio.kits` switches linked
  kits; it does not start or stop a gear. Installing and uninstalling a
  platform kit does, and the docs say so where both appear.
- *Hub ports.* Most built-in kits fill a ClientHub port; moving them out of
  process waits on decision 11, so wave 4 proves the mechanism on one gear
  rather than moving kits.
- *A gear per kit is operations*: a pod, a database and a registry pull
  each, and a platform release bump rebuilds every gear (decision 6).

### 3.24 Whose each portal MFE is

Issue #1201. Every package left in `studio-frontend/src-app/mfe_packages/`,
by the kit whose `kit.json` screen names it (the builtin ones are
`kits/<slug>/kit.json`). A kit's MFE
moves to `kits/<slug>/mfe` once its kit has a folder there and the package
reaches only the shell SDK.

A kit has one MFE package, `mfe/`, as a kit in its own repository does. Two
cases make more:

- *A kit that came with two whole packages* keeps both: the second sits
  beside the first as `kits/<slug>/mfe-<part>/`. Merging them would move one
  package's entries under the other's remote, against the naming its GTS ids
  follow (`…~constructor_studio.<name>.mfe.<entry>.v1` is
  `@constructor-studio/<name>-mfe`, which a kit's page reads its screen
  pictures by), and its `kit.json` screens would name another package. Kept
  apart, the package name, its remote (`/mfes/<name>/`), its `mfe.json` and
  the screens that name it stay as they were. `scripts/lib/kits-layout.mjs`
  and `kits_layout.rs` read `mfe-<part>` beside `mfe`; the workspaces, the
  kits' ESLint config and dependency-cruiser follow.
- *A screen carved out of a package another kit or the core keeps* joins its
  kit's `mfe/`: it needs a new entry either way, so it takes one named for
  that package, and keeps its extension's id.

Moved in wave 3, beside the earlier `costs-mfe`, `reports-mfe` and
`infrastructure-mfe`:

- `document-types-mfe` (`project-specs`), `project-templates-mfe`
  (`project-lifecycle`), `space-mfe` (`ide`), `assistant-mfe` (`assistant`);
- `tests-mfe` (`kits/project-tests/mfe`) and `api-docs-mfe`
  (`kits/studio-api-docs/mfe`), each with its kit's `kit.json`;
- `domain-model-mfe` and `issues-mfe` (`kits/project-domain-model/mfe` and
  `mfe-issues`), with the kit's `kit.json`;
- `releases-mfe` (`kits/delivery/mfe-releases`);
- `activity-mfe`'s Timeline and the Overview's phase, `project-lifecycle`'s,
  carved into `kits/project-lifecycle/mfe` (`project-templates-mfe`) as
  entries `timeline` and `overview_phase`; their extensions keep their ids;
- the rest of `activity-mfe` (`kits/project-git/mfe`): Activity and the
  Overview's path, languages and recent activity, all `project-git`'s;
- `product-mfe` (`kits/project-product/mfe`), beside the kit's crate;
- `product-mfe`'s second entry, `gears-matcher`'s Gear match and Gears
  matcher, carved into that kit's own `kits/gears-matcher/mfe`
  (`gears-matcher-mfe`) as its entry `main`; the extensions keep their ids.
  The client of how a product is assembled and of the gear matches, which
  the Product page reads too, moved to `mfe-shared`, and in wave 6a on to
  the kit's shared package
  (`@constructor-studio/project-product-shared/assembly`); the few helpers and the
  starter-gear dialog both kits draw are copies, each marked as one;
- `components-mfe` (`kits/components/mfe`), beside the kit's crate: the
  catalogue's platform and organization screens;
- `projects-mfe`'s Specs tab, `project-specs`'s, carved into
  `kits/project-specs/mfe` (`document-types-mfe`) as the entry `specs`; its
  extension keeps its id, its route and the `specs` section. What the frame
  shared with it moved to `mfe-shared` first (the artifact sync, Upload
  documents, the Sources-to-Specs hand-off, the shared reads), so the tab's
  realm registers its own slices and those engines on a scope its root sets,
  and the frame opens it through the shell (`screen.open`, an overlay by its
  id) without naming the kit;
- `projects-mfe`'s Artifacts tab, `project-git`'s, carved into
  `kits/project-git/mfe` (`activity-mfe`) as the entry `artifacts`, on an
  app of its own (`artifactsInit.ts`): its realm registers mfe-shared's
  artifact sync and Upload documents on a scope its root sets, the
  organization included, so a platform administrator's syncs in another
  organization are found. Its extension keeps its id, its route, its order
  and the `artifacts` section. Why a sync did not come through is the sync
  engine's own dictionary now (mfe-shared `artifacts/sync/i18n`), read by
  the frame's Sources and the tab alike. The frame stops naming both tabs:
  its nav sections are Overview, Sources and Settings, and where it used to
  land on Artifacts (a project's first import, from Overview) and to open it
  (Sources' uploaded documents) it opens the project tab whose kit claims
  the moment in its manifest, `presentation.landing` (`first-import`,
  `uploads`), which the shell publishes in `AvailableScreens.tabs`
  (`ShellTab.landing`). With the kit off no tab claims it, and the frame
  stays where it is. A kit claims the names a project's status gives its tab the
  same way (`presentation.holds`: the IDE's tab holds `ide`, the open
  questions' tab `findings`), and the Overview and the path strip open the
  tab that answers a name (mfe-shared `projectTabRoute`): a claimed name,
  else the tab's name in the model, else its route's last segment.

A kit with no screen and no gear left in the core moves its manifest alone:
`gears-project` (the Gears project type, a model and its project creation)
is `kits/gears-project/kit.json`. `components` and `project-product` moved
theirs with their gears (`kits/components`; `kits/project-product`, §3.30).
No manifest stays in `studio-backend/src/kit_registry/builtin/`: the last,
`quotas`, moved with its gear, studio-quotas, to `kits/quotas` (`kit.json`
and the crate `quotas-kit` in `backend/`). The core keeps the admission port
it fills (`studio_kit_ports::admission`, re-exported by the core's
`admission`): studio-session asks only the port, on the core's proof of the
organization, and without the kit everything is admitted (ADR-0085).

A kit's frontend code that is no MFE is a package of its own beside its
MFEs (wave 6a), an npm workspace that `scripts/lib/kits-layout.mjs`
(`listKitLibraries`) lists for the type-checks and the pins:

- `kits/<slug>/shell` (`@constructor-studio/<slug>-shell`): the kit's part
  in the shell, `src/index.ts`, which the shell runs at start by the pattern
  `kits/*/shell/src/index.ts` (`src-app/app/main.tsx`) to fill its ports. The
  ports' types are the shell SDK's (`@constructor-studio/shell-sdk/ports`):
  `editor.connect`, `editor.url`, `editor.cloneStatus`, `desktop.openFile`.
  The ide kit's and project-git's are there; the ide kit's also holds the
  IDE's theme token generator (`scripts/`, `npm run generate:ide-theme`).
- `kits/<slug>/shared` (`@constructor-studio/<slug>-shared`): the kit's code
  that other packages import, out of mfe-shared: project-specs' documents
  client and Upload documents, project-product's assembly client,
  project-git's builds model, the components kit's component type, the
  assistant's model keys. A kit's MFE imports another kit's only when its
  `kit.json` requires that kit, and the core imports none
  (`src-app/app/kitImports.test.ts`); what does today is a class B line of
  its list (the project frame's Sources and Upload documents; Profile's
  model keys; the domain model's builds on a key; the Artifacts tab's
  uploads; the inventory's component glyph).

| Package | Whose | Why it has not moved |
|---|---|---|
| `projects-mfe` | core | the project screens' frame: the projects list, New project and New workspace, Connect source, and a project's Overview, Sources and Settings. It hosts no kit's tab: Specs and Artifacts are carved out (above) |
| `admin-mfe`, `organization-mfe`, `people-mfe`, `team-mfe`, `kits-mfe`, `search-mfe`, `connections-mfe` | core | platform and organization screens |
| `shared` (`mfe-shared`), `shell-sdk` | core | the SDK a kit MFE builds on |
| `_blank-mfe`, `_iframe-fixture` | core | the scaffold and a test fixture |

### 3.25 An edition's kit set

Issue #1222 (under #1197). An edition is a set of kits. Until 2026-12-17 three
places said which: each built-in kit's `kit.json` (`editions`, `opt_in`), the
Helm values (`enabled: all` in the edition's overlay), and the first slice's
`required_kits`. The product decision (option B): **an edition's file is the
single source of its kit set.** Glasshouse's protection (the guardrail on the
vendor's code and the audit of every model conversation, through
`assistant`'s request hook, `docs/glasshouse-plan.md`) is kit work, so the
file also names the kits the edition cannot run without.

**The file.** `studio-backend/editions/<edition>.json`, compiled in like a
built-in `kit.json`, one per edition of `composition::EDITIONS`:

```json
{
  "edition": "glasshouse",
  "kits": {
    "required": [
      { "slug": "assistant", "version": "^0.1",
        "reason": "Glasshouse guards the vendor's code in prompts and audits every model conversation through the assistant's request hook." }
    ],
    "default":  ["delivery", "dependency-map", "gitea", "ide", "org-costs",
                 "project-domain-model", "project-git", "project-specs", "project-tests"],
    "optional": ["spec-graph", "vendor-code"]
  }
}
```

| Level | Runs | Base kit of every organization | A deployment may switch it off | An organization may remove it |
|---|---|---|---|---|
| `required` | always | yes | no: the boot stops | no (`KIT_REQUIRED_BY_EDITION`) |
| `default` | yes | yes | yes (`disabled`) | where its `kit.json` says `organization_removable` (ADR-0074) |
| `optional` | yes | no: installed only where somebody asks (ADR-0068 §7; was `opt_in`) | yes (`disabled`) | its own installation, as any kit |

- A built-in kit no level lists is **not part of the edition**: it does not
  run, and the catalogue says `available_in_deployment: false`.
- `version` (required kits only) is a semver range in Cargo's syntax held
  against the kit's own `kit.json` `version`; `reason` is the sentence a
  refusal and a screen show.
- Read and checked once (`composition_editions.rs`); each of these stops the
  build's tests and the boot: an unknown field (the first slice's
  `required_kits` among them), an edition the build does not know, a file
  named for another edition, a slug listed twice (on one level or two), a
  slug no built-in kit has, a kit whose `requires` names a kit the edition
  does not list, a required kit whose `requires` names one that is not
  required too (a deployment could switch it off), a range that does not
  read or does not admit the kit's version.
- The resolved sets did not change when the file took them over:
  `editions/fixtures/kit-sets-before-edition-files.json` holds each
  edition's kits by level as computed from the old `kit.json` values, and
  `every_edition_has_the_kits_it_had_before_its_file_owned_them` holds the
  files to it. A change to an edition's kits changes the fixture in the same
  review.

**What moved out of `kit.json`.** `editions` and `opt_in` are gone from every
built-in kit of this repository (`no_built_in_kit_says_its_editions_or_that_it_is_opt_in`).
The manifest still reads them, for two reasons: a kit crate linked at a tag
(#1200) may have been built before, and a **shelf kit** (loaded at run time,
listed by no edition's file) keeps `editions` as its only filter
(`KIT_NOT_IN_EDITION`, #1157, unchanged). For a built-in kit both are
deprecated: read, not heeded, and the start logs a warning naming the kit
and the fields (`composition::legacy_kit_fields`). The core still names no
kit: the slugs are data.

*Why not in `kit.json`*: a kit could make itself part of an edition, or
impossible to remove, and a kit crate linked by tag would decide that for
the installation. *Why not in Helm values*: a deployment could add a kit to
an edition or drop a requirement. Changing an edition's kits is a Studio
release, reviewed in one file with the edition.

**What a deployment still says** (`vendor.studio.kits`, `composition.rs`):

- `edition` (`STUDIO_EDITION`, Helm `backend.kits.edition`): which file. A
  Helm edition overlay (`deploy/helm/editions/glasshouse.yaml`) sets only
  this; `enabled: all` left it (the rendered `STUDIO_KITS_*` did not change:
  it was the default).
- `disabled` (`STUDIO_KITS_DISABLED`): `default` or `optional` kits switched
  off; a `required` one stops the boot, naming it. A slug no kit has stops
  it too; a kit outside the edition changes nothing.
- `enabled` (`STUDIO_KITS_ENABLED`): kept, narrowed. `all` (the default),
  `none` (only where the edition requires nothing), or a list of the
  edition's own kits; a slug outside the edition stops the boot ("add it to
  the edition's file"). Kept because a deployment that runs fewer kits than
  its edition (a first rollout, `docs/glasshouse/test-rollout.md`) is still
  meaningful; what went is adding a kit of another edition.

**At install.** A required or default kit is a base kit by default, so it
applies to every organization from the first start; an optional kit applies
nowhere until installed (`service::is_opt_in_builtin` reads the level). A
kit outside the deployment's edition keeps what the editions that list it
say (opt-in unless one lists it as required or default), so installation
records read as they did. Recommended, still open: a required kit an old
root document lists in `removed_builtin` is put back by the gear at start,
audited as `kit.installed`; until then the screens show it removed and the
protected routes fail closed through the request hook's own rule (#1223).

**At remove.** Refused while the deployment runs the edition, with a
`failed_precondition` of kind `KIT_REQUIRED_BY_EDITION`, one violation whose
subject is the edition and whose description names the kit and the reason.
Nothing is removed.

| Act | Refused |
|---|---|
| `DELETE /base-kits/{kit_slug}` (`kit_base_uninstall`) | always, for a required kit |
| `DELETE /organization-kits/{kit_slug}` (`kit_organization_uninstall`) | when the uninstall would leave the kit not applying to the organization: a required kit that is also `organization_removable`. Removing the organization's own record of a kit that stays a base kit is allowed. A non-removable base kit keeps its `BASE_KIT` refusal. |
| `DELETE /platform-shelf/{kit_slug}` | not reachable yet: an edition lists built-in kits only |
| `vendor.studio.kits` (`disabled` naming it, an `enabled` list without it, `none`) | the boot stops, naming the kit and the edition |

The check sits in the installer's uninstall check (`requires.rs`), so REST,
MCP (which calls REST) and the screens get the same answer.

**At load.** The composition (`composition::configure`) refuses to start an
edition whose required kit does not run: switched off by the setting, or a
linked kit crate built for another Studio (`studio` range, dormant). A boot
failure rather than not-ready: a running Glasshouse without its protection
kit is what must not happen, and the deploy job (`helm --wait`) sees the
failure at once.

**The read.** `GET /studio-kits/v1/edition` (any signed-in user,
`kit_registry/edition.rs`) and the MCP tool `kits_edition` (the same route):

```json
{ "edition": "glasshouse", "levels": ["required", "default", "optional"], "total": 12,
  "kits": [ { "slug": "assistant", "name": "Assistant", "level": "required",
              "reason": "…", "version_range": "^0.1", "version": "0.1.0", "runs": true },
            { "slug": "org-costs", "level": "default", "runs": false, … } ] }
```

Every kit the file lists, strongest level first, the file's order within a
level; `runs` is `composition::kit_on` (false for a kit the deployment
switched off). `KitDto` (`kits_catalog`, `kits_describe`) and
`InstalledKitDto` (`kits_installed`) keep `required_by_edition`.

**The screens.** Platform, Organization and Project › Kits read the edition
once and put a level badge on each built-in kit of it: "Required" (the
reason as its title), "Default", "Optional". A required base kit's remove
button is disabled with the reason; Organization › Kits offers no remove
for it. Shelf kits carry no level. Against a backend without the read, the
"Required by <edition>" badge from `required_by_edition` stays.

**Open questions, with the recommended answers**

1. *Version ranges.* Allowed, optional, required kits only. A built-in kit is
   built with Studio, so its range is a test, not a run-time check; it
   becomes one once a platform shelf kit can be required.
2. *Refuse or auto-install a missing required kit.* Refuse removal; restore a
   built-in one at start; never install on an organization's behalf.
3. *Can a platform administrator override it?* No. Running Glasshouse
   without its protection means deploying `studio`, or a Studio release that
   changes the file.
4. *Which kits Glasshouse requires now.* `assistant`; `audit` and the
   guardrail kit join once they exist. `vendor-code` is optional by design
   (an organization picks its project types).
5. *A platform shelf kit in an edition.* Not yet: the file names built-in
   kits only. When the protection kit becomes a kit gear (§3.23), a required
   slug may name a platform shelf kit installed from
   `STUDIO_KIT_PLATFORM_SOURCES`, with the range checked at shelf add and
   refresh and `kit_platform_shelf_remove` refused with the same kind.

**Steps**

1. *Required kits* (done, first slice): the remove refusal, the boot
   refusal, `required_by_edition`, the badge.
2. *The edition's kit set* (done, this slice): the file's three levels;
   `editions` and `opt_in` out of the built-in `kit.json`s (deprecated for a
   linked kit); the composition and the opt-in rule read the file; Helm
   overlays select the edition only; the regression fixture; `GET
   /studio-kits/v1/edition`, `kits_edition`, the level badge; ADR-0079
   Amendment 2.
3. *Restore at start*: the gear puts a required built-in kit back into the
   root document at start.
4. *A platform shelf kit in an edition* (question 5).

### 3.26 The audit kit and the core's audit guarantee

[ADR-0092](../adr/0092-the-core-guarantees-the-audit-and-the-audit-kit-keeps-it.md)
(accepted), for the Glasshouse plan's A5 and WP10 (`docs/glasshouse-plan.md`):
"an append-only trail of actions and AI conversations per company; SIEM
export", viewing in P2. D1 (the split) was decided on 2026-12-17; D2 to D17
were approved by the owner one by one on 2026-12-17, as ADR-0077 Amendment 2
recorded §3.23's. This section is what exists, the decisions in one line each, the
event, the coverage inventory, the order of the work and its risks. The
reasons and the alternatives are in the ADR. (Numbered 3.26 as the next free
number on 2026-12-17; the Spec mapping kit's section, written meanwhile, is
§3.27.)

**What exists, part by part**

| Part | On 2026-12-17 | Missing |
|---|---|---|
| The port | `AuditEvent` and `AuditRecorder` in `studio-kit-ports` 0.2.0 (`audit.rs`) | `id`, `outcome`, `channel`, `correlation`, `parties`, `schema` (D3); the catalogue (D4); `Transcripts` (D11) |
| The handle | the core's `Audit` (`src/audit.rs`): `record` returns the recorder's error, `note` logs it; with no recorder nothing is kept and the call succeeds | one handle in the ports crate for core and kits; write-ahead for gated actions; the buffer; the request's facts (D6) |
| Writers | four gears, 18 routes (inventory below); every one writes after the change and goes on when the event is not kept; the IDE kit has its own copy of the handle, Vendor code looks the recorder up itself | the gated writers (D5); every other mutating route (D16) |
| Recorder and store | none: no event is kept anywhere | the kit (D7, D8, D17) |
| The guarantee | none; Glasshouse requires `assistant` only (`editions/glasshouse.json`) | `guarantees` in the edition file, the boot check, `AUDIT_UNAVAILABLE` (D2) |
| Read and export | none | the kit's routes, tools, drivers and screens (D12 to D14) |
| The IDE session's entries | its commits and pushes come in on the bridge and are republished on the push channel (`theia.audit`, `ide.audit`, `kits/ide/backend/src/sink.rs`) | recorded through the port (D10) |

**Decisions** (D1 decided 2026-12-17; D2 to D17 approved 2026-12-17)

1. *Core or kit* (decided): split. The core owns the port, the event's shape,
   the fail-closed rule in an edition that requires the audit, and who may
   read an audit as a PDP rule; the `audit` kit owns the store, retention,
   reading through REST, MCP and its screen, and the SIEM export. `glasshouse`
   requires it, `studio` lists it as default; not `organization_removable`.
2. *The guarantee*: the edition file says `"guarantees": ["audit"]` (a core
   word, no kit's slug); with it the boot needs a recorder, and a gated action
   whose event is not kept is refused, `service_unavailable` (503) with the
   code `AUDIT_UNAVAILABLE`.
3. *The event* gains `id` (UUIDv7), `outcome`, `refers_to`, `channel` (with
   the MCP tool), `on_behalf_of`, `correlation`, `parties`, `schema`; the
   recorder resolves `organization` (new port `org::OrganizationOf`) and
   `person` (ADR-0025) when it keeps it.
4. *The catalogue*: each writer declares its actions in code
   (`inventory::submit! { AuditAction { gear, action, gate, routes, detail,
   summary } }`); the kit serves it; `kit.json` only later, for a kit gear out
   of process.
5. *Gated or noted*: gated are access, kits, terms, connections and secrets,
   organizations, shares and snapshots, protected deploys, model calls, and the
   audit's own settings, exports and reads; the rest is noted. `attempt` for
   gated, `note` for noted, held to the catalogue by tests.
6. *Write path*: gated actions write an `attempted` event ahead,
   synchronously (2 s), then their outcome; noted events go through a bounded
   buffer (10 000, retried 15 minutes, drops counted and recorded as
   `audit.events_dropped`); at least once, deduplicated by `id`; the request's
   facts come from the layer every router passes through (`gate_api`).
7. *Store*: the gear's own Postgres database, `audit_events` partitioned by
   month, append-only (a run-time role with `INSERT` and `SELECT` only, a
   trigger against `UPDATE` and `DELETE`); not graph storage (volume).
8. *Tamper evidence*: a hash chain and a gapless `seq` per organization, a
   `verify` route and tool, and the export carries both so an outside copy
   anchors the chain.
9. *Retention*: 365 days in `glasshouse`, 180 in `studio`, set per
   organization by the platform within 30 days and 10 years; legal hold per
   organization or person; a checkpoint event when rows are removed.
10. *Beyond gear actions*: 403s on mutating calls as `request.refused`; no log
    of every call; MCP calls carry `channel: mcp`; the IDE session's commits
    and pushes recorded; recordings stay with `proctoring`, referenced only.
11. *AI conversations*: `model.called` (gated) from the assistant's gear on
    every model route, metadata only; transcripts through a second port into a
    separate encrypted store, on by default in `glasshouse`, never exported,
    read with `audit.transcripts` only.
12. *Readers*: `audit.read` in the organization (not a `.view`); platform
    administrator and `operator` everywhere; an `account_manager` in the
    organizations that hold a grant; a person their own; every read recorded.
13. *Export*: a connection kind `siem`, drivers `webhook` and `syslog`,
    formats OCSF (default), JSON and CEF; the kit pushes from a stored
    position; a SIEM may pull with `after=<seq>`; per organization and
    platform-wide; never transcripts.
14. *API and screens*: `/studio-audit/v1/`, a tool per route (ADR-0092 D14),
    lists by B2 within a window of at most 31 days; Organization › Audit and
    Platform › Audit in P2.
15. *Personal data*: ids only, names when read, "former member" after
    deletion, events kept pseudonymous on erasure, transcripts deleted unless
    held.
16. *Coverage*: a test holds every mutating route to an `AuditAction` or
    `audit_exempt.txt`; `audit_pending.txt` only shrinks; `audit.missing` at
    run time.
17. *The kit*: `kits/audit/` (`kit.json`, crate `audit-kit` with gear
    `studio-audit`, `audit-mfe`), linked in process (ADR-0077 Amendment 2
    decision 11).

**The event, as kept and exported** (the ids are made up)

```json
{
  "schema": 2,
  "id": "01939f6e-7c2a-7b10-9a51-3f1c2b7d4e01",
  "at": "2026-12-17T10:04:05.120Z",
  "organization": "5d2e…", "tenant": "8a41…", "parties": ["c07b…"],
  "person": "f3a9…", "actor": "2b6c…", "on_behalf_of": null,
  "channel": "mcp", "tool": "project_share_revoke",
  "correlation": "4bf92f3577b34da6a3ce929d0e0e4736",
  "gear": "studio-vendor-code", "action": "project_share.revoked",
  "outcome": "done", "refers_to": "01939f6e-7c29-7f02-8c11-0a9e5d3b2c77",
  "subject": "share:6e21…",
  "detail": { "share_id": "6e21…", "project_id": "8a41…", "version": 3 },
  "client": "203.0.113.7",
  "seq": 18234, "hash": "9f2c…"
}
```

**Coverage inventory** (2026-12-17, read from
`studio-backend/docs/api-contract.json`, which `cargo run -- api-contract`
writes from source; a `POST` that only reads counts as mutating here and goes
to the exempt list; what is neither gated nor exempt is noted)

| API domain | Gear (owner) | Mutating | Audited today | Gated, proposed | Exempt, proposed |
|---|---|---|---|---|---|
| `studio-user` | studio-user (core) | 26 | 5: `platform_role.set`, `platform_grant.made`, `platform_grant.removed`, `terms.published`, `terms.accepted` | memberships set and removed (`users/{user_id}/memberships/{org_id}`, `me/memberships/{org_id}`), invitations sent, revoked and accepted, aliases confirmed and revoked, `merge`, `grants/backfill` | `resolve`; `me/ui-preferences`, `me/inbox-marks` (a person's own view) |
| `studio-organizations` | studio-organizations (core) | 18 | 0 | organizations created and deleted, requests decided, `access-config`, `access-grants`, `vendor`, `ci`, `project-types`, projects and workspaces deleted | none |
| `studio-kits` | studio-kits (core), with the `mna` and `project-lifecycle` functions | 31 | 6: base, organization and project kits installed and removed (`kit.installed`, `kit.uninstalled`) | platform and organization shelves added, refreshed and removed; project installations | `platform-shelf/preview`, `organization-shelf/preview` |
| `studio-connector` | studio-connector (core) | 14 | 0 | connections created, changed and removed; `oauth/complete`; `git-space-requests/decide`; `git-space-settings` | `probe`, `connections/{id}/test`, `oauth/start` |
| `studio-identity` | studio-identity-directory (core) | 2 | 0 | `users/{identity_id}/assignment`, `memberships/backfill` | none |
| `studio-documents` | studio-documents (project-specs) | 66 | 0 | the organization's and workspaces' types, stages and capabilities; `spec-pipeline/settings` | `review-brief`, `documents/{id}/validate`, the two `document-bindings/classify`, the two `glossary/distinct` |
| `studio-domain-model` | studio-domain-model (core) | 12 | 0 | types, fields and tabs changed; `model/import`, `model/revert` | `query` |
| `studio-artifact-ingest` | studio-artifact-ingest (project-git) | 8 | 0 | `sources/detach` | `search` |
| `studio-components-catalog` | studio-components-catalog (core; `components` claims it) | 25 | 0 | the registry's lifecycle moves (`component.registry`), the gear repository set and removed | lookups sent as `POST`, listed in step 4 |
| `studio-product` | studio-product (project-product) | 28 | 0 | none | plans and previews sent as `POST`, listed in step 4 |
| `studio-session` and the dynamic session route | studio-session (core) | 5 | 0 | none (sessions opened and closed are noted) | none |
| `studio-tasks`, `studio-scheduler` | core | 2, 4 | 0 | none | none |
| `studio-presence` | studio-presence (core) | 3 | 0 | none | all three (presence is no action) |
| `studio-mcp`, `studio-notify` | core | 1, 1 | 0 | none | `studio-mcp/v1/messages` (the route a tool calls records) |
| `studio-environments` | studio-environments (`delivery`) | 31 | 6 (#1308): `environment.saved`, `environment.removed`, `environment_bindings.saved`, `deployment.requested`, `deployment.decided` gated; `build.requested` noted | environments created, changed and removed; `push-tokens`; `config-secrets` set and removed; `deployments/{id}/decisions`; a deploy or promotion into a protected environment; `open-clusters`; `namespace-assignments` | `builds/plan`, `environments/{id}/test`, `project-environments/{id}/test` |
| `studio-llm` | studio-llm-proxy (`assistant`) | 4 | 0 | the four model routes, as `model.called` (D11) | none |
| `studio-theia` and the dynamic IDE route | studio-theia (`ide`) | 9 | 2: `ide_agent.asked`, `ide_agent.refused` (the Glasshouse guard's refusals, through the session's relay, #1294) | none | `desktop-sessions/{id}/events` (the bridge's ingress; its audit entries are recorded by the sink, D10) |
| `studio-vendor-code` | studio-vendor-code (`vendor-code`) | 10 | 10: `project_share.started`, `.selection_changed`, `.version_published`, `.revoked`, `.accepted`, `.declined`, Share project's `.project_shared` and `.company_project` (ADR-0086 Amendment 1), noted, and the share's models, `.models_set` and `.models_narrowed` (Amendment 5), gated | `snapshots` (code published into a company's repository) | none |
| `studio-git` | studio-git (`project-git`) | 2 | 0 | `git-receive-pack` (a push into Studio's remote) | `git-upload-pack` (a fetch) |
| `studio-usage` | studio-usage (`org-costs`) | 2 | 0 | `prices` | none |
| `studio-reports`, `studio-spec-graph`, `studio-spec-mapping`, `studio-spec-quality`, `studio-insight` | their kits' gears | 9, 8, 3, 5, 5 | 0 | none | runs and analyses sent as `POST`, listed in step 4 |
| **Total** | | **about 330** | **27** | | |

Outside REST: a background run acts as its gear's service subject (channel
`service`, `on_behalf_of` its `requested_by`); the kit installer's start-time
install (`install_base_as_gear`) is audited as the gear; the IDE session's
commits and pushes come over the bridge (D10). The contract file may trail the
code by a change or two; step 4's test reads the source, not the file.

**Step plan.** Each step merges alone and leaves main working. Steps 1, 2 and
3 go in order; after 3, steps 4, 5, 6 and 7 can go in parallel; 8 and 9 need
7; 10 needs 5 and 7.

0. *ADR-0092 and this section* (docs only). Done 2026-12-17: `check-docs`
   passes; D1 recorded as decided, D2 to D17 approved by the owner one by one
   on 2026-12-17, and ADR-0092 is accepted and says so.
1. *The event, the one handle, the catalogue* (`studio-kit-ports` 0.3.0, the
   minor already planned). `AuditEvent` `#[non_exhaustive]` with D3's fields;
   `Audit` with `attempt`, the outcome and `note` in the ports crate;
   `AuditAction` (inventory); the request's facts as a task-local set by the
   core's `ApiGate` layer (`studio_session/device.rs`) and by studio-tasks for
   a run; the MCP endpoint's `Api` and the portal's client send the channel
   headers; the core ports `org::OrganizationOf` and the person port. The four
   writers move onto the handle and declare their actions; the IDE kit's
   `audit.rs` and Vendor code's own lookup go. Tests: the handle with a fixed
   recorder (catalogue misuse refused, the same `id` across a retry, channel
   and correlation taken from the facts); each writer's audit test kept.
   Behaviour unchanged: no recorder yet. MCP: nothing new. Touches
   `crates/studio-kit-ports/src/{audit,gate,mcp,org}.rs` and its
   `CHANGELOG.md`, `src/audit.rs`, `studio_session/device.rs`, `tasks/`, the
   four writers. Done on `kits/audit`: the four writers declare their
   actions `Noted` in this step, as they write them after the change, and
   step 2 turns the gated ones to `Gated` as it moves them to `attempt`; a
   writer that breaks its declaration panics in a debug build (every test)
   and is logged in a release one; the portal's channel header comes from
   the MFEs' shared REST transport (`authTransportCore.ts`); the person port
   is `org::PersonResolver`, which the delivery kit's crate moved into the
   ports meanwhile (#1201).
2. *The guarantee.* `guarantees` in the edition file, read and checked by
   `composition_editions.rs` and shown by `GET /studio-kits/v1/edition`
   (the read #1222 adds; this step follows it); the boot check; `AUDIT_UNAVAILABLE` in `docs/errors-catalog.md`; today's gated
   writers (kit installs, platform access, project shares) write ahead.
   Glasshouse's file gets the guarantee in step 3, with the kit, so no
   deployment stops between the two. Tests: the edition file's checks; a gated
   write refused when the fixed recorder fails under the guarantee, and going
   on without it; the boot check with and without a recorder. MCP:
   `kits_edition` shows `guarantees`. Touches `editions/*.json`,
   `composition*.rs`, `kit_registry/edition.rs`, the errors catalogue. Done
   on `kits/audit`: an edition's file says `guarantees` (absent: none), each
   word one of the core's (`GUARANTEES`) and said once; the ports'
   `Composition` gains `guaranteed`, and `Audit::guaranteed(on)` sets it for
   a test. The boot check runs as studio-kits registers its routes, which
   every gear's `init` precedes. A gated writer settles the caller's
   authority and checks the input first, writes the attempt, and closes it
   `done`, `refused` (a check after the attempt) or `failed`; granting a
   grant that exists answers it with no event. The routes say the 503. No
   edition file changes in this step.
3. *The kit, its store and its recorder.* `kits/audit/` (`kit.json`, the crate
   `audit-kit`, the gear `studio-audit`); its database in every configuration
   profile and in the chart; migrations (partitioned events, chain heads, the
   append-only trigger, the run-time role, if toolkit-db allows a second one);
   the recorder (organization and person resolved, the chain, dedup); the
   buffer and `audit.events_dropped`; `GET /studio-audit/v1/status`;
   Glasshouse requires `audit` and gains the guarantee, Studio lists it as
   default (the levels of #1222's edition file), and the editions'
   regression fixture changes in the same review.
   Tests on PostgreSQL: dedup, the chain and a gapless `seq` under concurrent
   writes, `UPDATE` and `DELETE` refused; the buffer's retry and its drop
   count. MCP: `audit_status`. Touches `kits/audit/**`,
   `studio-backend/Cargo.toml`, `config/*.yaml`, `deploy/helm/`,
   `editions/*.json`. Done on `kits/audit`: toolkit-db gives a gear one
   role, which also runs its migrations, so there is no run-time role with
   `INSERT` and `SELECT` only; a trigger refuses `UPDATE`, `DELETE` and
   `TRUNCATE` from any role, and the chain carries the rest of D7. A gear
   makes no DDL at run time either: the store writes an event's month into
   `audit_months` first, and that table's trigger makes the month's
   partition (the migration makes this month's and the next two; an event
   whose partition cannot be made goes to the default one). The backend has
   no metrics registry, so what the buffer drops is counted in the status
   (`dropped_total`) and the logs, and in each organization's trail as
   `audit.events_dropped`. `audit_status` is for platform administrators:
   the ports give a kit no check of the platform's `operator` role. The
   chart changes nothing: its bootstrap job creates every database
   `config/k8s.yaml` names. The store tests run on PostgreSQL 11 (the test
   server), where a partitioned table's row triggers are `AFTER` ones and a
   statement trigger is not a partition's, so `TRUNCATE` is refused on each
   partition too.
4. *Coverage.* The scanner test, `audit_exempt.txt`, `audit_pending.txt`; the
   request layer's `request.refused` and `audit.missing`; the core's gated
   actions declared and written ahead (studio-user's memberships, invitations
   and aliases, studio-organizations, connections, kit shelves, domain-model
   changes, the identity assignment). Tests: a new mutating route fails until
   declared or listed; each new writer's event; the refused-call event. MCP:
   `audit_actions`. Touches each core gear's `rest.rs` or service, the
   operation scan in `lib.rs`.
5. *Model calls and the IDE session's entries.* `model.called` attempt and
   outcome on every `studio-llm` route, the call refused under the guarantee
   when not kept; `git.committed` and `git.pushed` from the IDE sink;
   `git-receive-pack`. Tests: the gateway's attempt, outcome and refusal; the
   sink's mapping across a sequence gap and its backfill; p95 added latency
   under 10 ms on the stand. MCP: nothing new (the events show in
   `audit_events` once step 7 lands). Touches
   `kits/assistant/backend/src/{gateway,rest}.rs`,
   `kits/ide/backend/src/sink.rs`, `kits/project-git/backend/`.
6. *Retention, legal hold, verify.* The daily retention task and its
   checkpoint event, holds, settings. Tests: a held row outlives its
   retention; the chain verifies from the checkpoint; verify names an edited
   row. MCP: `audit_settings`, `audit_settings_set`, `audit_legal_hold_set`,
   `audit_legal_hold_remove`, `audit_verify`.
7. *Reading* (P1 for the platform's people through MCP, P2 for organizations'
   screens). The PDP rule in `studio_authz_plugin` (`cf.studio.audit.trail.v1~`
   and its actions); the privileges `audit.read`, `audit.export` and
   `audit.transcripts` in `access_config.rs` (Owner and Admin get the first
   two, no system role the third); `GET /events`, `/events/{id}`,
   `/me/events`; every read recorded. Tests: each reader of D12, allowed and
   refused; a read is an event; the window's bound. MCP: `audit_events`,
   `audit_event`, `audit_my_events`.
8. *Export.* The `siem` connection kind, the `webhook` and `syslog` drivers,
   OCSF, JSON and CEF, the push task and its position, `GET /export`. Tests:
   the drivers against recorded fixtures; an OCSF mapping for every catalogued
   action; a resend after a failure is deduplicated by `id`. MCP:
   `connection_create` with kind `siem`, `audit_export_status`,
   `audit_export_read`.
   *Done 2026-12-24 (#1309)* for an organization's export: the providers
   `siem-webhook` and `siem-syslog` of the plugin gear `siem-connector-plugin`,
   the exports with their position, backoff and dead letters, `GET /export`,
   and the tools `audit_export_create`, `_patch`, `_delete`; the platform's
   export and the OCSF classes beyond API Activity remain (ADR-0092 D13, as
   built). Alerts over the trail followed (#1310, ADR-0092 D18): declarative
   rules per organization, a watcher in the kit, `GET /alerts` with
   acknowledgement, and the Inbox source for the organization's reviewers.
9. *Screens* (P2). `kits/audit/mfe/audit-mfe`: Organization › Audit (the
   list, an event, settings, exports) and Platform › Audit (every
   organization, verify, holds). Tests: the MFE's tests and its i18n keys. MCP:
   as steps 6 to 8; no screen without its tool.
10. *Transcripts.* The `Transcripts` port, the store and its per-organization
    key, the setting, `GET /transcripts/{id}`, their retention. Tests: no
    transcript in any export; encrypted at rest; a read is an event; deleted on
    erasure unless held. MCP: `audit_transcript`, `audit_settings_set`
    (`transcripts`).

**Risks**

- *The audit on the critical path* (D2): in Glasshouse an outage of its
  database stops gated actions and model calls. It needs the backend's
  availability, `audit_status` in the deploy checks, and an alert on
  `AUDIT_UNAVAILABLE`.
- *Latency*: write-ahead doubles a gated action's writes and adds an insert
  before every model call; measured in step 5.
- *The chain serialises an organization's writes*: measured in step 3 at the
  model-call rate D11 brings.
- *One database role per gear*: if toolkit-db cannot give the gear a run-time
  role apart from its owner, the trigger and the chain alone hold
  append-only.
- *The request's facts* depend on every router passing through `gate_api`; a
  gear that skips it records `channel: unknown`, which step 4's test can
  report.
- *`channel` is said, not proven*: a client can set the header; it is
  information, never a basis for access.
- *Transcripts put code in a second store* (D11), with its own key, readers
  and retention.

### 3.27 The Spec mapping kit out of the core

Issue #1201. `kits/spec-mapping/`: `kit.json` (moved from the registry's
`builtin/`) and the studio-spec-mapping gear (`backend/`, the crate
`spec-mapping-kit`). The design of the gear itself is
[`studio-spec-mapping.md`](studio-spec-mapping.md). The gear still belongs to
Application model too (its capabilities and requirements tools), so it starts
wherever either kit runs; the plan and the findings ask for Spec mapping.

- **What the kit uses of the core**, all through `studio-kit-ports` (the
  unreleased 0.3.0), three ports added for it:
  - the catalogue port (`catalogue`): `ComponentCatalog`, moved out of
    `components_catalog::port` (which re-exports it and fills it), with a
    provided `registry_gears` that answers the organization's registry as it
    bears on one project -- the gears found there, the organization's beyond
    them, every entry's state -- so the registry's entries and occurrences
    stay the catalogue's; and the precedence of a component's sources
    (`resolve`), moved out of `components_catalog::values`, so the plan reads
    a component's declared capabilities and maturity by the catalogue's rule;
  - the document-capability port (`spec_needs`): `SpecNeeds` (studio-documents
    fills it; the vocabulary crosses as `CapabilityWords`, without who owns a
    capability) and `MappingDecisionStore` (studio-artifact-ingest fills it),
    with the types they answer;
  - the reading hook (`spec_reading`): how a document is read for what it
    needs is the kit's rule, which studio-documents runs on every write and
    sync. The kit submits a `SpecReader`; the documents gear calls
    `spec_reading::inferred_capabilities` and `declared_requirements`
    (`documents/reading.rs`), which answer nothing without one, and keeps the
    port's `InferredCapability` in its index.
  Beyond those: `claims::KitGate` and `claims::RouteClaims`, `composition`,
  `gate`, `mcp`, and `reach` (the caller acting in a project's organization,
  as the core's proof carries it; ADR-0079 Amendment 3). Whether the caller
  reaches an `?organization_id=` it names is the core's proof too
  (`org_scope.rs`, with the core's refusal), as in the Costs kit's crate.
- **What stays in the core.** The components catalogue, the documents index
  and the artifact graph, which own the data; the decision route's claim and
  the `mapping-decision` type stay in the kit's `kit.json`.

### 3.28 The sync out of the core

Issue #1201. studio-artifact-ingest, the sync of a project's repositories
into the artifact graph, is a module of the Project Git kit's crate
(`kits/project-git/backend/src/artifact_ingest/`, beside studio-git in
`project-git-kit`). The kit's `kit.json` already named it. The design of the
gear itself is [`studio-artifact-ingest.md`](studio-artifact-ingest.md).

- **What the gear uses of the core**, all through `studio-kit-ports` (the
  unreleased 0.3.0):
  - the source hosts (`git_host::SourceHosts`): every Git host's driver, a
    connection opened as the caller, whether a connection or a secret is the
    caller's to use, and whether it reads with the platform's token. The
    core fills it from studio-connector; a core driver crosses as a
    `GitHostDriver`, which gained the listing methods the sync reads (comments,
    commits, workflows, releases, review threads, a page of issues);
  - the project's sources (`sources`): the record's shape and reading, moved
    out of the core's `project_sources`, and `SourceConnections` (the
    sources resolved to their connections, one connection by id), which
    studio-organizations fills;
  - the checkout (`checkout`, `git_checkout`) and the reference syntax
    (`references`), moved out of the core's `project_checkout` and
    `connectors::{clone, references}`;
  - what it answers the other gears (`artifacts`): the reader of a
    repository's files, its open pulls, work items, CI runs and reviews,
    moved out of the gear's `port.rs`, which re-exports them; the rollup
    counts (`rollups`, moved out of studio-organizations), the repository-
    synced event (`synced`) and the documents' path rules (`documents`), which
    the sync reads to know a document when it sees one;
  - the objects port gained what the gear's graph reads of the domain model:
    `OrgObjects::read_access` (an `ObjectAccess` that says which owners a
    caller reaches), `check_put`, `link_objects`, `aggregate`, `relations`
    and `search`, which the core forwards to the model;
  - `claims::SyncClaims` (whether a tenant's claims want a gear's sync of a
    type), `org::MemberAliases` (members by a provider's login, for the
    accounts it writes; under the core's proof of the organization, as the
    alias resolver is), `access::MirrorSyncSubject`, `inbox::InboxSource`,
    `project::ProjectPathOwner` and the ownership refusal
    (`connectors::NotOwned`), each moved out of the core. Since wave 3d the
    mirror's lookup is the kit's own: the kit links the github-mirror gear
    (its `github-mirror` feature, which the Studio backend forwards) and
    reserves the mirror's resources to the sync through
    `access::ServiceOnlyResources`; the port no longer has
    `MirrorSyncSubject`.
- **Where a project's artifacts live.** In the model of the organization the
  project hangs under, whoever syncs or reads them: the gear asks the core's
  check for its proof that the caller reaches that organization
  (`reach::reach_organization_of`) and reads and writes as the proof's
  `acting` (ADR-0079 Amendment 3). The crate keeps no tenant walk of its
  own.
- **What stays in the core.** The Git part of a project's status and its
  delivery path (`organizations/git_status.rs`, `delivery_path.rs`): they
  read the artifacts port and answer nothing when the kit is off.
- **How the core's webhook and screens reach it** (wave 3e of
  [core-names-no-kit](core-names-no-kit.md)), through three ports the kit
  fills in `sync_ports.rs`: a Git space's signed event queues the sync
  through `repository_events::RepositoryEventWork` (the core checks the
  signature and queues the run on its own proof of the organization; the
  task type, the payload and its partition are the kit's); Search asks the
  graph's search through `search::SearchProvider` behind
  `GET /studio-user/v1/me/search`; People reads the open pull requests and
  the activity through `signals::WorkSignals` behind
  `GET /studio-user/v1/me/work-signals`. studio-user asks only the
  registrations whose gear runs and whose kit applies to the organization,
  as the caller through the kit's own routes. Without the kit nothing is
  queued, Search finds places only, People draws from the core's own
  reads, and Sources lists the sources with no activity.
- **Tests.** The index and clone-status tests need a PostgreSQL: the crate's
  `test-support` feature, turned on from the Studio backend's
  dev-dependencies, so CI tests `project-git-kit` beside the backend. The
  sync read against GitHub's own driver and a fake GitHub
  (`github_comments_tests.rs`) did not move: that driver is the core's, and
  the same reading is held by `item_comments_tests.rs` with a fake driver.

### 3.29 The documents gear out of the core

Issue #1201. studio-documents, a project's documents, their types and the
project domain model read from them, is a module of the Specs kit's crate
(`kits/project-specs/backend/src/documents/`, beside studio-spec-quality in
`project-specs-kit`). The kit's `kit.json` already named it. The design of
the gear itself is [`studio-documents.md`](studio-documents.md).

- **What the gear uses of the core**, all through `studio-kit-ports` (the
  unreleased 0.3.0; ADR-0079 Amendment 4, "Implemented for
  studio-documents"): the project status, the objects in a scope, the
  derived views, the Overview block, the rollup counts, the Inbox source,
  the route claims and the source connections; the product kit's proposals
  and the catalogue's vocabulary are contracts between kits. Its step of a
  project's creation (the PRD) and the field it fills (the required
  stages) go through the creation-step port (`creation`), on the core's
  proof of the project's organization.
- **What moved with it.** `object_store`, its seam to the file-storage gear,
  which no other gear used. The crate keeps its own copies of
  `flight_cache`, `plural` and `test_pg`, and reuses its own
  `idempotency`; the core keeps its copies for its gears.
- **Tests.** The store tests need a PostgreSQL: the crate's `test-support`
  feature, turned on from the Studio backend's dev-dependencies, so CI tests
  `project-specs-kit` beside the backend. The records kept in the model are
  tested against the objects port's double (`MemoryObjects`); that the
  core's objects port refuses a gear's record to the generic writes is the
  core's test (`domain_model::kept_by_gear_tests`). Three checks stay in the
  core and read the crate's registrations, naming no kit (§3.31, wave 4b):
  the model snapshot and the kits' claims read the types it declares
  (`studio_kit_ports::objects::DeclaredTypes`), and the events catalogue
  the `review_request.*` kinds it publishes
  (`studio_kit_ports::events::PublishedKinds`).

### 3.30 The product gear out of the core

Issue #1201. studio-product, a project's product, its gear repository and
the Gearbox engine that checks it, is a module of the Project product kit's
crate (`kits/project-product/backend/src/product/`, `project-product-kit`);
the kit's `kit.json` moved beside it. The design of the gear itself is
[`studio-product.md`](studio-product.md); its screens are `product-mfe`, the
kit's `mfe/` (§3.24).

- **What the gear uses of the core**, all through `studio-kit-ports` (the
  unreleased 0.3.0; ADR-0079 Amendment 4, "Implemented for the
  studio-product move"). Every repository read and write goes through the
  repository port (`repositories`) on the core's proof of the tenant it
  acts in: the routes make it (`reach`, `reach_organization_of`), the runs
  carry it (`TaskContext::reach`), the creation steps are handed it. The
  platform root's own gear repositories, the corpus the engine starts
  from, are the core's to read (`platform_gear_repositories`): the crate
  never acts in the root. The gear match finds a strategy's service through
  `ConnectionCatalog::{list, open}`; the platform administrator through
  `org::OrgAuthority`.
- **Requires.** `project-git` only: a product is checked against the
  project's repositories as the server's checkouts keep them. It no longer
  requires `components`, `dependency-map` or `project-specs`: the
  catalogue's answer and the specification texts come through contracts
  (`gears`, `spec_texts`) and are empty without their kit; the reads its
  screens make of those gears are listed in
  `sb/assembly/src/core_over_kits/requires_allowlist.txt`.
- **What moved with it.** Its own copies of `org_scope` (`OrgCtx`,
  `OrgAccess` over the ClientHub, `PARAM`), `plural`, `test_pg` and
  `test_env`; the core keeps its copies for its gears.
- **Tests.** The records tests need a PostgreSQL: the crate's
  `test-support` feature, turned on from the Studio backend's
  dev-dependencies, so CI tests `project-product-kit` beside the backend.
  The ownership tests answer the rule from a table behind the repository
  port; the rule is the core's and tested there. Two checks stay in the
  core and read the crate: the model snapshot and the kits' claims through
  `catalog_graph::needs_of("studio-product")`, and the held metadata through
  `project_product_kit::product::EXPLANATIONS_METADATA_TYPE`. The role
  ladder's check went to the kit (wave 3a, §3.31): the kit declares
  `EXPLAIN_PRIVILEGE` for administrators, and its own test says so.

### 3.31 The core names no kit

With any kit switched off, the core works and its tests pass (ADR-0068,
ADR-0079). The baseline of where the core still names a kit, taken on
2026-12-21, the classes and the owner's decisions are in
[core-names-no-kit](core-names-no-kit.md). Three checks keep that list
from growing until the waves below empty it.

- **The ratchets.** They read the kits' names from the kits themselves:
  every `kit.json` (slug, gears, routes, MCP tools, inbox sources,
  screens), every kit MFE's `mfe.json`, the kit crates (crate name,
  `#[toolkit::gear]` names, `ApiDomain`, task types, privileges, driver
  instance ids) and, in the backend's, the official shelf's file
  (`shelves/official.json`, its slugs). A kit added later is looked for
  without editing a list.
  A name is matched inside strings in the form that cannot be an
  ordinary word: `/studio-<x>/`, `<slug>_kit`, `cf.studio.<kit>.`, a
  quoted slug, a route. The backend's ratchet reads the core's production
  code and, separately, its tests
  (`studio-backend/src/assembly/core_kit_tests.rs`); the frontend's reads
  the shell, the core MFEs, `mfe-shared` and `studio-frontend/scripts`
  (`studio-frontend/src-app/app/shellNamesNoKit.test.ts`). Beside it, the
  frontend's import rule (`kitImports.test.ts`): the core imports no kit's
  package or folder, and a kit imports another kit's package only when its
  `kit.json` requires that kit; the exceptions are class B lines of
  `kitImports.allowlist.txt`.
- **Allowlists that only shrink.** Each ratchet counts its hits per file
  and name, and holds them to an allowlist seeded with the day's hits:
  `core_kit_allowlist.txt` (backend production),
  `core_kit_allowlist_tests.txt` (backend tests),
  `shellNamesNoKit.allowlist.txt` (frontend). A new hit fails, and so does
  a stale line. Class C lines (an edition's kit set, a retired alias, a
  migration marker) carry their reason. Seeded on 2026-12-21:

  | allowlist | lines | hits |
  |---|---|---|
  | backend, production | 82 | 149 |
  | backend, tests | 742 | 1665 |
  | frontend | 116 | 161 |

  After a rebase that only moved lines, rewrite the lists from the code;
  each line keeps its reason:

  ```sh
  # studio-backend/
  UPDATE_KIT_ALLOWLIST=1 cargo test -p cf-studio-backend --lib assembly::core_kit
  # studio-frontend/
  UPDATE_KIT_ALLOWLIST=1 npx vitest run --config src-app/vitest.config.ts app/shellNamesNoKit.test.ts
  ```

- **The proof jobs.** `scripts/core-boot-proof.mjs`, a blocking step of
  `test-backend` since wave 7, boots the smoke step's binary on
  the Postgres profile with `STUDIO_EDITION=studio STUDIO_KITS_ENABLED=none`
  and checks that no kit gear starts, that MCP lists only core tools, that
  the core's routes answer and that the log has no error. It prints each
  failed check and writes them to the step summary. On 2026-12-21 it
  failed on a kit gear that did not say it stands down and on an error in
  the log; since 2026-12-22 it passes, and a red step fails the job. The
  compile proof (the core library with no `-kit` crate in its tree, wave
  5) is tests and blocks with them; the frontend proof (a build without
  `kits/*/mfe`) is not built yet.

The waves, in short (the details are in
[core-names-no-kit §3](core-names-no-kit.md#3-the-waves)):

0. The ratchets and the boot proof, not blocking.
1. The backend's small B items: `registered_gears`, the Gitea driver slot
   as a source host, solo task types, the inbox registration, the
   session-env port, the assembly-service contract, the Theia wording.
2. Moves: the quotas gear with an admission port; the IDE runtimes and
   their features into the ide kit (done: the core asks the ports whether
   an IDE bridge is linked and which kit features the build has); the
   Research driver into the constructor-research kit, which registers the
   connection driver and which delivery reads through a port (done:
   §3.13).
3. Ports, as the owner decided them:
   - path steps, signals, stages and the rollup columns (`spec_finding`,
     `open_findings`, `phase`) are contributed by the kits through
     `StatusContributor` and `ProjectKitParts` (done: the kits' words,
     `StatusWords`, and their row contributors, `RowContributor`); the
     core only assembles them;
   - repository sync (artifact ingest behind Sources, Search, People and
     Inbox) and the GitHub mirror gear with its PDP rule belong to the
     project-git kit; the core offers neutral ports (work signals, a
     search provider, inbox rows), and without the kit Sources lists the
     sources with no activity (the mirror is done, 3d: the kit links the
     gear behind its `github-mirror` feature, which the core forwards, and
     reserves the mirror's resources to the sync through
     `access::ServiceOnlyResources`, a rule the PDP applies to any family a
     kit reserves; repository sync is done, 3e: a Git space's event queues
     the sync through `studio_kit_ports::repository_events`; Search and
     People read the kits through studio-user's `/me/search` and
     `/me/work-signals`, which ask every
     `studio_kit_ports::{search,signals}` registration whose kit applies
     to the organization; Inbox already reads kits' rows through
     `InboxSource`; the sync's frontend code moves with the Sources slot,
     wave 6);
   - `catalog_graph` keeps a neutral held-records store in the core; the
     component, snapshot and preview vocabulary goes into a shared
     `catalog-graph` crate that components and product link; the old v1→v2
     ids stay readable (done, 3d: `kits/shared/catalog-graph`, a crate the
     kits share, held to a kit crate's rule and linked by no core crate;
     the vocabulary registers its types with the graph store
     (`catalog_graph::GraphVocabulary`), records kept apart from the nodes
     are described by the caller (`catalog_graph::Apart`), and the core's
     stores name no type);
   - privileges declared by kits (done, 3a: each kit declares the
     privileges its gears ask through `studio_kit_ports::access::Privilege`,
     and the core composes the catalogue and the seeded ladder from its own
     and the switched-on kits'; a switched-off kit contributes nothing);
     the official shelf as data (done, 3c:
     `studio-backend/shelves/official.json` and the manifest copies beside
     it, overridden by the deployment's `kitCatalogue`, §2.2); CI options
     such as `gitea-actions` registered by kits (ADR-0090); the metrics
     field `insight` renamed to `repository_metrics`, the old name kept as
     an alias.
4. The core's tests on fake-kit fixtures; kit tests into the kit crates.
   Wave 4b is done: the core's test machinery finds kit things by
   registration or by walking the tree. The REST operation checks walk
   `kits_layout::rust_source_roots`; `mcp/tools_order.txt` holds the
   core's tools, and each kit's served tools are held to its `kit.json`;
   the events catalogue's check and the declared types read the kits'
   registrations (`studio_kit_ports::{events::PublishedKinds,
   objects::DeclaredTypes}`).
   Wave 4a is done: the core's tests run on fake kits
   (`kit_registry::testing::fake_kits()`: eight fixture kits, both
   editions and an official shelf, read in place of the built-in kits on
   the test's thread), checks of the real set name no kit, and a kit's own
   behaviour (its functions' routes, its `KitGear` registrations, the
   types the ADR gives it) is tested in its crate.
5. A Cargo workspace, a core library with no kit dependency, an assembly
   crate that links the kits; per-kit config and chart fragments.
6. The frontend: `src-app/kits` and the kits' code in `mfe-shared` move
   out; slots; labels and stages from `kit.json`. Wave 6a moved the code:
   the kits' shell modules and their shared code are packages under
   `kits/<slug>/` (§3.24), and the IDE's layout is a port. Wave 6b took
   the kits' names out of the shell's words and maps: a screen's manifest
   carries its label in every language (`presentation.labels`) and the
   names a project's status gives its tab (`presentation.holds`), the path
   strip and the Overview find a tab among the shell's project tabs, and
   the editor's frame address is a property of the shell's own.
7. The proof jobs block; the allowlists go. The boot proof blocks since
   2026-12-22; the allowlists stay as ratchets until the reworks wave 6d
   left (the Sources slot, the projects list's columns, Settings' build
   setup) empty them.

## 4. Additional context

[`docs/inbox/kit-registry-prototype.md`](../inbox/kit-registry-prototype.md) is the
prototype slice: the user flow in `studio-frontend`, the installation
boundary inside the session, and how the session image pins `cfs`.

## 5. Traceability

- **PRD**: [Constructor Studio](../prd/constructor-studio.md)
- **Design**: [Constructor Studio](constructor-studio.md)
- **ADRs**: [ADR index](../adr/README.md)
- **Code**: [`studio-backend/src/kit_registry/`](../../studio-backend/src/kit_registry/)
