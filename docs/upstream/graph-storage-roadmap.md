# graph-storage: a development list from Studio's load

*From the Studio backend team, 2026-12-25. Against `cf-gears-graph-storage`
0.4.2, which Studio links in process, and checked against gears-rust `main`
(0.4.5). The interim `weftgraph` crates are gone from Studio's build; the
gear's code is `gears/graph-storage` in constructorfabric/gears-rust.*

This list turns a load review of Studio's graph reads and writes into work
for the gear itself. It does not replace
[`graph-storage-requests.md`](graph-storage-requests.md), which keeps the
detail and the history of each ask. Where an item here is one of those, it
links to it as **Req N** and adds only what changed or what load showed.

Each item says:

- **Problem**: what the gear does, with the Studio code that runs into it.
- **Under load**: what that costs, or the risk.
- **Change**: the API and an implementation sketch in the gear.
- **Priority** (P0: fails or blinds us under load now; P1: costs a mirror,
  a cache or an N+1; P2: friction) and **size** (S: days, M: a week or two,
  L: a design change).
- **Studio removes**: the code that goes once it lands.

What 0.4.x already fixed, so it is not on this list: the read path carries a
node's version (Req 2), the in-process client updates types (Req 8),
traversal goes one way and filters on the discriminator (Req 9, 10), a NUL is
refused at admission (Req 7), `count_nodes` counts a listing up to
`projection_count_max`, `list_node_edges` pages a hub's edges with a cursor,
`purge_node` removes a node for good, and adjacency and traversal say when
they were cut (`adjacency_truncated`, `TraversalResponse.truncated` with a
reason). The cuts are flagged, not silent, in the gear. They are silent in
Studio wherever a caller drops the flag, and none of them can be resumed:
that is item 6.

---

## Summary

| # | Item | Priority | Size | Status upstream |
|---|---|---|---|---|
| 1 | A wide hop fails on PostgreSQL's 65 535 bind parameters as `unknown` | P0 | S | open PR gears-rust#6696; fork branch `fix/graph-storage-hop-bind-chunks` |
| 2 | An internal failure's cause never reaches the log | P0 | S | fork branch `fix/graph-storage-hop-bind-chunks` |
| 3 | No metrics: per-operation latency, outcome, rows, truncations | P0 | M | fork branch `feat/graph-storage-operation-metrics`, for gears-rust#5960 |
| 4 | One 10 s deadline for every operation, bulk ingest included | P0 | S | fork branch `feat/graph-storage-write-deadlines` |
| 5 | No batch read of nodes by key | P1 | S | fork branch `feat/graph-storage-batch-get` |
| 6 | Traversal and adjacency cuts cannot be resumed; no "edges among a set" | P1 | L | open (Req 6, 11) |
| 7 | Projections: no offset/total in one call, no `$select`, unindexed payload order | P1 | L | open (Req 5) |
| 8 | Removing a project leaves its objects: no bulk purge | P1 | M | fork branch `feat/graph-storage-purge-scope` (Req 4) |
| 9 | Compare-and-set: nodes can, edges cannot, and no conditional-write error code | P1 | M | fork branch `feat/graph-storage-edge-cas` (Req 2) |
| 10 | Pool: no metrics, no guidance; Studio runs 8 connections | P1 | S | fork branch `feat/graph-storage-pool-metrics` (with a toolkit-db change) |
| 11 | Filter size limits (8 KiB, 2 000 nodes) are the platform's, not the gear's | P2 | S | open |
| 12 | Type registration is all or nothing | P2 | S | open (Req 1) |

---

## 1. A wide hop fails on the bind-parameter limit

**Problem.** One traversal hop (`infra/engine.rs::live_edges`) reads up to
`traversal_max_edges_scanned` + 1 incident edges (100 001 by default), then
resolves their endpoints with one `node.id IN ($1 … $N)`, up to twice as many
ids. The frontier itself is bound the same way, twice under `Either`, and
`traversal_max_frontier` allows 100 000. PostgreSQL takes at most 65 535
parameters per statement, so a hop around a few hubs fails before
`traversal_max_nodes` applies, and the walk answers `unknown: internal error`.
This is Req 13; it is still so on `main`.

Studio: `studio-backend/src/domain_model/store.rs::read_whole` walks 250 seeds
per call and, on `Unknown`/`Internal`/`DeadlineExceeded`, halves the chunk
down to one seed and then lists that seed's edges page by page
(`failed_on_size`). `kits/project-git/backend/src/artifact_ingest/graph_backend.rs`
holds `TRAVERSE_SEED_CHUNK` = 400 and halves a truncated batch in
`list_relations_from`.

**Under load.** The read model's fill failed on every attempt for a tenant of
130 000 objects, so that tenant stayed on the slow graph path. Every `IN`
list length is also its own `pg_stat_statements` entry (2 674 entries and
38 MB of statement text on one stand).

**Change.** Bind every id and key list as one array (`= ANY($1)`): one
parameter whatever the length, and one `pg_stat_statements` entry instead of
one per list length. That is constructorfabric/gears-rust#6696, open since
2026-12-16, which converts the hop and the store's other `IN` lists. A
narrower alternative is on the branch `fix/graph-storage-hop-bind-chunks`
(below): the hop's three lists and `resolve_node_ids` bound in chunks of
10 000, the way ingest already chunks (`PREFETCH_CHUNK`). It needs no
workspace feature and fixes only the hop. Its 70 000-spoke PostgreSQL case is
worth carrying onto #6696 whichever lands.

**Priority / size.** P0 / S.

**Studio removes.** The halving and the per-seed fallback in `read_whole` and
`failed_on_size`, the halving in `list_relations_from`, and the small seed
chunks (one call per a few thousand seeds instead).

## 2. An internal failure's cause never reaches the log

**Problem.** `api/rest/error.rs::unexpected` logs `logged(error)`, the
`Display` of `DomainError::Internal`, which is the fixed text
`internal error`. The `detail` that holds the cause (a driver error, a scope
error) is logged nowhere. Req 13.

**Under load.** Item 1 took days to find: the gear's line said
`detail=internal error` and the database logged nothing.

**Change.** Log `detail` for `Internal`, bounded and escaped by `logged`; the
public answer stays `unknown: internal error`.

**Priority / size.** P0 / S.

**Studio removes.** Nothing in code; the log lines Studio adds around its
graph calls to guess the cause.

## 3. Metrics per operation

**Problem.** The gear emits no metrics (Req 12). Studio sees one level above
(its HTTP routes) and one below (PostgreSQL counters), nothing in between.

**Under load.** A 5–10x read regression took an afternoon of log grepping to
place (Req 12). The caches Studio added on `perf/graph-hot-paths`
(below) were sized by guesswork: nobody can see how long `project_nodes`
takes per type, how many pages a walk reads, or how often a traversal is cut.

**Change.** OpenTelemetry instruments from the host's global meter provider
(the pattern `credstore`, `file-storage` and `mini-chat` use; a no-op until
the host wires an exporter), literal Prometheus names:

- `graph_storage_operation_duration_seconds` (histogram) by `operation` and
  `outcome` (`ok` or the error class: `deadline_exceeded`,
  `invalid_argument`, `limit_exceeded`, `conflict`, `internal`, …);
- `graph_storage_operation_items` (histogram) by `operation`: rows a
  projection returned, nodes and edges a traversal reached, items an ingest
  carried;
- `graph_storage_truncated_total` (counter) by `operation` and `reason`
  (`node_budget`, `edge_scan_cap`, `frontier_cap`, `response_bytes`,
  `adjacency`);
- later: the store's pool (in use, idle, acquire wait), which needs
  toolkit-db to expose them (item 10), and payload bytes per write.

No tenant label and no type label on the first cut: both are unbounded in a
multi-tenant deployment. A type label can come where the type set is bounded
by registration.

**Priority / size.** P0 / M (operations S, pool M).

**Studio removes.** The timing logs around graph calls (`projection walked
nodes=… pages=… elapsed_ms=…`); it does not remove a cache by itself, it
tells us which ones to keep.

## 4. One deadline for every operation

**Problem.** `domain/service.rs::authorize_any` starts one
`deadline_interactive_secs` budget (10 s, at most 300) for every call: a
point read, a type registration that revalidates stored rows, and a
10 000-node embedded ingest alike. Req 13.

Studio: `domain_model/service.rs::upsert_in_halves` writes a batch that ran
out of time again in halves (`put_objects_trusted`,
`remove_objects_trusted`), `EMBEDDED_BATCH` = 32 keeps embedded batches small,
and `domain_model/store.rs::is_write_deadline` maps the deadline to a write
error.

**Under load.** An embedded ingest on a slow disk took 16 s and failed with
`deadline_exceeded`, possibly after it committed. Raising the one deadline
for writes would raise it for every read too, which is the bound that keeps a
bad read from holding a connection.

**Change.** `deadline_write_secs` and `deadline_admin_secs` in the gear's
config, each optional and falling back to `deadline_interactive_secs` (so no
deployment changes until it sets them), applied in `authorize_any` by the
action being authorized: `write`, `delete` and `purge` take the write
deadline, `admin` (type registration, namespace transfer) the admin one.
A caller-supplied shorter deadline is a later step. A server-side statement
bound is gears-rust #4761 and stays separate.

**Priority / size.** P0 / S.

**Studio removes.** `upsert_in_halves` (or keeps it only for
`limit_exceeded`), the small `EMBEDDED_BATCH`, and `is_write_deadline`'s
special case. Studio sets `deadline_write_secs` in its `graph-storage:`
config block.

## 5. A batch read of nodes by key

**Problem.** There is `get_node` (one key) and `project_nodes` (a listing).
Search hits, a page of relations' far ends and a read model refresh all want
"these 200 nodes". On the branch `perf/graph-hot-paths`,
`artifact_ingest/graph_backend.rs::nodes_by_key` builds a
`node_key in (…)` projection 100 keys at a time (`KEYS_PER_READ`, to stay
inside the filter limits of item 11), restores the hit order, and falls back
to per-key `get_node`; before it, a search made up to 200 sequential
`get_node` calls. `catalog_graph/model_sink.rs` reads by `id in` the same way.

**Under load.** N round trips per page, each with its own authorization and
deadline; the filter path is parsed and validated for what is a key lookup.

**Change.** `get_nodes(ctx, keys: &[NodeKey], options) -> Vec<Option<NodeView>>`
on `GraphStorageClientV1` and `POST /nodes:batchGet`, index-aligned with the
input, absent for a key the caller cannot see or that does not exist.
Bounded by a new `node_batch_get_max` (say 1 000) and `response_max_bytes`.
Implementation: one scoped read in `PREFETCH_CHUNK`s, the code
`lookup_endpoints` already has; adjacency off by default.

**Priority / size.** P1 / S.

**Studio removes.** `nodes_by_key`, `project_keys`, `keys_filter`, the
per-key fallback, and the `id in` read in the catalogue sink.

## 6. Resumable traversal and "edges among a set"

**Problem.** Req 6 and 11. A cut is now flagged, but nothing continues it:
`traverse` has no continuation token, and a hop whose frontier passes
`traversal_max_frontier` returns nothing from that hop at all
(`infra/engine.rs::expand`, `FrontierCap`). `list_node_edges` pages one node's
edges; there is no read of the edges between a set of nodes.

Studio, on `perf/graph-hot-paths`: `GraphStore::list_relations_among`
(`artifact_ingest/index.rs`, `model_store.rs`),
`DomainMirror::edges_named_among` in the read model, and a 10 s
single-flight cache on `GET /edges` (`edges_kept`, `flight_cache.rs`).
On `main`: `graph_backend.rs::incident_edges` and `list_relations_from`
check `truncated` and halve; `domain_model/query.rs::expand` reports
`complete: !hood.truncated`.

**Under load.** The relation graph of a hub cannot be read in full by any
sequence of calls except per-node listings; a graph view is drawn around
exactly those hubs.

**Change.** Two reads with the cursor shape `list_node_edges` already has:

- `list_edges(ctx, EdgeListRequest { among: Vec<NodeKey> | endpoint: NodeKey,
  direction, edge_type_patterns, discriminators, limit, cursor })` returning
  `Page<EdgeRef>` (payload optional): "edges with both ends in this set", keyed
  by `(src_node_id, edge id)` for a stable cursor;
- a `continuation` on `TraversalResponse` when `truncated` is set, holding the
  unexpanded frontier and the visited set's revision, so a caller can resume
  instead of re-walking with a bigger budget.

Then a per-seed limit and count (Req 11) on top of the edge listing.

**Priority / size.** P1 / L.

**Studio removes.** `list_relations_among` in both stores,
`edges_named_among`, the `edges_kept` cache, the halving in
`list_relations_from`, and the `complete` caveats in the domain query.

## 7. Projections that serve a list screen

**Problem.** Req 5's status table, unchanged in 0.4.5: a page and its total
are two calls (`project_nodes`, `count_nodes`), there is no offset, every row
carries its whole payload (no `$select`), and an order on a payload path is
not indexed. Studio therefore keeps two mirrors in its own PostgreSQL:
`studio_artifact_index` (`kits/project-git/backend/src/artifact_ingest/index.rs`)
and the domain-model read model (`domain_model/mirror.rs`, ADR-0066), and on
`perf/graph-hot-paths` pages `/objects` from the read model
(`DomainModelService::list_objects_page`) and keeps `/source-activity` for
30 s (`activity_kept`) because a date window cannot be counted.

**Under load.** Before the mirrors, a listing walked the whole type at 200
rows per page (12–20 s). With them, every write goes twice and a mirror can
lag; a tenant not yet filled still walks.

**Change.**

- `$count=true` on `project_nodes`, answering `total` (capped like
  `count_nodes`) beside the page, in the same snapshot;
- `$select` over `node_key`, `name`, the envelope and declared `index`
  paths, so a list reads no payload;
- an expression index per declared `index` path that is ordered on (created
  at type registration, `CONCURRENTLY`), so `$orderby=payload/…` is an index
  scan; `$skip` bounded by a configured maximum for "page N" screens;
- `contains` over several declared paths as one indexed expression (a
  trigram index), for a screen's `q`.

**Priority / size.** P1 / L (the count S, `$select` M, the indexes L).

**Studio removes.** `studio_artifact_index` and its fill, the read-model
paging path in `list_objects_page`, `cut_by_model`/`needle_where`'s in-memory
remainder, `activity_kept`, and the projection caches in `graph_backend.rs`
(`LIST_CACHE_TTL_DEFAULT`, `LIST_CACHE_MAX_NODES_DEFAULT`).

## 8. Removing a project removes its objects

**Problem.** `purge_node` removes one node for good, and `replace_scope`
removes what a batch did not name (Req 4). Deleting a project in Studio still
leaves its objects in the graph: there is no "purge everything in this
scope/namespace" call, and a purge per node is one call per object.
`catalog_graph/sink.rs` still skips keys tombstoned before the catalogue
stopped deleting.

**Under load.** The graph only grows; every walk and count over a tenant
pays for the dead projects in it.

**Change.** `purge_scope(ctx, scope, options) -> PurgeOutcome`, a background
job like tenant offboarding (`domain/offboarding.rs` already removes a tenant
in batches of `offboarding_batch`): fence the scope, delete its nodes and
incident edges in batches, report progress through a status read. Plus a
`purge_nodes(keys)` batch form of `purge_node`.

**Priority / size.** P1 / M (the offboarding worker is the template).

**Studio removes.** The skip of tombstoned keys in `catalog_graph/sink.rs`,
retire markers kept only because deleting was irreversible, and the
project-deletion leftovers.

## 9. Compare-and-set on writes

**Problem.** Req 2: a node read carries `ElementEnvelope.version` and
`NodeSpec.expected_version` refuses a stale write, but edges have no
`expected_version`, and a refusal is a generic conflict the caller has to
recognise by text. Studio has not moved its writes onto it yet. On
`perf/graph-hot-paths`, `kits/project-specs/backend/src/documents/model_table.rs::ModelTable::put`
serializes its read-merge-write behind 64 striped in-process locks
(`MERGE_STRIPES`), which protect nothing across replicas, and
`domain_model/service.rs::model_shown` polls the model head every 3 s.

**Under load.** Concurrent upserts of one object from two replicas are
last-writer-wins.

**Change.** `EdgeSpec.expected_version` and a version on edge reads; a
distinct per-item reason (`VERSION_MISMATCH`, with the stored version) in the
ingest report; optionally `If-Match` on the REST write.

**Priority / size.** P1 / M (edges); nodes need Studio's work only.

**Studio removes.** The striped locks in `ModelTable::put` (replaced by a
retry on `VERSION_MISMATCH`) and, with a cheap version read, the head polling
in `model_shown`.

## 10. The connection pool

**Problem.** Studio runs the gear on `max_conns: 8` with a 10 s acquire
timeout (`studio-backend/config/*.yaml`, `graph-storage:` block). The gear
says nothing about what it needs, and toolkit-db exposes no pool statistics,
so an acquire wait looks like a slow query.

**Under load.** One walk per list screen plus a read-model fill can hold all
eight; the next request waits up to 10 s and fails as unavailable.

**Change.** Pool gauges (in use, idle, max) and an acquire-wait histogram
from toolkit-db, recorded under item 3's meter; a sizing note in the gear's
README (connections per concurrent traversal, per ingest).

**Priority / size.** P1 / S (in toolkit-db).

**Studio removes.** Nothing; it sizes the pool on data. Studio raises
`max_conns` meanwhile within its PostgreSQL connection budget.

## 11. Filter limits

**Problem.** `$filter` is limited to 8 KiB and 2 000 parse nodes by the
platform (`libs/toolkit/src/api/odata.rs`, `MAX_FILTER_LEN`, `MAX_NODES`),
which bounds a `node_key in (…)` to about a hundred keys.

**Change.** Item 5 removes the main reason to send a long filter. Beyond it,
an `in` over a list should count as one node, not one per value.

**Priority / size.** P2 / S (in toolkit).

**Studio removes.** `KEYS_PER_READ`.

## 12. Per-item outcomes on type registration

Req 1, unchanged: one refused type fails the batch. Studio retries type by
type. P2 / S.

---

## What is on gears-rust branches now

Pushed to a fork of gears-rust, each from `main` at 0.4.5, not yet proposed
upstream. Each branch stands alone; they touch neighbouring lines in a few
files (`client.rs`, `routes.rs`, `tests/target_tenant.rs`), so whichever
merges second rebases.

| Branch | Items | What it does | Tests |
|---|---|---|---|
| `fix/graph-storage-hop-bind-chunks` | 1 (alternative to #6696), 2 | The hop's frontier scan, endpoint resolution and degree scan, and `resolve_node_ids`, bind at most 10 000 ids per list; an edge met in two chunks is kept once. An internal failure logs its `detail`. | A PostgreSQL case with a 70 000-spoke hub, which fails on `main` with "too many arguments for query: 70002"; the crate's suite passes, the PostgreSQL lane included |
| `feat/graph-storage-write-deadlines` | 4 | `deadline_write_secs` and `deadline_admin_secs`, optional, falling back to the interactive deadline, chosen by the authorized action | Config bounds and fallback; a service case where reads are out of time and writes and registrations still run |
| `feat/graph-storage-operation-metrics` | 3 | `graph_storage_operation_duration_seconds`, `graph_storage_operation_items` and `graph_storage_truncated_total` from the global meter, for the 16 data operations; the public methods carry the docs | The adapter against an in-memory exporter; a service case that checks outcome, items and cut per operation |
| `feat/graph-storage-batch-get` | 5 | `get_nodes(ctx, &[NodeKey]) -> NodeBatch { nodes, missing, unread }` and `POST /nodes:batchGet`: order kept, duplicates read once, at most `node_batch_max` keys (default 1 000), keys past `response_max_bytes` listed as `unread` | Order and missing keys, the ceiling, the response budget; the REST route end to end |
| `feat/graph-storage-purge-scope` | 8 | `purge_scope(ctx, PurgeScopeRequest { attribute, value }) -> PurgeScopeOutcome { revision, purged_nodes, purged_edges, complete }` and `POST /scopes:purge`: every node of the tenant whose payload carries `attribute = value`, live or tombstoned, with its incident edges, in fenced batches of `offboarding_batch`; `complete = false` means call again | A service case over three members, a tombstoned one and an edge into another scope, in batches of two, repeated until empty; a PostgreSQL case on the batch itself; the PostgreSQL lane passes |
| `feat/graph-storage-edge-cas` | 9 | Migration `m0015_edge_version` adds `edge.version`; edge reads carry it in `envelope.version`; `EdgeSpec.expected_version` (`0`: no live edge; `n`: live at `n`) refuses a stale write as `aborted` with reason `VERSION_MISMATCH`. A node's mismatch stays `CAS_CONFLICT`, which existing clients match on | One conformance case on the in-memory and the PostgreSQL store: claim, stale write, unchanged write, unknown edge, tombstone and revival |
| `feat/toolkit-db-pool-stats` | 10 | `Db::pool_stats() -> Option<PoolStats { size, idle, max }>` in toolkit-db, read from the `sqlx` pool's counters, no query | A SQLite case: the ceiling, and a connection held by a transaction |
| `feat/graph-storage-pool-metrics` | 10 | On top of the toolkit-db branch: `graph_storage_db_pool_connections{state}` and `graph_storage_db_pool_max_connections` gauges, and a pool sizing section in the gear's README | The gauges against an in-memory exporter over a real pool |

## Studio adoption

What Studio changes when each item ships in a release it can pin. The pin
is `=0.4.2` in five manifests, bumped together:
`studio-backend/Cargo.toml` (`graph_storage`, `graph_storage_sdk`, and the
`test-support` dev-dependency), `studio-backend/assembly/Cargo.toml`,
`kits/project-git/backend/Cargo.toml` and `kits/org-reports/backend/Cargo.toml`.
Paths below are on `main` unless they say `perf/graph-hot-paths`, the branch
that carries the hot-path work not yet merged.

**Any release with item 9 breaks the build until this is done.** `EdgeSpec`
gains a public field, and Studio builds every `EdgeSpec` with all fields
named. Add `expected_version: None` (or `..EdgeSpec::default()`) in:
`kits/project-git/backend/src/artifact_ingest/graph_backend.rs` (`to_edge_spec`),
`studio-backend/src/catalog_graph/sink.rs`,
`studio-backend/src/connectors/graph_sync.rs` (four places) and
`studio-backend/src/domain_model/store.rs` (two places). The `FakeGraph`
client in `studio-backend/src/catalog_graph/sink.rs` keeps compiling: the
new client methods have provided defaults.

| # | Studio code to change or remove | What replaces it |
|---|---|---|
| 1 | `studio-backend/src/domain_model/store.rs`: `failed_on_size` and the retry it drives in `read_whole`; `TRAVERSE_SEEDS` (250). `kits/project-git/backend/src/artifact_ingest/graph_backend.rs`: `TRAVERSE_SEED_CHUNK` (400) and the seed chunking in `incident_edges` and `list_relations_from` | One walk per seed set. Keep a chunk only where it bounds the response, sized from `traversal_max_nodes`, not from the bind limit |
| 2 | Nothing to remove | An `unknown` from the gear has its cause in the gear's log, so an incident starts there |
| 3 | Nothing to remove in code | Dashboards and alerts on the three operation metrics: p95 by operation, `outcome="deadline_exceeded"`, `graph_storage_truncated_total` by reason. The platform's OTel pipeline already exports the global meter |
| 4 | `studio-backend/src/domain_model/service.rs`: `upsert_in_halves` and `EMBEDDED_BATCH` (32); `studio-backend/src/domain_model/store.rs`: `is_write_deadline` and the halving it triggers | Set `deadline_write_secs` and `deadline_admin_secs` in the `graph-storage:` block of `studio-backend/config/{dev,docker,k8s}.yaml`; write a model in one batch per ingest ceiling |
| 5 | `perf/graph-hot-paths`: `kits/project-git/backend/src/artifact_ingest/graph_backend.rs` `nodes_by_key`, `project_keys`, `keys_filter`, `KEYS_PER_READ` (100) and the per-key `get_node` fallback. `studio-backend/src/catalog_graph/model_sink.rs`: the `id in (…)` projection | `get_nodes` in pieces of `node_batch_max`, re-asking for `unread` keys; `missing` is what the caller cannot see or what does not exist |
| 8 | `studio-backend/src/organizations/tenant_delete.rs`: a project is its own tenant, and deleting it never asks the gear to remove the tenant's graph. That needs no new release: `offboard_tenant` is in 0.4.2, so call it once the tenant is deleted. `purge_scope` serves what is smaller than a project: `kits/project-git/backend/src/artifact_ingest/graph_backend.rs` overwrites a forgotten node with `RETIRED_MARKER` rather than deleting it, because a tombstoned key could not be written again, and every read skips those nodes, so they pile up; `studio-backend/src/catalog_graph/sink.rs` skips keys tombstoned before the catalogue stopped deleting | Project delete: `offboard_tenant`, polled to done. A source or repository removed from a project: `purge_scope` on the payload field that names it, repeated while `complete` is false. Retired nodes: `purge_node` (0.4.x), after which the read-side skip and the catalogue's tombstone skip go |
| 9 | `perf/graph-hot-paths`: `kits/project-specs/backend/src/documents/model_table.rs` `MERGE_STRIPES` (64) and the striped locks in `ModelTable::put`; `studio-backend/src/domain_model/service.rs` `model_shown` and `MODEL_SHOWN_RECHECK` (3 s) | Read, merge, write with `expected_version`; on `CAS_CONFLICT` (node) or `VERSION_MISMATCH` (edge) re-read and retry. Relation writes in `studio-backend/src/domain_model/store.rs` set `EdgeSpec.expected_version` where two writers can race |
| 10 | The `graph-storage:` pool settings in `studio-backend/config/{dev,docker,k8s,oidc,postgres,stand-product}.yaml` (`max_conns: 8`, `acquire_timeout: 10s`) | Size from the gear's README section and the two pool gauges; keep `acquire_timeout` under the write deadline |

Items 6, 7, 11 and 12 have no branch yet; their "Studio removes" lines above
stand.
