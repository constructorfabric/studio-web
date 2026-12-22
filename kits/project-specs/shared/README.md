# @constructor-studio/project-specs-shared

The project-specs kit's code that other packages read: the studio-documents
gear's client, a project's documents, Upload documents and the hand-off of a
source's specs. Its own MFE (`kits/project-specs/mfe`), the project frame
(`projects-mfe`, a core MFE: class B lines of
`studio-frontend/src-app/app/kitImports.allowlist.txt`) and the project-git
kit's Artifacts tab (also listed there) import it. It is no micro-frontend:
each importer bundles what it takes. It builds on
`@constructor-studio/mfe-shared` (a realm's `ProjectScopeSource`, the shell's
actions, the shared reads).

## The gear's client

`@constructor-studio/project-specs-shared/documents` (`DocumentsApiService`),
its DTOs `…/documents/types`, and the read of a project's documents,
`…/documents/read` (`useProjectDocuments`, one cache entry for every realm,
so an upload in one refreshes the others). They are server state only: every
realm's reads land in the one query cache the host shares.

## Opening a document

`@constructor-studio/project-specs-shared/documents/open`
(`requestOpenDocument`) opens a Studio document through the shell, as
mfe-shared's `requestOpenArtifact` opens any other row. It brings no
stylesheet and no dictionary, so a tab that only lists rows takes it alone.

## Upload documents

`@constructor-studio/project-specs-shared/documents/upload` (a stylesheet and
a dictionary, `src/documents/upload/i18n`): an engine a realm registers in
its own store, as mfe-shared's are (its README, "Client engines a realm
registers"), on the realm's `ProjectScopeSource`:
`registerSlice(documentUploadSlice, (dispatch) =>
initDocumentUploadEffects(dispatch, app, scope))`. Then
`UploadDocumentsButton` and `UploadPanel`, each given its tab's `section`
(`sources`, `artifacts`, `specs`); and `useUploadToasts()`, once in the
realm's root. The button and the panel draw nothing
where `project-specs` is not installed (`useScreenAvailability().kit`). The
panel empties when the scope opens another project.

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

- **A source's specs**, `@constructor-studio/project-specs-shared/documents/specs-handoff`:
  the frame's Sources' "Open specs" calls `handOffSourceSpecs(cache,
  projectId, fullPath)` and opens Specs, the Specs kit's tab, with
  `openScreen` (the shell's `screen.open`); the Specs list seeds its search and filter from
  `useSpecsHandoff(projectId)` (`{ source }`) over what its realm kept. The
  key is `['studio-documents', 'specs-handoff', projectId]`
  (`specsHandoffKey`); `takeSpecsHandoff` reads it outside React. An entry
  nobody takes is dropped by the cache's garbage collection, as any entry
  without an observer.
