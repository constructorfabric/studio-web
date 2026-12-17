# studio-reports

The reports a Studio draws, and where each one's data comes from in an
organization.

The design — a report as a definition over a data set, the source an
organization configures once, refreshes and schedules, the REST surface and
how a source is stored — is
[`docs/design/studio-reports.md`](../../../docs/design/studio-reports.md). The
decision is ADR-0033. This README is what you need to work in the directory.

The Reports kit's crate, `org-reports-kit` (issue #1201): it names the core
only through `studio-kit-ports` (`docs/design/studio-kits.md` §3.22). Its
tests run with `cargo test -p org-reports-kit` from `studio-backend/`.

## In the assembly

- Gear `studio-reports`, capabilities `[rest]`, deps `types_registry`,
  `account_management`, `credstore`. No configuration section.
- One GTS type, `gts.cf.studio.reports.report_source.v1~`, registered at init;
  sources are `report-source` domain objects (`storage.sources`, through
  `studio_kit_ports::objects::OrgObjects`), moved on first read from
  graph-storage (the `graph` feature, which the Studio backend's `graph`
  turns on) or memory.
- One task type, `reports.refresh`, registered through
  `studio_kit_ports::tasks`. `POST …/sync` answers 503 when `studio-tasks` has
  no database.
- The board is read by the core's components catalogue and reached only
  through `studio_kit_ports::roadmap::RoadmapCatalog`; schedules go through
  `studio_kit_ports::tasks::Schedules`; the plan file is read through a GitHub
  connection with `studio_kit_ports::git::RepositoryFiles`; the plan's people
  are matched through `studio_kit_ports::org::{AliasResolver,
  OrganizationRoster}`.
- The Reports screen was `studio-frontend-poc/src/reports.tsx` (the old prototype,
  removed 2026-11-27; read it in the tag `archive/studio-frontend-poc-2026-11-27`).

## Working here

- Another report over the same data is another definition: a built-in goes in
  `presets/` and into `PRESETS` in `definition.rs`. Another data set is another
  entry in `REPORTS` in `service.rs`.
- The workbook must stay identical to the planning team's for
  `back_roadmap`; `roadmap/workbook_tests.rs` and `roadmap/summary_tests.rs`
  hold the rules, `definition_tests.rs` every value key and refusal,
  `service_tests.rs` save, refresh and definition choice.
