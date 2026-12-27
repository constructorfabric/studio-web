---
type: design
status: accepted
owner: studio-team
---

# Technical Design — studio-artifact-ingest

- [x] `p3` - **ID**: `cpt-studio-design-artifact-ingest`

The gear-level design of `cpt-studio-component-artifact-ingest`. The
product-level view, and how this gear sits among the others, is in
[Constructor Studio's design](constructor-studio.md). The code is
[`kits/project-git/backend/src/artifact_ingest/`](../../kits/project-git/backend/src/artifact_ingest/).

## Table of Contents

- [1. Architecture Overview](#1-architecture-overview)
- [2. Principles & Constraints](#2-principles--constraints)
- [3. Technical Architecture](#3-technical-architecture)
- [4. Additional context](#4-additional-context)
- [5. Traceability](#5-traceability)

## 1. Architecture Overview

### 1.1 Architectural Vision

A repository's meaning is spread across places that answer different
questions: the provider's API knows the issues and pull requests, the checkout
knows the files, and neither knows how they relate. This gear normalizes them
into one typed shape, `gts.cf.studio.artifact.*` nodes with deterministic ids,
so a re-sync upserts rather than duplicates and a consumer traverses one graph
instead of three APIs.

A sync is a durable `artifact.ingest` run. It reads issues and pull requests
from the connector, files from a checkout, and writes nodes and edges to
graph-storage in bounded chunks. While it holds each document's text it hands
the documents to `cpt-studio-component-documents` to classify and counts the
comment threads the IDE committed beside them. It stores what a file is, never
its text.

The graph is the source of truth, but its projection cannot filter or order on
a payload field, and every listing narrows by scope, repository and the
artifact's own `updated_at`. So the listing fields are mirrored into a
Postgres table of this gear's, and scoped reads are one indexed query each.

### 1.2 Architecture Drivers

#### Functional Drivers

| Requirement | Design Response |
|-------------|------------------|
| `cpt-studio-fr-artifact-ingest` | `POST /sync` queues an `artifact.ingest` run that upserts nodes keyed on uuid5 instance ids; `/nodes`, `/edges`, `/activity`, `/source-activity`, `/open-pull-requests`, `/search`, `/quality`, `/files` and a project's `/builds` serve and extend what it wrote. |
| `cpt-studio-fr-repository-documents` | The run hands each prose file's path and text to `documents::port::DocumentClassifier` and forgets the bindings of files the repository no longer has. |

#### NFR Allocation

| NFR ID | NFR Summary | Allocated To | Design Response | Verification Approach |
|--------|-------------|--------------|-----------------|----------------------|
| `cpt-studio-nfr-durable-work` | Runs survive a restart | `ingest_task.rs` | A sync is a `studio-tasks` run, partitioned by provider, credential, scope and repository so two syncs of the same keys never run at once | `service.rs` unit tests |
| `cpt-studio-nfr-credential-isolation` | No secret in a session, a browser or a response | `ingest_task.rs`, `connectors::sdk::git_checkout` (`connectors/clone.rs`) | The run payload carries the credstore reference, not the token; the token reaches `git` through a one-shot credential helper reading an environment variable, never the URL, arguments or a log line | `connectors/clone.rs` unit tests |
| `cpt-studio-nfr-list-pagination` | One paging contract | `/nodes`, `/edges` | `offset` and `limit` (1–200, default 50) | `index_tests.rs` checks the index against the in-process listing over a query matrix |

#### Key ADRs

| ADR ID | Decision Summary |
|--------|------------------|
| `cpt-studio-adr-types-registry-catalogs-meaning-graph-storage-contracts-storage` | The artifact types are cataloged in the types-registry and registered in graph-storage as derivations of its `owned_node` and `static_edge` families. |
| `cpt-studio-adr-studio-events-push-channel` | A sync's progress reaches the portal as `task_run` events. |

### 1.3 Architecture Layers

| Layer | Responsibility | Technology |
|-------|---------------|------------|
| REST | Sync, reconcile, listings, activity, search, findings, files | `OperationBuilder` routes in `rest.rs` |
| Run | One repository into the graph | `ingest_task.rs` over `service.rs` |
| Channels | Connector API, checkout, tree API | `connectors::sdk::ConnectorDriver`, `connectors::sdk::git_checkout` (`connectors/clone.rs`) |
| Normalization | Type ids, instance ids, schemas | `gts.rs`, schemas in [`studio-backend/gts/artifact/`](../../studio-backend/gts/artifact/) |
| Store | Graph writes and reads, the index in step | `graph.rs` (contract and in-memory fallback), `graph_backend.rs`, `index.rs` |
| Storage | Nodes and edges; the listing mirror | graph-storage; PostgreSQL database `studio_artifact_index` |

## 2. Principles & Constraints

### 2.1 Design Principles

#### Read the disk that already holds the repository

- [x] `p2` - **ID**: `cpt-studio-principle-artifact-ingest-file-channels`

Files come from three channels, tried in order, because cloning a repository
twice wastes the disk that already holds it:

1. the project's one checkout of the source (below), fetched up to the
   remote when it is there and cloned by the sync when it is not;
2. the gear's own legacy shallow clone (`STUDIO_ARTIFACT_WORKDIR`, opt-in),
   `--depth 1` on a single branch -- only for a sync that names no project
   or workspace, or when the clone in 1 failed;
3. the connector tree API, metadata only, when there is no disk to use.

#### One server clone per project source; reads never go to the provider

- [x] `p1` - **ID**: `cpt-studio-principle-artifact-ingest-one-checkout`

Each project source has ONE clone on the server: `{root}/{project_id}/{dir}`
(`dir` is the source's directory from `project.config`,
`project_sources::checkout_dir`). The root is chosen once, at startup, and
the layout and code path are the same whichever it is:

1. `STUDIO_WORKSPACES_ROOT` when it is set -- the directory the IDE's
   sessions work in (docker-compose; on a cluster,
   `studio_session::config::k8s_workspace_shared_claim` mounts the same
   volume in the backend), so the IDE and the sync agree on one path;
2. otherwise `STUDIO_ARTIFACT_WORKDIR` -- a cluster whose sessions keep
   their own volumes (Dev, Test). The chart mounts it as the persistent
   `backend.artifactClone` claim, so the checkouts, their whole history and
   `refs/studio/synced` outlive a backend restart. The IDE then keeps its own
   copy; the server's readers still read one clone;
3. otherwise `~/.cf-studio-workspaces`, the session gear's default.

A sync that is not told the directory (the portal's Re-sync sends none)
reads it from the project's config; it used to guess none, miss the IDE's
checkout and fall back to the tree API.

- **Only the artifact sync fetches it from the provider.** When the checkout
  is there it is fetched and fast-forwarded (`update_shared_checkout`, never
  over local edits); when it is not, the sync clones it there -- every branch
  and the whole history, or `STUDIO_CHECKOUT_DEPTH` commits of the source's
  branch when that is set. A clone that fails says why on the project's
  Sources (clone status) and the sync falls back as above.
- **The sync marks what it read**: `refs/studio/synced` points at the commit
  it walked. Readers read that commit (`git cat-file`, `ls-tree`, `log`),
  never the working tree, which the IDE may have moved or edited since.
- **Every other gear reads through `port::ProjectCheckout`**:
  `project_checkouts(ctx, project)` gives each source of the project (its
  config read as the caller) with its `SourceCheckout` -- the directory, the
  synced commit, whether it is shallow -- whose `read_file`, `read_file_at`,
  `resolve`, `ls_tree`, `log`, `log_at` and `authors` run local git off the
  async runtime. No method touches the network. A source never synced answers
  `None`, and the reader says "not synced yet: Re-sync the project"; it never
  asks the provider instead.
- **A copy that has to sit elsewhere is filled from the checkout, locally.**
  The Gearbox engine names a root by its directory, so a project's roots and
  home live under `STUDIO_GEARBOX_WORKDIR/gearbox-roots/<key>/repo`: that copy
  is fetched from `file://<checkout>` at the synced commit
  (`git_checkout::mirror_local_into`, `--depth 1`), never from the host.
  A server-side Research build copies the code the same way.
- **Old layouts are read, not written.** A legacy `STUDIO_ARTIFACT_WORKDIR`
  clone (`{secret_ref}__{owner_repo}`) is read while it is a project source's
  only clone (`CheckoutLayout::LegacySyncClone`); the next sync of the project
  clones the project layout beside it, after which it is unused and can be
  deleted. The server never deletes one itself: a legacy clone is keyed by
  connection and repository, not by project, so one project's sync cannot
  tell whether another project still reads it. An operator deletes them once
  every project has synced (`deploy/README.md`). Gearbox's old
  `gearbox-roots/<key>/repo` clones of project sources are refilled from the
  checkout on the next read.

What is NOT a project source keeps its own clone, refreshed in the background
and never fetched on a request: the platform's and the organizations' gear
repositories (Gearbox's corpus, the components catalogue's sync), an
organization's kit shelf, a report's plan file. Provider calls that remain on
a request path are writes (commits, pull requests, tags, workflow dispatch,
issue creation), CI-artifact downloads, and review threads
(`studio-documents` remarks), which are not repository content.

#### The graph keeps what a file is, not what it says

- [x] `p2` - **ID**: `cpt-studio-principle-artifact-ingest-no-file-text`

A sync reads the text of prose files and of comment logs only, to classify
them and count threads, and stores neither. The graph is not a blob store and a
node payload is capped near 64 KiB. The `file_content` nodes earlier syncs
wrote (an 8,000-character excerpt each, for a search nothing called; 19,950 of
them and 136 MB with embeddings on studio-dev, 2026-10-05) are retired by the
next sync of their repository. Whoever needs a document's text reads it from
the checkout through `port::RepoFileReader`.

#### A forgotten node is retired, not deleted

- [x] `p2` - **ID**: `cpt-studio-principle-artifact-ingest-retire`

A file the repository no longer has, or a repository a project detached, is
overwritten with a `studio_artifact_retired` payload and its edges removed,
and readers skip it. Files are forgotten only when the listing of the
repository was complete: a failed walk reads as no files and a truncated one
as fewer, and believing either would forget files that still exist.

#### Every artifact read and write goes through the indexed store

- [x] `p2` - **ID**: `cpt-studio-principle-artifact-ingest-indexed-store`

`IndexedGraphStore` changes the graph first, then the index, in the same call.
A write that bypasses it leaves the index behind the graph. When the index
cannot follow a change, the tenant's fill row is withdrawn: readers fall back
to the graph and the next read refills. Scoped reads use `list_in_scope`,
`count_in_scope`, `files_in_scope` or `page`; `list()` followed by a filter is
the walk the index replaced.

### 2.2 Constraints

#### graph-storage cannot narrow by payload, and cannot page past its caps

- [x] `p2` - **ID**: `cpt-studio-constraint-artifact-ingest-graph-limits`

The projection filters and orders on `node_key`, `name`, `created_at` and
`updated_at` only. Without the index a scoped listing pages the tenant's whole
typed node set: 28,717 nodes, 31 MB and 144 sequential round trips, a p95 of
8.06 s on studio-dev, and 12–20 s per walk when measured again on 2026-09-25.
weftgraph 0.1.1 filters and orders on declared payload paths but has no count,
no offsets and no indexed payload ordering, so the index stays until it does
(request 5 in [`graph-storage-requests.md`](../../docs/upstream/graph-storage-requests.md));
then the index is deleted rather than kept in step.

Relations are read by seeded traversal, 400 seeds per call with a budget of
10,000 nodes, seeds included; a batch that exhausts the budget is halved and
re-read, which finds the node that filled it in about nine steps. It replaced
one node read per seed, which took 8,825 reads for one request and silently
clipped every node past `node_read_max_adjacency`: 27,852 of 79,184 relations,
35%. The residual, 5,944 relations on three nodes, is not this gear's to fix:
`node_read_max_adjacency` validates to 1,000 and `traversal_max_nodes` to
10,000, and neither call pages (request 6). `traversal_max_nodes: 10000` is set
in every config profile, because the default 1,000 truncates a 400-seed chunk.

#### Bounded syncs

- [x] `p2` - **ID**: `cpt-studio-constraint-artifact-ingest-bounds`

A sync reads a repository's files, issues, pull requests, comments and
commits whole: every listing is walked until the provider answers an empty
page, and no count of files, items or pages stops it. Ceilings used to (10,000
files, 20,000 comments and commits, 50 pages of 100 per channel), and a large
repository came in cut short -- one at exactly 5,000 merge requests and
5,000 commits -- with nothing on the run to say so. What is left
is a guard against a provider that never ends: a page that repeats the one
before it, or 100,000 pages, stops the walk and is logged as an error naming
the repository (`paging.rs`). Memory stays bounded by storing as it reads:
each page of nodes is flushed as it comes, files 1,000 at a time. Time is
bounded per attempt, not per sync: a listing that does not fit stops at a
page and the next attempt goes on from it (§ the `artifact.ingest` task,
`listing_cursor.rs`).

What is bounded is what is read again every sync and matters newest first:
the newest 100 CI runs of each of up to 20 active workflows (300
repository-wide when the
workflows cannot be listed; read again every sync, so a run that was in
progress shows how it ended; a failed read is kept on the repository node as
`ci_error`, beside `ci_runs`), the newest 200 CI artifacts and 200 releases
(read again every sync: artifacts expire, releases gain files), and review
threads of at most 200 open pull requests. Nodes and
edges are flushed 1,000 per call (edges went from 5,000 after a large ingest
took part in an OOM kill, studio-web#561), and a process runs at most
`ingest.parallel` ingests at once (1..=8, default 1, `STUDIO_INGEST_PARALLEL`;
one since #563, the compose stand runs three) while other task types
proceed.

## 3. Technical Architecture

### 3.1 Domain Model

- [x] `p2` - **ID**: `cpt-studio-entity-artifact-node`

Node types `gts.cf.studio.artifact.{repo,issue,pull_request,file,user,spec_finding,comment,commit,file_content,mapping_decision,workflow_run,workflow_job,build,build_artifact,release}.v1~`;
`build_artifact` is a file a CI run uploaded and the provider keeps until
`expires_at`, keyed by the provider's artifact id; `run` names the
`workflow_run` node that kept it; `release` is a repository's release with
its attached files in `assets`. Both carry `repo_full_path` and only a
description: the bytes stay with the provider, and a download is a link it
signs for about a minute, asked for when someone clicks (`outputs.rs`);
`workflow_run` is one CI run of one workflow on one commit, keyed by the
provider's run id (a re-run upserts over it), and is what a project's Builds
tab reads (ADR-0045);
`workflow_job` is one job of a completed run's attempt, keyed by the
provider's job id: its `run` (the run's node), `attempt`, name, conclusion,
the first step that failed, and when it started and finished. Beside the run,
not inside it, so the sync re-reading a run does not wipe its jobs; a sync
asks for the jobs of at most 40 newest completed runs whose attempt has none
yet, so a steady sync asks only for the runs finished since the last one. The
project's Tests tab reads them;
`build` is one build the IDE ran -- Build or Run in a member's desktop or a
session -- as it reported it (ADR-0045 phase 2, `builds.rs`): keyed by
(project, the IDE's build id), so the report of its end lands on its start;
`where`, `action`, `status` (`running`, then `passed`, `failed` or
`cancelled`), the product and profile, the commit and branch, `started_at`,
`finished_at`, `duration_ms`, the first error and its step when it failed,
the images it built, and `reported_by`, which keeps the starter. A finished
build is not changed: a further report is 400 `BUILD_FINISHED`. It carries
`project_id` and `workspace_id` like a finding, and no `repo`, so a sync's
pruning never takes it. For ADR-0048 a build also carries what it published:
`images` (`[{app, image}]`, the image with registry, tag and, from CI, digest)
and `chart` (`{reference, version}`, an `oci://` chart). A pipeline's build has
`where: ci` and id `ci-run-<run id>`: the sync downloads each run's
`studio-build` artifact (a zip, at most 1 MiB) through the provider's signed
link, reads `studio-build.json` from it and records the build once; a report
that says `ci` through REST is refused, so nobody records one in a pipeline's
name. A build Studio ran (`where: studio`) also says where it ran and with
what (ADR-0059, `port::BuildPlace`): `environment_id`, `environment`,
`namespace`, `git_ref`, `source_connection_id`, `source_connection`,
`builder_image` and `gearbox_version`, kept from the start unless a later
record says them again. `port::BuildRecords` gives another gear a project's
build by id, with its failure and its place, which is how studio-environments
deploys one and answers the log of a build that failed as it started;
`repo`, `file`, `issue` and `pull_request` are listed by default and the rest
only when asked for by type. Edge types
`gts.cf.studio.rel.{artifact_of,contains,authored_by,modifies,duplicates,traces_to,finding_on,comment_on,content_of,decision_on,reviewed_by,assigned_to,closes,references,part_of}.v1~`.
Instance ids are uuid5 of a stable key that includes the source scope, so the
same repository attached to two projects is two sets of nodes. A
`spec_finding` is keyed on (detector, subject), so re-running a detector
upserts: one current finding per detector per document. A
`mapping_decision` is keyed on (document, section, capability, gear), so
deciding again replaces the decision; it is written for
`cpt-studio-component-spec-mapping` and linked to a bound file by `decision_on`. A file node carries
`open_threads` and `resolved_threads`, counted from the IDE's append-only
comment logs under `.studio/comments/` with the ordering rules of
`kits/ide/theia/product-ext/src/browser/comment-log.js` mirrored; the repository node
carries `open_document_threads` and, where the provider can say,
`open_review_threads`. A count is kept, never a message. Its images and chart become the project's image records in
`studio-environments` too (`environments::images_sink`, ADR-0062 §4).

A `pull_request` node carries, beside what the listing always gave, `draft`,
`requested_reviewers` and `requested_teams` (still owed a review: GitHub drops
a login when its review arrives and puts it back when review is asked for
again), `assignees`, and, for an open pull request whose reviews were read,
`reviews` (each reviewer's last word: `approved`, `changes_requested` or
`commented`, an approval or a request for changes outranking a later comment)
and `review_decision` (`approved`, `changes_requested`, `review_required`;
derived here, because GitHub's own is null without branch protection). They
were added to `pull_request.v1` as optional fields (ADR-0013 §5, additive): a
node written before them reads as having none, and `reviews: null` means "not
read", never "nobody reviewed". `reviewed_by` links a pull request to everyone
asked to review it or who did, and `assigned_to` to its assignees. Edges only
accumulate, since a sync upserts them; who is owed a review now is on the
node. Only the GitHub driver lists pull requests at all
(`cpt-studio-constraint-connector-github-depth`); its listing carries draft,
reviewers, teams and assignees at no extra cost, and the reviews come in the
review-threads GraphQL query the sync already ran, so nothing adds a call.

Items are linked to each other for `cpt-studio-adr-change-unit` (ADR-0047 §3).
A `pull_request` node also carries `head_sha`, `merge_sha` (only once merged)
and `links`: every item its title and body name, each as `{relation, repo,
number}`, where `relation` is `closes` (after a closing keyword: `Closes #1,
#2 and #3`) or `references`, and `repo` is null for this repository. The text
is read by `connectors::references`, the one resolver, in the syntax the
driver declares (`reference_syntax`); code blocks and code spans are skipped.
An `issue` node carries `parent` (`{repo, number}`, a sub-issue's parent) and
`iteration` (the milestone's title). The links become edges once the
repository's listing is done: `closes` (pull request → issue), `references`
(pull request → issue or pull request; a "closes" that names a pull request is
a reference) and `part_of` (issue → issue). Only a target in the same
repository and in this sync gets an edge; the rest, another repository's item
or one outside an incremental sync's window, stays on the payload for a reader
to place.

- [x] `p2` - **ID**: `cpt-studio-algo-artifact-ingest-pull-request-waits`

Who an open pull request is waiting on is one bucket, checked in order, in
`pull_request_waits.rs`: `draft` (the author's); `author` when a request for
changes stands from somebody not asked to look again; `review` when a login or
a team still owes a review; `author` when review conversations are open or it
was only commented on; `merge` when approved with nothing outstanding (the
author's move); otherwise `nobody`, open and not a draft with nobody asked.
`/open-pull-requests` reads the project's `pull_request` and `repo` nodes
through the index and names each login as a member of the project's
organization through `MemberAliases`, only where the member CONFIRMED the
account (ADR-0012). Given `workspace_id` instead, it reads every project of the
workspace and lists a repository two of them sync once; `waiting_on=me` keeps
what waits on the caller, resolved to a person through `PersonResolver`.

### 3.2 Component Model

#### Ingest run

- [x] `p2` - **ID**: `cpt-studio-component-artifact-ingest-run`

##### Why this component exists

Cloning and walking a repository takes seconds to minutes. It was a
`tokio::spawn` beside a `Mutex<HashMap>` that died with the process: a poll
after a redeploy answered "no such sync task" about a sync that had run, and
nothing could be cancelled or seen failing.

##### Responsibility scope

`ingest_task.rs`, task type `artifact.ingest`: resolves the token from the
credstore reference per attempt (a rotated token is picked up by a retry),
runs the pipeline in `service.rs`, reports progress, classifies documents and
forgets gone files. The route resolves the token once before enqueuing so a
malformed reference is a 400 there, but a reference that resolves to nothing
is not refused: a public repository syncs without credentials. Queued syncs of
the same partition coalesce.

A sync reads only with the organization's own token
(`cpt-studio-constraint-connector-own-connections`): the connection holding
its `secret_ref`, found from the project (else the workspace, else the
caller's tenant), must be held by that organization, one of its workspaces or
one of its projects. The route answers 400 `CONNECTION_NOT_OWNED` otherwise,
and so does a reference no such connection holds; the run checks again per
attempt and fails for good, so a push-triggered sync is held to the same
rule. Credstore lends a token to every tenant below its holder, so without
this check an organization's sync could read a repository with the platform's
token.

A sync larger than one attempt goes on in the next. An attempt works to a
12-minute budget inside the queue's 15-minute lease.

The listings come first: issues, pull requests, commits, and the comments of
a provider that lists them repository-wide (none does today)
(`listing_cursor.rs`). Each asks for its pages until 90
seconds short of the deadline -- after at least one page past where it
started, so every attempt gets somewhere -- and each page is stored as it is
read. Where the walk is is kept on the repository node as `listing`: per
listing the last page read, the items counted before it and whether it is
done, plus when the walk began and with which `since`. It is written with the
listings' edges and authors (in that order, so it never says more than the
graph holds) every 2 minutes of listing and when a listing stops, and cleared
when the sync is complete. The next attempt -- or a retry by hand, or the next
scheduled sync, within 24 hours and with the same `since` -- asks for that
page again (one page of overlap) and goes on. The listings are ordered so a
page boundary stays put while the walk runs: issues, pull requests and
comments newest *created* first (GitLab `order_by=created_at`, GitHub
`sort=created`), commits newest first. What arrives between two attempts
lands in front and only pushes what was read further back -- duplicates,
never a gap; an item deleted ahead of the cursor pulls the rest forward, which
the overlap page covers up to a hundred times. (Ordered by last update, as
they were, an item touched between attempts jumped to the front and was never
read by that walk.) What was created after the walk began comes with the next
sync, which starts from page 1. A sync that finishes in one attempt asks
every page once, as before, and writes nothing extra.

Nothing after the listings runs on a part of the items: while a listing is
left, the attempt stops there and answers `Retry` with "listed N issues, M
merge requests … so far, K listings not read to the end yet"
(`listings_left` on the result; the counts are the walk's, across its
attempts). The repository's record keeps its last finished sync meanwhile.
Once every listing is read the cursor says `listed`, and the attempts after
do not list again: the issues and pull requests an earlier attempt listed are
taken from the graph -- the numbers comments and mentions resolve against,
the mentions and parents they carry (read again from their stored title, body
and `parent`, so one naming an item a later attempt listed still becomes an
edge), and whether their files are linked and comments read (`null` marks
are queued). An attempt whose listings took over a minute and ended with
less than 6 minutes to go hands the rest to the next (`rest_left`): a first
clone alone can take minutes.

Linking pull requests to
the files they changed (`modifies`, one provider call each, several in flight
where the driver allows it -- six on GitLab, one on GitHub) stops 4 minutes
short of that, and the rest of the sync stores what it has. Each pull request
node carries `files_linked`, the head it was linked at; a sync asks only about
the pull requests whose head moved or that were never linked, and writes each
portion's edges, then its marks, as it goes.

Comments go the same way. GitLab keeps notes on each merge request and issue,
and GitHub, which has a repository-wide listing, is read per item too so a
sync need not walk every comment again: comments are read item by item, six
in flight on GitLab and one on GitHub, stopping 2 minutes short of the
deadline (`item_comments.rs`; GitHub's `/issues/{n}/comments`, which holds a
pull request's conversation too, every page). Each issue and pull request
node carries
`comments_read`, its `updated_at` when its notes were read; a new or edited
note touches its item, so a sync reads the notes only of the items that
changed or were never read, and stores each portion's comment and author
nodes, then their edges, then the marks. (On GitHub editing a comment may not
touch its item; such an edit arrives with the item's next change.)

The result counts what the repository holds, not what the pass wrote:
`comments` and `stored` (the repository's nodes -- itself, its items, files
and their text, comments, commits, CI runs and jobs, build artifacts and
releases; not the people, who are the connection's) are counted from the
store once the sync is over, so a sync that carried most items still says how
many there are. `nodes_written` is what this pass wrote, and the only node count
the progress ticks carry.

An attempt that stopped with listings, pull requests or comments left answers
`Retry` with "listed … so far", "linked X of Y" or "read the comments of X of
Y" and the next attempt continues -- as does a retry by hand or the next
scheduled sync, since every cursor is in the graph, not on the run: a run's
payload is what the route queued, and a retry by hand is another run. The
last attempt ends `Done` with the count instead of failing.

##### Responsibility boundaries

Does not decide what a file is; `cpt-studio-component-documents` does.

##### Related components (by ID)

- `cpt-studio-component-tasks` — runs as
- `cpt-studio-component-connector` — reads sources through its drivers
- `cpt-studio-component-documents` — classifies through

#### Artifact index

- [x] `p2` - **ID**: `cpt-studio-component-artifact-ingest-index`

##### Why this component exists

A 60-second per-tenant cache of the projection (budget 40,000 nodes) was not
enough: the node listing and the file listing together exceed it and evict
each other, so the Artifacts and Specs screens paid for a walk nearly every
time.

##### Responsibility scope

`index.rs`: one row per listed node with its narrowing fields as columns. A
tenant is served from it only after a fill copied its graph in and wrote its
`studio_artifact_index_fill` row; the fill runs in the background on the first
read, and a failed fill is retried no sooner than 60 seconds later. `/nodes`
with a `scope` is one `SELECT … LIMIT` with a `COUNT`; `/activity`,
`/edges?scope=`, the portfolio counts and the documents gear's file list are
one indexed query each. `/source-activity` (`GraphStore::repo_activity`) reads
no payload: the pull requests as five columns, the repositories with commits as
one `GROUP BY`, and only the commits whose `created_at` is in the window; the
fold is `activity::repo_activity`, and `index_tests` compares the two.
On the domain model, `/activity` reads a page (`GraphStore::feed_page`,
studio-web#1077): the findings by `recorded_at` and the comments by
`created_at` (or `updated_at` when they have none), each newest first, after
the cursor and at most `limit + 1` rows, then only the pull requests, issues
and repositories those comments are on (`feed_targets`). The cursor is the last
event's time and id (base64url JSON with the first page's total); the order is
the time as text, descending, then the id, undated last, so the keyset read and
the whole read of the reference store (`whole_feed_page`) cut the same pages.
`/specs-per-source` asks for the decided and the prose files by id (`repos_of_files`).

##### Responsibility boundaries

Optional: without the gear's `database:` block every listing reads the graph
as before. Never holds file content. The graph still serves search, relations
and unscoped listings.

##### Related components (by ID)

- `cpt-studio-component-graph-storage` — mirrors

### 3.3 API Contracts

- [x] `p2` - **ID**: `cpt-studio-interface-artifact-ingest-rest`

- **Contracts**: `cpt-studio-interface-rest-api`
- **Technology**: REST/OpenAPI through `api_gateway`
- **Location**: [`studio-backend/docs/api-contract.json`](../../studio-backend/docs/api-contract.json)

**Endpoints Overview**:

| Method | Path | Description | Stability |
|--------|------|-------------|-----------|
| `POST` | `/studio-artifact-ingest/v1/sync` | Queue an `artifact.ingest` run; the task id is the run id on `/studio-tasks/v1/runs/{id}` | unstable |
| `POST` | `/studio-artifact-ingest/v1/reconcile` | Forget, in one scope, every synced repository not in `keep`, with its document bindings | unstable |
| `POST` | `/studio-artifact-ingest/v1/sources/detach` | `?project_id=`, `{clone_url}`: take a source out of the project's config and forget what was synced from it, as one resumable `artifact.source_detach` run (202 `{run_id}`); checked as the caller at enqueue (the project reached, the source listed, else 404), the run writes the config as the worker scoped to the project, behind any sync of the repository still running. Issue #1042 | unstable |
| `GET` | `/studio-artifact-ingest/v1/nodes` | Ingested nodes by `type`, `scope`, `repo`, `q`, `sort=updated`, `offset`, `limit` | unstable |
| `GET` | `/studio-artifact-ingest/v1/edges` | Relations as endpoint pairs, by `scope` | unstable |
| `GET` | `/studio-artifact-ingest/v1/source-activity` | Pull requests and commits per repository over `days` (default 7, at most 90) | unstable |
| `GET` | `/studio-artifact-ingest/v1/activity` | One project's checks and comments, newest first, a page at a time: `limit` events (100 when not given, at most 200) and `next_cursor` while older ones follow, sent back as `cursor` for the next page; `total` is the feed's, as its first page counted it. Each event names its pull request, issue or document by `document_id` from the answer's `included.documents` (number, title, state, address, repository), marks automation authors `by_bot`, and carries a comment's `text` and `url`. MCP: `project_activity` | unstable |
| `GET` | `/studio-artifact-ingest/v1/outputs` | What a `?project_id=` project's builds produced: the `build_artifact` and `release` nodes, newest first; `kind` keeps one of the two, `run` one run's artifacts. The Artifacts tab's Outputs | unstable |
| `GET` | `/studio-artifact-ingest/v1/outputs/{output_id}/download` | For a member of the project: the provider's signed link to a CI artifact's zip or to the release file `asset_id` names, asked for through the connection of the repository it came from (only one the organization owns, `CONNECTION_NOT_OWNED`). Answered as `{url}`, not as a redirect -- a browser navigation carries no bearer token -- and nothing is downloaded through Studio. 400 `NOT_DOWNLOADABLE` (expired, or a release without `asset_id`), 400 `DOWNLOAD_REFUSED` (the provider's words) | unstable |
| `GET` | `/studio-artifact-ingest/v1/runs` | One project's CI runs (the `workflow_run` nodes the sync keeps, ADR-0045), by `revision` (full or short sha) or `branch`, newest first; `latest_completed` names the newest completed run on a mainline (main, master, trunk), else the newest completed run: the execution evidence the `tests` stage check reads (issue #783). Each run carries `jobs`, those of the attempt it is at, with `failed_step` and `duration_seconds`. The `DeliveryEvidence` port gives the documents gear the same runs and the count of open pull requests waiting on review | unstable |
| `GET` | `/studio-artifact-ingest/v1/open-pull-requests` | One project's (or, by `workspace_id`, a workspace's) open pull requests, each in one bucket (`review`, `author`, `merge`, `draft`, `nobody`) with the people it waits on, longest-quiet first; `members_known` says whether accounts were matched to members; `waiting_on=me` keeps the caller's | unstable |
| `POST` | `/studio-artifact-ingest/v1/quality` | Upsert `spec_finding` nodes and derived `duplicates`/`traces_to` edges | unstable |
| `POST` | `/studio-artifact-ingest/v1/search` | Hybrid retrieval when embeddings exist, else lexical | unstable |
| `POST` | `/studio-artifact-ingest/v1/files` | Register a file-storage object reference as a `file` node, idempotent by (project, path) | unstable |
| `POST` | `/studio-artifact-ingest/v1/builds` | Record a build the IDE ran in the project `?project_id=` names: its start, or its end over its start (ADR-0045 phase 2); 404 when the caller does not reach the project | unstable |
| `GET` | `/studio-artifact-ingest/v1/sources/clone-status` | `?project_id=`: one item per source in the project's config, in its order -- the last clone or fetch of it (`cloned`, `failed`, `never`), `at`, `by` (`desktop` through studio-git, `ide_session` at a session's launch), and for a failure its `cause` and the `action` that fixes it, each also as a sentence. 404 when the caller does not reach the project's config, 503 without the gear's database. The Sources tab's Clone column and the `project_sources` MCP tool. Issue #1071 | unstable |
| `GET` | `/studio-artifact-ingest/v1/sources/languages` | `?project_id=`: one item per source in the project's config, in its order -- the languages of the commit its last sync read (`state` `counted`, `commit`, `computed_at`, `total_bytes`, `languages: [{name, kind, bytes, files, share}]`, biggest first; `never` before the source has a checkout here) -- and `project.languages`, the sources summed. `kind` is linguist's `programming`, `markup`, `data` or `prose`. 404 when the caller does not reach the project's config, 503 without the gear's database. The Overview's Languages card (activity-mfe `overviewLanguages`, the Git kit's) | unstable |
| `POST` | `/studio-artifact-ingest/v1/builds/dispatch` | Build in CI: start the `?project_id=` project's build workflow (`project.config` `build`) or the one named, through that repository's connection -- only one the organization owns (`CONNECTION_NOT_OWNED`); a provider's refusal is 400 `CI_REFUSED` (ADR-0045 phase 3) | unstable |

Without a connector driver linked the routes stay mounted and answer 503 with
the reason. In process the gear
publishes eight ports on the ClientHub (`port.rs`): `ProjectCheckout` (the
project's one checkout of each source at the commit its last sync read; see
`cpt-studio-principle-artifact-ingest-one-checkout`), `RepoFileReader` (a
checkout's text files, and the commit and branch it is at), `ArtifactFiles` (a scope's file nodes),
`ArtifactCounter` and `ProjectSignalSource` (portfolio and projects-table
rollups), `ProjectWork` (a scope's issues, pull requests and commits with their
text, which the documents gear links to the identifiers its documents define),
`SpecFindingWriter` (where a Spec Quality run records findings), and
`MappingDecisionStore` (where `cpt-studio-component-spec-mapping` keeps a
member's mapping decisions). With its database it also publishes
`CloneOutcomes` (`clone_status.rs`), where `cpt-studio-component-git-proxy`
records a desktop's clone or fetch of a project source and
`cpt-studio-component-session` a launch that clones a source without the token
its connection should lend (#1071).

The gear is the project-git kit's (ADR-0079), and the core's screens and
webhook reach it only through the core's neutral ports, which the kit fills
(`kits/project-git/backend/src/sync_ports.rs`): a Git space's signed event
queues an `artifact.ingest` run through `studio_kit_ports::repository_events`
(the core checks the signature and queues the run on its own proof of the
organization; it names neither the task type nor the payload); Search finds
what the sync holds through `studio_kit_ports::search` (`/search` behind
`GET /studio-user/v1/me/search`); People reads a project's open pull requests
and checks and comments through `studio_kit_ports::signals`
(`/open-pull-requests` and `/activity` behind
`GET /studio-user/v1/me/work-signals`; the feed walked page by page until a
page reaches past People's 90 days). Without the kit nothing is queued,
Search finds places only, People draws from what the core knows, and Sources
lists the project's sources with no activity.

### 3.4 Internal Dependencies

| Dependency Gear | Interface Used | Purpose |
|-------------------|----------------|----------|
| `types_registry` | SDK client | Register the artifact types at init |
| `credstore` | `CredStoreClientV1` | Resolve the connector token per attempt |
| `cpt-studio-component-connector` | `ConnectorDriver` per provider, from the ClientHub; `connectors::sdk::git_checkout` | Issues, pull requests, tree listings; the opt-in shallow clone, its fast-forward and the walk of a checkout |
| `cpt-studio-component-graph-storage` | `GraphStorageClientV1` (feature `graph`), resolved in the REST phase | Nodes and edges; an in-memory store without it |
| `cpt-studio-component-documents` | `DocumentClassifier`, `BindingNames` from the ClientHub | Classify synced files; name findings in the feed |
| `cpt-studio-component-tasks` | `sdk::register`, `TaskQueue` | The `artifact.ingest` task type |
| `cpt-studio-component-user` | `MemberAliases` from the ClientHub, per request | Name a pull request's accounts as the organization's members; without it every account reads as a bare login and `members_known` is false |
| `cpt-studio-component-account-management` | SDK client, per request, as the caller | The organization a project hangs under (project → workspace → organization) |

### 3.5 External Dependencies

#### Source hosts

| Dependency Gear | Interface Used | Purpose |
|-------------------|---------------|---------|
| `cpt-studio-component-artifact-ingest` | `git` over HTTPS for the opt-in clone; the provider API through the connector drivers (`cpt-studio-contract-provider-apis`) | Files, issues, pull requests, comments, commits |

#### PostgreSQL

| Dependency Gear | Interface Used | Purpose |
|-------------------|---------------|---------|
| `cpt-studio-component-artifact-ingest` | `toolkit-db` (raw-SQL migrations) | The index tables of §3.7 |

### 3.6 Interactions & Sequences

`cpt-studio-seq-create-project` shows the portal starting a sync when a
project is created.

#### Sync a repository

**ID**: `cpt-studio-seq-artifact-ingest-sync`

**Actors**: `cpt-studio-actor-member`, `cpt-studio-actor-provider`

```mermaid
sequenceDiagram
    participant P as Portal
    participant R as POST /sync
    participant T as studio-tasks
    participant I as artifact.ingest
    participant C as Connector / checkout
    participant G as IndexedGraphStore
    participant D as studio-documents
    P->>R: provider, secret_ref, repo, scope
    R->>R: resolve the token once (errors are 400/500 here)
    R->>T: enqueue, partition = provider:secret_ref:scope:repo
    T->>I: run
    I->>C: issues, pull requests; files and prose text
    I->>G: upsert nodes and edges in chunks (graph, then index)
    I->>D: classify_ingested(prose files)
    I->>G: retire gone files (complete listing only)
    I->>D: forget_ingested(gone node ids)
```

**Description**: Each attempt resolves its own token and reads its own
checkout; a sync interrupted mid-way is retried by the queue.

### 3.7 Database schemas & tables

- [x] `p3` - **ID**: `cpt-studio-db-artifact-index`

Database `studio_artifact_index`. PostgreSQL only: the listing promises byte
order, spelled `COLLATE "C"` here.

#### Table: studio_artifact_index

**ID**: `cpt-studio-dbtable-artifact-index`

**Schema**:

| Column | Type | Description |
|--------|------|-------------|
| `tenant_id` | UUID | the graph's tenant |
| `instance_id` | TEXT (`COLLATE "C"`) | the node key |
| `type_id` | TEXT | `gts.cf.studio.artifact.*` |
| `workspace_id`, `project_id`, `repo`, `path` | TEXT | payload fields, `''` when absent |
| `is_dir` | BOOLEAN | |
| `updated_at` | TEXT (`COLLATE "C"`) | the artifact's own, ISO-8601 |
| `search_text` | TEXT | what `/nodes?q=` matches |
| `payload` | JSONB | as the graph stores it |

**PK**: `(tenant_id, instance_id)`

**Constraints**: none beyond the key.

**Additional info**: A mirror of the artifact graph for the listings graph-storage cannot narrow (payload filters, [`graph-storage-requests.md`](../upstream/graph-storage-requests.md) §5); rebuilt from the graph whenever it cannot be trusted. `studio_artifact_index_fill` marks the tenants it is complete for. See `kits/project-git/backend/src/artifact_ingest/index.rs`. Indexes `studio_artifact_index_workspace` on `(tenant_id, workspace_id, type_id)` and `studio_artifact_index_project` on `(tenant_id, project_id, type_id)`: a scope is a workspace or a project, and the planner combines the two. `COLLATE "C"` keeps the byte order the in-process listing returns, which a locale collation would break by ignoring the dashes in a uuid. A fill clears the tenant's rows and inserts with `ON CONFLICT DO NOTHING` while a sync inserts with `DO UPDATE`, so the newer payload stays whichever lands first.

**Example**:

| type_id | project_id | repo |
|--------|--------|--------|
| `gts.cf.studio.artifact.issue.v1~` | a project id | `acme/web` |

#### Table: studio_artifact_index_fill

**ID**: `cpt-studio-dbtable-artifact-index-fill`

**Schema**:

| Column | Type | Description |
|--------|------|-------------|
| `tenant_id` | UUID | a tenant the index is complete for |
| `filled_at_ms` | BIGINT | when the fill finished |
| `nodes` | BIGINT | how many nodes it copied |

**PK**: `tenant_id`

**Constraints**: none beyond the key.

**Additional info**: Absent means not yet, or no longer, trustworthy; readers
go to the graph until a fill writes the row.

**Example**:

| tenant_id | nodes |
|--------|--------|
| a tenant id | `24000` |

#### Table: studio_source_clone_status

**ID**: `cpt-studio-dbtable-source-clone-status`

**Schema**:

| Column | Type | Description |
|--------|------|-------------|
| `tenant_id` | UUID | the project |
| `repository` | TEXT | the clone URL reduced to `host/path`, lower case, without scheme, credentials, query, fragment or `.git`; an scp-style SSH source (`git@host:org/repo`) is keyed the same way, without its user |
| `state` | TEXT | `cloned` or `failed` |
| `at_ms` | BIGINT | when |
| `at_order` | BIGINT | the writing operation's order: nanoseconds, strictly increasing per process |
| `channel` | TEXT | `desktop` or `ide_session` |
| `cause` | TEXT | why it failed; NULL when it did not |
| `upstream_status` | INTEGER | the source host's status, when it answered one |
| `detail` | TEXT | what else is known, credentials redacted |

**PK**: `(tenant_id, repository)`

**Constraints**: none beyond the key.

**Additional info**: The last outcome only, overwritten, never a history
(#1071). No token and no URL is stored. A launch that has its token again
deletes the failure an earlier launch recorded, and nothing else. The writers
record from background tasks, so each operation carries the order it happened
in: an outcome replaces the row only when it is newer, a clear deletes a
failure only when the failure is older, and a tie keeps what is stored. The server's
own sync is not recorded here: it is the repository node's `synced_at`.

**Example**:

| repository | state | channel | cause |
|--------|--------|--------|--------|
| `github.com/acme/web` | `failed` | `ide_session` | `connection_not_found` |

#### Table: studio_source_languages

**ID**: `cpt-studio-dbtable-source-languages`

**Schema**:

| Column | Type | Description |
|--------|------|-------------|
| `tenant_id` | UUID | the project |
| `repository` | TEXT | keyed as `studio_source_clone_status.repository` |
| `commit_sha` | TEXT | the full SHA the languages were counted at |
| `computed_at_ms` | BIGINT | when |
| `languages` | JSONB | `[{name, kind, bytes, files, share}]`, biggest first |

**PK**: `(tenant_id, repository)`

**Constraints**: none beyond the key.

**Additional info**: A cache, counted once per synced commit
(`source_languages.rs`): the sync counts right after it marks the commit it
read, and the languages route counts a source whose row is missing or names
another commit than its checkout now holds. The count (`languages.rs`) is
linguist's, by name only: bytes per language from `git ls-tree -r -l` of that
commit, by file name and extension from a data table; vendored directories
(`node_modules`, `vendor`, `dist`, `build`, `target`, `bin`, `obj`, …),
generated files (lockfiles, `*.min.js`, `*.Designer.cs`, …), files over 1 MiB
and binaries (a NUL in the first 8000 bytes, read with one `git cat-file
--batch`) left out; the root `.gitattributes`' `linguist-vendored`,
`linguist-generated`, `linguist-documentation` and `linguist-language`
override it per path. No content is read to guess a language.

### 3.8 Deployment Topology

In-process in the one `studio-backend` binary: gear `studio-artifact-ingest`,
capabilities `[db, rest]`, config section `gears.studio-artifact-ingest`.

## 4. Additional context

[`studio-backend/AGENTS.md`](../../studio-backend/AGENTS.md) lists the rules
for reading and writing the artifact graph through the index.
[`docs/documents-from-a-repository.md`](../documents-from-a-repository.md)
covers what the documents gear does with the files a sync hands it.

## 5. Traceability

- **PRD**: [Constructor Studio](../prd/constructor-studio.md)
- **Design**: [Constructor Studio](constructor-studio.md)
- **ADRs**: [ADR index](../adr/README.md)
- **Code**: [`kits/project-git/backend/src/artifact_ingest/`](../../kits/project-git/backend/src/artifact_ingest/)
