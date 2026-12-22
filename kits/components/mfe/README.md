# components-mfe — the Components kit

The Components kit's screens, in the kit's own folder (`kits/components/mfe`,
issue #1201) beside its `kit.json` and its crate (`backend/`, gear
`studio-components-catalog`): it imports only the shell SDK's packages and
builds and tests with the shell SDK's helpers.

The prototype's Components area carried over (ADR-0069), as the built-in kit
`components` (ADR-0068 §7). One entry, four extensions, switched by the
extension the shell mounted (`scopeOf`):

| Extension | Level | Route | Screen |
|---|---|---|---|
| `…components.screens.platform.v1` | platform | `/platform/components` | the platform's catalogue (ADR-0042) |
| `…components.screens.repositories.v1` | platform | `/platform/repositories` | what the platform's catalogue reads |
| `…components.screens.publications.v1` | platform | `/platform/publication-requests` | publication requests and gear curators |
| `…components.screens.organization.v1` | organization | `/components` | the registry beside the catalogue (ADR-0041) |

- `src/model/` — the prototype's pure modules, unchanged, with their tests
  (`registry`, `org-gear-repository`, `component-tiers`, `component-kinds`,
  `readiness`, `field-trend`, `responsibility`, `review-summary`); plus
  `catalogue.ts` and `sources.ts`, the rules the prototype kept inside
  `components-catalog.tsx` and `component-registry.tsx`, taken out with tests.
- `src/api/ComponentsApiService.ts` — the `studio-components-catalog` routes,
  each naming the organization on screen (`organization_id`), and what the
  kit borrows from `studio-connector`, `studio-kits`, `studio-user` and
  `studio-tasks`.
- `src/screens/components/` — the screens. A component is drawn the way
  Kits draws a kit: its type glyph and word (mfe-shared `ComponentTypeIcon`,
  the catalogue's `component_type`), a tiles view beside the table
  (`ComponentCards.tsx`), and its page (`ComponentView.tsx`, from
  `GET /components/{name}`) with a counted block per question — what it
  provides, needs, where it is used, quality and lifecycle; the field
  profile (`ComponentPage.tsx`) is the page's Profile tab.

A second entry, `./objectTypesLifecycle`: the kit's section of the Objects
screen, a contribution to the shell's `admin.objects.content` slot
(`…components.slots.object_types.v1`). It draws every type the graph holds for
the organization and which of them are components (`src/screens/object-types/`,
`src/model/object-types.ts`), with its reads (`GET /types`, `GET /types/counts`,
`PUT /types/{id}/component` on `studio-components-catalog`, and the types'
titles from `types-registry`) and its own words. Where the kit is not installed
the screen shows its title only.

What is not carried over yet is listed in `docs/parity.md`.
