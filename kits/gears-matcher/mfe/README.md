# gears-matcher-mfe — the Gears matcher kit

The Gears matcher kit's screens (ADR-0072), in the kit's own folder
(`kits/gears-matcher/mfe`, issue #1201) beside its `kit.json` and its crate
(`backend/`): it imports only the shell SDK's packages and builds and tests
with the shell SDK's helpers. They were the Project product kit's MFE's
second entry (`product-mfe`, `kits/project-product/mfe`) until this package;
their extension ids, routes and order did not change.

A built-in kit that is not a base kit by default: the shell shows its screens
only where an organization (or one project) installed it. One entry
(`./lifecycle`, `GearsMatcherRoot.tsx`), two extensions switched on the
shell's `section`:

- **Gear match** (`/gear-match`, project) — what the gears-matcher service
  read in the project's specifications, requirement by requirement, and
  acting on it (docs/design/product-gear-match.md): "Add to product", a
  starter gear for a gap, answers to its questions, the runs' history
  (`src/screens/match/`); it was a section of Product.
- **Gears matcher** (`/gears-matcher`, organization) — the service's state,
  its run settings, how the organization's projects use it, and the
  organization's default strategy (`src/screens/matcher/`).

What it reads, and from where (each realm has its own store and bus; only the
query cache is shared):

- a project's strategy, the organization's default and the gear matches:
  the Project product kit's `AssemblyApiService`
  (`@constructor-studio/project-product-shared/assembly`; this kit requires
  that one), which its Product page reads too;
- a strategy's service, connected for the organization: mfe-shared's
  `ConnectorsApiService`;
- the project's product record, the engine's catalogue, the spec plan, a
  starter gear, the matcher's usage and run settings: this kit's
  `src/api/GearsMatcherApiService.ts`, on the routes its `kit.json` names.
  "Add to product" saves the record and fires `studio:product-changed` on the
  window, the event the Product page reads the record again on.

Copied from `product-mfe`, each marked as a copy in its header (change the
two together): the screens' common pieces (`src/screens/common.tsx`,
`src/screens/page.module.css`), the catalogue lookups
(`src/model/catalogue.ts`), the strategy helpers (`src/model/assembly.ts`),
the starter-gear helpers (`src/model/scaffold.ts`) and the starter-gear
dialog (`src/screens/match/ScaffoldDialog.tsx`, trimmed to how Gear match
opens it). `src/model/copies.test.ts` holds what these screens rely on them
for.

Layout:

- `src/model/` — pure: the match (`gear-match.ts`), its report's grids
  (`gear-match-grid.ts`), the usage (`gear-match-usage.ts`), the run
  settings (`matcher-settings.ts`), each with its test suite;
- `src/api/` — the kit's service and the calls the screens make (`api`,
  `matcherApiFor`);
- `src/screens/match/`, `src/screens/matcher/` — the two screens, each with
  its own dictionary (`screen.gears_matcher.match`, `…matcher`).
