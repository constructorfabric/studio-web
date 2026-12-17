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

Additions for the Gitea kit (ADR-0090 phase 2):

- `git_space`: the Git space port. `GitSpaceProvider` (an organization's
  status and request, the platform administrator's requests, decision and
  settings, and the ready space), registered on the ClientHub by the kit that
  provides Git spaces and asked by the core's Git space routes and tools;
  `SpaceStatus`, `SpaceRequest`, `SpaceProgress`, `SpaceSettings`,
  `SpaceInstallation`, `SpaceDecision`, `SpaceRefusal` and the request
  statuses.
- `org::OrganizationCi`: the `build_on` kind a project's build configuration
  starts from, read from its organization's CI (ADR-0090 §4); filled by the
  core's studio-organizations.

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

- `metering` (the cost-metering port below): the cost meter the metrics
  board reads (`CostMeter`, collected; `MeterSource`, `Metered`,
  `MeteredItem`); the costs kit fills the `UsageRecorder` on the ClientHub.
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

For the Project lifecycle kit's crate (`project-lifecycle-kit`, #1201),
a project's phase and every project's phase in an organization:

- `runtime::KitObjects::projects_where`: an organization's project objects
  whose kit field holds one of some values, `None` where the kit does not
  apply to the organization. A provided method that refuses, so a host
  written before it still builds.
- `project::ProjectPhases`: every project's phase in an organization, moved
  from the core (which re-exports it); the kit registers it on the
  ClientHub, studio-organizations' rollups read it.

A kit crate taken by Studio as a git dependency pinned to a tag (#1200):

- `composition::LinkedKit` and `composition::linked_kits`: a kit's crate
  registers its own `kit.json`, which Studio reads as a built-in kit's.

For the runtime kits' crates (#1201, wave 3):

- `cli`: `CliCommand`, the command-line port (a `studio-backend` subcommand
  a kit brings, run before the configuration is read), moved from the core
  (which re-exports it). The crate now depends on `clap` 4.
- `models`: the model-provider port (ADR-0039), moved from the assistant
  kit's gear: `ModelProviders` (on the ClientHub, filled by studio-llm-proxy),
  `CompletionRequest`, `Completion`, `CompletionError`, `ModelInfo`,
  `KeyOption`, `KeyHeader`, `OnKey`, `no_key_message`, `no_key_providers`,
  `either_of`, `not_offered`, `provider_label` with `ProviderLabels` (a kit's
  configured providers' names), and `SessionModelNames` (moved from the
  core's studio-session, which re-exports it).
- `metering`: the cost-metering port, moved from the core (which re-exports
  it): `UsageRecord`, `Source`, `Payer`, `TokenCounts`, `Runtime`,
  `SESSION_ITEM`, `UsageRecorder` and the `Usage` handle (`Usage::fixed` and
  `Usage::none` no longer test-only).
- `connectors`: the connector-driver port for a kit's own crate.
  `ProviderDriver` (a provider whose credential is a pasted key), registered
  with `register_drivers` / `register_driver` through the core's
  `DriverRegistrar`; `DriverSlot` and `slots` (moved from the core); the
  driver's vocabulary `ConnectionAuth`, `ConnectorCategory` (with
  `credential_label`), `DriverIdentity`, `DriverCheck`, `FormField`,
  `FieldKind`, `Holder`, `HostRule` (moved from the core, which re-exports
  them); and `ModelKeys` with `ModelKey`, `ModelKeyQuery`, `ModelKeyAccepts`
  (a caller's model-provider keys from AI connections, published by
  studio-connector).
- `gate`: `gate_api`, the installation's trusted-device check on a gear's
  routes, answered by the core's studio-session through `ApiGate`.

For the Insight kit's crate (`insight-kit`, #1201), which analyses
repositories for the core's metrics board and the components catalogue:

- `metrics`: the repository metrics port, moved from the core's
  studio-organizations: `RepositoryMetricsSource`, `RepositoryMetrics` (its
  `board` now takes a `MetricsWindow` and answers a `RepositoryBoard`, which
  the core turns into its API's shape), `MetricsBucket`, `MetricsMeasure`,
  `MetricsCell`, `MetricsPoint`, `MetricsReviews`.
- `delivery`: the component delivery port, moved from studio-insight:
  `ComponentDelivery`, `DeliveryQuery`, `DeliveryPage`, `DeliveryTotals`,
  `DeliveryPoint`, `PullRequestPage`, `PullRequestTotals` (published by the
  Insight kit, read by the components catalogue).
- `gate`: `gate_api`, the installation's API gate a kit gear puts on its
  router as the core's gears do, and the core's `ApiGate` hook.

For the Specs kit's crate (`project-specs-kit`, #1201), whose
studio-spec-quality runs the spec-quality detectors:

- `spec_quality`: the spec-quality port. `BATCH_TASK_TYPE`, `RecordSpec` and
  `RecordSubject` (what a caller queues and what the run records against),
  `is_configured` / `set_configured` (whether the detectors are reachable);
  `AnalysisRecorder` and `DetectorVerdict` (moved from studio-documents,
  which fills it) and `SpecFindingWriter`, `QualityFinding`, `QualityLink`
  (moved from studio-artifact-ingest, which fills it).

For the delivery kit's gear, studio-environments (#1201), on its way to a
crate of its own:

- `composition::kit_on`: whether a built-in kit runs in this deployment,
  answered by the core like `gear_on`. The core's `Composition` hook gains
  the field `kit_on`; only the core builds one.
- `claims::KitGate`: whether a kit applies where a call acts (`applies`),
  and the core's one refusal when it does not (`require`, answering a
  `KitRefused`: its code, the sentence a person reads and the REST answer);
  `claims::KIT_NOT_INSTALLED`, moved from the core (which re-exports it).
  Published on the ClientHub by the core's studio-kits.
- `tasks::Schedules`, `ScheduleSpec`, `ScheduleView` and `payload_matches`:
  the schedule a gear keeps, moved from the core's studio-scheduler (which
  re-exports them and publishes `Schedules`).

For the delivery kit's crate (`delivery-kit`, studio-environments and the
Kubernetes connector plugin, #1201). The crate now also depends on `base64`,
`hex` and `sha2`, and on `reqwest`'s `stream`:

- `builds`: a project's build records, moved from the core
  (`artifact_ingest::port`, which re-exports them): `BuildRecords`,
  `BuildRecord`, `BuildPlace`, `BuildOutcome`, `BuildChart`; and a
  pipeline's published images, `Published`, `PublishedImages`,
  `publish_images_to` and `record_published`.
- `path`: a project's delivery path, moved from the core (`project_path`,
  which re-exports them): `DeliveryStep`, `DeliveryState`, `StageAction`
  (with `StageAction::new`), `ProjectStageDto`, `ProjectStageActionDto`;
  `DeliveryPath` (stages 5-9 from a kit's steps, filled by the core's
  studio-organizations), `ProjectDeliveryStages` and `ProjectDeployments`
  (a project's stages and deployments as the delivering kit says them).
- `product`: `ProductDescriptions` (the product record, the saved and the
  latest description with the refs a build takes, a gear's `config`, the
  engine's pin; filled by the core's studio-product), `DescriptionRevision`,
  `SavedDescription`, `SourceRefs` and `product_gdl_path`; `ProjectFiles`
  with `DeclarationFile`, `PullRequestText` and `DeclarationWritten`, moved
  from the core (`product::port`, which re-exports them).
- `project`: `ProjectRepository` and `RepositoryTarget`, moved from the
  core (`project_sources`); `SourceCheckouts` (a project's sources and this
  server's checkout of each, filled by the core's studio-organizations),
  `ProjectSourceEntry`, `CheckoutDir` and `description_home`.
- `connectors`: `ConnectionCatalog` and `ConnectionInfo` (a connection
  found, the caller's own, the ownership check, opened with its
  credential; filled by the core's studio-connector), `RESEARCH_PROVIDER`
  and `RESEARCH_KEY_LIFETIME_DAYS`.
- `registry`: the container-registry client, moved from the core
  (`connectors::registry`): `RegistryAccess` (now with `username()` and
  `password()`), `same_registry`, `bearer_challenge`, `Oci`,
  `RegistryCatalog`, `CatalogVersion`, `catalog_for`, `TokenScopes`,
  `token_scopes`, `too_broad`.
- `url_guard`: `check_url` and `allow_private_hosts`, moved from the core
  (`connectors::url_guard`, which re-exports them).
- `inbox`: the MCP `inbox` tool's sources, moved from the core
  (`user_profile::port`, which re-exports them and keeps the ordering):
  `InboxToolSource`, `InboxScope`, `ToolItemsFuture`, `tool_sources`,
  `list_or_none`, `text`.
- `org::PersonResolver`, moved from the core's studio-user (which
  re-exports it).
- `records::TenantMover`, `register` and `movers`: the start-up sweep into
  the model, moved from the core (`model_sweep`, which re-exports them).

For the IDE kit's crate (`ide-kit`, the studio-theia gear):

- `ide`: the IDE port, moved from the core (which re-exports each where it
  was): `IdeRuntime`, `IdeControl`, `CONTROL_V1`, `CONTROL_V2`,
  `Capability`, `method_capability`; `IdeBridge` and its `IdeStatus`,
  `EditorNote`, `IdeRepository`, `IdeKitFile`, `IdeKitInstall`,
  `IdeKitInstalled`; a session's discovery, `StudioSessionDiscoveryClientV1`,
  `DesktopSessionsClientV1`, `IdeControlEndpoint`, `SessionIdentity`,
  `StudioSessionError` (published by the core's studio-session).
- `events`: `StudioEvent` and `StudioEventPublisher`, the studio-events
  channel, moved from the core.
- `gate` and `org::OrgAuthority`/`IDENTITY_INSTANCE_ID`: the ones above,
  which the IDE kit's crate names too.
- `project`: `ProjectKitParts` and `PathStage`, moved from the core's
  studio-organizations.

For the Project Git kit's crate (`project-git-kit`, the studio-git gear):

- `clones`: `CloneOutcomes` and its types (`CloneChannel`, `CloneAction`,
  `CloneCause`, `CloneFailure`, `CloneOutcome`, `clone_order`), moved from
  the core (`clone_outcomes`, which re-exports them), for the Project Git
  kit's crate (`project-git-kit`).
- `git`: `ProjectRemotes` (a project's Git sources as Studio's Git remote
  serves them, the sources a push went to with the connection each syncs
  through, the project's organization, the caller acting in it, a checkout's
  branches brought up to the host, the "not owned" text; filled by the
  core's studio-organizations), with `RemoteSource` and `NoToken` (moved
  from the core's `project_sources`, which re-exports them), `PushedSource`,
  `SyncUpstream` and `HeadsRefreshed`; `PushListener`, `Pushed` and
  `push_listeners`, who looks again at a project after a push.
- `gate`: the one above; its users name `gate::gate_api`.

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
