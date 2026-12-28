# studio-organizations

A person creates an organization and owns it; the portfolio's rollups in one
request.

The design — why creation is one ordered, resumable operation, how deletion
undoes it, what the rollups count and why an unknown count is null, and the
REST surface — is
[`docs/design/studio-organizations.md`](../../../docs/design/studio-organizations.md).
This README is what you need to work in the directory.

## In the assembly

- Gear `studio-organizations`, capabilities `[rest]`, deps
  `account_management`. Owns no database; the one thing it keeps is the
  organization's logo (below).
- Config section `gears.studio-organizations`: `self_service` — `open`
  (default; `true` reads the same), `request` or `off` (`false`), parsed in
  [`creation.rs`](creation.rs) — and `max_owned` (unset: no limit). Anything
  but `open` refuses creation with `SELF_SERVICE_DISABLED`; set `off` with
  `studio-user`'s `on_first_login` in an installation inside one company.
- Organization requests (ADR-0051), when `self_service: request`:
  `/studio-organizations/v1/organization-requests` — file, list (`scope=mine`
  or, for a platform administrator, `all`), `{id}/cancel`, `{id}/decision`.
  The record lives in studio-user and is reached only through its
  `OrganizationRequests` interface; approval creates the tenant under the
  request's id (`OrganizationService::approve`), so repeating it finishes the
  same organization, and studio-user's `settle_approval` makes the requester
  the owner (`source: request`). Without the interface those routes answer
  503 and nothing else changes.
- Onboarding a company (#1311, `docs/glasshouse/onboarding.md`):
  `POST /studio-organizations/v1/organization-onboardings`, a platform
  administrator's, or a vendor organization's ([`vendor.rs`](vendor.rs))
  holder of `organization.onboard` (then written as Studio, the caller no
  member), whatever `self_service` says: the tenant, the `roles` access
  model by default, and the first owner's invitation through studio-user
  (`AssignmentRecorder::invite_first_owner`). The access grant routes and the
  access editor's save are audited ([`access_audit.rs`](access_audit.rs)),
  and a grant taken away or changed ends its holder's own sessions where it
  applied and cuts them off the shared ones
  (`AssignmentRecorder::access_narrowed`).
- Needs [`../user_profile`](../user_profile) for creation and deletion; without
  it those routes answer 503 rather than creating an organization nobody owns.
  The creator's membership and owner grant are one call into it
  (`AssignmentRecorder::record_creation`), and who may delete is its answer
  (`OrgAuthority::may_dispose`): this gear writes the tenant and never reads or
  writes the access config's grants itself (ADR-0040).
- The rollups read `studio-documents` and `studio-artifact-ingest` through
  their ClientHub ports when present; a missing one leaves its columns null.
- [`port.rs`](port.rs) publishes `ProjectsOf` at init: an organization's
  project tenants with their workspaces, for the components registry. It is
  the rollups' walk (`rollups::children_of`, every page), and a listing that
  fails is an error there, not an empty organization. No other gear walks
  the tenant tree itself.

- Deleting a project, a workspace, and what an organization holds
  ([`tenant_delete.rs`](tenant_delete.rs)): `DELETE projects?project_id=`,
  `DELETE workspaces?workspace_id=&cascade=` and `?cascade=` on `DELETE
  organizations/{id}`. Refused with `NOT_EMPTY` and the counts unless the
  caller asked for the cascade. A project's IDE sessions end first through
  studio-session's `ProjectSessionsClientV1`; repositories and cluster
  namespaces are never touched. After its tenant goes, graph-storage is asked
  as Studio to offboard the project's tenant ([`tenant_graph.rs`](tenant_graph.rs),
  `offboard_tenant`): the tenant is fenced and the gear removes its nodes,
  edges and types in the background. The domain model's read-model rows kept
  under the project's tenant are dropped too (`domain_model::mirror::
  TenantReadModel`). Its record is logged and noted as
  `project_graph.offboarded` (counts only); if graph-storage cannot be asked,
  the answer is `503` naming the projects, and deleting each again by its id
  finishes it. A workspace or a project is deleted by whoever
  holds `people.manage` in its organization (`OrgAuthority::may_administer`).

- The organization's logo ([`logo.rs`](logo.rs)): `GET`, `PUT` and `DELETE
  /studio-organizations/v1/logo?organization_id=`. One account-management
  metadata row on the organization (`cf.studio.organization.logo.v1~`, declared
  in every `config/*.yaml`), base64 PNG, JPEG, WebP or GIF of at most 256 KiB,
  checked as a photo is (`user_profile::check_avatar`). Read as the caller;
  written as this gear's service after `OrgAuthority::may_administer(…,
  "access.manage")`, and the PDP refuses anybody else's write of the row
  (`studio_authz_plugin::GEAR_HELD_METADATA`).

- The organization's overview ([`overview.rs`](overview.rs)): `GET
  /studio-organizations/v1/overview?organization_id=`. Its rules are tests in
  `overview_tests.rs`; its sources (studio-usage `OrganizationUsage`,
  studio-tasks `RecentRuns`, artifact-ingest `OpenPullRequests`, the registry,
  studio-user's roster and aliases) are resolved per request, and each one
  missing nulls its part of the answer.

- The metrics board ([`metrics.rs`](metrics.rs)): `GET
  /studio-organizations/v1/metrics?organization_id=&range=7d|30d|90d`, and
  `workspace_id=` or `project_id=` to narrow it to one workspace or project of
  the organization. Studio's spend per bucket and per workspace (studio-usage,
  `cost.view` only, people's own keys left out) beside Insight's git, CI and
  task figures for the repositories the scope's projects name in
  `project.config` `sources[]` (studio-insight `RepositoryAnalytics`; no SQL
  here). Insight missing, unconfigured or failing is `insight.state` with a
  reason, and the rest still answers. Rules are tests in `metrics_tests.rs`.

- A project's status ([`status.rs`](status.rs), read in
  [`status_read.rs`](status_read.rs)): `GET
  /studio-organizations/v1/project-status?project_id=` — one verdict
  (`blocked` / `at_risk` / `on_track`), the signals behind it, and the path
  from an empty tenant to a passing build, with the step to do next. Moved
  from the portal's Overview so an agent reads the verdict a person does
  (MCP tool `project_status`, [`mcp.rs`](mcp.rs)). The other gears' facts are
  read through their REST routes as the caller (`crate::mcp::sdk::Api`), so
  the status never shows more than those routes would; a failed read lands in
  `unread` and is never counted as nothing wrong. The rules are unit tests
  over the kits' words, ported from the portal's: the assembly's, which links
  the kits (`studio-backend/assembly/src/core_over_kits/status.rs`). The
  health line (refused
  connection, quiet days, stuck pull requests) is the project's alone
  (`Overview::project_health`: its rollup row, the runs of the organization,
  its workspace and itself, its open pull requests), kept a minute, or the
  line of an overview the caller already has; never the whole organization's.

## Working here

- `clean_name` and the rollup rules are unit tests in `service.rs` and
  `rollups.rs`.
- A new rollup column is nullable and settled on its own, like the others: a
  failure must cost that column, not the row, and never read as `0`.
