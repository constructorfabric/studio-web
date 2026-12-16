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

## [0.2.0] - not yet tagged

The next release, not tagged yet: it waits for the kits that need it to
merge. A kit has to adapt to it, so the minor rises: the crate now pins
`cf-gears-toolkit =0.16.0` (without default features) and
`cf-gears-toolkit-canonical-errors =0.11.0`, the pins a kit gear has already.

New ports for the M&A due diligence kit's crate (`mna-kit`, #1201):

- `runtime`: the kit-runtime port (ADR-0079 §4) for a kit's own crate.
  `KitFunction` (collected by studio-kits, which mounts its routes held to
  the kit's `kit.json` claims), `KitRoutes`, `KitHost`, `KitObjects` (a kit's
  state in a project: `applies` answers a `KitScope`, through which the
  project's own object and the kit's types, by their overlay names, are read
  and written), `ProjectAccess` (whether a caller reaches a project),
  `Refusal` with `DOMAIN_EDIT_REQUIRED`, `ProjectKitQuery`, `GEAR` and
  `functions`. Every call takes the caller and ids; no store or model type
  is named, so the layers of ADR-0070 fit behind it later.
- `project`: `ProjectConfigs` (a project's owner and its sources with their
  branches, `ProjectConfig` and `ConfiguredSource`) and `SourceHistory` (a
  source's commit authors from this server's checkout), both filled by the
  core on the ClientHub.

New ports for the Costs kit's crate (`org-costs-kit`, #1201). The crate now
also pins `cf-gears-account-management-sdk =0.10.2` and
`cf-gears-toolkit-macros =0.8.0`, and depends on `utoipa` 5:

- `metering`: the metering vocabulary moved out of the core (`Source`,
  `Payer`, `TokenCounts`, `Runtime`, `UsageRecord`, `SESSION_ITEM`), the
  `UsageRecorder` the core's metering gears record through (on the
  ClientHub, filled by the costs kit), and the cost meter the metrics board
  reads (`CostMeter`, collected; `MeterSource`, `Metered`, `MeteredItem`).
- `overview`: the Overview port moved out of the core: `OverviewBlock`
  (collected), `Level`, `BlockSource`, `BlockAt`, `BlockScope`, `Prepared`,
  `BlockAnswer`, `Signals`, `Activity`, the tile and need DTOs (`TileDto`,
  `LineDto`, `ArgDto`, `LinkDto`, `ItemsDto`, `OverviewItemDto`,
  `BlockNeedDto`, `DetailsDto`, `DetailRowDto`), `Words` with `words` and
  `english`, and what a block reads of the organization: `Row`,
  `RosterMember`, `Windows`, `Period`, `windows`, `growth`, `GROWTH_ALERT`.
- `org`: `OrgProject` and `ProjectsOf` (an organization's projects, on the
  ClientHub), `OrgAuthority` and `IDENTITY_INSTANCE_ID` (who may administer
  an organization, on the ClientHub under that scope), moved out of the core.
- `records`: `MetadataKind` and `MetadataPart` (a document kept in the
  model and its lists), `ModelKinds` (collected: a kit gear's kept
  documents, declared in the model), `KeptInModel` (the core's answer,
  submitted once) and `client_for` (the account-management client that
  keeps them).

The domain-model port (#1200), shaped for ADR-0070's layered model:

- `model`: `DomainModel` (on the ClientHub, filled by the core's
  studio-kits): `effective` reads an organization's model as it stands,
  every type and property marked with its `Layer` (the core's, or a kit's at
  a version), with `ModelType`, `ModelProperty` and `EffectiveModel`;
  `contribute` brings the organization's model in step with a kit's
  `KitLayer` (its `kit.json` `model`) and answers a `LayerChange`. Only the
  layer of the installed version, exactly as its manifest records it, is
  brought in; anything else is refused with `KIT_LAYER_MISMATCH`.

For the Dependency map kit (#1220), which reads a project's repositories
whole, not one file at a time:

- `project`: `SyncedTree`; `ProjectSources::synced_tree` (a source's files at
  the commit the last sync marked, and that commit) and
  `ProjectSources::synced_texts` (many files' text at that commit in one
  call). Both are provided methods that answer nothing, so a port written
  for 0.1.0 still builds.

For a vendor sharing a project with a company organization (#1213), a
kit's own crate keeping its records and auditing as the core does:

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
[0.2.0]: https://github.com/constructorfabric/studio-web/compare/studio-kit-ports-v0.1.0...HEAD
[0.1.0]: https://github.com/constructorfabric/studio-web/releases/tag/studio-kit-ports-v0.1.0
