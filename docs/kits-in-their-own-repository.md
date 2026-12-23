# Kits in their own repository

A kit can live in its own repository, and a running Studio can install and
load it with no Studio release. This is how the `glasshouse` edition's kits
are meant to ship. Umbrella issue: #1153.

This guide covers kits that bring screens (FrontX micro-frontends), a model
overlay, Inbox sources and project types. A kit's own backend code still has
to be built into Studio. #1158 tracks moving it out.

## Contents

1. [The repository](#1-the-repository)
2. [The SDK](#2-the-sdk)
3. [Build, pack, publish](#3-build-pack-publish)
4. [Put it on a shelf and install it](#4-put-it-on-a-shelf-and-install-it)
5. [Editions](#5-editions)
6. [What is checked, and when](#6-what-is-checked-and-when)
7. [Open](#7-open)
8. [A kit's backend: the ports by git tag](#8-a-kits-backend-the-ports-by-git-tag)

## 1. The repository

```text
my-kit/
├── kit.json            # the manifest (docs/design/studio-kits.md §3.9)
├── README.md
└── mfe/                # one FrontX micro-frontend package
    ├── package.json
    ├── mfe.json        # entries, extensions; presentation.kit = the slug
    ├── vite.config.ts  # Module Federation + frontxMfGts, shared deps external
    └── src/
```

`studio-frontend/examples/kits/hello-kit` is a working example of this layout.
Its `vite.config.ts` has the build every kit uses. `kits/vendor-code` has the
same layout inside this repository.

To start a new kit, copy `studio-frontend/examples/kits/kit-template`: one
project tab, a publish workflow, and a README with the steps below. It
installs a published SDK by version (§2). Point its `mfe/package.json` at
another SDK with
`node scripts/kit-template-sync.mjs --sdk <kit-sdk.json or its URL> --dir <kit> [--tarballs <dir or URL prefix>]`.

What `kit.json` says beyond a built-in kit's:

| Field | Meaning |
|---|---|
| `kit_api` | The kit API it was built for: `kit-sdk.json`'s `kit_api`. Absent means 1. Studio refuses a newer one. |
| `editions` | The editions it runs in, for a kit added to a shelf. Absent means every edition (§5). Ignored for a kit linked into Studio's build (§5). |
| `studio` | The Studio versions it was built for, a semver range in Cargo's syntax (`"^0.1"`, `">=0.1.0, <0.3.0"`). Absent means every version. A Studio outside it refuses the kit (`KIT_STUDIO_INCOMPATIBLE`, §6). |
| `mfe` | Leave it out. The pack writes it from what it packs. |

## 2. The SDK

The shell gives a kit's bundle its shared modules at run time: React, the
`@gears-frontx/*` runtime, react-query and redux. One instance of each, so
they are Module Federation singletons. The shell SDK's shared-dependency
contract lists them, with the versions the shell admits of each
(`studio-frontend/src-app/mfe_packages/shell-sdk/README.md`). A kit leaves
them external (`sharedExternals()` from `@constructor-studio/shell-sdk/vite`)
and pins them to the shell's versions. A bundle built outside a range is
refused when packed and when the shell loads it, with a message. Everything
else travels inside the bundle, including `@constructor-studio/mfe-shared`
and the ui-kit.

`node scripts/kit-sdk-pack.mjs --out <dir>` writes the SDK one Studio commit
offers. Run it after `npm ci` in `studio-frontend/`. It writes four files:

- `constructor-studio-mfe-shared-<v>.tgz`: hooks, page frames, grids, the
  host's shared properties and actions;
- `constructor-studio-shell-sdk-<v>.tgz`: the shared-dependency contract,
  the `studio` range, `sharedExternals()` for the build,
  `defineKitMfeProject()` for Vitest, and test helpers
  (`@constructor-studio/shell-sdk/testing`);
- `gears-frontx-frontx-template-shell-<v>.tgz`: the `frontxMfGts` build
  plugin, which writes `mfe-manifest.json`;
- `kit-sdk.json`: `kit_api`, `studio_version` and `studio_range` (the
  Studio it was packed from, and the range a kit built now names), the exact
  versions of the shared modules (`shared`) and their ranges
  (`shared_ranges`), and the build packages.

The kits in this repository (`kits/<slug>/mfe`) import only these packages,
by name. Nothing reaches into the portal's folder, so they build and test
the same way in a repository of their own. `scripts/shared-contract.test.mjs`
holds this.

A kit's `mfe/package.json` pins the shared modules to the versions in
`kit-sdk.json` and names the Studio packages in one of two ways.

**Published, by version (the default).** A tag `shell-sdk-v<version>` runs
`.github/workflows/shell-sdk-publish.yml`. CI cuts the tag: a merge to main
that raises `version` in `mfe_packages/shell-sdk/package.json` to one with no
tag yet is tagged by `.github/workflows/release-tags.yml`, which then runs
the publish. The publish packs the three packages with
`kit-sdk-pack.mjs --publish-as <version>` and publishes them to GitHub
Packages, and the release of the same name carries `kit-sdk.json` and the
tarballs. GitHub Packages takes an npm package only under its repository
owner's scope, so the packages are published as

| Published | Imported as |
|---|---|
| `@constructorfabric/studio-mfe-shared` | `@constructor-studio/mfe-shared` |
| `@constructorfabric/studio-shell-sdk` (from 0.1.1) | `@constructor-studio/shell-sdk` |
| `@constructorfabric/studio-frontx-template-shell` | `@gears-frontx/frontx-template-shell` |

and a kit names them by npm alias, so its sources import what the portal's
MFEs import:

```json
"@constructor-studio/mfe-shared": "npm:@constructorfabric/studio-mfe-shared@<version>"
```

All are published at the SDK's version, whatever the workspace packages'
own versions; a version is published once, so a fix is a new tag. Which
part to raise is the shell SDK's versioning policy (its README, "Versions"):
a major when a kit built against the previous one may break (a singleton on
a new line, an export removed), a minor for additions, a patch for fixes.
While the SDK is on 0.x each moves down one place: a break raises the minor
(0.1.1 to 0.2.0), an addition or a fix the patch. What each version changed
and how a kit moves to it is the SDK's `CHANGELOG.md`, beside its README. A
pre-release version goes to the `next` dist-tag. GitHub Packages asks for a
token even for a public package, so the kit's `mfe/.npmrc` reads one from
the environment:

```text
@constructorfabric:registry=https://npm.pkg.github.com
//npm.pkg.github.com/:_authToken=${NODE_AUTH_TOKEN}
```

Locally that is a personal access token with `read:packages`; in
`kit-publish.yml` the job's token (`packages: read`), or a `packages-token`
secret when that is refused. `kit-template-sync.mjs --sdk
https://github.com/constructorfabric/studio-web/releases/download/shell-sdk-v<version>/kit-sdk.json`
writes the aliases and the `.npmrc` lines.

**Unpublished, by file or URL.** `kit-sdk-pack.mjs --out <dir>` without
`--publish-as`, then `kit-template-sync.mjs --sdk <dir>/kit-sdk.json`: the
tarballs are named by `file:` path, or by URL with `--tarballs`. For a Studio
branch no release has.

## 3. Build, pack, publish

The kit repository calls the reusable workflow:

```yaml
# .github/workflows/publish.yml in the kit repository
on:
  push:
    tags: ['v*']
jobs:
  publish:
    permissions:
      contents: write
    uses: AndrejK666/studio-web/.github/workflows/kit-publish.yml@main
    with:
      kit-dir: .
```

The workflow runs three steps:

1. It builds `mfe/`: `npm ci && npm run build`, writing `mfe/dist`.
2. It packs `kit.json` and the bundle into the tree a shelf reads
   (`scripts/kit-pack.mjs`). Hidden files and HTML pages are left out, since
   the bundle route never serves them. The pack refuses a bundle with no
   `mfe-manifest.json` or `remoteEntry.js`, and a file over 16 MiB.
3. It commits that tree to the repository's `kit-dist` branch
   (`scripts/kit-publish.sh`). The commit names the source commit, and a tag
   `<slug>-v<version>` is added. Several kits can share one branch, each in
   its own `path`.

To do the same by hand:

```bash
(cd mfe && npm ci && npm run build)
node <studio>/scripts/kit-pack.mjs --kit . --out /tmp/my-kit --mfe my-kit=mfe/dist
bash <studio>/scripts/kit-publish.sh /tmp/my-kit
```

Built files never go into the kit's sources. Integrity comes from the commit
pin: a shelf serves exactly the commit it pinned. Archives or OCI artifacts
with signatures come later (#1159, #1009).

## 4. Put it on a shelf and install it

There are two shelves. Both read the kit through a connection, pin the newest
commit that touched the kit's directory on the ref, and keep the manifest.

| Shelf | Who adds | Route | Who is offered it |
|---|---|---|---|
| `organization` | an organization's kit administrators | `POST /studio-kits/v1/organization-shelf?organization_id=` | that organization |
| `platform` (#1156) | platform administrators, through a connection the platform root holds | `POST /studio-kits/v1/platform-shelf` | every organization |

The body is the same for both:
`{connection_id, repository, path, ref: "kit-dist", slug?}`.

A platform shelf kit is installed like any kit:

- as a base kit for every organization: `PUT /base-kits/{slug}`;
- by one organization: `PUT /organization-kits/{slug}`;
- in a project, if its `levels` allow it.

Its screens load without a portal rebuild. The shell's `runtimeKits.ts`
registers the bundle that `GET /mfe-manifests` lists. Files are read through
the platform's connection.

To move a kit to a new version, publish again and refresh the shelf
(`POST …/{slug}/refresh`). Then install again at the new pin. Until then an
installation keeps the commit it installed.

A platform shelf kit leaves the shelf only when it is no longer a base kit.
Organizations that installed it keep it at their version.

The MCP tools are `kits_platform_shelf` and
`kit_platform_shelf_preview|add|refresh|remove`.

### From configuration

A fresh installation can come up with its platform shelf kits, nobody
clicking. Name them in `STUDIO_KIT_PLATFORM_SOURCES` (Helm
`backend.kitPlatformSources`): a JSON array of the same body, plus `base`.

```json
[{"connection_id": "…", "repository": "acme/studio-kit-ops",
  "path": "", "ref": "kit-dist", "base": true}]
```

After start, in the background, Studio adds each source that is not on the
shelf yet. With `base: true` it also installs the kit as a base kit, unless
the root already records it. A kit already on the shelf is left alone: no
refresh, so moving it on stays a refresh by hand. The connection must be one
the platform root holds and shares.

A source that cannot be read yet is logged and tried again a few times. It
never stops the backend. A value that is not such an array stops the backend
at start. Unset or `[]` adds nothing.

A kit taken off the shelf by hand comes back at the next start while the
variable still names it.

## 5. Editions

A shelf kit's `editions` follow the deployment's edition
(`STUDIO_EDITION`, Helm `backend.kits.edition`; ADR-0079 §5).

- A kit whose editions do not include the deployment's edition is not added
  to a shelf and not installed (`KIT_NOT_IN_EDITION`).
- It is not listed in the catalogue.
- It shows no screens.
- A kit that names no editions runs in every edition.

A kit linked into Studio's build (a crate pinned to a tag, or a kit of this
repository) is a built-in kit, and an edition's file
(`studio-backend/editions/<edition>.json`, ADR-0079 Amendment 2) decides
whether it is part of the edition and on what level (`required`, `default`,
`optional`). Its own `editions` and `opt_in` are **deprecated**: still read,
so an older kit's `kit.json` loads, but not heeded, and the backend warns at
start naming the kit. Drop them from such a kit; to put it in an edition, add
its slug to that edition's file in a Studio release.

## 6. What is checked, and when

| When | What |
|---|---|
| pack | `kit.json` reads, and so does its `studio` range; bundle names, files and sizes; records `kit_shared`, the shared module versions each bundle was built against, and refuses one outside the shell SDK's contract |
| add / refresh | the manifest checks; the slug is not one the library or the platform shelf has (`KIT_SLUG_TAKEN`); the edition; `kit_api` ≤ Studio's `KIT_API`; `studio` reads as a range and admits this Studio's version (`KIT_STUDIO_INCOMPATIBLE`); claims (`KIT_MODEL_CONFLICT`) |
| install | levels, `requires`, the model overlay, the edition, the `studio` range |
| load | the shell's checks on a runtime package (docs/design/studio-kits.md §3.12), including `kit_shared` against the shell SDK's contract: a version outside a module's range is refused, and the tile names the module, the range and what the shell runs; and the `studio` range again: an installed kit it no longer admits (Studio was upgraded) stays installed, is not served, and its tile says which Studio it is built for (the backend at `mfe-manifests`, the shell from `kit_studio` in the bundle's `mfe-manifest.json`) |

A bundle built on SDK 0.1.x is older than a project tab's `holds` claim and
than the editor's frame property's id (`…editor.session.frame_url.v1~`).
The shell still registers and publishes the property's old id
(`…space.mfe.frame_url.v1~`), and reads a project tab whose frame entry
names it as holding the tab's kit slug, so an IDE built then keeps Open IDE
on the project's Overview. Nothing else is inferred: a tab of that age that
held a step or signal of the project's status (`findings`) claims it once it
is rebuilt with `holds`, and until then the step opens the tab the status
names. The kits in this repository are built with the shell, so only a kit
in its own repository can be that old.

## 7. Open

- The rest of #1155: a template repository (or `create-studio-kit`) that
  builds from the published packages only. The shell's context property ids
  and host actions travel in `mfe-shared` (`host/`); its GTS schemas are
  still read from the portal's package. The ui-kit is on npmjs already and
  travels inside a kit's bundle. The `studio` range in `kit.json` is done
  (§1, §6); the kit library does not show it yet.
- A kit whose backend runs beside Studio (#1158). Step 1 is done for
  Vendor code and Spec graph: each backend is a crate of its own
  (`kits/vendor-code/backend/`, `vendor-code-kit`;
  `kits/spec-graph/backend/`, `spec-graph-kit`) that names the core only
  through `studio-kit-ports` (ADR-0079, migration step 6). The ports are
  released by git tag, and studio-backend takes a kit crate from the kit's
  repository at a tag (§8). Still open: step 2, a kit gear running beside
  Studio (ADR-0077), and the screens of a kit linked that way (its MFE is
  not in the portal's build). Until then a kit's backend runs only at
  platform level, linked into Studio's own build.
- Signatures and install by digest (#1159).
- Kits found, bought and installed from a market rather than a repository
  you already know: proposed in
  [ADR-0095](adr/0095-a-kit-market-is-a-service-of-its-own-and-a-source-of-shelves.md)
  and [the kit market's design](design/kit-market.md). The market is a
  service of its own, and Studio reads it as one more source of the shelves
  above. Glasshouse's kits stay on the platform shelf from their private
  repository.

## 8. A kit's backend: the ports by git tag

A kit's gears are a crate that names Studio only through
`studio-kit-ports` (`studio-backend/crates/studio-kit-ports`). The crate is
not on a registry. Each release is a tag of this repository,
`studio-kit-ports-v<version>`, and a kit's repository depends on it by that
tag:

```toml
[dependencies]
studio-kit-ports = { git = "https://github.com/constructorfabric/studio-web", tag = "studio-kit-ports-v0.3.0" }
# The gears-rust versions the release pins (its CHANGELOG says which), exactly:
toolkit = { package = "cf-gears-toolkit", version = "=0.16.0" }
toolkit-security = { package = "cf-gears-toolkit-security", version = "=0.16.0" }
```

- **Versions.** Semver as Cargo reads 0.x: a change a kit has to adapt to
  raises the minor (`0.1` to `0.2`), an addition or a fix the patch. What
  each release changed is the crate's `CHANGELOG.md`.
- **Cutting one.** Raise `version` in the crate's `Cargo.toml` and move the
  CHANGELOG's `Unreleased` entries under `## [<version>]` in a PR. When it
  merges, `.github/workflows/release-tags.yml` cuts the tag
  `studio-kit-ports-v<version>` on the merge commit, unless it exists or the
  section's heading says `not yet tagged` (a version raised ahead of its
  release; dropping the mark in a later PR cuts it), and refuses a version
  with no CHANGELOG section. It then runs
  `.github/workflows/studio-kit-ports-release.yml`, which checks that the tag names
  the crate's version, tests the crate, builds a crate outside this
  repository against the tag, and makes a GitHub release with the
  CHANGELOG's section.
- **Which Studio.** The ports' version is not Studio's. A kit says which
  Studio versions it runs in with `studio` in its `kit.json` (§1): the
  Studio releases whose backend links the ports release it was built
  against.
- **Acting in a tenant.** From 0.3.0 a port that acts in an organization,
  workspace or project as Studio takes the core's proof that the caller
  reaches it, `studio_kit_ports::reach::Reached`, not an id (ADR-0079
  Amendment 3). A kit gets one from the core's check on the ClientHub
  (`reach::reach`, `reach::reach_organization_of`), from the kit-runtime
  port's `ProjectAccess::reach` on a route, or, in a background run, from
  `TaskContext::reach` (`reach::reach_for_run` for another tenant than the
  run's). It reads and writes there as the proof's `acting` context. A kit
  cannot make a proof itself: the core holds the one `Voucher` a process
  has. A kit's tests take that voucher once per test binary
  (`Voucher::take`) to make the proofs their fakes answer.

### Linking a kit's backend into Studio

Studio's backend is one Cargo workspace (`studio-backend/Cargo.toml`). The
core, `cf-studio-backend`, depends on no kit's crate; the assembly,
`studio-backend/assembly`, is the crate that builds the `studio-backend`
binary and links the kits. A kit's crate registers its `kit.json` beside
its gears, so Studio needs nothing of the kit but the crate:

```rust
inventory::submit! {
    studio_kit_ports::composition::LinkedKit { kit_json: include_str!("../../kit.json") }
}
```

Every kit's crate does this, the ones in Studio's tree too: the core
compiles no `kit.json` in, so a kit is a built-in kit exactly when the
assembly links its crate.

A Studio build takes a kit from its own repository with one dependency in
`studio-backend/assembly/Cargo.toml`, named `*-kit` and pinned to the kit's
release tag, and the patch, in the workspace's manifest, that makes the
kit's `studio-kit-ports` Studio's own (it is there, commented out, until
the first such kit):

```toml
# studio-backend/assembly/Cargo.toml
[dependencies]
partner-kit = { git = "https://github.com/<owner>/<repo>", tag = "partner-kit-v1.2.0" }

# studio-backend/Cargo.toml
[patch."https://github.com/constructorfabric/studio-web"]
studio-kit-ports = { path = "crates/studio-kit-ports" }
```

then `cargo update -p partner-kit` records the commit in `Cargo.lock`. The
assembly's `build.rs` links every `*-kit` dependency
(`assembly/build/kit_crates.rs`) and registers the order the kit library
lists them in: the order `Cargo.toml` names the kits in `kits/` by path,
whose `kit.json` it reads beside the crate, then a kit at a git tag, by
slug. The kit is then a built-in kit, and `vendor.studio.kits`
(`edition`, `enabled`, `disabled`) decides at start whether it runs. A kit
whose `studio` range does not admit the Studio it is built into does not
run. The build fetches the kit's repository, so CI and the docker build
(`Dockerfile.src`'s cargo-chef stages) need access to it.

A kit's crate in Studio's tree is a member of the workspace
(`package.workspace = "../../../studio-backend"`); `cargo test --workspace`
tests it with the test features its own dev-dependencies turn on. A kit's
crate at a git tag is a dependency, not a member: it is tested in its own
repository. What else still ties a kit in Studio's tree to it (its config
blocks in the core's profiles, its chart values, an edition that requires
it, the portal's build of its screens) is listed in
`docs/design/core-names-no-kit.md` §3 (wave 5).
