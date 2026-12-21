# @constructor-studio/mfe-shared

What more than one MFE of this repository needs, in one place: the host plumbing
(theme, language, the organization in scope), the studio-connector client, the
`studio-tasks` and `studio-events` clients with the run follower built on them,
the parser for the gears' RFC 7807 refusals, and a list's state in the address
(`lists/listState.ts`, the prototype's `list-state.ts`: search, filters, sort
and page under a per-list prefix, the shell's own query entry kept byte for
byte, and the list's part taken out when it leaves the screen).

**This is source, not a built package.** `exports` points at `src/index.ts` and
there is no `dist`: both consumers are bundlers (`moduleResolution: "bundler"`
for `tsc`, vite for the build), so each MFE compiles this code into its own
bundle. That is deliberate — a `dist` here would be one more thing that goes
stale between branches while `dev:all` rebuilds only the MFEs.

**One import is built output.** `tasks/StudioEventsApiService` takes
`SseAuthPlugin` from `@gears-frontx/frontx-template-shell`, which resolves to the
shell's `dist-lib`. After a change to `src/api/sse` or `SseAuthPlugin`, run
`npm run build:package`: `dev:all` does not rebuild it. This lasts until the
transport moves into FrontX.

**It does not touch MFE isolation.** Nothing here is added to any MFE's
`sharedDeps`, so nothing becomes a runtime singleton: every MFE realm keeps its
own compiled copy and its own instances, exactly as it already does with
`@gears-frontx/ui-kit`. What crosses a realm boundary is still only what goes
through `globalThis`: the QueryClient, which the framework hands over, and the
host session, which the shell publishes (`sharedAuthTransport`) under the key
its `dist-lib` exports, `SHARED_AUTH_SESSION_SYMBOL`.

**What belongs here:** code that is *byte-identical* in two or more MFEs. If one
MFE needs to diverge, move that piece back into it. Do not add a flag or an
option to the shared version — that is how this folder turns into a dumping
ground whose every change can break every MFE at once.

**Counts in translations.** FrontX's `t` fills `{param}` and picks no plural
form, so a count goes through `t.count(key, n)` from `createText`: it reads
`key_one`, `key_few` or `key_many` by the plural rule of the language in use,
with `{count}` filled. `_one` carries `{count}`, never a literal `1` — Russian
21 is "one" too. The language's own rule applies only to a language whose
dictionaries are translated, `TRANSLATED_LANGUAGES` in `screenText.ts` (en and
ru); any other reads its dictionary, an English copy today, by the English rule.
Add a language there once its dictionaries are translated, with its `_few`
forms. Without `_few` a dictionary's `_many` is read; English never has one, so a
locale missing `_few` does not fall through to English.

The build scripts skip this directory on purpose: `EXCLUDED_PACKAGES` in
`scripts/lib/mfe-tools.ts` holds the name `shared`, so `build:mfes` and
`dev:all` never mistake it for an MFE. `scripts/run-mfe-type-checks.mjs` does
pick it up, through the `type-check` script above.

## Lists on DataGrid (#1076)

Every list tab draws its rows with the kit's `DataGrid`, the way the project's
Specs tab does. `lists/grid/` holds what they share, imported from its own
entry, `@constructor-studio/mfe-shared/grid` (`src/grid.ts`): the package's
main entry stays free of the kit's DataGrid, so the shell and the MFEs without
a list do not load it (a test that re-imports the package per case would pay
for it every time). It carries CSS modules:
each MFE's build bundles them into its own stylesheet, as it does its own.

- **`ListGrid`**: the grid with the plugins every list has, in one place: text
  search (`search`, the placeholder; omit it for none), quick filters
  (`filters`, `filterTagGroup` and friends), header sort (`unsortable` lists
  the columns without one, `defaultOrder`), pages of `GRID_PAGE_LIMITS`
  (25, 50, 100), the list's own empty state (`empty`, a module-level
  component), state kept in memory, and every popup portalled into the
  screen's themed root. Extra plugins (row select, row click, a second main
  view) and bridges go in as children.
- **`useLocalGridLoad(rows, options)`**: a `load` over rows already in memory,
  for a list read whole: `search` names the texts the search box matches,
  `filter` keeps a row under the other filters, `compare` sorts by column id.
  Render its `reloadBridge` inside the grid; a new `rows` array is a reload, so
  memoize it. `shownRows` and `pageOfRows` are the same rules as pure functions.
  A list the server pages writes its own `load`, as Specs does; a list in
  memory that answers a tree's branches apart (Workspaces and their projects)
  writes its own too, with `useLocalGridReload(rows)` for the reload.
- **`createGridCells(name)`**: a context for what cells need beyond their row
  (callbacks, labels), so `columns` stays one array: the grid resets its
  column state on a new one.
- **Conventions**: column ids are snake_case (the kit throws otherwise); a
  name column is `NameCell` (an icon and a name that opens the row); a cell
  with nothing to show is `NoData`; `GridEmpty` says "nothing here yet" or
  "nothing matched", with `GridClearFilters` (empties the search and drops
  every filter) as its way back; a list that did not load is `GridFailed` with a retry;
  the line under a list is `GridFooter`.
- **Filters**: `TEXT_SEARCH_FILTER_KEY`, and `tagGroupChoice`, `listChoices`,
  `searchQuery` read what a stored filter holds, whatever shape it has.
- **Address**: a list that kept its search, one-choice filters and order in
  the address (`useListState` with a prefix) keeps them there with
  `GridAddress` (inside the grid: seeds it once from the address) and
  `writeGridAddress` (called from its `load`: writes what the grid asks for).
- **Theme**: `StudioMfeLifecycle` keeps `data-kit-theme` on the MFE's shadow
  host in step with the portal theme, and `anchorKitThemeOnShadowHost` lets
  the kit's light and dark palettes match it, so every node under the host
  takes the portal's tokens, whatever its screen root carries (#1075).
  `useThemedRoot` finds a popup's `container`: the screen's `[data-theme]`
  root, or else the shadow root's top element.

## Project tabs on one frame

Every project tab, whichever MFE draws it, draws itself in `ProjectPage`, from
its own entry `@constructor-studio/mfe-shared/page` (`src/page.ts`; CSS
modules, bundled by each MFE like the `grid` entry's). So the titles of
Overview, Tests, Product and the rest sit at the same place, in the same
type, over the same rule, and their bodies have the same padding.

- **`ProjectPage`**: the kit's `PageHeader` (an `h2` title on the Heading 1
  role) over a body padded `--space-6` that scrolls on its own while the
  header stays. `title` is the tab's name, as the tab bar says it, never the
  name of what the tab shows (Product's product id is a chip). `chips` sit
  beside the title: counts, states, a name. `actions` are the tab's buttons,
  at the end. `help` is what the tab is for, a click away behind a "?" next to
  the title, with `helpLabel` its accessible name: the paragraph a tab used to
  open with goes there, not into the body. `description` is one short line
  under the title, when a tab needs one. `busy` holds the title, chips and
  actions back while the tab's words load. `section` is `data-section` on the
  body, for a frame that holds several tabs.
- **States of the body**: `PageLoading` (Skeleton blocks in a `status`
  region; `label`, "Loading…", is said to a screen reader), `PageEmpty`
  (icon, title, note, actions), `PageError` (the message and a retry). A
  list's own states stay `GridEmpty`/`GridFailed` inside the grid.
- **The MFE's root** keeps its `data-theme` and fonts but no padding: it is
  `height: 100%`, and the frame pads. A tab that has not loaded its words yet
  renders `<ProjectPage title={null} busy><PageLoading /></ProjectPage>`, so
  the rule does not jump when the title arrives.

## Two kits' gears that the project frame reads too

The project frame (`projects-mfe`) and two kits' tabs read the same gears, so
their clients sit here, each on its own entry, and no package imports
another's:

- studio-artifact-ingest (`project-git`): `@constructor-studio/mfe-shared/artifacts`
  (`ArtifactIngestApiService`) and its DTOs, `…/artifacts/types`. The frame's
  Sources, Overview and import read and drive it; the kit's Artifacts tab
  reads it. What both read is `…/artifacts/read`: `repositoryNodesParams`
  (the project's repository nodes, one key for every realm) and
  `useArtifactCount` (the count, beside the sources the project's config
  lists).
- account-management's project config, `useProjectConfig` and
  `projectConfigQuery` (main entry, `project/`): one key per project, read by
  the frame's screens and by a tab that lists the project's sources.
- studio-documents (`project-specs`): `@constructor-studio/mfe-shared/documents`
  (`DocumentsApiService`), its DTOs `…/documents/types`, and the read of a
  project's documents, `…/documents/read` (`useProjectDocuments`, one cache
  entry for every realm, so an upload in one refreshes the others).

They are server state only: every realm's reads land in the one query cache
the host shares.

## Client engines a realm registers

Some of what those tabs share is not server state: a sync followed to its end,
a batch of files on its way up. Each such engine is a module here, on its own
entry, that every realm showing it registers in its own store. A Redux slice
here is not shared state: each realm's store, and its eventBus, is its own,
and a realm hears only what was asked in it. What every realm sees alike is
the server's (the gear's runs, the query cache) and the window's
(sessionStorage).

An engine follows the project the realm has open through a
**`ProjectScopeSource`** (main entry): `get()` answers
`{ projectId, organizationId }`, and `subscribe(listener)` says when that may
have changed. Without `subscribe`, the realm's store's changes are the
scope's, which is right for a realm that keeps its scope there (the project
frame's nav slice). A realm that learns its project from the host in its
root (`STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT`) makes a holder with
`createProjectScope()`, passes it to the engines in `init.ts`, and `set`s it
from the root, as the Specs kit's tab does (`kits/project-specs/mfe`,
`src/scope.ts` and `SpecsRoot`) and Git collaboration's Artifacts
(`kits/project-git/mfe`, `src/scope.ts` and `ArtifactsRoot`, with the
organization).

- **The artifact sync**, `@constructor-studio/mfe-shared/artifacts/sync`
  (studio-artifact-ingest's syncs, studio-tasks' runs): `artifactSyncSlice`
  (`artifacts/sync`) with `initArtifactSyncEffects(dispatch, app, scope)`,
  registered as `registerSlice(artifactSyncSlice, (dispatch) =>
  initArtifactSyncEffects(dispatch, app, scope))`; `useArtifactImport`,
  `useProjectImport`, `cancelRepoSync`, `retryRepoSync` for screens; and the
  model (`syncPlan`, `unsyncedSources`, `repoNodeOf`, a run's line in
  `repoImport`). Opening a project lists the gear's ingest runs in flight
  (home and the project's organization) and follows the project's, whichever
  realm asked for them, so a tab opened on its own shows a sync the frame
  started. Which syncs the tab has asked for is kept in sessionStorage
  (`attemptedInTab`, `requestedInTab`), which every realm of the window reads,
  so a first import is asked for once. Why a sync did not come through
  (`Refusal`) is in the engine's own words, a dictionary of its own
  (`src/artifacts/sync/i18n`, English, Russian and Arabic): a realm that
  shows a reason loads them once in its root (`useSyncTranslations()`) and
  reads them with `useSyncText()` and `syncReasonText(syncText, reason)`,
  as the frame's Sources and the kit's Artifacts do.
- The source-host connections a sync resolves a source against are the main
  entry's `useSourceConnections` (`connector/`).
- **Upload documents**, `@constructor-studio/mfe-shared/documents/upload`
  (studio-documents, `project-specs`'s gear; a stylesheet and a dictionary,
  `src/documents/upload/i18n`): `documentUploadSlice` (`documents/upload`)
  with `initDocumentUploadEffects(dispatch, app, scope)`, registered the same
  way; `UploadDocumentsButton` and `UploadPanel`, each given its tab's
  `section` (`sources`, `artifacts`, `specs`); `useUploadToasts()`, once in
  the realm's root; and `requestOpenArtifact`/`requestOpenDocument`, which
  open a row or an added document through the shell. The button and the
  panel draw nothing where `project-specs` is not installed
  (`useScreenAvailability().kit`). The panel empties when the scope opens
  another project.

  **Known residual:** an upload's files and progress are its realm's store's,
  so they show only in the realm that started it, and its toasts are that
  realm's eventBus's. What it added reaches every realm: the effects
  invalidate the shared documents read (`…/documents/read`), so another
  realm's lists show the new documents.

## Hand-offs between realms

A screen that opens another tab with something to show there cannot dispatch
to that tab's store or emit on its eventBus: the tab may be another realm,
mounted only when it opens. The hand-off goes through the one thing every
realm shares, the host's query cache, under a key of its own that no
endpoint uses; the tab reads it once on mount and removes it.

- **A source's specs**, `@constructor-studio/mfe-shared/documents/specs-handoff`:
  the frame's Sources' "Open specs" calls `handOffSourceSpecs(cache,
  projectId, fullPath)` and opens Specs, the Specs kit's tab, with
  `openScreen` (the shell's `screen.open`); the Specs list seeds its search and filter from
  `useSpecsHandoff(projectId)` (`{ source }`) over what its realm kept. The
  key is `['studio-documents', 'specs-handoff', projectId]`
  (`specsHandoffKey`); `takeSpecsHandoff` reads it outside React. An entry
  nobody takes is dropped by the cache's garbage collection, as any entry
  without an observer.

## The project path

One project path, from its sources to its running product, is drawn the same
on Overview, Product and Releases: `ProjectPath` from its own entry,
`@constructor-studio/mfe-shared/path` (`src/path.ts`; a stylesheet and a
dictionary the main entry need not carry). The stages are the server's
(studio-backend `project_path.rs`): `GET /studio-organizations/v1/project-status`
answers all nine in `stages`, `GET /studio-environments/v1/project-path` stages
5-9. A stage's number is its place on the whole path, so Product is 5 on every
tab; `only` picks the stages a screen shows.

- A chip's colour is its state (`done`, `current`, `blocked`, `todo`,
  `running`, `failed`, `unknown`) over the portal's tokens; the focus — the
  first stage neither done nor unknown — is outlined.
- Its cause shows on hover and in the line under the strip, with the action
  that moves it on (worded by its `kind` in the dictionary, the server's label
  otherwise).
- A click opens the tab that holds the evidence through `openScreen`, where
  that screen and its kit are here; `onSelect` keeps a stage on its own screen
  (Releases' stage panels — then `tabIdPrefix`/`panelId` make the chips its
  tabs — and Product's save), `onAction` acts on a stage's action there.
- Its words are in `src/path/i18n/{en,ru}.json`, counts through `t.count`.
- A server before `stages` answered only its own steps: `stagesFromStatus`
  and `stagesFromDelivery` say those as stages by the same rules, and
  `joinStages` puts them in path order with the focus marked.

## How a product is assembled

The Project product kit's Product page (its assembly panel) and the Gears
matcher kit's screens (Gear match and Organization › Gears matcher) read and
write the same studio-product routes
(ADR-0072, ADR-0074), so their client sits here, on its own entry:
`@constructor-studio/mfe-shared/assembly` (`AssemblyApiService`: a project's
strategy and the organization's default, and the gear matches, with their
decisions and answers) and its DTOs, `…/assembly/types`. Neither kit's MFE
imports the other's. Each realm registers the service itself; the reads land
in the one query cache the host shares. What each kit draws from them (the
proposals, the report's grids) stays its own.

## The Inbox count

A screen that reads the person's open Inbox (`GET /studio-user/v1/me/inbox`)
calls `reportInboxCount(bridge, total)` after each read (`null` when it
failed), and declares `STUDIO_ACTION_INBOX_COUNT` in its entry's
`domainActions`. The top bar shows that count and does not read the Inbox
itself while such a screen is open (#1077): the server reads every source to
answer, and the bar's read and the screen's used to go out together.

## Remembered choices

`useHostPreference('mfe.<name>')` reads and changes one of the person's UI
choices in `/me/ui-preferences` (the Kits screen's table or tiles). The shell
publishes the `mfe.` keys (`STUDIO_SHARED_PROPERTY_UI_PREFERENCES`) and writes
one when asked (`STUDIO_ACTION_PREFERENCE_SET`), so its store stays the
record's only writer. Declare both in the entry's `mfe.json`.
