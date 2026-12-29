# Graph-storage load, test stand, 2026-12-29

Commit under test: `fb8d8671` (glasshouse edition). Seed: one organization, 100 projects × 5 documents, 5 projects with a repository (30 files, 3 pull requests each). One route at a time (`ROUTES=<id>`), stepped arrival rate; the `RATE=50` runs stopped at the 25 rps step like the `RATE=25` ones, so **25 rps is the highest step measured** (to look at: the ladder cap).

| Route | Holds | p50 | p95 (top step) | p99 | Errors | Tracked |
|---|---|---|---|---|---|---|
| ai.edges | 25 rps | 43 ms | 50 ms | 57 ms | 0 | — |
| ai.nodes_q | 25 rps | 50 ms | 62 ms | 70–90 ms | 0 | — |
| ai.source_activity | 25 rps | 43 ms | 52 ms | 70–79 ms | 0 | — |
| docs.spec_rows | 25 rps | 61 ms | 70 ms | 77–100 ms | 0 | — |
| org.rollups | 25 rps | 51 ms | 120 ms | 0.5–0.6 s | 0 | — |
| dm.query_projects | ~25 rps (tail) | 53 ms | 96 ms | **12–13 s** | 0 | #1350, #1351 |
| dm.model_graph | < 25 rps | 114 ms | **3.8 s** | 8 s | 0 | #1353 |
| dm.objects_graph | ~10 rps | 244 ms | **3.3 s** (10 rps) | 10 s | 0 | #1352, gears-rust#7031, #7032 |
| org.metrics | < 1 rps | 46 ms | 13.5 s | 30 s (timeouts) | **5.8 %** | fixed in #1348 (not graph storage) |

Earlier on the same stand (baseline, `9dbe350c`): studio-browse, glasshouse-session, dm.types, dm.objects, dm.query hold 50 rps; studio-author (writes) knee at 25 rps.

## Where the time goes (from code)

- **dm.query_projects** — Studio: the read-model "filled" check falls back to the graph when the domain-model pool does not hand a connection in time, and the graph path reads the ~105 projects one by one (#1350); the access check walks tenant chains per project with a cache that has no single-flight (#1351).
- **dm.model_graph** — Studio: no response cache per model version; the head check reads the whole model node; object types of every model ever run are drained page by page (#1353).
- **dm.objects_graph** — both: Studio traverses everything around 500 seeds instead of reading the edges among them (#1352); graph storage has no edges-only traversal (gears-rust#7031) and sorts type-set listings on every page (gears-rust#7032).
- **Attribution** — neither the gear nor Studio reports pool waits or which source answered (#1079, gears-rust#5960).

Pinning cf-gears-graph-storage 0.4.5 instead of 0.4.2 does not touch any slow route.

## org.metrics after #1357 (TEST, 9907073e)

The board asks the cost meter once for every window, single-flight per board and caller, 15 s deadline per half.
Ladder 1 → 2 → 5 → 10 rps, same seed:

| Step (rps) | n | p50 | p95 | p99 | max | errors |
|---|---|---|---|---|---|---|
| 1 | 129 | 48 ms | 62 ms | 551 ms | 980 ms | 0% |
| 2 | 270 | 47 ms | 53 ms | 227 ms | 792 ms | 0% |
| 5 | 670 | 47 ms | 54 ms | 413 ms | 812 ms | 0% |
| 10 | 1349 | 47 ms | 53 ms | 423 ms | 1015 ms | 0% |

Before: under 1 rps, 30 s timeouts, 5.8% errors. Not run past 10 rps.
