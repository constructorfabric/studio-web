---
type: adr
status: proposed
date: 2026-12-15
---

# ADR-0088: A project's dependency map is a kit of its own, read from the project's repositories and documents

**ID**: `cpt-studio-adr-dependency-map-kit`

Status: **proposed** · Date: 2026-12-15 · Builds on ADR-0071 (a kit claims what it stands for; built-in kits cut by function), ADR-0079 (the core knows no kit) and ADR-0056 §3 (the Product page's map) · Issues #1220, #1214, #1212

## Context and Problem Statement

A reader who opens a project wants to understand what it is, what it is made
of and how it is built and deployed. The only map Studio had was the Product
page's (`project-product`, ADR-0056 §3): the Gears composition of a product --
its shell and micro-frontends, the gears picked and pulled in, the
infrastructure they need -- read from the product record and the components
catalogue. It answers "what does this Gears product consist of", and only
for a Gears product: both `project-product` and `components` are Studio-only,
so a Glasshouse project had no map, and ADR-0086's share (#1214) had no map to
copy.

The product owner's definition (2026-12-15) settles what the dependency map
is: a map **built from the project's own repositories and documentation**.
It shows what the project is, what it consists of (services, apps, libraries
and their dependencies) and how it is built and deployed (Dockerfiles, Helm
charts, pipelines, environments). It is not the catalogue's view and not tied
to Gears composition: it must work on any project, for instance a vendor's
product made of several existing repositories -- a monorepo of front ends
and back-end services, each with a Dockerfile and a chart.

## Decision Outcome

### 1. The dependency map is the `dependency-map` kit

A built-in kit in its own folder, `kits/dependency-map/` (`kit.json`, the
`studio-dependency-map` gear as the crate `dependency-map-kit` under
`backend/`, `dependency-map-mfe` under `mfe/`), as `kits/vendor-code` and
`kits/spec-graph` are:

- `editions: [studio, glasshouse]`, `levels: [project]`;
- a **base** kit, not opt-in: every project in both editions has its map;
- `requires: [project-git, project-specs]` -- the synced checkouts it reads
  are project-git's sync, and a project is reached as Project specs'
  documents gear answers (`ProjectReach`). It does **not** require
  `components`: the catalogue is not needed to draw a project's own
  repositories;
- one project tab, **Dependency map** (`/dependency-map`, order 22: after
  Artifacts, what the sync read, and before the IDE);
- two MCP tools, `dependency_map` and `dependency_map_node`, claimed by the
  gear (ADR-0071);
- two reads, both in `permissions.reads`, no writes:
  `GET /studio-dependency-map/v1/map?project_id=` and
  `GET /studio-dependency-map/v1/node?project_id=&id=`.

No slug is renamed, so no alias (studio-kits.md §3.15).

### 2. What the map holds (v1)

**Nodes**: each repository of the project; each *unit* -- a directory with a
package manifest (`package.json`, `Cargo.toml`, `go.mod`, `pyproject.toml`,
`setup.py`, `requirements.txt`, `pom.xml`, `build.gradle[.kts]`, `*.csproj`,
`*.fsproj`) or a Dockerfile -- as a `service` (built into an image, or
deployed by a chart or a compose file), an `app` (runs on its own: a binary,
a start script, a front end with its own build) or a `library`; each Helm
`chart`, CI `pipeline` (GitHub Actions, GitLab CI, Jenkins, Azure, CircleCI,
Bitbucket) and `compose` file. A root manifest that only lists a workspace's
members is the repository, not a unit.

**Edges** (`from` → `to`), each with what it was read from (`via`):

- `contains`: repository → each node found in it;
- `depends-on`: unit → unit whose package its manifest names (project-wide,
  across repositories) or whose path it gives; unit → unit whose image its
  Dockerfile builds `FROM`; a compose `depends_on` between two units; chart →
  chart it depends on (`file://`);
- `deployed-by`: unit → chart whose values name its image or whose name it
  bears (the same repository first, then any); unit → compose file that
  builds it; unit → pipeline that names its directory or Dockerfile (or, for
  a root Dockerfile, a pipeline that builds an image); chart → pipeline that
  names its directory.

**Per node**: its stack (language from the manifest, frameworks from its
dependencies, Docker, Helm, the pipeline's system), how it is built (its
manifests and Dockerfiles), how it is deployed (the charts, values, compose
and pipeline files of its deployers, a chart's pipelines included), the
environments those name (`values-<env>.yaml`, a job's `environment`), the
dependencies outside the project (counted, at most 30 named), and what else
the files say (build command, exposed ports, base images, a gear's manifest).

**Summary**: the first README's title and first paragraph, in the project's
source order, with the documents beside it (other READMEs, `ARCHITECTURE.md`,
`docs/index.md`, `docs/architecture.md`).

Deterministic: no model is asked, and the same files give the same map. An
assistant's summary may come later on top of it; it is not part of v1.

### 3. How it is read

On read, from each source's checkout at the commit the last sync marked,
through the kits' port (`studio-kit-ports` 0.2.0):
`ProjectSources::synced_tree` lists a source's files and the commit, and
`ProjectSources::synced_texts` reads the files the map needs at that commit
in one call (at most 240 per repository, the README and manifests first).
Both are provided methods that answer nothing, so a port written for 0.1.0
still builds. Bounds: 80 units and 40 charts, pipelines and compose files per
repository; a repository over them says `truncated`. A source not synced yet
is listed with `synced: false`. The map is kept per project while its
sources' synced commits are unchanged.

### 4. `project-product` keeps its composition overview and requires the map

The Product page's map is the configurator's picture of a Gears product
(ADR-0056 §3): it is drawn from the product record and the catalogue, and
adding a gear there changes the product. By the definition above it is not
the dependency map, so it stays `project-product`'s, unchanged: Studio
behaves as before. What leaves `project-product` is the dependency map's
place: its description no longer says "its map", and it requires
`dependency-map`, so every project with Product has its repositories' map.

Where the catalogue runs, it enriches the map rather than defining it: a unit
that declares itself a gear (`gear.toml`, `gear.gdl`) already says so on the
map; showing the catalogue's facts on a map node is a follow-up, done as a
read the Dependency map kit lists as enrichment (`requires_allowlist.txt`),
never as a requirement on `components`.

### 5. ADR-0086's share reads the map through the kit's public read

The map part of a share (#1214) copies `GET /studio-dependency-map/v1/map`
of the vendor's project, the read in this kit's `permissions.reads`, and is
offered only in projects where the kit is installed.

### 6. Glasshouse: every project has it, an existing product included

Glasshouse's Existing product (`vendor-code`, ADR-0073 Amendment 3) is a
project on an organization's existing repositories; the first thing a vendor
or a company needs there is to see what those repositories hold and how they
ship. The kit is read-only, needs nothing configured and costs one tree
listing per repository once the map is kept, so it is a base kit rather than
something each organization installs: the Existing product and the company's
work on vendor code get it by default, and `vendor-code` does not have to
require it.

## Consequences

- A Glasshouse project shows its dependency map; a Studio project shows it
  beside the Product page's composition overview.
- The kits' port grows two provided methods (0.1.1); the core fills them from
  the project checkout (`HubProjectSources`).
- The map reads only what a sync marked: a repository the sync has not read
  is listed, not guessed.
- Heuristics are explicit and tested (`kits/dependency-map/backend/src/
  scan_tests.rs`, `map_tests.rs`): a pipeline is linked by naming a path, a
  chart by naming an image; a project that does neither shows its parts
  without those edges rather than invented ones.

## More Information

- Kit: `kits/dependency-map/kit.json`; design: `docs/design/studio-kits.md`
  §3.18; Glasshouse: `docs/glasshouse-plan.md`, "Editions".
- Issues: #1220 (this kit), #1214 (ADR-0086's map part), #1212, #1197.
