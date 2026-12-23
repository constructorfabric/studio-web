# project-templates-mfe — the Project lifecycle kit's screens

The Project lifecycle kit's screens, in the kit's own folder
(`kits/project-lifecycle/mfe`, issue #1201): it imports only the shell SDK's
packages and builds and tests with the shell SDK's helpers. Three entries:
Workspace › Project templates (`./lifecycle`), Project › Timeline
(`./timeline`) and the Overview's phase (`./overviewPhase`). The last two
were activity-mfe's, beside the Git kit's Activity; they keep their extension
ids (`constructor_studio.activity.sections.timeline.v1`,
`constructor_studio.activity.slots.project_phase.v1`) and the `timeline`
section, and take entries of this package.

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
- `src/model/timeline.ts`, `src/model/fields.ts` — the rules of the
  prototype's `project-timeline.tsx` and the pure parts of its domain runtime.
- `src/screens/timeline` (`TimelineRoot`) — the project's milestones, the
  `milestone` type this kit brings (ADR-0070 §2), read and written through
  mfe-shared's domain data layer (`studio-domain-model`). It needs no other
  kit's type, and shows wherever project-lifecycle applies; opened from an old
  address where it does not, it says so instead of failing.
- `src/overviewPhase.tsx`, `src/api/ProjectPhaseApiService.ts` — the
  project's phase on its Overview, and the moves the lifecycle allows, from
  the kit's own function on `studio-kits`.
