---
type: adr
status: proposed
date: 2026-12-16
---

# ADR-0089: A project's build is derived from its repositories: the plan is read, the build configuration is chosen

**ID**: `cpt-studio-adr-build-derived-from-repositories`

Status: **proposed** · Date: 2026-12-16 · Builds on ADR-0054 §7 (a build of the repository's own), ADR-0062 (a project's build and images are its own), ADR-0079 (the core knows no kit) and ADR-0088 (the dependency map)

Tests follow the same pattern: [ADR-0091](0091-testing-is-a-kit-and-tests-run-on-ci-or-in-studios-pods.md) derives a test plan and chooses `run_on` as this record does `build_on`.

## Context and Problem Statement

A project's Releases tab offered one way to set up a build without a
product description: "Build the repository's Dockerfile". Studio read the
Dockerfile, asked only what it could not tell, built it in the
environment's cluster and deployed it with the repository's chart, or with
Studio's own (`build_detect.rs`, ADR-0054 §7).

That works only when the repository has a Dockerfile, and only for the
first one it finds. A real product is several repositories, and most of
their deployable parts have no Dockerfile:

- a pnpm + Turbo workspace of four Vite micro-frontend apps that build to
  static bundles, no Dockerfile at all;
- a .NET repository with one multi-target root Dockerfile for about twenty
  images and a Helm umbrella chart;
- a Go service with a Dockerfile.

Setting such a product up meant somebody hand-writing a Dockerfile and an
overlay and committing them. The vendor's repository is often read-only to the
company, so the default must not need a commit.

The product owner (2026-12-16): "We must determine how to build the
application from an analysis of its repositories", and then: "First the
Build tab must make clear WHAT will be built and WHERE it goes. What to
build on and where to publish we decide later: that is the build
configuration."

## Decision Outcome

### 1. Two halves: the plan is derived, the build configuration is chosen

- **The build plan** is read from the project's repositories every time
  the Build tab asks: every deployable part, the recipe that builds it,
  the evidence, how sure the reading is, the toolchain, the steps in plain
  words, the output and what deploys it. It is never saved; the same files
  give the same plan.
- **The build configuration** is what the project's members choose:
  `build_on` (where builds run: an environment's cluster, or the
  repository's CI), `publish_to` (where images go: an environment's
  registry), and per-part overrides (leave a part out, build args, a health
  path for Studio's chart, an edit of a generated Dockerfile). Each slot may
  stay "not chosen yet": the plan is shown without any of it, with no
  environment, registry or builder configured.

The configuration is kept on the project, in the bindings row
(`cf.studio.environment.bindings.v1~`, `build_configuration`), apart from
the own build (`build`). A new reading of the repositories updates the
plan and keeps the choices; a choice about a part no longer found is kept
and reported (`stale_parts`), never applied to another part.

### 2. A part and its recipe

A part is a directory of one repository that building makes something
deployable from. Its id is stable across readings of the same files:
`<repository>:<path>` (`acme/storefront:apps/shop`,
`acme/platform:Dockerfile#api`).

| Recipe | When | Builds with |
|---|---|---|
| `dockerfile` | the repository has a Dockerfile for it | that Dockerfile; each final target of a multi-target Dockerfile (a named stage no other stage builds on, not `test`/`dev`/`lint`) is an image of its own with `target` |
| `static-web` | a Vite app (not `build.lib`), a Next.js static export, Create React App, a webpack app with `html-webpack-plugin`; no Dockerfile | a Dockerfile Studio generates (§3) |
| `dotnet-service` | a `Microsoft.NET.Sdk.Web` project, not a test project; no Dockerfile | a Dockerfile Studio generates: `dotnet publish` onto the ASP.NET runtime |
| `node-service`, `go-service`, `rust-service`, `python-service`, a .NET worker | found, no Dockerfile | nothing yet: `supported: false`, with the reason ("add a Dockerfile, or set the build by hand") |

**A Dockerfile the repository has always wins**: a part a Dockerfile
builds -- one in its folder, or one above it that names its folder or
project file -- gets no generated recipe.

**Evidence and confidence.** Every fact the plan rests on is listed with
the file it came from (`apps/shop/vite.config.ts: a Vite app`,
`package.json: packageManager pnpm@10.30.2`). Confidence is `high` when the
repository says everything outright (its Dockerfile; a pinned Node and
package manager), `medium` when one thing was assumed (no Node pin: the
active LTS), `low` when several were.

**Output and consumers.** A part makes a `container-image` or a
`static-bundle-image` (the bundle served by unprivileged nginx in an
image), named under the project's path; a published image is
`{registry}/{project}/{image}:sha-{commit12}`. What deploys it is read
from the same repository: the Helm chart whose values name its image (the
chart's key for it becomes the application, so `<app>.image.repository`
lines up), a compose file that builds or runs it, a CI pipeline that names
its folder. Without a chart, Studio's default chart runs it.

**Questions.** Studio asks only what it cannot tell: a build arg a
Dockerfile declares without a default and uses (required when the
Dockerfile refuses to build without it), a `VITE_*` / `NEXT_PUBLIC_*` /
`REACT_APP_*` key an `.env.example` lists without a value, an environment
variable a Vite config reads (`process.env.X`), and a .NET service's health
path when `Program.cs` maps none (`MapHealthChecks`). The answers are
overrides in the configuration; a required one left open is reported
(`open_questions`).

### 3. Generated Dockerfiles

`static-web`: Node from `.nvmrc` / `.node-version` (the app's folder, then
the root), else the floor of `engines.node`, else the active LTS; the
package manager and its version from `packageManager`, else the lockfile
(pnpm, npm, yarn classic or berry), through corepack; in a workspace the
whole repository is the context and the app is built with what it depends
on (`turbo run build --filter=<pkg>`, `nx run <pkg>:build`,
`pnpm --filter "<pkg>..." run build`, `npm run build --workspace=<dir>`,
`yarn workspace <pkg> run build`); the output folder from Vite's
`build.outDir` when it is a literal, else `dist` (`out` for a Next.js
export, `build` for Create React App). The package manager's store is a
BuildKit cache. An `.npmrc` naming a private registry is noted: the build
reads it anonymously, and reads `/run/secrets/npmrc` as its npm config when
the build is given the secret `npmrc` (ADR-0054 §7's `build_secrets`).
Other `build:*` scripts are named, not run. The runtime is
`nginxinc/nginx-unprivileged` (uid 101, port 8080, SPA fallback,
`/healthz`); no `COPY --chmod` (a mode on a copy also lands on the folders
it creates, which nginx's uid then cannot enter).

`dotnet-service`: the SDK and runtime of the project's target framework
(`net8.0` -> `8.0`, from the project or `Directory.Build.props`), the
repository as the context, `dotnet restore` and `dotnet publish` of the
project file with a NuGet cache, the ASP.NET runtime on port 8080 as uid
1654.

A generated Dockerfile is part of the build setup, not of the repository:
the plan shows it, a member may edit it (the edit is an override, marked
`edited`, and a new reading keeps it), and the own build carries it as
`OwnImage.generated` with its ignore file. The build Job writes it into its
work folder, outside every clone, and BuildKit reads it from there
(`--local dockerfile=<work>/generated/<app>`, the repository as
`--local context`; `build::prepare_own`). Nothing is committed. Its path
(`apps/shop/Dockerfile`) is where a pull request would put it: "Propose as
a pull request" is a later step for a repository the company may write to.

### 4. Several parts of one repository

An own build is made of components (ADR-0054 §7a), and a component without
a repository chart runs exactly one image on Studio's chart. Four apps of
one workspace are therefore four components of one repository, each a
release of its own. The rule "one component per repository" becomes "one
component per repository chart": two components may name the same
repository unless they deploy it with the same chart of its own. A
repository chart that deploys several images (the umbrella chart of a
multi-target Dockerfile) is one component with all of them.

### 5. Where the detection lives

In the core, beside the build it plans: `studio-environments`'
`build_recipe.rs`, pure functions over the files the service reads from
each source's checkout at its synced commit (never the provider; a source
not synced yet is a note). Not in the Dependency map kit, and not read
through it:

- the core knows no kit (ADR-0079), and the build tab must work where the
  map is not installed;
- the build needs more than the map says of a part: the exact Node and
  package-manager versions, the output folder, the workspace filter, the
  project file to publish, the Dockerfile's final targets as build targets;
- the overlap is small (manifest parsing, Dockerfile stages), and the map's
  heuristics are tuned for drawing, a build's for building.

When both want the same scanner, it moves into a pure crate both depend on
(as `studio-kit-ports` is), not into one of them.

### 6. API, MCP, screen

- `GET /studio-environments/v1/build-setup?project_id=`: the plan with the
  configuration laid on it, `stale_parts`, `open_questions`, the own build
  the included parts add up to, the image reference pattern. A member's
  read.
- `PUT /studio-environments/v1/build-setup/configuration?project_id=`: the
  whole configuration; each environment named is one the project sees;
  each part is one of the plan as it reads now. A member who may write the
  project's settings.
- MCP `build_setup` and `build_setup_configure` (gear
  `studio-environments`, claimed by the `delivery` kit).
- Releases › Build: the **Build plan** card, per repository and part (the
  recipe, built from, toolchain, steps, output, deployed by, evidence,
  questions, the generated Dockerfile to read and edit), then the **Build
  configuration** (Build on, Publish to, "Not chosen yet"); the existing
  Build setup card stays below it.

### 7. Not in this slice

- Starting a build from the configuration: `POST /builds` still builds the
  saved own build in the environment it is asked for. The Job already takes
  a generated Dockerfile (`OwnImage.generated`, §3), but nothing turns the
  configuration into the saved own build yet, and `build_on: ci` and
  `publish_to` are recorded, not acted on.
- Deploying what the plan builds: the deploy target is undecided; deploys
  are as before.
- "Propose as a pull request" for a generated Dockerfile.
- Generated recipes for Node, Go, Rust and Python services.

## Consequences

- A project with no Dockerfile shows what it would build and where it
  goes, and asks only what the files do not say.
- The plan costs one tree listing and at most 300 file reads per
  repository on each read of the Build tab; it is not cached yet.
- A configuration may outlive the parts it names: that is reported, and
  the member drops it.
- A builder image older than this change ignores `generated` and fails the
  build with "<path> is not in the repository": the builder goes by
  digest with the backend, so it is current wherever this backend runs.

## Traceability

- Code: `studio-backend/src/environments/build_recipe.rs` (tests and
  golden Dockerfiles in `build_recipe_tests.rs`,
  `testdata/build_recipe/`), `service.rs` (`build_setup`,
  `put_build_configuration`), `rest.rs`, `mcp.rs`, `build.rs`
  (`prepare_own`); `studio-frontend/.../releases-mfe/src/screens/releases/BuildPlan.tsx`,
  `model/build-plan.ts`.
- Design: `studio-backend/src/environments/README.md` ("A build derived
  from the repositories"); MCP: `docs/mcp.md` (Build).
