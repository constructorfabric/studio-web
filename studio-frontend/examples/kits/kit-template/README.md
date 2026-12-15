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

## 2. Get the SDK

In a Studio checkout, after `npm ci` in `studio-frontend/`:

```bash
node <studio>/scripts/kit-sdk-pack.mjs --out sdk
```

This writes into `sdk/` the two tarballs, `constructor-studio-mfe-shared-<v>.tgz`
and `gears-frontx-frontx-template-shell-<v>.tgz`, and `kit-sdk.json`: the
kit API and the exact versions of the modules the shell provides at run time
(`shared`) and of the build packages (`build`).

## 3. Point `mfe/package.json` at it

```bash
node <studio>/scripts/kit-template-sync.mjs --sdk sdk/kit-sdk.json --dir .
```

It pins every module of `shared` and `build` to its exact version and names
the two tarballs by `file:../sdk/…`. With
`--tarballs https://…/` it names them by URL instead, for a release or a
registry that serves them. Commit `sdk/` (or use URLs): the publish workflow
runs `npm ci` and needs both tarballs.

Run it again with a newer SDK to move the kit to a newer Studio.

## 4. Build

```bash
cd mfe
npm install        # never --legacy-peer-deps: some packages need their peers
npx vite build     # writes mfe/dist/
```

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
a tile that names the module: run steps 2–5 again with the Studio's SDK.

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
