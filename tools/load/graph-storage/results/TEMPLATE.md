# Graph-storage load run: <YYYY-MM-DD>, DEV and TEST

<!-- Copy to results/<date>-dev-test.md. Name the stands DEV and TEST only:
     no hostnames, ids, IPs, user names or tokens. Numbers come from the k6
     summaries (<scenario>-<RUN_ID>.json, the per-route/per-step tables) and
     from signals/ (top.csv, vm.csv, pg-*.tsv). -->

## Setup

| | DEV | TEST |
|---|---|---|
| Studio commit | | |
| Backend | 1 replica, limits 2 CPU / 4 Gi | 1 replica, limits 2 CPU / 4 Gi |
| Postgres | | |
| Test organization | dedicated (`loadtest`) | dedicated (`loadtest`) |
| Data in it (projects / domain objects / artifacts) | | |
| Read model filled at start? | | |
| Run window (UTC) | | |
| RUN_ID | | |
| Steps, hold, ramp | | |

## Results per scenario

<!-- One table per scenario and stand. Throughput is the requests per second
     the stand served at that step, not what was offered. -->

### studio-browse: DEV

| Step (VUs) | Throughput (req/s) | p50 ms | p95 ms | p99 ms | Errors % | Backend CPU (cores) | Postgres CPU | PG connections (active) |
|---|---|---|---|---|---|---|---|---|
| 1 | | | | | | | | |
| 5 | | | | | | | | |
| 10 | | | | | | | | |
| 25 | | | | | | | | |
| 50 | | | | | | | | |

Slowest routes at the top step (p95): …

### studio-browse: TEST

(same table)

### glasshouse-session: DEV / TEST

(same table; add MCP tool error rate)

### graph-hot: DEV / TEST

| Route | Knee (it/s) | p95 below the knee | p95 at the knee | Errors at the knee | What saturated |
|---|---|---|---|---|---|
| dm.types | | | | | |
| dm.objects | | | | | |
| dm.query | | | | | |
| dm.query_projects | | | | | |
| dm.objects_graph | | | | | |
| dm.model_graph | | | | | |
| ai.edges | | | | | |
| ai.nodes_q | | | | | |
| ai.source_activity | | | | | |
| docs.spec_rows | | | | | |
| org.metrics | | | | | |
| org.rollups | | | | | |

### studio-author: DEV / TEST

| Step (VUs) | Doc creates/s | Doc updates/s | Phase moves/s | p95 create | p95 update | Project ready p95 (s) | Creation failures | Phase 409s |
|---|---|---|---|---|---|---|---|---|

Cleanup: <n> projects deleted, <n> failed. Orphans left in graph storage: project objects and phase objects.

## The knee

<!-- For each stand: the step where p95 or errors bent, what the server
     showed at that moment, and which limit it was (CPU throttling, a pool's
     acquire wait, a lock, a graph walk). -->

## Server-side correlation

| Signal | DEV at the knee | TEST at the knee |
|---|---|---|
| Backend CPU / throttled ratio | | |
| Backend memory | | |
| Postgres CPU | | |
| Connections per database (graph_storage, studio_domain_model, studio_documents, studio_audit) | | |
| Backends waiting (lock waits) | | |
| Longest transaction | | |
| Top statements (pg_stat_statements, if installed) | | |
| Log lines (projection read pages/elapsed, fill, deadline_exceeded, audit not kept) | | |

## Bottlenecks, ranked

1. …

## Risks at expected load

| | Expected load | Holds? | Risk |
|---|---|---|---|
| Studio (portal) | <people at once> | | |
| Glasshouse (IDE sessions + agents) | <sessions at once> | | |

## Fixes

| Fix | Where | Expected effect | Effort |
|---|---|---|---|

## What this run did not cover

- …
