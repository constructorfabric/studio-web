# Graph-storage gear (`cf-gears-graph-storage`) as Studio uses it: technical analysis

Date: 2026-12-29. Subject: `cf-gears-graph-storage` **0.4.2**, the version Studio pins (`=0.4.2` in `studio-backend/Cargo.toml`, `assembly/Cargo.toml`, `kits/project-git/backend/Cargo.toml`, `kits/org-reports/backend/Cargo.toml`).
Compared with upstream main (0.4.5, head `ba7a2032`), the eight fork branches on `AndrejK666/gears-rust`, and open PR gears-rust#6696.
Studio code is cited on `origin/main` (`95effcf6`). Load numbers come from `results/2026-12-29-test-after.md` and `results/2026-12-25-test-baseline.md` on this branch.

**References.**
- Gear paths are relative to the crate's `src/`, for example `infra/engine.rs:190`.
- Studio paths are shortened: `dm/` means `studio-backend/src/domain_model/`.
- "gr#N" means a gears-rust issue or PR. "sw#N" means a studio-web issue.

**Evidence levels.** Each claim is marked as one of:
- **[code]**: read in the source.
- **[measured]**: comes from a load run.
- **[inferred]**: reasoned from code and config, not measured. Treat these as hypotheses to confirm with metrics, which do not exist yet (§6).

---

## 1. Executive summary

**What it is.** Graph Storage is a stateless, multi-tenant, typed knowledge-graph gateway over one PostgreSQL 16+ database with pgvector. It has:
- nodes and edges with JSONB payloads, typed by GTS types registered per tenant;
- an atomic batch ingest with idempotency receipts, scope replacement and a node compare-and-set (`expected_version`);
- soft delete plus purge;
- an OData listing over nodes (`project_nodes`) and a bounded count;
- a paged edge listing, a bounded breadth-first traversal and a neighbourhood read;
- hybrid lexical and vector search.

Every call passes the platform PDP and runs through toolkit-db's secure ORM, which adds the tenant scope to every statement. Studio reaches it in process through `GraphStorageClientV1`, never over REST.

**Health verdict.** The gear is correct and well bounded, but it is not yet operable at scale.
- Correctness is good [code]:
  - every write is one transaction;
  - the revision counter is race-free;
  - SQLSTATEs are classified properly;
  - tenant scoping is enforced in every statement;
  - limits are validated as products, not one at a time.
- Operability is weak:
  - no metrics and no spans;
  - one 10 s deadline, checked only between steps;
  - internal failures reach the caller as an opaque `unknown`.
- Read paths are chatty [code]:
  - 4 to 8 sequential statements per operation, each taking its own pool connection;
  - type lookups repeated on every call, with no type cache;
  - traversal hydration does an N+1 type lookup per piece.
- There are known scaling cliffs:
  - wide hops overflow the 65,535 bind-parameter limit;
  - listings over a type set re-sort on every page;
  - traversals hydrate full payloads even when only edges are wanted.
- Upstream main (0.4.5) has **no functional change** since 0.4.2.
- Every fix Studio needs lives on unmerged fork branches (none has a PR) or in open PR gr#6696.

**On the load run** [measured]:
- 6 of 9 measured routes hold 25 rps at p95 ≤ 120 ms. Those routes barely touch the gear, because they are served by read models and caches.
- Three routes are slow:
  - `dm.query_projects`: p99 12–13 s;
  - `dm.model_graph`: p95 3.8 s;
  - `dm.objects_graph`: p95 3.3 s at 10 rps.
- For all three, the dominant cause is the **Studio** call pattern: graph fallback, full drains, and wide untyped traversals. Gear limitations amplify it: no edges-only read, per-page sort, per-call type resolution, and hydration N+1.

**Top 5 risks**
1. **Wide traversal fails as `unknown`.** One hop binds its frontier and up to 2 × `traversal_max_edges_scanned` (200,002) endpoint ids as `IN` lists. Past 65,535 parameters PostgreSQL refuses the statement, and the caller sees `unknown: internal error` with no cause in the log (`infra/engine.rs:190-345`, `api/rest/error.rs:209-212`) [code]. Studio's 250-seed untyped walks with `traversal_max_nodes: 10000` reach this on hub-heavy graphs. Studio works around it by halving seeds recursively (`dm/store.rs:704-760`).
2. **No observability.** There are no metrics, no tracing spans, and no pool statistics. Operators cannot tell graph time from Studio time, pool waits from SQL time, or truncation from emptiness (§6). Every slow-route diagnosis in this report is inferred from code.
3. **Deadline and cancellation gaps.**
   - The gear's one 10 s `deadline_interactive_secs` is checked only before the PDP call, between hops and between ingest items (`domain/service.rs:192`, `domain/traversal.rs:110`).
   - A statement in flight cannot be aborted, except by the server's `statement_timeout`, which Studio sets to **120 s** on the graph pool. The gateway gives up at 30 s.
   - So abandoned work can occupy one of 8 graph connections for up to 2 minutes [code + config; impact inferred].
4. **Read amplification on Studio's hot reads.**
   - `objects_graph` traverses all neighbours of 500 seeds and hydrates up to 10,000 full payloads to keep only the edges among the seeds.
   - `model_graph` drains the object types of every model ever run, and reads a ~158 KB model node every 3 s to check one version number.
   - The graph fallback of `/query` scans per project, sequentially.
   - All of these grow with data, not with request rate [code; p95 measured].
5. **Unbounded growth and slow erasure.**
   - Studio deletes by payload mark (`_deleted`) or by retired markers, never by gear delete or purge.
   - The gear keeps tombstoned rows with payload and vector, and idempotency receipts never expire (README "Known limitations", `idempotency_retention_days` is read by nothing).
   - Project deletion does not remove graph objects.
   - `node` carries 8 indexes and `edge` carries 10, so write amplification and the vacuum load grow together [code].

**Top 5 actions**
1. **Gear, P0.** Land gr#6696 (`= ANY($1)` arrays). It removes the bind overflow for the id lists and collapses statement shapes from 89 to 13. Then send the "log the internal cause" commit from `fix/graph-storage-hop-bind-chunks` as its own small PR. Keep the chunking only if review wants a per-statement size bound.
2. **Gear, P0.** Propose `feat/graph-storage-operation-metrics` together with `feat/toolkit-db-pool-stats` and `feat/graph-storage-pool-metrics` (gr#5960), then `feat/graph-storage-write-deadlines`. All need a rebase first: they are 22 commits behind main, with only `Cargo.lock` conflicts expected.
3. **Studio, P0.**
   - Stop the `/query` graph fallback on a pool-acquire error: keep the tenant on the read model and single-flight the filled check (sw#1350).
   - Run the per-project access checks once per distinct owner, with bounded concurrency and a single-flight chain cache (sw#1351).
   - Expected effect: the `dm.query_projects` p99 drops from 12–13 s to about p95 level. About 10 s of the tail is the domain-model pool's `acquire_timeout` itself [inferred].
4. **Studio, P1.**
   - Serve `objects_graph` from the read model (mirror page plus `edges_named_among`), or at least pass `edge_type_patterns` and a small `max_nodes` (sw#1352).
   - Cache `model_graph` per model version, and read only the current model's object types (sw#1353).
   - Expected effect: both p95s fall from 3–4 s to under 300 ms [inferred].
5. **Studio, P1 config.**
   - Set `test_before_acquire: false` on the graph-storage pool. The gear's README recommends it, and the default pings before every acquire, which doubles the round trips of every read.
   - Lower the graph pool's `statement_timeout` from 120 s to about 20–30 s, in line with the gateway.
   - Bump the pin to 0.4.5 only together with the first release that carries a fork fix. 0.4.5 on its own changes nothing on the slow routes [measured: "Pinning 0.4.5 … does not touch any slow route"].

---

## 2. Architecture

### 2.1 Public API surface

**In process: `GraphStorageClientV1`** (`domain/local_client.rs:64-256`), in the SDK `cf-gears-graph-storage-sdk` 0.4.2:

| Operation | Purpose | Authz action |
|---|---|---|
| `register_types_with(batch, options)` | Register or update GTS types, all-or-nothing. `on_existing: update`, `revalidate`, `dry_run`, migrations. | `admin` (`write` when it revalidates rows) |
| `get_type`, `list_types` | Type catalogue reads | `read` |
| `ingest(IngestRequest)` | Atomic batch of nodes and edges, `idempotency_key`, `replace_scope`, `options.embed`, `create_phantoms`, `report_per_item` | `write` |
| `delete_node`, `delete_edge` | Soft delete (tombstone) | `delete` |
| `purge_node(key, expected_created_at?, only_tombstoned?)` | Hard delete of a node and all incident edges | `purge` |
| `get_node(key, adjacency_limit)` | One node plus bounded adjacency per direction (100 by default, max 1,000) | `read` |
| `get_edge(key)` | One edge | `read` (as a node read) |
| `list_node_edges(NodeEdgesRequest)` | Cursor-paged edges of one node (`edge_list_max_page` 200 by default) | `read` |
| `project_nodes(type_patterns, ODataQuery)` | Cursor-paged node listing: `$filter`, `$orderby`, `$top`, `$select` | `read` |
| `count_nodes(type_patterns, ODataQuery)` | Count, exact up to `projection_count_max` (10,000), otherwise `capped` | `read` |
| `search(SearchRequest)` | Lexical (`websearch_to_tsquery`), vector (HNSW cosine) or hybrid (RRF k=60) | `read` |
| `traverse(TraverseRequest)` | BFS from explicit seeds: depth ≤ 5, `max_nodes`, direction, edge and node type patterns, discriminators, edge payloads | `read` |
| `neighborhood(NeighborhoodRequest)` | BFS from one root with degree-ordered retention | `read` |
| `revision` | Per-tenant graph revision and source epoch | `read` |
| `offboard_tenant`, `tenant_offboarding` | Fence a deleted tenant and remove its rows in the background | `offboard` |

- Every call can target another tenant via `graph.in_tenant(t)` (gr#5623).
- The in-process client is narrower than REST: no source-namespace operations (README "Known limitations", gr#5021).
- There is **no batch get by key** in 0.4.2. It is on fork branch `feat/graph-storage-batch-get`.

**REST** under `/graph-storage/v1` (`api/rest/routes.rs:18-693`):
- `POST /types`, `POST /types/compatibility`, `GET /types`, `GET /types/{id}`;
- `GET /source-namespaces`, `POST /source-namespaces/{ns}/owner`;
- `POST /ingest`;
- `GET /nodes`, `GET /nodes:count`, `GET /nodes/{key}`, `GET /nodes/{key}/edges`, `DELETE /nodes/{key}[?mode=purge]`;
- `GET /edges/{key}`, `DELETE /edges/{key}`;
- `POST /search`, `POST /graph/traverse`, `POST /graph/neighborhood`;
- `GET /revision`, `GET /health/ready`;
- `POST|GET /tenants/{id}/offboarding`.

Studio does not use REST.

**Plugin ports** (SDK `plugin_api`):
- `GraphStoreV1`, the store;
- `GraphEngineV1`, the hop engine;
- `EmbeddingProviderV1`.

The built-ins are constructed directly; runtime plugin selection is not built (gr#4873). Engine capabilities: `shortest_path: false`, `match_pattern: false` (`infra/engine.rs:82-87`).

### 2.2 Layers

```
REST handlers (api/rest/*)      LocalClient (domain/local_client.rs)
              \                   /
        GraphServices (domain/service.rs)
          authorize -> admission -> resolve_patterns -> store/engine -> budget/hydration
              |                         |
   PgGraphStore (infra/store.rs,     PgGraphEngine (infra/engine.rs)
   infra/store/{reads,ingest,types,     two-query hop
   projection,search,purge,scope,...})
              |
   toolkit-db secure ORM (SecureSelect.scope_with(AccessScope)) -> sqlx pool -> PostgreSQL
```

- **Domain service.** For each call it:
  1. starts the request clock and authorizes (PDP, then the offboarding fence);
  2. checks the static bounds (`domain/admission.rs`);
  3. resolves GTS type patterns to a registered type set;
  4. calls the store or engine;
  5. enforces `response_max_bytes` on what comes back.
- **Store.** Built on sea-orm through toolkit-db's `SecureSelect`.
  - Each read statement runs on `store.db().conn()`, which is a reference to the pool, not a held connection (toolkit-db `secure/db.rs:411-419`). So **every statement takes its own connection from the pool**.
  - Writes run inside `Db::transaction_ref_mapped`, which holds one connection for the whole closure (`infra/store/ingest.rs:306-360`).

### 2.3 Type registry

- **Storage.** Types are rows in `gts_type`, per tenant: `id`, `gts_type_uuid`, `gts_type_id`, `kind ∈ {node, edge, attribute}`, `type_schema`, `effective_traits`, `revision`.
- **Base ontology.** The gear seeds `cf.core.graph.node.v1~`, `…owned_node.v1~`, `static_edge`, phantom and others from the SDK's `schemas/`, published once per tenant with no update path.
- **Pattern resolution** (`resolve_type_set`, `infra/store/types.rs:1190-1218`):
  - it reads **every type row of the scope** (name columns only);
  - it matches patterns in Rust (`ontology::matches_any_pattern`);
  - it is not cached, so it runs on every `project_nodes`, `count_nodes`, `list_node_edges` and `traverse` call that carries patterns.
- **Further `gts_type` lookups** happen inside the store, also per call:
  - `listing_select` reads the selected types' `effective_traits` (`infra/store/reads.rs:867-907`);
  - `type_names` maps ids to names for every result (`reads.rs:268`);
  - the hop resolves edge type ids (`infra/engine.rs:150-169`);
  - hydration looks up phantom-ness one type at a time (`domain/service.rs:1736-1767`, see §4.9).
- **Registration** is one transaction for the whole batch. One conflicting type refuses the batch (gr#5961). Studio registers about 145 types per tenant and falls back to one call per type (`dm/store.rs:1340-1358`).
- **Compatibility** is GTS's verdict. Under an open payload, adding a property is backward-incompatible (README "Using it from a producer").

### 2.4 Tenancy and scope model

- **Scope on every statement.** Each statement is built as `Entity::find().secure().scope_with(ctx.scope)`, so the `AccessScope` from the PDP becomes `tenant_id IN (…)` (or `= …`) in the WHERE clause. Scope values are bound as parameters by sea-query.
- **Writes** are pinned to one tenant: the named target, or the caller's own (`domain/authz.rs:197-201`).
- **Reads without a target** keep the PDP's scope, **a subtree included** (`authz.rs:189-201`). Studio's domain store calls without `in_tenant`, so its listings can return rows of child tenants.
  - That is why Studio filters with `own_row` (`dm/store.rs:1058`) and re-reads a key whose run straddles a page boundary (`straddled_key`, `dm/store.rs:1092`, `rows_keyed` `:1151`).
  - The README states that naming one's own tenant drops the subtree. This is a cheap win (§11).
- **Offboarding fence.** A fenced tenant is refused on every operation (`domain/service.rs:128-166`). The fenced set lives in memory and is refreshed from the store. A subtree read that reaches a fenced child is narrowed in memory, or else refused.
- **Cursors** are not bound to the tenant: a cursor is a position in key order (README).

### 2.5 PDP integration per call

- **One PDP call per gear operation:** `authz::scope_for` → `PolicyEnforcer::access_scope_with` (`domain/authz.rs:135-202`).
  - Named-tenant calls use `TenantMode::RootOnly` with `require_constraints(true)`, and refuse with 404 when the scope does not name the target.
  - Whether `PolicyEnforcer` caches is a platform matter; the gear itself caches nothing.
- **Per-page cost.** A Studio drain of N pages pays N PDP evaluations, N type resolutions and N revision reads (gr#7032 names this) [code].

### 2.6 Transactions

- **Ingest:** everything in one transaction (`infra/store/ingest.rs:306-360`, `ingest_in_tx` `:383-525`). That covers nodes, edges, scope fence, scope removal, revision bump, idempotency receipt and offboarding fence (`offboarding::fenced_write`).
- **Bulk inserts** run in chunks of 1,000 rows (`PREFETCH_CHUNK`, `:737`, gr#5040). **Updates are one statement per changed row** (`:374-380`, comment).
- **Lock order.** Nodes, endpoints and edges are written in key order to avoid deadlocks. `40001`, `40P01` and `55P03` map to `Serialization`, which tells the caller to retry unchanged (`infra/store.rs:144`).
- **Reads** are not transactional. The store declares `snapshots: false` (`infra/store.rs:243`).
  - A traversal is bracketed by two revision reads, and `consistent_snapshot = before == after` (`domain/service.rs:1406-1416`).
  - Compound reads are not one snapshot (README "Known limitations").

### 2.7 Versioning and CAS

- **Nodes.** `node.version` starts at 1 and advances on every update. `expected_version: Some(n)` is a CAS, and `Some(0)` means "must not exist". Every node read returns `envelope.version`.
- **Edges** have **no version** in 0.4.2. Their identity is derived from type, endpoints and an optional `discriminator`. Edge CAS (migration `m0015_edge_version`, `VERSION_MISMATCH`) exists only on the fork branch `feat/graph-storage-edge-cas`.
- **Graph revision.** `graph_meta(tenant, 'graph_revision')` advances once per changing transaction, via `INSERT … ON CONFLICT DO UPDATE SET value = value + 1` and a read-back (`ingest.rs:263-304`). It is race-free, and it is a **per-tenant hot row** (§5.4).

### 2.8 Tombstones and purge

- **Soft delete** sets `deleted_at` and `deleted_by_*` and keeps the payload, search text and vector (`ingest.rs:2214-2360`).
  - Deleting a node tombstones its incident edges in the same transaction.
  - A tombstoned node key cannot be reused until purge (gr#5962). Re-ingesting one is a generic conflict with no distinct reason.
  - A tombstoned edge is revived by the next upsert that names it.
- **Purge** (`infra/store/purge.rs:28-172`, gr#5194) hard-deletes every incident edge and then the node, in one transaction. `?expected_created_at` guards against key reuse.
  - There is no bulk purge in 0.4.2. `purge_scope` is on fork branch `feat/graph-storage-purge-scope`.
- **Scope replacement** (`replace_scope`) removes the nodes of a scope that the batch did not re-supply, and the static edges the scope declared. An empty batch erases the scope.
- **Offboarding** removes a fenced tenant's rows in background batches (`offboarding_batch` 1,000, every 10 s).

---

## 3. Data model

### 3.1 Tables (migrations m0001–m0014; none added on main up to 0.4.5)

| Table | Key columns | Notes |
|---|---|---|
| `gts_type` | PK `(tenant_id, id INT identity)`; UNIQUE `(tenant_id, gts_type_uuid)`, `(tenant_id, gts_type_id)`; `kind` CHECK; `type_schema JSONB`, `effective_traits JSONB`; `revision`, `updated_at` (m0006) | Per-tenant type catalogue |
| `node` | PK `(tenant_id, id BIGINT identity)`; UNIQUE `(tenant_id, node_key)`; FK `(tenant_id, gts_node_type_id)` → `gts_type`. Columns: `name`, `payload JSONB`, `search_text`, `search TSVECTOR GENERATED STORED`, `embedding VECTOR(384)`, `embedding_epoch`, `embedding_input_hash`, `source_namespace`, `owner_principal`, `version`, `created_at`, `updated_at`, `deleted_at`, and `{created,updated,deleted}_by_subject_{id,type}` (m0004) | One row per node, tombstones kept |
| `edge` | PK `(tenant_id, id)`; UNIQUE `(tenant_id, edge_key)`; FKs to `gts_type` and to `node` for both endpoints, `ON DELETE RESTRICT`. Columns: `discriminator` (NULL ≠ '' since m0011), `payload JSONB`, `created_at`, `updated_at`, `deleted_at`, `*_by_subject_*` (m0004), `scope_attribute`, `scope_value` (m0008) | Edge key derived from type uuid, endpoints and discriminator |
| `graph_meta` | PK `(tenant_id, key)`, `value JSONB` | `graph_revision` per tenant; `source_epoch` under the nil tenant |
| `ingest_idempotency` | PK `(tenant_id, producer, idempotency_key)`; `request_hash`, `source_epoch`, `graph_revision`, `response JSONB` | **Never expires** |
| `scope_registry` | PK `(tenant_id, scope_attribute, scope_value)`; `owner_producer`, `generation`, `request_hash` | Generation fence, row-locked by a replacement |
| `embedding_space` (m0003) | PK `(tenant_id, epoch)`; identity hash, model, tokenizer, `dimension`, `state` | At most one active row (partial unique index) |
| `source_namespace_owner` (m0007) | PK `(tenant_id, namespace)` | Namespace ownership |
| `tenant_offboarding` (m0014) | PK `tenant_id`; `deletion_generation`, `fenced_at`, `completed_at`, `removed JSONB`, failure fields | Offboarding ledger without monotonicity checks |

Two notes on the schema history:
- `m0002` (SQL/PGQ property graph) is a no-op. `m0010` drops a leftover property graph `kb`.
- The specified tables `chunk`, `label`, `label_assignment` and `ingest_audit` are not created.

### 3.2 Indexes and the queries they serve

**node: 8 secondary structures**

| Index | Definition | Serves | Note |
|---|---|---|---|
| `node_pkey` | `(tenant_id, id)` | Hydration by id (`hydrate_nodes`, `node_types`), endpoint resolution in hops and edge listings | |
| UNIQUE | `(tenant_id, node_key)` | `get_node`, `resolve_node_ids` (seeds), ingest prefetch, and the default `ORDER BY node_key` of an **untyped** listing | Includes tombstones; the live filter is applied after |
| `idx_node_type` | `(tenant_id, gts_node_type_id) WHERE deleted_at IS NULL` | Type-filtered scans and counts | **Redundant**: a strict prefix of `idx_node_type_key` |
| `idx_node_type_key` (m0009) | `(tenant_id, gts_node_type_id, node_key) WHERE deleted_at IS NULL` | Keyset pages of **one** type in key order | A type **set** (`IN (t1…tn)`) has no global key order, so PostgreSQL sorts every page (gr#7032) |
| `idx_node_search` | GIN `(search) WHERE live` | Lexical search arm | |
| `idx_node_embedding` | HNSW cosine `WHERE live AND embedding IS NOT NULL AND embedding_epoch IS NOT NULL` | Vector arm | Filters are applied after the approximate scan. Studio sets `hnsw.iterative_scan: relaxed_order`, `ef_search: 200` |
| `idx_node_payload` (m0005) | GIN `(payload jsonb_path_ops) WHERE live` | `$filter` string, bool or date equality on declared paths (`@>` containment), e.g. Studio's `payload/_scope eq '…'` | Not used for number equality, ranges, `contains` (LIKE) or `$orderby` on payload paths, which scan the type's rows |
| `idx_node_payload_tombstoned` (m0012) | GIN `(payload jsonb_path_ops) WHERE deleted_at IS NOT NULL` | Scope replacement removing tombstoned members | Grows with tombstones |

**edge: 10 secondary structures**

| Index | Definition | Serves | Note |
|---|---|---|---|
| `edge_pkey` | `(tenant_id, id)` | Edge rows by id (`list_node_edges` second read) | |
| UNIQUE | `(tenant_id, edge_key)` | Ingest upsert, `get_edge`, `edge_payloads` | |
| `idx_edge_src`, `idx_edge_dst` | `(tenant_id, src\|dst) WHERE live` | Hop incidence (`src IN (…) OR dst IN (…)`), `get_node` adjacency | **Redundant** with `idx_edge_src_page` / `idx_edge_dst_page`, which start with the same columns |
| `idx_edge_type` | `(tenant_id, gts_edge_type_id) WHERE live` | Rarely useful: type is always combined with an endpoint | Candidate to drop after checking `pg_stat_user_indexes` |
| `edge_scope_idx` (m0008) | `(tenant_id, scope_attribute, scope_value) WHERE scope_attribute IS NOT NULL` | Scope replacement | |
| `idx_edge_src_any`, `idx_edge_dst_any` (m0009) | `(tenant_id, src\|dst)`, all rows | Purge and tombstone of incident edges, live or not | |
| `idx_edge_src_page`, `idx_edge_dst_page` (m0013) | `(tenant_id, src\|dst, id) WHERE live` | Ordered pages of `list_node_edges`; `get_node` adjacency `ORDER BY id LIMIT n+1` | |

**Queries with no supporting index** [code]:
- **Listing across a type set in key order.** It sorts all matching live rows of those types on every page.
  - Studio's `list_objects` with all node types (fill, `objects_graph`, `relations_named` fallback) and multi-type drains hit this.
  - The `(tenant_id, node_key)` unique index could serve the order with a filter, but it includes tombstones, and the planner chooses between it and a sort by selectivity.
- **`$orderby` on any payload path, `contains`, number equality and ranges.** These scan the type. This is why Studio keeps two mirrors (Req 5, gr#5108).
- **Hop incidence with an edge-type filter.** It uses `idx_edge_src`/`dst` and filters type and discriminator per row. That is fine for normal degree and costly on hubs with many edge types.
- **Degree counting for `neighborhood`.** Rows are read and counted in Rust with `LIMIT` and no `ORDER BY`, so the result is nondeterministic once the budget is cut (gr#5333).

### 3.3 Growth characteristics [code; magnitudes inferred]

- **Nothing shrinks** unless something calls purge, scope replacement or offboarding. Studio uses none of them for domain objects:
  - deletes are `_deleted` payload marks via upsert;
  - kits use `RETIRED_MARKER`;
  - tenant deletion does not reliably call `offboard_tenant` (`organizations/tenant_graph.rs` exists; roadmap item 8).
- **Per-row write amplification.**
  - A node insert maintains 8 indexes, including HNSW when embedded and two GINs.
  - An edge insert maintains 10 B-trees.
  - An update of the JSONB payload is not HOT when an indexed column changes. The GIN payload index always counts, so every payload update writes a new tuple plus all index entries.
- **`ingest_idempotency`** grows by one row per keyed batch, forever.
- **`graph_meta`** gets one dead tuple per changing transaction per tenant. These are HOT updates of a tiny row, cheap, but they need autovacuum attention under high write rates.
- **Payload size.** Studio raised `payload_max_bytes` to 256 KiB because the model node is about 158 KB. Rows above about 2 KB are TOASTed, so a full-row read of such nodes, which every listing does (`SELECT *` shape, §4), detoasts the payload.

---

## 4. Query paths

Notation:
- **S** = SQL statements, each with its own pool acquire, plus a ping when `test_before_acquire` is true (the sqlx default; Studio does not override it).
- **PDP** = one policy evaluation.
- Every operation first does `authorize` (PDP plus an in-memory fence check) and `admission` (pure CPU).

### 4.1 `register_types_with`
- PDP, then one transaction:
  - read the existing types;
  - GTS compatibility analysis in CPU;
  - insert or update `gts_type`;
  - optional revalidation scan of up to `type_update_max_rows` (100k) in `type_update_batch` (2,000) steps;
  - revision bump.
- All-or-nothing.
- Cost is dominated by revalidation when `revalidate: true`. Studio's `register_meta_types` passes `revalidate: true` **unconditionally on every `revisions()` and `load_from_graph()`** (`dm/store.rs:1277`).
- A no-change registration converges and does not bump the revision.

### 4.2 `ingest` (create or update nodes and edges)
- Before the transaction:
  - validation reads the type records;
  - with embedding: `embedding_state` (1 S per batch);
  - provider calls for changed texts. ONNX is a single session behind a mutex, about 50 nodes/s (gr#5041). Studio's k8s default provider is `fake` unless overridden.
- In the transaction (one held connection):
  1. `source_epoch` (1);
  2. receipt lookup if keyed (1);
  3. scope fence if replacing (1, row lock held to commit);
  4. `resolve_types` (1);
  5. node prefetch per 1,000 keys;
  6. bulk insert per 1,000 new rows;
  7. **one UPDATE per changed existing node**;
  8. endpoint resolution per 1,000;
  9. edge prefetch and insert per 1,000, with edge updates and revivals one by one;
  10. stale removal if replacing;
  11. `bump_revision` (2: upsert plus read-back);
  12. receipt insert (1);
  13. fence check.
- **Complexity.** O(new/1000 + changed) statements. A batch of 32 embedded nodes (Studio's `EMBEDDED_BATCH`) is about 10–15 S. A 500-node update batch is about 510 S in one transaction.
- **Limits:**

  | Limit | Default |
  |---|---|
  | `ingest_max_nodes` | 10,000 |
  | `ingest_max_edges` | 20,000 |
  | `ingest_max_bytes` | 64 MiB |
  | `item_max_bytes` | 256 KiB |
  | `payload_max_bytes` | 64 KiB (Studio: 256 KiB) |

- The deadline is checked between items. A long update batch that crosses 10 s fails `deadline_exceeded` and rolls back. Studio halves the batch on `WRITE_DEADLINE` (`upsert_in_halves`, `dm/service.rs:98`).

### 4.3 `delete_node`, `delete_edge`, `purge_node`
- Soft delete: PDP plus a transaction:
  1. find the live row;
  2. UPDATE `deleted_at`;
  3. for a node, tombstone its incident edges (`idx_edge_*_any`);
  4. revision bump.
- About 4–6 S.
- Purge: PDP plus a transaction with DELETE of the edges, then the node. About 3–5 S.
- Studio calls `delete_edge` **one edge at a time, sequentially** (`dm/store.rs:904-916`, artifact backend `:826`).

### 4.4 `get_node` (`infra/store/reads.rs:353-488`)
- PDP plus **6 S, sequential**:
  1. node by key;
  2. outgoing edges `ORDER BY id LIMIT n+1`;
  3. incoming edges, same shape;
  4. neighbour nodes `id IN (…)`;
  5. type names;
  6. revision.
- Studio passes `adjacency_limit = 1` (`dm/store.rs:1453`), so the adjacency queries are cheap, but all 6 statements still run.
- **No batch form.** Every Studio N+1 site multiplies these 6 S plus the PDP:
  - search hits: `dm/store.rs:1689-1694`;
  - subtypes on `create_object`: `dm/service.rs:1717-1731`;
  - mirror read-back: `dm/mirror.rs:1195-1220`.

### 4.5 `project_nodes` (`reads.rs:909-973`, `1032-1170`)
- PDP plus:
  1. `resolve_type_set`: all type names of the scope (1 S);
  2. `listing_select`: traits of the selected types (1 S);
  3. the page (1 S, `LIMIT top+1` via the platform pager);
  4. `rows_to_page`: revision (1 S) and type names (1 S).
- **5 S per page.**
- **SQL shape:**

  ```sql
  SELECT <all node columns incl. payload>
  FROM node
  WHERE tenant_id IN ($scope…)
    AND deleted_at IS NULL
    AND gts_node_type_id IN ($t1…$tn)
    [AND <filter>]
    [AND (node_key) > $cursor]
  ORDER BY node_key
  LIMIT $top+1
  ```

  Over a payload path the `ORDER BY` uses JSONB expressions and the cursor is a keyset tuple.
- **Pagination:**
  - cursor only, no offset, no total (`count_nodes` is separate);
  - page size at most `projection_max_page` (200);
  - the cursor is bound to the filter and type-set fingerprint, so registering a matching type invalidates the cursors in flight.
- **Hydration.** Always the full row and payload. `$select` is accepted, but the select builder still reads the payload (gr#7032 asks for a payload-free select).
- **Byte budget.** A page over `response_max_bytes` (64 MiB) is refused, not trimmed.
- **Cost of a full drain of N rows:** ⌈N/200⌉ × (PDP + 5 S), sequential by construction.
  - The fill of a 130k-object tenant is about 650 pages, roughly 3,250 S and 650 PDP calls.
  - For a type set, every page is a sort of the type set's live rows.

### 4.6 `count_nodes` (`reads.rs:975-1021`)
- PDP plus `resolve_type_set`, `listing_select`, then `SELECT COUNT(*) FROM (… LIMIT max+1)` and the revision: **4 S**.
- Cost is bounded by `projection_count_max` (10,000).

### 4.7 `list_node_edges` (`reads.rs:613-775`)
- PDP plus:
  1. `resolve_type_set` when patterns are given;
  2. the node by key;
  3. edge type ids when patterns are given;
  4. ids per side (1–2), using `idx_edge_*_page`;
  5. the edge rows by id;
  6. endpoint keys;
  7. type names;
  8. the revision.
- **6–9 S per page.**
- Page size at most 200 by default (`edge_list_max_page`, at most 1,000).
- A page can come back short or empty when endpoints are hidden.
- Studio uses it only for single hub seeds in `read_whole`, up to 1,000 pages (`dm/store.rs:1110-1150`).

### 4.8 Traversal hop (`infra/engine.rs:150-436`)

**Per hop, S on one pool reference** (each statement still acquires separately):
1. edge type ids, if patterns are given;
2. incident live edges, `LIMIT max_edges_scanned + 1`;
3. visible endpoints, `id IN (all endpoints)`;
4. type names;
5. degrees, `neighborhood` only.

**SQL shape of statement 2:**

```sql
SELECT edge_key, gts_edge_type_id, src_node_id, dst_node_id, discriminator
FROM edge
WHERE tenant_id IN ($scope…)
  AND (src_node_id IN ($f1…$fk) OR dst_node_id IN ($f1…$fk))   -- Either: frontier bound twice
  AND deleted_at IS NULL
  [AND gts_edge_type_id IN (…)]
  [AND discriminator IN (…)]
LIMIT 100001
```

**Bind overflow:**
- Statement 2 binds 2k parameters under `Either`.
- Statement 3 binds up to 2 × 100,000 distinct endpoints.
- PostgreSQL's protocol allows 65,535 parameters. Past that, sqlx refuses the statement. That is not a database SQLSTATE, so it maps to `Internal` → `unknown`, and the cause text is dropped (`api/rest/error.rs:209-212`).
- A frontier whose incident edges number more than about 32,700 distinct far ends breaks the hop.
- Fixes:
  - gr#6696 binds each list as one array (`= ANY($1)`);
  - the fork branch chunks to 10,000 ids per list and includes a 70,000-spoke regression test.

**Edge budget is per hop.** A depth-d walk can scan d × 100,000 edges.

### 4.9 `traverse` and `neighborhood` (`domain/service.rs:1296-1767`, `domain/traversal.rs:67-200`)

**Sequence** with snapshots false (the built-in store):
1. `resolve_patterns` for edge types and node types (0–2 S);
2. revision before (1);
3. revision inside `walk_without_snapshot` (1);
4. `resolve_node_ids(seeds)` (1);
5. the hops: d × (3–5 S);
6. if node types are filtered or phantoms excluded: `node_types` (2 S) plus phantom checks;
7. **hydration** in pieces of `min(remaining_budget / item_max_bytes, 256)` rows, which is 256 at Studio's settings. Per piece:
   - `hydrate_nodes`: rows plus type names, 2 S;
   - `phantom_types`, which issues **one `get_type` per distinct type in the piece, sequentially** (`service.rs:1608`, `1746-1765`). Each `get_type` is a full `gts_type` row including `type_schema`.
   - The phantom lookup runs **even when `include_phantoms` is true**, which `traverse` always sets (`service.rs:1325`).
8. edge charging, plus edge payloads in chunks of 1,000 when asked (`reads.rs:576-604`);
9. revision after (1).

**Cost of a Studio `read_edges` chunk** (250 seeds, depth 1, untyped, `max_nodes` 10,000, payloads of neighbours hydrated) [code; magnitudes inferred]:
- about 6 fixed S;
- 3 S for the hop;
- up to 40 hydration pieces × (2 S + T distinct types per piece), where T is about 5–20 in a mixed graph;
- that is roughly **100–900 S** and up to 64 MiB of payloads read, for a call whose caller keeps only edges among the seeds.

**Byte budget.** `response_max_bytes` (64 MiB) is charged nodes first, then edges. When it is crossed the walk is cut with `truncated: response_bytes`. Seeds are exempt, but a seed set that alone exceeds the budget is refused.

**Truncation reasons:** `NodeBudget`, `FrontierCap` (10,000), `EdgeScanCap` (100,000 per hop), `ResponseBytes`.

### 4.10 `search` (`infra/store/search.rs`)
- Lexical arm: `search @@ websearch_to_tsquery(cfg, $1)` ranked by `ts_rank`, `LIMIT arm_limit` (at most 50, `search_max_arm_limit`).
- Vector arm: `embedding <=> $1::vector`, `LIMIT arm_limit` on HNSW.
- The two arms are fused by RRF (k = 60). Both arms filter by tenant, liveness, epoch and type set.
- Hits carry no snippets.
- Hybrid search fails rather than degrading when the provider is down.
- Studio follows every hit with `get_node`, sequentially (§4.4).

### 4.11 `revision`
- One S (`reads.rs:103-143`). It is also embedded in nearly every read (§4.4–4.9).

### 4.12 Summary of per-operation cost

| Operation | PDP | Statements (sequential) | Bounded by |
|---|---|---|---|
| `get_node` | 1 | 6 | adjacency ≤ 2 × 1,000 |
| `project_nodes` page | 1 | 5 | 200 rows, 64 MiB |
| `count_nodes` | 1 | 4 | 10,000 + 1 rows |
| `list_node_edges` page | 1 | 6–9 | 200 edges |
| `traverse` depth d, n nodes hydrated | 1 | ~6 + 3d + ⌈n/256⌉ × (2 + T) | `max_nodes` ≤ 10,000; 100k edges per hop; 64 MiB |
| `ingest` (k changed rows) | 1 | ~10 + k + new/1000 | 10k nodes / 20k edges / 64 MiB / deadline |
| `search` | 1 | 2 arms + hydration | 2 × 50 hits |
| `register_types_with` | 1 | ~5 + revalidation batches | 100k rows revalidated |

---

## 5. Concurrency and resources

### 5.1 Connection pool
- **Studio settings** (`studio-backend/config/k8s.yaml:995-1067`):

  | Setting | Value |
  |---|---|
  | `max_conns` | 8 |
  | `min_conns` | 0 |
  | `acquire_timeout` | 10 s |
  | `idle_timeout` | 5 m |
  | `max_lifetime` | 30 m |
  | `test_before_acquire` | not set, so the sqlx default `true` |

- The domain-model read model has its own pool of 8, and other gears have 3 each. Postgres `max_connections` is 160, budgeted at 159.
- **Reads hold no connection between statements**, and therefore none across pages [code: `store.db().conn()` is a pool reference]. The upside is that one slow drain does not monopolize a connection. The downside is pool churn: every statement queues for the pool again.
  - Under saturation, a 5-statement page can wait up to 5 × `acquire_timeout` in the worst case.
  - The README's claim that "a slow walk holds a connection for its whole sequence" is not right for the gear itself. It holds one connection **per statement**, and statements are serialized.
- **Writes hold one connection for the whole transaction**, including the one-statement-per-updated-row loop.
- **Ping per acquire.** With `test_before_acquire` true, each acquire adds a `SELECT 1` round trip, so `get_node` is about 12 round trips. The gear README says to turn it off for a remote database.

### 5.2 Deadlines and timeouts

| Layer | Bound | Where |
|---|---|---|
| Gateway | 30 s per request | `k8s.yaml:162` |
| Gear request clock | `deadline_interactive_secs` 10 s, **one value for every operation including ingest and registration** | `config.rs:167`, `domain/service.rs:192` |
| Gear checkpoints | before PDP; between hops (`traversal.rs:110`); between ingest items; between hydration pieces | — |
| Server statement | `statement_timeout: 120s` on the graph pool (`k8s.yaml:1013`); `lock_timeout 5s`; `idle_in_transaction_session_timeout 60s` | toolkit-db forwards `params` as GUCs |

- **Implications** [inferred]:
  - A statement started at 9.9 s can run on to 120 s.
  - A cancelled HTTP request drops the future, but a query already on the wire keeps running server-side until it finishes or times out.
  - Per-operation write and admin deadlines are on fork branch `feat/graph-storage-write-deadlines`: `deadline_write_secs` and `deadline_admin_secs`, each 1..=3600.
- **Studio's workarounds for the 10 s deadline:** halving writes (`upsert_in_halves`), embedded batches of 32, and halving traversal seeds.

### 5.3 Cancellation
- `StoreCtx.cancel` is a fresh `CancellationToken` that nothing triggers (`domain/service.rs:217-226`). It is wired only into embedding calls.
- No statement-level cancellation exists (gr#4761).

### 5.4 Backpressure and admission (gr#4875)
- Admission is purely static and per request: counts, bytes and depth.
- There is no per-tenant or global concurrency limit, no queue, no reserved interactive share and no `resource_exhausted`.
- **Consequences** [code + inferred]:
  - Eight concurrent long ingests, or long statements, take all 8 graph connections, and every other tenant's reads wait up to 10 s, then fail `unavailable`.
  - The per-tenant `graph_meta` revision row serializes the commit tail of concurrent writers in one tenant. The bump is the last write before the receipt, so the lock window is short, but a large batch's UPDATE loop happens before it.
  - A scope replacement takes its `scope_registry` row lock at the **start** and holds it for the whole transaction.
  - `lock_timeout 5s` turns a long wait into `55P03` → `Serialization`.

### 5.5 Memory per request [code; inferred sizes]
- **Traversal:** up to `response_max_bytes` (64 MiB) of hydrated nodes plus edges, held until the response is built. 8 concurrent wide traversals come to about 512 MiB in a backend limited to 4 GiB.
- **Projection page:** at most 200 × 256 KiB, which is 50 MiB in theory. In practice about 200 × payload.
- **Bounded at boot.** `config.rs:446-515` refuses limit combinations whose count × `item_max_bytes` exceeds `response_max_bytes`.
- Studio's **drains accumulate in Studio's memory** (`limit=None`), outside the gear's budget. For example, the fill holds the whole tenant.

---

## 6. Observability

**What exists [code]:**
- About 50 `tracing` log sites:
  - REST handlers;
  - refused cross-tenant calls (`authz.rs:152-162`, info);
  - dependency outage (`error.rs:198`, warn);
  - corruption (error);
  - `unexpected failure` (`error.rs:210`, error, which logs `logged(error)`, but the `Internal` detail is the generic text in several paths);
  - offboarding progress;
  - readiness failures;
  - a snapshot-release warning.
- `GET /health/ready`, a readiness matrix where five rows are `not_implemented`, wired into the platform `/readyz`. Each probe calls `get_pending_migrations`.
- Revision and truncation fields in responses.

**What does not exist [code]:**
- No metrics of any kind: no operation duration, no rows or pages, no payload bytes, no truncation counters, no pool gauges, no acquire-wait histogram.
- No `#[instrument]` spans, so a distributed trace shows Studio's span and then nothing inside the gear.
- No per-statement timing and no slow-query log in the gear.
- No log of which bound truncated a walk, except in the response.
- The `unknown` errors hide the driver error, and the bind overflow in particular. The fork branch fixes the logging (`fix/graph-storage-hop-bind-chunks`, second commit).

**What an operator can see today:**
- CNPG database metrics for `graph_storage`: backends by state, lock waits, `tup_returned` and `tup_fetched`, temp bytes.
- `pg_stat_statements`, if installed. Before gr#6696 it is polluted with thousands of per-arity statement shapes: 2,674 entries and 37.7 MB of text observed.
- Studio's own debug logs (`projection read … pages … elapsed_ms`).
- Gateway route latency.

**What they cannot see:**
- gear time versus Studio time;
- pool wait versus SQL time;
- which operation or tenant is hot;
- truncations;
- whether the read model or the graph answered (sw#1079, gr#5960).

**Fork branches that fill the gap:**
- `feat/graph-storage-operation-metrics`:
  - `graph_storage_operation_duration_seconds{operation,outcome}`;
  - `graph_storage_operation_items{operation}`;
  - `graph_storage_truncated_total{operation,reason}`.
- `feat/graph-storage-pool-metrics`, on top of `feat/toolkit-db-pool-stats`:
  - `graph_storage_db_pool_connections{state}`;
  - `graph_storage_db_pool_max_connections`.

What is still missing after both: acquire-wait time, payload bytes and per-type labels.

---

## 7. Correctness and safety

| Area | Status in 0.4.2 | Evidence |
|---|---|---|
| Atomic batch | Nodes, edges, scope removal, receipt and revision in one transaction | `ingest.rs:306-525` |
| Node CAS | `expected_version` exact match; `Some(0)` claims a key across replicas | README; Studio uses it for `if_absent` and version claims (`VERSION_TAKEN`) |
| Edge CAS | **None**: last writer wins, and a tombstoned edge is revived by any upsert | fork `feat/graph-storage-edge-cas` (m0015) |
| Idempotency | `(tenant, producer, key)` receipts in the same transaction; a replay answers from the receipt | Receipts never expire (gr#4874 closed without expiry) |
| Revision | Atomic increment in SQL, bumped only when state changed | `ingest.rs:263-304` |
| Tombstones | Key not reusable before purge; generic conflict on re-ingest | gr#5962 |
| Purge | Edges then node, in one transaction; `expected_created_at` guard (by timestamp, not instance id, gr#5944) | `purge.rs` |
| Concurrent scope replacement vs ingest | A generation fence; ordinary ingests take no scope lock, so an edge written to a node being removed can be lost | README "Known limitations" |
| Type evolution vs concurrent ingest | Not fenced (gr#4871, gr#5012); evolve with ingest quiesced | README |
| Error mapping | SQLSTATE-first classification (`23505`, `23503`/`23001`, `40001`/`40P01`/`55P03`, `57014`, `22P05`/`22021`, `57P0x`/`53300`); message matching only as a fallback | `infra/store.rs:118-200` |
| `unknown` | Everything unclassified, including **bind overflow** and other sqlx client-side errors, becomes `unknown: internal error` (500); the detail is not always logged | `error.rs:209-212` |
| Reason codes | `not_found`, `deadline_exceeded`, `unavailable`, `unknown` carry no reason slot; every error names the node resource | README |
| Tenant isolation | Every statement scoped by the secure ORM; writes pinned to one tenant; refusals indistinguishable from absence (404); cross-tenant trap tested in `pg_conformance` | `authz.rs`, tests |
| Subtree reads | A read without a target may span child tenants, so callers must filter (Studio does, with `own_row`) | `authz.rs:189-201` |
| Injection | Filters are parsed OData converted to sea-query conditions with bound values; type patterns resolve to registered ids, never SQL text (`service.rs:1368`); payload paths only from the type's declared `index` trait; `FTS_CONFIG` is a constant; NUL refused at admission | `domain/projection.rs`, `infra/store/projection.rs` |
| Vector correctness | HNSW post-filtering can return empty pages for small tenants without `iterative_scan`; Studio sets `relaxed_order`/`ef_search 200` | README, `k8s.yaml:1025-1026` |
| Restore safety | `source_epoch` never rotates (gr#4876); offboarding has no deletion-monotonicity check | README |

---

## 8. How Studio uses the gear

### 8.1 Call inventory by feature

All gear calls are **sequential**. There is no `join_all` or `buffer_unordered` in `dm/store.rs`, `dm/service.rs`, `dm/query.rs` or `dm/mirror.rs`.

**Domain model** (`dm/store.rs`, `GraphStorageBackend`; `LIST_PAGE` 200, `TRAVERSE_SEEDS` 250, `EDGE_LIST_PAGES` 1,000):

| Studio method | Gear calls | Shape |
|---|---|---|
| `register_meta_types` (`:1277`) | `register_types_with(update, revalidate)` | On every `revisions()` and `load_from_graph()`; not cached in the store |
| `register_types` (`:1294`) | one batch of about 145 types; on failure one call per type | Cached by `ensure_types` (single-flight per tenant) |
| `get_object` (`:1453`) | `get_node(adjacency 1)` | 6 S |
| `list_objects` (`:1484`, `read_objects :1185-1260`) | `project_nodes` cursor loop, page 200 | `limit=None` drains everything; scope via `$filter payload/_scope eq`; `own_row` filter; extra read on straddled keys |
| `upsert_nodes[_keeping_vectors]`, `upsert_edges` | `ingest` | Caller-chunked: 500 unembedded, 32 embedded |
| `create_relation` / `delete_relation` | `ingest(1 edge)` / `traverse(depth 1, typed, discriminator)` and then `delete_edge` per edge | Second untyped-discriminator walk when absent |
| `read_edges` (`:1575`) | `traverse(250 seeds, depth 1, untyped)` per chunk | Truncation only logged, so callers get silently incomplete edges |
| `read_edges_whole` (`:1625`) | `traverse` with recursive halving down to 1 seed, then `list_node_edges` ≤ 1,000 pages | Used by fill and failed-write repair |
| `neighbours` (`:1702`) | `traverse(250 seeds, typed edge and node patterns, direction)` | Hydrates payloads, which is wanted here |
| `search` (`:1666`) | `search(hybrid)` and then `get_node` per hit | N+1 |

**Service and route level** (`dm/service.rs`, `dm/rest.rs`):

| Route | Main gear traffic per request |
|---|---|
| `/types`, `/relations`, `/types/{id}` | Head check every ≤ 3 s (`MODEL_SHOWN_RECHECK`): `project_nodes(META_MODEL, top 1)`, reading the ~158 KB model node. Reload on change: `register_meta_types` and a drain of `META_MODEL` + `META_OBJECT_TYPE` |
| `/type-counts` | None (mirror) |
| `/objects` | Filled: mirror SQL. Unfilled: full drain of the type(s) |
| `/query` | Filled: mirror SQL plus PDP per owner. Unfilled: `list_objects(…, 5,001)` **per project**, ≤ 200 projects, then `neighbours` per include per level (≤ 3) |
| `/model/graph` | Head check plus a full drain of `META_OBJECT_TYPE` (every model ever run) |
| `/objects/graph` | `list_objects(all node types, scope, 501)`, which is 3 pages, ×4 re-reads if the PDP hides rows, up to 10,000. Then `read_edges(page)`: 2 untyped traversals of 250 seeds |
| `POST /objects` | `get_node` per subtype of the entity, `ensure_types`, `ingest(1, if_absent)` |
| `/mutate`, `/relations` | 1–2 `get_node`, `ingest` or `traverse` + `delete_edge` |
| `/model/sync`, model edits | `ingest` of the model and object-type nodes; `migrate_key` drains the type and upserts in batches of 100 |
| `/model/versions` | `register_meta_types` plus a drain of `META_MODEL_VERSION` |

**Other gear clients:**

| Client | Calls | Notes |
|---|---|---|
| Artifact graph (`kits/project-git/backend/src/artifact_ingest/graph_backend.rs`) | `traverse` (400 seeds, node budget 10,000, halving), `project_nodes` (incl. `nodes_by_key` 100 keys per read), `ingest` (nodes 32, edges 256), `search`, `get_node`, `delete_edge` per edge, `register_types_with` (TTL 600 s) | Own read model `studio_artifact_index`; projection cache 60 s / 40,000 nodes |
| Catalogue graph (`studio-backend/src/catalog_graph/sink.rs`) | `register_types_with`, `ingest` (32/256), `project_nodes` (200), `get_node`, `list_types` | Retired marker instead of delete |
| Connector graph-sync (`connectors/graph_sync.rs`) | `register_types_with`, `ingest` (batches of 500) | Background or task-driven |
| Org-reports kit (`kits/org-reports/backend/src/store.rs`) | `register_types_with`, `ingest`, `project_nodes` | Soft delete via `_deleted` |
| Organizations (`organizations/tenant_graph.rs`) | `offboard_tenant` | Whether project deletion calls it is to be confirmed |
| Kits via the `OrgObjects` port (`dm/port.rs:432`) | Through the domain-model service above | Mirror in front of queries |

### 8.2 The read model (mirror) relationship

The mirror is `studio_domain_model` (ADR-0066, `dm/mirror.rs`). It has three tables:
- `studio_domain_objects`: live objects with owner, scope and payload;
- `studio_domain_edges`: `domainrel.*` edges only;
- `studio_domain_fill`.

**Writes:** the graph first, then the rows.
- Mirror writes get 3 tries. If all fail, the tenant is withdrawn (unfilled).
- A failed graph write triggers a read-back with `get_node` per node (N+1). It withdraws only if the read-back fails.

**Reads:**
- These use the mirror when the tenant is filled: `query`, `query_bulk`, `list_objects_page`, `type_counts`, `relations_named`, `relations_named_among`.
- The `is_filled` flag is cached for 5 s (`FILLED_TTL`). On a miss there is one SELECT, **not single-flight**.
- **If that SELECT fails, for example on a pool-acquire timeout, the read falls back to the graph.**
- `get_object`, `list_objects`, `read_edges`, `neighbours`, `search` and `objects_graph` always read the graph.

**Fill:**
- Single-flight per process, plus an advisory lock across replicas.
- It does a full drain of all node types, then `read_edges_whole` over all ids, then diff-writes. If any seed is cut, it gives up.
- Backoff runs from 60 s to 1 h.
- For 130k objects that is about 650 `project_nodes` pages plus about 520 traversals. Each traversal hydrates neighbour payloads that the fill does not need, because it needs edges only.

**Why the mirror exists:** the gear lacks an indexed payload `$orderby`, `contains`, offset paging and a total in one call (Req 5, gr#5108, gr#5529, sw#530). Until those land, the mirror is the intended read path. The gear's job is then fast writes, reliable full scans for the fill, and point reads.

### 8.3 Anti-patterns: Studio side versus gear limitation

| Pattern | Studio side | Gear limitation that forces or amplifies it |
|---|---|---|
| Per-hit / per-subtype / per-node `get_node` (N+1) | Yes: search `store.rs:1689`, `create_object` `service.rs:1731`, mirror read-back `mirror.rs:1206` | No batch get in 0.4.2 (fork `batch-get`); each `get_node` is 6 S |
| `delete_edge` per edge; edge-by-edge retry of a failed edge batch | Yes: `store.rs:904-916`, `service.rs:2618-2629` | No bulk delete of edges; ingest errors are not per item for edges unless `report_per_item` |
| Full drains (`limit=None`) on request paths (`model_graph`, `revisions`, `/objects` fallback) | Yes | No count in the page, no offset, no type-set index order; every page pays PDP, type resolution and revision |
| Sequential pages and sequential per-project scans | Yes: `query.rs:2373-2384` | Cursor paging is inherently sequential per listing, but **different** projects could run concurrently |
| Wide untyped traversals to get edges among a set | Yes: `objects_graph`, fill | No edges-only mode and no "edges among keys" read (gr#7031); hydration plus phantom N+1 per piece |
| Graph fallback on a pool error | Yes: `mirror.rs` `read_model` | — |
| Head check that reads a whole 158 KB node | Yes: `stored_version` `service.rs:867` | No `$select` that skips the payload (gr#7032) |
| Unconditional `register_types_with(revalidate)` | Yes: `register_meta_types` | Registration not cheap to no-op (one transaction plus analysis) |
| Subtree-scoped reads then `own_row` filtering and straddle re-reads | Yes: no `in_tenant` on reads | — (the gear offers `in_tenant`) |
| Halving recursion on `unknown`/deadline | Workaround | Bind overflow → `unknown`; one 10 s deadline |
| Silent truncation of `read_edges` | Yes: only a warning | Truncation is reported; Studio drops it |
| Caches: model head 3 s, filled flag 5 s, artifact list 60 s | Partial; no single-flight on the head check or the filled check | Gear has no caching of types or PDP decisions |

---

## 9. Load-test correlation

**Stand:** TEST, one backend replica (2 CPU / 4 GiB).
- After-run on `fb8d8671`: seed of 100 projects × 5 documents, 5 projects with repositories.
- Baseline on `9dbe350c`: 10 projects × 5 documents, no repositories, only up to 5 rps.
- The after-run's highest step was 25 rps.
- There are no server-side gear metrics. The attributions below are **[inferred]** from code, except the latencies, which are **[measured]**.

**Caveat.** The load kit's README cost map was written against the base before the hot-path work (sw PR #1328, merged). Several entries are stale: `/objects` drain and `/types` with no TTL. This section uses `origin/main` behaviour.

### 9.1 Fast routes (25 rps held)

| Route | p50 / p95 / p99 | Gear operations per request | Why fast |
|---|---|---|---|
| `ai.edges` | 43 / 50 / 57 ms | Usually none: `studio_artifact_index` plus a 60 s projection cache; on a miss `project_nodes` and `traverse` (400 seeds, typed) | Read model and cache; seed has 5 small repositories |
| `ai.nodes_q` | 50 / 62 / 70–90 ms | Index SQL; rarely `project_nodes` (`nodes_by_key`, 100 keys) | Bounded by the model, 30 s cache (`d541964a`) |
| `ai.source_activity` | 43 / 52 / 70–79 ms | Index SQL / cache | Same |
| `docs.spec_rows` | 61 / 70 / 77–100 ms | Bindings and documents from Studio tables; artifact file nodes from the index | Small project |
| `org.rollups` | 51 / 120 / 500–600 ms | None directly (single-flight 30 s cache); the p99 is the cache refill | Cache |
| `dm.types`, `dm.objects`, `dm.query` (earlier runs at `9dbe350c`: held 50 rps) | — | Head check ≤ every 3 s; mirror SQL | Model cache and mirror |

**Conclusion.** The fast routes measure Studio's read models and caches, not the gear. The gear's capacity under concurrent reads at 25+ rps is **not measured** by this run.

### 9.2 `dm.query_projects`: p50 53 ms, p95 96 ms, p99 12–13 s (sw#1350, sw#1351)

**Request:** `POST /query {type: repository-file, project_ids: ~105, limit 50}`.

**Steady state (p50/p95):**
1. `admits_owner` per project, sequential. Each walks a tenant chain of up to 8 `get_tenant` calls, with a 45 s chain cache that has no single-flight.
2. Mirror SQL.
3. Zero gear calls.

**Tail (p99)** [inferred]:
- When `FILLED_TTL` (5 s) expires, every concurrent request runs its own `is_filled` SELECT on the domain-model pool (8 connections, `acquire_timeout` 10 s).
- At 25 rps those SELECTs queue behind the mirror reads. One that times out after **10 s** returns `None`, and the query **falls back to the graph**.
- On the graph path:
  - `list_objects(type, scope=project, 5,001)` runs **per project, sequentially**, about 105 times;
  - each is ≥ 1 `project_nodes` page, which is PDP + 5 S;
  - so ≥ 105 PDP + 525 S, plus `neighbours` for includes.
- That is about 2–3 s on this seed, because only 5 projects have files.
- 10 s acquire + 2–3 s graph ≈ the observed 12–13 s. On a large tenant the graph part alone grows to 26 pages × 200 projects.

**Gear contribution:**
- per-page fixed cost (PDP, type resolution and revision on every page);
- statement churn on the graph pool.

**Fix:** mostly Studio-side (§11).

### 9.3 `dm.model_graph`: p50 114 ms, p95 3.8 s, p99 8 s, below 25 rps (sw#1353)

**Per request:**
1. `ensure_types` (cached).
2. `model_shown`: at most every 3 s per tenant, **not single-flight**. `project_nodes(META_MODEL, top 1)` is 5 S, reads the full ~158 KB model row (TOAST detoast), and is decoded in Studio.
3. `list_objects([META_OBJECT_TYPE], None, None)`: a **full drain** of the object-type nodes of every model version the tenant ever ran. Each page is PDP + 5 S and 200 full payloads.
4. In-memory filtering to the current model.
5. No response cache.

**Why the p95 is slow** [inferred]:
- At 20–25 rps each request runs P pages sequentially. Every page acquires 5 times from an 8-connection pool shared with all other graph traffic, each acquire with a ping.
- The work scales with (rps × P × 5) statements plus the JSON decode of P × 200 payloads.
- When the head check expires, several concurrent requests each read the 158 KB node.
- The p50 stays near 114 ms because most requests find the pool idle. The tail is pool queueing plus payload volume.

**Gear contribution:**
- no payload-free `$select`;
- no type-set index;
- per-page PDP and type resolution.

**Fix:**
- Studio: cache per (tenant, model version), and drain only the current model's types. Filter by `$filter payload/model eq …` if that path is declared as an index path.

### 9.4 `dm.objects_graph`: p50 244 ms, p95 3.3 s at 10 rps, p99 10 s (sw#1352, gr#7031, gr#7032)

**Per request (limit 500):**
1. `readable_page`: `list_objects(all ~145 node types, scope, 501)`, which is 3 `project_nodes` pages.
   - Each page is a listing over a **type set of all node types** in `node_key` order.
   - With no index for that order (§3.2), each page sorts the tenant's live rows of those types.
   - It repeats ×4, up to 10,000, if the PDP hides rows.
2. `read_edges(501 ids)`: 2 traversals (250 + 251 seeds), depth 1, `Either`, **no edge or node type patterns**, `max_nodes` 10,000. Each one:
   - runs the hop (edges of all seeds; endpoints up to 2 × edges);
   - **hydrates every reached neighbour's full payload** in pieces of 256, with a `get_type` per distinct type per piece;
   - is then filtered by Studio down to `domainrel.*` edges whose ends are both on the page.
3. Total [inferred]: about 15 S for the pages, plus 2 × (6 fixed + 3 hop + up to 40 pieces × (2 + T)) S. That is about 100 S on this seed, rising to around 1,000 on hub-heavy data, plus tens of MB of payloads.
4. At 10 rps that is ≥ 1,000 statements per second through 8 connections, with pings. The p95 bends there.

**Gear contribution:**
- no edges-only output or edges-among read (gr#7031);
- hydration that ignores what the caller needs, including the phantom N+1;
- the type-set sort per page (gr#7032).

**Studio contribution:**
- untyped walks;
- no read-model path, even though `edges_named_among` exists in the mirror.

### 9.5 `org.metrics`: errors 5.8 %, p99 30 s

Not graph storage: a 60 s cache without single-flight, fixed in sw#1348.

### 9.6 Writes

- `studio-author`'s knee at 25 rps was measured only on the earlier run. Expected gear-side limits [inferred]:
  - one transaction per document write holding a connection, with embedded ingests of 32;
  - per-tenant revision-row serialization;
  - ONNX provider throughput, if enabled.
- These are not measured on the after-run.

---

## 10. Gaps versus Studio's needs

Legend: ✔ done, ✘ absent, ◐ partial, — not applicable.

| Need (source) | 0.4.2 | Upstream main 0.4.5 | Fork branch | Open PR | Issue |
|---|---|---|---|---|---|
| Per-item outcome on type registration (Req 1, roadmap 12) | ✘ | ✘ | — | — | gr#5961 |
| Node version on read / node CAS (Req 2) | ✔ | ✔ | — | — | — |
| In-process type update (Req 3, 8) | ✔ | ✔ | — | — | gr#5021 (full contract) |
| Tombstoned key reusable / distinct reason (Req 4) | ◐ (`purge_node` frees a key; no distinct reason) | ◐ | — | — | gr#5962 |
| Bulk purge of a scope; project delete removes graph data (roadmap 8) | ✘ (`offboard_tenant` only per tenant) | ✘ | `feat/graph-storage-purge-scope` | — | gr#5962 (related) |
| Indexed payload `$orderby`, `contains`, offset, total with page (Req 5, roadmap 7) | ◐ (equality on declared paths via GIN; separate `count_nodes`) | ◐ | — | — | gr#5108, gr#5529, gr#4721, gr#5011; sw#530 |
| Read all edges of a hub (Req 6) | ✔ `list_node_edges` with cursor | ✔ | — | — | — |
| Resumable traversal / `list_edges{among|endpoint}` (roadmap 6) | ✘ | ✘ | — | — | gr#7031 |
| NUL as a validation error (Req 7) | ✔ | ✔ | — | — | — |
| Traversal direction, discriminators (Req 9, 10) | ✔ | ✔ | — | — | — |
| Per-seed filter, limit, count (Req 11) | ✘ | ✘ | — | — | gr#5241 |
| Gear metrics (Req 12, roadmap 3) | ✘ | ✘ | `feat/graph-storage-operation-metrics` | — | gr#5960 |
| Pool stats and metrics (roadmap 10) | ✘ | ✘ | `feat/toolkit-db-pool-stats` + `feat/graph-storage-pool-metrics` | — | gr#5960 |
| Wide hop beyond 65,535 binds (Req 13, roadmap 1) | ✘ | ✘ | `fix/graph-storage-hop-bind-chunks` | **gr#6696** (`= ANY`) | — (Req 13) |
| Internal cause logged (roadmap 2) | ✘ | ✘ | same branch, second commit | — | needs issue or PR |
| Separate write and admin deadlines (Req 13, roadmap 4) | ✘ | ✘ | `feat/graph-storage-write-deadlines` | — | needs issue |
| Server-side statement bound per operation | ✘ (deployment `statement_timeout` only) | ✘ | — | — | gr#4761 |
| Batch get by key (roadmap 5) | ✘ | ✘ | `feat/graph-storage-batch-get` | — | needs issue |
| Edge CAS (roadmap 9) | ✘ | ✘ | `feat/graph-storage-edge-cas` (m0015, breaking for `EdgeSpec` literals) | — | needs issue |
| Filter limits 8 KiB / 2,000 nodes (roadmap 11) | — (current limits) | — | — | — | needs issue |
| Edges-only traversal output | ✘ | ✘ | — | — | gr#7031 |
| Type-set listing without per-page sort; cached type sets; payload-free select | ✘ | ✘ | — | — | gr#7032 |
| Phantom lookup N+1 in traversal hydration; skip when `include_phantoms` | ✘ | ✘ | — | — | **needs issue** (found here) |
| Per-tenant type cache (type names, traits, phantom family) | ✘ | ✘ | — | — | ◐ gr#7032 (type sets only) |
| Capacity admission / tenant fairness | ✘ | ✘ | — | — | gr#4875 |
| Deterministic degree ranking | ✘ | ✘ | — | — | gr#5333 |
| Idempotency receipt expiry | ✘ | ✘ | — | — | gr#4874 (closed), follow-up needed |
| Snapshot-consistent compound reads | ✘ | ✘ | — | — | gr#4871 |
| Long `$filter` chains without deep recursion | ✘ | ✔ (gr#6935) | — | — | gr#6937 (other gears) |

---

## 11. Recommendations

**Effort:** S is under 1 day, M is 1–3 days, L is more than 3 days.

**Effects** are on the measured routes unless stated otherwise, and all are [inferred].

### 11.1 Gear (upstream)

| P | Action | Expected effect | Effort | Link |
|---|---|---|---|---|
| P0 | Merge gr#6696 (id lists as `= ANY($1)`). It needs a maintainer approval and a rebase (432 commits behind) | Removes the bind overflow for frontier and endpoint lists, and lets Studio drop the `failed_on_size` halving. `pg_stat_statements` becomes readable. Small latency gain from plan-cache reuse | S (review) | gr#6696 |
| P0 | Log the cause of `unexpected` (`DomainError::Internal.detail`) | Every future `unknown` is diagnosable | S | fork `fix/graph-storage-hop-bind-chunks` commit 2 — **needs its own PR** |
| P0 | Operation metrics plus pool metrics | Attribution for every slow route; truncation counters; pool saturation visible. Makes §9 measurable | M | fork `feat/graph-storage-operation-metrics`, `feat/toolkit-db-pool-stats`, `feat/graph-storage-pool-metrics`; gr#5960. Add acquire-wait as a follow-up |
| P0 | Write and admin deadlines | Studio can stop halving writes on deadline; type registration of 145 types stops timing out | S | fork `feat/graph-storage-write-deadlines` — needs issue and PR |
| P1 | Skip `phantom_types` when `include_phantoms` is true, and batch the remaining lookups into one `gts_type` read per piece | Up to ~⌈n/256⌉ × T fewer statements per traversal. On `objects_graph` that can halve the traversal statement count | S | **needs issue** |
| P1 | Edges-only traversal output (`hydrate: false`) and/or `list_edges_among(keys, edge_type_patterns, cursor)` | `objects_graph` traversals drop from tens of MB and hundreds of statements to a few statements; the fill gets cheaper | M | gr#7031 |
| P1 | Type-set listings: index `(tenant_id, node_key) WHERE deleted_at IS NULL` or a k-way merge over `idx_node_type_key`; a short per-tenant type cache (names, traits, family); a payload-free `$select` | Removes the per-page sort on multi-type drains (fill, `objects_graph`, fallbacks); 2–3 fewer statements per page; `model_graph` head check reads bytes, not 158 KB | M | gr#7032 |
| P1 | Batch get by key | Removes Studio's N+1 in search, `create_object` and mirror read-back: N × 6 S becomes about 3 S | S | fork `feat/graph-storage-batch-get` — needs issue |
| P1 | Bulk purge of a scope | Project deletion can erase graph data; tombstone and payload growth controlled | M | fork `feat/graph-storage-purge-scope` |
| P1 | Edge CAS | Safe concurrent relation edits | M | fork `feat/graph-storage-edge-cas` — coordinate the `EdgeSpec` field addition with `construct` |
| P2 | Capacity admission (per-tenant and global semaphores, interactive reserve) | Tenant fairness under write bursts | L | gr#4875 |
| P2 | Per-seed bounds on traversal | Hub seeds stop starving siblings | L | gr#5241 |
| P2 | Deterministic degree via `GROUP BY` | Reproducible neighbourhoods, cheaper | S | gr#5333 |
| P2 | Drop redundant indexes `idx_node_type`, `idx_edge_src`, `idx_edge_dst`, possibly `idx_edge_type`, after confirming with `pg_stat_user_indexes` | Less write amplification and vacuum. Needs a non-transactional migration path (gr#5011) for large tables | S (+ ops) | needs issue |
| P2 | Receipt expiry protocol | Bounded `ingest_idempotency` | M | follow-up to gr#4874 |
| P2 | Per-item registration outcomes | Removes Studio's 145-call fallback | S | gr#5961 |

**Order to propose the fork branches upstream.** Rebase each onto main (22 commits behind, `Cargo.lock` only), one PR at a time, to limit conflicts between branches:
1. The log-cause commit, alone. This is quick goodwill and complements gr#6696.
2. `feat/toolkit-db-pool-stats`, a library change. Check overlap with gr#6971 and gr#6986.
3. `feat/graph-storage-operation-metrics`, then `feat/graph-storage-pool-metrics` (both touch `gear.rs` and `Cargo.toml`).
4. `feat/graph-storage-write-deadlines` (conflicts with metrics in `service.rs`; rebase after 3).
5. `feat/graph-storage-batch-get`.
6. `feat/graph-storage-purge-scope` (shares SDK, REST and service files with 5).
7. `feat/graph-storage-edge-cas` (adds a migration and changes a public struct).

`fix/graph-storage-hop-bind-chunks` (chunking itself): **do not propose** while gr#6696 is open. The two conflict in `engine.rs` and `reads.rs`, and arrays remove the parameter limit. Keep its 70,000-spoke regression test and offer it on top of gr#6696.

**Pin bump.** 0.4.2 → 0.4.5 brings only dependency bumps and the `$filter`-chain fix (gr#6935). It is safe, but it has no effect on the slow routes [measured]. Bump:
- **now**, if the combined PR is touching dependencies anyway (low risk);
- **otherwise together with** the first release that contains gr#6696 or the metrics branch, which would be 0.4.6+.

Edge CAS needs a coordinated Studio change, because `EdgeSpec` literals must name the new field.

### 11.2 Studio

| P | Action | Expected effect | Effort | Link |
|---|---|---|---|---|
| P0 | Read model: on an `is_filled` check error, keep the tenant on the mirror for about 60 s; single-flight the check; short acquire (about 500 ms) for the check | `dm.query_projects` p99 12–13 s → near p95 (~100 ms); removes the graph fallback storm | S | sw#1350 |
| P0 | Access checks: single-flight plus refresh-ahead chain cache; check distinct owners once, with bounded concurrency | `dm.query_projects` p95 and p99 lower; fewer AM calls | S–M | sw#1351 |
| P0 | Config: `test_before_acquire: false` on the graph-storage (and domain-model) pools | Halves the round trips of every gear read; lower pool hold time on every route that touches the graph | S | needs issue |
| P1 | `objects_graph` from the mirror (page plus `edges_named_among`); meanwhile pass `edge_type_patterns: [domainrel.*]` and a small `max_nodes` to `read_edges` | p95 3.3 s → < 300 ms at 10 rps; rps ceiling ≥ 25 | M | sw#1352 |
| P1 | `model_graph`: cache per (tenant, model version); drain only the current model's object types; single-flight the head check | p95 3.8 s → < 200 ms | S–M | sw#1353 |
| P1 | Lower the graph pool's `statement_timeout` from 120 s to 20–30 s; consider `transaction_timeout` (PG 17+) at 60 s | Abandoned statements stop holding the 8 connections | S | needs issue |
| P1 | Read with `in_tenant(own tenant)` in `GraphStorageBackend` | Scope is one tenant: no `own_row` filtering waste, no straddle re-reads, smaller scans | S | needs issue (check the PDP grants `RootOnly` for the service identity) |
| P1 | Cache `register_meta_types` (or drop `revalidate: true` when the type is unchanged) | Removes a registration transaction from every `revisions()` and `load_from_graph()` | S | needs issue |
| P1 | Batch the N+1s: search hits, subtypes on create, mirror read-back. Use concurrent `get_node` (bounded, for example 8) until batch get lands, then `get_nodes` | Search latency ~N × 30 ms → ~1 call | S | roadmap 5 |
| P1 | Surface traversal truncation from `read_edges` to callers (`complete: false`) | Correctness: no silently incomplete relation lists | S | needs issue |
| P1 | Studio adapter metrics: gear call duration and pages, source (mirror versus graph), pool waits | Attribution until the gear has metrics | M | sw#1079 |
| P2 | Fill: use `list_node_edges` or edges-only reads once available, instead of hydrating traversals; run the per-project graph fallback with bounded concurrency | Cheaper cold-tenant recovery | M | gr#7031 |
| P2 | Delete edges in one ingest-level operation, or batch `delete_edge` concurrently | Fewer round trips on retype and relation edits | S | — |
| P2 | Call `offboard_tenant` on project tenant deletion; adopt `purge_scope` when released | Graph stops growing with deleted projects | S | roadmap 8 |
| P2 | Load kit: add a cold-tenant scenario, a write scenario at the new seed size, and an `ai.search` run with the fake provider; raise the ladder past 25 rps | Measures the gear itself, not only the caches | M | — |

---

## 12. Appendix

### 12.1 SQL of the hot queries (shapes as built by sea-query; scope rendered as `tenant_id IN (…)`)

```sql
-- project_nodes page (reads.rs:909, untyped-payload path via paginate_odata)
SELECT n.* FROM node n
WHERE n.tenant_id IN ($1…) AND n.deleted_at IS NULL
  AND n.gts_node_type_id IN ($k…)                       -- from resolve_type_set + listing_select
  AND (n.payload @> $json)                              -- e.g. $filter payload/_scope eq 'x' (GIN jsonb_path_ops)
  AND n.node_key > $cursor
ORDER BY n.node_key ASC
LIMIT 201;

-- resolve_type_set (types.rs:1190), on every patterned call
SELECT id, gts_type_id FROM gts_type WHERE tenant_id IN ($1…);

-- revision (reads.rs:111), on almost every read
SELECT * FROM graph_meta WHERE tenant_id IN ($1…) AND key IN ('graph_revision','source_epoch');

-- hop: incident edges (engine.rs:212-237)
SELECT edge_key, gts_edge_type_id, src_node_id, dst_node_id, discriminator FROM edge
WHERE tenant_id IN ($1…) AND (src_node_id IN ($f…) OR dst_node_id IN ($f…)) AND deleted_at IS NULL
LIMIT 100001;

-- hop: visible endpoints (engine.rs:256-265): up to 200,002 ids -> bind overflow
SELECT id, node_key FROM node WHERE tenant_id IN ($1…) AND id IN ($e…) AND deleted_at IS NULL;

-- traversal hydration piece (reads.rs:777-830), ≤256 ids
SELECT <node columns incl. payload>, (embedding IS NOT NULL) AS has_embedding
FROM node WHERE tenant_id IN ($1…) AND id IN ($ids…) AND deleted_at IS NULL;
-- then, per distinct type in the piece (service.rs:1746-1765):
SELECT * FROM gts_type WHERE tenant_id IN ($1…) AND gts_type_id = $t;

-- get_node adjacency (reads.rs:382-405), per direction
SELECT edge_key, gts_edge_type_id, src_node_id, dst_node_id, discriminator FROM edge
WHERE tenant_id IN ($1…) AND src_node_id = $id AND deleted_at IS NULL ORDER BY id LIMIT $n+1;

-- count_nodes (reads.rs:975-1029)
SELECT COUNT(*) FROM (SELECT … FROM node WHERE … LIMIT 10001) sub;

-- revision bump (ingest.rs:263-304), once per changing transaction
INSERT INTO graph_meta (tenant_id, key, value) VALUES ($t, 'graph_revision', '1')
ON CONFLICT (tenant_id, key) DO UPDATE SET value = to_jsonb(((graph_meta.value #>> '{}')::bigint) + 1);
```

### 12.2 Index list

- **node:**
  - `node_pkey(tenant_id,id)`
  - `UNIQUE(tenant_id,node_key)`
  - `idx_node_type(tenant_id,gts_node_type_id) WHERE live`
  - `idx_node_type_key(tenant_id,gts_node_type_id,node_key) WHERE live`
  - `idx_node_search GIN(search) WHERE live`
  - `idx_node_embedding HNSW(embedding vector_cosine_ops) WHERE live AND embedding AND epoch NOT NULL`
  - `idx_node_payload GIN(payload jsonb_path_ops) WHERE live`
  - `idx_node_payload_tombstoned GIN(payload jsonb_path_ops) WHERE deleted`
- **edge:**
  - `edge_pkey(tenant_id,id)`
  - `UNIQUE(tenant_id,edge_key)`
  - `idx_edge_src`, `idx_edge_dst` `(tenant_id,src|dst) WHERE live`
  - `idx_edge_type(tenant_id,gts_edge_type_id) WHERE live`
  - `edge_scope_idx(tenant_id,scope_attribute,scope_value) WHERE scope_attribute NOT NULL`
  - `idx_edge_src_any`, `idx_edge_dst_any` `(tenant_id,src|dst)`
  - `idx_edge_src_page`, `idx_edge_dst_page` `(tenant_id,src|dst,id) WHERE live`
- **Others:**
  - `gts_type`: PK and two UNIQUE
  - `embedding_space`: PK and `idx_embedding_space_one_active(tenant_id) WHERE state='active'`
  - `tenant_offboarding`: `idx_tenant_offboarding_pending(fenced_at) WHERE completed_at IS NULL`
  - `graph_meta`, `ingest_idempotency`, `scope_registry`, `source_namespace_owner`: PK only

### 12.3 Configuration values

**Gear defaults** (`config.rs:225-268`) and the **Studio override** (`studio-backend/config/k8s.yaml:995-1067`):

| Key | Default (hard range) | Studio |
|---|---|---|
| `traversal_hop` | auto (two_query) | `two_query` |
| `embedding_dimension` | 384 (1–4096) | 384 |
| `embedding_provider` | none (required) | `${STUDIO_EMBEDDING_PROVIDER:-fake}` |
| `ingest_max_nodes` / `_edges` | 10,000 / 20,000 | default |
| `payload_max_bytes` | 64 KiB (1 KiB–1 MiB) | **262,144** |
| `item_max_bytes` | 256 KiB | default |
| `ingest_max_bytes` / `response_max_bytes` | 64 MiB / 64 MiB | default |
| `node_read_max_adjacency` | 100 (1–1,000) | default |
| `edge_list_max_page` | 200 (1–1,000) | default |
| `traversal_max_depth` | 5 (1–8) | default |
| `traversal_max_nodes` | 1,000 (1–10,000) | **10,000** |
| `traversal_max_frontier` | 10,000 | default |
| `traversal_max_edges_scanned` | 100,000 per hop | default |
| `search_max_arm_limit` | 50 | default |
| `projection_max_page` | 200 (1–1,000) | default |
| `projection_count_max` | 10,000 | default |
| `deadline_interactive_secs` | 10 (1–300), every operation | default |
| `ontology_max_chain_depth` | 3 (3–16) | **4** |
| `type_update_max_rows` / `_batch` | 100,000 / 2,000 | default |
| `offboarding_batch` / `_interval_secs` / `_step_timeout_secs` | 1,000 / 10 / 60 | default |
| pool `max_conns` / `acquire_timeout` / `test_before_acquire` | toolkit-db: unset / unset / sqlx default true | 8 / 10 s / unset (true) |
| `statement_timeout` / `lock_timeout` / `idle_in_transaction_session_timeout` | unset | 120 s / 5 s / 60 s |
| `hnsw.iterative_scan` / `hnsw.ef_search` | unset | `relaxed_order` / 200 |

**Gear code constants:**
- `HYDRATION_PIECE_MAX` = 256 (`service.rs:1779`)
- `PREFETCH_CHUNK` = 1,000 (`ingest.rs:737`)
- `EDGE_PAYLOAD_CHUNK` = 1,000 (`reads.rs:576`)
- RRF k = 60

**Studio constants:**
- Domain model:
  - `LIST_PAGE` 200, `TRAVERSE_SEEDS` 250, `EDGE_LIST_PAGES` 1,000
  - `SCAN_LIMIT` 5,000, `BULK_LIMIT` 100,000, `MAX_PROJECT_IDS` 200, `MAX_DEPTH` 3, `RELATED_SEEDS` 1,000
  - `READABLE_READ_MAX` 10,000, `TRUSTED_BATCH` 500, `EMBEDDED_BATCH` 32
  - `MODEL_RECHECK` 10 s, `MODEL_SHOWN_RECHECK` 3 s, `FILLED_TTL` 5 s
  - fill backoff 60 s → 1 h
- Artifact backend:
  - `TRAVERSE_SEED_CHUNK` 400, `KEYS_PER_READ` 100
  - list cache 60 s / 40,000 nodes

### 12.4 Glossary

- **Gear:** a platform module, here the graph-storage service embedded in Studio's backend process.
- **GTS type:** a global type identifier, `gts.<vendor>.<pkg>.<ns>.<type>.v<N>~` chains. It is registered per tenant in `gts_type`; families include `owned_node`, `static_edge` and `phantom`.
- **PDP / PEP:** the policy decision point (authz-resolver) and the enforcement point. Here `PolicyEnforcer` returns an `AccessScope` that the secure ORM turns into SQL predicates.
- **Scope (access):** the set of tenants or constraints a call may touch.
- **Scope (replacement):** a payload attribute/value pair whose members a producer can replace atomically.
- **Tombstone:** a row with `deleted_at` set. It is kept until purge.
- **Phantom:** a placeholder node created for an edge endpoint that does not exist yet (`create_phantoms`).
- **Revision / source epoch:** the per-tenant counter advanced by every changing write, and the deployment-wide timeline identifier.
- **Hop:** one BFS expansion: incident edges, then visible endpoints.
- **Hydration:** reading full node rows (payload included) for ids reached by a walk.
- **Read model / mirror:** Studio's Postgres copy of domain objects and `domainrel.*` edges (`studio_domain_model`). The artifact kit has its own (`studio_artifact_index`).
- **Fill:** building a tenant's mirror from the graph. **Filled** means the mirror is authoritative for reads.
- **Drain:** following a cursor listing to the end (`limit=None`).
- **Knee:** the request rate at which p95 latency bends.
