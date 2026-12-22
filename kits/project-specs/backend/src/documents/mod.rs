//! studio-documents — document management gear.
//!
//! Document **types** are registered in the platform types-registry; each type
//! carries a template (markdown skeleton), a section checklist and structural
//! conformance rules ([`model`], [`validate`]). Documents are created at the
//! **workspace** level and inherited by projects: the storage scope is always
//! the workspace tenant, and a document's `project_id` column (NULL =
//! workspace-level) distinguishes project-owned from inherited — so inheritance
//! is a cheap column filter, not a cross-tenant read.
//!
//! Storage is the gear's own database (`toolkit_db`/sea-orm + migrations), the
//! same shape as `studio-credstore-pg`; the caller's access to a workspace or
//! project tenant is authorized through account-management, as `studio-kits`
//! does for its project routes.

mod approvals;
mod brief;
mod classify;
// The store tests' PostgreSQL comes from `test-support` (`crate::test_pg`).
#[cfg(all(test, feature = "test-support"))]
mod confirm_types_tests;
mod creation_steps; // its part of a project's creation (ADR-0079)
mod cypilot;
mod data;
#[cfg(all(test, feature = "test-support"))]
mod data_tests;
mod delivery;
mod entity;
pub(crate) mod gts;
mod inbox; // review requests in a person's Inbox (the Inbox port, ADR-0079)
pub(crate) mod intake;
mod mcp;
mod migrations;
pub(crate) mod model;
mod model_table;
/// The Specs block of an organization's Overview (ADR-0079 §4).
pub mod overview_block;
mod parts;
mod paths;
/// The automatic spec pipeline after a sync (specs → model → mapping → product).
mod pipeline;
pub(crate) mod port;
mod pr_checks;
mod process_store;
mod quality;
mod reading; // what a document needs, read through the Spec mapping kit's hook
mod remarks;
mod repo;
#[cfg(all(test, feature = "test-support"))]
mod repo_tests;
mod rest;
mod review_guide;
mod review_store;
mod row_part; // its columns on a project's row (ADR-0079)
mod service;
mod sources_flight;
mod spec_model;
mod spec_rows;
mod spec_texts;
mod stamp;
mod status_part; // its part of a project's status (ADR-0079)
#[cfg(all(test, feature = "test-support"))]
mod sync_analysis_tests;
mod uploads;
mod validate;

use std::sync::{Arc, OnceLock};

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::context::GearCtx;
use toolkit::contracts::{DatabaseCapability, RestApiCapability};
use toolkit_db::DBProvider;
use tracing::{info, warn};
use types_registry_sdk::{RegisterResult, TypesRegistryClient};

use repo::DocumentsRepo;
use service::{DocumentsService, SyncAnalysis};

// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-documents",
        order: 20,
        tools: mcp::tools,
    }
}

// What these tools are for, in studio-mcp's `instructions`.
inventory::submit! {
    studio_kit_ports::mcp::Instruction {
        gear: "studio-documents",
        order: 10,
        phrase: "a project's domain model (what its documents say, `project_domain_model_*`)",
    }
}

/// Every type this gear declares in the model: its tables' rows, their
/// chunks, the review records and the process's.
fn declared_types() -> Vec<studio_kit_ports::objects::TypeNeed> {
    let mut out = data::table_needs();
    out.push(model_table::chunk_need("studio-documents"));
    out.push(process_store::stage_need());
    out.push(process_store::capability_need());
    out.extend(review_store::needs());
    out.extend(pipeline::VIEW.needs());
    out
}

// For the core's claims and model snapshot tests.
inventory::submit! {
    studio_kit_ports::objects::DeclaredTypes {
        gear: "studio-documents",
        types: declared_types,
    }
}

/// The `review_request.*` kinds this gear publishes on `studio-events`.
fn review_event_kinds() -> Vec<String> {
    rest::review_event_kinds()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

// Registered for the core's check against the events catalogue
// (`docs/events-catalog.md`), which names no producer.
inventory::submit! {
    studio_kit_ports::events::PublishedKinds {
        gear: "studio-documents",
        prefix: "review_request.",
        kinds: review_event_kinds,
    }
}

/// `gears.studio-documents.config`.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct DocumentsConfig {
    /// Have Spec Quality analyse the documents a source sync found new or
    /// changed, recording the findings without anybody pressing a button.
    /// Does nothing while Spec Quality has no key.
    pub analyze_on_sync: bool,
    /// The most documents one sync has analysed.
    pub analyze_on_sync_max_documents: usize,
    /// Where each kind of the gear's data is kept (ADR-0066).
    pub storage: StorageConfig,
}

/// Per kind of data, the storage strategy: `model` keeps it as domain
/// objects in the graph, `tables` in this gear's own database.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    /// The process catalogue's stages and capabilities.
    pub process: process_store::ProcessStorage,
    /// Review requests, the verdicts on them, and decisions.
    pub reviews: review_store::ReviewStorage,
    /// Documents, bindings, verdicts, the project domain model, parts, delivery scopes.
    pub documents: model_table::TableStorage,
}

impl Default for DocumentsConfig {
    fn default() -> Self {
        Self {
            analyze_on_sync: true,
            analyze_on_sync_max_documents: 50,
            storage: StorageConfig::default(),
        }
    }
}

/// The privilege that reads an organization's documents (ADR-0019 §2).
pub const VIEW_PRIVILEGE: &str = "document.view";
/// The privilege that changes them.
pub const EDIT_PRIVILEGE: &str = "document.edit";

// The kit declares the privileges its gears ask (ADR-0079 §4): the core
// offers them, and seeds a fresh organization's roles with them, while the
// kit is on.
inventory::submit! {
    studio_kit_ports::access::Privilege {
        kit: "project-specs",
        id: VIEW_PRIVILEGE,
        order: 500,
        roles: &[
            studio_kit_ports::access::SeededRole::Admin,
            studio_kit_ports::access::SeededRole::Editor,
            studio_kit_ports::access::SeededRole::Viewer,
        ],
        group: "Documents",
        label: "View documents",
    }
}
inventory::submit! {
    studio_kit_ports::access::Privilege {
        kit: "project-specs",
        id: EDIT_PRIVILEGE,
        order: 510,
        roles: &[
            studio_kit_ports::access::SeededRole::Admin,
            studio_kit_ports::access::SeededRole::Editor,
        ],
        group: "Documents",
        label: "Edit documents",
    }
}

/// Document management gear.
#[toolkit::gear(
    name = "studio-documents",
    deps = [account_management, types_registry],
    capabilities = [db, rest]
)]
#[derive(Default)]
pub struct StudioDocumentsGear {
    service: OnceLock<Arc<DocumentsService>>,
}

#[async_trait]
impl toolkit::Gear for StudioDocumentsGear {
    #[tracing::instrument(skip_all, fields(module = "studio-documents"))]
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        // Stand down (rather than fail the whole boot) when no database is
        // configured, the same shape studio-credstore-pg uses when its key is
        // absent: the gear stays inert and registers no routes, so a profile
        // that has not provisioned `studio_documents` still boots. Add a
        // `database:` section to the studio-documents gear config to enable it.
        let db_raw = match ctx.db_required() {
            Ok(db) => db,
            Err(e) => {
                warn!(
                    "studio-documents: no database configured — gear inert (no document routes). \
                     Add a `database:` section (server + dbname) to enable it: {e}"
                );
                return Ok(());
            }
        };
        let db = Arc::new(DBProvider::<anyhow::Error>::new(db_raw.db()));
        let repo = Arc::new(DocumentsRepo::new(db));

        let account_management = ctx.client_hub().get::<dyn AccountManagementClient>()?;

        // Register the document GTS types (the two base types plus the built-in
        // catalogue) for discovery. Best-effort: registration is not required for
        // the gear to function (it has its own storage), so a registry that is
        // unavailable or rejects a schema must not take the whole backend down.
        match ctx.client_hub().get::<dyn TypesRegistryClient>() {
            Ok(registry) => match registry.register(gts::type_schemas()).await {
                Ok(results) => {
                    if let Err(e) = RegisterResult::ensure_all_ok(&results) {
                        warn!("studio-documents: some document types were not registered: {e}");
                    }
                }
                Err(e) => warn!("studio-documents: type registration failed: {e}"),
            },
            Err(e) => {
                warn!("studio-documents: types-registry unavailable, skipping registration: {e}")
            }
        }

        let config: DocumentsConfig = ctx.config_or_default()?;
        for (kind, store) in [
            (
                "process",
                studio_kit_ports::records::store_name(config.storage.process),
            ),
            (
                "reviews",
                studio_kit_ports::records::store_name(config.storage.reviews),
            ),
            (
                "documents",
                studio_kit_ports::records::store_name(config.storage.documents),
            ),
        ] {
            studio_kit_ports::records::note_store("studio-documents", kind, &store);
        }
        let service = Arc::new(
            DocumentsService::new(repo, account_management)
                .with_hub(ctx.client_hub())
                .with_process_storage(config.storage.process, ctx.client_hub())
                .with_review_storage(config.storage.reviews, ctx.client_hub())
                .with_documents_storage(config.storage.documents, ctx.client_hub())
                .with_sync_analysis(config.analyze_on_sync.then(|| SyncAnalysis {
                    hub: ctx.client_hub(),
                    max_documents: config.analyze_on_sync_max_documents.max(1),
                })),
        );

        for mover in service.movers() {
            studio_kit_ports::records::register(mover);
        }

        // Offer classification to whoever walks a repository. Registered here,
        // in `init`, so it is on the hub before any gear's REST phase resolves
        // it; a deployment without this gear's database never gets here, and
        // the consumer treats an absent client as "do not classify".
        ctx.client_hub()
            .register::<dyn port::DocumentClassifier>(service.clone());
        // The portfolio's document count, for whoever composes the rollup.
        ctx.client_hub()
            .register::<dyn port::DocumentCounter>(service.clone());
        // What each ingested file is called, for whoever lists what happened
        // to it. Registered beside the count and absent the same way.
        ctx.client_hub()
            .register::<dyn port::BindingNames>(service.clone());
        // Where a Spec Quality run records the gate verdicts it reads itself.
        ctx.client_hub()
            .register::<dyn port::AnalysisRecorder>(service.clone());
        // What a project's specifications need, for the spec-mapping gear.
        ctx.client_hub()
            .register::<dyn port::SpecNeeds>(service.clone());
        // Whether a caller reaches a project, for a kit's own crate (Spec
        // graph, which requires this kit).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::project::ProjectReach>(service.clone());
        // The organization's capability vocabulary, for the catalogue's
        // registry to bound a model's suggestion by.
        ctx.client_hub()
            .register::<dyn port::CapabilityVocabulary>(service.clone());
        // A new project's first document, for its creation run
        // (studio-organizations).
        ctx.client_hub()
            .register::<dyn port::ProjectDocuments>(service.clone());
        // A project's specifications with their text, for studio-product's
        // gear match (the matcher reads them as files).
        ctx.client_hub()
            .register::<dyn port::SpecTexts>(Arc::new(spec_texts::SpecTextsPort::new(
                service.clone(),
                ctx.client_hub(),
            )));

        // The project's spec pipeline (`pipeline`): one run per project after
        // each repository sync, through the derived-view port.
        studio_kit_ports::derived::register(
            ctx.client_hub(),
            Arc::new(pipeline::SpecPipeline::new(
                ctx.client_hub(),
                service.clone(),
            )),
        )?;

        self.service
            .set(service)
            .map_err(|_| anyhow::anyhow!("studio-documents already initialized"))?;
        info!("studio-documents: initialized");
        Ok(())
    }
}

impl DatabaseCapability for StudioDocumentsGear {
    fn migrations(&self) -> Vec<Box<dyn toolkit_db::sea_orm_migration::MigrationTrait>> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Vec::new();
        }
        use toolkit_db::sea_orm_migration::MigratorTrait;
        migrations::Migrator::migrations()
    }
}

#[async_trait]
impl RestApiCapability for StudioDocumentsGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
        }
        // Inert when no database was configured (see `init`): return the router
        // unchanged rather than failing the boot.
        let Some(service) = self.service.get().cloned() else {
            warn!("studio-documents: not initialized (no database) — no routes registered");
            return Ok(studio_kit_ports::gate::gate_api(router));
        };
        let router = rest::register_routes(router, openapi, service, ctx.client_hub());
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check, through the claims
        // port.
        let claims = ctx
            .client_hub()
            .get::<dyn studio_kit_ports::claims::RouteClaims>()
            .map_err(|_| {
                anyhow::anyhow!(
                    "studio-documents: the kit registry's route claims are not on the ClientHub; \
                     the writes the Specs kit claims would go unchecked"
                )
            })?;
        Ok(studio_kit_ports::gate::gate_api(
            claims.with_claimed_routes(router, "studio-documents"),
        ))
    }
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (ADR-0079 §5), and the core lists no kit's
// domain.
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-documents",
        kit: "project-specs",
    }
}
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-documents") }
