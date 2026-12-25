//! The ports a Constructor Studio kit's backend uses (ADR-0079, issue #1158).
//!
//! A kit's gears live in a crate of their own that depends on this crate and
//! on external crates only. Everything here is something the core and a kit
//! must both name:
//!
//! - [`access`]: a service identity a gear vouches for in the PDP
//!   ([`access::ServiceRule`]), the metadata types only a gear writes
//!   ([`access::GearHeldMetadata`]), and the privileges a kit's gears ask,
//!   which the core composes the catalogue and the seeded role ladder from
//!   ([`access::Privilege`]), and the platform's privileges a kit declares,
//!   answering its kinds of the platform's approval queue
//!   ([`access::PlatformPrivilege`]);
//! - [`admission`]: the admission port -- whether an organization may run
//!   one more of something within its limits ([`admission::AdmissionPort`],
//!   filled by the kit that counts them), asked through one handle
//!   ([`admission::Admission`]) on the core's proof of the organization,
//!   and the give-back when it ends;
//! - [`audit`]: who did what ([`audit::AuditEvent`]), written through one
//!   handle ([`audit::Audit`]) as each gear's catalogue declares it
//!   ([`audit::AuditAction`]), with what the request said
//!   ([`audit::RequestFacts`]), and kept by the audit kit's
//!   [`audit::AuditRecorder`];
//! - [`builds`]: a project's build records ([`builds::BuildRecords`],
//!   [`builds::BuildRecord`]), kept by the delivery kit, and a pipeline's
//!   published images handed to it ([`builds::record_published`]);
//! - [`claims`]: the core's check of a kit's claimed write routes
//!   ([`claims::RouteClaims`]), and whether a kit applies where a call acts
//!   ([`claims::KitGate`]);
//! - [`catalog_graph`]: the catalogue-graph port -- the store's contract
//!   ([`catalog_graph::CatalogSink`]) over the nodes and edges it keeps
//!   ([`catalog_graph::GtsNode`], [`catalog_graph::GtsEdge`]) and the
//!   records kept apart from them ([`catalog_graph::Apart`]), the types a
//!   vocabulary gives the graph store ([`catalog_graph::GraphVocabulary`]),
//!   the node types and relations each gear writes
//!   ([`catalog_graph::HeldNodeTypes`], [`catalog_graph::HeldRelations`]),
//!   what the core's model store moves for a gear
//!   ([`catalog_graph::HeldMoves`]) and the store a gear keeps its nodes in
//!   ([`catalog_graph::store`]), the core's. The vocabulary itself is the
//!   kits' shared crate's (`kits/shared/catalog-graph`);
//! - [`catalogue`]: the catalogue port -- the components a specification is
//!   matched against and a project's code ([`catalogue::ComponentCatalog`]),
//!   and the rule that says which source answers a component's field
//!   ([`catalogue::resolve`]);
//! - [`cli`]: a `studio-backend` subcommand a kit brings
//!   ([`cli::CliCommand`]), run before the configuration is read;
//! - [`clones`]: how a clone or fetch of a project's source went
//!   ([`clones::CloneOutcomes`]);
//! - [`composition`]: which kit a gear belongs to ([`composition::KitGear`]),
//!   the API domain it serves ([`composition::ApiDomain`]), and whether it
//!   starts in this deployment ([`composition::gear_on`],
//!   [`composition::stands_down`]), answered by the core through a hook,
//!   the features of a kit's crate the build was compiled with
//!   ([`composition::LinkedFeature`]), and the sections a kit gives its
//!   gears in the deployment profiles Studio ships
//!   ([`composition::KitConfig`]);
//! - [`tasks`]: the background-work contract (a [`tasks::TaskHandler`] and
//!   its process-wide registry) and the queue's client traits
//!   ([`tasks::TaskQueue`], [`tasks::RecentRuns`]) as the ClientHub has them;
//! - [`creation`]: the creation-step port -- a kit's step of a project's
//!   creation ([`creation::CreationStep`]) and a field its configuration
//!   starts with ([`creation::CreationField`]), run by the core on its proof
//!   of the project's organization, with the run's plan
//!   ([`creation::Plan`]);
//! - [`connectors`]: the connector-driver port -- a kit's driver of a
//!   provider ([`connectors::ProviderDriver`], [`connectors::register_drivers`]),
//!   pasted or signed in to ([`connectors::ProviderDriver::signs_in`], with
//!   [`oauth`]), and the model-provider keys a caller reaches through AI connections
//!   ([`connectors::ModelKeys`]), and every tenant's connections as a kit
//!   reads and checks them ([`connectors::ConnectionCatalog`]);
//! - [`gate`]: the layer on a gear's API ([`gate::gate_api`]): the
//!   installation's trusted-device check and the request's facts the audit
//!   reads;
//! - [`events`]: a studio event ([`events::StudioEvent`]) and the
//!   `studio-events` channel it is published on
//!   ([`events::StudioEventPublisher`]); the kinds a kit's gear publishes,
//!   which it registers for the core's check of the events catalogue
//!   ([`events::PublishedKinds`]);
//! - [`derived`]: the derived-view port -- what a gear computes from a
//!   project's synced repositories and keeps ([`derived::ViewSpec`],
//!   [`derived::Derive`]), registered, queued and read through the core's
//!   mechanism ([`derived::register`], [`derived::request`],
//!   [`derived::store`]);
//! - [`delivery`]: delivery figures per component of a repository
//!   ([`delivery::ComponentDelivery`]), answered by the kit that analyses
//!   repositories, asked by a catalogue;
//! - [`git`]: the Git connections a kit reads and writes repositories
//!   through ([`git::GitConnections`]), published on the ClientHub by the
//!   core's studio-connector; a project's sources as Studio's Git remote
//!   serves them ([`git::ProjectRemotes`]) and who hears a push
//!   ([`git::PushListener`]); one file of a repository read through a
//!   connection ([`git::RepositoryFiles`]);
//! - [`git_host`]: the Git-host driver port -- a kit's driver of a source
//!   host ([`git_host::GitHostDriver`], [`git_host::register_git_host`]) and
//!   what such a host answers ([`git_host::RemoteRepo`], ...);
//! - [`git_space`]: an organization's Git space on the installation's Git,
//!   as the core's Connections and Admin screens ask for it
//!   ([`git_space::GitSpaceProvider`]), provided by a kit (Gitea's,
//!   ADR-0090 §1), and the core's connection catalogue the provider writes
//!   through ([`git_space::SpaceCatalogue`]);
//! - [`gts_inventory`]: the GTS documents a gear registers, contributed to
//!   the assembly's offline inventory ([`gts_inventory::GtsSchemas`]);
//! - [`inbox`]: a kind of item of the MCP `inbox` tool a kit lists
//!   ([`inbox::InboxToolSource`]);
//! - [`ide`]: the IDE a session runs ([`ide::IdeRuntime`]), what the core
//!   asks of it ([`ide::IdeBridge`]), whether the build links a gear that
//!   answers it ([`ide::IdeBridgeGear`]) and a session's control endpoint
//!   ([`ide::StudioSessionDiscoveryClientV1`]);
//! - [`ide_boundary`]: the IDE boundary policy a session gets (#1146): the
//!   installation's ceiling ([`ide_boundary::BoundaryCeiling`]), an
//!   organization's narrowing ([`ide_boundary::OrganizationBoundary`]) and
//!   how they join ([`ide_boundary::narrow`]);
//! - [`kit_registry`]: what the core's kit registry says of the kits and the
//!   gears -- a kit's passport ([`kit_registry::read_passport`]), the
//!   built-in kits' claims on a gear ([`kit_registry::gear_claims`]) and the
//!   MCP tools by gear ([`kit_registry::tools_by_gear`]);
//! - [`mcp`]: the MCP port -- a gear's tools ([`mcp::ToolSet`]), how a tool
//!   reaches Studio ([`mcp::Api`]), and this backend's API as a caller
//!   ([`mcp::api_as`]);
//! - [`metering`]: the cost-metering port -- what a gear meters
//!   ([`metering::UsageRecord`]), the handle it records through
//!   ([`metering::Usage`]), the recorder a use goes to
//!   ([`metering::UsageRecorder`]), and an organization's spend as the costs
//!   kit says it ([`metering::CostMeter`]);
//! - [`metrics`]: the repository half of an organization's metrics board
//!   ([`metrics::RepositoryMetricsSource`]), said by the kit that analyses
//!   repositories;
//! - [`model`]: the domain-model port -- an organization's effective model
//!   as a kit reads it, every piece marked with its layer
//!   ([`model::DomainModel::effective`]), and a kit's own layer brought in
//!   step ([`model::DomainModel::contribute`]), shaped for ADR-0070's
//!   layers;
//! - [`models`]: the model-provider port -- Studio's one way out to a model
//!   provider ([`models::ModelProviders`]), and the model names a session's
//!   agents ask for ([`models::SessionModelNames`]);
//! - [`objects`]: an organization's domain objects as a gear keeps and
//!   mirrors them ([`objects::OrgObjects`]); the types a kit's gear declares
//!   in the model, registered for the core's tests
//!   ([`objects::DeclaredTypes`]);
//! - [`oauth`]: the sign-in a driver signed in to makes -- OAuth 2.0
//!   authorization code with PKCE ([`oauth::OAuthClient`], [`oauth::Pkce`],
//!   [`oauth::Tokens`]);
//! - [`org`]: whether an organization is a vendor ([`org::OrganizationVendors`]), the build
//!   place its CI starts a project from ([`org::OrganizationCi`]), the
//!   privilege that chooses its CI ([`org::CiPrivilege`]), its
//!   projects ([`org::ProjectsOf`]), who may administer it, or the
//!   platform ([`org::OrgAuthority`]), who is in it
//!   ([`org::OrganizationRoster`]), whose a confirmed external identity
//!   is ([`org::AliasResolver`]), the organization a tenant belongs to
//!   ([`org::OrganizationOf`]) and the person behind a caller
//!   ([`org::PersonResolver`]);
//! - [`reach`]: the reachability proof -- a subject reaches a tenant, a
//!   value only the core makes ([`reach::Reached`], [`reach::Voucher`]) and
//!   the core's check that makes it ([`reach::TenantReach`]); every port that
//!   acts in a tenant other than the caller's takes one; and the core's word
//!   that a curator answers an open request of the platform's approval queue
//!   ([`reach::ApprovalAnswer`]);
//! - [`overview`]: the Overview port -- a block a kit puts on an
//!   organization's Overview ([`overview::OverviewBlock`]);
//! - [`pagination`]: the `?offset=&limit=` pair every list takes;
//! - [`path`]: a project's path from its product to running -- stages 5-9,
//!   which the kits decide ([`path::KitStage`]) and the core assembles over
//!   a kit's steps ([`path::DeliveryPath`]), and what a project's status
//!   reads of the delivery kit ([`path::ProjectDeliveryStages`],
//!   [`path::ProjectDeployments`]);
//! - [`product`]: a project's product description as Studio keeps it
//!   ([`product::ProductDescriptions`]), and a file written into the
//!   project's repository ([`product::ProjectFiles`]);
//! - [`registry`]: how the server logs in to a container registry, what it
//!   holds and copying between registries by digest
//!   ([`registry::RegistryAccess`], [`registry::Oci`]), every address checked
//!   by [`url_guard`];
//! - [`records`]: documents a gear keeps on a tenant, as itself
//!   ([`records::KitRecords`]), or through account-management with their
//!   records kept as domain objects ([`records::client_for`]), moved into
//!   the model at start ([`records::TenantMover`]); whether a gear keeps a
//!   kind of its data in the model ([`records::keeps_in_model`]);
//! - [`roadmap`]: the roadmap board as the components catalogue reads it
//!   ([`roadmap::RoadmapCatalog`]), what the Reports kit draws over;
//! - [`project`]: a project as a kit reads it -- whether the caller reaches
//!   it ([`project::ProjectReach`]), its sources and their synced files
//!   ([`project::ProjectSources`]), its configuration
//!   ([`project::ProjectConfigs`]), its sources' history
//!   ([`project::SourceHistory`]), every project's phase in an
//!   organization ([`project::ProjectPhases`]), its repository and this
//!   server's checkouts of its sources ([`project::ProjectRepository`],
//!   [`project::SourceCheckouts`]), and which kit owns which
//!   part of its status and path, with its words for it
//!   ([`project::ProjectKitParts`]);
//! - [`url_guard`]: the check every configured URL a credential goes to
//!   passes ([`url_guard::check_url`]);
//! - [`spec_needs`]: the document-capability port -- what a project's
//!   specifications need, as the documents gear indexes them
//!   ([`spec_needs::SpecNeeds`]), the decisions members record on the
//!   gears proposed for them ([`spec_needs::MappingDecisionStore`]), and an
//!   organization's capability vocabulary
//!   ([`spec_needs::CapabilityVocabulary`]);
//! - [`spec_texts`]: a project's specifications with their text
//!   ([`spec_texts::SpecTexts`]), answered by the kit that keeps its
//!   documents, for a gear that sends them elsewhere;
//! - [`spec_reading`]: the reading hook -- how a document is read for what
//!   it needs ([`spec_reading::SpecReader`]), the Spec mapping kit's rule the
//!   documents gear runs when it indexes a document;
//! - [`spec_quality`]: the spec-quality port -- the batch analysis a Specs
//!   gear queues and what it records ([`spec_quality::RecordSpec`]), and the
//!   seams the run records through ([`spec_quality::AnalysisRecorder`],
//!   [`spec_quality::SpecFindingWriter`]);
//! - [`runtime`]: the kit-runtime port -- a built-in kit's function, whose
//!   routes studio-kits mounts ([`runtime::KitFunction`]), and its kit's
//!   state in a project ([`runtime::KitObjects`]);
//! - [`runtime_api`]: the same port over REST, for a kit gear beside Studio
//!   -- the routes studio-kits serves it ([`runtime_api::register_routes`])
//!   and the check of the gear that calls them
//!   ([`runtime_api::KitGearCheck`]); with the feature `remote`, `remote`,
//!   the port's implementations that call them, and `oop`, a kit gear's
//!   start out of process (`oop::run`).
//! - [`artifacts`]: the artifacts port -- what the sync of a project's
//!   repositories answers other gears ([`artifacts::RepoFileReader`],
//!   [`artifacts::ArtifactFiles`], [`artifacts::DeliveryEvidence`],
//!   [`artifacts::OpenPullRequests`], [`artifacts::ProjectWork`]), filled by
//!   the Project Git kit's studio-artifact-ingest;
//! - [`checkout`]: a project's one checkout of each source on this server
//!   ([`checkout::ProjectCheckout`], [`checkout::SourceCheckout`]), and
//!   [`git_checkout`], the working copy on disk it reads (clone, fetch,
//!   walk), which the core's studio-connector names too;
//! - [`documents`]: the documents port -- what a sync hands the documents
//!   gear ([`documents::DocumentClassifier`], [`documents::BindingNames`])
//!   and the rule of what path could hold a document
//!   ([`documents::is_prose_path`]); the type a document type is
//!   ([`documents::DOCUMENT_TYPE`]);
//! - [`previews`]: the screen-previews port -- the pictures a kit's gear
//!   keeps of micro-frontend screens ([`previews::ScreenPreviews`]), read by
//!   the core's kit library;
//! - [`references`]: the one resolver of references (ADR-0047 §3)
//!   ([`references::find`]);
//! - [`repository_events`]: the repository-event port -- the run a kit
//!   queues when a repository of an organization's Git space moves
//!   ([`repository_events::RepositoryEventWork`]), queued by the core on its
//!   proof of the organization;
//! - [`rollups`]: the rollup counts port -- the columns a kit fills on a
//!   project's row in the portfolio and the projects table
//!   ([`rollups::RowContributor`], [`rollups::RowPart`]), and the counters
//!   its gear publishes ([`rollups::DocumentCounter`],
//!   [`rollups::ArtifactCounter`], [`rollups::RowSignalSource`]);
//! - [`search`]: the search port -- what a kit's gear finds for a person's
//!   words ([`search::SearchProvider`]), asked by the core's Search beside
//!   its own places;
//! - [`session_api`]: the Studio routes an IDE session may call through its
//!   `/studio-api` bridge where the edition guarantees closed session egress
//!   ([`session_api::SessionApiRoutes`], declared by the core and by each kit
//!   for its own gears' routes, #1330);
//! - [`signals`]: the work-signals port -- where people work on a project,
//!   as a kit's gear knows it ([`signals::WorkSignals`]): the open pull
//!   requests and what happened, read by the core's People, and what it
//!   counts of the members' work ([`signals::PeopleFigures`]);
//! - [`sources`]: a project's repositories as its configuration lists them
//!   ([`sources::ProjectSource`], [`sources::parse`]) and what resolves their
//!   connections ([`sources::SourceConnections`]), and what a kit's gear
//!   does when a person changed them ([`sources::SourcesChanged`]);
//! - [`synced`]: who is told that a repository's sync has finished
//!   ([`synced::RepositorySynced`], [`synced::notify`]);
//! - [`status`]: the project status port -- a kit's facts about a project's
//!   status and delivery path ([`status::StatusContributor`],
//!   [`status::StatusPart`]), merged by the core, and its words for them:
//!   its steps, signals and stages ([`status::StatusWords`]), assembled by
//!   the core.
//!
//! The core re-exports each item from the module it used to live in, so its
//! own code names them as before.
//!
//! **Versions.** A kit in its own repository depends on this crate by a git
//! tag of the Studio repository, `studio-kit-ports-v<version>` (#1200), and
//! names the Studio versions it runs in with `studio` in its `kit.json`.
//! [`VERSION`] is this crate's; `CHANGELOG.md` beside it says what each
//! release changed.

pub mod access;
pub mod admission;
pub mod artifacts;
pub mod assembly;
pub mod audit;
pub mod builds;
pub mod catalog_graph;
pub mod catalogue;
pub mod checkout;
pub mod ci;
pub mod claims;
pub mod cli;
pub mod clones;
pub mod composition;
pub mod connectors;
pub mod creation;
pub mod delivery;
pub mod derived;
pub mod documents;
pub mod events;
pub mod gate;
pub mod gears;
pub mod git;
pub mod git_checkout;
pub mod git_host;
pub mod git_space;
pub mod gts_inventory;
pub mod ide;
pub mod ide_boundary;
pub mod inbox;
pub mod kit_registry;
pub mod mcp;
pub mod merge_policy;
pub mod metering;
pub mod metrics;
pub mod model;
pub mod model_guard;
pub mod models;
pub mod oauth;
pub mod objects;
#[cfg(feature = "remote")]
pub mod oop;
pub mod org;
pub mod overview;
pub mod pagination;
pub mod path;
pub mod previews;
pub mod product;
pub mod project;
pub mod pull;
pub mod reach;
pub mod records;
pub mod references;
pub mod registry;
#[cfg(feature = "remote")]
pub mod remote;
pub mod repositories;
pub mod repository_events;
pub mod roadmap;
pub mod rollups;
pub mod runtime;
pub mod runtime_api;
pub mod search;
pub mod session;
pub mod session_api;
pub mod signals;
pub mod source_roles;
pub mod sources;
pub mod spec_needs;
pub mod spec_quality;
pub mod spec_reading;
pub mod spec_texts;
pub mod status;
pub mod synced;
pub mod tasks;
pub mod transfers;
pub mod url_guard;

/// This crate's version, the `<version>` of its release tag
/// (`studio-kit-ports-v<version>`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
