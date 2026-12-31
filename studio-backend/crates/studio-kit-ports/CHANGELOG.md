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

- Added `project::ProjectSources::snapshot` (provided as `Ok(None)`), with `SnapshotAt`, `SourceSnapshot` and `git_checkout::GitSnapshot`: a source's files at the synced commit or at the head of any of its branches, read one by one through one `git`, and what the commit changes against another. For a kit that reads most of a repository or checks a pull request; the host's credential stays with the core. An addition; no item changed.
- `session`: VMs run beside Pods, chosen per launch (ADR-0096 amendment, 2026-12-28). Added `SessionSize::runtime` (`pod` or `vm`, set only when the platform runs sessions on both; serialized only when set), `RUNTIME_POD`, `RUNTIME_VM`, `RuntimeUnavailable` (a launch the routed runtime cannot take: only that runtime's launches are refused), and the provided `SessionDriver` methods `reload` (nothing), `per_person_for` (`per_person`), `egress_closed_for` (`egress_closed`), `is_reachable_at` (`is_reachable`) and `driver_of` (none). `SessionSize` is not `#[non_exhaustive]`: a kit that builds it with a struct literal adds `runtime: None`; in this repository the vm-sessions kit does, so the release raises the minor. `DriverFactory` no longer replaces the installation's driver: the host keeps its cluster driver and routes to the kit's beside it.
- `mcp::Api` passes on the client's label (`x-studio-client`) and the IDE session (`x-studio-session`) the request being served named, beside its correlation id, so the calls a tool or a composing gear makes read in the audit with the client and session that asked (#1308). No item changed.
- `ide_boundary`: the policy carries two allow-lists, absent when they limit nothing (#1303): `tools` (the agent's tools, enforced by the Glasshouse guard) and `deployTargets` (the environments deploys may go to). Added `TOOLS`, `DEPLOY_TARGETS`, `DEPLOY_TARGET_NOT_ALLOWED`, `allow_list` (an organization only narrows a list, or sets its own where the ceiling has none), `allowed`, `DeployTargets` and `deploy_targets` (an organization's deploy targets for a server-side check at deploy time, failing closed where the narrowing cannot be read and a list is owed). `narrow` adds the lists that limit something, `strictest` allows no tool and no deploy target, and `checked_narrowing` takes both. Additions; no item changed.
- `ide_boundary`: Studio's own MCP tools in `tools` (#1303): `MCP_PREFIX` (`mcp:<glob>`), `MCP_READ` (`mcp:@read`, and `mcp:@read:<glob>`), `mcp_tool_allowed`, `TOOL_NOT_ALLOWED`; `allow_list` keeps a narrowing's `mcp:<glob>` under a read-only ceiling as `mcp:@read:<glob>`; `organization_allow_list`, which `deploy_targets` now reads through. Additions; no item changed.
- Added `org::OrgAuthority::may_use_in_project` (provided as `may_use`): whether the caller may use a member privilege in one project, where on the roles model a grant scoped to that project counts too. The core's studio-session asks it for `session.open` before a session is opened or handed out (#1311). An addition; no item changed.
- Added `transfers::TransferApprovals` and `transfers::OutputFile` (#1305, #1306): the IDE kit's reviewed transfers, published on the ClientHub, answer whether a build's output may be downloaded by taking the caller's approved request for that file, once. An addition.
- Added reviewed transfers out of an IDE session (#1305): `ide::IdeTransferPaths` (an IDE runtime's own HTTP paths that download from or upload to a session, registered by its kit), `ide::transfer_path` and `ide::TransferPath`, which the core's IDE proxy holds; `ide::Capability::Transfers` (`transfers`) and the control method `readFile` it gates; and `composition::TRANSFERS_REVIEWED` (`transfers-reviewed`), the word an edition's `guarantees` says so the proxy refuses the IDE's own download paths and records its uploads. `Capability::ALL` grows to 12: a kit that lists it whole gains the capability, one that matches `Capability` with no wildcard arm adds the variant; no kit in this repository does. Otherwise additions.
- Added `git_space::GitSpaceProvider::admit_to_project` and `leave_projects` (provided: nothing, nothing): a person's own account's rights on one project's repositories, given as they work in it and taken when their access there goes (#1330). Additions; no item changed.
- Added `git_space::GitSpaceProvider::person_token`, `end_session_tokens`, `person_of` and `forget_person` (provided: none, nothing, none, nothing): a person's own short-lived token for the organization's Git space in one IDE session, its end with the session, the person behind a host account a push names, and the end of a leaver's access (#1330). Additions; no item changed.
- Added `session_api`: the Studio routes an IDE session may call through its `/studio-api` bridge where the edition guarantees closed session egress (#1330). The core and each kit declare their own gears' routes (`SessionApiRoutes`, `inventory::submit!`); a kit's count only where it runs (`allowed`); anything else is refused with `SESSION_ROUTE_NOT_ALLOWED`. An addition; no item changed.
- Added `connectors::ProviderDriver::token_optional` (provided as `false`): whether a connection may be stored and tested without a credential, for a receiver the driver reaches by its address alone. studio-connector's create and probe take an empty credential from such a driver; the audit kit's `siem-syslog` answers `true`. An addition; no item changed.
- Added `session::SessionCodeOrigin`: what a session must be told of the code it opens that only a kit knows, asked by the core's studio-session at launch for the workspace and the repository it opens. The vendor-code kit answers the vendor's import revision (`STUDIO_VENDOR_REVISION`, #1320). An addition; no item changed.
- Added `ide_boundary`, the IDE boundary policy (#1146): `BoundaryCeiling` (the installation's policy, published by the core's studio-session), `OrganizationBoundary` (an organization's narrowing, published by the IDE kit), `narrow` (an organization only narrows: it can take commands, file kinds and the terminal away and add protected paths, never add what the ceiling does not give), `strictest` (the policy for a session whose policy is owed and cannot be read), `checked_narrowing` and `glob_matches`. And `composition::IDE_BOUNDARY` (`ide-boundary`), the word an edition's `guarantees` says so a session never goes without a policy. Additions; no item changed.
- Added `connectors::ProviderDriver::icon` (provided as none): the provider's mark beside its name, one SVG document drawn in `currentColor`. studio-connector's provider list answers it as `icon`, and the portal draws it as an image, so a kit's brand art stays in the kit and the core keys no glyph by a kit's provider id (ADR-0079 wave 12). An addition; no item changed.
- Added `session::SessionDriver::egress_closed` (provided as `false`): whether the runtime confines a session's egress to the installation's allow-list and keeps sessions apart, asked before every launch where the edition guarantees `session::EGRESS_CLOSED_GUARANTEE` (`session-egress-closed`, #1224); a runtime that does not answer `true` is refused there. An addition.
- Added `connectors::ConnectorCategory::Siem` (`siem`, credential label `Token`, held by the organization): an organization's SIEM, the category of the audit kit's `siem-webhook` and `siem-syslog` drivers (ADR-0092 D13, #1309). The enum is not `#[non_exhaustive]`, so a kit that matches it with no wildcard arm adds the variant; no kit in this repository does.
- Added `model_guard`, the model request hook (#1223): `ModelRequestGuard` (with `ModelRequest`, `ModelRoute`, `GuardDecision`), the rules a kit puts on every request before it leaves for a model provider, asked by the assistant kit's proxy, which fails closed; `GUARANTEE` (`model-guard`), the word an edition's `guarantees` says to refuse a request no guard checks; the reasons `MODEL_GUARD_FAILED`, `MODEL_GUARD_MISSING` and `MODEL_NOT_APPROVED`. An addition.
- `audit`: an event carries the IDE session it came from (`session`, from `x-studio-session`, `SESSION_HEADER`) and the client's label for itself (`client_label`, from `x-studio-client`, `CLIENT_HEADER`; ADR-0094 D8: a label, never proof), taken only in a plain shape. `RequestFacts` gains the same two fields. Event `SCHEMA` 3. Both structs are `#[non_exhaustive]`: an addition, no item changed (#1308).
- Added `connectors::ProviderDriver::holder_fixed` (provided as `false`): whether the holder the driver names is the only one, so the form offers no choice. And `assembly::builtin_strategy` (`AssemblyStrategies::builtin_strategy`, provided as none): the strategy a built-in kit provides by its id. Both for the drivers that left the core for their kits (ADR-0079 wave 11): the container registry's (the delivery kit's) and an assembly strategy's service's (the product kit's). Additions; no item changed.
- `composition::KitConfig`: a kit's file may list `types:`, the tenant types its gears read, which the core adds after the profile's own in types-registry's `config.entities`; a `$id` seeded twice stops the load. The core's profiles seed the core's types only. An addition; no item changed.
- Added `previews`, the screen-previews port: `ScreenPreviews` (with `PreviewsQuery`), the pictures a kit's gear keeps of micro-frontend screens, read as the person through its own routes. The core's studio-user asks every registration whose kit applies (`GET /studio-user/v1/me/screen-previews`); the kit library names no kit.
- Added `signals::PeopleFigures` (with `FiguresQuery`) and `signals::figures`: what a kit's gear counts of an organization's members' work, asked by the core's studio-user (`POST /studio-user/v1/me/people-figures`) for People.
- Added `sources::SourcesChanged` (with `SourcesOf`) and `sources::on_change`: what a kit's gear does when a person changed a tenant's sources, asked by the core's studio-user (`POST /studio-user/v1/me/sources-changed`).
- Added `git_host::GitHostDriver::reads_files` (provided as `false`): whether a repository's files can be read through the host; studio-connector's provider list answers it as `reads_files`.

- Added `mcp::ToolLimit` and `mcp::tool_limits`: how many calls of one tool one person may make in an hour, registered by the gear that serves the tool beside its `ToolSet`. studio-mcp builds its limits from every registration and names no tool; a deployment sets another number per tool (`gears.studio-mcp.config.tool_calls_per_hour`), in place of the core's `spec_checks_per_hour` and `ide_agent_asks_per_hour`. An addition.

- The host binds platform settings to each registered kit. Administrators can replace or retain a write-only credential. Session driver factories receive their configuration at startup and a UUID-scoped private launch store instead of the ClientHub.

- `composition::LinkedKit` is how every built-in kit's manifest reaches Studio, not only a kit's at a git tag: the core compiles no `kit.json` in, so a kit's crate that does not register its own is not a built-in kit. The library lists the linked kits in the order Studio's assembly registers, then the others by slug. No item changed.
- Added `composition::KitConfig` and `composition::kit_configs`: a kit's sections for its gears in the deployment profiles Studio ships (`kits/<slug>/config/<profile>.yaml`), registered by its crate. The core lays a profile over the linked kits' sections for it when it loads the profile; the profiles name no kit's gear.
- Added `git_space::RUNNER_CLUSTER_SECRET_REF` and `SpaceCatalogue::runner_cluster_token` / `SpaceCatalogue::keep_runner_cluster_token` (provided as unavailable): the token of the cluster organizations' CI runners are provisioned on, set by a platform administrator in Studio and kept in credstore by the platform's root, write-only (ADR-0090 §5). An addition.

## [0.3.0]

- Added `events::PublishedKinds` and `events::published_kinds`: the kinds a kit's gear publishes under one prefix, registered by its crate whatever its features. The core's check of the events catalogue reads every registration and names no producer; nothing reads them at run time.
- Added `objects::DeclaredTypes` and `objects::declared_types`: the types a kit's gear declares in the model, registered by its crate for the core's claims test and its declared-types snapshot, which name no kit. Nothing reads them at run time; the gear still declares its types as it starts.
- Moved the catalogue graph's vocabulary out of `catalog_graph`: `catalog_graph::gts` (the catalogue's type ids, instance ids, schemas and nodes) is the kits' shared crate `catalog-graph` (`kits/shared/catalog-graph`, `catalog_graph::gts`), which a kit that keeps records in the catalogue graph links. The port keeps the node and edge shapes (`GtsNode`, `GtsEdge`), the graph-storage families (`OWNED_NODE_FAMILY`, `STATIC_EDGE_FAMILY`) and the neutral type-id helpers (`graph_node_type_id`, `graph_edge_type_id`, `leaf_type_id`). A kit adapts its imports.
- Replaced `CatalogSink`'s snapshot and preview calls (`write_snapshots`, `snapshots`, `write_previews`, `previews`, `delete_previews`) with calls for records kept apart from the nodes, described by the caller: `write_apart`, `read_apart` and `delete_apart` over `catalog_graph::Apart` and `catalog_graph::Kept` (kept by day, or in the graph store whatever the storage). The shared crate's `SnapshotsAndPreviews` gives the old calls back over them. `HeldMoves::snapshot_type` became `HeldMoves::daily`, the description of the records a gear keeps by day, which carries the id the first move into the model gave them, so those ids stay readable.
- Added `catalog_graph::GraphVocabulary`: a vocabulary of catalogue node and edge types, registered by the crate that defines it; the core's graph store registers and lists every linked one and names none.
- Added `access::ServiceOnlyResources` and `access::ServiceSubject`: a kit reserves a family of PDP resource types (by prefix, with the actions allowed) to one service of its own, whose subject it looks up on the ClientHub per request. The core's PDP refuses the family to everybody else, a person whatever their roles or token scopes, and answers the service with the tenant clamp. Removed `access::MirrorSyncSubject`: the Project Git kit, which now links the github-mirror gear, keeps its own lookup of the artifact sync and registers the mirror's family (`github_mirror.`) through the new port.

- Added `access::Privilege`, `access::SeededRole` and `access::declared_privileges`: a kit declares the privileges its gears ask, with the seeded roles that hold each, where it stands in the catalogue and what a screen calls it. The core composes the privilege catalogue and the role ladder a fresh organization is seeded with from its own privileges and the declarations of the kits that are switched on; a switched-off kit contributes nothing.
- Added `access::PlatformPrivilege` and `access::declared_platform_privileges`: a privilege of the platform's tier a kit declares, answering the kinds of the platform's approval queue its gears keep. Held by the platform's administrators and the people a platform administrator named (`reach::TenantReach::set_platform_contributors`); no kit grants it.
- Added `reach::ApprovalAnswer`, `TenantReach::answer_approval` and `TenantReach::reach_answering` (provided as refused), with `reach::answer_approval` and `reach::reach_answering`, and `objects::OrgObjects::close_answered` (provided as not offered): the core's word that a curator answers one open request of the platform's approval queue, the kit gear's own proof of the requesting organization for that answer, and the core taking the request out of the queue. The curator does not reach the organization by it, and it is no proof of the platform's root.
- Added `org::CiPrivilege` and `org::ci_privileges`: the privilege that lets a role choose an organization's CI, registered by the kit that administers its builds. Without one from a switched-on kit, only the owner and a platform administrator may choose.
- Added `metering::Source::Ci` for organization runner time. Exhaustive source matches need an arm for CI.
- Shared `admission` with delivery for `studio.previews.running`. Added branch protection to `GitSpaceProvider` and PR status and link operations to `CiHost`.
- Added `ci::CiHost`, runner operations on `GitSpaceProvider` and registration token storage on `SpaceCatalogue` (ADR-0097).
- Added `merge_policy` inventory entries for principal kinds and independent merge conditions (ADR-0097).
- Added `status::StatusWords`, with `StatusFacts`, `Health`, `Level`, `StatusSignal`, `PathStep` and `Unread`: a kit words its own steps of a project's status path, its signals, the sources it could not read and its stages from the product to running, from the facts every contributor read once. Attached to the kit's parts as `project::ProjectKitParts::words`; the core assembles what the switched-on kits that apply say.
- Added `path::StageState`, `path::KitStage` and `path::DeliveryFacts`, moved from the core's `project_path`: a stage as its kit decides it and what it is decided from.
- Added `rollups::RowContributor`, `rollups::RowSource` and `rollups::RowPart`: a kit fills its columns of a project's row in the portfolio and the projects table, asked once per workspace for all its projects. A column no running kit fills is unknown.
- Added `repository_events`, the repository-event port: `RepositoryEventWork` (with `RepositoryEvent`, `EventConnection` and `RepositoryEventRun`), the run a kit's gear queues when a repository of an organization's Git space moves (a push, a pull request, a check, a CI run), for each project whose source names it. The core receives the signed event, checks it and queues the run on its own proof of the organization, keyed `<key>:<project>:<signature>`; a registration of a gear the deployment does not run queues nothing.
- Added `search`, the search port: `SearchProvider` (with `SearchQuery`, `SearchHit` and `worth_asking`), a kit's search of what its gear holds, read as the person through its own routes. The core's studio-user asks every provider whose kit applies to the organization (`GET /studio-user/v1/me/search`) and answers their hits together; text of fewer than two letters asks nobody.
- Added `signals`, the work-signals port: `WorkSignals` (with `ProjectSignals` and `items_of`), a project's open pull requests and what happened in it as a kit's gear knows them, read as the person through its own routes. The core's studio-user asks every registration whose kit applies to the organization (`GET /studio-user/v1/me/work-signals`); a part that could not be read is named, never nothing.
- Changed `project::ProjectKitParts`: a new field `words` (`None` for a kit that words nothing), and `project::PathStage`: a new field `number`, the stage's place on the path (Sources, the shell's own, is 1). A kit that builds either as a struct literal adds the field.

This release raises the minor. A port that acts in a tenant as Studio takes
the core's proof that the request's subject reaches that tenant instead of
a bare id (below, first), and every kit that calls one adapts.
`project::ProjectKitParts` and `project::PathStage` gain a field each, so a
kit that declares its parts of a project's status adds them.
`runtime::Refusal` gains a variant, `TypeAbsent`, and `Refusal` is not
`#[non_exhaustive]`, so a kit matching it exhaustively has to add an arm;
`audit::AuditEvent` becomes `#[non_exhaustive]`, so a kit that built one as
a struct literal builds it with `AuditEvent::new` and its builders. The
rest is an addition: the new modules and the types moved from the core into
them are new to a kit, and the new trait methods are provided unless said
otherwise. No pin changes.

A kit gear out of process (ADR-0077 Amendment 4; studio-kits §3.23
step 3): the kit-runtime port over REST, so a kit's function runs beside
Studio as it runs inside it. Additions only; the in-process path is
unchanged.

- `runtime_api`, new: both sides of the wire. `register_routes` serves the
  port's routes under `/studio-kits/v1/kit-runtime/` (`reach`, `scope`,
  `project-object`, `objects`, `projects`) over a `Served` (the in-process
  `KitObjects` and `ProjectAccess`, a `KitGearCheck`, and the refusal's
  answer). Each route proves again that the caller reaches the tenant and
  acts as the caller; it never takes a proof or a scope. Also the path
  constants, `GEAR_TOKEN_HEADER` (`x-studio-kit-gear-token`), the reasons
  `KIT_GEAR_UNVERIFIED` and `KIT_GEAR_OTHER_KIT`, and the bodies
  (`KitRuntimeReachDto`, `KitRuntimeScopeDto`, `KitRuntimeObjectDto`,
  `KitRuntimePayloadDto`, `KitRuntimeObjectRowDto`,
  `KitRuntimeObjectListDto`, `KitRuntimeProjectListDto`). With
  `test-support`, `runtime_api::testing::serve` serves the routes on a local
  port over a test's own ports.
- Feature `remote`, new (off by default), for a kit gear's own build:
  - `remote::StudioApi`: Studio's REST API, from `RemoteConfig` (`api_url`;
    the gear's token from `GearTokenSource::File`, by default
    `/var/run/secrets/studio/platform-plane/token`, re-read as it rotates, or
    `GearTokenSource::Env`; `RemoteConfig::from_env` reads `STUDIO_API_URL`,
    `STUDIO_KIT_GEAR_TOKEN`, `STUDIO_KIT_GEAR_TOKEN_FILE`). Every call sends
    the caller's token and the gear's.
  - `remote::RemoteAccess` (`ProjectAccess`, and `reached`, which answers
    `NotReached`) and `remote::RemoteObjects` (`KitObjects`). A proof is made
    only from Studio's answer about that caller and that tenant. Studio's
    refusals come back as the port's: `Forbidden(DOMAIN_EDIT_REQUIRED)`,
    `KitNotInstalled`, otherwise `Answered` with Studio's own problem; no
    answer is 503.
  - `remote::refused` (studio-kits' answer to a `Refusal`) and
    `remote::host`, which reads the remote ports from the ClientHub into a
    `KitHost`.
  - `oop::run` and `oop::Options`: a kit gear's start. It takes the
    process's `Voucher` first, then runs the toolkit's
    `run_oop_with_composition` with authn-resolver and its OIDC plugin
    linked, and puts the remote ports on the ClientHub.
  - It turns on `cf-gears-toolkit`'s `bootstrap` and adds
    `cf-gears-authn-resolver` 0.3.5, `cf-gears-oidc-authn-plugin` 0.6.2 and
    `secrecy` 0.10, the versions Studio links. It does not turn on the
    toolkit's `k8s-auth`: a gear that verifies `kube` platform-plane tokens
    itself turns that on in its own build.

Reachability proofs (ADR-0079 Amendment 3): a kit reaches no organization,
workspace, project, Git space or person its caller does not, by passing an
id to a port.

- `reach`, new. `Reached`: a subject reaches one tenant (`tenant`, the
  subject as the request had it in `caller`, and the subject acting there in
  `acting`). It has no public field, `Default` or `Deserialize`; only the
  core makes one, with the process's one `Voucher` (`Voucher::take` answers
  it once, and the core takes it as it starts). `RunReach`: a background
  run's tenant and the person who asked for the run. `TenantReach`: the
  core's check, which makes them (`reach`, `reach_organization_of`,
  `reach_for_run`), on the ClientHub from the core's studio-organizations,
  with the functions `reach`, `reach_organization_of` and `reach_for_run`
  over it; `NotReached` (`Refused`, `Unavailable`).
- `tasks::TaskContext::reach`: the run's `RunReach`, made by the core's
  dispatcher; `None` in `TaskContext::for_tests`.
- `org`: `acting_in`, `acting_in_org`, `org_of` and `in_org_of` are
  removed; a kit acts in a tenant as a proof's `acting`.
  `OrganizationDirectory::organization` and `name_of` take a `Reached` and
  answer a name only where its subject may see it: a tenant at or under the
  one it reached, any organization for a proof of a vendor organization, and
  a vendor organization's own name to anybody. `AliasResolver`
  (`confirmed_owners`, `confirmed_identities`) and `OrganizationRoster`
  (`active_members`, `display_names`) take a `Reached` in place of an
  organization and answer the active members of its organization only; the
  core keeps its own unbounded reads. `MemberAliases::members_by_alias`
  (new in this release, below) is bounded the same way: it takes a
  `Reached` and names the active members of its organization only.
- `git`: `GitSpaces::space_of` and `open_space` take a `Reached`: the
  organization's own proof, or a vendor organization's.
  `ProjectRemotes::in_org_of` is removed.
- `git_space`: `SpaceCatalogue` is what a Git space provider needs and no
  more, and answers only while a `GitSpaceProvider` is registered and its
  kit runs: `ledger` and `keep_ledger` keep the one ledger (`LEDGER_TYPE`)
  and take no type; `provisioner_secret` and `keep_provisioner_secret`
  (`PROVISIONER_SECRET_REF`) replace `platform_secret` and
  `keep_platform_secret`; `platform_connections`, `platform_connection` and
  `upsert_platform_connection` see and make the provider's kind only, the
  last without a provider argument; `organization_name`,
  `organization_connections` and `create_organization_connection` take a
  `Reached` (and no provider) in place of an organization.
  `GitSpaceProvider::provider`, required: the connection provider its spaces
  are made on.
- `project`: `ProjectCreation::ensure_project` and `ensure_project_in` take
  a `Reached`: the organization's own proof, or a vendor organization's;
  `ensure_project_in` is required. `ProjectPhases::phases_in` takes a
  `Reached` in place of a context and an organization.
- `runtime`: `KitScope::new` takes the `Voucher`, so only the core makes a
  scope. `KitObjects::projects_where` takes a `Reached` in place of a
  context and an organization. `ProjectAccess::reach` answers the `Reached`
  (its `acting` the caller there) in place of a context.
- The core's `records::KitRecords` keeps documents for a kit's gear
  (`composition::KitGear`) only, never a core gear's.
- `tasks`: a run's bookkeeping acts in a tenant on its proof too.
  `TaskQueue::enqueue` takes a `Reached` in place of a context and refuses
  a `NewRun` whose `tenant` is not the tenant it proves
  (`NewRun::within`, new); the run is asked for by the proof's subject.
  `TaskQueue::run`, `request_cancel`, `retry` and `run_by_key`, and
  `RecentRuns::recent_runs` and `runs_of_type`, take a `Reached` in place of
  a tenant and answer only that tenant's runs: a run of another tenant reads
  as gone. A route hands on the proof it acts on; a run its own
  (`RunReach::home`) or the core's proof of another tenant for it
  (`reach_for_run`).
- `tasks::Schedules::find` takes a `Reached` and finds only a schedule kept
  for the tenant it proves: one whose payload names it under
  `SCHEDULE_TENANT_KEY` (`organization_id`), with `kept_for` (both new).
  `ensure` takes a `Reached` in place of a context and keeps the schedule
  for the tenant it proves: a payload naming another tenant is refused, and
  one naming none only on a proof of the platform's root.
- `roadmap::RoadmapCatalog::sync_board` takes a `Reached` in place of a
  context, and refuses a board whose tenant is not the one it proves.
- `reach::RunReach::vouch_scheduled` and `kept_for` (new): a run a
  schedule fired, which nobody asked for, carries the tenant its schedule
  is kept for, and `reach_for_run` proves that tenant and the ones under it
  (its workspaces and projects) for it, and no other. Its proofs are the
  schedule's own subject, so a run it queues on them (the hourly walk
  handed on to its organization, the project syncs that walk queues) is
  the schedule's too and reaches as far: a scheduled registry walk reads
  its organization's projects with nobody asking, and no other
  organization's.
- `derived::request` (and `DerivedViews::request`) take a `Reached` in place
  of a context and a tenant: the view's run is queued in the tenant proven.
- `audit::AuditEvent::in_reached` (new): an act recorded in the tenant a
  proof proves, by its subject. `AuditEvent::by_subject` (new): a gear's
  own act under its own subject id, with no caller's context.
- `records::KitRecords::load` and `save` take a `Reached` besides the
  tenant the document is kept on, which must be one the proof sees (as
  `OrganizationDirectory` sees names: at or under its tenant, any
  organization for a vendor organization's proof, a vendor organization's
  own for any); the core refuses any other (`NotReached::Refused` in the
  error's chain) and writes the document as the gear's own subject, which
  it makes, through the domain model where the type is kept there. A kit no
  longer builds a service identity to keep its own records.
- `reach::TenantReach::as_gear` (provided; the default refuses) with the
  function `reach::as_gear`: the core makes a kit's gear its own service
  identity in a tenant at or under the one a `Reached` proves, for what it
  reads as itself once its own rules decided the caller may (an
  environment's shared connections, the secrets it keeps). A core gear is
  refused, and the platform's root is admitted only on a proof of the root
  itself (a platform administrator's).
- `reach::TenantReach::as_gear_reading_root` (provided; the default
  refuses) with the function `reach::as_gear_reading_root`: the core makes
  a kit's gear a reader of the platform's root, on any proof of its caller,
  for the platform's tier every organization reads (ADR-0042 §1). A
  subject apart from the gear's own, which the core's stores refuse any
  write (the catalogue graph's sink, a domain object's write). A core gear
  is refused.
- `reach::TenantReach::reach_asker` (provided; the default refuses) with
  the function `reach::reach_asker`: the core's proof, for a run, that the
  person who asked for it (`RunReach::asked_by`, recorded by the core) still
  reaches a tenant, its caller and `acting` that person. Refused for a run
  nobody asked for.
- `objects::as_gear` is removed, and `objects::KeptByGear` is a unit
  struct: `KeptByGear::wrap` answers the port's own reach as the gear,
  `OrgObjects::kept_by_gear` (new, provided as `None`), which the core's
  port makes, and the port itself where it has none (a test's double).
- `objects::OrgObjects::submit_approval` and `withdraw_approval`
  (provided; the defaults refuse), with `objects::APPROVAL_REQUEST`,
  `approval_id` and `approval_payload` (new): the platform's approval queue
  (ADR-0042 §4) on the core's proof of the requesting organization. The core
  writes the organization's request in the platform's root as its own, under
  an id and an `organization_id` that are the proven organization's whatever
  the payload says, and takes it out on a proof of the same organization (its
  administrator's, or a curator's acting in it). That proof writes nothing
  else of the platform's tier; a proof of anything but an organization is
  refused. The in-memory double keeps the queue in the root too.
- `ide::StudioSessionDiscoveryClientV1::reach_control_token` (provided as
  `Ok(None)`): a control token's session with the core's proof of its
  tenant, reached by the session's own subject.
- `tasks::EndedByQueue` gains `reach`: the core's proof of the run's tenant,
  vouched for the worker, `None` where the dispatcher could not vouch it.
- `builds::Published` gains `within`, required: the core's proof of the
  project's organization the reporting gear acts on. It no longer derives
  `Default`.

The core names no kit (wave 1 of separating it from the kits): what it
named, the kit now registers. A kit that submits one of these structs adds
the new field:

- `connectors::DriverSlot` gains `source_host`: the driver is a Git host's,
  which the core's repository reads look up beside its own.
  `connectors::source_host_slots` (new) lists those slots.
- `inbox::InboxSource` gains `describes` (what its items are, for the MCP
  tools' descriptions) and `moves_on` (the subject type whose events make
  the Inbox read again); `inbox::InboxToolSource` gains `describes`.
  `inbox::sources` (new) lists the registered sources.
- `org::CiKit` gains `build_on`, where a project's build starts while that
  CI is in force, and `label`, what a person reads for it; `org::ci_kits`
  (new) lists the registered CIs.
- `tasks::TaskHandler::solo` (provided: `false`): a long, tenant-wide task
  type runs on the queue's partition kept for such work.
- `models::SessionEnv` (new): where a session's agents reach their models,
  contributed on the ClientHub by the kit that proxies model calls.

The Constructor Research driver moves into its kit's crate (wave 2c), all
additions:

- `oauth`, new: OAuth 2.0 authorization code with PKCE, as a driver that is
  signed in to uses it (`OAuthClient`, `Pkce`, `Tokens`), moved from the
  core's connector, which re-exports `Pkce` and `Tokens`.
- `connectors::ProviderDriver` gains provided methods for a driver that is
  signed in to, each defaulting to a pasted credential as the core's own
  drivers do: `signs_in`, `takes_pasted_key`, `check_pasted_key`,
  `sign_in_url`, `exchange_code`, `signed_in` and `access_token`; and
  `holder`. `connectors::AccessToken` and `connectors::SignedIn` move from
  the core's driver contract, which re-exports them, and the defaults the
  core's drivers and a kit's share are new: `default_holder`,
  `keep_refresh_token`, `not_signed_in`.

The IDE runtimes and the IDE kit's features move into its crate (wave 2b),
all additions:

- `ide::IdeBridgeGear` (new, collected by `inventory`): a gear that
  registers an `IdeBridge` on the ClientHub, submitted by its kit's crate
  wherever the gear is compiled in; `ide::bridge_linked` says whether the
  build has one.
- `composition::LinkedFeature` (new, collected by `inventory`): a feature of
  a kit's crate that the build was compiled with and that changes what it
  links, which the core lists in the build's description.

Ports for the last three kit gears still in the core (studio-documents,
studio-components-catalog, studio-product; ADR-0079 Amendment 4, #1201), all
additions:

- `derived`: the derived-view port. The shapes, moved from the core's
  `derived_view` (which re-exports them and keeps the mechanism): `ViewSpec`
  (with `needs`, `state_id`, `item_id`), `ViewInput`, `ViewStatus`,
  `ViewState` (with `lost`), `Derived`, `DerivePayload`, `PROJECT_FIELD`,
  `now_rfc3339` and a gear's `Derive`. The mechanism a gear reaches:
  `register(hub, derive)` (its `studio-tasks` run and its recompute after
  every repository sync), `request` and `store`, a `ViewStore`
  (`ensure_types`, `read`, `mark_computing`, `store`), whose records a gear
  reads and keeps as the `acting` of the core's proof of the project's
  organization (`reach::reach_organization_of`); the core answers
  `DerivedViews` once (`DerivedViewsCore`, `inventory`). With no core linked,
  `register` and `request` refuse and `store` is `None`.
- `catalog_graph`: the catalogue-graph port. Its vocabulary `gts` (type ids,
  instance ids, nodes and edges, schemas), the store's contract
  `CatalogSink` with `CatalogNodeView` and `GraphNodeType`, the in-memory
  `MemorySink`, and `HeldNodeTypes` with `ModelEntity`, moved from the
  core's `catalog_graph` (which keeps the graph-storage and model stores);
  `store(hub, gear, StoreChoice)`, the store a gear keeps its nodes in,
  registered with the start-up sweep, answered by the core
  (`CatalogStoresCore`, `inventory`) and a `MemorySink` with no core linked.
  The crate now uses `uuid`'s `v5`.
- `records::note_store` and `records::store_name`: a store a gear's typed
  `storage` setting names, noted for the data-places listing (the core's
  `data_places` re-exports `store_name`).
- `gts_inventory::ProfileDeclaredType`, moved from the core (which
  re-exports it): a type a kit's gear names and the deployment profile
  declares.
- `status`: the project status port. `StatusContributor` (collected by
  `inventory`), `StatusSource` and `StatusPart` with `absorb`, moved from the
  core's `organizations::status_port`, which keeps how the parts are read and
  merged; the facts `SpecQueues`, `ModelFacts`, `FindingFacts`,
  `ProductFacts`, `CheckFacts`, `BuildFacts`, `Pull`, `Deploy` and the
  readings `spec_queues`, `product_facts`, `check_facts` and
  `product_record_facts`, moved from `organizations::{status, status_read}`
  and `project_path` (which re-export them). `StatusPart::delivery` holds the
  delivering kit's stages as `path::ProjectStageDto`; the core reads them into
  its own. `StatusSource::read` takes the core's proof of the project.
- `objects`: `OrgObjects::upsert_in`, `list_in` and `delete`, what a gear
  keeping its records per project or workspace asks, each with the core's
  proof of the scope (a project, a workspace, the organization), which the
  core's port refuses outside the organization the call acts in (provided:
  a port that does not offer them refuses); `KeptByGear`, the port reached as the gear
  itself but for the read access, as the core's `domain_model::port` has it;
  `MemoryObjects`, an organization's objects kept in memory, a double of the
  port for a gear's tests.
- `objects::OrgObjects::aggregate_folds` and `ObjectGroup`: an aggregate's
  groups with the folds its body asks for (`sum`, `avg`, `min`, `max`)
  beside each count, so a gear reads "the newest `created_at` per project"
  and not the rows to find it in (studio-web#1077). Provided: a port that
  does not offer it refuses; the core's port answers it as the gear too
  (`kept_by_gear`).
- Contracts between kits (ADR-0079 Amendment 4, "How kits depend on each other"),
  each answered on the ClientHub by the kit that keeps the data and absent
  without it: `spec_texts` (`SpecTexts`, `SpecText`, `SpecTextsRead`,
  `SpecTextsRefused`), a project's specifications with their text, moved
  from studio-documents' `port`; `spec_needs::CapabilityVocabulary`, an
  organization's capability vocabulary and the platform's built-in one, as
  `CapabilityWords`; `documents::DOCUMENT_TYPE`, the type a document type
  is; `product::ProductProposals` with `ProposalStarted`, a proposal of the
  gears that build a project's product, moved from studio-product's `port`.
  Each that acts in a tenant takes the core's proof of it: `SpecTexts` the
  project's, `organization_vocabulary` and `propose` the organization's.
- `creation`: the creation-step port (ADR-0079 Amendment 4, "Creation
  steps"). `CreationStep` and `CreationField` (collected by `inventory`),
  `CreationStepRun`, `CreationFieldSource`, the run's `Plan` with
  `SourcePick`, `RepositoryPlan`, `ScaffoldPlan`, `PrdPlan` and `KitPick`,
  `MadeRepo`, `StepDone`, `StepError` and `retry`, moved from the core's
  `organizations::{creation_port, project_create}` (which re-export them).
  `CreationStepRun::run` takes the core's proof of the organization the
  project is created in (`Reached`, its `acting` the core's service there)
  in place of a context a step built from the plan's ids.
- `git_host::GitHostDriver` gains two provided methods: `graphql`, one
  GraphQL request answered as the provider sent it, and `set_commit_status`,
  a check said on a commit. Both default to an error; the core's host driver
  answers them as its connector drivers do.
- For studio-components-catalog: `reach::TenantReach::reach_platform`
  (provided; the default refuses) with the function `reach::reach_platform`,
  the core's proof of the platform's root for a platform administrator
  (`org::OrgAuthority::may_administer_platform`) and nobody else.
  `reach::PlatformContribution` with `TenantReach::contribute_to_platform`,
  `platform_contributors` and `set_platform_contributors` (provided, refusing
  or none) and their functions: the core's word that a person contributes to
  the platform's gear repositories, a platform administrator or a person the
  core's own list names, which only a platform administrator sets; and
  `repositories::Repositories::open_platform_gear_repository` (provided,
  refusing), the one repository it opens.
  `catalog_graph::HeldRelations` with `ModelRelation` (collected by
  `inventory`): the relations a gear's node types have and which of its
  types are searchable, so the core's model store names no gear's types.
  `catalog_graph::HeldMoves` (collected by `inventory`, new): what the
  core's model store moves for a gear when it takes the gear's catalogue
  over from the graph store (its snapshot type, and the types an earlier
  move left behind), so that move names no gear's types either.
  `kit_registry`, new: `KitPassport` and `PASSPORT_FILE` (a kit's
  `kit.gdl`), `GearClaims`, moved from the core's `kit_registry` (which
  re-exports them), and `read_passport`, `gear_claims` and `tools_by_gear`,
  answered by the core (`KitRegistryCore`, `inventory`), an error or nothing
  with no core linked. `connectors::Tree` and `connectors::within`, moved
  from the core's `connectors::ownership`: is a tenant at or under an
  organization. `repositories::GEAR_REPOSITORY_PROVIDER`, the provider a
  gear repository's connection is stored under.

The audit's event, its one handle and its catalogue (ADR-0092 D3, D4, D6;
step 1 of `docs/design/studio-kits.md` §3.26):

- `audit::AuditEvent` is `#[non_exhaustive]` and gains `schema` (2), `id`
  (a UUIDv7, made by `AuditEvent::new`), `outcome` (`Outcome`:
  `attempted`, `done`, `refused`, `failed`), `refers_to`, `channel`
  (`Channel`: `ui`, `mcp`, `agent`, `ide`, `service`, `token`, `unknown`)
  with `tool`, `on_behalf_of`, `correlation`, `parties`, `client` and
  `route`; builders `parties` and `on_behalf_of`. It serializes as the
  trail keeps it.
- `audit::Audit`, the one handle every writer holds, moved from the core
  (which re-exports it from `crate::audit`): `Audit::new(hub)` looks the
  recorder up per event, `Audit::fixed(recorder)` is a test's.
  `Audit::attempt` writes a gated action's `attempted` event ahead, within
  `ATTEMPT_DEADLINE` (2 s), retried with the same id, and answers an
  `Attempt` that `done`, `failed` or `refused` closes;
  `Audit::note` writes a noted one. An event not kept is logged and
  counted (`audit::not_kept`); `AuditUnavailable` is what a gated writer
  answers where the edition guarantees the audit.
- `audit::AuditAction` (collected by `inventory`), `Gate` (`Gated`,
  `Noted`), `audit::catalogue`, `audit::declared` and `audit::misuse`:
  each writer declares its actions, their gate, routes and detail keys;
  the handle panics in a debug build (every test) on an action the
  catalogue lacks, a detail key it does not declare, or a gated action
  noted or the reverse, and logs it in a release build.
- `audit::RequestFacts`: what the request being served says (channel,
  MCP tool, correlation id, client address, route), a task-local set by
  `gate::request_facts` for a request and by studio-tasks for a run
  (`RequestFacts::for_run`: channel `service`, the run's id, the person who
  asked); the headers `CHANNEL_HEADER` (`x-studio-channel`),
  `TOOL_HEADER` (`x-studio-tool`) and `REQUEST_ID_HEADER`.
- `audit::AuditRecorder::note`: keep noted events, now or buffered;
  provided as `record`.
- `gate::request_facts`, the layer `gate::gate_api` puts on a router
  besides the trusted-device check; with no core linked, `gate_api` puts
  this one alone.
- `mcp::Api::via` and `mcp::Api::for_tool`: the channel and tool every
  request says; `mcp::call` names the tool, and an `Api` with no channel
  passes on what the request being served said, with its correlation id.
- `org::OrganizationOf`: the organization a tenant belongs to, read as
  Studio, published by the core's studio-organizations.
- The recorder names the event's person through `org::PersonResolver`
  (`resolve_caller`), below.

The audit's guarantee (ADR-0092 D2; step 2 of §3.26):

- `audit::GUARANTEE` (`audit`), the word an edition's file says in
  `guarantees`, and `composition::guaranteed(word)`, which the core answers
  from the deployment's edition: a new field of `composition::Composition`,
  `guaranteed` (submitted by the core only).
- `Audit::attempt` answers `Err(AuditUnavailable)` where the audit is
  guaranteed and the attempt is not kept (no recorder, the store down, the
  deadline passed); the writer changes nothing and answers
  `audit::AUDIT_UNAVAILABLE` (503), `AuditUnavailable::detail` being what
  it says. Without the guarantee nothing changes. `Audit::guaranteed(on)`
  sets the guarantee for a test; `Audit::is_guaranteed` reads it.

The dormant refusal, one across the core, every gear and every MCP tool
(ADR-0070 Amendment 1, #1203):

- `model::TypeAbsence` (`Dormant` and `NotInstalled`, each naming the type
  and its kit) with its rule, `TypeAbsence::on_write` and
  `TypeAbsence::on_read`, and `ModelType::write_refusal` and
  `ModelType::read_refusal` over the effective model; the codes
  `DOMAIN_TYPE_DORMANT` and `DOMAIN_TYPE_NOT_INSTALLED`.
- `runtime::Refusal::TypeAbsent`: a kit's function hands the refusal back
  and studio-kits answers it as the domain model does. A write the core
  refuses for a dormant type now reaches a kit's function as this, no
  longer as `Forbidden(DOMAIN_EDIT_REQUIRED)`. A new variant of a public
  enum: a kit matching `Refusal` exhaustively adds an arm.

For the Vendor code kit's whole-project share (ADR-0086 Amendment 1):

- `project::ProjectCreation`, `NewProject` and `NewProjectSource`: a kit
  creates a project in an organization as Studio (the core's project
  creation run), under an id it chooses, so asking again extends the project
  made before instead of making another.
- `project::ProjectConfigs::source_connections` (provided: none) and
  `SourceConnection`: a project's sources with the connection each is read
  through.
- `project::ProjectCreation::ensure_project_in`: the project in a workspace
  of the organization the kit chose, the vendor's workspace in the company
  (ADR-0086 Amendment 3).

For the Gitea kit's crate (`gitea-kit`, ADR-0090 §1, #1201): a source
host's driver and the Git spaces it provisions, the connection records
still the core's:

- `git_host`: the Git-host driver port. `GitHostDriver`, a
  `connectors::ProviderDriver` that also reads and writes repositories
  (repositories, issues, pull requests, files, tree, branches, tags,
  repositories created, CI runs, jobs, logs and artifacts, a file written, a
  workflow started), each method provided with the core's default;
  registered with `register_git_host` through the core's
  `GitHostRegistrar`. What a source host answers, moved from the core's
  driver contract (which re-exports each where it was): `RemoteRepo`,
  `RemoteIssue`, `RemotePullRequest`, `RemoteFile`, `RemoteFileList`,
  `RemoteFileText`, `RepoTree`, `RepoTreeEntry`, `WrittenFile`,
  `CreatedRepository`, `RemoteWorkflowRun`, `RemoteWorkflowJob`,
  `RemoteBuildArtifact`, `DownloadTarget`, `DownloadNeedsProxy`, and
  `NumberRef` and `RefKind` (an issue's parent, moved from the core's
  reference resolver).
- `git_space::SpaceCatalogue` and `CatalogueConnection`: the core's
  connection catalogue as a Git space provider writes through it, every
  call as studio-connector (its ledger on the platform's root, the
  platform's connections of its kind and its provisioning secret, an
  organization's name and connections and an organization connection
  created under the core's proof, the organization a caller reaches).
  Published on the ClientHub by the core's studio-connector.
- `org::OrgAuthority::may_administer_platform`: whether the caller is a
  platform administrator, answered by the core's studio-user. A provided
  method answering `false`, so an authority written before it still builds.

New ports for the Reports kit's crate (`org-reports-kit`, #1201), all
additions:

- `roadmap`: the roadmap board as the components catalogue reads it, moved
  from the core's `components_catalog` (which re-exports each item):
  `RoadmapCatalog` (on the ClientHub, filled by the catalogue), `BoardSource`
  (the core's `RoadmapSource`), `RoadmapFields` (its `stage` and
  `commitment` now public), `UnreadBoard` and `unread_boards`,
  `ComponentValues`, and the pure readings `readiness_of` with
  `ReferenceReadinessDto`, `ReferenceDemandDto`, `ReferenceAxisDto`, and
  `group_of`.
- `objects`: an organization's domain objects as a gear keeps and mirrors
  them, `OrgObjects` (`upsert`, `list`, `query`, `ensure_type`,
  `put_objects`, `remove_objects`; on the ClientHub, filled by the core's
  studio-domain-model); `TypeNeed`, `OwnedObject` and `StoredObject`, moved
  from the core's `domain_model::port` (which re-exports them).
- `git`: `RepositoryFiles` and `RepositoryFile`, one file read from a
  repository through a tenant's connection (filled by the core's
  studio-connector).
- `org`: `AliasResolver` and `OrganizationRoster`, the people directory of
  one organization, under the core's proof (published by the core's
  `user_profile` under `IDENTITY_INSTANCE_ID`).
- `records`: `keeps_in_model`, whether a gear keeps a kind of its data in the
  domain model (its `storage.<kind>` setting), and `StoreNotes`, where the
  core notes it.
- `gts_inventory`: `GtsSchemas` (collected, with `sets`), `entry`,
  `TYPES_REGISTRY`, `GRAPH_STORAGE`, `BOOT_FAILS`, `WARN_AND_CONTINUE`: the
  GTS documents a gear contributes to the offline inventory, moved from the
  core's `gts_inventory` (which re-exports them).

New ports for the delivery kit's crate (`delivery-kit`, studio-environments
and the Kubernetes connector plugin, #1201), all additions. The crate now
also depends on `base64`, `hex` and `sha2`, and on `reqwest`'s `stream`:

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

New ports for the Spec mapping kit's crate (`spec-mapping-kit`, the
studio-spec-mapping gear, #1201), all additions:

- `catalogue`: the catalogue port. `ComponentCatalog` (the components and
  their profiles, a project's code dependencies, its own gears and its
  clones' commits, the engine's completion; filled by the core's components
  catalogue), moved from the core with `CodeUnreadable` and `EngineChange`;
  its new provided method `registry_gears` answers the organization's
  registry as it bears on a project (`RegistryGears`, `RegistryStates`,
  `ComponentSet`), `None` by default. `offered`, `STATE_REJECTED`,
  `STATE_MERGED`, `STATE_DEPRECATED` and `TIER_PLATFORM`,
  `TIER_ORGANIZATION`, `TIER_PROJECT`, whose values the core's constants now
  take. The precedence of a component's sources, moved from the core's
  `components_catalog::values` (which re-exports it): `resolve`,
  `from_crate`, `to_field_val`, `Values`, `LEGACY_KEYS`.
- `spec_needs`: the document-capability port. `SpecNeeds` (a project's
  workspace, its vocabulary as `CapabilityWords`, its documents' needs;
  filled by studio-documents) with `DeclaredCapability`,
  `DeclaredRequirement` and `CapabilitySource`; `MappingDecisionStore` and
  `MappingDecision` (filled by studio-artifact-ingest). Moved from the core,
  which re-exports each where it was.
- `spec_reading`: the reading hook. `SpecReader` (collected: the kit's
  `inferred_capabilities` and `declared_requirements`), the two functions the
  documents gear calls through it, answering nothing without a reader, and
  `InferredCapability`, the shape the documents gear keeps in its index.

New ports for the Project Git kit's crate (`project-git-kit`, the
studio-artifact-ingest gear moved out of the core, #1201), all additions.
The crate now also depends on `futures-util` and `gts`:

- `git_host::SourceHosts`: every source host's driver this build links
  (`drivers`), whether a connection or a token's connection is the
  caller's to use (`ensure_owned`, `ensure_secret_owned`), whether it reads
  with the platform's token (`platform_auth`), and a connection opened as
  the caller (`open`); filled by the core's studio-connector.
  `GitHostDriver` gains the listing methods the sync reads (comments,
  commits, workflows, releases, review threads, a page of issues), provided
  with the defaults the core's driver had, and the `Remote*` records move
  in.
- `sources`: a project's source record as its config lists it, moved from
  the core's `project_sources`, and `SourceConnections` (the sources
  resolved to their connections, one connection by id, read as the caller;
  filled by studio-organizations).
- `checkout`, `git_checkout` and `references`: a project's checkout on this
  server, the working copy it reads and the one resolver of references,
  moved from the core's `project_checkout` and
  `connectors::{clone, references}`.
- `artifacts` (what the sync answers other gears, moved from its
  `port.rs`), `rollups` (moved from studio-organizations), `synced` (the
  repository-synced event) and `documents` (the path rules a sync and
  studio-documents share).
- `objects`: `OrgObjects::read_access` with `ObjectAccess` and
  `ObjectAccessDenied`, `check_put`, `link_objects`, `aggregate`,
  `relations` and `search`, provided; `as_gear`, moved from the core's
  `domain_model::port`.
- `claims::SyncClaims`, `org::MemberAliases` and `AttributedMember`,
  `access::MirrorSyncSubject`, `inbox::InboxSource`,
  `project::ProjectPathOwner`, `connectors::NotOwned`, and
  `overview::{STUCK_DAYS, median}`, moved from the core.

For the product kit's crate (studio-product, ADR-0079 Amendment 4, #1201),
all additions: the contracts between it and the components kit, and the
core's ports it writes and reads through.

- `gears`, contracts between kits, each answered on the ClientHub by the kit
  that keeps the data and absent without it: `GearEngine` (the Gearbox
  engine over the platform's corpus: its catalogue, facts, completion, a
  checkout of a `CorpusSource`, and the layer that reads the gear
  repositories in on the way into a route; `engine` and `with_gear_roots`
  over the hub), `ProjectGears` (a project's gear repository and picks) and
  `GearWrites` (Declare it, Create a gear, Publish and a tag, each write on
  the core's proof of the tenant it acts in; every method provided and
  refusing), answered by studio-product; `OrganizationGearRepository` (an
  organization's gear repository, on the organization's proof), answered by
  studio-components-catalog. With them `CorpusSource`, `DeclarationSpec`,
  `NewGear`, `ScaffoldOutcome`, `ScaffoldFailure`, `OrganizationGearRepo`
  and `declaration_manifest`, moved from studio-product.
- `source_roles`: what a project's sources are for besides being cloned
  (`description_home`, `publish_source`, `gears_source`) and the config
  edits that move a role (`fold_gear_repo`, `set_gears_here`,
  `mark_only`), moved from the core's `project_sources` (which re-exports
  them).
- `assembly`: the assembly strategies the kits provide (`ProvidedStrategy`,
  `STRATEGY_CONTRACTS`, moved from the core's kit registry), read through
  the core's `AssemblyStrategies` (`builtin`, `applying`, `not_installed`),
  answered once by the core (`AssemblyStrategiesCore`, `inventory`); with no
  core linked, no strategy and no refusal.
- `repositories`: a repository read and written through the connection that
  reaches it, for a kit's gear that writes code. `Repositories` (`open`,
  `public`, `create`, `ensure_owned`, `locate`, `gear_repositories`, each
  that uses a connection on the core's proof of the tenant it acts in), on
  the ClientHub from the core's studio-connector, opens a `RepositoryAccess`
  (the reads, a commit of many files, a branch, a pull request, a tag, an
  issue, the clone credentials). `FileToWrite`, `OpenedPullRequest`,
  `CreatedIssue` and `GearRepositorySource`, moved from the core's
  connector (which re-exports them). A separate port, so `GitHostDriver`
  does not grow. `Repositories::platform_gear_repositories` (required): the
  platform root's own gear repositories, read by the core as the platform
  with no proof, so a kit never acts in the root for its corpus; and
  `is_source_id`, the rule a gear repository's source id follows, moved from
  the core's connector.
- `connectors::ConnectionCatalog::list`: a tenant's connections with their
  options, read as the caller (provided; none without a core), and
  `assembly::{SERVICE_PROVIDER, SERVICE_STRATEGY_OPTION}`, how an assembly
  service's connection is named, moved from the core's connector: what the
  gear-match finds a strategy's service by.

For the Limits kit's crate (`quotas-kit`, the studio-quotas gear moved out
of the core, ADR-0085), an addition:

- `admission`: the admission port, moved from the core's `admission` (which
  re-exports it). `AdmissionPort` (`reserve`, `commit`, `release`,
  `give_back`, `debit`, `state`), registered on the ClientHub by the kit
  that counts an organization's limits, and `Admission`, the handle a
  creating gear asks through (`new`, `fixed`, `none`): with no port it
  admits everything and holds nothing. With them `Allocation` (and
  `proven_by`), `Lease`, `Verdict`, `Refusal`, `LimitsUnavailable`,
  `LimitState`, `resources::{SESSIONS_RUNNING, PREVIEWS_RUNNING}` and the
  codes `LIMIT_EXHAUSTED` and `LIMITS_UNAVAILABLE`. A reservation, a debit
  and a read of the limits take the core's proof of the organization
  (`Reached`); an allocation of another organization than the proof's is
  unavailable, never counted. What follows a granted reservation (`commit`,
  `release`, `give_back`) names what was granted and no caller. The core's
  sessions and the delivery kit's previews ask through it.

## [0.2.0]

The kit crates of wave 3 (#1201). A kit has to adapt to it, so the minor
rises: the crate now pins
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
- `gate`: the one above.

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

[Unreleased]: https://github.com/constructorfabric/studio-web/compare/studio-kit-ports-v0.2.0...HEAD
[0.3.0]: https://github.com/constructorfabric/studio-web/compare/studio-kit-ports-v0.2.0...HEAD
[0.2.0]: https://github.com/constructorfabric/studio-web/compare/studio-kit-ports-v0.1.0...studio-kit-ports-v0.2.0
[0.1.0]: https://github.com/constructorfabric/studio-web/releases/tag/studio-kit-ports-v0.1.0
