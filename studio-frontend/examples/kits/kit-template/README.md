# kit-template

A starting point for a Studio kit in its own repository (#1155): one project
tab, **My kit**, built as a FrontX micro-frontend, packed and published by
the reusable workflow, installed from a shelf. The full guide is
`docs/kits-in-their-own-repository.md` in the Studio repository.

This directory is not part of the portal's build: no workspace, no
`build:mfes`, no portal test reads it. Copy it out.

## What is in it

| File | What |
|---|---|
| `kit.json` | The manifest: slug, version, levels, `kit_api`, `studio`, `editions` |
| `mfe/package.json` | The screens' package, pinned to one Studio SDK |
| `mfe/.npmrc` | Where the SDK's scope is installed from (GitHub Packages), and its token |
| `mfe/mfe.json` | The FrontX manifest: one Module Federation entry, one screen extension (level `project`, route `/my-kit`, kit `my-kit`) |
| `mfe/vite.config.ts` | The Module Federation build every Studio MFE uses, into `mfe/dist/` |
| `mfe/src/` | The screen |
| `.github/workflows/publish.yml` | Publishes the kit on every tag `v*` |

### `kit.json`

- `slug`: the kit's name in Studio, lowercase. It must match
  `presentation.kit` in `mfe/mfe.json`, and nobody else's kit may have it.
- `kit_api`: the kit API the kit is built for, `kit-sdk.json`'s `kit_api`.
  Studio refuses a kit whose `kit_api` is newer than its own.
- `studio`: the Studio versions the kit is built for, a semver range in
  Cargo's syntax (`"^0.1"`, `">=0.1.0, <0.3.0"`). A Studio outside it does
  not add the kit to a shelf, does not install it and shows none of its
  screens (`KIT_STUDIO_INCOMPATIBLE`). Leave it out to run in every Studio.
- `editions`: the Studio editions the kit runs in (ADR-0079 §5). A
  deployment runs one edition (`STUDIO_EDITION`), `studio` or `glasshouse`.
  A kit whose list does not name it is not added to a shelf there, not
  installed, not listed in the catalogue, and shows no screens
  (`KIT_NOT_IN_EDITION`). Leave the field out to run in every edition. The
  template names both.
- `levels`: where the kit can be installed: `organization`, `project`.
- `mfe`: leave it out. The pack writes it from what it packs, together with
  `kit_shared`, the versions of the shell's shared modules the bundle was
  built against.

## 1. Copy it

```bash
cp -r <studio>/studio-frontend/examples/kits/kit-template my-kit
cd my-kit && git init
```

Then rename:

- `kit.json`: `slug`, `name`, `description`, `publisher`;
- `mfe/mfe.json`: `presentation.kit` (the slug), `presentation.route`, and
  `acme.my_kit` in every GTS id (`<vendor>.<package>`, lowercase with `_`);
- `mfe/vite.config.ts`: the federation `name`, a JavaScript identifier;
- `mfe/package.json`: `name`.

## 2. The SDK

The template installs the shell SDK from GitHub Packages, by version: two
packages that `.github/workflows/shell-sdk-publish.yml` in the Studio
repository publishes on every tag `shell-sdk-v<version>`, named in
`mfe/package.json` by npm alias under the names the sources import:

```json
"@constructor-studio/mfe-shared": "npm:@constructorfabric/studio-mfe-shared@0.1.0",
"@gears-frontx/frontx-template-shell": "npm:@constructorfabric/studio-frontx-template-shell@0.1.0"
```

GitHub Packages takes an npm package only under its repository owner's
scope, hence `@constructorfabric/…`; the alias keeps the import paths the
portal's own MFEs use. Everything else (React, `@gears-frontx/*`, the
ui-kit) comes from npmjs.

GitHub Packages asks for a token even for a public package.
`mfe/.npmrc` points the scope at it and reads the token from
`NODE_AUTH_TOKEN`:

```text
@constructorfabric:registry=https://npm.pkg.github.com
//npm.pkg.github.com/:_authToken=${NODE_AUTH_TOKEN}
```

Locally, export a personal access token with `read:packages`
(`export NODE_AUTH_TOKEN=…`); never write the token into `.npmrc`. The
publish workflow passes the job's own token (`packages: read`); when that is
refused, pass a `packages-token` secret to `kit-publish.yml`.

## 3. Move to another Studio

Each SDK release (`shell-sdk-v<version>` on the Studio repository) carries
`kit-sdk.json`: the kit API and the exact versions of the modules the shell
provides at run time (`shared`), of the build packages (`build`), and the
two aliases. Point `mfe/package.json` at it:

```bash
node <studio>/scripts/kit-template-sync.mjs --dir . \
  --sdk https://github.com/constructorfabric/studio-web/releases/download/shell-sdk-v<version>/kit-sdk.json
```

It pins every module of `shared` and `build` to its exact version, names the
two Studio packages by their aliases at the SDK's version, and adds the
registry lines to `mfe/.npmrc` if they are missing. Set `kit_api` in
`kit.json` to `kit-sdk.json`'s.

Without a published SDK (a Studio branch, say), pack one from a Studio
checkout after `npm ci` in `studio-frontend/` and name the tarballs by file:

```bash
node <studio>/scripts/kit-sdk-pack.mjs --out sdk
node <studio>/scripts/kit-template-sync.mjs --sdk sdk/kit-sdk.json --dir .
```

Commit `sdk/` then: the publish workflow runs `npm ci` and needs both
tarballs.

## 4. Build

```bash
cd mfe
export NODE_AUTH_TOKEN=…   # read:packages; see 2. The SDK
npm install        # never --legacy-peer-deps: some packages need their peers
npx vite build     # writes mfe/dist/
```

The token is needed only while npm fetches the two Studio packages from
GitHub Packages. With tarballs named by file (3.), `npm install` takes
nothing from there; an unset `NODE_AUTH_TOKEN` leaves `.npmrc` readable
either way.

Commit `mfe/package-lock.json`. `mfe/dist/` stays out of the sources.

## 5. Publish

Push a tag `v<version>`: `.github/workflows/publish.yml` calls Studio's
`kit-publish.yml`, which builds `mfe/`, packs `kit.json` and the bundle
under the slug (`mfe/<slug>/`) and commits the result to the `kit-dist`
branch, tagged `<slug>-v<version>`.

By hand:

```bash
node <studio>/scripts/kit-pack.mjs --kit . --out /tmp/my-kit --mfe my-kit=mfe/dist
bash <studio>/scripts/kit-publish.sh /tmp/my-kit
```

## 6. Add it to a shelf

Point a shelf at the `kit-dist` branch, through a connection that reads the
repository:

```text
POST /studio-kits/v1/organization-shelf?organization_id=<org>   # one organization
POST /studio-kits/v1/platform-shelf                             # every organization
{"connection_id": "…", "repository": "<owner>/my-kit", "path": ".", "ref": "kit-dist"}
```

Then install it (Organization › Kits, or a project's Kits tab). The tab
**My kit** appears without a portal rebuild. A bundle built against another
major (for 0.x, another minor) of a module the shell shares is refused with
a tile that names the module: run steps 3–5 again with the Studio's SDK.

## A backend for the kit

The template has screens only. A kit whose gears run in Studio's backend
puts them in a Rust crate beside `kit.json` (`backend/`, as
`kits/vendor-code/backend` and `kits/spec-graph/backend` in the Studio
repository) that depends on the kits' ports by a git tag of the Studio
repository and on nothing else of Studio:

```toml
[dependencies]
studio-kit-ports = { git = "https://github.com/constructorfabric/studio-web", tag = "studio-kit-ports-v0.1.0" }
toolkit = { package = "cf-gears-toolkit", version = "=0.16.0" }
```

Pin the gears-rust crates at the exact versions the ports release names (its
`CHANGELOG.md`), and set `studio` in `kit.json` to the Studio versions that
link that release. Such a gear still runs only at platform level, built into
Studio (`docs/kits-in-their-own-repository.md` §8).
