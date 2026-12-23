//! Catalog orchestration: crates.io → typed GTS nodes → graph store.
//!
//! A sync lists every crate under the configured keyword, fetches each crate's
//! detail (with its version history), normalizes them to `gear` and
//! `crate_version` nodes joined by `has_version`, and upserts them into a graph
//! store. Like artifact-ingest it prefers the real graph-storage gear and falls
//! back to an in-memory store so the pipeline still runs (and the portal still
//! shows a catalog) when the graph feature is off.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use anyhow::anyhow;
#[cfg(test)]
use async_trait::async_trait;
use serde_json::{Value, json};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::cratesio::{CrateDetail, CratesIoClient};
use super::field_schema::{self, TypeFieldSchema};
use super::gts::{self, GtsEdge, GtsNode};
use super::registry::RepoWalk;
use super::repo_enrich::{RepoEnricher, RepoGear, RepoMode};
use super::roadmap::{self, RoadmapSource};
use studio_kit_ports::reach::{ApprovalAnswer, Reached, RunReach};
use studio_kit_ports::repositories::Repositories;
use studio_kit_ports::tasks::SyncReporter;

/// Pause between crates.io detail calls — crates.io asks callers to stay near
/// ~1 request/second. One gear = one detail call, so this paces the whole sync.
const THROTTLE: Duration = Duration::from_millis(250);

// A component's snapshots go through the store's calls for records kept
// apart from the catalogue, as the catalogue graph's vocabulary describes them.
use catalog_graph::SnapshotsAndPreviews;
pub(crate) use studio_kit_ports::catalog_graph::{CatalogNodeView, CatalogSink};
#[cfg(test)]
use studio_kit_ports::catalog_graph::{GraphNodeType, MemorySink};

// ── Service ─────────────────────────────────────────────────────────────────
/// How far a per-type count will page before it reports a floor instead of a
/// total.
///
/// Deliberately the same number as the list cap below. Counting past the point
/// where the page could show them buys a bigger number and nothing else, and
/// `2000+` is the more useful thing to read anyway: it says "more than this
/// page can hold", which is the decision the reader is actually making.
const TYPE_COUNT_CAP: usize = 2000;
/// How many of those counts are asked of the graph at once.
const TYPE_COUNT_CONCURRENCY: usize = 8;

/// How many nodes of one type the graph holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeCount {
    pub leaf_id: String,
    /// Exact, unless `capped` — then it is a floor.
    pub count: usize,
    /// Whether the count stopped at the cap rather than at the end.
    pub capped: bool,
}

/// How many component nodes one read of the Components page will return.
///
/// A tenant can mark any type, and some types have six figures of instances.
/// The cap is what stops a tick box from turning into an outage; the flag it
/// travels with is what stops the truncation from being a lie.
const COMPONENT_LIST_CAP: usize = 2000;

/// Who authored the layout a type renders against, as the Objects page reports
/// it. A record with no groups describes nothing, whatever its `owner` says, so
/// it reads `none` rather than crediting a page that does not exist.
fn schema_owner(record: &TypeFieldSchema) -> &str {
    if record.groups.is_empty() {
        "none"
    } else {
        record.owner.as_str()
    }
}

/// One type as the Objects page sees it: what the graph holds, and what this
/// organization says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogTypeView {
    /// The id graph-storage stores it under; empty when nothing has written a
    /// node of this type into this tenant's graph yet.
    pub type_id: String,
    /// The leaf id -- how the type is named everywhere else, and what a mark
    /// and a field schema are keyed on.
    pub leaf_id: String,
    /// A family or base: derived from, never instantiated, never a component.
    pub is_abstract: bool,
    /// Whether this organization treats the type as a component.
    pub component: bool,
    /// Who authored the field schema it renders against: `builtin`, `tenant`
    /// or `none`.
    pub schema: String,
}

/// A GTS type id as the grammar allows it: `gts.` then `~`-terminated
/// segments of five dot-separated tokens. Deliberately shape-only — the id
/// need not be a type this build knows, or the catalogue could never be given
/// a schema for a component kind it has not shipped support for.
fn is_gts_type_id(id: &str) -> bool {
    if !id.starts_with("gts.") || !id.ends_with('~') || id.len() > 512 {
        return false;
    }
    let segments: Vec<&str> = id
        .strip_prefix("gts.")
        .unwrap_or_default()
        .trim_end_matches('~')
        .split('~')
        .collect();
    !segments.is_empty()
        && segments.iter().all(|segment| {
            let tokens: Vec<&str> = segment.split('.').collect();
            tokens.len() == 5
                && tokens[4].starts_with('v')
                && tokens.iter().all(|t| {
                    !t.is_empty()
                        && t.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                })
        })
}

/// A repository source the caller selected on the Gears page.
///
/// `Serialize` too: this is half of a `catalog.sync` run's payload.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RepoSource {
    pub tenant: Uuid,
    pub connection_id: Option<Uuid>,
    pub repo: String,
    pub git_ref: String,
    /// "gears" (default) or "frontx".
    pub mode: String,
}

/// Which sources one sync should read. At least one should be set — the
/// handler refuses a run that names none.
///
/// This is a `catalog.sync` run's payload, so it round-trips through the queue.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct SyncSources {
    /// `Some(keyword)` enables crates.io with that keyword.
    #[serde(default)]
    pub crates_io: Option<String>,
    /// Repository sources (gears repo, FrontX repo, …).
    #[serde(default)]
    pub repos: Vec<RepoSource>,
    /// Roadmap boards whose items say what stage each gear is at, when it is
    /// due and who is waiting for it.
    #[serde(default)]
    pub roadmaps: Vec<RoadmapSource>,
    /// Walk the organization's projects into its registry after the rest
    /// (`catalog.registry`, ADR-0041). What a sync of the stored sources asks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub registry: bool,
    /// Read the platform's stored sources when the run starts (ADR-0042):
    /// what `POST /platform/sync` and the platform's schedule queue, in the
    /// platform's tenant. The other fields are then ignored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub platform: bool,
    /// Sync this project's own catalogue (ADR-0061): its repositories, read
    /// when the run starts, into the project's tenant. Queued in the
    /// organization's tenant; the other fields are then ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Uuid>,
}

impl SyncSources {
    /// Whether the catalogue phases have anything to read.
    pub fn names_a_catalogue_source(&self) -> bool {
        self.crates_io.is_some() || !self.repos.is_empty() || !self.roadmaps.is_empty()
    }
}

impl CatalogService {
    /// Delete the organization's own copies of what the platform's catalogue
    /// reads: the gears, kits and micro-frontends an earlier sync of this
    /// organization read from a repository the platform now reads. A sync
    /// prunes only what it reads, so a repository handed to the platform --
    /// left by [`Self::leave_to_platform`], or taken out of the organization's
    /// sources -- left its copies in the organization's tenant for good.
    /// Profiles stay: an organization's annotations of a platform gear live
    /// there. Answers how many went.
    pub async fn forget_platform_copies(&self, ctx: &SecurityContext) -> usize {
        let Some(pctx) = self.platform_read_ctx(ctx).await else {
            return 0;
        };
        // By repository and mode, as `tiers::shadowed_by_platform` compares
        // them: the platform reading a repository's gears says nothing about
        // its kits.
        let left: BTreeSet<(String, &'static str)> = match self.list_sources(&pctx).await {
            Ok(platform) => platform
                .iter()
                .filter(|r| !r.repo.trim().is_empty())
                .map(|r| {
                    let mode = match RepoMode::parse(&r.mode) {
                        RepoMode::Kits => "kits",
                        RepoMode::Frontx => "frontx",
                        RepoMode::Gears => "gears",
                    };
                    (r.repo.trim().to_ascii_lowercase(), mode)
                })
                .collect(),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "components-catalog: the platform's sources could not be read; no copies forgotten");
                return 0;
            }
        };
        if left.is_empty() {
            return 0;
        }
        let mut forgotten = 0usize;
        for (type_id, mode) in [
            (gts::GEAR_TYPE, "gears"),
            (gts::KIT_TYPE, "kits"),
            (gts::FRONTX_TYPE, "frontx"),
        ] {
            let repos: BTreeSet<String> = left
                .iter()
                .filter(|(_, m)| *m == mode)
                .map(|(repo, _)| repo.clone())
                .collect();
            if repos.is_empty() {
                continue;
            }
            let existing = match self.sink.list(ctx, Some(type_id)).await {
                Ok(nodes) => nodes,
                Err(error) => {
                    tracing::warn!(%error, type_id, "components-catalog: copies left to the platform not read");
                    continue;
                }
            };
            for node in left_behind(&existing, &repos) {
                match self.sink.delete(ctx, &node.instance_id).await {
                    Ok(()) => forgotten += 1,
                    Err(error) => tracing::warn!(
                        %error,
                        instance_id = %node.instance_id,
                        "components-catalog: a copy left to the platform not deleted"
                    ),
                }
            }
        }
        if forgotten > 0 {
            tracing::info!(organization_id = %ctx.subject_tenant_id(), forgotten, "components-catalog: deleted the organization's copies of what the platform reads");
        }
        forgotten
    }

    /// Take out of an organization's sync what the platform's catalogue
    /// already reads ([`super::tiers::leave_to_platform`]), and say what was
    /// taken. Nothing is taken in the platform's own tenant, or when there is
    /// no platform tier to read; the platform's sources are read best effort.
    pub async fn leave_to_platform(
        &self,
        ctx: &SecurityContext,
        sources: &mut SyncSources,
    ) -> Vec<String> {
        let Some(pctx) = self.platform_read_ctx(ctx).await else {
            return Vec::new();
        };
        let platform = match self.list_sources(&pctx).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "components-catalog: the platform's sources could not be read; the organization's sync reads all of its own");
                return Vec::new();
            }
        };
        let keyword = self.stored_keyword(&pctx).await.ok().flatten();
        let left = super::tiers::leave_to_platform(
            sources,
            &platform,
            keyword.as_deref(),
            self.default_keyword(),
        );
        if !left.is_empty() {
            tracing::info!(organization_id = %ctx.subject_tenant_id(), left = ?left, "components-catalog: the organization's sync leaves to the platform what its catalogue already reads");
        }
        left
    }

    /// What the platform's catalogue reads, as its administrator saved it:
    /// the sources stored in the platform's tenant and its crates.io keyword.
    pub async fn platform_sync_sources(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<SyncSources> {
        if !super::tiers::is_platform(ctx) {
            anyhow::bail!("the platform's catalogue is synced in the platform's tenant only");
        }
        Ok(SyncSources {
            crates_io: self.stored_keyword(ctx).await?,
            repos: self.list_sources(ctx).await?,
            roadmaps: Vec::new(),
            registry: false,
            platform: false,
            project: None,
        })
    }
}

/// One catalogued component with its sources reconciled and graded.
pub struct ResolvedComponent {
    pub name: String,
    pub category: String,
    pub values: serde_json::Map<String, Value>,
    /// Where this record's facts came from (see `values::sources_of`).
    pub sources: Vec<super::values::Source>,
    /// A gear known from a roadmap board alone, with no code catalogued yet.
    pub planned: bool,
    /// `platform` or `organization` (ADR-0042): whose catalogue it is in.
    pub tier: String,
}

/// The components an organization's catalogue lists: the platform's and its
/// own, joined (`super::tiers`).
pub struct TieredNodes {
    pub nodes: Vec<CatalogNodeView>,
    /// Whether a cap cut either tier's list short.
    pub truncated: bool,
    /// The organization's components the platform's shadow, by name.
    pub shadowed: Vec<String>,
}

/// Whether a listed node is a planned gear whose code is catalogued: its plan
/// is then shown on that component, not as a component of its own.
fn is_implemented_plan(node: &CatalogNodeView) -> bool {
    node.type_id == gts::ROADMAP_ITEM_TYPE
        && node
            .value
            .get("components")
            .and_then(Value::as_array)
            .is_some_and(|c| !c.is_empty())
}

/// The stored gears of the boards this run read that it did not produce.
fn stale_planned<'a>(
    existing: &'a [GtsNode],
    produced: &BTreeSet<&str>,
    boards_read: &[String],
) -> Vec<&'a GtsNode> {
    existing
        .iter()
        .filter(|n| n.type_id == gts::ROADMAP_ITEM_TYPE)
        .filter(|n| !produced.contains(n.instance_id.as_str()))
        .filter(|n| {
            n.value
                .get("board")
                .and_then(Value::as_str)
                .is_some_and(|b| boards_read.iter().any(|r| r == b))
        })
        .collect()
}

/// What a catalog sync has counted.
///
/// Reported live through the progress bridge as the sync runs, and again as the
/// run's final result when it finishes — one shape, so a poll of the run
/// (`GET /studio-tasks/v1/runs/{id}`) reads a half-finished sync and a
/// completed one the same way.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CatalogCounts {
    /// Gears (crates) discovered so far.
    #[serde(default)]
    pub gears: usize,
    /// Version nodes built so far.
    #[serde(default)]
    pub versions: usize,
    /// Nodes flushed to the graph store.
    #[serde(default)]
    pub stored: usize,
    /// Roadmap boards this run was asked to read and could not, with why.
    /// The sync still succeeds without them -- a board is one source of many
    /// -- so this is the only place a caller learns that a board it named
    /// was never read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards_unread: Vec<UnreadBoard>,
    /// What the registry phase counted, when the run had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<super::registry::RegistryCounts>,
    /// Why the registry phase did not finish. The catalogue was written all
    /// the same: the registry is one more thing a sync keeps, not a
    /// precondition of the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_error: Option<String>,
    /// What an organization's sync did not read because the platform's
    /// catalogue already does (ADR-0042 §3): its sources the platform reads
    /// in the same mode, and the default crates.io keyword when the platform
    /// syncs crates.io. Their components come from the platform's tier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_to_platform: Vec<String>,
    /// What an organization's sync did not read because its connection is
    /// not the organization's own: held above it, such as the platform's
    /// root's, or named through a tenant outside it (`repo`, or
    /// `owner/number` for a board).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_owned: Vec<String>,
}

/// A roadmap board a sync could not read (the roadmap port's).
pub use studio_kit_ports::roadmap::UnreadBoard;

impl CatalogCounts {
    /// This value as a progress detail. Infallible in practice — integers
    /// and strings always serialize.
    fn as_detail(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

/// The core's connections, as the catalogue reads repositories and boards
/// through them: the repository port, the connection catalogue and the
/// source hosts (`studio_kit_ports::{repositories, connectors, git_host}`),
/// each resolved when used, so the order gears start in does not matter.
/// Every read through a connection acts on the core's proof of the tenant
/// it is for ([`CatalogService::reach`], ADR-0079 Amendment 3).
#[derive(Clone)]
pub struct Connections(Arc<toolkit::client_hub::ClientHub>);

impl Connections {
    pub fn new(hub: Arc<toolkit::client_hub::ClientHub>) -> Self {
        Self(hub)
    }

    fn repositories(&self) -> Option<Arc<dyn Repositories>> {
        self.0.get::<dyn Repositories>().ok()
    }

    fn catalog(&self) -> Option<Arc<dyn studio_kit_ports::connectors::ConnectionCatalog>> {
        self.0
            .get::<dyn studio_kit_ports::connectors::ConnectionCatalog>()
            .ok()
    }

    fn hosts(&self) -> Option<Arc<dyn studio_kit_ports::git_host::SourceHosts>> {
        self.0
            .get::<dyn studio_kit_ports::git_host::SourceHosts>()
            .ok()
    }
}

tokio::task_local! {
    /// The run this work is done for, when it is one of the catalogue's runs
    /// (`catalog.sync`, `catalog.registry`): its proof is the core's
    /// (`TaskContext::reach`), so a read through a connection acts on the
    /// run's tenant as the core vouched for it, never on a proof asked for
    /// the run's worker.
    static RUN: RunReach;
}

/// Do `work` as `run`'s ([`CatalogService::reach`]): a run without a proof
/// (a test's) reaches nothing through a connection.
pub(super) async fn as_run<F: std::future::Future>(run: Option<RunReach>, work: F) -> F::Output {
    match run {
        Some(run) => RUN.scope(run, work).await,
        None => work.await,
    }
}

tokio::task_local! {
    /// The curator's answer this work is done for, when it answers an open
    /// request of the platform's queue: the core's word that the caller
    /// answers it (`reach::answer_approval`). What it reads and writes in the
    /// organization that asked is this gear's, as itself
    /// (`reach::reach_answering`), never the curator's; what it does in the
    /// platform's tier is the curator's own.
    static ANSWERING: ApprovalAnswer;
}

/// Do `work` as the answer `answer` ([`CatalogService::acting_in`]).
pub(super) async fn answering<F: std::future::Future>(
    answer: ApprovalAnswer,
    work: F,
) -> F::Output {
    ANSWERING.scope(answer, work).await
}

/// The answer this work is done for, if it is one.
pub(super) fn answer() -> Option<ApprovalAnswer> {
    ANSWERING.try_with(Clone::clone).ok()
}

/// Who asks for this work: the curator answering, else `ctx`. The platform's
/// tier is read and written as them; the organization that asked, as this
/// gear ([`CatalogService::acting_in`]).
pub(super) fn asker(ctx: &SecurityContext) -> SecurityContext {
    answer().map_or_else(|| ctx.clone(), |a| a.caller().clone())
}

pub struct CatalogService {
    crates: CratesIoClient,
    pub(super) sink: Arc<dyn CatalogSink>,
    keyword: String,
    connections: Option<Connections>,
    /// The Gearbox engine, when previews are configured: a sync writes what it
    /// knows about each gear into the gear's profile. Set once, after
    /// construction, because the engine is configured separately.
    pub(super) gearbox: std::sync::OnceLock<Arc<dyn studio_kit_ports::gears::GearEngine>>,
    /// A project's gear repository, which `studio-product` keeps.
    pub(super) products: std::sync::OnceLock<Arc<toolkit::client_hub::ClientHub>>,
    /// Reads a project's own sources, for a project with no gear repository.
    pub(super) account_management:
        std::sync::OnceLock<Arc<dyn account_management_sdk::AccountManagementClient>>,
    /// Bumped whenever the catalogue changes through this service (a sync, a
    /// profile, a field schema), so a cached read built from the old state is
    /// known to be old. See [`Self::generation`].
    generation: Arc<std::sync::atomic::AtomicU64>,
    /// The gears each project repository declares, kept while the files they
    /// were read from are unchanged.
    pub(super) project_gears: super::project_gears::Cache,
    /// The ClientHub, for what is resolved when it is needed rather than at
    /// start: an organization's projects (`organizations::port::ProjectsOf`)
    /// and the scheduler. Unset in tests.
    pub(super) hub: std::sync::OnceLock<Arc<toolkit::client_hub::ClientHub>>,
    /// Where the publication queue is kept (ADR-0066 §8a); unset is the
    /// settings record, which is what tests without a hub run.
    pub(super) request_storage: std::sync::OnceLock<super::registry_curation::RequestStorage>,
}

/// A read of the platform's tier, best effort: a platform that will not
/// answer leaves the organization's own catalogue, which stands alone.
fn best_effort<T>(read: anyhow::Result<T>) -> Option<T> {
    match read {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"), "components-catalog: the platform's tier did not answer; serving the organization's alone");
            None
        }
    }
}

/// Bumps the catalogue generation when dropped — at the end of a write, so a
/// reader that cached what it saw DURING the write is invalidated by it.
pub(crate) struct Changed(Arc<std::sync::atomic::AtomicU64>);

impl Drop for Changed {
    fn drop(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl CatalogService {
    /// The core's repository port, when `studio-connector` has published
    /// it.
    pub(super) fn repositories(&self) -> Option<Arc<dyn Repositories>> {
        self.connections.as_ref()?.repositories()
    }

    /// The core's connection catalogue, when `studio-connector` has
    /// published it.
    pub(super) fn connection_catalog(
        &self,
    ) -> Option<Arc<dyn studio_kit_ports::connectors::ConnectionCatalog>> {
        self.connections.as_ref()?.catalog()
    }

    /// The core's source hosts, when `studio-connector` has published them.
    pub(super) fn source_hosts(&self) -> Option<Arc<dyn studio_kit_ports::git_host::SourceHosts>> {
        self.connections.as_ref()?.hosts()
    }

    /// The core's proof (ADR-0079 Amendment 3) that the work done as `ctx`
    /// acts in `tenant`: what every read and write there is made as
    /// ([`Reached::acting`]), and what a read or write through a connection
    /// acts on (a project's token is readable from the project, not from its
    /// organization). The catalogue never re-tenants its caller itself.
    ///
    /// - In one of the catalogue's runs, the run's own proof: its tenant (an
    ///   organization, or the root for the platform's catalogue), and another
    ///   only where the core proves it for the run (`reach::reach_for_run`:
    ///   the person who asked for the run reaches it now; for a run a
    ///   schedule fired or handed on, the organization the schedule is kept
    ///   for and its projects).
    /// - In the platform's root, a platform administrator's
    ///   (`reach::reach_platform`): what writes the platform's tier.
    /// - In a curator's answer to an organization's request ([`answering`]),
    ///   for the work done as this gear there: in that organization and the
    ///   tenants under it, this gear as itself while the request is open
    ///   (`reach::reach_answering`); in the root, the curator's own proof, a
    ///   platform administrator's.
    /// - Otherwise `tenant` reached as `ctx` (`reach::reach`).
    ///
    /// A refusal stays one (`NotReached::Refused` in the error's chain): no
    /// other tenant is acted in instead.
    pub(super) async fn acting_in(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Reached> {
        let hub = self.hub.get();
        let not_running = || anyhow::anyhow!("the core's reachability check is not running");
        if let Ok(run) = RUN.try_with(Clone::clone) {
            if tenant == run.home().tenant() {
                return Ok(run.home().clone());
            }
            let hub = hub.ok_or_else(not_running)?;
            return studio_kit_ports::reach::reach_for_run(hub, &run, tenant)
                .await
                .map_err(anyhow::Error::new);
        }
        let hub = hub.ok_or_else(not_running)?;
        // The curator's own context (`asker`) reaches as theirs does.
        if let Some(answer) = answer()
            && ctx.subject_id() != answer.caller().subject_id()
        {
            let reached = if tenant == super::tiers::PLATFORM_TENANT {
                studio_kit_ports::reach::reach_platform(hub, answer.caller()).await
            } else {
                studio_kit_ports::reach::reach_answering(
                    hub,
                    &answer,
                    super::model_types::GEAR,
                    tenant,
                )
                .await
            };
            return reached.map_err(anyhow::Error::new);
        }
        let reached = if tenant == super::tiers::PLATFORM_TENANT {
            studio_kit_ports::reach::reach_platform(hub, ctx).await
        } else {
            studio_kit_ports::reach::reach(hub, ctx, tenant).await
        };
        reached.map_err(anyhow::Error::new)
    }

    /// [`Self::acting_in`] the tenant `ctx` acts in.
    pub(super) async fn reach(&self, ctx: &SecurityContext) -> anyhow::Result<Reached> {
        self.acting_in(ctx, ctx.subject_tenant_id()).await
    }

    /// The proof a follow-up run is queued on in `tenant`: in a run a person
    /// asked for, that person's, on the core's proof that they reach it now
    /// (`reach::reach_asker`), so the follow-up is asked for by them too and
    /// is proven what they reach; otherwise [`Self::acting_in`] (a run nobody
    /// asked for queues on its own, and its follow-up reaches no more: a
    /// schedule's run queues as the schedule, whose follow-up reaches the
    /// schedule's organization and its projects).
    pub(super) async fn queuing_in(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Reached> {
        if let Ok(run) = RUN.try_with(Clone::clone)
            && run.asked_by().is_some()
        {
            let hub = self
                .hub
                .get()
                .ok_or_else(|| anyhow::anyhow!("the core's reachability check is not running"))?;
            return studio_kit_ports::reach::reach_asker(hub, &run, tenant)
                .await
                .map_err(anyhow::Error::new);
        }
        self.acting_in(ctx, tenant).await
    }

    pub fn new(
        sink: Arc<dyn CatalogSink>,
        keyword: String,
        connections: Option<Connections>,
    ) -> Self {
        Self {
            crates: CratesIoClient::new(),
            sink,
            keyword,
            connections,
            gearbox: std::sync::OnceLock::new(),
            products: std::sync::OnceLock::new(),
            account_management: std::sync::OnceLock::new(),
            generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            project_gears: super::project_gears::Cache::default(),
            hub: std::sync::OnceLock::new(),
            request_storage: std::sync::OnceLock::new(),
        }
    }

    /// The catalogue's generation: a counter that moves whenever a write
    /// through this service finishes. A cache keyed by it is never served
    /// after the data it was built from changed here.
    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A guard that bumps the generation when the write it guards ends.
    fn changed(&self) -> Changed {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Changed(Arc::clone(&self.generation))
    }

    pub fn set_gearbox(&self, gearbox: Arc<dyn studio_kit_ports::gears::GearEngine>) {
        let _ = self.gearbox.set(gearbox);
    }

    pub fn set_products(&self, products: Arc<toolkit::client_hub::ClientHub>) {
        let _ = self.products.set(products);
    }

    /// A project's gear repository and picks, from the kit that keeps its
    /// product (`studio_kit_ports::gears::ProjectGears`, a contract between
    /// kits): `None` without it, or before it started.
    pub(super) fn project_products(
        &self,
    ) -> Option<Arc<dyn studio_kit_ports::gears::ProjectGears>> {
        self.products
            .get()
            .and_then(|hub| hub.get::<dyn studio_kit_ports::gears::ProjectGears>().ok())
    }

    pub fn set_hub(&self, hub: Arc<toolkit::client_hub::ClientHub>) {
        let _ = self.hub.set(hub);
    }

    pub fn set_account_management(
        &self,
        client: Arc<dyn account_management_sdk::AccountManagementClient>,
    ) {
        let _ = self.account_management.set(client);
    }

    /// The default crates.io keyword, used when a sync request omits one.
    pub fn default_keyword(&self) -> &str {
        &self.keyword
    }

    /// The catalogue's reader of the platform's tenant, to READ the
    /// platform's tier (ADR-0042 §1: every organization reads it), which the
    /// core makes on its proof of the caller's tenant
    /// (`reach::as_gear_reading_root`) and whose writes the core's stores
    /// refuse; the caller itself where it acts in the root already. Through the caller, the domain-object PDP refused
    /// a member of an organization ("not permitted on domain objects"), so
    /// members saw their organization's copies alone while a platform
    /// administrator saw the platform's shadowing them: one project, two
    /// plans (Dev, 2026-12-01). Never for a write: the platform's tier is
    /// written on a platform administrator's proof
    /// ([`Self::acting_in`] the root).
    pub(super) async fn platform_reader(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<SecurityContext> {
        if super::tiers::is_platform(ctx) {
            return Ok(ctx.clone());
        }
        let hub = self
            .hub
            .get()
            .ok_or_else(|| anyhow::anyhow!("the core's reachability check is not running"))?;
        // In a curator's answer, on the curator's own proof of where they
        // are: the organization that asked is this gear's, not theirs.
        let asker = asker(ctx);
        let within = self.reach(&asker).await?;
        studio_kit_ports::reach::as_gear_reading_root(hub, &within, super::model_types::GEAR)
            .await
            .map_err(anyhow::Error::new)
    }

    /// [`Self::platform_reader`] where there is a platform tier to join --
    /// `None` when there is nothing to join (the caller already acts in the
    /// root, or the store does not keep tenants apart), or it cannot be read.
    pub(super) async fn platform_read_ctx(&self, ctx: &SecurityContext) -> Option<SecurityContext> {
        if super::tiers::is_platform(ctx) || !self.sink.tenant_scoped() {
            return None;
        }
        match self.platform_reader(ctx).await {
            Ok(gear) => Some(gear),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "components-catalog: the platform's tier is unreadable to the catalogue");
                None
            }
        }
    }

    /// The platform's profiles, best effort, when there is a platform tier
    /// to read.
    async fn platform_profiles(&self, ctx: &SecurityContext) -> Option<Vec<GtsNode>> {
        let pctx = self.platform_read_ctx(ctx).await?;
        best_effort(self.sink.list(&pctx, Some("gear_profile")).await)
    }

    /// A checkout of a component's repository through the engine's working
    /// directory, as a gears source is read: one clone, shared, refreshed by
    /// a fetch. `None` without an engine, a connection or a clonable host --
    /// the caller then reads through the API.
    pub(super) async fn checkout_of(
        &self,
        ctx: &SecurityContext,
        occ: &super::registry::OccurrenceRecord,
    ) -> Option<std::path::PathBuf> {
        // A project's code: the project's one checkout of the source, as the
        // last sync left it. Never fetched here.
        if let Some(project) = occ.project_id {
            let dirs = self.clone_dirs(ctx, &project.to_string()).await;
            if let Some(found) = dirs.get(&occ.repo.trim().to_ascii_lowercase()) {
                if found.is_none() {
                    tracing::warn!(repo = %occ.repo, %project, "components-catalog: the project source has not been synced to the server; the readiness check cannot read it");
                }
                return found.clone();
            }
        }
        // Not a project source (an organization's gear repository): the
        // engine's clone of it as the catalogue's background sync left it,
        // without fetching on this request.
        let gearbox = self.gearbox.get()?;
        let source = RepoSource {
            tenant: occ.tenant?,
            connection_id: occ.connection_id,
            repo: occ.repo.clone(),
            git_ref: occ.git_ref.clone().unwrap_or_default(),
            mode: "gears".into(),
        };
        let corpus = self.corpus_source(ctx, &source).await?;
        let found = gearbox.checkout_as_is(&corpus);
        if found.is_none() {
            tracing::warn!(repo = %occ.repo, "components-catalog: no clone of the gear repository on the server yet; the readiness check reads through the API");
        }
        found
    }

    /// The catalogue's gears repository as a place the engine can check out:
    /// the same connection the repository scan reads through, its clone URL
    /// and credentials. `None` without a connection or a clonable host.
    async fn corpus_source(
        &self,
        ctx: &SecurityContext,
        source: &RepoSource,
    ) -> Option<studio_kit_ports::gears::CorpusSource> {
        let repositories = self.repositories()?;
        let reached = self.reach(ctx).await.ok()?;
        let repo = super::repo_enrich::open_or_public(
            repositories.as_ref(),
            &reached,
            source.tenant,
            source.connection_id,
            &source.repo,
            None,
        )
        .await
        .ok()?;
        let id = repo.connection_id();
        let (url, username, token) = repo.clone_source().ok()?;
        let git_ref = match source.git_ref.trim() {
            "" => "main".to_string(),
            r => r.to_string(),
        };
        Some(studio_kit_ports::gears::CorpusSource {
            label: format!("{}@{git_ref}", source.repo),
            key: format!("catalogue-{id}"),
            repo: source.repo.clone(),
            url,
            username,
            token,
            git_ref,
            local: None,
        })
    }

    /// What the Gearbox engine knows about each gear, keyed by crate name, as
    /// profile fields, from the platform corpus the deployment configures. A
    /// sync reads it and never changes it: one organization's sources must
    /// not repoint what every other one previews (ADR-0042 §7). `None` when
    /// previews are not configured or the engine failed; a sync never fails
    /// because of it.
    async fn gearbox_facts(&self, progress: &SyncReporter) -> Option<BTreeMap<String, Value>> {
        let gearbox = self.gearbox.get()?;
        progress.set("asking the Gearbox engine about the gears…");
        match gearbox.facts().await {
            Ok((corpus, facts)) => {
                tracing::info!(corpus = %corpus, gears = facts.len(), "components-catalog: Gearbox facts");
                Some(facts)
            }
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "components-catalog: Gearbox facts unavailable");
                None
            }
        }
    }

    /// Write what each roadmap board says about a gear into its profile, and
    /// answer every gear each board plans as a `roadmap_item` node -- matched
    /// to a component or not -- with the ids of the boards actually read, and
    /// why each of the others was not.
    ///
    /// Best-effort, like the Gearbox facts: a board this connection cannot see
    /// costs the profiles their plan fields, never the sync. Every plan field is
    /// cleared first, so a gear that stopped matching an item stops showing a
    /// plan it no longer has.
    async fn apply_roadmaps(
        &self,
        ctx: &SecurityContext,
        roadmaps: &[RoadmapSource],
        profiles: &mut [GtsNode],
        progress: &SyncReporter,
    ) -> (Vec<GtsNode>, Vec<String>, Vec<UnreadBoard>) {
        let mut planned: Vec<GtsNode> = Vec::new();
        let mut boards_read: Vec<String> = Vec::new();
        let mut unread: Vec<UnreadBoard> = Vec::new();
        let Some(hosts) = self.source_hosts() else {
            tracing::warn!("components-catalog: no connector service; roadmap boards skipped");
            unread.extend(roadmaps.iter().map(|s| UnreadBoard {
                board: format!("{}/{}", s.owner, s.number),
                error: "this deployment has no GitHub connector to read a board with".into(),
            }));
            return (planned, boards_read, unread);
        };
        let today = time::OffsetDateTime::now_utc().date().to_string();
        for node in profiles.iter_mut() {
            if let Some(Value::Object(auto)) = node.value.get_mut("auto") {
                for key in roadmap::ROADMAP_KEYS {
                    auto.remove(key);
                }
            }
        }
        for source in roadmaps {
            progress.set(format!(
                "reading roadmap {}/{}",
                source.owner, source.number
            ));
            let board = match roadmap::fetch(hosts.as_ref(), ctx, source).await {
                Ok(board) => board,
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), owner = %source.owner, number = source.number, "components-catalog: roadmap board unreadable");
                    unread.push(UnreadBoard {
                        board: format!("{}/{}", source.owner, source.number),
                        error: format!("{e:#}"),
                    });
                    continue;
                }
            };
            let gears: Vec<(String, Vec<String>, Option<u64>)> = profiles
                .iter()
                .filter_map(|n| {
                    let name = n.value.get("gear_name")?.as_str()?.to_string();
                    let pinned = n
                        .value
                        .pointer("/values/roadmap_item/v")
                        .and_then(Value::as_str)
                        .and_then(roadmap::pinned_number);
                    // Board titles name the gear the way its directory does
                    // (`gears/bss/ledger` is "Billing Ledger"), while the crate
                    // may carry more (`cf-gears-bss-ledger`); the directory is
                    // the better key, the crate the fallback.
                    let words = n
                        .value
                        .pointer("/auto/path/b")
                        .and_then(Value::as_str)
                        .and_then(|p| p.rsplit('/').next())
                        .filter(|slug| !slug.is_empty())
                        .map_or_else(|| roadmap::gear_words(&name), roadmap::gear_words);
                    Some((name, words, pinned))
                })
                .collect();
            let matches = roadmap::match_items(&gears, &board.items);
            let roots = roadmap::root_numbers(source);
            let board_gears = roadmap::gear_items(&board, &roots);
            tracing::info!(board = %board.title, items = board.items.len(), board_gears = board_gears.len(), gears = gears.len(), matched = matches.len(), "components-catalog: roadmap board read");

            // Every gear the board plans, as a node: an item → the components
            // it is the plan of. A hand-pinned item outside the roots is one
            // too -- a person said it is a gear's plan.
            let mut components_of: BTreeMap<usize, Vec<(String, roadmap::MatchedBy)>> =
                BTreeMap::new();
            for (name, (ix, how)) in &matches {
                components_of
                    .entry(*ix)
                    .or_default()
                    .push((name.clone(), *how));
            }
            let mut stored: BTreeSet<usize> = board_gears.iter().copied().collect();
            stored.extend(components_of.keys().copied());
            let lifecycle_of = |name: &str| {
                profiles
                    .iter()
                    .find(|n| n.value.get("gear_name").and_then(Value::as_str) == Some(name))
                    .and_then(|n| n.value.pointer("/auto/lifecycle/b"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            let id = roadmap::board_id(source);
            for ix in stored {
                let item = &board.items[ix];
                let owners = components_of.get(&ix).cloned().unwrap_or_default();
                let how = if owners.iter().any(|(_, h)| *h == roadmap::MatchedBy::Hand) {
                    roadmap::MatchedBy::Hand
                } else if owners.is_empty() {
                    roadmap::MatchedBy::Unmatched
                } else {
                    roadmap::MatchedBy::Title
                };
                let mut fields = roadmap::item_fields(&board, item, how, source, &today);
                fields.insert(
                    "roadmap_board".to_string(),
                    roadmap::board_field(&board, source),
                );
                let names: Vec<String> = owners.iter().map(|(n, _)| n.clone()).collect();
                if let Some(first) = names.first() {
                    roadmap::check_release(&mut fields, lifecycle_of(first).as_deref());
                }
                let mut value = roadmap::item_node_value(&board, source, item, fields, &names);
                // Where the board lists it, and whether it is one of the
                // board's gears or only a plan a person pinned: the workbook
                // keeps the board's order and only the board's gears.
                value["ix"] = json!(ix);
                value["gear"] = json!(board_gears.contains(&ix));
                planned.push(gts::roadmap_item_node(&id, &roadmap::item_key(item), value));
            }
            boards_read.push(id);
            for node in profiles.iter_mut() {
                let Some(name) = node
                    .value
                    .get("gear_name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                else {
                    continue;
                };
                let Some((ix, how)) = matches.get(&name) else {
                    continue;
                };
                let mut add = roadmap::item_fields(&board, &board.items[*ix], *how, source, &today);
                // Which board said so: the Sources label names boards from this.
                add.insert(
                    "roadmap_board".to_string(),
                    roadmap::board_field(&board, source),
                );
                let lifecycle = node
                    .value
                    .pointer("/auto/lifecycle/b")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                roadmap::check_release(&mut add, lifecycle.as_deref());
                let Some(prof) = node.value.as_object_mut() else {
                    continue;
                };
                if let Value::Object(auto) = prof.entry("auto").or_insert_with(|| json!({})) {
                    auto.extend(add);
                }
            }
        }
        (planned, boards_read, unread)
    }

    /// Discover gears from a repository source (best-effort at the call site).
    async fn repo_gears(
        &self,
        ctx: &SecurityContext,
        source: &RepoSource,
    ) -> anyhow::Result<Vec<RepoGear>> {
        let repositories = self
            .repositories()
            .ok_or_else(|| anyhow!("no connector service is available for repository sources"))?;
        let mode = RepoMode::parse(&source.mode);
        let mut enricher = RepoEnricher::new(
            repositories,
            source.tenant,
            source.connection_id,
            source.repo.clone(),
            source.git_ref.clone(),
            mode,
        )
        .ok_or_else(|| anyhow!("invalid repository source"))?;
        // A gears repository is read from the engine's checkout of it when
        // there is an engine: one download, shared with the previews, and
        // every file readable -- the source-code fields need all of them.
        // Without one, the scan reads through the API as it always has.
        if mode == RepoMode::Gears
            && let Some(gearbox) = self.gearbox.get()
            && let Some(corpus) = self.corpus_source(ctx, source).await
        {
            match gearbox.checkout(&corpus).await {
                Ok(dir) => enricher = enricher.with_checkout(dir),
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), repo = %source.repo, "components-catalog: no checkout of the gears repository; reading it through the API")
                }
            }
        }
        enricher.enrich(&self.reach(ctx).await?).await
    }

    /// Read the selected sources into gear + version nodes and upsert them.
    /// Repository gears are discovered from their `gear.gdl` or `gear.toml`; crates.io
    /// contributes published versions. The two merge by crate name. Each phase
    /// (and the counts so far) is reported to `progress`.
    pub async fn run_sync(
        &self,
        ctx: &SecurityContext,
        sources: SyncSources,
        progress: &SyncReporter,
    ) -> anyhow::Result<CatalogCounts> {
        let _changed = self.changed();
        self.sink.register_types(ctx).await?;

        // Gear node value per crate name; version nodes/edges accumulate aside.
        let mut gear_values: BTreeMap<String, Value> = BTreeMap::new();
        // Components that carry a model of their own, keyed by slug. Declared
        // beside the gears because they are upserted in the same breath.
        let mut kit_values: BTreeMap<String, Value> = BTreeMap::new();
        // Micro-frontends keep the gear payload shape and the editable profile
        // that renders their component page -- only their node type differs, so
        // the catalogue can be asked for them by type rather than by label.
        let mut frontx_values: BTreeMap<String, Value> = BTreeMap::new();
        // Own services (ADR-0061), keyed by name: like a kit, the passport is
        // the payload.
        let mut service_values: BTreeMap<String, Value> = BTreeMap::new();
        let mut version_nodes: Vec<GtsNode> = Vec::new();
        let mut version_edges: Vec<GtsEdge> = Vec::new();
        let mut profile_nodes: Vec<GtsNode> = Vec::new();
        let mut versions_total = 0usize;

        // ── crates.io ────────────────────────────────────────────────────────
        if let Some(keyword) = sources.crates_io.as_deref() {
            progress.set("listing crates…");
            let summaries = self.crates.list_by_keyword(keyword).await?;
            let total = summaries.len();
            tracing::info!(keyword = %keyword, gears = total, "components-catalog: listed crates");
            for (i, s) in summaries.iter().enumerate() {
                report(
                    progress,
                    format!("crates.io {} ({}/{})", s.name, i + 1, total),
                    i,
                    versions_total,
                    gear_values.len(),
                );
                let detail = match self.crates.crate_detail(&s.name).await {
                    Ok(d) => d,
                    Err(e) => {
                        tracing::warn!(crate = %s.name, error = %e, "components-catalog: detail fetch failed — skipping");
                        continue;
                    }
                };
                let (mut nodes, edges, vers) = build_gear(&detail);
                versions_total += vers;
                if !nodes.is_empty() {
                    let gear = nodes.remove(0);
                    gear_values.insert(s.name.clone(), gear.value);
                }
                version_nodes.extend(nodes);
                version_edges.extend(edges);
                tokio::time::sleep(THROTTLE).await;
            }
        }

        // ── repository sources → component profiles ─────────────────────────
        // Each repository (gears repo, FrontX repo, …) contributes components.
        // Their engineering data is written into each component's profile
        // (persistent, editable): `auto` and `uml` are refreshed every sync
        // while the hand-edited `values` are preserved.
        if !sources.repos.is_empty() {
            let existing: HashMap<String, serde_json::Map<String, Value>> = self
                .sink
                .list(ctx, Some("gear_profile"))
                .await
                .unwrap_or_default()
                .into_iter()
                .filter_map(|n| {
                    let obj = n.value.as_object()?.clone();
                    let name = obj.get("gear_name")?.as_str()?.to_string();
                    Some((name, obj))
                })
                .collect();
            let mut last_err: Option<anyhow::Error> = None;
            let mut any_ok = false;
            for source in &sources.repos {
                report(
                    progress,
                    format!("reading {} ({})", source.repo, source.mode),
                    gear_values.len(),
                    versions_total,
                    0,
                );
                match self.repo_gears(ctx, source).await {
                    Ok(repo_gears) => {
                        any_ok = true;
                        for rg in repo_gears {
                            // A component that carries its own model goes in as
                            // its own node type. It has no crates.io half to be
                            // merged with, and no profile: the fields a gear
                            // keeps in an editable profile are, for a kit, the
                            // manifest itself.
                            if let Some(mut payload) = rg.payload {
                                if let Some(obj) = payload.as_object_mut() {
                                    obj.insert(
                                        "synced_from".to_string(),
                                        Value::String(rg.source_repo.clone()),
                                    );
                                }
                                if rg.kind.as_deref() == Some("service") {
                                    service_values.insert(rg.crate_name.clone(), payload);
                                } else {
                                    kit_values.insert(rg.crate_name.clone(), payload);
                                }
                                continue;
                            }
                            let kind = rg
                                .kind
                                .clone()
                                .unwrap_or_else(|| classify_kind(&rg.crate_name).to_string());
                            // Captured before `kind` is moved into the payload.
                            let is_frontx = kind == "frontx";
                            let entry = gear_values.entry(rg.crate_name.clone()).or_insert_with(
                                || json!({ "name": rg.crate_name, "title": rg.crate_name }),
                            );
                            // Whether this is a gear or a request for one.
                            let status = gear_status(&rg.fields);
                            if let Some(obj) = entry.as_object_mut() {
                                obj.insert("kind".to_string(), Value::String(kind));
                                // Which scan produced this, so a later run can
                                // tell "gone from the source" from "never came
                                // from a source at all".
                                obj.insert(
                                    "synced_from".to_string(),
                                    Value::String(rg.source_repo.clone()),
                                );
                                // Where in that repository, and which crates
                                // the directory declares: read, not derived
                                // from the name (see `RepoGear::dir`).
                                if let Some(dir) = &rg.dir {
                                    obj.insert("repo_path".to_string(), Value::String(dir.clone()));
                                }
                                if !rg.crates.is_empty() {
                                    obj.insert(
                                        "crate_names".to_string(),
                                        Value::Array(
                                            rg.crates.iter().cloned().map(Value::String).collect(),
                                        ),
                                    );
                                }
                                if let Some(status) = status {
                                    obj.insert(
                                        "status".to_string(),
                                        Value::String(status.to_string()),
                                    );
                                }
                                if let Some(c) = &rg.category {
                                    obj.insert("category".to_string(), Value::String(c.clone()));
                                }
                                if obj.get("description").map(Value::is_null).unwrap_or(true)
                                    && let Some(d) = &rg.description
                                {
                                    obj.insert("description".to_string(), Value::String(d.clone()));
                                }
                                // Its documents (ADR-0061), from the repository
                                // root: what the Components page links.
                                if let Some(docs) = rg.fields.get("docs") {
                                    obj.insert("docs".to_string(), docs.clone());
                                }
                            }
                            // A micro-frontend is its own type. The payload and
                            // the profile are unchanged; it simply stops being
                            // filed as a gear that says it is not one.
                            if is_frontx && let Some(value) = gear_values.remove(&rg.crate_name) {
                                frontx_values.insert(rg.crate_name.clone(), value);
                            }
                            let mut prof =
                                existing.get(&rg.crate_name).cloned().unwrap_or_default();
                            prof.insert(
                                "gear_name".to_string(),
                                Value::String(rg.crate_name.clone()),
                            );
                            prof.insert("auto".to_string(), rg.fields);
                            if !rg.uml.is_empty() {
                                prof.insert("uml".to_string(), Value::Array(rg.uml));
                            }
                            prof.insert("source".to_string(), Value::String(source.mode.clone()));
                            if let Some(d) = &rg.description {
                                prof.entry("description".to_string())
                                    .or_insert_with(|| Value::String(d.clone()));
                            }
                            profile_nodes
                                .push(gts::gear_profile_node(&rg.crate_name, Value::Object(prof)));
                        }
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, repo = %source.repo, "components-catalog: repository source failed");
                        last_err = Some(e);
                    }
                }
            }
            // Surface the error when the repositories were the only source.
            if !any_ok
                && sources.crates_io.is_none()
                && let Some(e) = last_err
            {
                return Err(e);
            }
        }

        // ── what the Gearbox engine knows ────────────────────────────────────
        // Only when this run rebuilt the profiles from a repository: a
        // crates.io-only run leaves every profile as it was, facts included.
        if !profile_nodes.is_empty()
            && let Some(facts) = self.gearbox_facts(progress).await
        {
            for node in &mut profile_nodes {
                let Some(prof) = node.value.as_object_mut() else {
                    continue;
                };
                let Some(name) = prof
                    .get("gear_name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                else {
                    continue;
                };
                let Some(Value::Object(add)) = facts.get(&name).cloned() else {
                    continue;
                };
                if let Some(Value::Object(auto)) = prof.get_mut("auto") {
                    auto.extend(add);
                }
            }
        }

        // ── what the roadmap boards plan ─────────────────────────────────────
        // A run that rebuilt no profile from a repository updates the profiles
        // the graph already holds: the plan moves weekly, the tree less often,
        // and refreshing one should not cost a full scan of the other.
        let mut planned_nodes: Vec<GtsNode> = Vec::new();
        let mut boards_read: Vec<String> = Vec::new();
        let mut boards_unread: Vec<UnreadBoard> = Vec::new();
        if !sources.roadmaps.is_empty() {
            if profile_nodes.is_empty() {
                profile_nodes = self
                    .sink
                    .list(ctx, Some("gear_profile"))
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|n| n.value.get("gear_name").is_some())
                    .collect();
            }
            (planned_nodes, boards_read, boards_unread) = self
                .apply_roadmaps(ctx, &sources.roadmaps, &mut profile_nodes, progress)
                .await;
        }

        // ── upsert ───────────────────────────────────────────────────────────
        let mut all_nodes: Vec<GtsNode> = gear_values
            .into_iter()
            .map(|(name, value)| gts::gear_node(&name, value))
            .collect();
        let gears_total = all_nodes.len();
        let kits_total = kit_values.len();
        all_nodes.extend(
            kit_values
                .into_iter()
                .map(|(slug, value)| gts::kit_node(slug.as_str(), value)),
        );
        let frontx_total = frontx_values.len();
        all_nodes.extend(
            frontx_values
                .into_iter()
                .map(|(name, value)| gts::frontx_node(name.as_str(), value)),
        );
        let services_total = service_values.len();
        all_nodes.extend(
            service_values
                .into_iter()
                .map(|(name, value)| gts::service_node(name.as_str(), value)),
        );
        all_nodes.extend(version_nodes);
        all_nodes.extend(profile_nodes);
        all_nodes.extend(planned_nodes);
        let stored = all_nodes.len();
        self.sink.upsert(ctx, &all_nodes, &version_edges).await?;

        // A gear gone from a board this run read is gone from the catalogue.
        // Only boards actually read: one that could not be read keeps what it
        // said last rather than losing its whole plan to a token problem.
        if !boards_read.is_empty() {
            let produced: BTreeSet<&str> =
                all_nodes.iter().map(|n| n.instance_id.as_str()).collect();
            match self.sink.list(ctx, Some("roadmap_item")).await {
                Ok(existing) => {
                    for node in stale_planned(&existing, &produced, &boards_read) {
                        if let Err(error) = self.sink.delete(ctx, &node.instance_id).await {
                            tracing::warn!(%error, instance_id = %node.instance_id, "components-catalog: a gone roadmap gear could not be pruned");
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "components-catalog: roadmap gears not pruned");
                }
            }
        }

        // A component removed from its source is removed from the catalogue.
        //
        // The sync only ever added before, so a node outlived whatever produced
        // it: `studio-kit-sdlc` and `studio-kits-pm` sat in the graph named
        // after their repositories long after the scan learned to name a kit
        // after itself, and the page showed four kits where there were two.
        //
        // Scoped to what this run actually read, in two ways, because a sync
        // may name any subset of its sources. A node is a candidate only if it
        // says it came from a repository THIS run read (`synced_from`), and it
        // is deleted only if this run did not produce it. A crates.io-only run
        // reads no repository and therefore deletes nothing.
        //
        // `synced_from` is what makes this safe rather than the `repository`
        // field, which looks like it would do: fifty-nine of the hundred and
        // eighteen gear nodes on this stand come from crates.io alone and still
        // name `gears-rust` as their repository. Pruning on that would delete
        // every one of them.
        let read_repos: BTreeSet<String> = sources
            .repos
            .iter()
            .map(|r| r.repo.trim().to_string())
            .collect();
        let mut pruned = 0usize;
        if !read_repos.is_empty() {
            let produced: BTreeSet<&str> =
                all_nodes.iter().map(|n| n.instance_id.as_str()).collect();
            // Which repository modes this run actually read. A run over the
            // gears repository must not clear kits it never looked for.
            let read_modes: BTreeSet<&str> = sources
                .repos
                .iter()
                .map(|r| match RepoMode::parse(&r.mode) {
                    RepoMode::Kits => "kits",
                    RepoMode::Frontx => "frontx",
                    RepoMode::Gears => "gears",
                })
                .collect();
            for (type_id, scan_only) in [
                (gts::GEAR_TYPE, false),
                (gts::KIT_TYPE, read_modes.contains("kits")),
                (gts::FRONTX_TYPE, read_modes.contains("frontx")),
                // Every mode reads passports, so a run that read a repository
                // is the one that clears its gone services.
                (gts::SERVICE_TYPE, true),
            ] {
                let existing = match self.sink.list(ctx, Some(type_id)).await {
                    Ok(nodes) => nodes,
                    // A type the graph has never held is not an error, and a
                    // listing that fails must not fail the sync that already
                    // stored its results.
                    Err(error) => {
                        tracing::warn!(%error, type_id, "components-catalog: prune skipped a type");
                        continue;
                    }
                };
                let mut condemned = stale(&existing, &produced, &read_repos, scan_only);
                if type_id == gts::GEAR_TYPE && read_modes.contains("frontx") {
                    for node in misfiled_frontx(&existing, &produced) {
                        if !condemned.iter().any(|n| n.instance_id == node.instance_id) {
                            condemned.push(node);
                        }
                    }
                }
                for node in condemned {
                    let from = node
                        .value
                        .get("synced_from")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    match self.sink.delete(ctx, &node.instance_id).await {
                        Ok(()) => {
                            pruned += 1;
                            tracing::info!(
                                instance_id = %node.instance_id,
                                source = %from,
                                "components-catalog: pruned, gone from its source"
                            );
                        }
                        Err(error) => tracing::warn!(
                            %error,
                            instance_id = %node.instance_id,
                            "components-catalog: prune failed"
                        ),
                    }
                }
            }
        }

        // What the fields say now, kept for the next comparison. After the
        // prune, so a component this run removed is not given a snapshot; and
        // never the sync's failure -- the catalogue is written either way, and
        // a missing day of history is a gap in a chart, not a broken catalogue.
        if let Err(error) = self.record_snapshots(ctx).await {
            tracing::warn!(%error, "components-catalog: snapshots not recorded");
        }

        tracing::info!(
            gears = gears_total,
            kits = kits_total,
            micro_frontends = frontx_total,
            services = services_total,
            versions = versions_total,
            stored,
            pruned,
            "components-catalog: sync stored"
        );
        let counts = CatalogCounts {
            gears: gears_total,
            versions: versions_total,
            stored,
            boards_unread,
            registry: None,
            registry_error: None,
            left_to_platform: Vec::new(),
            not_owned: Vec::new(),
        };
        progress.set_with("done", counts.as_detail());
        Ok(counts)
    }

    /// The gears every roadmap board plans, as stored by the last sync that
    /// read each board: their payloads.
    pub async fn list_planned(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<Value>> {
        Ok(self
            .sink
            .list(ctx, Some("roadmap_item"))
            .await?
            .into_iter()
            .filter(|n| n.type_id == gts::ROADMAP_ITEM_TYPE)
            .map(|n| n.value)
            .collect())
    }

    /// Read back catalog nodes, optionally filtered by type substring
    /// (`gear`, `crate_version`).
    pub async fn list_nodes(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Vec<GtsNode>> {
        self.sink.list(ctx, type_filter).await
    }

    /// Every catalogued component's reconciled, graded values, and whether the
    /// component listing was truncated: what the values table, the roadmap
    /// report and the snapshots all read.
    pub async fn resolved_components(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<(Vec<ResolvedComponent>, bool)> {
        let (nodes, truncated) = self.list_component_nodes(ctx).await?;
        // Profiles are keyed by the component name they are about, which is
        // `gear_name` on the node rather than the node's own name.
        let mut profiles: HashMap<String, Value> = HashMap::new();
        for node in self.list_profiles(ctx).await? {
            if let Some(name) = node.value.get("gear_name").and_then(Value::as_str) {
                profiles.insert(name.to_owned(), node.value);
            }
        }
        // The schemas, for the grade: a component is graded by its type's
        // rules. Without them the values are still answered, only ungraded.
        let schemas = self.list_field_schemas(ctx).await.unwrap_or_default();

        let items = nodes
            .into_iter()
            .filter_map(|node| {
                let name = node.value.get("name").and_then(Value::as_str)?.to_owned();
                let profile = profiles.get(&name);
                let mut values = super::values::resolve(&node.value, profile);
                super::quality::attach(
                    &mut values,
                    super::reference::schema_for(&schemas, &node.type_id),
                );
                Some(ResolvedComponent {
                    category: super::values::category_of(&node.value, profile),
                    sources: super::values::sources_of(&node.type_id, &node.value, profile),
                    planned: node.type_id == gts::ROADMAP_ITEM_TYPE,
                    tier: node
                        .value
                        .get("tier")
                        .and_then(Value::as_str)
                        .unwrap_or(super::tiers::own_tier(ctx))
                        .to_owned(),
                    values,
                    name,
                })
            })
            .collect();
        Ok((items, truncated))
    }

    /// Snapshot every component's fields as of today (see `super::history`).
    pub async fn record_snapshots(&self, ctx: &SecurityContext) -> anyhow::Result<usize> {
        self.record_snapshots_on(ctx, time::OffsetDateTime::now_utc().date())
            .await
    }

    async fn record_snapshots_on(
        &self,
        ctx: &SecurityContext,
        date: time::Date,
    ) -> anyhow::Result<usize> {
        let (components, _) = self.resolved_components(ctx).await?;
        let day = date.to_string();
        let nodes: Vec<GtsNode> = components
            .iter()
            .map(|c| {
                gts::component_snapshot_node(
                    &c.name,
                    &day,
                    super::history::snapshot(&c.name, date, &c.values),
                )
            })
            .collect();
        self.sink.write_snapshots(ctx, &nodes).await?;
        Ok(nodes.len())
    }

    /// One component's snapshots over the last `days` days, today included,
    /// oldest first.
    pub async fn component_history(
        &self,
        ctx: &SecurityContext,
        component: &str,
        days: u32,
    ) -> anyhow::Result<Vec<Value>> {
        let today = super::history::day_of(time::OffsetDateTime::now_utc().date());
        let rows = self
            .sink
            .snapshots(ctx, Some(component), today - i64::from(days), today + 1)
            .await?;
        Ok(super::history::oldest_first(rows))
    }

    /// Each component as it was `days` days ago: its earliest snapshot from
    /// then on.
    pub async fn component_baselines(
        &self,
        ctx: &SecurityContext,
        days: u32,
    ) -> anyhow::Result<Vec<Value>> {
        let today = super::history::day_of(time::OffsetDateTime::now_utc().date());
        self.component_baselines_on(ctx, days, today).await
    }

    /// Read a week at a time from the window's start, and stop at the first
    /// week that has any snapshot at all.
    ///
    /// Not the whole window in one read: that is every component times every
    /// day, a hundred and fifty rows a day, to keep one row per component. A
    /// week is enough slack for syncs that skip a weekend; a component first
    /// snapshotted after that week is new in the window, and has no "before"
    /// to compare with -- which is the true answer for it.
    async fn component_baselines_on(
        &self,
        ctx: &SecurityContext,
        days: u32,
        today: i64,
    ) -> anyhow::Result<Vec<Value>> {
        const WEEK: i64 = 7;
        let mut from = today - i64::from(days);
        while from <= today {
            let rows = self
                .sink
                .snapshots(ctx, None, from, (from + WEEK).min(today + 1))
                .await?;
            if !rows.is_empty() {
                return Ok(super::history::earliest_per_component(rows));
            }
            from += WEEK;
        }
        Ok(Vec::new())
    }

    /// Read the editable, Studio-owned metadata for all catalogued gears: the
    /// platform's, with this organization's annotations over them, and the
    /// organization's own (`super::tiers::join_profiles`).
    pub async fn list_profiles(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<GtsNode>> {
        let (own, platform) = tokio::join!(
            self.sink.list(ctx, Some("gear_profile")),
            self.platform_profiles(ctx)
        );
        let own = own?;
        Ok(match platform {
            Some(platform) => super::tiers::join_profiles(platform, own),
            None => super::tiers::join_profiles(Vec::new(), own)
                .into_iter()
                .map(|mut n| {
                    if super::tiers::is_platform(ctx)
                        && let Some(obj) = n.value.as_object_mut()
                    {
                        obj.insert("tier".into(), Value::String(super::tiers::PLATFORM.into()));
                    }
                    n
                })
                .collect(),
        })
    }

    /// Upsert a gear profile without touching the crates.io-owned catalog node.
    /// The profile is deliberately an open JSON object: platform teams can add
    /// a field to their delivery model without a backend migration.
    pub async fn save_profile(
        &self,
        ctx: &SecurityContext,
        gear_name: &str,
        profile: Value,
    ) -> anyhow::Result<GtsNode> {
        let _changed = self.changed();
        let gear_name = gear_name.trim();
        if gear_name.is_empty()
            || gear_name.len() > 128
            || !gear_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            anyhow::bail!("gear name must be a crate-style identifier");
        }
        let mut value = profile
            .as_object()
            .cloned()
            .ok_or_else(|| anyhow!("gear profile must be a JSON object"))?;
        value.insert("gear_name".to_owned(), Value::String(gear_name.to_owned()));
        value
            .entry("title".to_owned())
            .or_insert_with(|| Value::String(gear_name.to_owned()));
        // A platform component's facts are the platform's: the organization
        // keeps its annotation only, and reads it laid over them (ADR-0042).
        let platform = self
            .platform_profiles(ctx)
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|n| {
                n.value
                    .get("gear_name")
                    .and_then(Value::as_str)
                    .is_some_and(|g| g.eq_ignore_ascii_case(gear_name))
            });
        let stored = match &platform {
            Some(_) => super::tiers::annotation_of(Value::Object(value)),
            None => Value::Object(value),
        };
        let node = gts::gear_profile_node(gear_name, stored);
        self.sink.register_types(ctx).await?;
        self.sink
            .upsert(ctx, std::slice::from_ref(&node), &[])
            .await?;
        Ok(match platform {
            Some(platform) => {
                let mut joined = super::tiers::join_profiles(vec![platform], vec![node]);
                joined.pop().unwrap_or_else(|| {
                    gts::gear_profile_node(gear_name, Value::Object(serde_json::Map::new()))
                })
            }
            None => node,
        })
    }

    /// The field schemas this tenant renders component pages against: the
    /// built-ins with the tenant's own laid over them.
    ///
    /// Best-effort on the read: a graph that will not answer costs the
    /// overrides, not the page. Falling back to the built-ins is the same
    /// behaviour a caller got before schemas were stored at all, so a degraded
    /// graph makes the Components page older, not broken.
    pub async fn list_field_schemas(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<Vec<TypeFieldSchema>> {
        // The two tiers are independent walks, read side by side.
        let platform_ctx = self.platform_read_ctx(ctx).await;
        let (own, platform) = tokio::join!(self.stored_field_schemas(ctx), async {
            match &platform_ctx {
                Some(p) => self.stored_field_schemas(p).await,
                None => Vec::new(),
            }
        });
        let mut schemas =
            super::tiers::layered_schemas(field_schema::builtin_schemas(), platform, own);
        // A mark stored before it was refused does not count.
        for s in &mut schemas {
            s.component &= field_schema::may_be_component(&s.describes);
        }
        Ok(schemas)
    }

    /// One tenant's own field-schema records, unparseable ones skipped.
    async fn stored_field_schemas(&self, ctx: &SecurityContext) -> Vec<TypeFieldSchema> {
        let stored = match self.sink.list(ctx, Some("field_schema")).await {
            Ok(nodes) => nodes,
            Err(e) => {
                tracing::warn!(
                    error = %format!("{e:#}"),
                    "components-catalog: field schemas unreadable — serving the built-ins"
                );
                Vec::new()
            }
        };
        let parsed: Vec<TypeFieldSchema> = stored
            .into_iter()
            .filter_map(
                |n| match serde_json::from_value::<TypeFieldSchema>(n.value) {
                    Ok(schema) if !schema.describes.trim().is_empty() => Some(schema),
                    // A stored schema that no longer parses is a schema this build
                    // cannot render. Skipping it falls back to the built-in, which
                    // is a page; refusing the whole list would be no page at all.
                    Ok(_) => None,
                    Err(e) => {
                        tracing::warn!(
                            node = %n.instance_id,
                            error = %e,
                            "components-catalog: skipping an unparseable field schema"
                        );
                        None
                    }
                },
            )
            .collect();
        parsed
    }

    /// How many nodes of each type the graph holds.
    ///
    /// Its own read, deliberately. A count is one projection per type and the
    /// list is hundreds of types, where [`Self::list_types`] is two reads; the
    /// Objects page shows its table first and fills the numbers in, rather
    /// than making every caller of the type list pay for arithmetic it did not
    /// ask for.
    ///
    /// Abstract types are skipped rather than counted: a family is derived
    /// from and never instantiated, so its count is zero by construction and
    /// asking the graph would be a query to learn nothing.
    pub async fn count_types(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<TypeCount>> {
        use futures_util::stream::{self, StreamExt, TryStreamExt};
        let types = self.sink.node_types(ctx).await?;
        // A few counts at a time, in the types' order: one after another,
        // 113 types took 7-8 s on the local stand and 13 s on the walk of
        // 2026-11-17, and Admin › Objects waited for all of them.
        stream::iter(types)
            .map(|t| async move {
                if t.is_abstract {
                    return Ok(TypeCount {
                        leaf_id: t.leaf_id,
                        count: 0,
                        capped: false,
                    });
                }
                let (count, capped) = self
                    .sink
                    .count_of_type(ctx, &t.type_id, TYPE_COUNT_CAP)
                    .await?;
                Ok::<_, anyhow::Error>(TypeCount {
                    leaf_id: t.leaf_id,
                    count,
                    capped,
                })
            })
            .buffered(TYPE_COUNT_CONCURRENCY)
            .try_collect()
            .await
    }

    /// The nodes the Components page lists: every node of every type this
    /// organization marked as a component.
    ///
    /// This is where the mark stops being a label and starts deciding
    /// something. The list used to be "nodes of `catalog.gear.v1~`", which
    /// made "what is a component" a constant in this file; it is now a
    /// question the organization answers on the Objects page.
    ///
    /// Returns whether the cap cut the list short, because a page that
    /// silently shows some of a marked type is worse than one that says it is
    /// showing part of it.
    pub async fn list_component_nodes(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<(Vec<CatalogNodeView>, bool)> {
        let tiered = self.list_component_nodes_tiered(ctx).await?;
        Ok((tiered.nodes, tiered.truncated))
    }

    /// [`Self::list_component_nodes`] with what the join left out: the
    /// platform's components and the organization's, each marked with its
    /// tier, an organization component the platform shadows counted rather
    /// than listed (`super::tiers::join_nodes`).
    pub async fn list_component_nodes_tiered(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<TieredNodes> {
        let marked: Vec<String> = self
            .list_field_schemas(ctx)
            .await?
            .into_iter()
            .filter(|s| s.component)
            .map(|s| gts::graph_type_id(&s.describes))
            .collect();
        if marked.is_empty() {
            return Ok(TieredNodes {
                nodes: Vec::new(),
                truncated: false,
                shadowed: Vec::new(),
            });
        }
        // The organization's tier and the platform's are independent walks,
        // read side by side.
        let platform_ctx = self.platform_read_ctx(ctx).await;
        let (own, platform) = tokio::join!(
            self.sink.list_of_types(ctx, &marked, COMPONENT_LIST_CAP),
            async {
                match &platform_ctx {
                    Some(p) => best_effort(
                        self.sink
                            .list_of_types(p, &marked, COMPONENT_LIST_CAP)
                            .await,
                    ),
                    None => None,
                }
            }
        );
        let (mut nodes, truncated) = own?;
        // A planned gear is a component until code for it is catalogued; then
        // that component carries the plan, and listing both would show one
        // gear twice.
        nodes.retain(|n| !is_implemented_plan(n));
        Ok(match platform {
            Some((mut platform, platform_truncated)) => {
                platform.retain(|n| !is_implemented_plan(n));
                let joined = super::tiers::join_nodes(platform, nodes);
                TieredNodes {
                    nodes: joined.nodes,
                    truncated: truncated || platform_truncated,
                    shadowed: joined.shadowed,
                }
            }
            None => TieredNodes {
                nodes: super::tiers::mark_all(nodes, super::tiers::own_tier(ctx)),
                truncated,
                shadowed: Vec::new(),
            },
        })
    }

    /// Every node type the graph holds, with what the studio says about each.
    ///
    /// The union of two lists, because neither alone is the answer: the graph
    /// knows which types exist, and the studio's records know which of them an
    /// organization treats as components. A type can appear in one and not the
    /// other -- a marked type whose gear has not written a node yet, an
    /// artifact type nobody has an opinion about -- and both belong on a page
    /// whose job is to let someone form that opinion.
    ///
    /// Abstract types (the families and bases) are listed and flagged rather
    /// than filtered out, so the page can say why one cannot be marked instead
    /// of leaving a reader to wonder where it went.
    pub async fn list_types(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<CatalogTypeView>> {
        let schemas = self.list_field_schemas(ctx).await?;
        let by_leaf: HashMap<&str, &TypeFieldSchema> =
            schemas.iter().map(|s| (s.describes.as_str(), s)).collect();

        let mut views: BTreeMap<String, CatalogTypeView> = BTreeMap::new();
        // Best-effort, like the schema read: a graph that will not list its
        // ontology still leaves the marked types visible, which is a degraded
        // page rather than none.
        let graph_types = match self.sink.node_types(ctx).await {
            Ok(types) => types,
            Err(e) => {
                tracing::warn!(
                    error = %format!("{e:#}"),
                    "components-catalog: the graph would not list its node types"
                );
                Vec::new()
            }
        };
        for t in graph_types {
            let record = by_leaf.get(t.leaf_id.as_str());
            views.insert(
                t.leaf_id.clone(),
                CatalogTypeView {
                    type_id: t.type_id,
                    leaf_id: t.leaf_id,
                    is_abstract: t.is_abstract,
                    component: record.is_some_and(|r| r.component),
                    schema: record.map_or("none", |r| schema_owner(r)).to_owned(),
                },
            );
        }
        for schema in &schemas {
            views
                .entry(schema.describes.clone())
                .or_insert_with(|| CatalogTypeView {
                    // Nothing has written a node of this type into this
                    // tenant's graph, so there is no stored id to report.
                    type_id: String::new(),
                    leaf_id: schema.describes.clone(),
                    is_abstract: false,
                    component: schema.component,
                    schema: schema_owner(schema).to_owned(),
                });
        }
        Ok(views.into_values().collect())
    }

    /// Mark a type as a component, or take the mark off.
    ///
    /// The Components page then lists it -- which is the whole mechanism: what
    /// counts as a component stops being what this build happened to sync and
    /// becomes what the organization says its building blocks are.
    ///
    /// Writes only a mark, never a layout, and a record that ends up agreeing
    /// with what the tenant would inherit is deleted rather than stored: an
    /// override that overrides nothing is a trap for whoever reads it next.
    pub async fn set_type_component(
        &self,
        ctx: &SecurityContext,
        describes: &str,
        component: bool,
    ) -> anyhow::Result<TypeFieldSchema> {
        let describes = describes.trim();
        if !is_gts_type_id(describes) {
            anyhow::bail!("`{describes}` is not a GTS type id");
        }
        if component && !field_schema::may_be_component(describes) {
            anyhow::bail!(
                "`{describes}` is the metadata Studio keeps beside a component, not a component of its own"
            );
        }
        let mut record = self
            .stored_field_schema(ctx, describes)
            .await?
            .unwrap_or_else(|| TypeFieldSchema::empty_for(describes));
        record.component = component;
        self.put_or_prune(ctx, record).await
    }

    /// Whether a tenant with no record of its own for `describes` treats it
    /// as a component: the platform's mark when the platform has one
    /// (ADR-0042), else the built-in's.
    async fn inherited_component(&self, ctx: &SecurityContext, describes: &str) -> bool {
        if let Some(p) = self.platform_read_ctx(ctx).await
            && let Ok(Some(platform)) = self.stored_field_schema(&p, describes).await
        {
            return platform.component;
        }
        field_schema::builtin_component(describes)
    }

    /// This tenant's own record for one type, before any built-in is laid
    /// under it. The overlaid read cannot answer this: it cannot tell a
    /// built-in from a tenant record that happens to agree with it.
    async fn stored_field_schema(
        &self,
        ctx: &SecurityContext,
        describes: &str,
    ) -> anyhow::Result<Option<TypeFieldSchema>> {
        let want = gts::field_schema_instance_id(describes);
        let nodes = self.sink.list(ctx, Some("field_schema")).await?;
        Ok(nodes
            .into_iter()
            .find(|n| n.instance_id == want)
            .and_then(|n| serde_json::from_value::<TypeFieldSchema>(n.value).ok()))
    }

    /// Store a record, or delete it when it no longer differs from what the
    /// tenant inherits. Returns what a reader would now see for that type.
    async fn put_or_prune(
        &self,
        ctx: &SecurityContext,
        mut record: TypeFieldSchema,
    ) -> anyhow::Result<TypeFieldSchema> {
        let _changed = self.changed();
        let inherited = self.inherited_component(ctx, &record.describes).await;
        if !record.adds_anything(inherited) {
            self.sink
                .delete(ctx, &gts::field_schema_instance_id(&record.describes))
                .await?;
            return Ok(field_schema::builtin_schemas()
                .into_iter()
                .find(|s| s.describes == record.describes)
                .unwrap_or_else(|| TypeFieldSchema {
                    component: inherited,
                    ..TypeFieldSchema::empty_for(&record.describes)
                }));
        }
        record.owner = if record.groups.is_empty() {
            // A mark carries no layout, so it does not make this tenant the
            // author of one -- the overlay says the same thing on the read side.
            "builtin".to_owned()
        } else {
            "tenant".to_owned()
        };
        let node = gts::field_schema_node(&record.describes, field_schema::to_payload(&record)?);
        self.sink.register_types(ctx).await?;
        self.sink
            .upsert(ctx, std::slice::from_ref(&node), &[])
            .await?;
        Ok(record)
    }

    /// Store this tenant's own schema for one component type, replacing
    /// whatever it inherited. `describes` is a GTS type id and is the identity:
    /// saving twice for the same type replaces rather than accumulates.
    ///
    /// The type need not be one this build knows. That is the point of storing
    /// schemas rather than shipping them: a deployment that catalogues a
    /// component kind we have never heard of can give it a page.
    pub async fn save_field_schema(
        &self,
        ctx: &SecurityContext,
        describes: &str,
        schema: Value,
    ) -> anyhow::Result<TypeFieldSchema> {
        let describes = describes.trim();
        if !is_gts_type_id(describes) {
            anyhow::bail!(
                "`describes` must be a GTS type id such as gts.cf.studio.catalog.gear.v1~, got `{describes}`"
            );
        }
        let mut schema: TypeFieldSchema = serde_json::from_value(schema)
            .map_err(|e| anyhow!("a field schema must be {{groups, composition, …}}: {e}"))?;
        // The path says which type this is for; a body that disagrees with it
        // would give one node two identities.
        schema.describes = describes.to_owned();
        // A layout and a mark are two statements about one type, and this
        // endpoint carries only the first. Whatever the organization already
        // decided about whether the type is a component survives writing a new
        // page for it.
        schema.component = match self.stored_field_schema(ctx, describes).await? {
            Some(stored) => stored.component,
            None => self.inherited_component(ctx, describes).await,
        };
        self.put_or_prune(ctx, schema).await
    }

    /// Drop this tenant's own schema for a type, falling back to the built-in.
    ///
    /// Idempotent: reverting a type that was never overridden succeeds, because
    /// the caller is asking for a state ("this tenant has no schema of its
    /// own"), not for an event.
    pub async fn delete_field_schema(
        &self,
        ctx: &SecurityContext,
        describes: &str,
    ) -> anyhow::Result<()> {
        let _changed = self.changed();
        let describes = describes.trim();
        if !is_gts_type_id(describes) {
            anyhow::bail!("`describes` must be a GTS type id, got `{describes}`");
        }
        // Reverting a layout is not withdrawing an opinion about what the type
        // IS. If the organization marked it a component, it stays one -- and if
        // that mark is all that is left and it agrees with the built-in, the
        // record goes.
        match self.stored_field_schema(ctx, describes).await? {
            Some(stored) => {
                self.put_or_prune(ctx, stored.without_layout()).await?;
            }
            None => {
                self.sink
                    .delete(ctx, &gts::field_schema_instance_id(describes))
                    .await?;
            }
        }
        Ok(())
    }

    /// The project's code and every crate its Cargo manifests depend on:
    /// the gear repository when one is connected, the project's own sources
    /// otherwise. `None` when there is neither.
    pub async fn project_dependencies(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<(String, BTreeSet<String>)>> {
        let (repos, refused) = self.project_repos(ctx, ctx, project_id).await?;
        log_refused(project_id, &refused);
        if repos.is_empty() {
            return Ok(None);
        }
        // The repositories are read side by side, then judged in their order,
        // so an owned repository that cannot be read still fails the call
        // the way it did when they were read one after another.
        let enrichers = self.enrichers_on_clones(ctx, project_id, repos).await?;
        let reached = self.reach(ctx).await?;
        // A loop rather than a closure over `iter()`: a closure borrowing
        // each pair is not general enough for the `Send` the async trait
        // asks of this future.
        let mut reads = Vec::with_capacity(enrichers.len());
        for (_, enricher) in &enrichers {
            reads.push(enricher.cargo_dependencies(&reached));
        }
        let found = futures_util::future::join_all(reads).await;
        let mut read = Vec::new();
        let mut deps = BTreeSet::new();
        for ((target, _), found) in enrichers.into_iter().zip(found) {
            match found {
                Ok(found) => {
                    deps.extend(found);
                    read.push(target.repo);
                }
                Err(e) if target.owned => {
                    return Err(anyhow::Error::new(super::port::CodeUnreadable {
                        repo: target.repo,
                        reason: format!("{e:#}"),
                    }));
                }
                Err(e) => {
                    tracing::warn!(project_id, repo = target.repo, error = %format!("{e:#}"), "studio-components-catalog: a project source could not be read");
                }
            }
        }
        if read.is_empty() {
            return Ok(None);
        }
        Ok(Some((read.join(", "), deps)))
    }

    /// The gears the project's own code declares (`project_gears`), read
    /// from the same repositories as [`Self::project_dependencies`]. Empty
    /// when there is no code to read. A source that cannot be read is skipped
    /// and logged, the project's gear repository included: these gears add
    /// to the catalogue's, and the catalogue's answer stands without them.
    pub async fn project_gears(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Vec<super::project_gears::LocalGear>> {
        let (repos, refused) = self.project_repos(ctx, ctx, project_id).await?;
        log_refused(project_id, &refused);
        let mut out: Vec<super::project_gears::LocalGear> = Vec::new();
        if repos.is_empty() {
            return Ok(out);
        }
        let enrichers = self.enrichers_on_clones(ctx, project_id, repos).await?;
        let reached = self.reach(ctx).await?;
        for (target, enricher) in enrichers {
            match enricher.project_gears(&reached, &self.project_gears).await {
                Ok(found) => {
                    for gear in found.iter() {
                        if !out.iter().any(|g| g.name.eq_ignore_ascii_case(&gear.name)) {
                            out.push(gear.clone());
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(project_id, repo = target.repo, error = %format!("{e:#}"), "studio-components-catalog: a project repository's gears could not be read");
                }
            }
        }
        Ok(out)
    }

    /// A reader per repository. An invalid gear repository is an error; an
    /// invalid source is skipped.
    pub(super) fn enrichers(
        &self,
        repos: Vec<ProjectRepo>,
    ) -> anyhow::Result<Vec<(ProjectRepo, RepoEnricher)>> {
        let repositories = self
            .repositories()
            .ok_or_else(|| anyhow!("no connector service is available for repository sources"))?;
        let mut out = Vec::new();
        for target in repos {
            match RepoEnricher::new(
                Arc::clone(&repositories),
                target.tenant,
                target.connection_id,
                target.repo.clone(),
                target.branch.clone(),
                RepoMode::parse("gears"),
            ) {
                Some(enricher) => out.push((target, enricher)),
                None if target.owned => {
                    return Err(anyhow!("invalid gear repository for the project"));
                }
                None => {}
            }
        }
        Ok(out)
    }

    /// [`Self::enrichers`], each reading the server's one checkout of its
    /// repository (`artifact_ingest::port::ProjectCheckout`): its tree is
    /// `git ls-tree`, its files are read from disk and its history is
    /// `git log`, so the provider is not asked. A project source no sync has
    /// cloned yet fails as "not synced" rather than being read through the
    /// provider. Only a gear repository recorded apart from the sources --
    /// not a project source, so it has no project checkout -- is still read
    /// through its connection.
    pub(super) async fn enrichers_on_clones(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        repos: Vec<ProjectRepo>,
    ) -> anyhow::Result<Vec<(ProjectRepo, RepoEnricher)>> {
        let enrichers = self.enrichers(repos)?;
        let dirs = self.clone_dirs(ctx, project_id).await;
        let mut out = Vec::with_capacity(enrichers.len());
        for (target, enricher) in enrichers {
            let enricher = match dirs.get(&target.repo.trim().to_ascii_lowercase()) {
                Some(Some(dir)) => enricher.with_checkout(dir.clone()).offline(),
                Some(None) => enricher.offline(),
                None => enricher,
            };
            out.push((target, enricher));
        }
        Ok(out)
    }

    /// `(owner/repo, commit)` of the server's checkout of each project
    /// source, sorted: the commit the last sync read, which the code is read
    /// at.
    pub async fn clone_commits(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .project_checkouts(ctx, project_id)
            .await
            .into_iter()
            .filter_map(|(s, c)| Some((s.full_path.trim().to_ascii_lowercase(), c?.commit)))
            .collect();
        out.sort();
        out
    }

    /// `owner/repo` (lowercase) -> the server's checkout of each project
    /// source, `None` for a source no sync has cloned yet.
    async fn clone_dirs(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> std::collections::HashMap<String, Option<std::path::PathBuf>> {
        self.project_checkouts(ctx, project_id)
            .await
            .into_iter()
            .map(|(s, c)| (s.full_path.trim().to_ascii_lowercase(), c.map(|c| c.dir)))
            .collect()
    }

    /// The project's sources with the server's checkout of each.
    async fn project_checkouts(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> Vec<(
        studio_kit_ports::sources::ProjectSource,
        Option<studio_kit_ports::checkout::SourceCheckout>,
    )> {
        let (Some(hub), Ok(project)) = (self.hub.get(), Uuid::parse_str(project_id.trim())) else {
            return Vec::new();
        };
        let Ok(checkouts) = hub.get::<dyn studio_kit_ports::checkout::ProjectCheckout>() else {
            return Vec::new();
        };
        checkouts.project_checkouts(ctx, project).await
    }

    /// Where the project's code is: the gear repository when one is
    /// connected -- what a `new_gears` project writes into -- and otherwise
    /// the repositories it was seeded from, which its config records
    /// (`project_sources`), each through the connection it names. Empty when
    /// there is neither.
    ///
    /// Only a repository read through a connection the organization owns is
    /// answered ([`super::ownership`]): one whose connection is held above
    /// the organization -- the platform's root, found by walking up from the
    /// project -- comes back as a refused [`RepoWalk`] instead. `ctx` is
    /// the context the connections are read in (the project's, for the
    /// walk); `org_ctx` is the organization's, which names the organization
    /// and reads the tree.
    pub(super) async fn project_repos(
        &self,
        ctx: &SecurityContext,
        org_ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<(Vec<ProjectRepo>, Vec<RepoWalk>)> {
        let repos = self.project_repos_unchecked(ctx, project_id).await?;
        let tree = TreeAs(self, org_ctx);
        Ok(super::ownership::split_owned(org_ctx.subject_tenant_id(), repos, &tree).await)
    }

    /// The parent of `tenant` as `ctx` reads the tree: `Some(None)` for a
    /// tenant without one, `None` when it cannot be read.
    pub(super) async fn parent_of(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> Option<Option<Uuid>> {
        let am = self.account_management.get()?;
        am.get_tenant(ctx, tenant)
            .await
            .ok()
            .map(|t| t.parent_id.map(|p| p.0))
    }

    /// Whether `tenant` is `org` or below it ([`super::ownership::within`]).
    pub(super) async fn tenant_within(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        tenant: Uuid,
    ) -> bool {
        super::ownership::within(org, tenant, &TreeAs(self, ctx)).await
    }

    /// The tenant holding connection `connection_id`, found from `tenant`
    /// as `ctx` reads the catalogue: the row's holder, possibly above
    /// `tenant` (the connection catalogue's `ConnectionInfo::holder`).
    /// `None` when there is none to find.
    pub(super) async fn connection_holder(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Uuid,
    ) -> Option<Uuid> {
        self.connection_catalog()?
            .find(ctx, tenant, connection_id)
            .await
            .map(|c| c.holder)
    }

    /// Take out of an organization's sync every source read through a
    /// connection the organization does not own
    /// ([`super::ownership::retain_owned_sources`]), and say which. The
    /// platform's own sync, in the root, keeps the root's connections.
    pub async fn retain_owned_sources(
        &self,
        ctx: &SecurityContext,
        sources: &mut SyncSources,
    ) -> Vec<String> {
        // On the core's proof of the organization (the run's own): without
        // one, no connection is the organization's. Without connections
        // there is nothing to read through and nothing to ask.
        let reached = match self.repositories() {
            Some(_) => match self.reach(ctx).await {
                Ok(reached) => Some(reached),
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), "studio-components-catalog: the organization is not reached; no source is read through a connection");
                    None
                }
            },
            None => None,
        };
        let refused = super::ownership::retain_owned_sources(
            ctx.subject_tenant_id(),
            sources,
            &OwnsAs(self, reached),
            &TreeAs(self, ctx),
        )
        .await;
        if !refused.is_empty() {
            tracing::warn!(organization_id = %ctx.subject_tenant_id(), ?refused, "studio-components-catalog: sources read through a connection the organization does not own are not read");
        }
        refused
    }

    /// [`Self::project_repos`] before the ownership check: each repository
    /// with the tenant holding its connection.
    async fn project_repos_unchecked(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Vec<ProjectRepo>> {
        let gear_repo = match self.project_products() {
            Some(products) => products.gear_repo(ctx, project_id).await?,
            None => None,
        };
        // The project's sources are its repositories (one repository, one
        // source); the gear repository, while it is still recorded apart, is
        // one more of them, read first. One repository is read once, by its
        // address, whichever connection each record names.
        let sources = self.source_repos(ctx, project_id).await;
        let Some(v) = gear_repo else {
            return Ok(sources);
        };
        let mut out = self.gear_repo_target(ctx, &v).await?;
        for source in sources {
            if !out.iter().any(|r| same_repository(&r.repo, &source.repo)) {
                out.push(source);
            }
        }
        Ok(out)
    }

    /// The project's recorded gear repository as a read target; none when it
    /// names no repository.
    async fn gear_repo_target(
        &self,
        ctx: &SecurityContext,
        v: &Value,
    ) -> anyhow::Result<Vec<ProjectRepo>> {
        let text = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let repo = text("repo");
        if repo.is_empty() {
            return Ok(Vec::new());
        }
        let tenant = Uuid::parse_str(&text("tenant"))
            .map_err(|_| anyhow!("the project's gear repo names no tenant"))?;
        let connection_id = Uuid::parse_str(&text("connection_id")).ok();
        // The tenant it names is where the read starts; the connection may be
        // held above it.
        let holder = match connection_id {
            Some(id) => self.connection_holder(ctx, tenant, id).await,
            None => None,
        }
        .unwrap_or(tenant);
        Ok(vec![ProjectRepo {
            tenant,
            holder,
            connection_id,
            repo,
            branch: text("branch"),
            owned: true,
        }])
    }

    /// The repositories a project was seeded from. One whose connection the
    /// caller cannot see is skipped and logged, so one private repository
    /// does not hide the others.
    pub(super) async fn source_repos(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> Vec<ProjectRepo> {
        self.source_repos_checked(ctx, project_id).await.0
    }

    /// [`Self::source_repos`], and every source left out with why: the
    /// project's config could not be read (`project config`), a source names
    /// no connection, or its connection is not visible -- deleted, or another
    /// user's personal one. Each is logged with the project and the source.
    pub(super) async fn source_repos_checked(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> (Vec<ProjectRepo>, Vec<SkippedSource>) {
        let (Some(am), Some(connectors)) =
            (self.account_management.get(), self.connection_catalog())
        else {
            return (Vec::new(), Vec::new());
        };
        let Ok(project) = Uuid::parse_str(project_id) else {
            return (Vec::new(), Vec::new());
        };
        let mut out: Vec<ProjectRepo> = Vec::new();
        let mut skipped = Vec::new();
        let sources = match studio_kit_ports::sources::read_checked(am.as_ref(), ctx, project).await
        {
            Ok(s) => s.unwrap_or_default(),
            Err(reason) => {
                skipped.push(SkippedSource::new(
                    project_id,
                    studio_kit_ports::sources::CONFIG_SOURCE,
                    reason,
                ));
                Vec::new()
            }
        };
        for source in sources {
            let Some(connection_id) = source.connection_id else {
                skipped.push(SkippedSource::new(
                    project_id,
                    &source.full_path,
                    "it names no connection: pick one for it in the project's Sources".into(),
                ));
                continue;
            };
            match connectors.find(ctx, project, connection_id).await {
                Some(c) => out.push(ProjectRepo {
                    tenant: c.located,
                    holder: c.holder,
                    connection_id: Some(connection_id),
                    repo: source.full_path,
                    branch: source.branch.unwrap_or_default(),
                    owned: false,
                }),
                None => skipped.push(SkippedSource::new(
                    project_id,
                    &source.full_path,
                    format!(
                        "its connection {connection_id} is not visible here: it was deleted, \
                         or it belongs to another user (personal scope)"
                    ),
                )),
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|r| seen.insert(r.repo.trim().to_ascii_lowercase()));
        (out, skipped)
    }
}

/// A project source a read left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkippedSource {
    /// `owner/repo`, or `project config`.
    pub(crate) source: String,
    pub(crate) reason: String,
}

impl SkippedSource {
    /// Logged with the project and the source as it is made: a left-out
    /// source is never silent.
    pub(crate) fn new(project_id: &str, source: &str, reason: String) -> Self {
        tracing::warn!(
            project_id,
            repo = source,
            %reason,
            "studio-components-catalog: a project source is not readable"
        );
        Self {
            source: source.to_owned(),
            reason,
        }
    }
}

/// Whether two `owner/name` spellings are one repository.
fn same_repository(a: &str, b: &str) -> bool {
    a.trim()
        .trim_matches('/')
        .eq_ignore_ascii_case(b.trim().trim_matches('/'))
}

/// The tenant tree as `ctx` reads it ([`CatalogService::parent_of`]).
pub(super) struct TreeAs<'a>(
    pub(super) &'a CatalogService,
    pub(super) &'a SecurityContext,
);

#[async_trait::async_trait]
impl super::ownership::Tree for TreeAs<'_> {
    async fn parent_of(&self, tenant: Uuid) -> Option<Option<Uuid>> {
        self.0.parent_of(self.1, tenant).await
    }
}

/// Whose connections the proven organization may use: the core's rule
/// (`Repositories::ensure_owned`). Every one is let through where there is
/// no connector at all (nothing is read through one), none where the
/// organization was not reached.
struct OwnsAs<'a>(&'a CatalogService, Option<Reached>);

#[async_trait::async_trait]
impl super::ownership::Owns for OwnsAs<'_> {
    async fn owns(&self, tenant: Uuid, connection_id: Option<Uuid>) -> bool {
        let Some(repositories) = self.0.repositories() else {
            return true;
        };
        match &self.1 {
            Some(reached) => repositories
                .ensure_owned(reached, tenant, connection_id, "github")
                .await
                .is_ok(),
            None => false,
        }
    }
}

/// An on-demand read's repositories refused for their connection: skipped
/// and logged, like one that cannot be read.
fn log_refused(project_id: &str, refused: &[RepoWalk]) {
    for r in refused {
        tracing::warn!(project_id, repo = r.repo, error = ?r.error, "studio-components-catalog: a project repository is not read through a connection the organization does not own");
    }
}

/// One repository a project's code is in.
pub(crate) struct ProjectRepo {
    /// The tenant the read starts from: its catalogue (possibly inherited)
    /// lists the connection.
    pub(super) tenant: Uuid,
    /// The tenant whose catalogue row holds the connection -- what the
    /// ownership rule asks ([`super::ownership`]); possibly above `tenant`.
    pub(super) holder: Uuid,
    pub(super) connection_id: Option<Uuid>,
    /// `owner/name`.
    pub(super) repo: String,
    pub(super) branch: String,
    /// The project's own gear repository: failing to read it is the answer,
    /// where a source that cannot be read is skipped.
    pub(super) owned: bool,
}

/// One phase, with what has been counted when it starts. Free-standing because
/// it needs nothing from the service.
///
/// One database UPDATE per call, so this belongs on phase boundaries. The
/// per-crate loop qualifies only because crates.io is paced at roughly one
/// request a second — a report per item in a tight loop would not.
fn report(progress: &SyncReporter, phase: String, gears: usize, versions: usize, stored: usize) {
    progress.set_with(
        phase,
        CatalogCounts {
            gears,
            versions,
            stored,
            ..CatalogCounts::default()
        }
        .as_detail(),
    );
}

/// Build a gear node, its version nodes and the `has_version` edges from one
/// crate's detail. Returns (nodes, edges, version-count).
fn build_gear(detail: &CrateDetail) -> (Vec<GtsNode>, Vec<GtsEdge>, usize) {
    let name = detail.krate.name.clone();
    let gear_id = gts::gear_instance_id(&name);

    // The newest non-yanked version that declares a licence — surfaced on the
    // gear node so the catalogue's Licence field fills without a manual entry.
    let latest_license = detail
        .versions
        .iter()
        .find(|v| v.yanked != Some(true) && v.license.is_some())
        .or_else(|| detail.versions.first())
        .and_then(|v| v.license.clone());

    let gear_value = json!({
        "title": name,
        "name": name,
        "kind": classify_kind(&name),
        "description": detail.krate.description,
        "max_version": detail.krate.max_version,
        "newest_version": detail.krate.newest_version,
        "max_stable_version": detail.krate.max_stable_version,
        "num_versions": detail.krate.num_versions,
        "downloads": detail.krate.downloads,
        "recent_downloads": detail.krate.recent_downloads,
        "created_at": detail.krate.created_at,
        "updated_at": detail.krate.updated_at,
        "repository": detail.krate.repository,
        "documentation": detail.krate.documentation,
        "homepage": detail.krate.homepage,
        "keywords": detail.keywords,
        "categories": detail.categories,
        "license": latest_license,
    });

    let mut nodes: Vec<GtsNode> = Vec::with_capacity(detail.versions.len() + 1);
    let mut edges: Vec<GtsEdge> = Vec::with_capacity(detail.versions.len());
    nodes.push(gts::gear_node(&name, gear_value));

    for v in &detail.versions {
        let published_by = v
            .published_by
            .as_ref()
            .and_then(|p| p.name.clone().or_else(|| p.login.clone()));
        let vvalue = json!({
            "title": format!("{name}@{}", v.num),
            "crate": name,
            "num": v.num,
            "created_at": v.created_at,
            "updated_at": v.updated_at,
            "yanked": v.yanked,
            "yank_message": v.yank_message,
            "license": v.license,
            "rust_version": v.rust_version,
            "edition": v.edition,
            "crate_size": v.crate_size,
            "downloads": v.downloads,
            "has_lib": v.has_lib,
            "published_by": published_by,
        });
        let vnode = gts::crate_version_node(&name, &v.num, vvalue);
        edges.push(gts::has_version_edge(&gear_id, &vnode.instance_id));
        nodes.push(vnode);
    }

    let vers = detail.versions.len();
    (nodes, edges, vers)
}

/// The organization's nodes from repositories its sync now leaves to the
/// platform (`left`, by repository): copies the platform's catalogue reads
/// for everyone. Only a node that says it came from one of them
/// (`synced_from`) qualifies; a crates.io gear, which records none, is the
/// platform's to shadow by name and is left alone.
fn left_behind<'a>(existing: &'a [GtsNode], left: &BTreeSet<String>) -> Vec<&'a GtsNode> {
    existing
        .iter()
        .filter(|node| {
            node.value
                .get("synced_from")
                .and_then(Value::as_str)
                .is_some_and(|from| left.contains(&from.trim().to_ascii_lowercase()))
        })
        .collect()
}

/// Which of the catalogue's existing nodes this run has made stale.
///
/// A node qualifies on two counts, and both matter:
///
/// * it says it came from a repository THIS run read (`synced_from`), so a run
///   that names a subset of the sources cannot delete what it did not look at,
///   and a crates.io-only run — which reads no repository — deletes nothing;
/// * this run did not produce it, which is what "gone from its source" means.
///
/// A node with no `synced_from` is stale only when nothing BUT a repository
/// scan can have produced its type — `scan_only`. A gear can come from
/// crates.io, and on this stand fifty-nine of the hundred and eighteen do; they
/// name `gears-rust` as their repository, which is why the obvious key does not
/// work and why an unrecorded source must not condemn them. A kit and a
/// micro-frontend have no such half: crates.io produces neither, so an
/// unrecorded source there is a node written before the field existed, and the
/// run that reads its repository is the one that should clear it.
fn stale<'a>(
    existing: &'a [GtsNode],
    produced: &BTreeSet<&str>,
    read_repos: &BTreeSet<String>,
    scan_only: bool,
) -> Vec<&'a GtsNode> {
    existing
        .iter()
        .filter(|node| !produced.contains(node.instance_id.as_str()))
        .filter(|node| {
            match node
                .value
                .get("synced_from")
                .and_then(Value::as_str)
                .filter(|from| !from.is_empty())
            {
                Some(from) => read_repos.contains(from),
                // No source recorded. For a gear that is the crates.io half of
                // the catalogue and must be left alone. For a type only a
                // repository scan can produce it is a node from a scan that ran
                // before the field existed, and leaving it would mean the
                // catalogue never recovers from its own history.
                None => scan_only,
            }
        })
        .collect()
}

/// Micro-frontends still filed as GEARS by a scan that predates their own
/// node type, and that this run did not produce.
///
/// Before `catalog.frontx.v1~` existed a FrontX package was written as a gear
/// node with `kind: "frontx"` and no `synced_from`, and [`stale`] must leave a
/// gear with no recorded source alone (that is the crates.io half). So those
/// nodes outlived every later scan: the catalogue showed each FrontX package
/// twice, once per type, plus the template placeholder
/// `@gears-frontx/{{mfeName}}-mfe` the old scan took for a package. crates.io
/// never produces `kind: "frontx"` (see [`classify_kind`]), so such a node can
/// only have come from a FrontX scan, and the run that reads FrontX is the one
/// that clears it.
fn misfiled_frontx<'a>(existing: &'a [GtsNode], produced: &BTreeSet<&str>) -> Vec<&'a GtsNode> {
    existing
        .iter()
        .filter(|node| !produced.contains(node.instance_id.as_str()))
        .filter(|node| node.value.get("kind").and_then(Value::as_str) == Some("frontx"))
        .filter(|node| {
            node.value
                .get("synced_from")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        })
        .collect()
}

/// Whether a scanned component is a gear or a request for one.
///
/// `draft` means a directory of documents: a `gear.toml`, maybe a PRD and a
/// DESIGN, and no crate under it. Ten of the forty-two gears in `gears-rust`
/// are in that state, `approval-service` and `graph-analytics` among them, and
/// interviewing Acronis (2026-09-18) that was the complaint, made while reading
/// the repository listing on screen: "тут есть документы, дизайн, но ничего
/// нету, реализации никакой нет. Вот как это считать?"
///
/// The catalogue answered that per consumer until now — each one derived it
/// from the crate count itself — so this computes it once, where the scan
/// already has the number.
///
/// ── Two things this deliberately does NOT do ─────────────────────────────
///
/// It does not read "or no tests", although the scenario draft defines `draft`
/// that way and the data looks available: `unitmods` counts `*_tests.rs` files
/// and `integfiles` counts `tests/*.rs`. Applying it would move five more gears
/// to `draft`, and three of those five — `llm-gateway`, `model-registry` and
/// `simple-user-settings` — are tested inline with `#[cfg(test)]` in their
/// source (five, nine and nine files respectively), which leaves no separate
/// test file to count. Seeing those would mean reading every `.rs` in every
/// gear rather than the file tree, which is a different cost class. Until the
/// scan can see an inline test, "no test file" is not "untested", and a status
/// that calls a working gear a request is worse than no status.
///
/// It does not emit `certified`. That rung of the ladder means an
/// expert-verified agent and granted approvals, and this deployment has
/// neither concept — there is no approval anywhere in the backend to read.
/// Emitting it from something else would put a word in the catalogue that
/// nothing backs.
/// `None` when the scan did not count crates for this component at all.
///
/// Absent is not zero. A component nobody walked has not been assessed, and
/// writing `draft` for it would put "cannot be plugged in" on something no
/// scan ever looked at. The consumer sees no status and says so, the same way
/// the matcher already distinguishes "no implementation" from "not scanned".
fn gear_status(fields: &Value) -> Option<&'static str> {
    let crates = fields
        .get("crates")
        .and_then(|v| v.get("n"))
        .and_then(Value::as_u64)?;
    Some(if crates == 0 { "draft" } else { "published" })
}

/// Classify a crate by name so the UI can group them: gear / sdk / plugin /
/// toolkit. Purely cosmetic — the graph keeps the full name.
pub(crate) fn classify_kind(name: &str) -> &'static str {
    if name.contains("toolkit") {
        "toolkit"
    } else if name.ends_with("-sdk") {
        "sdk"
    } else if name.contains("-plugin") {
        "plugin"
    } else {
        "gear"
    }
}

#[cfg(test)]
mod prune_tests {
    use super::*;

    fn node(id: &str, synced_from: Option<&str>) -> GtsNode {
        let value = match synced_from {
            Some(from) => json!({ "name": id, "synced_from": from }),
            None => json!({ "name": id }),
        };
        GtsNode {
            type_id: gts::GEAR_TYPE,
            instance_id: id.to_string(),
            value,
        }
    }

    fn repos(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|r| r.to_string()).collect()
    }

    #[test]
    fn the_copies_a_platform_repository_produced_are_left_behind_and_nothing_else() {
        let existing = vec![
            node("api-gateway", Some("ConstructorFabric/gears-rust ")),
            node("crates-io-only", None),
            node("my-gear", Some("AndrejK666/gears")),
        ];
        let out = left_behind(&existing, &repos(&["constructorfabric/gears-rust"]));
        let ids: Vec<&str> = out.iter().map(|n| n.instance_id.as_str()).collect();
        assert_eq!(
            ids,
            ["api-gateway"],
            "case and spacing aside; a crates.io gear records no source"
        );
    }

    #[test]
    fn a_component_gone_from_a_repository_this_run_read_is_stale() {
        let existing = vec![node(
            "kit:studio-kit-sdlc",
            Some("constructorfabric/studio-kit-sdlc"),
        )];
        let produced = BTreeSet::from(["kit:sdlc"]);
        let out = stale(
            &existing,
            &produced,
            &repos(&["constructorfabric/studio-kit-sdlc"]),
            false,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].instance_id, "kit:studio-kit-sdlc");
    }

    #[test]
    fn a_component_this_run_produced_is_not_stale() {
        let existing = vec![node("gear:a", Some("constructorfabric/gears-rust"))];
        let produced = BTreeSet::from(["gear:a"]);
        assert!(
            stale(
                &existing,
                &produced,
                &repos(&["constructorfabric/gears-rust"]),
                false,
            )
            .is_empty()
        );
    }

    #[test]
    fn a_crates_io_component_is_never_stale() {
        // Fifty-nine of the hundred and eighteen gear nodes on this stand come
        // from crates.io alone, and they name `gears-rust` as their repository.
        // Nothing but `synced_from` tells them apart from a scanned one.
        let existing = vec![node("gear:published-only", None)];
        let produced = BTreeSet::new();
        assert!(
            stale(
                &existing,
                &produced,
                &repos(&["constructorfabric/gears-rust"]),
                false,
            )
            .is_empty()
        );
    }

    #[test]
    fn a_run_that_did_not_read_the_repository_deletes_nothing_from_it() {
        // A sync may name any subset of its sources. One that reads only the
        // FrontX repository must not delete a gear it never looked for.
        let existing = vec![node("gear:a", Some("constructorfabric/gears-rust"))];
        let produced = BTreeSet::new();
        assert!(
            stale(
                &existing,
                &produced,
                &repos(&["constructorfabric/gears-frontx"]),
                false,
            )
            .is_empty()
        );
    }

    #[test]
    fn a_kit_written_before_the_field_existed_is_cleared_by_the_run_that_reads_its_repository() {
        // `studio-kit-sdlc` and `studio-kits-pm` were written by a scan that
        // named a kit after its repository and recorded no source. Nothing but
        // a repository scan produces a kit, so there is no crates.io half to
        // protect and leaving them would mean the catalogue never recovers.
        let existing = vec![node("kit:studio-kit-sdlc", None)];
        let produced = BTreeSet::from(["kit:sdlc"]);
        let out = stale(
            &existing,
            &produced,
            &repos(&["constructorfabric/studio-kit-sdlc"]),
            true,
        );
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_gear_with_no_recorded_source_survives_even_then() {
        // The flag is per type. A gear's unrecorded source means crates.io.
        let existing = vec![node("gear:published-only", None)];
        let produced = BTreeSet::new();
        assert!(
            stale(
                &existing,
                &produced,
                &repos(&["constructorfabric/gears-rust"]),
                false
            )
            .is_empty()
        );
    }

    #[test]
    fn a_frontx_package_left_filed_as_a_gear_is_misfiled() {
        let mut old = node("@gears-frontx/ui-kit", None);
        old.value["kind"] = json!("frontx");
        let mut placeholder = node("@gears-frontx/{{mfeName}}-mfe", None);
        placeholder.value["kind"] = json!("frontx");
        let crate_row = node("cf-gears-api-gateway", None);
        let mut scanned = node("@gears-frontx/api", Some("constructorfabric/gears-frontx"));
        scanned.value["kind"] = json!("frontx");
        let existing = vec![old, placeholder, crate_row, scanned];
        let out: Vec<&str> = misfiled_frontx(&existing, &BTreeSet::new())
            .into_iter()
            .map(|n| n.instance_id.as_str())
            .collect();
        assert_eq!(
            out,
            ["@gears-frontx/ui-kit", "@gears-frontx/{{mfeName}}-mfe"]
        );
    }

    #[test]
    fn a_frontx_node_this_run_produced_is_not_misfiled() {
        let mut n = node("@gears-frontx/ui-kit", None);
        n.value["kind"] = json!("frontx");
        let existing = vec![n];
        assert!(misfiled_frontx(&existing, &BTreeSet::from(["@gears-frontx/ui-kit"])).is_empty());
    }

    #[test]
    fn an_empty_source_name_is_not_a_match() {
        let existing = vec![node("gear:a", Some(""))];
        let produced = BTreeSet::new();
        assert!(stale(&existing, &produced, &repos(&[""]), false).is_empty());
    }
}

#[cfg(test)]
mod gear_status_tests {
    use super::*;

    fn fields(crates: u64) -> Value {
        json!({ "crates": { "n": crates, "v": crates.to_string() } })
    }

    #[test]
    fn a_directory_of_documents_is_a_request_for_a_gear() {
        assert_eq!(gear_status(&fields(0)), Some("draft"));
    }

    #[test]
    fn a_gear_with_a_crate_under_it_is_published() {
        assert_eq!(gear_status(&fields(1)), Some("published"));
        assert_eq!(gear_status(&fields(3)), Some("published"));
    }

    #[test]
    fn a_component_the_scan_did_not_count_has_no_status_at_all() {
        // Absent is not zero. Writing `draft` here would put "cannot be
        // plugged in" on a component no scan ever looked at.
        assert_eq!(gear_status(&json!({})), None);
        assert_eq!(gear_status(&json!({ "crates": {} })), None);
    }
}

#[cfg(test)]
mod field_schema_tests {
    //! The service half of field schemas, over the in-memory sink: what the
    //! REST layer would do, minus the transport. The overlay itself is tested
    //! in [`super::field_schema`]; these pin the round trip.

    use super::*;
    use crate::components_catalog::gts::{FRONTX_TYPE, GEAR_TYPE};

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xca7))
            .subject_type("service")
            .subject_tenant_id(Uuid::from_u128(0x7e4a47))
            .build()
            .expect("security context")
    }

    fn service() -> CatalogService {
        CatalogService::new(
            Arc::new(MemorySink::default()),
            "constructorfabric".to_string(),
            None,
        )
    }

    fn one_group() -> Value {
        json!({
            "groups": [{
                "id": "summary",
                "title": "Ours",
                "icon": "S",
                "fields": [{
                    "key": "shell",
                    "label": "Shell contract",
                    "kind": "text",
                    "lamp": false,
                    "source": { "class": "repo", "ref": "frontx.json" }
                }]
            }]
        })
    }

    #[tokio::test]
    async fn a_tenant_that_saved_nothing_gets_the_builtins() {
        let schemas = service()
            .list_field_schemas(&ctx())
            .await
            .expect("list schemas");
        assert_eq!(schemas.len(), field_schema::builtin_schemas().len());
        assert!(schemas.iter().all(|s| s.owner == "builtin"));
    }

    #[tokio::test]
    async fn a_saved_schema_replaces_the_builtin_and_a_revert_brings_it_back() {
        let service = service();
        let ctx = ctx();

        service
            .save_field_schema(&ctx, FRONTX_TYPE, one_group())
            .await
            .expect("save");

        let after_save = service.list_field_schemas(&ctx).await.expect("list");
        let frontx = after_save
            .iter()
            .find(|s| s.describes == FRONTX_TYPE)
            .expect("frontx schema");
        assert_eq!(frontx.owner, "tenant");
        assert_eq!(frontx.groups[0].title, "Ours");
        // and nothing else moved
        assert_eq!(
            after_save
                .iter()
                .find(|s| s.describes == GEAR_TYPE)
                .expect("gear schema")
                .owner,
            "builtin"
        );

        service
            .delete_field_schema(&ctx, FRONTX_TYPE)
            .await
            .expect("revert");

        let after_revert = service.list_field_schemas(&ctx).await.expect("list");
        let frontx = after_revert
            .iter()
            .find(|s| s.describes == FRONTX_TYPE)
            .expect("frontx schema is back");
        assert_eq!(frontx.owner, "builtin");
        assert_eq!(frontx.fields().count(), 11);
    }

    /// Reverting is a state, not an event: a caller asking for "no schema of
    /// my own" should not have to know whether it had one.
    #[tokio::test]
    async fn reverting_a_type_that_was_never_overridden_succeeds() {
        service()
            .delete_field_schema(&ctx(), GEAR_TYPE)
            .await
            .expect("revert with nothing stored");
    }

    /// The identity comes from the path. A body that names a different type
    /// would otherwise give one stored node two identities.
    #[tokio::test]
    async fn the_body_cannot_rename_the_type_the_schema_describes() {
        let mut body = one_group();
        body["describes"] = Value::String(GEAR_TYPE.to_string());
        let saved = service()
            .save_field_schema(&ctx(), FRONTX_TYPE, body)
            .await
            .expect("save");
        assert_eq!(saved.describes, FRONTX_TYPE);
    }

    #[tokio::test]
    async fn a_type_id_that_is_not_one_is_refused() {
        for bad in ["", "frontx", "gts.frontx.v1~", "cf.studio.catalog.gear.v1~"] {
            assert!(
                service()
                    .save_field_schema(&ctx(), bad, one_group())
                    .await
                    .is_err(),
                "`{bad}` was accepted as a GTS type id"
            );
        }
    }

    /// A deployment that catalogues a component kind this build has never
    /// heard of can still give it a page. That is the point of storing the
    /// schemas rather than shipping them.
    #[tokio::test]
    async fn a_schema_can_be_stored_for_a_type_this_build_does_not_know() {
        let service = service();
        let ctx = ctx();
        let novel = "gts.cf.acme.catalog.dataset.v1~";
        service
            .save_field_schema(&ctx, novel, one_group())
            .await
            .expect("save");
        let schemas = service.list_field_schemas(&ctx).await.expect("list");
        assert!(schemas.iter().any(|s| s.describes == novel));
    }

    // ── which types are components ────────────────────────────────────────

    /// The six the deployment ships a page for, and nothing else -- a gear,
    /// a micro-frontend, a kit, an own service, a document type and a planned
    /// gear. A graph
    /// full of files and commits does not become a catalogue of components
    /// because it is a graph.
    #[tokio::test]
    async fn the_builtin_components_are_the_types_with_a_builtin_page() {
        let marked: Vec<String> = service()
            .list_types(&ctx())
            .await
            .expect("list types")
            .into_iter()
            .filter(|t| t.component)
            .map(|t| t.leaf_id)
            .collect();
        assert_eq!(marked.len(), 6, "{marked:?}");
        assert!(marked.iter().any(|m| m == gts::SERVICE_TYPE));
        assert!(marked.iter().any(|m| m == GEAR_TYPE));
        assert!(marked.iter().any(|m| m == FRONTX_TYPE));
        assert!(marked.iter().any(|m| m == gts::ROADMAP_ITEM_TYPE));
    }

    /// A planned gear is listed as a component until code for it is
    /// catalogued, and a gear gone from a board that was read is pruned --
    /// only from that board.
    #[test]
    fn a_planned_gear_steps_aside_for_its_code_and_leaves_with_its_board() {
        let planned = |components: Value| CatalogNodeView {
            type_id: gts::ROADMAP_ITEM_TYPE.to_string(),
            instance_id: "i".into(),
            value: json!({ "components": components }),
        };
        assert!(!is_implemented_plan(&planned(json!([]))));
        assert!(is_implemented_plan(&planned(json!(["cf-gears-audit"]))));
        let gear = CatalogNodeView {
            type_id: GEAR_TYPE.to_string(),
            instance_id: "g".into(),
            value: json!({ "components": ["x"] }),
        };
        assert!(!is_implemented_plan(&gear));

        let node =
            |key: &str, board: &str| gts::roadmap_item_node(board, key, json!({ "board": board }));
        let kept = node("#1", "o/projects/48");
        let gone = node("#2", "o/projects/48");
        let elsewhere = node("#3", "o/projects/7");
        let existing = vec![kept.clone(), gone.clone(), elsewhere.clone()];
        let produced: BTreeSet<&str> = [kept.instance_id.as_str()].into_iter().collect();
        let stale: Vec<&str> = stale_planned(&existing, &produced, &["o/projects/48".to_string()])
            .into_iter()
            .map(|n| n.instance_id.as_str())
            .collect();
        assert_eq!(stale, [gone.instance_id.as_str()]);
    }

    /// A planned gear reads its plan from the node, under a person's edits
    /// -- and only a planned one: an `auto` on any other node is not a plan.
    #[test]
    fn a_planned_gear_reads_its_plan_from_its_node() {
        let node = json!({ "name": "BSS - Billing", "kind": "planned",
                           "auto": { "stage": { "b": "Todo" }, "effort": { "b": "30" } } });
        let person = json!({ "values": { "stage": { "b": "In Design" } } });
        let v = super::super::values::resolve(&node, Some(&person));
        assert_eq!(v["stage"]["b"], "In Design");
        assert_eq!(v["effort"]["b"], "30");
        assert_eq!(
            super::super::values::resolve(&node, None)["stage"]["b"],
            "Todo"
        );
        let gear = json!({ "name": "cf-gears-x", "auto": { "stage": { "b": "Todo" } } });
        assert!(
            super::super::values::resolve(&gear, None)
                .get("stage")
                .is_none()
        );
    }

    #[tokio::test]
    async fn marking_a_type_makes_it_a_component_and_unmarking_takes_it_back() {
        let service = service();
        let ctx = ctx();
        let novel = "gts.cf.acme.catalog.dataset.v1~";

        let marked = service
            .set_type_component(&ctx, novel, true)
            .await
            .expect("mark");
        assert!(marked.component);

        let listed = service.list_types(&ctx).await.expect("list");
        let dataset = listed
            .iter()
            .find(|t| t.leaf_id == novel)
            .expect("the marked type is listed");
        assert!(dataset.component);
        assert_eq!(dataset.schema, "none", "a mark is not a layout");

        service
            .set_type_component(&ctx, novel, false)
            .await
            .expect("unmark");
        let listed = service.list_types(&ctx).await.expect("list");
        assert!(
            !listed.iter().any(|t| t.leaf_id == novel && t.component),
            "the type is still a component after unmarking"
        );
    }

    /// The failure this rule exists to prevent: ticking a box on the Objects
    /// page must not blank a page that took sixty-two fields to describe.
    #[tokio::test]
    async fn unmarking_a_builtin_component_leaves_its_layout_alone() {
        let service = service();
        let ctx = ctx();
        service
            .set_type_component(&ctx, GEAR_TYPE, false)
            .await
            .expect("unmark");

        let schemas = service.list_field_schemas(&ctx).await.expect("schemas");
        let gear = schemas
            .iter()
            .find(|s| s.describes == GEAR_TYPE)
            .expect("gear schema survives");
        assert_eq!(gear.fields().count(), 84);
        assert!(!gear.component);
        assert_eq!(gear.owner, "builtin");
    }

    /// Two statements about one type, written by two endpoints, neither
    /// erasing the other.
    #[tokio::test]
    async fn a_layout_and_a_mark_do_not_overwrite_each_other() {
        let service = service();
        let ctx = ctx();
        let novel = "gts.cf.acme.catalog.dataset.v1~";

        service
            .set_type_component(&ctx, novel, true)
            .await
            .expect("mark");
        service
            .save_field_schema(&ctx, novel, one_group())
            .await
            .expect("layout");

        let schemas = service.list_field_schemas(&ctx).await.expect("schemas");
        let dataset = schemas
            .iter()
            .find(|s| s.describes == novel)
            .expect("record");
        assert!(dataset.component, "writing a layout dropped the mark");
        assert_eq!(dataset.groups[0].title, "Ours");
        assert_eq!(dataset.owner, "tenant");

        // And reverting the layout leaves the mark standing.
        service
            .delete_field_schema(&ctx, novel)
            .await
            .expect("revert the layout");
        let schemas = service.list_field_schemas(&ctx).await.expect("schemas");
        let dataset = schemas
            .iter()
            .find(|s| s.describes == novel)
            .expect("the mark outlives the layout");
        assert!(dataset.component);
        assert!(dataset.groups.is_empty());
    }

    /// A record that agrees with what the tenant would inherit is deleted, not
    /// stored: an override that overrides nothing is a trap for the next
    /// reader, and it would also outlive a change to the built-in it copies.
    #[tokio::test]
    async fn a_record_that_agrees_with_the_inheritance_is_not_kept() {
        let service = service();
        let ctx = ctx();
        service
            .set_type_component(&ctx, GEAR_TYPE, true)
            .await
            .expect("mark a type that is already a component");
        assert!(
            service
                .stored_field_schema(&ctx, GEAR_TYPE)
                .await
                .expect("read back")
                .is_none(),
            "a redundant record was stored"
        );
    }

    /// A type the graph holds but nobody has an opinion about still belongs on
    /// the page — that is where the opinion gets formed.
    #[tokio::test]
    async fn a_type_with_no_record_is_listed_as_neither_component_nor_described() {
        let service = service();
        let ctx = ctx();
        // A node of a type the catalogue syncs, so the store has seen it.
        service
            .save_profile(&ctx, "cf-gears-toolkit", json!({ "title": "Toolkit" }))
            .await
            .expect("a profile node");

        let listed = service.list_types(&ctx).await.expect("list");
        let profile = listed
            .iter()
            .find(|t| t.leaf_id == crate::components_catalog::gts::GEAR_PROFILE_TYPE)
            .expect("the profile type is listed");
        assert!(!profile.component);
        assert_eq!(profile.schema, "none");
    }

    #[test]
    fn a_derived_graph_type_id_is_still_a_type_id() {
        assert!(is_gts_type_id(&gts::graph_type_id(GEAR_TYPE)));
        assert!(is_gts_type_id(GEAR_TYPE));
        assert!(!is_gts_type_id("gts.cf.studio.catalog.gear.v1"));
        assert!(!is_gts_type_id("gts.cf.studio.gear.v1~"));
    }
}

#[cfg(test)]
mod component_list_tests {
    //! What the Components page lists, now that an organization decides it.

    use super::*;
    use crate::components_catalog::gts::{FRONTX_TYPE, GEAR_TYPE};

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xca8))
            .subject_type("service")
            .subject_tenant_id(Uuid::from_u128(0x7e4a48))
            .build()
            .expect("security context")
    }

    async fn with_two_kinds_of_node() -> CatalogService {
        let service = CatalogService::new(
            Arc::new(MemorySink::default()),
            "constructorfabric".to_string(),
            None,
        );
        let ctx = ctx();
        // One gear, one micro-frontend, one profile: three types, of which two
        // ship as components and one does not.
        let nodes = vec![
            gts::gear_node("cf-gears-toolkit", json!({ "name": "cf-gears-toolkit" })),
            gts::frontx_node("@cf/shell", json!({ "name": "@cf/shell" })),
            gts::gear_profile_node(
                "cf-gears-toolkit",
                json!({ "gear_name": "cf-gears-toolkit" }),
            ),
        ];
        service.sink.upsert(&ctx, &nodes, &[]).await.expect("seed");
        service
    }

    #[tokio::test]
    async fn the_list_is_the_marked_types_and_not_the_gear_type() {
        let service = with_two_kinds_of_node().await;
        let (nodes, truncated) = service
            .list_component_nodes(&ctx())
            .await
            .expect("list components");
        assert!(!truncated);
        let types: Vec<&str> = nodes.iter().map(|n| n.type_id.as_str()).collect();
        assert!(types.contains(&GEAR_TYPE), "{types:?}");
        assert!(
            types.contains(&FRONTX_TYPE),
            "a micro-frontend is a component and was not listed: {types:?}"
        );
        assert!(
            !types.iter().any(|t| t.contains("gear_profile")),
            "a profile is not a component: {types:?}"
        );
    }

    /// A sync keeps what each component said that day; a second one that
    /// day replaces it; and a window's "before" is the earliest it holds.
    #[tokio::test]
    async fn snapshots_keep_a_day_each_and_the_baseline_is_the_earliest() {
        use crate::components_catalog::history::day_of;
        let service = with_two_kinds_of_node().await;
        let ctx = ctx();
        let day = |d: u8| time::Date::from_calendar_date(2026, time::Month::September, d).unwrap();

        assert_eq!(service.record_snapshots_on(&ctx, day(20)).await.unwrap(), 2);
        service.record_snapshots_on(&ctx, day(22)).await.unwrap();
        service.record_snapshots_on(&ctx, day(22)).await.unwrap();

        let all = service
            .sink
            .snapshots(&ctx, Some("cf-gears-toolkit"), 0, i64::MAX)
            .await
            .unwrap();
        let mut dates: Vec<&str> = all.iter().filter_map(|r| r["date"].as_str()).collect();
        dates.sort_unstable();
        assert_eq!(
            dates,
            ["2026-09-20", "2026-09-22"],
            "one a day, per component"
        );

        let today = day_of(day(29));
        let baseline = service
            .component_baselines_on(&ctx, 10, today)
            .await
            .unwrap();
        let named: Vec<(&str, &str)> = baseline
            .iter()
            .map(|r| {
                (
                    r["component"].as_str().unwrap(),
                    r["date"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            named,
            [
                ("@cf/shell", "2026-09-20"),
                ("cf-gears-toolkit", "2026-09-20")
            ]
        );
        // A window that opens after the last snapshot has nothing before it.
        assert!(
            service
                .component_baselines_on(&ctx, 5, today)
                .await
                .unwrap()
                .is_empty()
        );
        // Nor is a snapshot ever a catalogue node.
        assert!(
            !service
                .list_nodes(&ctx, None)
                .await
                .unwrap()
                .iter()
                .any(|n| n.type_id == gts::COMPONENT_SNAPSHOT_TYPE)
        );
    }

    /// A profile is the metadata kept beside a component: it cannot be
    /// marked one, and a mark stored before that was refused does not count.
    #[tokio::test]
    async fn a_gear_profile_is_never_a_component() {
        let service = with_two_kinds_of_node().await;
        let ctx = ctx();
        let profile_type = crate::components_catalog::gts::GEAR_PROFILE_TYPE;
        assert!(
            service
                .set_type_component(&ctx, profile_type, true)
                .await
                .is_err()
        );
        let mut stored = TypeFieldSchema::empty_for(profile_type);
        stored.component = true;
        service
            .put_or_prune(&ctx, stored)
            .await
            .expect("an old mark");
        let (nodes, _) = service
            .list_component_nodes(&ctx)
            .await
            .expect("list components");
        assert!(!nodes.iter().any(|n| n.type_id == profile_type));
    }

    /// The mark decides the list. That is the whole feature, stated once.
    #[tokio::test]
    async fn unmarking_a_type_takes_its_nodes_off_the_page() {
        let service = with_two_kinds_of_node().await;
        let ctx = ctx();
        service
            .set_type_component(&ctx, FRONTX_TYPE, false)
            .await
            .expect("unmark");
        let (nodes, _) = service
            .list_component_nodes(&ctx)
            .await
            .expect("list components");
        assert!(!nodes.iter().any(|n| n.type_id == FRONTX_TYPE));
        assert!(nodes.iter().any(|n| n.type_id == GEAR_TYPE));
    }

    /// And marking one puts nodes of a type nothing shipped a page for on it.
    #[tokio::test]
    async fn marking_a_type_puts_its_nodes_on_the_page() {
        let service = with_two_kinds_of_node().await;
        let ctx = ctx();
        let profile_type = crate::components_catalog::gts::PROJECT_PRODUCT_TYPE;
        service
            .sink
            .upsert(
                &ctx,
                &[GtsNode {
                    type_id: profile_type,
                    instance_id: "product:studio-web".to_owned(),
                    value: json!({ "name": "studio-web" }),
                }],
                &[],
            )
            .await
            .expect("seed");
        service
            .set_type_component(&ctx, profile_type, true)
            .await
            .expect("mark");
        let (nodes, _) = service
            .list_component_nodes(&ctx)
            .await
            .expect("list components");
        assert!(
            nodes.iter().any(|n| n.type_id == profile_type),
            "the newly marked type contributed nothing"
        );
    }

    /// A tenant that marks nothing gets an empty page rather than a wrong one.
    #[tokio::test]
    async fn a_tenant_that_marks_nothing_lists_nothing() {
        let service = with_two_kinds_of_node().await;
        let ctx = ctx();
        for schema in field_schema::builtin_schemas() {
            service
                .set_type_component(&ctx, &schema.describes, false)
                .await
                .expect("unmark");
        }
        let (nodes, truncated) = service
            .list_component_nodes(&ctx)
            .await
            .expect("list components");
        assert!(nodes.is_empty(), "{nodes:?}");
        assert!(!truncated);
    }
}

#[cfg(test)]
mod type_count_tests {
    //! What the Objects page puts in its "Objects" column.

    use super::*;
    use crate::components_catalog::gts::{FRONTX_TYPE, GEAR_TYPE};

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xca9))
            .subject_type("service")
            .subject_tenant_id(Uuid::from_u128(0x7e4a49))
            .build()
            .expect("security context")
    }

    async fn seeded(gears: usize) -> CatalogService {
        let service = CatalogService::new(
            Arc::new(MemorySink::default()),
            "constructorfabric".to_string(),
            None,
        );
        let mut nodes: Vec<GtsNode> = (0..gears)
            .map(|i| gts::gear_node(&format!("gear-{i}"), json!({ "name": format!("gear-{i}") })))
            .collect();
        nodes.push(gts::frontx_node(
            "@cf/shell",
            json!({ "name": "@cf/shell" }),
        ));
        service
            .sink
            .upsert(&ctx(), &nodes, &[])
            .await
            .expect("seed");
        service
    }

    #[tokio::test]
    async fn a_type_is_counted_per_type_and_not_in_total() {
        let counts = seeded(3)
            .await
            .count_types(&ctx())
            .await
            .expect("count types");
        let by_type: std::collections::HashMap<&str, &TypeCount> =
            counts.iter().map(|c| (c.leaf_id.as_str(), c)).collect();
        assert_eq!(by_type[GEAR_TYPE].count, 3);
        assert_eq!(by_type[FRONTX_TYPE].count, 1);
        assert!(counts.iter().all(|c| !c.capped));
    }

    /// The number a reader sees must be a total or say that it is not. A
    /// capped count reported as a total is the page lying about their graph.
    #[tokio::test]
    async fn a_count_past_the_cap_reports_a_floor_and_says_so() {
        let service = CatalogService::new(
            Arc::new(MemorySink::default()),
            "constructorfabric".to_string(),
            None,
        );
        let ctx = ctx();
        let graph_type = gts::graph_type_id(GEAR_TYPE);
        let nodes: Vec<GtsNode> = (0..5)
            .map(|i| gts::gear_node(&format!("gear-{i}"), json!({ "name": format!("gear-{i}") })))
            .collect();
        service.sink.upsert(&ctx, &nodes, &[]).await.expect("seed");

        let (count, capped) = service
            .sink
            .count_of_type(&ctx, &graph_type, 2)
            .await
            .expect("count");
        assert_eq!(count, 2);
        assert!(
            capped,
            "five nodes counted under a cap of two read as exact"
        );

        let (count, capped) = service
            .sink
            .count_of_type(&ctx, &graph_type, 50)
            .await
            .expect("count");
        assert_eq!(count, 5);
        assert!(!capped);
    }

    /// A store that reports one abstract type and refuses to be asked how many
    /// instances it has — because a family is derived from and never
    /// instantiated, so that query can only ever return zero.
    struct FamilyOnlySink;

    const FAMILY: &str = "gts.cf.core.graph.owned_node.v1~";

    #[async_trait]
    impl CatalogSink for FamilyOnlySink {
        async fn register_types(&self, _ctx: &SecurityContext) -> anyhow::Result<()> {
            Ok(())
        }
        async fn upsert(
            &self,
            _ctx: &SecurityContext,
            _nodes: &[GtsNode],
            _edges: &[GtsEdge],
        ) -> anyhow::Result<()> {
            Ok(())
        }
        async fn list(
            &self,
            _ctx: &SecurityContext,
            _type_filter: Option<&str>,
        ) -> anyhow::Result<Vec<GtsNode>> {
            Ok(Vec::new())
        }
        async fn delete(&self, _ctx: &SecurityContext, _instance_id: &str) -> anyhow::Result<()> {
            Ok(())
        }
        async fn node_types(&self, _ctx: &SecurityContext) -> anyhow::Result<Vec<GraphNodeType>> {
            Ok(vec![GraphNodeType {
                type_id: FAMILY.to_string(),
                leaf_id: FAMILY.to_string(),
                is_abstract: true,
            }])
        }
        async fn list_of_types(
            &self,
            _ctx: &SecurityContext,
            _graph_types: &[String],
            _limit: usize,
        ) -> anyhow::Result<(Vec<CatalogNodeView>, bool)> {
            Ok((Vec::new(), false))
        }
        async fn count_of_type(
            &self,
            _ctx: &SecurityContext,
            graph_type: &str,
            _cap: usize,
        ) -> anyhow::Result<(usize, bool)> {
            panic!("the graph was asked to count instances of the abstract {graph_type}");
        }
    }

    #[tokio::test]
    async fn an_abstract_type_is_reported_as_empty_without_asking_the_graph() {
        let service = CatalogService::new(
            Arc::new(FamilyOnlySink),
            "constructorfabric".to_string(),
            None,
        );
        let counts = service.count_types(&ctx()).await.expect("count types");
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[0].leaf_id, FAMILY);
        assert_eq!(counts[0].count, 0);
        assert!(!counts[0].capped);
    }
}

#[cfg(test)]
#[path = "acting_tests.rs"]
mod acting_tests;
