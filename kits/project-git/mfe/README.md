# activity-mfe — the Git collaboration kit's screens

The Git collaboration kit's screens, in the kit's own folder
(`kits/project-git/mfe`, issue #1201): it imports only the shell SDK's
packages and builds and tests with the shell SDK's helpers.

Project › Activity, carried over from the prototype (ADR-0069), the
project's Overview widgets, and Project › Artifacts: the `project-git` kit's
(Git collaboration, ADR-0071 step 5), a built-in kit (ADR-0068 §7) and, until
a platform administrator removes it, a base kit (ADR-0069 §4). Project ›
Timeline and the Overview's phase, the `project-lifecycle` kit's (ADR-0071 §6,
step 4), are that kit's own MFE's (`kits/project-lifecycle/mfe`).

Its entries, one realm each:

- `main` (`./lifecycle`): Project › Activity;
- `overview`, `overview_path`, `overview_languages`: the Overview's recent
  activity, path and languages, in the shell's Overview slots;
- `artifacts` (`./artifacts`): Project › Artifacts, carried out of the
  project frame (projects-mfe). Its extension keeps its id
  (`…constructor_studio.projects.sections.artifacts.v1`), its route
  `/projects/artifacts`, its order and its section `artifacts`;
- `sources_list`, `settings_repositories`, `overview_repositories`,
  `sources_watch`: the project frame's sources, carried out of projects-mfe
  (core-names-no-kit wave 8), each a contribution to an anchor the frame
  draws (see "The project's sources" below).

## Project › Activity

- `src/model/activity.ts` — the feed folded into what happened to one
  document on one day (a day's checks are one row), bots left out unless
  asked for, and the last week's summary.
- `src/api/ActivityApiService.ts` — the activity feed and open pull
  requests (`studio-artifact-ingest`). The feed comes a page at a time
  (`limit`, `cursor`, `next_cursor`).
- `src/screens/activity` (`ActivityRoot`) — the section. It reads pages
  until they cover the last week's summary, then older ones on "Show older";
  the Overview card asks for a page of five.

Activity needs nothing but its kit. Its entries and the Overview's widgets
share `src/init.ts`, an app with no slices.

## Project › Artifacts

What the project's repositories hold, as the artifact graph has it
(studio-artifact-ingest), with the project's own uploaded documents first;
the import's progress and the repositories that did not come through; Sync
repositories. A link straight to `/projects/artifacts`
mounts this entry alone, without the project frame, so everything the tab
needs is in this realm.

- `src/ArtifactsRoot.tsx` — the root: it sets the realm's scope
  (`src/scope.ts`, mfe-shared's `createProjectScope()`) from the host's
  project and organization, loads the sync engine's words (`useSyncTranslations`),
  reads the project, and draws the tab in `ProjectPage`.
- `src/artifactsInit.ts` — the entry's own app: its API services, and
  project-git-shared's `artifactSyncSlice` with its effects on the scope. With the organization in the scope, opening a
  project lists its syncs in flight under that organization too, so a
  platform administrator's syncs in another organization are found and
  followed, whichever realm asked for them.
- `src/screens/artifacts/` — the section on the grid, its columns and row
  menu, the line of a repository that did not come through
  (`repoImportText`, with the reason in the sync engine's words), and
  `useArtifacts` (the counts, the repositories, and the project's own
  documents where a kit shares them, mfe-shared `useSharedProjectDocuments`;
  the grid reads its pages through `readArtifactsPage`). Above the list the
  section draws the `project.files.content` anchor, which the Specs kit
  fills with its Upload documents and its share of the documents; this kit
  imports nothing of it. `SectionStates` and `PlaceholderSection` are copies
  of the frame's.
- `src/model/artifact.ts` — the rows: a graph node or a shared document,
  where it came from, whether it opens in the editor.
- A row opens through the shell (`context.artifact.open`), a toast through
  `shell.notification.show`.
- The manifest claims the frame's moments for the tab
  (`presentation.landing`: `first-import`, `uploads`): the project frame
  opens it when a project's first import starts on Overview, and from
  Sources' uploaded documents, without naming it.
- Dictionary: `screen.artifacts.main` (`src/screens/artifacts/i18n`,
  English, Russian and Arabic), with the frame's words its root needs
  (`section_artifacts`, `error_title`, `error_hint`). Why a sync did not come
  through is the sync engine's own dictionary, in project-git-shared.

## The project's sources

The project frame keeps the project's sources (its config) and Connect
source; what is known of each and syncing them is this kit's, in
`src/sources/`, one app for the four entries (`sourcesInit.ts`: the API
services and the repository sync on `sourcesScope`), each root set up by
`SourcesContribution`:

- `SourcesListRoot` → `project.sources.list`: the Sources table
  (`screens/SourcesTable`, `sourceColumns`, `SourceRowMenu`, the footer),
  read by `hooks/useSourcesLoad`. Other kits' columns and rows come from
  mfe-shared's `useSourceFacts` (the Specs kit's specs and uploaded files);
  this kit names none of them. "Changes" writes the config through mfe-shared
  `writeProjectSources` (`hooks/useShareSaves`).
- `RepositoriesRoot` → `project.settings.repositories`: Settings ›
  Repositories' list, each with its last sync and the row menu.
- `OverviewRepositoriesRoot` → `project.overview.repositories`: Overview's
  Repositories, with each source's last sync.
- `SourcesWatchRoot` → `project.frame`: the first import, and the sync of a
  source the sync has not seen (`hooks/useSourcesSync`); it opens the tab
  claiming `first-import` only from Overview.
- Dictionary: `screen.sources.main` (`src/sources/screens/i18n`, English,
  Russian and Arabic).
