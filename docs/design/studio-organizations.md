---
type: design
status: accepted
owner: studio-team
---

# Technical Design — studio-organizations

- [x] `p3` - **ID**: `cpt-studio-design-organizations`

The gear-level design of `cpt-studio-component-organizations`. The
product-level view, and how this gear sits among the others, is in
[Constructor Studio's design](constructor-studio.md). The code is
[`studio-backend/src/organizations/`](../../studio-backend/src/organizations/).

## Table of Contents

- [1. Architecture Overview](#1-architecture-overview)
- [2. Principles & Constraints](#2-principles--constraints)
- [3. Technical Architecture](#3-technical-architecture)
- [4. Additional context](#4-additional-context)
- [5. Traceability](#5-traceability)

## 1. Architecture Overview

### 1.1 Architectural Vision

A person creates an organization and owns it. Before this gear the browser
called account-management's `createTenant` directly, which cannot do the job: an
organization needs a tenant *and* an owner, and a client that writes only the
first produces one nobody owns and nobody sees.

The gear owns no storage. It composes: account-management holds the tenant,
`cpt-studio-component-user` holds the membership that makes somebody its owner,
and the tenant's access config holds the grant the Studio PDP reads. What it
adds is that the three are written by one operation, in an order that can be
resumed. Deletion is the same three in reverse. The membership and the grant
are facts about a person, so this gear writes neither itself: it asks
`cpt-studio-component-user`, which writes both in one call (ADR-0040).

It also serves what the portal needs about organizations and the work under
them in one request each: whether this installation lets people create one, the
privilege catalogue the access screen edits, and the rollups — what each
workspace and project contains — which the portal used to compose itself at
several requests per row.

### 1.2 Architecture Drivers

#### Functional Drivers

| Requirement | Design Response |
|-------------|------------------|
| `cpt-studio-fr-org-create` | `POST /organizations` writes tenant, owner membership and owner grant in that order; a failure names the organization so the same call can finish it. |
| `cpt-studio-fr-org-administration` | Capabilities, access catalogue and rollups served here; deletion by the owner or a platform administrator. |
| `cpt-studio-fr-workspace-project-tenants` | Rollups walk the account-management tenant tree — organization, workspace, project — by tenant type; nothing is stored here. |

#### Key ADRs

| ADR ID | Decision Summary |
|--------|------------------|
| `cpt-studio-adr-an-identity-proves-it-is-you-and-decides-nothing-else` | Anyone who signs in may create an organization and owns it; names are not unique; leaving a lone organization is deletion; self-service creation is a per-installation switch. |
| `cpt-studio-adr-authentication-does-not-grant-organization-membership` | Membership is the authority for access, so it is written before the grant and removed before the tenant. |
| `cpt-studio-adr-a-role-narrows-what-a-member-may-do` | The privilege catalogue and default role ladder are served from the side that evaluates them. |
| `cpt-studiofrontend-adr-projects-as-am-tenants` | Workspaces and projects are tenants, so a rollup is a walk of the tenant tree. |
| `cpt-studio-adr-one-owner-for-people-and-membership` | The creator's membership and owner grant are one call into studio-user, and who may delete is studio-user's answer; this gear does not touch grants. |

### 1.3 Architecture Layers

| Layer | Responsibility | Technology |
|-------|---------------|------------|
| REST | Create, delete, capabilities, access catalogue, rollups | `OperationBuilder` routes in `rest.rs` |
| Service | The ordered, resumable writes and the deletion gate | `service.rs` |
| Rollups | One row per workspace and project, every count settled on its own | `rollups.rs` |
| Port | An organization's projects for another gear (`ProjectsOf`) | `port.rs`, ClientHub |
| Sources | Tenants, memberships, documents, artifacts | account-management SDK and ClientHub interfaces of other gears |

## 2. Principles & Constraints

### 2.1 Design Principles

#### Ordered and resumable, not transactional

- [x] `p2` - **ID**: `cpt-studio-principle-organizations-resumable`

There is no transaction across PostgreSQL and account-management, so creation
writes in a fixed order — tenant, membership, grant — and each write is
idempotent. The tenant goes first because the others need its id. The membership
goes before the grant because membership is the authority: an organization the
creator can see but cannot yet administer is worse than one they cannot see at
all. A failure after the tenant answers with the organization id and the step
that failed; repeating the request with `organization_id` looks the tenant up
instead of creating it and repeats the rest.

**ADRs**: `cpt-studio-adr-an-identity-proves-it-is-you-and-decides-nothing-else`

#### Both halves, or nothing

- [x] `p2` - **ID**: `cpt-studio-principle-organizations-both-halves`

Without `cpt-studio-component-user` there is nowhere to record an owner, and
creating the tenant anyway would produce exactly the ownerless organization this
gear exists to prevent. Creation and deletion then answer 503.

#### Unknown is not zero

- [x] `p2` - **ID**: `cpt-studio-principle-organizations-unknown-not-zero`

Every rollup count is nullable, and the null means the source could not be
asked. Each count is settled independently, so one unreachable gear costs one
column, not the row; a self-managed subtree answering 404 is tenant isolation
working and leaves the other columns alone. Counts come from a source's total,
never from fetching rows to count them.

#### A project is created by one run, on behalf of whoever asked

- [x] `p2` - **ID**: `cpt-studio-principle-organizations-project-create-on-behalf`

A project used to be created by the portal, one request at a time: the
tenant, its configuration, the repository its gears go to, its sources, a
starter gear, a PRD from the brief, the kits it asked for. A closed tab or a
failed request left half a project, and an agent could not create one at all.
It is now one studio-tasks run, `organizations.project_create`, owned by this
gear (`project_create.rs`), asked for with `POST /project-creations`.

**On whose behalf.** A run executes with no request behind it and nothing
persists a bearer token (`cpt-studio-principle-tasks-authorize-at-enqueue`),
so the run cannot act as the person who asked. The decision:

- **Authorize everything at enqueue, as the caller**, with the checks the
  routes that do each step apply (`project_create_rest.rs`): the caller
  reaches the workspace, which is a workspace of an organization (the same
  tenant-scope clamp account-management applies to a tenant created under
  it); every connection named for a source or the repository is one the
  caller can see from the workspace, is the organization's own
  (`CONNECTION_NOT_OWNED` otherwise, as the product routes refuse), and is
  not personal; names, slugs and kinds are valid. The workspace's required
  stages are read as the caller there too.
- **Record `asked_by` and the approved plan** as the run's payload. The
  project's tenant id is chosen then (from the caller's `idempotency_key`
  when there is one), so every later step names the same project.
- **Execute each step in process as this gear's service principal**
  (`logo::SERVICE_SUBJECT_ID`, `subject_type: service`), scoped to the
  organization the project is created in for the tenant, the repository (its
  connection is the organization's) and the PRD (the workspace's document
  types are read), and to the new project tenant for its configuration and
  kits -- never wider. The kits' steps are reached through the creation-step
  port (`studio_kit_ports::creation::CreationStep`, ADR-0079 Amendment 4),
  each by the gear that registers it: the repository by the Project Git
  kit's `studio-git` (made or attached, recorded as the project's source
  marked `gears_here`; every edition with Git has it), the starter gear by
  the Product kit's `studio-product`, the PRD by the Specs kit's
  `studio-documents` (it records `asked_by` as its author); the kits by
  `kit_registry::port::ProjectKitRequests`.

Why not the alternatives: carrying the caller's token in the payload would
store a credential in a table and outlive its expiry on any retry; running
the steps as the caller from the request (as the portal did) is the half-made
project this replaces; a wider service scope (the platform) would let a plan
that names another organization's tenant act there -- the handler refuses a
plan whose organization is not the run's tenant. A personal connection is
refused rather than borrowed, because its token is its owner's alone and the
run is not its owner.

**Resumable.** Each finished step is written to the run's result as it ends,
and the next attempt -- or `POST /studio-tasks/v1/runs/{id}/retry` after a
failure -- reads it back (`TaskContext::recorded`) and continues from the
first step not done. Every step also looks before it writes (the tenant by
its id, the configuration by its fields, the sources by URL, the PRD by type,
the kits by slug), so a record lost with a crash costs a probe, not a
duplicate; only the starter gear relies on the record alone.

### 2.2 Constraints

#### Deletion refuses work

- [x] `p2` - **ID**: `cpt-studio-constraint-organizations-delete-refuses-work`

Deletion ends every membership and removes each member's personal connections
first, then deletes the tenant — the connection catalogue lives inside the
tenant, so the other order would strand the credentials in credstore. It refuses
a tenant that is not of the organization type, and account-management refuses a
tenant that still has a workspace or a project; that refusal is passed through
as a 400. The tenant delete is account-management's soft delete. Only the
organization's owner or a platform administrator may delete, and studio-user
answers which (`OrgAuthority::may_dispose`): this gear does not read ownership
out of the access config itself.

#### Self-service is a deployment choice

- [x] `p2` - **ID**: `cpt-studio-constraint-organizations-self-service`

`self_service: open` (the default; `true` reads the same) is the cloud:
somebody arrives with no organization and makes their own. `off` (`false`) is
an installation inside one company, where people are joined on first sight
(`studio-user`'s `on_first_login`) and creation is refused with
`SELF_SERVICE_DISABLED`. `request` is a cloud before billing (ADR-0051):
creation is refused the same way, a person asks for an organization instead,
and a platform administrator's approval creates it with the person who asked
as its owner. `max_owned` caps how many organizations one person may own by
creating or requesting them (unset: no limit). The domain model and every
authorization path are the same in all three.

## 3. Technical Architecture

### 3.1 Domain Model

- [x] `p2` - **ID**: `cpt-studio-entity-organizations-rollup`

An **organization** is an account-management tenant of type
`gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~` under the
platform root, with a free-text name of at most 120 characters, not unique. A
**rollup** is one row per workspace or project: a workspace counts its projects;
a project carries documents, findings, open findings, repositories, kind and
brief, specs (authored, checked, failing), open comments, pull requests over the
last 7 days, its team and its last event.

### 3.2 Component Model

#### Rollups

- [x] `p2` - **ID**: `cpt-studio-component-organizations-rollups`

##### Why this component exists

The portfolio and the projects table need to say what each row contains. The
portal composed it at three requests per row, one of them an artifact listing
that walked the tenant's whole graph; the next portal would have had to write the
same composition again.

##### Responsibility scope

`rollups.rs`: workspaces under the caller's tenant and under each organization
in it, and their projects, or one workspace (`?workspace_id=`) or one project
(`?project_id=`). A workspace's projects are counted concurrently. The team is
read once per organization: every active member under the `tenant` access model,
or the active members holding a grant on the project or across the organization
under `roles`, each person once. The tree, a project's configuration and its
team are this gear's; every other column of a project's row is a kit's: each
running kit's `RowContributor` (`studio_kit_ports::rollups`) is asked once per
workspace for all its projects, in the workspace's organization, and the parts
are merged lowest order first. A column no running kit fills is null.

##### Responsibility boundaries

Reads as the caller, so it reaches only what the caller's tenant scope reaches.
Owns none of the numbers, and names none of their sources.

##### Related components (by ID)

- `cpt-studio-component-account-management` — walks tenants and project config in
- `cpt-studio-component-documents` — the project-specs kit's row contributor counts documents and specs through `DocumentCounter`
- `cpt-studio-component-artifact-ingest` — the project-git kit's row contributor counts findings and reads pull requests and events through `ArtifactCounter` and `RowSignalSource`
- `cpt-studio-component-kits` — the project-lifecycle kit's row contributor reads the phases through `ProjectPhases`
- `cpt-studio-component-user` — reads the roster through `OrganizationRoster`

#### Projects of an organization

- [x] `p2` - **ID**: `cpt-studio-component-organizations-projects-of`

##### Why this component exists

The components registry (ADR-0041) reads every project of an organization. A
second gear walking the tenant tree would grow its own idea of where projects
sit, and the two walks would disagree on the first change to the tree.

##### Responsibility scope

`port.rs`, `ProjectsOf` on the ClientHub, published at init:
`projects_of(ctx, org)` answers every project tenant under the organization's
workspaces, with its workspace, in tree order. It is `rollups::projects_of`,
built on the same `children_of` listing the rollups walk, which follows every
page of children.

##### Responsibility boundaries

A listing that fails is an error, never an empty list: a caller that prunes by
what it was told (the registry) must not read "could not tell" as "none". The
rollups keep their own rule and settle the same failure as an empty subtree.

##### Related components (by ID)

- `cpt-studio-component-account-management` — lists tenants in
- `cpt-studio-component-components-catalog-registry` — is called by

#### Overview

- [x] `p2` - **ID**: `cpt-studio-component-organizations-overview`

##### Why this component exists

An organization's leaders ask what is on fire, where (by workspace, then
project), whether money grows and who grows it, and whether work moves. The
prototype answered that by composing about ten requests across six gears and
applying rules of its own to them; the next portal would have had to copy both.

##### Responsibility scope

`overview.rs`, `GET /studio-organizations/v1/overview?organization_id=`: one
organization over the last 30 UTC days against the same 30 days a month
earlier, with a month-end forecast at this month's pace. The rules, stated as
tests in `overview_tests.rs`:

- a **refused connection** is a repository whose newest run failed with 401 or
  403; a rate limit (also a 403) is not one, and a repository that synced since
  is fine;
- a pull request is **stuck** after 7 days without a move; a draft never is;
- **spend is a member's** when the token subject that made the call is one of
  their sign-ins (the roster's subjects); any other subject is `unattributed`
  and sessions name nobody — both are counted and shown, never dropped;
- a member is **idle** with no model use and no open pull request they wrote or
  review in the period;
- workspaces and projects are ordered by a score (a refused connection 10,
  each failing spec 3, each open finding 1, each stuck pull request 2, growing
  spend 2, quiet 14 days 1), the worst first.

Money is read only for a caller holding `cost.view`; without it every money
field is null (`costs: hidden`) and the rest is the same.

##### Responsibility boundaries

Owns none of the numbers. Reads the rollups as the caller, the costs through
studio-usage's `OrganizationUsage` (the Costs report's gate and reads), the runs
through studio-tasks' `RecentRuns`, the open pull requests through
artifact-ingest's `OpenPullRequests`, the roster, names and account aliases
through studio-user, the registry through the components catalogue. Each is
resolved per request and each may be missing: its part of the answer is then
null. This is an endpoint shaped by one screen, which API rule A5 discourages;
it exists because the alternative was that composition in every portal.

##### Related components (by ID)

- `cpt-studio-component-organizations-rollups` — its rows
- `cpt-studio-component-usage` — priced usage through `OrganizationUsage`
- `cpt-studio-component-tasks` — recent runs through `RecentRuns`
- `cpt-studio-component-artifact-ingest` — open pull requests through `OpenPullRequests`
- `cpt-studio-component-user` — `OrganizationRoster` (members, subjects, names), `MemberAliases`
- `cpt-studio-component-components-catalog-registry` — open decisions through `Registry`

### 3.3 API Contracts

- [x] `p2` - **ID**: `cpt-studio-interface-organizations-rest`

- **Contracts**: `cpt-studio-interface-rest-api`
- **Technology**: REST/OpenAPI through `api_gateway`
- **Location**: [`studio-backend/docs/api-contract.json`](../../studio-backend/docs/api-contract.json)

**Endpoints Overview**:

| Method | Path | Description | Stability |
|--------|------|-------------|-----------|
| `POST` | `/studio-organizations/v1/organizations` | Create one and own it, or finish one with `organization_id` | stable |
| `DELETE` | `/studio-organizations/v1/organizations/{org_id}` | Delete it (its owner or a platform administrator); refused with `NOT_EMPTY` while it holds workspaces or projects, unless `cascade=true` | stable |
| `DELETE` | `/studio-organizations/v1/workspaces?workspace_id=` | Delete a workspace (`people.manage`); `NOT_EMPTY` while it holds projects, unless `cascade=true` | unstable |
| `DELETE` | `/studio-organizations/v1/projects?project_id=` | Delete a project (`people.manage`): its IDE sessions end, then its tenant, then graph-storage offboards the tenant's graph (`503` naming the project when it cannot be asked: delete it again); repositories and cluster namespaces stay | unstable |
| `GET` | `/studio-organizations/v1/capabilities` | Whether a person may create an organization here | stable |
| `GET` | `/studio-organizations/v1/access-catalogue` | Every privilege id the PDP understands, the core's and the switched-on kits', and the seeded role ladder; no labels for the core's, the kits' own words for theirs (`kit_privileges`, optional) | stable |
| `GET` | `/studio-organizations/v1/rollups` | The portfolio, or one workspace or project; every count nullable | stable |
| `GET` | `/studio-organizations/v1/overview?organization_id=` | One organization for its leaders: needs, spend vs last month, workspaces worst first, money, stuck work, idle people | unstable |
| `GET` | `/studio-organizations/v1/logo?organization_id=` | Its logo, read as the caller; 404 when none | unstable |
| `PUT` | `/studio-organizations/v1/logo?organization_id=` | Set it: PNG, JPEG, WebP or GIF up to 256 KiB, by whoever holds `access.manage` | unstable |
| `DELETE` | `/studio-organizations/v1/logo?organization_id=` | Remove it; the portal shows the initial again | unstable |
| `POST` | `/studio-organizations/v1/project-creations` | Check a project's creation as the caller and queue it as one run (202: `run_id`, `project_id`, the steps) | unstable |
| `GET` | `/studio-organizations/v1/project-creations/{run_id}?organization_id=` | Where it stands: the run's state and each step's | unstable |

### 3.4 Internal Dependencies

| Dependency Gear | Interface Used | Purpose |
|-------------------|----------------|----------|
| `cpt-studio-component-account-management` | SDK client | Create, read, list and delete tenants |
| `cpt-studio-component-user` | `AssignmentRecorder`, `MembershipEvictor`, `OrgAuthority`, `OrganizationRoster` | Owner membership and grant, eviction, the deletion gates, the team count |
| `cpt-studio-component-session` | `ProjectSessionsClientV1` (optional) | End a deleted project's IDE sessions |
| `cpt-studio-component-access-config` | `access_config` module | Read the access model and project grants for the team count; the privilege catalogue |
| `cpt-studio-component-documents` | `DocumentCounter` (optional) | Rollup counts |
| `cpt-studio-component-artifact-ingest` | `ArtifactCounter`, `ProjectSignalSource`, `OpenPullRequests` (optional) | Rollup counts and activity; the overview's stuck work |
| `cpt-studio-component-usage` | `OrganizationUsage` (optional) | The overview's spend |
| `cpt-studio-component-tasks` | `RecentRuns` (optional) | The overview's refused connections |
| `cpt-studio-component-components-catalog-registry` | `Registry` (optional) | The overview's open decisions |
| `cpt-studio-component-tasks` | `TaskQueue`, the task registry | A project's creation as one run |
| `cpt-studio-component-git-proxy` | the `repository` creation step (`creation::CreationStep`) | A creation's repository |
| `cpt-studio-component-product` | the `scaffold` creation step (`creation::CreationStep`) | A creation's starter gear |
| `cpt-studio-component-documents` | `ProjectDocuments` | A creation's PRD |
| `cpt-studio-component-kits` | `ProjectKitRequests` | A creation's kits |
| `cpt-studio-component-connector` | `connection_by_id`, `check_owned` | A creation's connections, checked as the caller |

The rollup sources are resolved in the REST phase and each is optional; without
account-management the rollups answer 503. The kits' row contributors find
their counters on the ClientHub when asked. The overview resolves its other
sources per request, since several publish in their own REST phase.

### 3.5 External Dependencies

None.

### 3.6 Interactions & Sequences

#### Create an organization

**ID**: `cpt-studio-seq-organizations-create`

**Actors**: `cpt-studio-actor-member`

```mermaid
sequenceDiagram
    participant M as Member
    participant O as studio-organizations
    participant AM as account-management
    participant U as studio-user
    M->>O: POST /organizations (name[, organization_id])
    O->>AM: create tenant under the platform root (or read it on resume)
    O->>U: record_creation(ctx, subject, org)
    U->>U: membership — owner, source creation
    U->>AM: owner grant on the person, in the access config
    O-->>M: id, name
```

**Description**: A failure after the tenant is a 500 that names the
organization and the step; repeating with that id finishes it.

#### Create a project

**ID**: `cpt-studio-seq-organizations-project-create`

**Actors**: `cpt-studio-actor-member`

```mermaid
sequenceDiagram
    participant M as Member (portal or agent)
    participant O as studio-organizations
    participant T as studio-tasks
    participant H as project_create (as the service)
    participant G as account-management, product, documents, kits
    M->>O: POST /project-creations (workspace, name, sources, repository, ...)
    O->>G: as the caller: workspace reachable, connections the org's own, not personal
    O->>T: enqueue organizations.project_create (plan, asked_by) in the organization
    O-->>M: 202 run_id, project_id, steps
    T->>H: run (recorded steps, if any)
    loop each step not done
        H->>G: tenant / config / repository / sources / scaffold / prd / kits
        H->>T: record the step (progress → task.progress studio-event)
    end
    T-->>M: task.succeeded (or task.failed; POST /runs/{id}/retry continues)
```

**Description**: The plan is approved as the caller and executed as the
service scoped to the organization and the new project
(`cpt-studio-principle-organizations-project-create-on-behalf`). The portal's
New project dialog starts the run, shows its steps, and opens the project
when it succeeds.

### 3.7 Database schemas & tables

None. The gear stores nothing.

### 3.8 Deployment Topology

In-process in the one `studio-backend` binary: gear `studio-organizations`,
capabilities `[rest]`, deps `account_management`, config section
`gears.studio-organizations`.

## 4. Additional context

`cpt-studio-seq-create-project` is the next step down: a project is created
in a workspace by this gear's run (`cpt-studio-seq-organizations-project-create`);
the portal only asks for it and shows its progress.

## 5. Traceability

- **PRD**: [Constructor Studio](../prd/constructor-studio.md)
- **Design**: [Constructor Studio](constructor-studio.md)
- **ADRs**: [ADR index](../adr/README.md)
- **Code**: [`studio-backend/src/organizations/`](../../studio-backend/src/organizations/)
