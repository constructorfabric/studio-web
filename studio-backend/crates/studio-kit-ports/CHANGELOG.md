# Changelog: studio-kit-ports

The ports a Constructor Studio kit's backend uses. Released as a git tag of
this repository, `studio-kit-ports-v<version>`, never to a registry; how to
cut one and how a kit depends on it is in `docs/design/studio-kits.md`
§3.17 and `docs/kits-in-their-own-repository.md`.

Versions follow semver as Cargo reads a 0.x version: a change a kit has to
adapt to (a removed or renamed item, a changed signature, a new required
trait method, a raised gears-rust pin) raises the minor; an addition or a fix
raises the patch. Each release names the gears-rust versions it pins, which a
kit pins too.

## [Unreleased]

Additions (#1213):

- `access::GearHeldMetadata`: the metadata types only one gear writes, moved
  from the core so a kit's own crate registers its own.
- `audit`: `AuditEvent` and `AuditRecorder`, moved from the core (which
  re-exports them).
- `records`: `KitRecords`, `KeptRecord`, `RecordConflict`: documents a gear
  keeps on a tenant, as itself (filled by the core's studio-organizations).
- `org::OrganizationDirectory`: an organization's name, read as Studio, and
  whether the caller owns it.
- `git::GitSpaces`, `git::GitSpace`: an organization's Git space, opened as
  Studio (filled by the core's studio-connector).

## [0.1.0]

The first release (#1158, #1180, #1200). Pins `cf-gears-toolkit-security`
`=0.16.0`; a kit gear also uses `cf-gears-toolkit =0.16.0`.

- `composition`: `KitGear`, `ApiDomain`, `gear_on`, `stands_down`, and the
  core's `Composition` hook.
- `tasks`: the task contract (`TaskHandler`), its registry, the run types,
  and the queue's client traits (`TaskQueue`, `RecentRuns`).
- `git`: `GitConnections` and `GitConnection`, published by the core's
  studio-connector.
- `org`: `acting_in`, `acting_in_org`, and `OrganizationVendors` (whether an
  organization is a vendor; filled by the core's studio-organizations, #1196).
- `pagination`: `PageQuery`.
- `mcp`: the MCP port, `ToolSet`, `Instruction`, `Tool`, `Run`, `Effect`,
  `Api`, and `api_as` (filled by the core's studio-mcp).
- `access`: `ServiceRule`, a service identity a kit gear vouches for in the
  PDP.
- `claims`: `RouteClaims`, the claimed write routes' check, published by the
  core's studio-kits.
- `project`: `ProjectReach` (filled by Project model's documents gear) and
  `ProjectSources` (filled by the core): a project's sources, and its files
  only at the commit a sync marked (`first_synced_file`, `synced_file`).
- `VERSION`: this crate's version.

[Unreleased]: https://github.com/constructorfabric/studio-web/compare/studio-kit-ports-v0.1.0...HEAD
[0.1.0]: https://github.com/constructorfabric/studio-web/releases/tag/studio-kit-ports-v0.1.0
