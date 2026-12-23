---
type: feature
status: draft
owner: studio-team
---

# Feature: Project artifacts

- [ ] `p1` - **ID**: `cpt-studiofrontend-featstatus-project-artifacts`

- [ ] `p1` - `cpt-studio-feature-project-artifacts`

## Table of Contents

<!-- toc -->

- [1. Feature Context](#1-feature-context)
  - [1.1 Overview](#11-overview)
  - [1.2 Purpose](#12-purpose)
  - [1.3 Actors](#13-actors)
  - [1.4 References](#14-references)
- [2. Actor Flows (CDSL)](#2-actor-flows-cdsl)
  - [Browse a project's artifacts](#browse-a-projects-artifacts)
  - [Create a project from repositories and land on its artifacts](#create-a-project-from-repositories-and-land-on-its-artifacts)
- [3. Processes / Business Logic (CDSL)](#3-processes--business-logic-cdsl)
  - [Build the artifact rows](#build-the-artifact-rows)
  - [Decide whether this is a first import](#decide-whether-this-is-a-first-import)
  - [Sync the project's repositories](#sync-the-projects-repositories)
  - [Decide which sources can be synced](#decide-which-sources-can-be-synced)
  - [Add repositories to a project's import](#add-repositories-to-a-projects-import)
  - [Find a project's import again](#find-a-projects-import-again)
  - [Cancel or retry a repository's sync](#cancel-or-retry-a-repositorys-sync)
- [4. States (CDSL)](#4-states-cdsl)
  - [Import State Machine](#import-state-machine)
- [5. Definitions of Done](#5-definitions-of-done)
  - [The project's rail lives inside the project frame](#the-projects-rail-lives-inside-the-project-frame)
  - [The table is the prototype's five columns](#the-table-is-the-prototypes-five-columns)
  - [Filtering, ordering and paging belong to the gear](#filtering-ordering-and-paging-belong-to-the-gear)
  - [The header counts the project, not the filter](#the-header-counts-the-project-not-the-filter)
  - [Updated shows a time or says where the row came from](#updated-shows-a-time-or-says-where-the-row-came-from)
  - [Reads are scoped to the project](#reads-are-scoped-to-the-project)
  - [A repository is the unit of sync and of retry](#a-repository-is-the-unit-of-sync-and-of-retry)
  - [Only a provider that can sync is asked to](#only-a-provider-that-can-sync-is-asked-to)
  - [Repositories added to a project join its import](#repositories-added-to-a-project-join-its-import)
  - [An import in flight is found again](#an-import-in-flight-is-found-again)
  - [Every repository's sync is shown and can be stopped or retried](#every-repositorys-sync-is-shown-and-can-be-stopped-or-retried)
  - [A first import is recognised from data](#a-first-import-is-recognised-from-data)
  - [A created project opens](#a-created-project-opens)
  - [Opening a file is the shell's to answer](#opening-a-file-is-the-shells-to-answer)
  - [Nothing is invented where the gear is silent](#nothing-is-invented-where-the-gear-is-silent)
- [6. Acceptance Criteria](#6-acceptance-criteria)

<!-- /toc -->

## 1. Feature Context

### 1.1 Overview

What a project works on, as one table: the repositories attached to it and the
issues, pull requests and files pulled out of them by the artifact-ingest gear.
The project's own Studio documents, the files uploaded to it (#693), come first.
The table is the project's second section, reached from its Artifacts tab
under the project's header (`cpt-studiofrontend-dod-shell-levels-shell-draws`).
The tab is the Git collaboration kit's (`project-git`), drawn by an entry of
its MFE (`activity-mfe`, `kits/project-git/mfe`, entry `artifacts`) that a
link to `/projects/artifacts` mounts alone, without the project frame (#1201).
A project created from existing
repositories lands here directly, and the table fills while the import runs.

### 1.2 Purpose

`project-create.md` ends at a created tenant with its repositories written into
`cf.studio.project.config.v1~`. Nothing then reads them: the project screen has
one working section (Settings) and six placeholders, and the portal has never
called the artifact gear at all. This feature is the first of those six, and the
first frontend caller of `studio-artifact-ingest`.

It also closes the create flow. Today the wizard writes the project, refreshes
the list and closes; the member is returned to the list they started from, with
no indication that anything is being fetched — because nothing is: no sync is
ever requested. Here the created project opens, lands on this section, and the
sync of its repositories starts.

**Assumptions fixed here**, because the mockups promise data the gear does not
have and the choice changes the code:

- **The unit of sync is a repository.** `POST /sync` takes one
  `repo_full_path`, and nothing anywhere records which individual files failed:
  a failed file phase is a warning plus an empty list and a *successful* task,
  both truncations of a large repository — the gear's own ten-thousand-file
  ceiling and the provider's truncation of the tree it answers with — leave no
  trace, and a missing file is simply a node that does not exist. Re-syncing a
  repository is therefore the only recovery the system can express, and it is
  cheap — a file node's identity is `uuid5(connector, repo, "file", path)`, so a
  repeat upserts.
- **The files come from the connector's tree API.** `POST /sync` chooses its
  file source in three steps: the IDE's shared checkout when it is told where to
  look, then its own shallow clone when a volume is configured for one, then the
  provider's tree API. This feature does not tell it where to look, so the third
  is what runs — and it is the only one of the three that is reachable today
  anyway: the first needs a directory name that a project's stored sources do
  not have (they are `connection_id`, `full_path`, `clone_url`, and nothing in
  this portal yet opens an IDE session that would establish the convention), and
  the second is off unless a work directory is configured, which no deployment
  here configures. Two consequences are accepted rather than worked around.
  Files arrive as metadata — path, size, sha — with no text and no commit, so
  nothing in this table quotes a file's contents; and the file phase costs two
  provider calls per repository rather than one per file, which is why it is not
  what the concurrency bound below is protecting.
- **The table's columns are the prototype's, not the mockup's.** Name,
  repository, path, sync, updated. The mockup's `KIND` column — Architecture,
  Specification, Service, Release, Test run, Review — has no source: the gear
  stores eight node types (`repo`, `file`, `issue`, `pull_request`, `user`,
  `comment`, `commit`, `spec_finding`) and nothing that classifies a document.
  Type survives as the row's leading icon, where being approximate costs
  nothing.
- **Which node types are rows is the gear's to decide, not the client's to
  enumerate.** Four of the eight belong in this table — `repo`, `file`,
  `issue`, `pull_request`. The other four are not artifacts a member browses: a
  `user` is an author, a `spec_finding` is a judgement *about* an artifact, and
  `comment` and `commit` are pulled and stored on every sync with nothing to
  gate them, in numbers that dwarf the rows they attach to. But naming that set
  on the wire would make it the client's list to keep correct, and a ninth node
  type would then land in a row with no name and no path on the day the gear
  adds it. So the listing asks for no type at all: `GET /nodes` answers with the
  kinds it holds for browsing, narrowed before it pages, which is the only place
  a narrowing and a `total` can agree. `type` survives on one call only — the
  repository lookup below, which asks a different question ("which repositories
  does this project have"), not a filter over the table.
- **The page comes from the gear, and so does everything a page depends on.**
  `GET /nodes` takes `offset`, `limit`, `repo`, `q` and `sort`, and answers with
  `total` beside the page. That closes the earlier arrangement, where the table
  paged what it held: the client never saw past the gear's default first fifty
  nodes, which left rows unnamed once their repository node fell off the end and
  made a project look half-synced. A page of an unordered set is not a page and
  a filter over one page is not a filter, so ordering and filtering moved with
  it rather than after it. What stays on the client is where the member is —
  which page, which repository, what they typed.
- **The header counts the project, the table counts the filter.** They are
  allowed to disagree while a filter is on; the search field next to them is the
  explanation.
- **A first import is recognised from data, not from a flag.** The screen does
  not need to be told that a project was just created; it asks whether the
  project has sources and no artifacts yet. Before it answers, it asks the gear
  for the project's syncs still queued or running, so a sync another tab started
  is shown rather than started again. One thing is remembered outside the data:
  which projects, and which of their repositories, this tab has already asked a
  sync for, in the tab's session storage. The gear lists only the runs still in
  flight, so without it a reload after every run had failed would enqueue every
  repository again.
- **Only a provider that can sync is asked to.** The GitLab and Bitbucket
  drivers list repositories and do nothing else: `POST /sync` accepts their
  repositories, and the run then fails on its first step and is retried five
  times before it gives up. So the portal asks only for GitHub repositories, and
  records the others as unsyncable, saying their provider does not expose files
  yet. The list of providers that can sync is the portal's until the gear says it.
- **Repositories added to a project join its import.** Asking to sync the
  project's sources replaces the import's lines and ends its watch, which is
  right for Sync repositories. A repository attached later (#687), or synced on
  its own (#686), is added beside the others instead, and the runs already
  watched keep their lines.
- **The import runs in an effect, and it talks to the gear.** Effects in this
  MFE otherwise carry no HTTP; reads go through `useApiQuery` and writes through
  `useApiMutation`. An import is the exception because it outlives the component
  that asked for it: the member may leave the section or the project while the
  tasks run, and a mutation hook would be unmounted with them.
- **The rows algorithm stays unchecked.** Its findings step has no source yet,
  so the algorithm is not marked implemented and carries no code markers; the
  rest of it is what `buildArtifactRows` does.
- **No progress stepper.** The gear reports phases and a `stored` count, so a
  five-stage stepper is buildable for four of its five stages — but the row
  count in the header climbs from the same data, and one moving number is enough
  for the first cut. Each repository's state, phase and counts are kept in the
  store; showing them, with Cancel and Retry, belongs to the project's Sources
  tab, which exists since #683 and gets its rows with #685–#688.
- **A run is watched on the event stream, not polled.** Every `studio-tasks`
  run publishes its transitions as `task.*` events on the tenant's
  `studio-events` stream ([D2](../api-conventions.md#d-long-running-work)), and
  the cursor is read before the first sync is requested (D3), so the stream
  replays whatever a run did before it opened. A run that joins a stream
  already open is read once with `GET /runs/{id}`, and runs are read on an
  interval only once the stream cannot be opened, cannot replay what it
  missed, or ends, or that one read fails. There is no watch window: the gear
  runs one repository's sync at a time (`INGEST_SLOT`, studio-web#563), so a
  project's last repository can start long after its first, and a window
  measured from the request would stop watching it before it begins.
- **The run client is shared.** The `studio-tasks` and `studio-events`
  services and the run follower live in `@constructor-studio/mfe-shared`, and
  the shell's editor session follows its runs through the same follower. The
  SSE transport (`SseAuthPlugin`) stays in the shell's library and is imported
  by package name.

**Requirements**: `cpt-studio-fr-artifact-ingest`

**Principles**: `cpt-studio-principle-prove-before-show`

### 1.3 Actors

Actor ids are defined in the [PRD](../prd/constructor-studio.md); a gear taking part is cited by its design component id.

| Actor | Role in Feature |
|-------|-----------------|
| **Member** (`cpt-studio-actor-member`) | A signed-in member with the project in scope. Browses the artifacts, filters them, and re-runs a sync. |
| **Artifact gear** (`cpt-studio-component-artifact-ingest`) | `studio-artifact-ingest`. Pulls repositories into the graph as typed GTS nodes and reports the progress of each pull. |

### 1.4 References

- **PRD**: [PRD](../prd/constructor-studio.md)
- **Design**: [DESIGN](../design/constructor-studio.md)
- **Decomposition**: [DECOMPOSITION](../decomposition/constructor-studio.md), entry `cpt-studio-feature-project-artifacts`
- **ADR**: [ADR-0008 — simplified navigation shell](../adr/0008-simplified-navigation-shell.md) — the project's rail lives inside the project frame, not in the shell
- **ADR**: [ADR-0010 — a project is an AM tenant](../adr/0010-projects-are-am-tenants.md) — what `scope` addresses
- **ADR**: [ADR-0028 — the address decides where the shell is](../adr/0028-the-address-decides-where-the-shell-is.md) — the router an opened file will navigate on
- **Feature**: [Create a project](project-create.md) — writes the sources this feature syncs
- **Feature**: [Workspaces in scope](workspace-scope.md) — the parent tenant tagged onto every synced node
- **Feature**: [Connect a source host](connection-create.md) — holds the `secret_ref` a sync needs
- **Feature**: [The project's sources](project-sources.md) — attaches repositories after creation, whose syncs join the import
- **Dependencies**: `studio-artifact-ingest` (`/cf/studio-artifact-ingest/v1`), `studio-tasks` (`/cf/studio-tasks/v1`), `studio-events` (`/cf/studio-events/v1`), account-management (`/cf/account-management/v1`), studio-connector (`/cf/studio-connector/v1`)
- **Prerequisite**: `@gears-frontx/ui-kit` at `0.4.0-alpha.1` or later, for `DataTable` and `Sidebar`

## 2. Actor Flows (CDSL)

Unchecked on purpose, for the reason stated in `project-create.md`: a checked
flow obliges every instruction to carry a code marker, and these span the
wizard, the shell's context channel and the project frame. Their evidence is the
acceptance criteria in section 6; the implementation claims they rest on are the
Definitions of Done, which are traced.

**Use case**: see what a project works on.

### Browse a project's artifacts

- [ ] `p1` - **ID**: `cpt-studiofrontend-flow-project-artifacts-browse`

**Actor**: Member

**Success Scenarios**:
- The artifacts of the open project are listed, with their repository, path and sync state, newest first.

**Error Scenarios**:
- The gear is unreachable or refuses; the section says so and offers a retry, and the project's tabs keep working.
- The project has sources but nothing ingested and no import running; the section says the sources have not been synced and offers to sync them.
- The project has no sources at all; the section says so and does not offer a sync.

**Steps**:
1. [ ] - `p1` - Member opens a project - `inst-1`
2. [ ] - `p1` - The project's tabs show its sections under the project's header - `inst-2`
3. [ ] - `p1` - Member activates Artifacts - `inst-3`
4. [ ] - `p1` - Run `cpt-studiofrontend-algo-project-artifacts-rows` for the project in scope - `inst-4`
5. [ ] - `p1` - **IF** the read fails - `inst-5`
   1. [ ] - `p1` - **RETURN** the section reports the failure and offers a retry - `inst-6`
6. [ ] - `p1` - **IF** there are no artifacts - `inst-7`
   1. [ ] - `p1` - **RETURN** the section distinguishes "no sources", "sources not synced" and "import running" - `inst-8`
7. [ ] - `p1` - Show the project's totals in the header and the rows in the table - `inst-9`
8. [ ] - `p1` - Member narrows the rows by repository or by text, or asks for another page - `inst-10`
9. [ ] - `p1` - **RETURN** the gear answers with that page of the narrowed set, and a narrowing starts again from the first page - `inst-11`

### Create a project from repositories and land on its artifacts

- [ ] `p1` - **ID**: `cpt-studiofrontend-flow-project-artifacts-import`

**Actor**: Member

**Success Scenarios**:
- The created project is open on its Artifacts section, and rows appear as the repositories are pulled in.

**Error Scenarios**:
- The project is created but never opens; it is in the list and opening it by hand reaches the same state, because the state is derived from data rather than from the creation.
- A repository's sync fails; its rows are absent and the failure is reported against it, while the other repositories finish.
- Every repository's sync fails; the section reports it and offers a sync, and does not retry on its own.

**Steps**:
1. [ ] - `p1` - Member picks repositories in the wizard and confirms - `inst-1`
2. [ ] - `p1` - Run the write in `project-create.md` - `inst-2`
3. [ ] - `p1` - Announce the created project to the shell as opened, then unmount the wizard - `inst-3`
4. [ ] - `p1` - The shell publishes the project as selected and the project frame opens it - `inst-4`
5. [ ] - `p1` - Run `cpt-studiofrontend-algo-project-artifacts-first-import` - `inst-5`
6. [ ] - `p1` - **IF** this is not a first import - `inst-6`
   1. [ ] - `p1` - **RETURN** the project opens on its first section and nothing is synced - `inst-7`
7. [ ] - `p1` - Open the project tab whose kit claims the first import in its manifest (`presentation.landing`), Artifacts, through the shell; with none, stay on the section that is open - `inst-8`
8. [ ] - `p1` - Run `cpt-studiofrontend-algo-project-artifacts-sync` for the project's sources - `inst-9`
9. [ ] - `p1` - **RETURN** the table fills as nodes reach the graph, and stops changing when every task has settled - `inst-10`

## 3. Processes / Business Logic (CDSL)

### Build the artifact rows

- [ ] `p2` - **ID**: `cpt-studiofrontend-algo-project-artifacts-rows`

**Input**: the project tenant in scope, the chosen repository, the search text and the wanted page

**Output**: the rows of that page, the project's totals, or the reason the read failed

**Steps**:
1. [ ] - `p1` - `API: GET /cf/studio-artifact-ingest/v1/nodes?scope={project}&sort=updated&limit&offset(&repo&q)` for the wanted page - `inst-1`
2. [ ] - `p1` - **IF** the gear refuses or is unavailable - `inst-2`
   1. [ ] - `p1` - **RETURN** the refusal; no partial table is shown - `inst-3`
3. [ ] - `p1` - `API: GET /cf/studio-artifact-ingest/v1/nodes?scope={project}&type=repo` for the repositories in scope, so a row can name its repository and the filter can offer it - `inst-4`
4. [ ] - `p1` - Take the kinds the gear answered with as the rows; no type is asked for and none is dropped once the page is cut - `inst-5`
5. [ ] - `p1` - Index the findings by the node they are about, so a row knows how many are open - `inst-6`
6. [ ] - `p1` - For each artifact node, derive its name, repository, path, sync state, and either a timestamp or the label naming where the row came from - `inst-7`
7. [ ] - `p1` - Keep the order the gear answered in; it is global across pages and the client has no standing to re-sort it - `inst-8`
8. [ ] - `p1` - `API: GET /cf/studio-artifact-ingest/v1/nodes?scope={project}&limit=1` for the project's own total, which no filter may move - `inst-9`
9. [ ] - `p1` - **RETURN** the page's rows, after the project's own Studio documents that fall on the page, the filtered total the paginator counts against, and the project's total, both counting the documents - `inst-10`

### Decide whether this is a first import

- [x] `p2` - **ID**: `cpt-studiofrontend-algo-project-artifacts-first-import`

**Input**: the project tenant in scope

**Output**: whether the project's sources have yet to be pulled in

**Steps**:
1. [x] - `p1` - Read the project's configured sources - `inst-1`
2. [x] - `p1` - **IF** there are none - `inst-2`
   1. [x] - `p1` - **RETURN** no; there is nothing to import - `inst-3`
3. [x] - `p1` - Read the project's artifacts, reusing the answer the section needs anyway - `inst-4`
4. [x] - `p1` - **IF** any artifact exists - `inst-5`
   1. [x] - `p1` - **RETURN** no; the sources have been pulled in at least once - `inst-6`
5. [x] - `p1` - **IF** the gear has not yet been asked for the project's syncs in flight since the project opened (`cpt-studiofrontend-algo-project-artifacts-sync-resume`) - `inst-10`
   1. [x] - `p1` - **RETURN** not yet; a first import another tab started gets its lines here and is not started again, since nothing is stored until its first object lands - `inst-11`
6. [x] - `p1` - **IF** a sync for this project has already been attempted in this tab, by the store or by its session storage - `inst-7`
   1. [x] - `p1` - **RETURN** no; an attempt that produced nothing is not repeated on its own - `inst-8`
7. [x] - `p1` - **RETURN** yes - `inst-9`

### Sync the project's repositories

- [x] `p2` - **ID**: `cpt-studiofrontend-algo-project-artifacts-sync`

**Input**: the project's configured sources, the project tenant and its workspace

**Output**: the outcome of each repository's pull

**Steps**:
1. [x] - `p1` - Run `cpt-studiofrontend-algo-project-artifacts-sync-request` for the project's sources - `inst-1`
2. [x] - `p1` - Replace the import's lines with one per source: queued for a repository to sync, unsyncable with its reason for the rest. End the watch of an earlier import - `inst-2`
3. [x] - `p1` - Record the attempt, for the project and for each of the request's repositories, in the store and in the tab's session storage - `inst-3`
4. [x] - `p1` - `API: GET /cf/studio-events/v1/events?after_seq=0&limit=1` for the tenant's cursor, before the first sync is requested - `inst-4`
5. [x] - `p1` - `API: POST /cf/studio-artifact-ingest/v1/sync (provider, base_url, secret_ref, repo_full_path, project, workspace)` for each repository to sync, a bounded number at a time - `inst-5`
6. [x] - `p1` - `API: GET /cf/studio-events/v1/stream` from the cursor, keeping the `task.*` events whose subject is one of the runs - `inst-6`
7. [x] - `p1` - `API: GET /cf/studio-tasks/v1/runs/{id}` once for a run that joins the stream after it opened; the stream's replay from the cursor covers the rest - `inst-7`
8. [x] - `p1` - **IF** the stream cannot be opened, cannot replay what it missed, or ends, or the read of a run joining it fails - `inst-8`
   1. [x] - `p1` - `API: GET /cf/studio-tasks/v1/runs/{id}` for the runs not yet settled, on an interval, for the rest of the import - `inst-9`
9. [x] - `p1` - Report each run's state, phase and counts onward; a run waiting for another repository's sync is reported as queued - `inst-10`
   1. [x] - `p1` - **IF** a run starts or settles, the read of the project's repositories re-issues itself; **IF** its stored count has grown, the reads of the artifacts do, at most once every two seconds. The import does not reach into their cache - `inst-11`
10. [x] - `p1` - **IF** the gear no longer knows a run, or five reads in a row go unanswered - `inst-12`
    1. [x] - `p1` - Treat it as lost rather than pending, and stop asking about it - `inst-13`
11. [x] - `p1` - **IF** a run failed or was cancelled - `inst-14`
    1. [x] - `p1` - Keep its reason against its repository, and do not resubmit it - `inst-15`
12. [x] - `p1` - **RETURN** when no run is left unsettled. Nothing ends the watch early but a change of the project in scope - `inst-16`

### Decide which sources can be synced

- [x] `p2` - **ID**: `cpt-studiofrontend-algo-project-artifacts-sync-request`

**Input**: the sources to sync and the organization's connections

**Output**: the repositories to sync, each with what the gear needs to pull it, and the ones that cannot be synced, each with its reason

**Steps**:
1. [x] - `p1` - **FOR EACH** source - `inst-1`
   1. [x] - `p1` - Resolve its connection, for the provider, the installation root and the credential reference the gear needs - `inst-2`
   2. [x] - `p1` - **IF** the connection cannot be resolved - `inst-3`
      1. [x] - `p1` - Record the repository as unsyncable: its connection is gone - `inst-4`
   3. [x] - `p1` - **ELSE IF** the provider is not one whose driver can sync (GitHub today) - `inst-5`
      1. [x] - `p1` - Record the repository as unsyncable: its provider does not expose files yet - `inst-6`
   4. [x] - `p1` - **ELSE** - `inst-7`
      1. [x] - `p1` - Keep the repository to sync - `inst-8`
2. [x] - `p1` - **RETURN** the repositories to sync and the unsyncable ones - `inst-9`

### Add repositories to a project's import

- [x] `p2` - **ID**: `cpt-studiofrontend-algo-project-artifacts-sync-add`

**Input**: the repositories to sync and the unsyncable ones, from `cpt-studiofrontend-algo-project-artifacts-sync-request`, with the project tenant and its workspace

**Output**: the outcome of each added repository's pull, beside the import's other repositories

**Steps**:
1. [x] - `p1` - Leave out a repository whose line is queued or running already, so it is not requested twice - `inst-1`
2. [x] - `p1` - Add a line for each of the others: queued, or unsyncable with its reason. A settled line of the same repository is replaced; every other line is kept - `inst-2`
3. [x] - `p1` - Record the attempt, for the project and for each of the request's repositories, in the store and in the tab's session storage - `inst-3`
4. [x] - `p1` - Keep the project's watch if one is open, and open one if not - `inst-4`
5. [x] - `p1` - Request and follow each added repository's sync as `cpt-studiofrontend-algo-project-artifacts-sync` does from its cursor on: the cursor, the bounded requests, the stream and the reads - `inst-5`
6. [x] - `p1` - **RETURN** when the added runs have settled; the import settles when every line has - `inst-6`

### Find a project's import again

- [x] `p2` - **ID**: `cpt-studiofrontend-algo-project-artifacts-sync-resume`

**Input**: the project the project frame has just opened

**Output**: a line and a watch for each sync the gear still has queued or running for the project, and the project's import marked as looked up

**Steps**:
1. [x] - `p1` - **IF** the project's import is watched already, mark it looked up and **RETURN**: this tab follows it - `inst-1`
2. [x] - `p1` - `API: GET /cf/studio-events/v1/events?after_seq=0&limit=1` for the tenant's cursor, before the runs are listed - `inst-2`
3. [x] - `p1` - `API: GET /cf/studio-tasks/v1/runs?task_type=artifact.ingest&state=queued` and `&state=running`, one page of each - `inst-3`
4. [x] - `p1` - **IF** the listing fails, mark the import looked up and **RETURN** with it as it was; the screen then decides from its own data, as before this lookup existed - `inst-8`
5. [x] - `p1` - Keep the runs whose payload names this project; **IF** none is left, mark the import looked up and **RETURN** with it as it was - `inst-4`
6. [x] - `p1` - Give each of their repositories a line with its run, queued or running as the gear says, and keep every other line. Record the attempt as `cpt-studiofrontend-algo-project-artifacts-sync` does, and mark the import looked up - `inst-5`
7. [x] - `p1` - Follow those runs from the cursor as `cpt-studiofrontend-algo-project-artifacts-sync` does: the stream, the reads, and the reads of the repositories and the artifacts re-issued as runs move - `inst-6`
8. [x] - `p1` - **RETURN** when they have settled - `inst-7`

Looked up holds until the project closes. The first import
(`cpt-studiofrontend-algo-project-artifacts-first-import`) and the sync of the
sources the graph does not have (`cpt-studiofrontend-algo-project-sources-sync-missing`)
wait for it.

### Cancel or retry a repository's sync

- [x] `p2` - **ID**: `cpt-studiofrontend-algo-project-artifacts-run-control`

**Input**: a repository row and the run that syncs it

**Output**: the row's new state, or the gear's refusal against it

**Steps**:
1. [x] - `p1` - **IF** the member cancels a queued or running sync - `inst-1`
   1. [x] - `p1` - `API: POST /cf/studio-tasks/v1/runs/{id}/cancel` - `inst-2`
   2. [x] - `p1` - Record the repository as cancelling until the run's terminal event; the gear finishes the work it started before it records the cancel - `inst-3`
   3. [x] - `p1` - **IF** the gear refuses because the run has already ended, wait for that event; it is not an error - `inst-4`
2. [x] - `p1` - **IF** the member retries a failed or cancelled sync that has a run - `inst-5`
   1. [x] - `p1` - `API: POST /cf/studio-tasks/v1/runs/{id}/retry` - `inst-6`
   2. [x] - `p1` - Record the repository as queued and keep watching the same run; a retry puts the run back on the queue rather than starting another - `inst-7`
3. [x] - `p1` - **IF** the gear refuses either, keep the repository's state, record the refusal against it and emit it for the Sources section's notification (`mfe/artifacts/cancel-refused`, `mfe/artifacts/retry-refused`; `cpt-studiofrontend-dod-project-sources-menu-refusals`) - `inst-8`
4. [x] - `p1` - **RETURN** the row's state - `inst-9`

## 4. States (CDSL)

### Import State Machine

- [ ] `p2` - **ID**: `cpt-studiofrontend-state-project-artifacts-import`

**States**: Idle, Running, Settled, Failed

**Initial State**: Idle

**Transitions**:
1. [ ] - `p1` - **FROM** Idle **TO** Running **WHEN** the section opens on a project whose sources have not been pulled in - `inst-1`
2. [ ] - `p1` - **FROM** Idle **TO** Running **WHEN** the member asks for a sync - `inst-2`
3. [ ] - `p1` - **FROM** Running **TO** Settled **WHEN** every task has succeeded - `inst-3`
4. [ ] - `p1` - **FROM** Running **TO** Failed **WHEN** every task has failed, been cancelled or been lost - `inst-4`
5. [ ] - `p1` - **FROM** Running **TO** Settled **WHEN** some tasks succeeded and some failed; the failures are reported against their repositories - `inst-5`
6. [ ] - `p1` - **FROM** Failed **TO** Running **WHEN** the member asks for a sync again - `inst-6`
7. [ ] - `p1` - **FROM** Running **TO** Idle **WHEN** the project in scope changes; the tasks outlive the screen on the server and are no longer watched until the project opens again. The attempt stays recorded, so returning does not restart it - `inst-7`
8. [ ] - `p1` - **FROM** Settled **TO** Running **WHEN** the member retries a repository's sync - `inst-8`
9. [ ] - `p1` - **FROM** Failed **TO** Running **WHEN** the member retries a repository's sync - `inst-9`
10. [ ] - `p1` - **FROM** Idle **TO** Running **WHEN** repositories are added to the project's import - `inst-10`
11. [ ] - `p1` - **FROM** Settled **TO** Running **WHEN** repositories are added to the project's import - `inst-11`
12. [ ] - `p1` - **FROM** Failed **TO** Running **WHEN** repositories are added to the project's import - `inst-12`
13. [ ] - `p1` - **FROM** Idle **TO** Running **WHEN** the project opens and the gear still has syncs queued or running for it - `inst-13`

## 5. Definitions of Done

### The project's rail lives inside the project frame

- [ ] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-rail`

**Superseded by `cpt-studiofrontend-dod-shell-levels-shell-draws`.** The rail is
the shell's now, for every level, and `ProjectRail` is deleted — so this DoD is
no longer in force and carries no code marker. What the MFE kept is its section
state and the sections themselves; what it lost is the drawing of navigation.
The rest of this DoD is left standing because the geometry it measured off the
prototype is what the shell's rail was built from.

The system **MUST** render the project's section navigation inside the project
frame as an icon rail that widens into a labelled flyout on pointer hover **and**
on keyboard focus, **MUST** overlay the content rather than displace it, and
**MUST NOT** extend past the frame into the shell's own chrome.

ADR-0008 puts this rail inside the project, not in the shell, so it is this
MFE's to draw — and its geometry is the prototype's, not ADR-0008's: the ADR
describes a 232px column that is always open, while the design has moved to a
48px icon rail that widens to 240px, with 40px rows, 20px icons and a rule
between the six sections a member browses and the settings below them. Those
numbers are measured off the prototype, not taken from the ADR's prose.

The kit's sidebar gives the two widths and the collapsed-only tooltips for free,
but two of its properties have to be answered here:

- Its panel is `position: fixed`, which resolves against the viewport. Inside a
  bounded box — which the project frame is, and a shadow root at that — it
  escapes the box unless an ancestor establishes a containing block for fixed
  descendants. Without that the rail covers the top bar.
- It offers a click trigger and no hover mode. Hover and focus are wired here,
  over the same open state the trigger would have used, so there is one source
  of truth for whether the rail is open.

A third property is not a hover mode but a layout one: expanding grows the panel
*and* the spacer that reserves its width in flow, which would displace the
content this DoD requires it to overlay. The column is therefore pinned to the
icon width and clips the spacer, leaving only the out-of-flow panel free to grow.

Retuning it to the prototype goes through the kit's own tokens wherever one
exists — `--sidebar-width`, `--control-height-sm`, `--radius-md`, `--sidebar`,
`--sidebar-accent` — because an inherited custom property cannot lose a
specificity race. Where a rule is unavoidable its selector is one step more
specific than the kit's, since a tie is settled by load order and nothing
guarantees that order. One difference from the prototype is accepted rather
than fought: the kit reveals a label with `display: none`, so it appears at once
where the prototype fades it in, and reproducing the fade would mean targeting
the kit's own hashed class names.

The sections are the eight the navigation state already declares. Only the
section changes; the open project does not, so widening the rail never re-reads
anything.

**Implements**:
- `cpt-studiofrontend-flow-project-artifacts-browse`

**Touches**:
- Entities: `ProjectRail`, `ProjectScreen`, `navSlice`

### The table is the prototype's five columns

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-table`

The system **MUST** show name, repository, path, sync state and updated, and
**MUST** render the page it was handed without reordering or re-filtering it.

The table is built on the kit's `Table` primitives rather than on its
`DataTable`, and that is what makes the rest of this DoD reachable. `DataTable`
passes nothing but a `key` to its `TableHead`, so no column can carry a width —
and without a width a long repository name pushes the whole table into a
horizontal scroll instead of truncating. The table settles it with
`table-layout: fixed`, the width on each column's own class, `nowrap` on the
narrow columns, and truncation on the content element rather than on the cell.

Owning the markup also buys the footer the design asks for: numbered pages and
the row-range line beside them, both beyond `DataTable`'s prev/next. The table
holds no page state of its own — it is given the offset and the total and
reports which page was asked for, so the one component that knows the filter is
the one that decides where the paging starts.

Two columns carry a decision rather than a field:

- **Repository** is a join. A node names its repository by instance id, not by
  name; the name is on the repository's own node in the same answer.
- **Sync** is, on today's data, one value for every node, and Uploaded for a
  Studio document (#693). Its other values need
  spec-quality findings, which nothing in this portal produces yet. The column
  stays because the mockup has it and it costs nothing, and because it lights up
  the day the detectors run — the same treatment the projects list gives its
  columns without a source.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-rows`

**Touches**:
- API: `GET /cf/studio-artifact-ingest/v1/nodes`
- Entities: `ArtifactsSection`, `artifactColumns`, `artifactRow`

### Filtering, ordering and paging belong to the gear

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-page`

The system **MUST** ask the gear for one page and render exactly that, **MUST**
send the repository filter, the search text and the sort with the request rather
than applying them after it, **MUST** count the paginator against the `total`
the gear returns, and **MUST** return to the first page whenever the filter or
the search changes.

The earlier arrangement read "everything in scope" and paged it on the client.
It never did: `GET /nodes` defaults to fifty and the request carried no `limit`,
so the client held the first fifty nodes by instance id and paged those. The
damage was not just a short table. A row names its repository by instance id and
the name lives on the repository's own node, so once a repository node fell past
the cut its rows went nameless; and a shortfall check that compared those fifty
rows against the project's configured sources reported repositories as never
pulled in. A page of an unordered set is not a page, and a filter over one page
is not a filter — which is why the order and the filters had to move with the
page rather than after it.

Three reads serve the section, and each answers a question the others cannot:
the page itself; the repository nodes, because the page need not contain the
repository a row points at and the filter must offer every repository, not the
ones that happen to be on screen; and a `limit=1` read whose only purpose is
`total`, so a search can narrow the table without moving what the header says
the project holds. That last one is the same read that decides a first import,
so it is one request, not two.

The search waits for the typing to settle before it becomes a request. The kind
filter travels the same way, as the node type's full GTS id in `type`, and the
gear does the narrowing — its default answer is already the four first-class
kinds, so "all types" sends nothing. Commits, comments and authors are graph
detail the gear leaves out of that default; the filter offers them too, and they
are listed only when chosen, so "all types" means the gear's four and not seven. Ordering is `sort=updated` and only that: the gear offers newest-first or its own stable
order by instance id, and "by instance id" is not an order a member asked for.
Re-sorting the page on the client is the one thing this DoD forbids outright —
it would order the fifteen rows in hand and silently disagree with every other
page. The offset is clamped as well as reset, because a filtered set can shrink
under a member who is standing on its last page.

The project's own Studio documents (#693) come before the gear's nodes, newest
first, so the uploaded ones are on the first page; the prototype lists them
last, which with server paging is the last page. They are read whole from the
documents gear (`inherited` ones, the workspace's, are left out), and a page
cuts across both lists: the documents that fall on it, then the gear's nodes
from the offset past the documents, as many as the page has room for. A page of
documents only still asks the gear for one node, for its `total`. A repository
or a kind filter hides the documents, which have neither; the search matches
their title. The paginator counts both.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-rows`

**Touches**:
- API: `GET /cf/studio-artifact-ingest/v1/nodes`
- Entities: `ArtifactIngestApiService`, `useArtifacts`, `ArtifactsSection`, `ArtifactsTable`

### The header counts the project, not the filter

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-counters`

The system **MUST** state the project's artifact total, **MUST** compute it over
the whole project rather than over the searched rows, **MUST** restate itself around a
chosen repository — that repository's own total, named — and **MUST NOT** state
how many artifacts are complete or need attention.

A search does not change what the project holds, so it must not move these
numbers; the footer's range is what reports it, and the two disagreeing is
intended. The project's own Studio documents count in the project's total, and
in the empty state's decision (#693). Keeping that true once the gear does the filtering costs a second
read: the page's `total` is the filtered count, so the project's own count is
asked for separately and is the one the header uses. Choosing a repository is
different in kind: the member has said which repository they are looking at, and
a project-wide total is then answering a question nobody asked. The prototype
makes the same split — `1,286 artifacts · 97 repositories` with nothing chosen,
`96 artifacts in trust-center` once one is. How many of those are on screen is
the footer's sentence, not the header's.

The header no longer counts repositories. The repository filter is always shown
and lists every repository, and choosing the Repositories type lists them as
rows with their number in the footer, so the count beside the artifact total
said a third time what the strip already shows. What follows is why the count,
while it was there, was a plain one.

The repository count was what the graph holds, not a "reached out of
configured" pair. The pair was specified here first, to keep a failed sync
visible — a repository's node is written *during* its sync, so one that failed
is absent from the graph entirely. Two things retired it. The prototype states a
plain count, and this header follows the prototype; and the configured half is
not reliably there to divide by — a project can hold artifacts whose
repositories were never written into its config, which made the pair render as
"1 of 0". A failed sync now surfaces where it is actually actionable: against
its own repository in the import state, not as a subtraction in a header.

The repository read feeds the filter, and for the same reason: its options are
every repository node in scope, so the filter can never miss one whose rows
happen to sit on a page the member has not opened. Its value is the repository
node's instance id, because that is what the gear filters on; the name is for
the member to read.

The two counters the mockup adds — complete, and needing attention — are not
shown. Both are derived from spec-quality findings, and nothing calls the
detector endpoint, so both would read zero forever. Zero artifacts needing
attention is not a missing number; it is a false assurance.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-rows`

**Touches**:
- API: `GET /cf/studio-artifact-ingest/v1/nodes`
- Entities: `ArtifactsSection`, `useArtifacts`, `useArtifactCount`

### Updated shows a time or says where the row came from

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-updated`

The system **MUST** show a relative time for rows that have one, **MUST** name
the row's provenance for rows that do not, **MUST** order the gear's rows by the
underlying instant rather than by the rendered text, and **MUST** keep the rows
without an instant at the end. The project's own Studio documents, dated by
their `updated_at`, come before the gear's rows, newest first among themselves
(#693).

Among the gear's rows, issues and pull requests are the only ones with an instant: their nodes carry a
created and an updated timestamp. Nothing else does. A repository node is
`connector_id`, `provider` and `full_path` — the gear records no moment of
cloning, syncing or ingesting, for any node type. File nodes carry no timestamp
either, neither the ones walked out of a checkout nor the ones listed from the
tree API nor the ones registered from an upload — and files are most of the
table. So provenance is not the file column's special case; it is what every
row but an issue or a pull request shows. Formatting an absent instant as an age
would be an invention; naming where the row came from is not.

Ordering therefore reads a hidden instant, and rows without one are pinned last.
The gear does the ordering, and it offers one direction: `sort=updated` is
newest first, and its timestampless nodes land at the end because an absent
`updated_at` compares as the empty string. So the column states the order rather
than offering to change it — a static newest-first mark, no toggle. The
alternative reads worse than it sounds: oldest-first would have to be faked by
paging the set backwards and reversing each page, which puts the least
informative rows on the first screen and breaks this DoD's own last clause.
**Oldest-first is left to the gear** — one more branch in its `sort` match — and
until then the direction is not offered rather than being approximated.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-rows`

**Touches**:
- Entities: `artifactColumns`, `artifactRow`, `UpdatedCell`

### Reads are scoped to the project

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-scope`

The system **MUST** read artifacts with the open project's tenant as the scope,
and **MUST NOT** show a workspace-wide or unscoped answer in a project's section.

The gear accepts either level and matches a node whose workspace *or* project
tag equals the scope. Passing the workspace would list every sibling project's
artifacts under one project's heading; passing nothing would list the whole
installation's.

A repository attached to two projects is two graphs, not one moving between
them. Every deterministic node id the gear writes takes the attachment scope —
the project, or the workspace for a workspace-level source — as its first
component, so pulling `acme/example` into a second project cannot overwrite or
empty the first project's copy of it. This is why the section no longer draws a
shortfall banner naming repositories with nothing pulled in: the case it existed
for cannot happen, and the check behind it could only ever compare the page in
hand against the project's configured sources, which reported a false shortfall
for every repository past the first page. A sync that genuinely failed is still
reported, against its own repository, in the import state.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-rows`

**Touches**:
- API: `GET /cf/studio-artifact-ingest/v1/nodes`
- Entities: `ArtifactIngestApiService`, `useArtifacts`

### A repository is the unit of sync and of retry

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-sync-unit`

The system **MUST** request a sync per repository, **MUST** bound how many run at
once, and **MUST NOT** offer to re-sync an individual artifact.

Per-file retry is not expressible. The request takes one repository path, and
nothing records which files did not make it: a failed file phase logs a warning
and leaves a successful task, the ten-thousand-file ceiling truncates silently,
and an absent file is indistinguishable from a file that was never there.
Identifying the gap would mean listing the repository from its provider and
diffing it against the graph — the same call the sync itself makes, paid twice.

The bound on concurrency is not tidiness. Each request spawns its own background
task on the gear with nothing throttling it, and the provider's rate limit is a
few thousand calls an hour with no backoff anywhere in the chain. What spends it
is the per-object phases: a call per pull request to reach its files, and paged
listings of comments and commits that keep asking until a page comes back empty.
The file phase is not among them — it is two calls for the whole tree. A project
with tens of repositories can exhaust the limit in a single unbounded import.

A failed repository is reported and left alone. It is not resubmitted on its
own, and re-entering the section does not restart it, because an import that
produced nothing would otherwise burn the same rate limit on every visit.

A run is followed on the event stream until it settles, however long it waits
behind another repository. A read of the run is not a failure when it goes
unanswered; only a run the gear says it does not know, or five unanswered
reads in a row, ends the watch for that repository. Leaving the project ends
the watch for all of them, and the tasks run on. Every read asks the gear,
never the shared fetch cache.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-sync`

**Touches**:
- API: `POST /cf/studio-artifact-ingest/v1/sync`, `GET /cf/studio-tasks/v1/runs/{id}`, `GET /cf/studio-events/v1/stream`, `GET /cf/studio-events/v1/events`
- Entities: `syncEffects` (mfe-shared `artifacts/sync`), `artifactSyncSlice`, `followRuns`

### Only a provider that can sync is asked to

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-syncable-providers`

The system **MUST** request a sync only for a repository whose provider's driver
can sync, GitHub today, and **MUST** record every other repository as unsyncable,
with a reason saying its provider does not expose files yet. The first import,
Sync repositories and a repository attached later all decide this in one place.

A request for a GitLab or Bitbucket repository is accepted and then fails on
its first step, five times, before the run gives up; the line would end red for
something the member cannot fix. The list is the portal's until the gear reports
which drivers can sync.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-sync-request`

**Touches**:
- Entities: `model/syncRequest`, `useArtifactImport`, `useSourcesSync`

### Repositories added to a project join its import

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-sync-join`

The system **MUST** add a repository synced after the import started beside the
import's other lines, and **MUST NOT** end the watch of the runs already
followed or drop their lines. A repository already queued or running **MUST
NOT** be requested again.

Sync repositories replaces the lines because it asks for every source again. An
addition asks for a few, and replacing would hide the others' syncs while their
runs went on. #686 syncs one repository the same way.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-sync-add`

**Touches**:
- Event: `mfe/artifacts/repos-added`
- Entities: `syncEffects` (mfe-shared `artifacts/sync`), `artifactSyncSlice`

### An import in flight is found again

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-sync-resume`

The system **MUST**, when a project opens and its import is not watched, ask
the gear for the syncs still queued or running for the project, and show and
follow them as the import's own. It **MUST NOT** request them again: until the
gear has answered, or failed to, the project screen **MUST NOT** start the
first import or sync a source the graph does not have.

The lookup and the screen's own reads start together when a project opens, and
the lookup takes two round trips. In a tab with no record of the project, a
first import another tab started looks like one that never began until its
first object lands, so whichever answered first would decide. Waiting makes the
lookup decide.

Leaving a project ends the watch of its import, and a reload empties the store,
while the gear's runs go on. Without this the section would say nothing is
importing, and its rows would stop arriving until a reload. The runs are found
again from data: the gear lists a tenant's runs by type and state, and each sync
run's payload names its project and repository. The same read covers a return
to the project, a reload, another tab, and a sync someone else started. It reads
one page of each state, newest first, so a tenant with more syncs in flight than
a page holds may show only some of them.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-sync-resume`

**Touches**:
- API: `GET /cf/studio-tasks/v1/runs`
- Entities: `syncEffects` (mfe-shared `artifacts/sync`), `artifactSyncSlice`, `StudioTasksApiService`, `useArtifactImport`, `useSourcesSync`

### Every repository's sync is shown and can be stopped or retried

- [ ] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-run-control`

Not implemented in this feature: the store and the effects hold everything below.
The project's Sources rows show it in the design's shorter form
(`cpt-studiofrontend-dod-project-sources-last-sync`,
`cpt-studiofrontend-dod-project-sources-row-sync`): a sync in flight, a cancel
pending, a last attempt failed or cancelled with its reason, and one sync item
that cancels or retries. The phase, the counts and the gear's summary stay in
the store. The Artifacts section reports only the repositories that did not come
through, as before. Why one did not is in the sync engine's own words
(mfe-shared `artifacts/sync`, `useSyncText`), which both realms read: the
frame's Sources and the Git collaboration kit's Artifacts.

The system **MUST** show each repository's sync as its own line — queued,
importing with its phase and counts, cancelling, succeeded with the gear's
summary, failed or cancelled with its reason — whether or not the project
already has artifacts, **MUST** offer Cancel on a queued or importing sync and
Retry on a failed or cancelled one that has a run, and **MUST NOT** show a
cancelled sync's line as failed. A repository whose sync request was refused
has no run to retry; Sync repositories is the way back for it.

Cancel is a request, not an outcome: the gear records it when the handler
returns, and the ingest handler does not stop early. So the line says
cancelling, its counts keep moving, and it becomes cancelled only on the run's
terminal event. A run that is waiting for another repository's sync is already
`running` on the gear; its phase says it is waiting, and the line says queued.

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-run-control`
- `cpt-studiofrontend-algo-project-artifacts-sync`

**Touches**:
- API: `POST /cf/studio-tasks/v1/runs/{id}/cancel`, `POST /cf/studio-tasks/v1/runs/{id}/retry`
- Entities: `syncEffects` (mfe-shared `artifacts/sync`), `artifactSyncSlice`

### A first import is recognised from data

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-import-detect`

The system **MUST** decide whether to start an import by asking whether the
project has sources and no artifacts, and **MUST NOT** carry a "just created"
signal from the wizard to the project frame.

The wizard and the project frame are separate extensions of this MFE, and each
loaded entry gets its own module realm and its own store — so anything the
wizard learns has to cross through the shell to reach the frame. Deriving the
answer from data removes that crossing entirely: no task ids to hand over, no
shared property to widen, no shell-side schema to change. It also gives the
correct answer in the cases a one-shot flag gets wrong — a reload during the
import, and a member opening the project who did not create it.

The consequence is accepted rather than worked around: any project with sources
and an empty graph opens on this section, whoever opens it and whenever. That is
the section worth seeing for such a project.

The attempt itself is remembered in the tab's session storage as well as in the
store, because a reload mid-import empties the store while the gear's tasks run
on. A remembered attempt only stops the import from starting on its own; the
member can still ask for a sync.

A tab that never made the attempt has no record of it, and a first import
started elsewhere has no artifact until its first object lands. So the answer
**MUST** wait until the gear has been asked for the project's syncs in flight
(`cpt-studiofrontend-dod-project-artifacts-sync-resume`); a run found there
records the attempt, and the answer is no.

The same derivation chooses the section, so the landing is decided inside the
project frame and not announced to it. The frame does not name the tab it lands
on, which is a kit's: it opens the project tab whose kit claims the moment in
its manifest (`presentation.landing`: `first-import`), as the shell publishes
the tabs, and only from Overview, where a project opens; with no tab claiming
it, as with Git collaboration off, it stays. The import starts either way.

Repositories attached later, from Connect source in Sources, cross the same
boundary the same way: the dialog writes the config, and the project frame finds
the sources the graph has no repository for (`cpt-studiofrontend-dod-project-sources-sync-missing`).

**Implements**:
- `cpt-studiofrontend-algo-project-artifacts-first-import`
- `cpt-studiofrontend-flow-project-artifacts-import`

**Touches**:
- Entities: `useArtifactImport`, `ProjectScreen`, `landingRoute`, `artifactSyncSlice`

### A created project opens

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-open-after-create`

The system **MUST** announce a created project to the shell as the open one
before the wizard is unmounted, and the shell **MUST** publish it so the project
frame opens it.

This is the one thing that still crosses the realm boundary, and the channel
already exists: the action the project frame executes when a member opens a row
from the list, and the shared property the shell answers with. The wizard sends
the same action at the same target, the screen domain, from its own bridge. The
mediator resolves a handler by the action's target, not by the sending entry,
and an entry's `domainActions` is not enforced — so no manifest or bootstrap
change is needed, and none is made. If `domainActions` ever becomes a permission
list, the wizard entry is where it would have to be declared.

The list that travels with the announcement is the switcher's list for as long
as the project is open, so it is the workspace's projects read fresh, with the
new one among them — not the one row the wizard knows.

Announcing before unmounting, not after: the wizard is what holds the created
project's identity, and the shell's overlay closes on Escape and on the scrim
without asking.

**Implements**:
- `cpt-studiofrontend-flow-project-artifacts-import`

**Touches**:
- Action: `constructor_studio.context.projects.publish.v1~` (`kind: opened`)
- Entities: `NewProjectWizard`, `projectsActions`

### Opening a file is the shell's to answer

- [x] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-open-request`

The system **MUST** publish a member's request to open a file as an action
against the screen domain, carrying the project, the node, its repository, its
checkout-relative path and its kind, and **MUST NOT** open anything or record
the choice on its own; a chain the shell refuses **MUST** leave the table
standing.

Only a file and a Studio document ask the editor. A document goes as the Specs
list sends one: its id, no repository, its title where a file has its path
(#693). The IDE's `studio.openInEditor` takes a
checkout-relative path, which only a file node carries, and an issue or a pull
request has no meaning inside it — its home is the forge. So a file's name is a
button and its row menu says _Open in editor_; every other kind keeps its name as text and its row menu says
_Open_, which follows the node's url. The one rule is `opensInEditor`, read by
both cells, so the name and the menu cannot disagree.

The action is its own, `context.artifact.open`, not a fourth `kind` of the
projects publish: workspaces got their own action for the same reason, and an
artifact is a different entity from the project it sits in. Its answer is the
shell's, and it is a navigation on the router ADR-0028 brought in (#320): the
shell writes the artifact into the address, mounts the editor screen, and
echoes the artifact back as `context.artifact.selected` — `null` outside the
editor (`cpt-studiofrontend-dod-shell-levels-artifact-address`).
Nothing here writes that property; `ChildMfeBridge` has no `updateSharedProperty`,
and a local write beside the publish would fork the answer across the realm
boundary, as it once did for the open project.

The shell's handler checks the request before it becomes a navigation; a
payload it refuses is logged and goes nowhere. The action and its handler are
declared together: the registry refuses a domain that declares an action
without a handler, and the contract check rejects an entry whose domain action
the domain does not list. Either refusal is no screen slot at all — which is
why a test registers the shell's domains on a real registry. A chain the runtime
refuses is dropped without a word to the MFE, and the row stays on screen.

**Implements**:
- `cpt-studiofrontend-flow-project-artifacts-browse`

**Touches**:
- Action: `constructor_studio.context.artifact.open.v1~`
- Property: `constructor_studio.context.artifact.selected.v1~` (published by the shell from the address)
- Entities: `requestOpenArtifact` (mfe-shared `host/openArtifact`), `opensInEditor`, `artifactColumns`, `ArtifactsSection`, `createArtifactOpenHandler`

### Nothing is invented where the gear is silent

- [ ] `p1` - **ID**: `cpt-studiofrontend-dod-project-artifacts-no-invented`

The system **MUST NOT** render a value the gear cannot answer for. Specifically
absent, and absent on purpose:

- **A document kind.** Architecture, Specification, Service, Release, Test run
  and Review are not node types and are not derivable from one. A row's type
  reaches the member as its icon and nothing more.
- **A readiness percentage**, and the per-artifact card built on it. There is no
  score in the graph, and the items such a card would list come from findings
  that are never written.
- **A moved-and-synced state.** A file node's identity is keyed on its path, so
  a rename is an unrelated node appearing and another going quiet. The move
  cannot be seen.
- **A per-file ingest status.** The gear reports one count of stored objects per
  task; whether a particular file is queued or done is not in it.
- **A progress stepper.** Four of its five stages map onto phases the gear
  reports, but the fifth is the detector pass that nothing runs. The header's
  moving totals carry the same information without the missing stage.

Each of these returns as its source arrives. None of them returns as a
placeholder, a dash or a zero dressed as an answer.

**Implements**:
- `cpt-studiofrontend-flow-project-artifacts-browse`

**Touches**:
- Entities: `artifactRow`, `artifactColumns`, `ArtifactsControlStrip`

## 6. Acceptance Criteria

- [ ] With a project open, Artifacts is one of the project's tabs (`shell-levels.md`); the rail these criteria once described is gone.
- [ ] Activating Artifacts shows the artifacts table; the open project does not change and the list behind it is not re-read.
- [ ] The table has exactly the columns Name, Repository, Path, Sync and Updated, in that order.
- [ ] Every row names the repository it came from by name, not by an identifier.
- [ ] Rows for issues, pull requests, commits and comments show a relative time in Updated; files and repositories name where they came from instead; an author's row leaves it empty, since the gear gives an author no time.
- [ ] Updated is marked as newest-first, offers no way to reverse it, and rows without a time sit at the bottom; the project's Studio documents sit above the gear's rows, newest first among themselves.
- [ ] The header states the number of artifacts, in the singular when there is one, and no number of repositories.
- [ ] Narrowing by text changes the table and the footer, and leaves the header's totals as they were.
- [ ] Choosing a repository restates the header as that repository's own total, names it, and starts the table again from the first page.
- [ ] Narrowing by text while on a later page shows the matching rows from the first page, not an empty page.
- [ ] A project with more artifacts than one page holds lists them all across the paginator, and the footer's total is the gear's, not the page's.
- [ ] The repository filter offers every repository in the project, including ones whose rows are not on the page in view.
- [ ] The repository filter is shown whenever the table is, with one repository as with many, and opens on all repositories.
- [ ] Every row on every page names its repository by name — except an author's, which belongs to none, and a row whose repository is not among the project's repositories, which is left blank rather than named by a guess.
- [ ] The header states nothing about artifacts being complete or needing attention.
- [ ] A project with no sources and no Studio document shows an empty state that says so and offers no sync.
- [ ] A project with sources, nothing ingested and no Studio document shows an empty state that offers a sync.
- [ ] A search or filter that matches no artifact says so under the column headers and offers to clear the search and both filters.
- [ ] Creating a project from selected repositories leaves the wizard closed, the project open, and the Artifacts section showing; with Git collaboration off, the project stays on Overview and its repositories are still synced.
- [ ] Rows appear in that table while the import is still running, without a reload and without the member acting.
- [ ] The header's totals climb as the import proceeds and stop when it finishes.
- [ ] Opening the same project by hand from the list, before its import has been run, reaches the same section and starts the same import.
- [ ] A GitLab or Bitbucket source gets no sync request; its line says its provider does not expose files yet.
- [ ] Repositories added while an import runs get their own lines and syncs; the lines already there keep their state and their runs are still followed.
- [ ] Opening a project that already has artifacts lands on its first section and requests no sync.
- [ ] Reloading the page during an import does not start a second import, and the section shows it importing again.
- [ ] Leaving a project while its import runs and coming back shows it importing again, and its rows keep arriving without a reload.
- [ ] Opening, in a new tab, a project whose first import another tab started shows that import and starts no second one, even when the project's artifacts answer before the gear's runs.
- [ ] When the gear's runs cannot be listed, the project screen still decides from its own data: a project with sources and no artifacts, not attempted in this tab, starts its first import.
- [ ] One repository failing to sync leaves the other repositories' rows in the table, and the failure is reported against that repository.
- [ ] Creating a project from three repositories lists all three in the repository filter as each one's sync starts, without a reload, even when the first takes longer than twenty minutes.
- [ ] While the event stream is open, no run is read on an interval.
- [ ] Every repository failing to sync is reported, and re-entering the section does not start the import again.
- [ ] Leaving Artifacts for another section and returning shows the rows that arrived while it was away.
- [ ] Pulling a repository into another project leaves this project's rows for it untouched, and no banner claims a repository was never pulled in.
- [ ] No request for artifacts is made without the open project as its scope.
- [ ] A file's name is a button, reachable by Tab with a visible focus ring; an issue's, a pull request's and a repository's name is plain text.
- [ ] Activating a file's name, or _Open in editor_ in its row menu, publishes one action naming the project, the node, its repository, its path and its kind, and the table does not change.
- [ ] The row menu of an issue or a pull request says _Open_ and follows the node's url; it never says _Open in editor_.
- [ ] A row with neither a path to edit nor a url to visit has its row menu disabled.
- [ ] When the shell refuses the action, the table stays as it was.
- [ ] Choosing a type narrows the table to that kind through the request, and starts the table again from the first page.
- [ ] Choosing Commits, Comments or Authors lists that kind; "All types" lists files, issues, pull requests and repositories only.
- [ ] No row shows a document kind, a readiness percentage, or a per-file ingest status.

Uploaded documents (#693):

- [ ] Upload documents is in the section's header; the upload panel shows above the table with the files picked in Artifacts. Moving to Specs or Sources hides it, and coming back shows it as it was left, with what was added meanwhile.
- [ ] The project's own Studio documents are listed first, newest first, with a document icon, Repository `—`, no path, Sync "Uploaded" and their last edit in Updated; the header's count includes them.
- [ ] With 20 documents and 18 rows a page, page 2 shows the last 2 documents and then the first 16 nodes.
- [ ] A document's name, and _Open in editor_ in its row menu, open it in the IDE, as from Specs.
- [ ] Choosing a repository or a type hides the documents; a search matches their title.
- [ ] A document of the workspace, which the project also lists, is not in the table.
