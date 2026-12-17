# document-types-mfe — Workspace › Document types

The Specs kit's screen, in the kit's own folder (`kits/project-specs/mfe`,
issue #1201): it imports only the shell SDK's packages and builds and tests
with the shell SDK's helpers.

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
