# document-types-mfe — the Specs kit's screens

The Specs kit's MFE, in the kit's own folder (`kits/project-specs/mfe`,
issue #1201): it imports only the shell SDK's packages and builds and tests
with the shell SDK's helpers. Two entries, one realm each:

- `main` (`./lifecycle`): Workspace › Document types;
- `specs` (`./specs`): Project › Specs, carried out of the project frame
  (projects-mfe). Its extension keeps its id
  (`…constructor_studio.projects.sections.specs.v1`), its route
  `/projects/specs` and its section `specs`.

## Workspace › Document types

Templates, section checklists and rules for the documents of every project in
a workspace. Carried over from the prototype (ADR-0069 §5) into the built-in
kit `project-specs` (ADR-0068 §7).

- `src/model/doc-types.ts` — the editor's form as pure functions, lifted out
  of the prototype's `TypesView` (documents.tsx), with tests.
- `src/api/DocumentTypesApiService.ts` — `studio-documents` workspace types
  (list, save as the workspace's own) and the `studio-spec-quality`
  analyser's accepted type keys.
- `src/screens/document-types/DocumentTypesScreen.tsx` — the list and the
  editor.

## Project › Specs

The project's specifications, their types and their quality (Check), the
automatic pipeline, and Upload documents. A link straight to
`/projects/specs` mounts this entry alone, without the project frame, so
everything the tab needs is in this realm.

- `src/SpecsRoot.tsx` — the root: it sets the realm's scope
  (`src/scope.ts`, mfe-shared's `createProjectScope()`) from the host's
  project and organization, says how a check and an upload went
  (`useSpecsCheckToasts`, the kit's shared `useUploadToasts`), reads the
  project's name, and draws the tab in `ProjectPage` with its header actions.
- `src/init.ts` — registers the Specs slices (`specsScope`, `specsFilter`,
  `typeDecision`, `specsCheck`) and the kit's shared `documentUploadSlice`
  (`@constructor-studio/project-specs-shared/documents/upload`), the
  upload's effects on the scope. The Specs slices start over when the scope
  opens another project (`effects/specsScopeEffects.ts`), as they did on the
  frame's `openProject`; the root draws the list only once they have.
- `src/screens/specs/` — the section, its table and columns, the type cell,
  Confirm and Check, the pipeline strip; `PlaceholderSection` is a copy of
  the frame's.
- `src/shared/useSpecsLoad.tsx` — the table's `load` over `spec-rows`.
- What the tab asks of other realms goes through the shell: a spec opens
  through `context.artifact.open`, a toast through `shell.notification.show`,
  and an empty list's Connect source opens the frame's overlay with
  `openOverlay` (mfe-shared's `STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT`).
- Sources' Upload documents: the entry `./sourcesUploads`, a contribution to
  the frame's `project.sources.content` anchor (the button, the panel of the
  files picked and their toasts), on this realm's project scope. It also
  publishes the kit's column of the Sources list (`usePublishSpecsFacts`,
  mfe-shared `usePublishSourceFacts`): the specs per source, keyed by the
  source's path (`repo_full_path` of `specs-per-source`), their sum, and the
  uploaded files' row. "Open specs" leaves the source in the shared query
  cache (`handOffSource`) and opens the tab that claims the `source` moment
  (`presentation.landing`, this one); the list seeds its search and filter
  from it (`useSourceHandoff`). Dictionary `screen.source_facts.main`
  (`src/screens/source-facts/i18n`).
- Artifacts' Upload documents: the entry `./artifactsUploads`, a contribution
  to the `project.files.content` anchor the Git kit's Artifacts draws; it
  shares the project's own documents with that list
  (`useShareDocuments`, mfe-shared `useShareProjectDocuments`).
- Dictionary: `screen.specs.main` (`src/screens/specs/i18n`, English, Russian
  and Arabic), with the frame's words its root needs (`section_specs`,
  `error_title`, `error_hint`).
