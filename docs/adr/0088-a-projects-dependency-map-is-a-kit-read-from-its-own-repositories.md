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

## Amendment 1: how a real product is built, deployed and run (2026-12-15)

Run on a real product of three repositories (a front-end workspace, a .NET
backend, a Go service; GitLab CI with shared components, umbrella charts,
compose stacks), v1 told what the files are but not what the product is:
the workspace root showed as a library, the backend's one multi-target
Dockerfile as one service, test projects as apps, ambiguous names (`Api`
four times), a pipeline without the files it includes and none of the
shared CI components that actually build and deploy the apps, no
infrastructure, and no link between the repositories. The map now answers
the product owner's question ("what is this project, what is it made of,
how is it built and deployed") for such a product. Still deterministic.

**What changes in §2:**

- **Overview** (`overview`, beside `summary`): the project in a few lines:
  its repositories; what it is made of (counts and languages); what building
  it makes (`N × container image`, `static web bundle`, `.NET library`, ...);
  what builds and deploys it (pipelines, the shared CI definitions that
  deliver parts, charts, compose files); the environments, with the ones
  only deployed by hand; the infrastructure it runs on; the links between
  repositories. When the first README is short, the summary goes on with the
  first paragraph of prose of a design document
  (`docs|doc|documentation/**/{architecture,design,overview,index}.md`).
- **Per node**: `built_as` (what building it makes: a container image, its
  name when a Dockerfile target names it; a static web bundle and its tool;
  a private workspace package; a .NET executable or library; ...), `how`
  (sentences: built as, deployed by, environments and manual gates, needs)
  and `infrastructure` (what it needs, with what its project dependencies
  need). A unit's `description` comes from its own README or its manifest.
- **New nodes**, project-wide (`repo` empty): `ci-definition` -- a CI
  definition a pipeline takes from elsewhere (a GitLab CI component, another
  project's file, a template, a GitHub reusable workflow), its version and
  the inputs each pipeline gives it; `infrastructure` -- PostgreSQL, MySQL,
  MongoDB, Redis, Kafka, RabbitMQ, NATS, Elasticsearch, S3 / MinIO, SMTP,
  ... read from client packages, images (compose services, chart values and
  dependencies), `appsettings.json` connection strings and `.env` keys.
- **New edges**: `includes` (pipeline → `ci-definition`); `uses` (unit,
  chart or compose file → `infrastructure`); `deployed-by` also goes from a
  unit or chart to a `ci-definition` that delivers (by its name: build,
  deploy, publish, release, ...; not lint, test, scan, validate) and whose
  inputs name its directory, and from a unit to a compose file in another
  repository that runs its image.
- **Pipelines**: a root pipeline is read with the local files it includes
  (GitLab `include:` in every form, `spec:` headers, `!reference`, `<<:`
  merges); the included files are its parts, not pipelines of their own.
  Its facts give the stages, the job count, the includes, the pipelines it
  hands over to (`trigger:`); environments also come from stage names
  (`deploy-<env>`, `promote-<env>`) and include inputs (`environment:`),
  and jobs that run only `when: manual` mark their environments as by hand.
- **Units**: a pnpm / Turbo / Nx / Lerna workspace root is the repository
  (with facts on the workspace and its tasks); a .NET solution is a fact. A
  multi-target Dockerfile builds one image per final named stage; each
  target goes to the unit its build stage's `WORKDIR` is in, and the
  Dockerfile is no unit of its own. Test projects (`tests/`, `*.Tests`,
  `-e2e`, `Microsoft.NET.Test.Sdk`) are counted on the repository, not
  drawn. Two units of one name are named with their parent directory.
- **Compose**: `${VAR}` and `${VAR:-default}` are filled from the `.env`
  beside the file; a service is matched to a unit by its build target or
  context, or by the image it runs (also across repositories).
- **Charts**: a dependency used many times is one fact (`..., 24 times`); a
  unit is matched to the chart that names its image when the image ends with
  its name or its Dockerfile target.

**What changes in §3**: up to 400 files per repository; then up to three
more reads of the local files the pipelines include
(`map::included`). Truncation keeps the units that are built into an image
or run first; test directories are not read.

**Calls** (2026-12-16). What a front end calls at run time is read too:
the string literals of its endpoint, URL, API and client files and the
URLs of its `.env` (at most 80 files a front end, 240 a repository, read
after the rest), and the URLs in a service's `appsettings.json`, give the
APIs it calls by prefix (`/api/<name>`, `/<name>/api`). A unit serves the
prefixes its `Properties/launchSettings.json` launch URL, its OpenAPI
document's `servers` / `basePath` or its chart's ingress paths say. A
`calls` edge goes to the unit that says it serves the prefix (when several
do, not the one named for another API nobody serves -- a launch URL copied
from a sibling); failing that, to the one service whose name is the API's,
marked `inferred: true`. A prefix nothing in the project serves is a fact
on the caller. The overview's links between repositories count calls; its
environments are now per pipeline (each with its own manual gates) and per
chart, not merged across the project. A Dockerfile in a hidden directory
(`.devcontainer`, `.docker-compose`) builds a developer's environment and
is a fact on the repository, not a unit; a Go module is named by its last
path segment.

**The screen** shows the map as an architecture diagram first, the lists
second: a lane per repository (what runs, its libraries collapsed into one
box, what builds and deploys), a lane for the shared CI definitions and one
for the infrastructure; boxes shaped and coloured by kind and links drawn by
kind (an inferred call dashed), with a legend; pan, zoom and fit; filters
for the libraries, the deployers, the shared lanes and each kind of link. A
map of more than 250 links starts with only calls and dependencies drawn;
a selected part shows all of its links. Drawn by the MFE itself (SVG, a
lane-and-grid layout in `model/graph.ts`): no graph library is added.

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
