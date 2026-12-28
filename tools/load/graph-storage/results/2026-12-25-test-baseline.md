# Graph-storage load run: 2026-12-25, TEST baseline (partial)

This is the baseline before the graph-storage fixes on `perf/graph-hot-paths` (PR #1328). TEST ran main
at `9dbe350c`.

It is **partial**:
- Only `graph-hot` produced data, and only up to 5 requests/s.
- The other scenarios (studio-browse, glasshouse-session, studio-author) stopped about 25 s into each run.
  A setup probe that failed counted toward the global abort threshold. That was a fault of the kit, not
  of the stand; it is fixed (see the last section).
- `graph-hot` lost the rest of its routes when the token expired during `ai.nodes_q`.

## Setup

| | TEST |
|---|---|
| Studio commit | main `9dbe350c` |
| Backend | 1 replica, limits 2 CPU / 4 Gi |
| Test organization | dedicated, empty before the seed |
| Seed | 10 projects × 5 spec documents, **no repositories** |
| Steps | `graph-hot`: 1, 2, 5 requests/s (`RATE=5` caps the default 1, 2, 5, 10, 25), each held 2 min |
| Abort thresholds | p95 > 3 s or errors > 5% |

The seed has no repositories, so the artifact routes (`ai.edges` and the `ai.nodes`, `ai.activity`,
`ai.source_activity` reads) had almost nothing to read. Their numbers are the fixed cost of the route, not
its cost on a real project.

## graph-hot, per route (p50, ms)

| Route | 1 req/s | 5 req/s | Errors | Note |
|---|---|---|---|---|
| `dm.types` | 195 | 91 | 0 | 1 graph read per request (`model_current`, no TTL) |
| `dm.objects_graph` | 223 | 122 | 0 | |
| `dm.model_graph` | 172 | 101 | 0 | |
| `dm.objects` | ~53 | ~53 | 0 | drains the type; the type holds 10 projects here |
| `dm.query` | ~50 | ~50 | 0 | read model |
| `ai.edges` | ~48 | ~48 | 0 | no repositories, so an empty scope |
| `dm.query_projects` | completed; numbers in the run's JSON, not copied here | | 0 | |
| `ai.nodes_q` | stopped by a 401 (token expired) | | | |
| `ai.source_activity`, `docs.spec_rows`, `org.metrics`, `org.rollups` | not reached | | | |

Every completed route stayed between about 50 and 220 ms p50. None came near the thresholds. The per-step
p95, p99 and request counts are in the run's JSON summaries; they are not copied here.

**Latency fell as the rate rose** on the three model routes (`dm.types`, `dm.objects_graph`,
`dm.model_graph`): roughly half at 5 req/s of what it was at 1 req/s. That is not load. It points at fixed
costs per request that short-lived caches absorb when requests come often enough, such as:
- the 10 s ontology recheck;
- the 10 s access-config and membership caches;
- warm pooled connections to Postgres and graph storage.

At 1 req/s more requests pay them. The p95 per step and a trace are needed to confirm it.

## Server side, during the graph-hot windows

| Signal | TEST |
|---|---|
| Backend CPU | avg 40 m, max 202 m, of a 2-core limit (at most about 10%) |
| Backend CPU throttling | none |
| Postgres CPU | avg 43 m, max 128 m |
| CNPG backends waiting (lock waits) | none |
| HTTP 5xx | none |

## The knee

**Not reached.** At 5 req/s per route the backend used at most about 10% of its CPU, with no throttling,
no lock waits and no errors. The next runs climb to 10, 25 and 50 req/s, one route per call.

## Bottlenecks, ranked (expected from code; this run's load did not reach them)

| # | Bottleneck | Evidence here | (a) Studio-side fix on `perf/graph-hot-paths` (PR #1328) | (b) graph-storage roadmap (`docs/upstream/graph-storage-requests.md`) |
|---|---|---|---|---|
| 1 | `GET /edges?scope=` reads every edge of the organization per page | not exercised (no repositories) | `f309499f`: reads the scope's relations only, once per page walk, 10 s single-flight | 6 (edge cursor), 11 (per-seed bound) |
| 2 | `GET /objects` drains every page of the type | flat ~53 ms on 10 objects; grows with the type | `bb94455c`: one SQL page from the read model | 5 (offset, count) |
| 3 | `/types`, `/relations`, `/model/graph`: one graph read per request (`model_current`) | 91 to 195 ms p50, the slowest of the run | `52f1839b`: the model head is re-read at most every 3 s | 12 (metrics, to see it) |
| 4 | `?organization_id=`: an account-management lookup per request | part of every model route's fixed cost | `ce6704b6`: a caller's yes is kept 5 s | — |
| 5 | `/nodes?q=`/`subject=`, `/source-activity`, `/spec-rows`: unbounded reads in scope | `ai.nodes_q` stopped by the token; the others not reached | `d541964a`: bounded by the model, a 30 s cache, paging on request | 5 (payload ordering index) |
| 6 | Search: one `get_node` per hit (N+1) | not in the default list (it calls the embedding provider) | `1bbdbaa8`: batched reads by key | — |
| 7 | Document writes serialized by one process-wide lock | not exercised (studio-author stopped at setup) | `07f69382`: a lock per row | — |
| 8 | Cold read model: queries walk the graph until a tenant's fill completes | not observed: the organization is small and was filled | — | 13 (wide traversals, one deadline), 4 (no hard delete) |
| 9 | Per-organization serialization of audit writes (head-row lock, pool of 2, 2 s deadline) | not exercised | — (outside graph storage) | — |

## Risks for Studio and Glasshouse

- **This baseline says little about expected load.** One small organization at 5 req/s per route is
  under 10% CPU. The risks in the README ("Risks visible from code alone") grow with data size, not
  request rate: unbounded reads, the cold-fill cliff, adjacency caps. A seed with repositories and 100
  projects is needed to see them.
- **Glasshouse:** once `glasshouse/session-api-allowlist` lands (same combined PR), a session reaches only
  allow-listed Studio routes, on a separate backend port. The glasshouse-session scenario calls the
  gateway directly, so it then measures the routes, not the allow-list.

## Kit fixes made after this run (branch `perf/graph-storage-load`)

- **Setup probes no longer count toward the abort thresholds.** Probe requests are tagged
  `phase:probe`, and the thresholds are on `phase:load`. A route whose probe fails is dropped, with its
  status and reason in the log. On this stand:
  - `mapping.plan` answered 400 `KIT_NOT_INSTALLED`: the spec-mapping kit does not apply to the
    organization, and the request shape is right;
  - `phase.get` 404 (no phase yet) is now expected;
  - an MCP tool answering `isError` is dropped with its message.
- **`agent-refusals` sent an invalid `target`.** It must be one of `path`, `command`, `url`, `none`. It
  now sends `url`, with `tool: webfetch`.
- **The MCP `domain_model_query` probe now asks for type `project`** by default instead of
  `repository-file`, which a fresh organization without the Git kit's types may not have.
- **`run.sh` exit codes:** it now exits 5 when a k6 run stops at an abort threshold, and 6 on another
  script abort.
- **`ROUTES` runs one graph-hot route per call**, so the caller can renew the token between routes.
- **Seed:** `SEED_PROJECTS`/`SEED_DOCS` for a bigger seed, with the creations asked for together and then
  awaited. `SEED_REPOS=1` adds repositories in the stand's own Gitea through the Git space, with files,
  commits and pull requests, and queues Studio's ingest for each.
