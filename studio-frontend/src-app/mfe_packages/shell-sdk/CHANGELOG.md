# Changelog: shell SDK

The packages a kit's micro-frontend takes from Studio, all at one version:
`@constructorfabric/studio-mfe-shared` (imported as
`@constructor-studio/mfe-shared`), `@constructorfabric/studio-shell-sdk`
(`@constructor-studio/shell-sdk`) and
`@constructorfabric/studio-frontx-template-shell`
(`@gears-frontx/frontx-template-shell`). Each version is published from the
tag `shell-sdk-v<version>`, which CI cuts when a merge to main raises
`version` in this package's `package.json`. Which part of the version a
change raises is the README's "Versions"; how a kit installs the SDK is
`docs/kits-in-their-own-repository.md` §2.

## [Unreleased]

A minor while the version is 0.x (README "Versions"): the threads pool of
`defineKitMfeProject` below is a change a kit's tests may break on; the rest
are additions. `version` is unchanged until a release is cut.

- `@constructor-studio/shell-sdk/testing` carries the checks every MFE's
  `init.test.ts` and `lifecycle.test.tsx` repeated: `frontxInitDouble` (a
  `@gears-frontx/react` double for `init.ts`), `expectMfeInit` (services
  registered and initialized before `build()`, the plugins in order with
  `authShared` last, `mfeApp` exported), `withFakeStudioMfeLifecycle`,
  `expectLifecycleApp` and `lifecycleContent` (what `renderContent` draws,
  without rendering). Test helpers only; nothing a bundle loads.
- `KitContentSlotName` names `organization.workspaces.content`, the anchor
  Organization › Workspaces draws above its list (its shell slot domain
  `…shell.slots.organization_workspaces_content.v1`). A kit contributes to it
  in its `mfe.json`, as to any slot; only a screen that draws the anchor
  needs the name.
- `authShared` adds `X-Studio-Client: portal` beside `X-Studio-Channel: ui`
  to a request to Studio's own origin, so the audit's trail names the client
  (ADR-0094 D8, a label only); the shell labels its own requests the same
  way. `@constructor-studio/mfe-shared` exports `STUDIO_CLIENT_HEADER`,
  `STUDIO_CLIENT_PORTAL`, `STUDIO_CHANNEL_HEADER` and `STUDIO_CHANNEL_UI`.
- **May break a kit's tests:** `defineKitMfeProject` (`/vitest`) runs a
  kit's tests in worker threads (`pool: 'threads'`), as the portal's own MFEs
  do. A test that calls `process.chdir()` (not available in a worker thread)
  or loads a native addon that is not thread-safe fails there; such a kit
  passes `{ test: { pool: 'forks' } }` as its `overrides`.

## [0.2.0]

This release raises the minor. `@constructor-studio/mfe-shared` no longer
exports code that belongs to a kit (`docs/design/core-names-no-kit.md`,
waves 6a and 6b), and two stage helpers take the stage's shape from their
caller. A kit built against 0.1.1 that imports any of these does not build
against 0.2.0 until it moves (below). The rest is additions.

What does not change: the shared-dependency contract (`CONTRACT_VERSION` 1,
the same modules, ranges and pinned versions) and the kit API (`kit_api` 1).
A bundle built against 0.1.1 still loads in a Studio built at 0.2.0: its
mfe-shared travels inside it, and the shell still publishes the editor's
frame address under the old id.

### Removed from `@constructor-studio/mfe-shared`

Moved, with the same names, into a package of the kit that owns them
(`kits/<slug>/shared`):

- **The project's builds model**, now `@constructor-studio/project-git-shared`:
  `BuildRun`, `BuildStatus`, `buildStatus`, `buildsOf`, `workflowsOf`,
  `mainBranch`, `latestFinished`, `buildDuration`, `buildsHeadline`,
  `ciReadFailures`, `BuildWorkflow`, `workflowFile`, `buildWorkflowOf`,
  `isBuildWorkflow`, `repoPathsOf`, `IdeBuild`, `BuildPlace`, `placeOf`,
  `placeLines`, `BUILD_REFUSALS`, `buildRefusalCode`, `buildRefusalText`,
  `ideBuildsOf`, `BUILD_STAGES`, `BuildStage`, `StageState`, `stageOf`,
  `buildStages`, `ideBuildDuration`, `statusTone`, `LOST_AFTER_MS`, `isLost`,
  `anyRunning`, `WHERE_WORD`, `FailureCause`, `failureCause`, `failureLine`,
  `productBuildsOf`, `BUILD_SCENARIOS`, `BuildScenario`, `openingScenario`
  and `stepToShow`. `BuildArtifactNode` stays.
- **The component type**, now `@constructor-studio/components-shared`:
  `COMPONENT_TYPES`, `ComponentTypeIcon`, `catalogueComponentType`,
  `isComponentType`, `registryComponentType` and `ComponentType`.
- **The model keys**, now `@constructor-studio/assistant-shared`:
  `LLM_API_BASE_URL`, `ModelKeysApiService`, `PROFILE_MODEL_KEYS_VIEW`,
  `isNoKeyRefusal`, `openProfileModelKeys`, `keyInUse`, `keyToSend`,
  `useModelKeys`, `ModelKey`, `ModelKeyList`, `ModelKeyScope`,
  `ModelKeyPicker` and `ModelKeyPickerProps`.

The documents and assembly clients moved the same way, to
`@constructor-studio/project-specs-shared` and
`@constructor-studio/project-product-shared`; no published mfe-shared
carried them.

Renamed: `STUDIO_SHARED_PROPERTY_SPACE_FRAME_URL` is
`STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL`, under a new id that names no kit
(`…constructor_studio.editor.session.frame_url.v1~`). The old id is
`STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY`: the shell still registers
it and publishes the address under both, so a bundle built before keeps
working.

### Removed from `@constructor-studio/mfe-shared/path`

Which stages a path has, their numbers and the tabs that hold them are the
kits' now: each kit declares its own, and the server sends them on every
stage.

- `STAGE_IDS`, `PRODUCT_STAGES` and `RELEASE_STAGES`: no list of Studio's
  stages. Read the server's stages (`stagesOf`).
- `STAGE_TAB_ROUTE`: find a stage's tab with `projectTabRoute`, or
  `useScreenAvailability().projectTab(stage.tab)`.
- `isStageId` and `stageNumber`: a stage's id is any string, and its number
  is on the stage (`PathStage.number`) or in its shape (`StageShape`).
- `stagesFromStatus` and `StatusPathStep`: a project status's `stages` are
  read with `stagesOf`.

### Changed

- `StageId` is `string`, no longer the union of the stages Studio knew.
- `stageOf(id, shape, state, cause, more?)` takes the stage's `StageShape`
  (`{number, tab, kit}`) second. It was `stageOf(id, state, cause, more?)`,
  which looked the shape up in a table this package no longer has.
- `stagesFromDelivery(steps, shapes)` takes the shapes by stage id, and
  leaves out a step whose stage it has no shape for.
- `ProjectPath` finds a stage's tab among the project tabs the shell
  publishes (`projectTabRoute`). A stage whose tab no project tab answers
  gets no navigation.
- `authShared` adds `X-Studio-Channel: ui` to a request to Studio's own
  origin, for Studio's audit (ADR-0092).

### Added to `@constructor-studio/mfe-shared`

- `projectTabRoute(tabs, name, key?)` and `ScreenAvailability.projectTab`:
  the route of the project tab a project's status names. `ShellTab.holds`
  and `ShellTab.landing` carry the names and the moments a kit claims for
  its tab (`presentation.holds`, `presentation.landing` in its `mfe.json`).
- `StageShape`, in `@constructor-studio/mfe-shared/path`.
- `STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL`,
  `STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY` and
  `isEditorFrameUrlProperty`.
- `KitContentSlotName` names `workspace.projects.content`.
- `KitContentSlot`'s `revision` (and `KitContentSlotProps`),
  `KIT_CONTENT_CHANGED_EVENT` and `useKitContentChanges`: a screen says that
  what it shows beside an anchor changed, and the contributions there read
  again.
- `KitContentSlot`'s `empty` and `KIT_CONTENT_SHOWN_EVENT`: the shell tells
  an anchor how many contributions show there, and the anchor draws the
  screen's own line where none does.
- `STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT`: the projects screens' Connect
  source overlay.
- `useSourceConnections`, `projectConnectionsParams`, `ConnectionsView` and
  `SourceProvider`.
- `useProjectConfig`, `projectConfigQuery` and `ProjectConfigState`.
- `createProjectScope`, `scopeSubscription`, `NO_PROJECT_SCOPE`,
  `ProjectScope`, `ProjectScopeHolder` and `ProjectScopeSource`.
- `IdempotencyKeyPlugin` and `IDEMPOTENCY_KEY_HEADER`: a POST that starts
  work carries a key, so a resend is the same intent.
- `useThemedRoot`, and `ScreenText.language`.
- The entries `@constructor-studio/mfe-shared/artifacts` (the artifact
  ingest client), `/artifacts/types`, `/artifacts/sync` (a repository's
  import and sync) and `/artifacts/read`.
- In the domain model's types, a finding's `recorded_at`, `severity` and
  `details`, and a pull request's `merged`.

### Added to `@constructor-studio/shell-sdk`

- `@constructor-studio/shell-sdk/ports`: the shell's ports a kit's shell
  module (`kits/<slug>/shell`) fills. `ShellPorts`, `ShellPortName`,
  `KitShell` and `KitShellContext`; the editor's frame channel
  (`EditorConnect`, `EditorConnection`, `EditorChannel`), the address its
  frame loads (`EditorUrl`) and a source's clone status
  (`EditorCloneProblem`, `EditorSourceClone`); and `editorCan`.
- `stubFrame` and `StubFrame` in `@constructor-studio/shell-sdk/testing`.

### Moving a kit to 0.2.0

1. Point the kit at it: `node scripts/kit-template-sync.mjs --dir <kit>
   --sdk https://github.com/constructorfabric/studio-web/releases/download/shell-sdk-v0.2.0/kit-sdk.json`,
   or raise the three aliases to `@0.2.0` by hand. The shared modules' pins
   do not move.
2. Import the builds model, the component type and the model keys from the
   package of the kit that owns them. In this repository a kit's MFE does so
   only when its `kit.json` requires that kit
   (`studio-frontend/src-app/app/kitImports.test.ts`). These packages are not
   published with the SDK, so a kit in its own repository has no package to
   take them from yet.
3. Give each stage the kit builds itself its shape: a `StageShape` passed to
   `stageOf`, and the shapes by stage id passed to `stagesFromDelivery`.
   Find a tab's route with `useScreenAvailability().projectTab(name)`, and
   claim in the tab's `mfe.json` (`presentation.holds`) any name a project's
   status gives it beyond its name in the model.
4. Rename `STUDIO_SHARED_PROPERTY_SPACE_FRAME_URL` to
   `STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL`. Where the kit reads the
   property of a frame it did not build, `isEditorFrameUrlProperty` accepts
   either id.

The kit API is still 1, so the kit's `studio` range in `kit.json` moves only
if it does not admit `kit-sdk.json`'s `studio_version`.

## [0.1.1]

The first version that publishes `@constructorfabric/studio-shell-sdk`
beside the other two: the shared-dependency contract, `kit.json`'s `studio`
range, `sharedExternals()`, `defineKitMfeProject()` and the test helpers
(#1155).

## [0.1.0]

`@constructorfabric/studio-mfe-shared` and
`@constructorfabric/studio-frontx-template-shell` only. The tag predates the
shell SDK package.
