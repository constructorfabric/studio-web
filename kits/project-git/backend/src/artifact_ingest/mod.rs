//! studio-artifact-ingest — pull issues, pull requests and files from a
//! connector source into the graph as typed GTS nodes.
//!
//! Three channels feed the artifact graph: the connector API (issues, pull
//! requests) and files. Files are read from the project's ONE checkout of the
//! source on this server, `{root}/{project_id}/{dir}` -- under
//! `STUDIO_WORKSPACES_ROOT`, the directory the IDE works in, or, when that is
//! unset (a cluster), under `STUDIO_ARTIFACT_WORKDIR` -- which the sync fetches, or clones when
//! nobody has, and marks at the commit it read (`refs/studio/synced`). Only
//! the sync fetches it; every other gear reads it through
//! [`port::ProjectCheckout`], never the provider. Without a project, or when
//! that clone fails, our own legacy shallow clone (`STUDIO_ARTIFACT_WORKDIR`,
//! opt-in), otherwise the connector tree API (metadata only). Entities are normalized to `gts.cf.studio.artifact.*`
//! instances with deterministic ids and upserted into a graph store (an
//! in-memory store, readable back by the portal, until the real
//! `hypothesis/graph-storage` adapter lands).

mod activity;
mod builds; // builds the IDE reports, and Build in CI (ADR-0045)
mod ci_runs;
mod clone_status; // whether each project source could be cloned, and why not (#1071)
mod comment_threads;
mod download_gate; // a build output's download held under build protection (#1306)
mod entity;
/// The rollups' reads over the core's domain model, for its guards on what
/// the portal's reads cost (studio-web#1077).
#[cfg(feature = "test-support")]
pub mod for_tests;
mod graph;
#[cfg(feature = "graph")]
pub(crate) mod graph_backend;
pub(crate) mod gts;
mod hosts; // the source hosts a sync reads through (studio_kit_ports::git_host)
mod inbox; // pull requests in a person's Inbox (the Inbox port, ADR-0079)
mod index;
mod item_comments; // comments read item by item, resumable across runs
mod languages; // which languages a tree is written in, linguist-style
mod listing_cursor; // where the listings got to, resumable across runs
mod mcp;
mod source_languages; // each project source's languages, once per synced commit
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-artifact-ingest",
        order: 120,
        tools: mcp::tools,
    }
}
// Detaching a project's source: after studio-organizations' sources (80),
// before its connections (90), where the pipeline asks for it.
inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-artifact-ingest",
        order: 85,
        tools: mcp::source_tools,
    }
}

/// Every type this gear declares in the model.
fn declared_types() -> Vec<studio_kit_ports::objects::TypeNeed> {
    model_store::needs()
}

// For the core's claims and model snapshot tests.
inventory::submit! {
    studio_kit_ports::objects::DeclaredTypes {
        gear: "studio-artifact-ingest",
        types: declared_types,
    }
}
mod detach_task; // a source taken out of a project as one run (#1042)
mod ingest_task;
/// What an `artifact.ingest` run is queued with, which a push queues too
/// (`crate::refresh`).
pub(crate) use ingest_task::{IngestPayload, TASK_TYPE as INGEST_TASK_TYPE};
mod migrations;
mod mirror_access; // the GitHub mirror's resources, the sync's alone, told to the PDP (#1094)
mod mirror_identity; // who the sync is to the GitHub mirror (#1094)
mod mirror_sync;
mod model_store;
mod outputs; // what the builds produced: CI artifacts and releases
/// The Delivery block of an organization's Overview (ADR-0079 §4).
pub mod overview_block;
mod paging; // a provider's listing walked to its end
pub mod port;
mod pr_links; // pull request → file links, resumable across runs
mod pull_request_waits;
mod read_access; // `/nodes` and `/runs` read what `domain.view` admits (ADR-0035)
mod rest;
mod row_signals; // its answer to the rollup counts port (ADR-0079)
mod service;
mod status_part; // its part of a project's status (ADR-0079)

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, anyhow};
use async_trait::async_trait;
use axum::Router;
use credstore_sdk::CredStoreClientV1;
use serde::Deserialize;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::{DatabaseCapability, RestApiCapability};
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};
use types_registry_sdk::{RegisterResult, TypesRegistryClient};

use graph::InMemoryGraphStore;
use service::IngestService;
use studio_kit_ports::git_host::GitHostDriver;

/// `gears.studio-artifact-ingest.config`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct ArtifactIngestConfig {
    /// Where each kind of this gear's data is kept (ADR-0066 §8a).
    pub storage: ArtifactStorageConfig,
    /// How the repository syncs themselves run.
    pub ingest: IngestRunConfig,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct IngestRunConfig {
    /// Repository syncs one process runs at once, 1..=8 (clamped). Each
    /// sync holds its own peak in memory, so more is faster for several
    /// repositories at the price of a higher peak; one is what #563 settled
    /// on after the OOM kills of studio-web#561.
    pub parallel: usize,
}

impl Default for IngestRunConfig {
    fn default() -> Self {
        Self { parallel: 1 }
    }
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct ArtifactStorageConfig {
    /// The artifact graph: `model` (domain objects, the default) or `graph`
    /// (the gear's own graph types).
    pub artifacts: model_store::ArtifactStorage,
}

#[toolkit::gear(
    name = "studio-artifact-ingest",
    deps = [types_registry, credstore],
    capabilities = [db, rest]
)]
#[derive(Default)]
pub struct StudioArtifactIngestGear {
    /// `None` inside the `OnceLock` = booted without a driver → routes 503.
    service: std::sync::OnceLock<Option<Arc<IngestService>>>,
    /// The artifact index (see [`index`]). `None` = no database configured,
    /// and every listing reads the graph as it did before the index existed.
    index: std::sync::OnceLock<Option<Arc<index::ArtifactIndex>>>,
    /// The last clone of each project source (see [`clone_status`]), kept in
    /// the same database. `None` = no database: nothing is recorded and the
    /// route answers 503.
    clone_status: std::sync::OnceLock<Option<Arc<clone_status::CloneStatusStore>>>,
    /// The languages of each project source (see [`source_languages`]), in
    /// the same database. `None` = no database: the route answers 503.
    source_languages: std::sync::OnceLock<Option<Arc<source_languages::SourceLanguagesStore>>>,
}

#[async_trait]
impl Gear for StudioArtifactIngestGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        // Register the artifact GTS type schemas (idempotent — same documents
        // every boot). The rest of the wiring — drivers, credstore, and the
        // graph store — is resolved in the REST phase, where every gear is
        // initialized: the graph-storage client must not be fetched in `init`,
        // which has no ordering guarantee against the graph-storage gear.
        let registry = ctx.client_hub().get::<dyn TypesRegistryClient>()?;
        let results = registry.register(gts::type_schemas()).await?;
        RegisterResult::ensure_all_ok(&results)?;
        info!("studio-artifact-ingest: types registered");

        // How many syncs run at once, fixed for the life of the process.
        let config: ArtifactIngestConfig = ctx.config_or_default()?;
        let parallel = ingest_task::set_ingest_parallel(config.ingest.parallel);
        info!(
            parallel,
            "studio-artifact-ingest: repository syncs run at once"
        );

        // The index is optional in the same way studio-events' log is: without
        // a `database:` section nothing is lost but speed, so the gear says so
        // and carries on reading the graph.
        let (index, clones, languages) = match ctx.db_required() {
            Ok(db) => {
                info!(
                    "studio-artifact-ingest: artifact index enabled — scoped listings read Postgres"
                );
                (
                    Some(Arc::new(index::ArtifactIndex::new(db.db()))),
                    Some(Arc::new(clone_status::CloneStatusStore::new(db.db()))),
                    Some(Arc::new(source_languages::SourceLanguagesStore::new(
                        db.db(),
                    ))),
                )
            }
            Err(e) => {
                warn!(
                    "studio-artifact-ingest: no database configured — no artifact index, every \
                     listing walks the graph, and no clone status is kept. Add a `database:` \
                     section (server + dbname) to enable them: {e}"
                );
                (None, None, None)
            }
        };
        let _ = self.index.set(index);
        // Where the code paths that clone a project's sources say how it went.
        if let Some(clones) = &clones {
            ctx.client_hub()
                .register::<dyn port::CloneOutcomes>(clones.clone());
        }
        let _ = self.source_languages.set(languages);
        let _ = self.clone_status.set(clones);
        Ok(())
    }
}

impl DatabaseCapability for StudioArtifactIngestGear {
    fn migrations(&self) -> Vec<Box<dyn toolkit_db::sea_orm_migration::MigrationTrait>> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Vec::new();
        }
        use toolkit_db::sea_orm_migration::MigratorTrait;
        migrations::Migrator::migrations()
    }
}

/// Resolve the artifact graph store. Prefers the real graph-storage gear (when
/// the `graph` feature is on and its client is published); otherwise the
/// in-memory fallback so the pipeline still runs and the portal still shows
/// what was ingested.
fn build_graph_store(ctx: &GearCtx) -> Arc<dyn graph::GraphStore> {
    #[cfg(feature = "graph")]
    {
        match ctx
            .client_hub()
            .get::<dyn graph_storage_sdk::GraphStorageClientV1>()
        {
            Ok(client) => {
                info!(
                    "studio-artifact-ingest: using the graph-storage gear as the artifact graph store"
                );
                return Arc::new(graph_backend::GraphStorageBackend::new(client));
            }
            Err(e) => warn!(
                error = %e,
                "studio-artifact-ingest: graph-storage client unavailable — using the in-memory store"
            ),
        }
    }
    let _ = ctx;
    Arc::new(InMemoryGraphStore::default())
}

/// A directory path from an env var, `~`-expanded, or `None` if unset/empty.
fn resolve_dir(env: &str) -> Option<PathBuf> {
    let raw = std::env::var(env).ok()?;
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return Some(PathBuf::from(home).join(rest));
    }
    Some(PathBuf::from(raw))
}

#[derive(Default, Deserialize)]
struct IngestGearConfig {
    #[serde(default)]
    client_credentials: ClientCredentialsConfig,
    #[serde(default)]
    mirror_base_url: String,
}

#[derive(Default, Deserialize)]
struct ClientCredentialsConfig {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

fn platform_client(ctx: &GearCtx) -> anyhow::Result<Option<service::PlatformClient>> {
    let cfg: IngestGearConfig = ctx.config_or_default()?;
    let creds = cfg.client_credentials;
    if creds.client_id.trim().is_empty() {
        return Ok(None);
    }
    let mirror_base_url = checked_mirror_base_url(&cfg.mirror_base_url)?;
    let authn = ctx
        .client_hub()
        .get::<dyn authn_resolver_sdk::AuthNResolverClient>()?;
    info!(client_id = %creds.client_id, "studio-artifact-ingest: a connection with platform_auth reads with this client's token");
    let identity = Arc::new(mirror_identity::MirrorSyncIdentity::new(
        authn,
        creds.client_id,
        creds.client_secret,
    ));
    // Published for the Studio PDP, which lets this identity, and no person,
    // reach the GitHub mirror's resources (#1094), through this kit's
    // registration with the access-rules port (`mirror_access`, ADR-0079 §4).
    let sync: Arc<dyn mirror_access::MirrorSyncSubject> =
        Arc::<mirror_identity::MirrorSyncIdentity>::clone(&identity);
    ctx.client_hub()
        .register::<dyn mirror_access::MirrorSyncSubject>(sync);
    Ok(Some(service::PlatformClient {
        identity,
        mirror_base_url,
    }))
}

fn checked_mirror_base_url(raw: &str) -> anyhow::Result<String> {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Ok(String::new());
    }
    let url = reqwest::Url::parse(raw)
        .with_context(|| format!("studio-artifact-ingest.mirror_base_url `{raw}` is not a URL"))?;
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    match url.scheme() {
        "https" => Ok(raw.to_string()),
        "http" if loopback => Ok(raw.to_string()),
        scheme => Err(anyhow!(
            "studio-artifact-ingest.mirror_base_url `{raw}` must be https:// unless it points at \
             this host (localhost, 127.0.0.1 or ::1); the platform token must not travel over {scheme}"
        )),
    }
}

/// The root every project checkout lives under, `{root}/{project_id}/{dir}`
/// (`port::ProjectCheckout`), in this order:
///
/// 1. `STUDIO_WORKSPACES_ROOT` when it is set: the IDE's sessions clone there
///    too (compose, or a cluster with `sessions.sharedWorkspaces`), so the
///    sync and the IDE share one checkout;
/// 2. otherwise the clone volume (`STUDIO_ARTIFACT_WORKDIR`): on a cluster
///    whose sessions keep volumes the backend cannot mount, it is the only
///    disk of the backend's own that outlives a restart (the chart's
///    `backend.artifactClone` claim). The project layout sits beside the
///    legacy `{secret_ref}__{owner_repo}` clones without colliding: a
///    project id is a UUID, never a `__`-joined key;
/// 3. otherwise the session gear's default, `~/.cf-studio-workspaces`.
fn checkout_root(
    workspaces_root: Option<PathBuf>,
    work_root: Option<&std::path::Path>,
    home_default: Option<PathBuf>,
) -> Option<PathBuf> {
    workspaces_root
        .or_else(|| work_root.map(std::path::Path::to_path_buf))
        .or(home_default)
}

/// `$HOME/<rel>`, or `None` when `$HOME` is unset.
fn resolve_home_relative(rel: &str) -> Option<PathBuf> {
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(rel))
}

#[async_trait]
impl RestApiCapability for StudioArtifactIngestGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
        }
        // The source hosts' drivers, as the core's studio-connector keeps
        // them (`studio_kit_ports::git_host::SourceHosts`). A provider whose
        // plugin is not linked is not among them.
        let mut drivers: HashMap<String, Arc<dyn GitHostDriver>> = HashMap::new();
        if let Ok(hosts) = ctx
            .client_hub()
            .get::<dyn studio_kit_ports::git_host::SourceHosts>()
        {
            for d in hosts.drivers() {
                drivers.insert(d.provider().to_string(), d);
            }
        }

        let service = if drivers.is_empty() {
            warn!(
                "studio-artifact-ingest: no connector driver plugins registered — \
                 /sync will answer 503"
            );
            None
        } else {
            let credstore = ctx.client_hub().get::<dyn CredStoreClientV1>()?;
            let graph = build_graph_store(ctx);
            let graph: Arc<dyn graph::GraphStore> = match self.index.get().cloned().flatten() {
                Some(index) => Arc::new(index::IndexedGraphStore::new(graph, index)),
                None => graph,
            };
            // The target scheme (ADR-0066 §8a): the artifacts are domain
            // objects, and the store above only answers until a tenant's have
            // moved.
            let config: ArtifactIngestConfig = ctx.config_or_default()?;
            let held = Arc::new(model_store::ModelGraphStore::new(graph, ctx.client_hub()));
            let in_model = config.storage.artifacts == model_store::ArtifactStorage::Model;
            // Where its artifacts are kept, noted with the core as a core
            // gear's setting is (the records port).
            let store = format!("{:?}", config.storage.artifacts).to_lowercase();
            for notes in inventory::iter::<studio_kit_ports::records::StoreNotes> {
                (notes.note)("studio-artifact-ingest", "artifacts", &store);
            }
            studio_kit_ports::records::register(Arc::new(model_store::ArtifactMover {
                store: held.clone(),
                returning: !in_model,
            }));
            let graph: Arc<dyn graph::GraphStore> = if in_model {
                info!("studio-artifact-ingest: artifacts are kept as domain objects");
                Arc::new(model_store::ModelGraph(held))
            } else {
                // Kept in the graph store: what the model holds moves back.
                Arc::new(model_store::ReturningGraph(held))
            };

            // The clone volume (off unless STUDIO_ARTIFACT_WORKDIR is set):
            // where the legacy shallow clones live, and the root of the
            // project checkouts when no workspaces root is named (below).
            let mut work_root_failure = None;
            let work_root = match resolve_dir("STUDIO_ARTIFACT_WORKDIR") {
                Some(path) => match std::fs::create_dir_all(&path) {
                    Ok(()) => {
                        // Kept even when it cannot be written: the clones
                        // already in it still read.
                        work_root_failure = service::writable(&path);
                        match &work_root_failure {
                            Some(why) => {
                                tracing::error!(dir = %path.display(), why, "studio-artifact-ingest: the own-clone volume cannot be written — every clone will fail")
                            }
                            None => {
                                info!(dir = %path.display(), "studio-artifact-ingest: fallback own-clone volume enabled")
                            }
                        }
                        Some(path)
                    }
                    Err(e) => {
                        warn!(dir = %path.display(), error = %e, "studio-artifact-ingest: fallback work dir not usable");
                        None
                    }
                },
                None => None,
            };

            // The root of every project checkout (`port::ProjectCheckout`),
            // chosen once here: see `checkout_root`.
            let workspaces_root = checkout_root(
                resolve_dir("STUDIO_WORKSPACES_ROOT"),
                work_root.as_deref(),
                resolve_home_relative(".cf-studio-workspaces"),
            );
            if let Some(r) = &workspaces_root {
                info!(dir = %r.display(), "studio-artifact-ingest: project checkouts live under this root");
            }

            // studio-documents, if this deployment runs it. Resolved here, in
            // the REST phase, where every gear has initialized — the same
            // reason the graph client is not fetched in `init`. Absent is a
            // normal state: the gear stands down without a database, and a
            // repository then syncs without being classified.
            let classifier = match ctx
                .client_hub()
                .get::<dyn studio_kit_ports::documents::DocumentClassifier>()
            {
                Ok(c) => {
                    info!(
                        "studio-artifact-ingest: studio-documents wired — a sync decides what every file it reads is"
                    );
                    Some(c)
                }
                Err(e) => {
                    warn!(error = %e, "studio-artifact-ingest: studio-documents unavailable — files stay unclassified");
                    None
                }
            };

            Some(Arc::new(
                IngestService::new(
                    credstore,
                    drivers,
                    graph,
                    classifier,
                    workspaces_root,
                    work_root,
                )
                .with_work_root_failure(work_root_failure)
                .with_connectors(hosts::Connectors::new(ctx.client_hub()))
                .with_kits(ctx.client_hub())
                .with_platform(platform_client(ctx)?)
                .with_clone_outcomes(
                    self.clone_status
                        .get()
                        .cloned()
                        .flatten()
                        .map(|s| s as Arc<dyn port::CloneOutcomes>),
                )
                .with_source_languages(self.source_languages.get().cloned().flatten())
                // A project's artifacts live in its organization's model,
                // whoever syncs or reads them (a platform administrator's
                // home is the root): acted in on the core's proof that the
                // caller reaches it, asked of the core's check on the hub.
                .with_orgs(Some(ctx.client_hub())),
            ))
        };

        // A sync is an `artifact.ingest` run on studio-tasks — durable,
        // cancellable, retried with backoff. Registered here because the
        // service it needs is built here, and refused loudly if something else
        // has claimed the task type.
        if let Some(service) = &service {
            studio_kit_ports::tasks::register(Arc::new(ingest_task::IngestTask::new(Arc::clone(
                service,
            ))))?;
            // Detaching a source writes the project's config and prunes what
            // was synced from it, in one run. Without account-management there
            // is no config to write, and the route answers 503 for want of
            // the task type.
            match ctx
                .client_hub()
                .get::<dyn account_management_sdk::AccountManagementClient>()
            {
                Ok(am) => {
                    studio_kit_ports::tasks::register(Arc::new(detach_task::DetachTask::new(
                        ctx.client_hub(),
                        Arc::new(detach_task::InProcess::new(am, Arc::clone(service))),
                    )))?
                }
                Err(e) => {
                    warn!(error = %e, "studio-artifact-ingest: account-management unavailable — sources cannot be detached")
                }
            }
        }

        // Offer the checkout to whoever owns the documents in it.
        //
        // The documents gear knows which files are specs and what type each is;
        // what it has never had is their text, because nobody stores it: the
        // graph keeps an excerpt and a binding keeps a path. Without this the
        // only thing that could join the two was the browser, which read the
        // files out through REST and posted them back to be analysed.
        if let Some(service) = &service {
            ctx.client_hub()
                .register::<dyn port::RepoFileReader>(service.clone());
            // The project's one checkout of each source, at the commit the
            // last sync read: what every gear reads a project's repository
            // from, instead of the provider.
            ctx.client_hub()
                .register::<dyn port::ProjectCheckout>(service.clone());
            // The portfolio's finding count, for whoever composes the rollup.
            ctx.client_hub()
                .register::<dyn port::ArtifactCounter>(service.clone());
            // The projects table's review and source columns, likewise
            // (the core's rollup counts port).
            ctx.client_hub()
                .register::<dyn studio_kit_ports::rollups::RowSignalSource>(service.clone());
            // A project's issues, pull requests and commits, for the documents
            // gear to link to the requirements they name.
            ctx.client_hub()
                .register::<dyn port::ProjectWork>(service.clone());
            // CI runs and review waits, for the stage gates (#782).
            ctx.client_hub()
                .register::<dyn port::DeliveryEvidence>(service.clone());
            // A project's builds by id, for the gear that deploys them (ADR-0048).
            ctx.client_hub()
                .register::<dyn port::BuildRecords>(service.clone());
            // Open pull requests and who they wait on, for the organization's overview.
            ctx.client_hub()
                .register::<dyn port::OpenPullRequests>(service.clone());
            // The ingested files, for the gear that decides what each one is.
            ctx.client_hub()
                .register::<dyn port::ArtifactFiles>(service.clone());
            // Where a Spec Quality run writes the findings it records itself.
            ctx.client_hub()
                .register::<dyn port::SpecFindingWriter>(service.clone());
            // Where the spec-mapping gear keeps a member's mapping decisions.
            ctx.client_hub()
                .register::<dyn port::MappingDecisionStore>(service.clone());
        }

        // Retain for the process lifetime; the router also owns a clone.
        let _ = self.service.set(service.clone());
        let router = rest::register_routes(router, openapi, service, ctx.client_hub());
        let router = clone_status::register_routes(
            router,
            openapi,
            self.clone_status.get().cloned().flatten(),
            ctx.client_hub(),
        );
        let router = source_languages::register_routes(
            router,
            openapi,
            self.source_languages.get().cloned().flatten(),
            self.service
                .get()
                .cloned()
                .flatten()
                .map(|s| s as Arc<dyn port::ProjectCheckout>),
            ctx.client_hub(),
        );
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check.
        Ok(studio_kit_ports::gate::gate_api(match ctx
            .client_hub()
            .get::<dyn studio_kit_ports::claims::RouteClaims>(
        ) {
            Ok(claims) => claims.with_claimed_routes(router, "studio-artifact-ingest"),
            Err(_) => router,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{checked_mirror_base_url, checkout_root};
    use std::path::{Path, PathBuf};

    #[test]
    fn checkout_root_is_the_workspaces_root_when_set() {
        assert_eq!(
            checkout_root(
                Some(PathBuf::from("/srv/cf-studio-workspaces")),
                Some(Path::new("/var/lib/studio/artifact-clones")),
                Some(PathBuf::from("/home/studio/.cf-studio-workspaces")),
            ),
            Some(PathBuf::from("/srv/cf-studio-workspaces"))
        );
    }

    #[test]
    fn checkout_root_is_the_clone_volume_without_a_workspaces_root() {
        // A cluster: no shared workspaces, the clone volume is the claim.
        assert_eq!(
            checkout_root(
                None,
                Some(Path::new("/var/lib/studio/artifact-clones")),
                Some(PathBuf::from("/home/studio/.cf-studio-workspaces")),
            ),
            Some(PathBuf::from("/var/lib/studio/artifact-clones"))
        );
    }

    #[test]
    fn checkout_root_falls_back_to_the_session_default() {
        assert_eq!(
            checkout_root(
                None,
                None,
                Some(PathBuf::from("/home/me/.cf-studio-workspaces"))
            ),
            Some(PathBuf::from("/home/me/.cf-studio-workspaces"))
        );
        assert_eq!(checkout_root(None, None, None), None);
    }

    #[test]
    fn mirror_base_url_empty_stays_empty() {
        assert_eq!(checked_mirror_base_url("").unwrap(), "");
        assert_eq!(checked_mirror_base_url("   ").unwrap(), "");
    }

    #[test]
    fn mirror_base_url_accepts_https_anywhere() {
        assert_eq!(
            checked_mirror_base_url("https://studio.example.com/cf/").unwrap(),
            "https://studio.example.com/cf"
        );
        assert_eq!(
            checked_mirror_base_url("https://10.1.2.3/cf").unwrap(),
            "https://10.1.2.3/cf"
        );
    }

    #[test]
    fn mirror_base_url_accepts_http_on_loopback() {
        for (raw, expected) in [
            (" http://127.0.0.1:8090/cf/ ", "http://127.0.0.1:8090/cf"),
            ("http://localhost:8090/cf", "http://localhost:8090/cf"),
            ("http://LOCALHOST:8090/cf", "http://LOCALHOST:8090/cf"),
            ("http://[::1]:8090/cf", "http://[::1]:8090/cf"),
            ("http://127.1.2.3:8090/cf", "http://127.1.2.3:8090/cf"),
        ] {
            assert_eq!(checked_mirror_base_url(raw).unwrap(), expected, "{raw}");
        }
    }

    #[test]
    fn mirror_base_url_refuses_http_off_loopback() {
        for raw in [
            "http://studio.example.com/cf",
            "http://10.1.2.3:8090/cf",
            "http://0.0.0.0:8090/cf",
            "http://localhost.example.com/cf",
            "http://studio-web-backend.studio.svc.cluster.local:8090/cf",
        ] {
            let err = checked_mirror_base_url(raw).unwrap_err().to_string();
            assert!(err.contains("must be https://"), "{raw}: {err}");
        }
    }

    #[test]
    fn mirror_base_url_refuses_other_schemes_and_garbage() {
        for raw in [
            "ftp://127.0.0.1/cf",
            "file:///tmp/cf",
            "ws://127.0.0.1:8090/cf",
        ] {
            let err = checked_mirror_base_url(raw).unwrap_err().to_string();
            assert!(err.contains("must be https://"), "{raw}: {err}");
        }
        for raw in ["127.0.0.1:8090/cf", "not a url", "https://"] {
            let err = checked_mirror_base_url(raw).unwrap_err().to_string();
            assert!(err.contains("is not a URL"), "{raw}: {err}");
        }
    }
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (`crate::composition`, ADR-0079 §5), and
// the core lists no kit's domain (`studio_kit_ports::composition`).
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-artifact-ingest",
        kit: "project-git",
    }
}
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-artifact-ingest") }
