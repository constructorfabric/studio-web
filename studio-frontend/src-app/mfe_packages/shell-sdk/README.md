# @constructor-studio/shell-sdk

What a kit's micro-frontend takes from the Studio shell besides
`@constructor-studio/mfe-shared` (#1155). Published on a tag
`shell-sdk-v<version>` as `@constructorfabric/studio-shell-sdk` on GitHub
Packages, beside `@constructorfabric/studio-mfe-shared` and
`@constructorfabric/studio-frontx-template-shell`, all three at the same
version. A kit names each by npm alias under its name here
(`docs/kits-in-their-own-repository.md` §2).

The kits in this repository (`kits/<slug>/mfe`) take it by the same name,
through the workspace. They import nothing else from the portal's folder, so
they build the same way they would in a repository of their own.

Plain JavaScript with type declarations, so a Node script, a Vite config and
the shell's bundle all import it with no build step.

## What is in it

| Import | What |
|---|---|
| `@constructor-studio/shell-sdk` | The shared-dependency contract (`SHARED_SINGLETONS`, `SHARED_MODULES`, `satisfies`, `sharedMismatches`) and `kit.json`'s `studio` range (`parseStudioRange`, `studioRangeAdmits`, `defaultStudioRange`) |
| `@constructor-studio/shell-sdk/ports` | The shell's ports a kit's shell module (`kits/<slug>/shell`) fills: `ShellPorts`, `KitShell`, the editor's frame channel (`EditorConnection`, `EditorChannel`), the address its frame loads (`EditorUrl`), and `editorCan` |
| `@constructor-studio/shell-sdk/vite` | `sharedExternals()`: the modules a bundle leaves external |
| `@constructor-studio/shell-sdk/vitest` | `defineKitMfeProject(rootDir)`: the Vitest project of a kit's MFE |
| `@constructor-studio/shell-sdk/testing` | `stubResizeObserver`, `createMfeBridgeFixture`, `mfeContextValue`, `stubFrame`, and the init/lifecycle checks every MFE shares: `frontxInitDouble`, `expectMfeInit`, `withFakeStudioMfeLifecycle`, `expectLifecycleApp`, `lifecycleContent` |

The runtime a screen uses (data hooks, page frames, grids, the host's shared
properties and actions, i18n, the API services) is
`@constructor-studio/mfe-shared`. The ui-kit (`@gears-frontx/ui-kit`) is on
npmjs.

## The shared-dependency contract

The shell gives a kit's bundle one instance of each of these modules at run
time. A bundle leaves them external and never bundles them:

| Module | Range |
|---|---|
| `react`, `react-dom` | `>=19.0.0 <20.0.0` |
| `@gears-frontx/react`, `@gears-frontx/framework`, `@gears-frontx/state`, `@gears-frontx/i18n` | `>=0.2.0-0 <0.3.0` |
| `@gears-frontx/mfes`, `@gears-frontx/routing`, `@gears-frontx/gts-plugin` | `>=0.4.0 <0.5.0` |
| `@gears-frontx/api` | `>=0.3.0 <0.4.0` |
| `@tanstack/react-query` | `>=5.0.0 <6.0.0` |
| `@reduxjs/toolkit` | `>=2.0.0 <3.0.0` |
| `react-redux` | `>=9.0.0 <10.0.0` |

`contract.js` is the source of this table. Each range covers one line of
compatible versions: a major, or a minor for 0.x. A pre-release counts by its
precedence. `<0.3.0` also leaves out 0.3.0's own pre-releases.

It is held in four places:

- **The kit's build.** `sharedExternals()` goes in `rollupOptions.external`,
  and Module Federation's own `shared` stays `{}`. The kit pins each module
  to the version in `kit-sdk.json`'s `shared` (`kit-template-sync.mjs` does
  this).
- **The pack.** `scripts/kit-pack.mjs` records `kit_shared`, the versions each
  bundle was built against, and refuses a bundle outside a range.
- **The shell, at load.** `src-app/app/mfe/kitShared.ts` refuses a runtime
  package whose `kit_shared` falls outside a range. The tile names the module,
  its version, the range and the version the shell runs. The page does not
  go blank.
- **This repository's build.** `scripts/shared-contract.test.mjs` checks four
  things. The shell is built inside every range. Every MFE package (portal,
  kits, examples) pins versions inside them. Every Module Federation build
  leaves exactly these modules external. A kit's MFE reaches nothing in the
  portal's folder.

## `kit.json`'s `studio`

`studio` is the range of Studio versions the kit is built for, in Cargo's
syntax (`"^0.1"`, `">=0.1.0, <0.3.0"`). The backend checks it against its own
version (`kit_registry/manifest.rs`) and refuses a kit outside the range with
`KIT_STUDIO_INCOMPATIBLE`. `studio-range.js` reads the range the same way.
`kit-pack.mjs` uses it to refuse a range that does not parse, and
`kit-template-sync.mjs` uses it to write the SDK's `studio_range`
(`^<major>.<minor>` of the Studio the SDK was packed from) into a `kit.json`
that has none.

## Versions

The three SDK packages share one version: `version` in this package.json,
released as the tag `shell-sdk-v<major>.<minor>.<patch>`. Raise it in a PR;
when the PR merges, `.github/workflows/release-tags.yml` tags the merge
commit if that version has no tag yet and runs
`.github/workflows/shell-sdk-publish.yml` with it, so no one pushes the tag by
hand. It is semver on what a kit built against the SDK may assume:

- **Major.** A kit built against the previous version may break. This
  happens when a singleton moves to another line (React 20, `@gears-frontx/mfes`
  0.5) or is added or removed, when an export of `mfe-shared` or of this
  package is removed or changed incompatibly, or when the backend's `KIT_API`
  is raised in a way an older kit breaks on.
- **Minor.** Additions only: a new export, a new helper, or a wider range on
  the same line.
- **Patch.** Fixes that change no surface.

While the version is 0.x, as it is now, each rule moves down one place, as
npm's caret and Cargo read 0.x: a change a kit may break on raises the minor
(0.1.1 to 0.2.0), and an addition or a fix raises the patch.

What each version changed, and how a kit moves to it, is
[CHANGELOG.md](CHANGELOG.md), beside this README. A PR that raises the
version adds its section there.

Each SDK version comes from one Studio commit. Its `kit-sdk.json` names that
Studio's `studio_version` and `kit_api`, and a kit built against it names
`studio_range` in its `kit.json`. A Studio release whose shell changes the
contract publishes a new major of the SDK (a new minor while 0.x). A kit
moves to that version and widens or moves its `studio` range in the same
change.
