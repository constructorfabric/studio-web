# project-templates-mfe — Workspace › Project templates

The Project lifecycle kit's screen, in the kit's own folder
(`kits/project-lifecycle/mfe`, issue #1201): it imports only the shell SDK's
packages and builds and tests with the shell SDK's helpers.

What a new project may start from: its sources, a brief, the kits ticked and
the tabs its projects show. Carried over from the prototype (ADR-0069 §5) into
the built-in kit `project-lifecycle` (ADR-0068 §7).

- `src/model/project-types.ts` — the prototype's model, unchanged, with its
  test suite. `src/model/project-tabs.ts` carries what it imported from the
  rest of the prototype, and the prototype's list of project tabs as data
  (see its header).
- `src/api/ProjectTemplatesApiService.ts` — `studio-organizations` project
  types per tenant (read, replace, drop), and the `studio-kits` catalogue.
- `src/screens/project-templates/ProjectTemplatesScreen.tsx` — the editor.
