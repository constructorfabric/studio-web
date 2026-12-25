---
type: adr
status: proposed
date: 2026-12-15
---

# ADR-0086: A vendor shares a project with a company, as versions of the parts it chose, each copied when published

**ID**: `cpt-studio-adr-project-share`

Status: **proposed** · Date: 2026-12-15 · Builds on ADR-0073 Amendment 4 (a vendor is an organization; any of its projects shares from Shared with) · Lives in the `vendor-code` kit under ADR-0079 (the core knows no kit) · Uses the Inbox and MCP tools ports of ADR-0079 §4 · **Replaces** Shared with's "publish a snapshot of one repository" (ADR-0073 Amendment 4, second bullet) · Plan: [`docs/glasshouse-plan.md`](../glasshouse-plan.md)

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [1. A project is shared, not a repository](#1-a-project-is-shared-not-a-repository)
  - [2. The parts are chosen when sharing starts](#2-the-parts-are-chosen-when-sharing-starts)
  - [3. Each publication is a version, and a version is a copy](#3-each-publication-is-a-version-and-a-version-is-a-copy)
  - [4. Which parts, in which step](#4-which-parts-in-which-step)
  - [5. The company accepts, and Studio makes its project](#5-the-company-accepts-and-studio-makes-its-project)
  - [6. The company takes a new version when it chooses](#6-the-company-takes-a-new-version-when-it-chooses)
  - [7. Revoking](#7-revoking)
- [Consequences](#consequences)
  - [The model](#the-model)
  - [Who may do what](#who-may-do-what)
  - [Inbox](#inbox)
  - [Every step through MCP](#every-step-through-mcp)
  - [Audit](#audit)
  - [The kit boundary](#the-kit-boundary)
  - [Migration from today's Shared with](#migration-from-todays-shared-with)
  - [What this costs](#what-this-costs)
- [Amendment 1: one Share project copies every repository and makes the company's project with its map](#amendment-1-one-share-project-copies-every-repository-and-makes-the-companys-project-with-its-map)
- [Amendment 2: the company answers above its project list](#amendment-2-the-company-answers-above-its-project-list)
- [Amendment 3: the company's project goes to the vendor's workspace](#amendment-3-the-companys-project-goes-to-the-vendors-workspace)
- [Amendment 4: the company answers where it lands, without a workspace or the kit](#amendment-4-the-company-answers-where-it-lands-without-a-workspace-or-the-kit)
- [Open questions](#open-questions)
- [More Information](#more-information)
- [Traceability](#traceability)

<!-- /toc -->

## Context and Problem Statement

Glasshouse lets a vendor open its product to partner companies without its code or its
history ever leaving the installation. Since ADR-0073 Amendment 4 a vendor is an
organization a platform administrator marked with the `vendor` flag, and any project of a
vendor organization has a **Shared with** tab (vendor-code-mfe, `presentation.vendorOnly`).

What that tab shares today is one repository at a time. Share with a company publishes a
**snapshot**: the `vendor_code.snapshot` run of the `studio-vendor-code` gear
(`POST /studio-vendor-code/v1/snapshots` with `project_id`) takes the tree of one of the
project's repositories at a ref, `--depth 1`, and pushes it as one commit with no vendor
history into a repository the vendor names on the installation's Git (made empty and
private when missing; `main` first, later snapshots on `vendor` over the previous one). The
run is filed under the vendor's organization; the tab reads the vendor organization's
snapshot runs (`GET /studio-vendor-code/v1/snapshots?tenant=`) and groups them per company
repository. The company then creates a "Work on vendor code" project by hand on that
repository, typing `vendor_repository` and `base_ref`.

That shape has run out:

- **A product is not one repository.** A vendor's product is several repositories, and the
  company needs more than code to work on it: the specifications, the map of components
  and their dependencies, later the domain model and the documents. None of that travels;
  the company reads the code cold.
- **Nothing ties the snapshots together.** Each repository is its own snapshot at its own
  ref. Nothing says "these three commits are release 4", so the company cannot tell which
  snapshots belong together, and the tab can only guess which runs are the project's
  (`isProductSnapshot` matches by `project_id`, else by connection and path).
- **The company is not asked.** The vendor pushes into a repository it names on the
  installation's Git; the company finds it there. There is no invitation, no acceptance,
  and no record on the company's side of where its project came from.
- **The vendor picks the company's repository.** The target connection and path are typed by
  whoever shares, so the vendor decides where the company's code lives.
- **No MCP.** Publishing is a REST call, a script (`scripts/glasshouse/publish-snapshot`)
  or the tab; no MCP tool does it, against the project rule that every step of the pipeline
  can be done by an agent through studio-mcp.

## Considered Options

- **Live read-only view.** The company reads the vendor's project as it is, with Studio
  filtering what it may see. No copies, always current. Rejected: the company's picture
  moves under it (a spec changes while its code is last month's), the vendor's drafts leak
  the moment they are saved, and every read becomes a cross-organization authorization
  decision on the vendor's live data. It also breaks the Glasshouse rule that the vendor's
  history never reaches a company.
- **Keep sharing repositories, add the other parts beside them.** Smallest change: more
  snapshot kinds, each published on its own. Rejected: it keeps the problem of parts that
  belong together arriving separately, and the vendor would have to keep the company's
  picture consistent by hand.
- **Create the company's project without asking.** The vendor shares and the project
  appears in the company's organization. Rejected: an organization decides what lives in
  it; an unsolicited project (and repositories in its Git space) is the vendor writing
  into another organization.
- **Share a project, as versions of copied parts, accepted by the company** (chosen).

## Decision Outcome

Decided on 2026-12-15.

### 1. A project is shared, not a repository

A vendor organization (its `vendor` flag set, ADR-0073 Amendment 4) shares a **project**
with a **company** (another organization of the installation). The project carries its
repositories, its dependency and component map, its specifications and its other context;
sharing is of the project as a whole, through a choice of its parts (§2). This is a
[project share](../glossary.md#project-share): one vendor project, one company
organization. A project may be shared with several companies, each its own share; a
company may hold shares of several vendor projects.

### 2. The parts are chosen when sharing starts

Starting a share is choosing what it holds: a selection of the project's
[share parts](../glossary.md#share-part) (§4), for example two of its four repositories
and its specifications, without the component map. Anything not selected stays invisible to
the company: it is neither listed nor counted on the company's side.

The selection can change later. A change does not reach the company on its own: it arrives
with the next version (§3), so what the company sees is always one published version.
Sharing can be revoked (§7).

### 3. Each publication is a version, and a version is a copy

Each publication of a share is a [share version](../glossary.md#share-version), numbered
1, 2, 3… per share. Publishing copies the selected parts **into** the version at one
moment:

- **Code**: each selected repository as a one-commit snapshot without the vendor's
  history, as today's `vendor_code.snapshot` run makes it, at the ref the vendor names
  for that repository in this version.
- **Artifacts** (specifications, the component map, later the domain model and documents):
  a frozen copy taken at the same moment, kept with the version.

There are no live views into the vendor's project. The company sees one stable picture
whose artifacts match its code snapshot, and nothing the vendor saves after publishing (or
never published) reaches it. A version is immutable once published; a failed copy fails the
version, which is not offered.

### 4. Which parts, in which step

- **Step 1**: repositories (each its own part), the specifications, and the dependency and
  component map.
- **Step 2**: the project's domain model and its documents (those that are not
  specifications).

A part kind the project does not have (a project with no component map) is not offered.

### 5. The company accepts, and Studio makes its project

Accepting is the company's choice:

1. Starting a share (§2) sends an **invitation** to the company. It lands in the
   [Inbox](#inbox) of the company organization's owners; it names the vendor organization,
   the project's name and description and the kinds of parts selected, and nothing of
   their content.
2. An owner **accepts** or **declines**. A declined invitation stays declined; the vendor
   may start a new share.
3. On accept Studio creates a **linked "Work on vendor code" project** in the company's
   organization (the Vendor code kit's type, ADR-0073 Amendment 3) and attaches the parts
   of the share's newest published version:
   - repositories as copies in the **company's Git space** on the installation's Git,
     made by the snapshot run in the company's space (not in a repository the vendor
     names). A company organization gets its Git space through the Git space requests work
     (in flight: a company organization requests a Git space on the installation's Git,
     and a platform administrator approves it); a company without an approved Git space can
     accept only once it has one, and the invitation says so;
   - artifacts read-only, each labelled **"from \<vendor\>, version N"**.

   The project records the share and the version it holds ([The model](#the-model)).

The company then works in branches, as today.

### 6. The company takes a new version when it chooses

Publishing version N+1 **offers** it to every company whose share is accepted: an offer in
the linked project's Inbox and on its Overview. The company decides when to take it.
Taking it:

- for code: the new snapshot arrives on the `vendor` branch of each company repository over
  the previous snapshot, as today, so merging `vendor` into `main` brings exactly what the
  vendor changed; a repository newly selected in N+1 is created in the company's Git space,
  and one dropped from the selection stays where it is with its last snapshot, no longer
  updated;
- for artifacts: the linked project's read-only copies switch to N+1 (the label says so);
  an artifact dropped from the selection is removed from the project.

Until the company takes it, the linked project keeps version N. Versions the company skips
are not taken in between: taking N+3 from N is one step.

### 7. Revoking

The vendor may revoke a share at any time. From then on: no new version is published or
offered; a pending invitation is withdrawn from the Inbox; a pending offer is withdrawn.
What happens to what the company already received is an [open question](#open-questions)
with a recommendation: **copies already delivered stay with the company**, and only new
versions stop.

## Consequences

### The model

The share is the Vendor code kit's, declared in its model overlay (ADR-0070) as kit-own
types, and stored in the Studio domain model under the **vendor's** organization. A sketch,
not a schema:

```text
project-share                         (vendor organization's)
  id
  vendor_organization_id, project_id  the shared project
  company_organization_id
  state       invited | accepted | declined | revoked
  selection   [share part]            what the next version will copy
  invited_by, invited_at
  answered_by, answered_at            the company owner's accept or decline
  revoked_by, revoked_at
  linked_project_id                   the company's project, once accepted

share part                            (one entry of a selection)
  kind        repository | specifications | component-map   (step 2: domain-model | documents)
  repository: connection_id, full_path, ref       (kind repository only)

share-version                         (immutable once published)
  share_id, number                    1, 2, 3… per share
  state       publishing | published | failed
  parts       [ part as copied ]
     repository:   source commit, the snapshot run, its commit per company repository
     artifacts:    the frozen copy's id and content hash
  published_by, published_at
```

The company's linked project (the "Work on vendor code" subtype) gains fields: `share`
(the share's id), `vendor_organization`, `share_version` (the number it holds) and
`offered_version` (the newest published, when newer). Its existing `vendor_repository`
and `base_ref` stay for a project created by hand and for migrated ones.

A frozen artifact copy is the vendor-code gear's to keep: content addressed by hash, held
under the share. The company's project reads it through the gear, never the vendor's
project.

### Who may do what

- **Vendor side.** Starting, publishing, changing the selection and revoking need both the
  vendor flag on the project's organization (`OrganizationVendors`, refused
  `NOT_A_VENDOR` as today) and the caller's access to the project (the project's owner, or
  a member the PDP lets manage it). Every part is read with the caller's identity at
  publication, so a member cannot share what they cannot read.
- **Company side.** Accepting and declining need an **owner** of the company organization.
  Taking a version needs a member who may manage the linked project. Every member of the
  company who reaches the linked project reads its copies.
- **Across organizations.** The company reads the share's invitation and its versions'
  copies, never the vendor's project: the vendor-code kit registers access rules
  (`ServiceRule`, ADR-0079 §4) for `project-share` and `share-version` that admit the
  share's company organization to the share's invitation and to the versions it took or
  is offered, and nothing else. The vendor reads its shares, not the company's linked
  project or its work.
- **Choosing the company.** The vendor picks a company from the installation's
  organizations by name. This exposes organization names to a vendor organization; see
  [Open questions](#open-questions).

### Inbox

The Vendor code kit contributes through the Inbox port (ADR-0079 §4, as the delivery kit's
`InboxToolSource` does): **share invitations** waiting on an owner of the company
organization, and **version offers** waiting on whoever manages the linked project. Each
item opens the screen that answers it. A revoked share removes its items.

### Every step through MCP

Every step is an MCP tool registered by the vendor-code gear through the MCP tools port,
beside its REST route. Indicative names: `project_share_start` (with its selection),
`project_share_list`, `project_share_get`, `project_share_select`,
`project_share_publish`, `project_share_versions`, `project_share_revoke` on the vendor's
side; `project_share_invitations`, `project_share_accept`, `project_share_decline`,
`project_share_take_version` on the company's. None of today's snapshot calls has a tool;
the share's tools close that gap.

### Audit

Each start, selection change, publication (with its version's parts), acceptance, decline,
taken version and revocation is an audit event naming the person, the share, both
organizations and the version, written through Studio's audit (`studio-backend/src/audit.rs`).
The vendor sees its shares' events; the company's owners see the events of shares with
their organization.

### The kit boundary

All of it lives in the `vendor-code` kit (ADR-0079): its gear `studio-vendor-code` holds the
share, its versions and its runs; vendor-code-mfe holds Shared with (start, versions,
publish, change selection, revoke) and the company's invitation, offers and the linked
project's "from \<vendor\>, version N" marks. The core learns no word of it: the routes are
the gear's (`/studio-vendor-code/v1/shares…`), the Inbox items and MCP tools come through
their ports, the linked project is created through the project creation port, and the
artifacts are read through the owning kits' public reads (`permissions.reads` in
`kit.json`): project-specs for specifications, the dependency-map kit for the map,
project-domain-model in step 2.

The dependency and component map is its own kit (decided 2026-12-15, #1220): it moves out of
project-product, which is Studio-only today, into a dependency-map kit that runs in the
Glasshouse edition too and does not need the components catalogue to draw a project's own
repositories. The map part reads the map through that kit's public read and is offered only
in projects where the kit is installed.

### Migration from today's Shared with

- Existing snapshot runs that name a project (`project_id`) are grouped per project and
  company organization (`target_tenant`). Each group becomes a share in state `accepted`
  (the company already holds the repositories) whose selection is the repositories the
  runs went from, and whose **version 1** records, per repository, the newest snapshot that
  succeeded. Earlier runs stay as history.
- Snapshot runs that name no project (published from Organization › Vendor snapshots or the
  script) are not attached automatically: the matching that guessed them a project today is
  shown to the vendor as a suggestion to attach.
- A company's existing "Work on vendor code" project is linked to the migrated share when its
  sources include the share's company repositories; otherwise its owner is offered the link.
- `POST /studio-vendor-code/v1/snapshots` and Organization › Vendor snapshots stay for one
  release, read-only for history after the share UI ships, then the publishing route is
  removed; `scripts/glasshouse/publish-snapshot` moves to the share's MCP tool.

### What this costs

- A cross-organization read that the PDP did not have: a company reaching objects held under
  a vendor's organization through a share. It is narrow (the share and the versions it
  took or is offered) and the kit's own rule, but it is new.
- Storage for frozen artifacts per version. Content addressing keeps unchanged artifacts
  stored once across versions.
- The company's repositories wait on the Git space requests work; until that lands, accept
  cannot create the company's repositories in its own space.
- Shared with's UI and its tests are rewritten; the snapshot run is reused as the code part.

## Amendment 1: one Share project copies every repository and makes the company's project with its map

Date: 2026-12-17 · Product owner's feedback on Shared with: the tab still shared one
repository at a time ("each company's repository holds a snapshot of one of the product's
repositories"), and nothing appeared on the company's side. Sharing is of the **whole
project**, and the company gets a **project with the vendor project's map**.

1. **The unit is the project.** "Share project" (`POST /studio-vendor-code/v1/project-shares`,
   MCP `project_share_project`) shares every repository of the project's Sources, in the
   project's order, with one company organization, and publishes the share's next version at
   once: one share and one version per click, never one repository. Such a share is marked
   `whole_project`: each later publication reads the project's Sources again, so a repository
   added to the project later joins the next version; one removed from the project leaves the
   selection, and the company keeps its copy (§6). The specifications and the dependency map
   stay optional parts beside the repositories (§4). The request also carries the product's
   name (the snapshot commit's subject; the project's name when absent), whether a repository
   the share makes is private (default yes), and per row the ref copied (the source's branch
   in Sources, else `main`). The single-repository dialog is gone from
   Shared with; `POST /snapshots` stays for Organization › Vendor snapshots for one release, as
   the migration says.
2. **The target is the company organization, chosen once.** Every repository goes into the
   company's Git space (`GitSpaces`, ADR-0087). The vendor chooses the company, not where each
   repository lives; per row it may only rename.
3. **Naming rule.** Each vendor repository `owner/…/name` becomes `<space owner>/<name>`:
   its last segment, so the company project's checkout directories (derived from the last
   segment, `project_sources::checkout_dir`) are the vendor's. Two repositories with the same
   last segment are told apart by their path flattened without the vendor's top group
   (`billing/core` → `billing-core`), then `-2`, `-3`. Every row is editable before sharing
   (one path segment: letters, digits, `.`, `_`, `-`); two rows may not name one repository.
   `GET /studio-vendor-code/v1/share-plan` (MCP `project_share_plan`) answers the rows with
   their proposed names, the company's Git space, and the live share with that company if
   there is one, so the dialog and an agent start from the same proposal.
4. **A target that exists.** A repository the share's snapshot finds there already is used
   only when its history is a snapshot of **the same vendor repository** (the
   `Vendor-Snapshot-Repository` trailer on `vendor`'s tip, else on `main`'s newest snapshot):
   then the new snapshot goes on `vendor` over it, as §6 says. Any other repository is not
   written: that row fails with `TARGET_TAKEN` and the version fails with it; the vendor
   renames the row and shares again. A row whose snapshot is already there (same source
   commit) is not made again, so sharing again is idempotent per repository.
5. **The company's project, with the map.** Once the share is accepted (§5, unchanged: an
   owner of the company accepts) and a version is published, Studio creates the company's
   project in the company organization's first workspace: type "Work on vendor code"
   (`project_type_kit` `vendor-code`), named as the vendor's project, its owner the company
   owner who accepted, its Sources the company's repositories in the vendor project's order
   (the map: the same repositories, in the same order, checked out into the same directories),
   and the fields `share`, `vendor_organization` and `share_version`; the dependency-map kit is
   asked for when the share holds the map, so the company's map is read from its own copies.
   It is made through a new core port, `studio_kit_ports::project::ProjectCreation`
   (`ensure_project`): the core's project creation run, as Studio, under an id the share
   chooses (`linked_project_id`, derived from the share), so asking again makes no second
   project. Each later published version runs it again: a repository that joined is added to
   the project's Sources; nothing is removed.
6. **Sharing again.** "Share again" on a company is the same Share project: the live share's
   repositories are read from the project again, the names it already has are kept, a new
   repository gets a proposed name, and the next version is published. Every repository is
   snapshotted again; an unchanged one is a no-op (4).
7. **Permissions.** Unchanged on the vendor's side (the vendor flag and the caller's access to
   the project). The company's project is created as Studio, never as the vendor: the
   company's acceptance is its consent, and the project is created only after it.
8. **Shared with** lists one entry per company: the share's state, the company's project once
   made, and its newest version with each repository's row (vendor repository → company
   repository, copying, copied with its commit, or failed with why).

Not changed: invitation and acceptance (§5), versions as copies (§3), revocation (§7).

## Amendment 2: the company answers above its project list

Date: 2026-12-18 · The invitation reached the company's owners only as an Inbox line
("… shares … with your organization: accept or decline") with nothing to press: the portal
had no screen that answers it, and an Inbox item of a kit opens its own `url` or its
workspace, never another screen (a kit's `destination.route` names only the kit's own
`screens[].route`).

1. **Where.** The company's owners see a vendor's invitations in their project list, where
   the project they accept will appear: the shell's Projects screen (a workspace's list)
   offers a generic slot, `workspace.projects.content`, above the list, and vendor-code-mfe
   fills it with "Invitations from vendors". The core names no kit (ADR-0079).
2. **What it shows.** Each invitation waiting for an answer: the vendor, the project, the
   kinds of parts offered (§5.1: nothing of their content) and the day it was sent, with
   **Accept** and **Decline** (Decline asks first: a declined share stays declined). After
   an answer the entry stays while the screen is open: the share's state, the gear's refusal
   when there is one (§5's checks: `NOT_AN_OWNER`, `SHARE_ANSWERED`, `SHARE_REVOKED`), and
   on accept the company's project, which opens from the entry once made. The workspace's
   project list is read again on accept and when a run ends while that project is being made.
3. **Whom.** The same routes and MCP tools as before (`share-invitations`, `…/accept`,
   `…/decline`; `project_share_invitations`, `project_share_accept`,
   `project_share_decline`): anybody but an owner of the company organization is refused
   the read and sees no block, not an error.
4. **The Inbox** keeps its item, now titled "… accept or decline it in Projects": it opens
   nothing, and says where the answer is given. (Amendment 4 moves that answer to the
   Inbox too, since a company with no workspace has no project list.)

Code: `studio-frontend/src-app/app/mfe/slots.ts` (`workspace.projects.content`),
`studio-frontend/src-app/mfe_packages/projects-mfe/src/screens/project-list/ProjectListScreen.tsx`,
`kits/vendor-code/mfe/src/screens/share-invitations/`, `kits/vendor-code/mfe/src/model/invitations.ts`,
`kits/vendor-code/backend/src/share_rest.rs` (`inbox_title`).

## Amendment 3: the company's project goes to the vendor's workspace

Date: 2026-12-18 · Amendment 1 made the company's project in the company organization's
first workspace, whatever that workspace holds. A company that works with several vendors
keeps each vendor's projects together: the project goes to **a workspace named after the
vendor**, made when the company has none.

1. **The vendor's workspace** is found by a mark, not by its name. When this flow makes or
   adopts a workspace, it marks it with a document of the gear on the workspace,
   `cf.studio.vendor_code.workspace_origin.v1` (`shared_from_organization_id`: the vendor
   organization), written only by studio-vendor-code
   (`studio_kit_ports::access::GearHeldMetadata`, through the kits' records port). The
   vendor's workspace is the one with the vendor's mark; when none has it, the one whose name
   is the default name, compared trimmed and without case, among the workspaces no other
   vendor marked. Accepting into that one marks it, so a later share finds it after a rename.
   Matching never depends on the language of the name: the mark decides.
2. **The default name** is `<vendor organization's name> — projects`, in English in the API.
   The portal proposes the same in the person's language (`<vendor> — проекты`,
   `<vendor> — المشاريع`) and sends the name the person confirmed.
3. **Accept takes an optional choice** (`POST …/shares/{id}/accept`, MCP
   `project_share_accept`), additive: a caller that sends nothing gets the default.
   - nothing: the vendor's workspace, made under the default name and marked when the
     company has none;
   - `workspace_id`: another workspace of the company (400 on `workspace_id` when it is not
     one), not marked: the vendor's next share asks again;
   - `workspace_name`: the company's workspace of that name (no other vendor's), else a new
     one by it; either is marked.
   The workspace is found or made, and marked, before the share changes, so a refused
   choice, or a mark that cannot be read or kept, leaves the invitation as it was and a
   retry finds the workspace already made. A mark is only ever added, never replaced: a
   workspace another vendor marked meanwhile refuses the accept with "try again". A
   workspace this flow makes gets an id derived from the company, the vendor and the name
   (as `linked_project_id` is), so two accepts that make it at once, on any replica, meet at
   account-management's primary key and end with one workspace; the second takes it, or
   answers "try again" while it is still being made. It is read and made through account-management as the caller (an
   owner of the company may make a workspace, as in the portal), and kept on the share
   (`company_workspace_id`): a project asked for later, when the first version lands, goes
   there too. A share accepted before this amendment has none, and its project stays in the
   first workspace.
4. **The answer says where.** `GET …/shares/{id}/workspace` (MCP `project_share_workspace`)
   tells an owner where the project would go: the vendor's workspace with how it was found
   (`marker` or `name`), the default name, and the company's workspaces. The accept answers
   the share after its project was asked for (`linked_project_id`), the `workspace` used
   (`created` when the accept made it) and `project_error` when the project could not be
   made now; the share stays accepted, and the next version asks again.
5. **The portal**: when the company has the vendor's workspace, the invitation says "Goes to
   the workspace …" and Accept answers at once. When it has none, Accept asks first: a new
   workspace, its name prefilled in the person's language and editable, or a workspace the
   company has.
6. **The creation port** gains `ProjectCreation::ensure_project_in` (provided: the first
   workspace, as `ensure_project`), filled by the core, which checks the workspace is the
   organization's. Listing and making workspaces needs no new port: the kit's gear uses the
   platform's account-management client, as the portal does.

Code: `kits/vendor-code/backend/src/workspace.rs`, `kits/vendor-code/backend/src/service.rs`
(`accept`, `workspace_plan`), `kits/vendor-code/backend/src/share_rest.rs`,
`kits/vendor-code/backend/src/mcp.rs`,
`studio-backend/crates/studio-kit-ports/src/project.rs` (`ensure_project_in`),
`studio-backend/src/organizations/kit_project_create.rs`,
`kits/vendor-code/mfe/src/screens/share-invitations/ShareInvitations.tsx`,
`kits/vendor-code/mfe/src/model/invitations.ts`.

## Amendment 4: the company answers where it lands, without a workspace or the kit

Date: 2026-12-22 · Amendment 2 put the answer above a workspace's project list, which is
drawn only inside a workspace. A company that gets its first vendor's invitation often has
none: its Projects shows Organization › Workspaces ("No workspaces yet"), the Inbox item
said "accept or decline it in Projects", and there was no place to answer. Amendment 3
already makes the vendor's workspace on accept, so answering needs no workspace.

1. **Where.** "Invitations from vendors" is also drawn in two places outside a workspace:
   the Inbox, above its list (`organization.inbox.content`), where the header's Inbox
   button and the item lead; and Organization › Workspaces, above the list, a new generic
   slot `organization.workspaces.content`, where Projects leads before the first
   workspace. The block above a workspace's project list stays. The Overview is not one of
   them: it is every member's landing page, and its "For you" copy of the item points to
   the Inbox. The core names no kit (ADR-0079).
2. **Outside a workspace** the block is told none (its entries ask for no workspace
   property): Accept assumes no current workspace, and the project goes where Amendment 3
   says, a new workspace named after the vendor when the company has none. After an accept
   the entry names that workspace with a way to open it, and the company's project with a
   way to open it once made; the organization's workspaces are read again when the accept
   made one, and when a run ends while the project is being made. Anybody but an owner sees
   no block, not an error.
3. **One root per place.** A lifecycle holds one root, so each place has an entry of its
   own (three entries of one block).
4. **The Inbox** item is now titled "… accept or decline it in Invitations from vendors,
   at the top of the Inbox"; it still opens nothing. Its source takes the
   `organization_id` the core's Inbox sends to every `endpoint` source
   (`GET …/share-inbox?organization_id=`), so its items are the invitations of the
   organization on screen, the same ones the block above it reads; it read the caller's
   home organization before. The header's Inbox count already counted the item: it
   answers from the same read as the Inbox list.
5. **A company that never installed the kit.** The kit is `optional` in Glasshouse: on,
   but installed only where somebody asks for it, and a company that receives a share
   has usually not asked. What a kit brings applies where it is installed, so such a
   company could neither see the block (a slot contribution shows only where its kit is
   installed) nor answer through MCP (the kit's tools answered `KIT_NOT_INSTALLED`); its
   Inbox item came only because the kit may also be a project's, which lists a built-in
   kit's `endpoint` sources everywhere. The receiving side now reaches every organization
   while the deployment runs the kit, by a mark the core reads without naming the kit: a
   built-in kit's `kit.json` names, in `every_organization`, the `endpoint` Inbox sources
   (`share-invitations`) and the claimed tools (`project_share_invitations`,
   `project_share_workspace`, `project_share_accept`, `project_share_decline`) that do,
   and the block's contributions carry `presentation.everyOrganization`, which the shell
   honours with the kits the deployment runs. A shelf kit may not carry the mark, and the
   shell drops it from a package loaded at run time. The vendor's side (sharing, Shared
   with, its other tools) still applies only where the kit is installed. Nothing is
   installed for the company on accept: its project is the kit's project type, whose
   creation installs the kit for that project and brings its model into the
   organization's; the versions that follow land through the vendor's proof, as before.

Code: `studio-frontend/src-app/app/mfe/slots.ts` (`organization.workspaces.content`,
`everyOrganization`), `studio-frontend/src-app/app/layout/KitSlot.tsx`,
`studio-backend/src/kit_registry/manifest.rs` (`every_organization`),
`studio-backend/src/kit_registry/inbox.rs`, `studio-backend/src/kit_registry/gate.rs`
(`tool_refusal`), `kits/vendor-code/kit.json`,
`studio-frontend/src-app/mfe_packages/organization-mfe/src/screens/workspaces/WorkspacesScreen.tsx`,
`kits/vendor-code/mfe/mfe.json`, `kits/vendor-code/mfe/src/shareInvitationsLifecycle.tsx`,
`kits/vendor-code/mfe/src/screens/share-invitations/ShareInvitations.tsx`,
`kits/vendor-code/backend/src/share_rest.rs` (`inbox_title`, `share_inbox`),
`kits/vendor-code/backend/src/service.rs` (`inbox`).

## Amendment 5: the vendor says which models the shared code may reach

Date: 2026-12-23 · Glasshouse workstream 14 (#1307). A company's developers work on the
vendor's code with model agents, and the code goes with every request. Whose call is which
models may receive it: the vendor's, as the code is the vendor's, with the company free to
be stricter.

1. **The vendor's list.** A share carries `allowed_models`, set by the vendor
   (`PUT /studio-vendor-code/v1/shares/{share_id}/models`, MCP `project_share_models`).
   An entry is a model (`claude-sonnet-4-5`), a prefix (`claude-*`) or a provider's or a
   gateway's models (`anthropic/claude-*`); ids compare without case, a `*` only ends an
   entry, at most 64 entries.
2. **The company narrows, never widens.** The company's owner may set `company_models`
   (`PUT …/shares/{share_id}/company-models`, MCP `project_share_company_models`): a model
   must be on both lists. It is kept on the share in the vendor's ledger, as the company's
   answer is, and it is a company tool every organization reaches (Amendment 4, 5).
3. **The default is none.** A share whose vendor set no list takes the installation's
   (`STUDIO_VENDOR_CODE_MODELS`, entries separated by commas); with none there, no model
   may receive the code. An empty list allows none. A deployment that ran shares before
   this sets the variable to keep its agents working, and each vendor then names its own.
4. **Where it holds.** The kit registers the model request guard (`studio_kit_ports::
   model_guard`, ADR-0039 Amendment 1): the assistant kit's proxy asks it before every
   request leaves and refuses on its error or silence. A request from a workspace the kit
   marked as a vendor's (Amendment 3) goes only to a model every share whose company project
   went there allows: a request does not say which project it is about, so the strictest
   applies; a marked workspace with no share takes the default. A request that names no
   model goes only without a body. Other workspaces, and requests outside a workspace, go
   as before. The refusal is `MODEL_NOT_APPROVED` (403), naming the model, never the code,
   and the proxy audits each decision. The guard keeps a workspace's rules 30 s, so a change
   reaches it within that.
5. **Audit.** Both settings are gated (`project_share.models_set`, `.models_narrowed`): where
   the edition guarantees the audit and the attempt is not kept, nothing changes.
6. **The edition's guarantee.** Glasshouse lists `model-guard` among its guarantees
   (#1223): an installation must not send a model request nobody checked. The kit is
   optional there, which still runs its gear and so registers its guard; only installing it
   in an organization is left to that organization. A deployment that switches the kit off
   starts with a warning that no guard is registered, and the proxy refuses every model
   request (`MODEL_GUARD_MISSING`, 503) instead of sending it unguarded.

Not yet: a screen for either list (the vendor's Shared with, the company's invitation
block); both are REST and MCP today. Code: `kits/vendor-code/backend/src/model_rules.rs`,
`model_guard.rs`, `service.rs` (`set_models`, `narrow_models`), `share_rest.rs`, `mcp.rs`,
`share.rs` (`allowed_models`, `company_models`), `kits/vendor-code/kit.json`.

## Open questions

1. **What stays with the company after revocation.** Recommendation: copies already
   delivered stay (the repositories in the company's Git space with their snapshots and the
   company's work, the read-only artifacts of the version it holds), and the linked project
   is marked "sharing ended"; only new versions stop. The alternative, removing the copies,
   takes back the company's own work in its branches and cannot take back what was cloned.
   Decide before the revoke issue is built.
2. **How the vendor finds the company.** Listing the installation's organization names to
   a vendor organization is the simplest; an invitation by an organization's id or slug
   reveals less. Recommendation: names to vendor organizations only.
3. **A company that declines and is invited again**: allowed, as a new share, unless the
   company's owner blocks the vendor. Whether a block exists is left for when it is asked
   for.
4. **Create the company's project without its acceptance** (Amendment 1). The feedback
   asks that sharing creates the project at the company; this amendment keeps §5's acceptance
   and creates it the moment the company's owner accepts (or when the first version lands,
   if they accepted earlier). If the company should get it with no answer at all, §5's
   rejected option comes back and needs the owner's decision.
5. **Flags of the map** (Amendment 1). The company's Sources keep the vendor's order and
   directories, not each source's `gears_here`, `publish_here` and `share_mode`; carrying
   them needs the creation port to take them.

## More Information

- Decisions of 2026-12-15 (the user's): a project is shared, not a repository (§1); the
  parts are chosen when sharing starts, change with the next version, and the share can be
  revoked (§2, §7); each publication is a version of copies, no live views (§3); step 1
  repositories, specifications and the component map, step 2 the domain model and documents
  (§4); the company accepts from its owner's Inbox, Studio creates the linked project, the
  company takes new versions when it chooses (§5, §6).
- Not in scope: changes going back from the company to the vendor (the `contributions` kit
  of the plan), release descriptions and a code owner's approval of a version.
- Work: epic #1212 "Glasshouse: a vendor shares a project with a company", with #1213 (model, versions, MCP), #1214 (step-1 parts), #1215 (vendor UI), #1216 (company side), #1217 (step 2), #1218 (migration).

## Traceability

- Code (Amendment 1): `kits/vendor-code/backend/src/share.rs` (`proposed_names`,
  `whole_project_parts`), `service.rs` (`plan`, `share_project`, `ensure_linked`),
  `share_rest.rs` (`share-plan`, `project-shares`), `mcp.rs`, `snapshot.rs` (`strict`);
  `studio-backend/crates/studio-kit-ports/src/project.rs` (`ProjectCreation`),
  `studio-backend/src/organizations/kit_project_create.rs`;
  `kits/vendor-code/mfe/src/screens/shared-with/`
- Code (before): `kits/vendor-code/backend/src/rest.rs`, `task.rs`, `snapshot.rs`;
  `kits/vendor-code/mfe/src/model/sharedWith.ts`; `kits/vendor-code/kit.json`
- Builds on: ADR-0073 (Amendments 3 and 4), ADR-0079, ADR-0070
- Plan: [`docs/glasshouse-plan.md`](../glasshouse-plan.md), [`docs/glasshouse/learn-demo.md`](../glasshouse/learn-demo.md) ("Vendor snapshot")
