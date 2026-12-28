# Graph-storage load kit (k6)

This kit sends load to Studio's graph storage the way Studio's own clients do: through the portal's REST
routes, the MCP endpoint and the routes a Glasshouse session uses. It is meant for a deployed stand. It
finds where latency bends (the knee) and what gives out first.

Every input comes from environment variables. This directory holds no hostname, id or credential, because
the repository is public.

```
tools/load/graph-storage/
  run.sh                  runs a scenario in the grafana/k6 container; health checks, sampler, exit codes
  sample.sh               read-only server signals: kubectl top, pod restarts, VictoriaMetrics, optional psql snapshot
  lib/common.js           settings, step ramp, abort thresholds, preflight, per-route/per-step summary
  lib/routes.js           the Studio routes, one function each, tagged `route:<name>`
  scenarios/*.js          studio-browse, studio-author, glasshouse-session, graph-hot, seed, cleanup
  results/TEMPLATE.md     the report to fill in after a run
```

## Scenarios

| Scenario | Model | What it measures | Writes? |
|---|---|---|---|
| `studio-browse` | VUs (closed), think time 0.5 to 1.5 s | A person's portal session: Overview rollups, project status, activity feed, issues listing, documents (list, then open one), bindings, spec rows, stage status, type counts, model types, model query, mapping plan. The read path through the Postgres read model, and the graph wherever a route still walks it. | no |
| `glasshouse-session` | VUs (closed), one VU per IDE session | What the IDE and its agent ask of Studio through `/studio-api/*`, which the session gate forwards to `/cf/*` with the person's bearer token. MCP `tools/list`, then turns of `tools/call` (`domain_model_query`, `project_activity`, `build_list`, `domain_model_types`), a spec document read, a file listing. With `GLASSHOUSE_AUDIT=1` (and `ALLOW_WRITES=1`), each turn also posts `agent-refusals`, the guard's audit event. | only with `GLASSHOUSE_AUDIT=1`: audit rows |
| `graph-hot` | arrival rate (open), one route per k6 run | The most expensive graph routes, one at a time, with iterations per second climbing through `STEPS`. The per-step table shows where p95 bends. | no |
| `studio-author` | VUs (closed) | Each VU creates one project `loadtest-<RUN_ID>-<vu>`. The creation is minimal: no brief, repository, sources, kits or type, so nothing goes to a forge. Then each VU loops: create a spec document (an embedded graph object), edit it 1 to 3 times, move the project phase, read back through the model query. | yes: `ALLOW_WRITES=1` |
| `seed` | 1 iteration | Gives an empty test organization something to read. It finds or creates the workspace `loadtest-ws` as an account-management tenant (the portal's own `POST /account-management/v1/tenants`). It creates `SEED_PROJECTS` (10) projects `loadtest-seed-NN` with `SEED_DOCS` (5) spec documents each: it asks for all the creations first, then waits for them. It moves each project's phase once. With `SEED_REPOS=1` it also seeds repositories; see "Seeding repositories" below. It writes `seed.env` (`WORKSPACE_ID`, `PROJECT_ID`, `PROJECT_IDS`, with the repository projects first) to the results directory; pass it to later runs as `SEED_ENV=<file>`. Rerunning it is safe: creations are keyed by name, and an existing repository is taken as it is. | yes: `ALLOW_WRITES=1` |
| `cleanup` | 1 iteration | Deletes the documents of every project named `loadtest-<RUN_ID>-*` (or every `loadtest-*` with `CLEANUP_ALL=1`), then deletes the projects. | yes: `ALLOW_WRITES=1` |

Every request carries two tags: `route:<name>` (for example `dm.query`, `ai.edges`) and `step:<n>`, the
ramp step it was sent in. The summary prints p50, p95, p99, max, request count, rate and error rate per
route and per step. The full k6 summary goes to `<scenario>-<RUN_ID>.json`, and every sample to
`<scenario>.csv.gz`.

Setup probes are tagged `phase:probe` and every other request `phase:load`. Only `phase:load` counts
toward the abort thresholds. A route whose probe fails is left out of the mix, and a log line gives its
status and the refusal's reason, for example `probe mapping.plan: 400 (KIT_NOT_INSTALLED), left out of the
mix`. The same goes for an MCP tool that answers `isError`. A project with no phase yet answers 404 on
`GET /studio-kits/v1/project-phase`; that is expected, not an error.

`graph-hot` routes: `ROUTES` in `run.sh` (alias `HOT_ROUTES`; `HOT_ROUTE` in the script itself).
`ROUTES=<one route>` runs just that route, so a caller can renew the token between routes. Default list:
`dm.types, dm.objects, dm.query, dm.query_projects, dm.objects_graph, dm.model_graph, ai.edges, ai.nodes_q,
ai.source_activity, docs.spec_rows, org.metrics, org.rollups`. `ai.search` is available but not in the
default list, because each call embeds the query text with the configured provider.

## Settings

| Variable | Meaning | Default |
|---|---|---|
| `BASE_URL` | Gateway origin of the stand, without `/cf` | required |
| `API_PREFIX` | Gateway prefix | `/cf` |
| `TOKEN_FILE` | File holding the bearer token. It is read once and never printed. `run.sh` mounts it read-only. | required |
| `ORG_ID`, `WORKSPACE_ID`, `PROJECT_ID` | Where to read and write. `WORKSPACE_ID` is a workspace tenant (Organization → Workspace → Project, all account-management tenants): the parent a project is created under, and the `{workspace_id}` in the document routes' paths. It is not the organization. | required, depending on the scenario |
| `SEED_ENV` | A `seed.env` from a `seed` run; fills `WORKSPACE_ID`, `PROJECT_ID`, `PROJECT_IDS` when they are unset (`run.sh` only) | none |
| `TOKEN_CMD` | A command that writes a fresh token to `TOKEN_FILE`. `run.sh` runs it, with all output discarded, before every k6 run, and again after a 401, retrying that run once. | none |
| `PROJECT_IDS` | Comma list to spread reads over, and the `project_ids` of `dm.query_projects` | `PROJECT_ID` |
| `STEPS` | Ramp steps: VUs, or iterations/s for `graph-hot` | per scenario: `1,5,10,25,50`; hot and author `1,2,5,10,25` |
| `RATE` | Drops every step above it, so you can start small | none |
| `DURATION`, `RAMP` | Hold time per step, and time to move up to it | `2m`, `20s` |
| `P95_MS`, `MAX_ERROR_RATE` | Abort thresholds | `3000`, `0.05` |
| `THINK_MS` | Mean think time | `1000` |
| `ALLOW_WRITES` | `1` to let author, cleanup and audit pressure write | off |
| `GLASSHOUSE_AUDIT` | `1` to post `agent-refusals` in glasshouse-session | off |
| `DM_TYPE`, `DM_PROJECT_TYPE`, `DM_INCLUDE` | Model types and the include used by the query routes | `project`, `repository-file`, `{}` |
| `AUTHOR_DOC_TYPE` | Document `type_key` for author | the first type the workspace lists |
| `STAND` | `dev` or `test`: turns on the sampler and health checks (`run.sh` only) | none |
| `RESULTS_DIR` | Where results go. It must be outside the repository. | `~/studio-load-results/<RUN_ID>` |
| `RUN_ID` | Names the results and the test data | UTC timestamp |
| `COOLDOWN` | Seconds between scenarios | `60` |

## How to run

Run from WSL; Docker and `kubectl` are installed there. Do a dry run first. It parses every script and
runs one iteration against an address that does not answer. Each script must stop at its preflight
without sending anything:

```sh
cd /mnt/c/<checkout>/tools/load/graph-storage
BASE_URL=http://127.0.0.1:9 ./run.sh dry-run
```

On an empty organization, seed it first and keep `seed.env`:

```sh
STAND=test BASE_URL=https://<gateway> TOKEN_FILE=... TOKEN_CMD='<refresh command>' ORG_ID=<org> \
ALLOW_WRITES=1 SEED_PROJECTS=100 SEED_DOCS=5 SEED_REPOS=1 SEED_REPO_PROJECTS=5 SEED_FILES=30 SEED_PRS=3 \
RESULTS_DIR=~/studio-load-results/seed ./run.sh seed
```

### Seeding repositories

With `SEED_REPOS=1`, `seed` also creates `SEED_REPO_PROJECTS` (5) projects `loadtest-seed-repo-NN`. Each
one gets a repository in the organization's **Git space**: the installation Gitea, inside the stand, so
nothing reaches an outside forge. The steps:

1. `GET /studio-connector/v1/git-space?organization_id=`. If the organization has no Git space,
   `POST /studio-connector/v1/git-space-requests` asks for one. A platform administrator must approve
   the request in Admin, unless the stand's Git space settings approve automatically. Until it is
   approved, seed says so and skips repositories; run it again after approval.
2. The project is created with `repository: {mode: new, connection_id, name, owner: <the Git space's
   Gitea org>}`. When the repository already exists, `{mode: existing, …}` is used instead.
3. `POST /studio-connector/v1/connections/{id}/files` writes `SEED_FILES` (30) files, one commit each,
   then `SEED_PRS` (3) changes on branches, each with a pull request.
4. `POST /studio-artifact-ingest/v1/sync` with the connection's `provider`, `base_url` and `secret_ref`.
   This is the sync a push event queues; it runs in the background on the ingest queue.

**Editions without the repository step (glasshouse).** Step 2 is the product kit's (`project-product`,
gear `studio-product`). The glasshouse edition (`studio-backend/editions/glasshouse.json`) does not list
that kit, so creation answers "no gear in this deployment does the `repository` step", and no other Studio
route makes a repository there. With `SEED_REPO_MODE=auto` (the default) seed asks
`GET /studio-kits/v1/catalog/project-product`; when `available_in_deployment` is false (or the kit is
unknown) it switches to `sources`: the projects are `loadtest-seed-src-NN`, each created with the core
`sources` step (`sources: [{connection_id, full_path, clone_url, default_branch}]`) over a repository of
the same name that already exists in the Git space. A repository Studio does not list yet is made through
Gitea's own API (`POST <GITEA_URL>/api/v1/orgs/<gitea org>/repos`) when `GITEA_TOKEN` (or
`GITEA_TOKEN_FILE`) is given: a Gitea token allowed to create repositories in the Git space's Gitea
organization, such as one of the installation's Gitea administrator. `GITEA_URL` defaults to
`BASE_URL/gitea`. Without a token those repositories are skipped with a message naming them. Steps 3 and 4
are the same. `SEED_REPO_MODE=step` or `sources` forces one path.

Give the ingest a few minutes before the read scenarios. Gitea has no Studio route to open issues, so the
issue and comment graphs stay empty; repository, file, commit and pull-request graphs are real.

A real run on one stand: the read scenarios, then the hot routes, then author and cleanup:

```sh
STAND=dev \
BASE_URL=https://<gateway> TOKEN_FILE=/path/outside/repo/token \
ORG_ID=<org> SEED_ENV=~/studio-load-results/seed/seed.env \
ALLOW_WRITES=1 RATE=5 \
./run.sh all
```

Start with `RATE=5`. Raise it to 10, 25, 50 in later runs only if the previous run stayed under the
thresholds. To run one scenario, use `./run.sh studio-browse` (or `glasshouse-session`, `graph-hot`,
`studio-author`, `seed`, `cleanup`). Extra k6 flags go after the scenario name. Run graph-hot one route
per call, renewing the token in between:

```sh
for r in dm.types dm.objects dm.query dm.query_projects dm.objects_graph dm.model_graph ai.edges ai.nodes_q \
         ai.source_activity docs.spec_rows org.metrics org.rollups; do
  <renew TOKEN_FILE>; ROUTES=$r RATE=5 ./run.sh graph-hot || break
done
```

`run.sh` exit codes and what it says. The code is the worst outcome among its k6 runs:
- 0: finished, under the abort thresholds.
- 3: the backend pod went unready. Everything stopped.
- 4: the token was refused or expired, also after one renewal with `TOKEN_CMD`. That scenario stopped and
  so did the run. Renew `TOKEN_FILE` and rerun with the same `RUN_ID`.
- 5: a k6 run stopped at an abort threshold. A caller climbing the ramp stops here: this is the knee or
  past it.
- 6: a script aborted for another reason: the stand did not answer, or no route passed its probe.
- 7: any other k6 failure.

Each k6 run ends in one of these states:
- done;
- `stopped at an abort threshold`;
- `done; some routes or steps were over the line`. The per-route and per-step thresholds are
  informational; only the global ones abort.

## Safety rules for a shared stand

1. **Run against a dedicated organization.** Writes go only to projects named `loadtest-<RUN_ID>-*` in
   `WORKSPACE_ID`. Deleting a project removes its tenant, not every graph object written under it (see
   below), so never point `studio-author` at an organization that people use.
2. **Start at the smallest step** (`RATE=1` or `RATE=5`) and climb one run at a time.
3. **The abort thresholds are on by default.** A global p95 over 3 s, or more than 5% errors, stops the
   scenario after a 20 s grace period. Do not raise them on a shared stand.
4. **Agree a run window** with the people who use the stand, and tell them when it starts and ends.
5. **Never in a hot loop:**
   - `POST /studio-artifact-ingest/v1/reconcile`: seven organization-wide type scans even when there is
     nothing to do, and it deletes.
   - `POST /studio-artifact-ingest/v1/sync`: it calls the forge.
   - Project creation with `repository`, `sources`, `brief` or `kits`.
   - `studio-theia` operations: they commit and push inside the session container.
   - Anything gated by audit: kit installs, the boundary policy, platform grants.
   No scenario calls any of them. Only `seed` with `SEED_REPOS=1` creates repositories and queues a
   sync, once per repository and only against the stand's own Gitea.
6. **Clean up after every run:** `ALLOW_WRITES=1 RUN_ID=<same> ./run.sh cleanup`. Wait 30 s after the
   author run first, because the rollups that cleanup reads are cached for 30 s; `run.sh all` waits for
   you.
7. **Watch the stand while the run goes** (next section). Stop by hand with Ctrl-C if the backend or
   Postgres saturates before a threshold trips.

### What cleanup leaves behind

`DELETE /studio-organizations/v1/projects` ends the project's sessions and deletes its
account-management tenant. It does not delete graph objects (`organizations/tenant_delete.rs`).
- Documents are deleted first, so their objects are marked deleted.
- The project's own object, its phase, and the model sweep's `self` object stay as orphans in
  `graph_storage`. The graph has no hard delete (upstream request 4).

Expect `graph_storage` to grow a little with every author run.

The seed's Gitea repositories also stay. Studio has no route that deletes a repository in the Git
space, and a later seed takes them as they are. Delete them in Gitea if they must go.

## Route cost map (from code, ranked by expected cost)

Costs are per request. "Graph" means a weftgraph call (`project_nodes` is one projection page of 200,
`traverse` is one walk of up to 250 seeds). "Read model" means Studio's Postgres mirror of the domain
objects (`domain_model/mirror.rs`). A read goes to the read model once a tenant is *filled*; until then,
or after the tenant is withdrawn, it goes to the graph.

| # | Route | Cost and why |
|---|---|---|
| 1 | `GET /studio-artifact-ingest/v1/edges?scope=` | Reads all repo/file/issue/PR nodes in scope with 4 unbounded bulk queries, then every edge of the 15 artifact relations in the **organization**, then filters and pages in memory, **on every page** (`kits/project-git/.../artifact_ingest/rest.rs` 1148-1199, `model_store.rs`). On an unfilled tenant it is `list_objects` of every type plus a `traverse` per 250 seeds. |
| 2 | `GET /studio-domain-model/v1/objects?type=` | `list_objects(limit=None)`: drains **every page of the type** before slicing one page (`domain_model/rest.rs` 913-942, `service.rs` 3177-3201). Graph only; there is no read-model path. Without `type`, it drains every type of the tenant. |
| 3 | `POST /studio-domain-model/v1/query` with `project_ids` (MCP `domain_model_query`) | Filled: Postgres only. Unfilled: one scan of up to 5,001 rows (26 pages) **per project**, up to 200 projects, then a `traverse` per include per level (depth ≤3) (`query.rs` 2363-2436). Every query also costs a PDP roles evaluation, about 4 uncached studio-user queries (`studio_authz_plugin/mod.rs` 695-739), plus one more per other type it reaches. |
| 4 | `GET /studio-domain-model/v1/objects/graph` | Reads limit+1 rows, ×4 when access hides rows, up to 10,000 rows, then ceil(n/250) traversals (`service.rs` 3480-3580). Graph only. |
| 5 | `GET /studio-artifact-ingest/v1/source-activity`, `GET /nodes?q=` or `subject=` | Every PR and commit node in scope (or every node of the type in scope), unbounded, folded in memory (`model_store.rs` 1649-1664, 1666-1695). Grows with history. |
| 6 | `GET /studio-documents/v1/spec-rows` | Unbounded: every binding, authored document and spec decision, plus every artifact file node of the project (`documents/rest.rs` 9129-9210). |
| 7 | `GET /studio-domain-model/v1/model/graph` | `model_current` (1 graph read, no TTL) plus a full drain of the object-type nodes of every model the tenant has run (`service.rs` 3421-3459). |
| 8 | `GET /studio-domain-model/v1/types`, `/relations`, `/types/{id}` | `model_current`: **1 `project_nodes` call on every request, no TTL** (`service.rs` 664-682), plus `may_edit_model` (studio-user and AM reads, uncached). |
| 9 | `POST /studio-artifact-ingest/v1/search` (and `me_search`) | Embeds the query (provider call), runs a hybrid search, then **one `get_node` per hit, sequentially** (N+1, up to 200), plus a list of every repo in the organization (`store.rs` 1666-1695). |
| 10 | Writes: `POST/PUT /studio-documents/.../documents` | A **process-wide `tokio::Mutex`** shared by every tenant (`documents/model_table.rs` 136, 471). Under it: a read, then an **embedded** graph ingest (batches of 32), chunk objects over 56 KiB, and the mirror write with 3 tries. No version check. |
| 11 | Writes: `PUT /studio-kits/v1/project-phase` | Model step check (per-org lock), project read, `get_node` per project subtype, `ensure_types`, one embedded ingest, and the mirror write. **No CAS**: the transition check is a race under concurrency (`kits/project-lifecycle/.../phase.rs` 195-254). Not installed in the Glasshouse edition. |
| 12 | `POST /studio-organizations/v1/project-creations` | The minimal creation writes no graph objects synchronously: 2 AM reads, a stages read, a task enqueue. The run executes on the task queue: 8 partitions, about 7 keyed runs at once **across all task types** (`tasks/mod.rs` 92). The model sweep adds the project's `self` object within 300 s on every replica. |
| 13 | Git-source ingest (`POST /sync`, background) | Not exercised. A process-wide semaphore (default 1, max 8) for the whole instance, not per tenant. Node chunks of 1,000 become 32-node embedded ingests. A failed edge batch is retried **edge by edge** (`artifact_ingest/service.rs` 2579-2590). |
| 14 | `GET /studio-artifact-ingest/v1/activity`, `/nodes` (paged), documents and bindings lists | Bounded by the page: 3 parallel queries of limit+1 plus counts, ≤16 statements (`assembly/tests/portal_reads.rs`). Read model when filled. |
| 15 | `GET /studio-organizations/v1/rollups`, `/overview` | Single-flight caches of 30 s and 60 s (`flight_cache.rs`). Flat under load unless the cache key spreads (one entry per scope × subject). |
| 16 | `GET /studio-organizations/v1/metrics` | A 60 s cache **without single-flight**: every concurrent miss computes (`organizations/metrics.rs` 419-466). |
| 17 | `GET /studio-domain-model/v1/type-counts` | Filled: one Postgres GROUP BY, 0 graph calls. |
| 18 | `POST /studio-mcp/v1/messages` | Stateless JSON-RPC, authenticated on every POST. Each `tools/call` is a loopback HTTP call to the REST route above with the caller's token, so its cost is the route's cost plus one hop and a kit gate. |
| 19 | `POST /studio-theia/v1/agent-refusals` | A reach check plus a *noted* audit event: an in-memory buffer, flushed in batches of 200 by one flusher per process. |
| - | Audit write path (gated) | Postgres `studio_audit` (pool of 2), not the graph. One transaction per organization that takes the org's head row lock (`INSERT … ON CONFLICT DO UPDATE`), so there is **one writer per organization**. A gated write has a 2 s deadline, and under Glasshouse's `audit` guarantee it answers 503 `AUDIT_UNAVAILABLE` when not kept. `model.called` is not written by any code (ADR-0092 D11 only). |
| - | Spec graph (`/studio-spec-graph/*`), dependency map | Not Studio's graph storage: a proxy to the external spec-graph service, and `git ls-tree` plus file reads on the checkout. Left out of the kit. |

Applies to every request: authentication (JWKS cached), the `organization_id` org check (one
uncached AM `get_tenant`), the PDP clamp (memberships cached 10 s, parent chain cached), and per
domain-object access the roles path (access config cached 10 s; subjects and memberships **uncached**).

## Risks visible from code alone

- **The cold read model is a cliff.** Until a tenant is filled, or after a failed mirror write withdraws
  it, every model query walks the graph. That is up to 26 pages per query, ×200 with `project_ids`; a gear
  bulk read goes up to about 500 pages. The fill itself is single-flight but walks the whole tenant: about
  650 `project_nodes` calls and 520 traversals for 130k objects. A failure backs off from 60 s up to 1 h.
- **Unbounded reads** that grow with the data, not the page: `/objects`, `/edges`, `/source-activity`,
  `/nodes?q=`, `/spec-rows`, `/model/graph`, `/reconcile`.
- **N+1**: the search hits (`get_node` per hit), the edge-by-edge retry of a failed edge batch, the
  mirror read-back of one `get_node` per object after a failed write.
- **Uncached per-request lookups**: `model_current` on every `/types`-family call, studio-user subject and
  membership reads on every domain-object PDP evaluation, and an AM `get_tenant` per `organization_id`.
- **Serialization points**: the process-wide document merge mutex (every tenant's document writes on a
  replica are serial), the audit head-row lock per organization (pool of 2, 2 s deadline, so 503s in
  Glasshouse under concurrent gated writes), the ingest semaphore (1 per instance), the task queue (about
  7 runs at once), and the per-org model step lock.
- **Connection pools**: graph-storage 8, studio-domain-model 8, studio-events 2, studio-audit 2, every
  other gear 3, all with `acquire_timeout 10s`, on one Postgres. A slow graph walk holds a graph-storage
  connection for its whole sequence of pages.
- **The graph's own limits** (`docs/upstream/graph-storage-requests.md`):
  - one 10 s deadline for every operation, ingest included (13);
  - wide traversals that exceed Postgres's 65,535 bind parameters and fail as `unknown` (13);
  - no edge cursor, with adjacency capped at 1,000 and traversal at 10,000 (6);
  - no per-seed limit on a traversal (11);
  - no hard delete, so the graph only grows (4);
  - no metrics from the gear (12);
  - no offset and no indexed payload ordering; the read model exists because of this (5).
- **The `FILLED_TTL` 5 s** caches only the "is filled" flag. When it expires, each request runs one cheap
  `is_filled` SELECT, without single-flight. That is noise, not a cliff; the cliff is the fill.

## Server-side signals to watch

`sample.sh` (started by `run.sh` when `STAND` is set) collects these into `RESULTS_DIR/signals/`. It
only reads. The metric names below were checked to exist in the stands' VictoriaMetrics on 2026-12-25.

| Signal | Metric (VictoriaMetrics) |
|---|---|
| Backend CPU, throttling, memory (limit 2 CPU / 4 Gi) | `container_cpu_usage_seconds_total`, `container_cpu_cfs_throttled_periods_total` / `container_cpu_cfs_periods_total`, `container_memory_working_set_bytes` (container `backend`), `kube_pod_container_resource_limits` |
| Postgres CPU and memory | the same, container `postgres`, pods `studio-postgres-*` |
| Studio request latency per route | `http_server_request_duration_seconds_bucket{env="dev"\|"test", http_route, http_request_method, http_response_status_code}` (gateway OTel), `http_server_active_requests` |
| Postgres connections per database and state | `cnpg_backends_total{datname, state}`, `cnpg_backends_waiting_total` (lock waits), `cnpg_backends_max_tx_duration_seconds` |
| Postgres work | `cnpg_pg_stat_database_xact_commit`, `tup_returned`, `tup_fetched`, `blks_read`, `blks_hit`, `deadlocks`, `temp_bytes` (per `datname`: `graph_storage`, `studio_domain_model`, `studio_documents`, `studio_audit`, …) |
| Auth | `authn_jwt_validation_duration_seconds`, `authn_jwks_cache_miss_count_total` |
| Process | `process_open_fds`, `process_resident_memory_bytes` |
| Ingress | `traefik_service_request_duration_seconds_bucket`, `traefik_service_requests_total` |

The graph-storage gear has no metrics of its own (upstream request 12), so its behaviour shows only in
logs. Grep the backend log for these lines:
- `studio-domain-model: projection read` (debug; `objects`, `pages`, `elapsed_ms`): one graph listing;
- `projection walked nodes=… pages=… elapsed_ms=…` (legacy artifact store);
- `…the graph failed a walk…` (warn): a traversal chunk failed, retried in halves;
- `…read model filled from the graph` (info, `elapsed_ms`): the fill finished; a missing line means the
  tenant is on the graph path;
- `register domain types: deadline_exceeded`, `deadline_exceeded`: the gear's 10 s deadline;
- `audit: the attempt was not kept…` (warn), `audit: a batch was not kept; retrying`;
- `organizations: one project's health read` (`elapsed_ms`), `derived view computed`.

`GET /studio-audit/v1/status` (platform admin) shows the audit buffer: `buffered`, `kept_total`,
`dropped_total`, `not_kept_total`.

With `PG_DIAG=1`, `sample.sh` also snapshots `pg_stat_activity` by database, state and wait,
ungranted locks, `pg_stat_database`, and the top 30 statements from `pg_stat_statements` if that
extension is already installed. It never installs it. This runs `kubectl exec … psql` in the Postgres
pod, so it needs exec rights there.

## What the kit does not cover

- Git-source ingest (`/sync`) and `reconcile`: they call forges and delete.
- Gated audit events and `model.called`. `model.called` is not written by any code. Gated events come only
  from administrative writes, which a load test must not issue.
- Desktop-session events (`/studio-theia/v1/desktop-sessions/{id}/events`): they need the caller's own
  desktop lease. The container ingress needs a per-session S2S token.
- Live IDE container routes (status, operations): they need a running session, and operations push to
  Git.
- Spec-graph and dependency-map routes: not Studio's graph storage.
- A cold read model on purpose. The kit cannot unfill a tenant. Compare the first minute of a run after a
  deploy with a warm run, and watch for the fill log line.
