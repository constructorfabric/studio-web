//! Ingest orchestration: connector source → normalized GTS nodes → graph store.
//!
//! Three channels feed the artifact graph: issues and pull requests (connector
//! API), and files. Files come from a real, shallow git clone into a mounted
//! volume when one is configured (`work_root`), so File nodes carry the actual
//! checkout — including text-file content; without a volume the pipeline falls
//! back to the connector's tree API (metadata only).
//!
//! A sync can take seconds (cloning), so it runs as a `artifact.ingest` run on
//! `studio-tasks` — see [`super::ingest_task`]. This service is the pipeline
//! only: it is handed a resolved token and a place to report progress, and the
//! connection is passed explicitly (`provider`, `base_url`, `connector_id`) so
//! it stays testable on its own.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::anyhow;
use credstore_sdk::{CredStoreClientV1, SecretRef, SecretValue, SharingMode, WritePrecondition};
use secrecy::ExposeSecret;
use toolkit_security::SecurityContext;

use super::comment_threads;
use super::graph::{GraphStore, GtsEdge, GtsNode};
use super::gts;
use super::listing_cursor::{CHECKPOINT_EVERY, LISTING_TAIL, ListingCursor};
use super::paging::Pages;
use studio_kit_ports::connectors::ConnectionAuth;
use studio_kit_ports::git_checkout;
use studio_kit_ports::git_host::{
    DownloadTarget, GitHostDriver, NumberRef, PullRequestThreads, RefKind, RemoteBuildArtifact,
};
use studio_kit_ports::references::{Mention, Relation, find as find_references};
use tracing::{info, warn};
use uuid::Uuid;

use studio_kit_ports::documents::{
    DocumentClassifier, IngestedDocument, is_layout_manifest, is_prose_path,
};
use studio_kit_ports::spec_needs::MappingDecision;
use studio_kit_ports::tasks::SyncReporter;

/// Items asked for per page of a listing the sync reads whole (issues, pull
/// requests, comments, commits). There is no count of pages or items past
/// which the sync stops: it walks each listing to its end ([`Pages`]).
/// Holding a large repository is the store's job, and the sync stores each
/// page as it reads it, so what it keeps in memory is a page of nodes plus
/// the relations and the number → node maps, not the repository.
const PER_PAGE: u32 = 100;
/// CI runs read per repository, newest first (ADR-0045): three pages. Runs
/// are read again every sync, so this bounds every sync, not only the first.
const MAX_RUN_PAGES: u32 = 3;
/// Workflows whose runs are read, one page of 100 each.
const MAX_WORKFLOWS: usize = 20;
/// Completed runs whose jobs one sync reads, newest first, one request each.
/// Runs whose jobs are already kept are not counted, so the first sync of a
/// busy repository fills its history in over a few syncs.
const MAX_JOB_RUNS: usize = 40;
/// CI artifacts and releases read per repository, newest first, every sync:
/// two pages of each.
const MAX_OUTPUT_PAGES: u32 = 2;
/// How many open pull requests the review-thread query walks.
///
/// Not a flood guard — the query stores nothing per pull request beyond one
/// integer. It is a cost guard: each pull request asks for up to a hundred
/// threads, and a repository with more than two hundred open pull requests has
/// a review backlog no metric is going to summarise anyway.
const MAX_THREAD_PULLS: u32 = 200;
/// Chunk sizes for flushing to the graph store. graph-storage caps a single
/// ingest at ~10k nodes / 20k edges (and a per-payload ceiling), so we upsert
/// in bounded batches instead of one giant call — this also bounds memory and
/// makes a mid-sync failure partial rather than all-or-nothing.
///
/// Edges went from 5 000 to 1 000 per call: each call is one graph-storage
/// transaction held in this process, and at 5 000 the ingest of a large
/// repository was part of the peak that OOM-killed studio-dev's backend
/// (studio-web#561).
const NODE_CHUNK: usize = 1_000;
const EDGE_CHUNK: usize = 1_000;
/// The files whose text a sync reads: what it classifies, and the comment
/// logs it counts threads from. Everything else is listed by its path.
///
/// A sync used to read every text file, source included, and store an excerpt
/// of each in the graph for a search endpoint nothing called — on studio-dev
/// 19,950 content nodes, 136 MB with their embeddings (2026-10-05).
fn synced_text(path: &str) -> bool {
    is_prose_path(path) || comment_threads::is_sidecar(path) || is_layout_manifest(path)
}

/// The stored file nodes of ONE repository in ONE source scope whose path a
/// complete listing of that repository no longer has.
///
/// `repo_id` is enough to narrow to both at once: a file node's `repo` field
/// is its repository node's instance id, and that id is a uuid5 of the source
/// scope as well as the repository, so the same repository attached to two
/// projects is two ids and neither sync can reach the other's files. A node
/// with no `path` is left alone — nothing says it is gone.
///
/// `listed` is `None` unless the listing was COMPLETE, and then nothing is
/// gone. A failed walk reads as no files and a truncated one as fewer, and
/// believing either would forget files the repository still has — after a
/// failed clone, all of them.
fn gone_files<'a>(
    stored: &'a [GtsNode],
    repo_id: &str,
    listed: Option<&HashSet<String>>,
) -> Vec<&'a GtsNode> {
    let Some(listed) = listed else {
        return Vec::new();
    };
    stored
        .iter()
        .filter(|n| n.type_id == gts::FILE_TYPE)
        .filter(|n| n.value.get("repo").and_then(serde_json::Value::as_str) == Some(repo_id))
        .filter(|n| {
            n.value
                .get("path")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|path| !listed.contains(path))
        })
        .collect()
}

/// What [`DocumentClassifier::adopt_ingested`] is given after a walk of
/// `repo_id`: the file ids the scope keeps, and this walk's path → id for the
/// paths no other kept repository has.
///
/// `repos` and `files` are the scope's as stored, `walked` this walk's files.
/// Kept are this walk's files and the stored files of every repository that is
/// neither this one (the walk replaces its files) nor an older attachment of
/// the same path (the sync forgets those once it is stored).
fn adoption_inputs(
    repos: &[GtsNode],
    files: &[super::port::IngestedFile],
    repo_id: &str,
    repo_full_path: &str,
    walked: impl Iterator<Item = (String, String)>,
) -> (HashSet<String>, HashMap<String, String>) {
    let superseded: HashSet<&str> = repos
        .iter()
        .filter(|r| {
            r.instance_id != repo_id
                && r.value.get("full_path").and_then(serde_json::Value::as_str)
                    == Some(repo_full_path)
        })
        .map(|r| r.instance_id.as_str())
        .collect();
    let mut alive: HashSet<String> = HashSet::new();
    let mut elsewhere: HashSet<&str> = HashSet::new();
    for f in files {
        if f.repo == repo_id || superseded.contains(f.repo.as_str()) {
            continue;
        }
        alive.insert(f.node_id.clone());
        elsewhere.insert(f.path.as_str());
    }
    let mut by_path = HashMap::new();
    for (path, id) in walked {
        alive.insert(id.clone());
        if !elsewhere.contains(path.as_str()) {
            by_path.insert(path, id);
        }
    }
    (alive, by_path)
}

/// The content nodes that go with `gone` files.
///
/// Named rather than read: a content node's id is derived from its file's, so
/// finding them costs nothing, where listing them would be the heaviest walk
/// this gear has — it is where the excerpts went. Only a file that `has_text`
/// was given one. Asking for the others would not fail, but a retire is an
/// upsert, and for a key that was never written it would write one.
fn gone_contents(gone: &[GtsNode]) -> Vec<GtsNode> {
    gone.iter()
        .filter(|n| n.value.get("has_text").and_then(serde_json::Value::as_bool) == Some(true))
        .map(|n| GtsNode {
            type_id: gts::FILE_CONTENT_TYPE,
            instance_id: gts::file_content_instance_id(&n.instance_id),
            value: serde_json::Value::Null,
        })
        .collect()
}

/// A repository attachment a prune leaves alone: the connection and path a
/// sync of it is asked for.
#[derive(Debug, Clone)]
pub struct KeptRepo {
    pub connector_id: String,
    pub repo_full_path: String,
}

/// What a prune forgot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PruneSummary {
    /// Repository nodes.
    pub repos: usize,
    /// Their issues, pull requests, files, comments and commits.
    pub nodes: usize,
    /// Document bindings recorded against those files.
    pub bindings: usize,
}

/// True when a node was stored for exactly this attachment scope — the one a
/// sync with these ids stamps (see `store_node_batch`).
///
/// Exact, unlike the listing's `node_in_scope`: that one lets a workspace see
/// every project under it, which is right for reading and would be a disaster
/// for forgetting. A workspace-level prune must not reach into its projects.
fn in_attachment(
    value: &serde_json::Value,
    workspace_id: Option<&str>,
    project_id: Option<&str>,
) -> bool {
    let field = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    match (project_id, workspace_id) {
        (Some(project), _) => field("project_id") == Some(project),
        (None, Some(workspace)) => {
            field("workspace_id") == Some(workspace) && field("project_id").is_none()
        }
        (None, None) => field("workspace_id").is_none() && field("project_id").is_none(),
    }
}

/// The attachment scope a sync stamps on every node it writes
/// (`store_node_batch`), and on a node it writes again (`pr_links`).
pub(super) fn stamp_scope(
    value: &mut serde_json::Value,
    workspace_id: Option<&str>,
    project_id: Option<&str>,
) {
    let Some(obj) = value.as_object_mut() else {
        return;
    };
    if let Some(ws) = workspace_id {
        obj.insert(
            "workspace_id".to_string(),
            serde_json::Value::String(ws.to_string()),
        );
    }
    if let Some(pr) = project_id {
        obj.insert(
            "project_id".to_string(),
            serde_json::Value::String(pr.to_string()),
        );
    }
}

/// What a sync has counted.
///
/// Reported live through the progress bridge as the sync runs, and again as the
/// run's final result when it finishes — one shape, so the poll endpoint reads
/// a half-finished sync and a completed one the same way.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct SyncSummary {
    #[serde(default)]
    pub issues: usize,
    #[serde(default)]
    pub pull_requests: usize,
    #[serde(default)]
    pub files: usize,
    #[serde(default)]
    pub comments: usize,
    #[serde(default)]
    pub commits: usize,
    /// Unresolved review threads across the repository's open pull requests,
    /// or `None` when the provider cannot report them.
    ///
    /// Unlike its neighbours this is not a running total: it is the review
    /// state of the repository, read once before the pull-request walk and
    /// unchanged by it. It is therefore absent from the live progress ticks
    /// and present on the run's final result.
    #[serde(default)]
    pub open_review_threads: Option<usize>,
    /// Unresolved comment threads across the repository's own documents, or
    /// `None` when this sync had no checkout to read them from.
    ///
    /// Its neighbour above counts the conversation about the code under
    /// review; this counts the conversation about the work. Also not a running
    /// total, and so also absent from the progress ticks.
    #[serde(default)]
    pub open_document_threads: Option<usize>,
    /// Nodes the graph holds for this repository once the sync is over --
    /// the repository itself and its issues, pull requests, files and their
    /// text, comments, commits, CI runs and jobs, build artifacts and
    /// releases -- counted from the store, as `comments` is. A sync that
    /// carried most items and wrote few still says how many there are. The
    /// people the repository names are shared with the connection's other
    /// repositories and not counted.
    ///
    /// Only on the run's result, a partial one included, like the thread
    /// counts: the progress ticks carry `nodes_written`. `None` on them, and
    /// when the store could not be counted.
    #[serde(default)]
    pub stored: Option<usize>,
    /// Nodes this sync wrote to the graph store -- the objects queryable
    /// right now, mid-sync, growing as it runs. An item
    /// carried from an earlier sync is not written again, so on a quiet
    /// repository this is far below `stored`.
    #[serde(default)]
    pub nodes_written: usize,
    /// Files the graph held for this repository that its complete listing no
    /// longer has, forgotten by this sync. Zero after a partial listing, which
    /// forgets nothing. Like the thread counts, only on the final result.
    #[serde(default)]
    pub pruned: usize,
    /// Pull requests whose changed files are linked to them (`modifies`) at
    /// their current head, by this sync or an earlier one, of
    /// `links_total` it listed ([`super::pr_links`]). Present while the
    /// linking runs and on the final result.
    #[serde(default)]
    pub links_done: usize,
    #[serde(default)]
    pub links_total: usize,
    /// Pull requests this sync ran out of time to link. Not zero means the
    /// sync is partial: the run hands on to its next attempt, which goes on
    /// from where this one stopped.
    #[serde(default)]
    pub links_left: usize,
    /// Issues and pull requests whose comments are read at their current
    /// state, by this sync or an earlier one, of `comment_items_total` it
    /// listed -- where comments are read item by item
    /// ([`super::item_comments`]); zero otherwise. Present while the reading
    /// runs and on the final result.
    #[serde(default)]
    pub comment_items_done: usize,
    #[serde(default)]
    pub comment_items_total: usize,
    /// Items this sync ran out of time to read the comments of. Not zero
    /// means the sync is partial, as with `links_left`.
    #[serde(default)]
    pub comment_items_left: usize,
    /// Listings -- issues, pull requests, the repository-wide comments,
    /// commits -- this sync ran out of time to read to their end. Not zero
    /// means the sync is partial: what it listed is stored, the page it got
    /// to is on the repository node (`listing_cursor`), and the next attempt
    /// goes on from there. While any is left the counts above are what the
    /// walk read so far, across its attempts, and nothing after the listings
    /// (files, links, comments item by item, CI) ran.
    #[serde(default)]
    pub listings_left: usize,
    /// Every listing was read, but so late in the attempt that the files, the
    /// links and the comments read item by item are left to the next one,
    /// which takes the items from the graph rather than listing them again.
    /// Partial, like the counts above.
    #[serde(default)]
    pub rest_left: bool,
}

impl SyncSummary {
    /// This value as a progress detail. Infallible in practice — a handful
    /// of integers always serialize — and an empty document rather than a
    /// panic if not.
    pub(super) fn as_detail(self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}))
    }

    /// Whether the sync stopped with listings not read to their end, the
    /// passes after them not started, pull requests still to link, or items
    /// whose comments are still to be read.
    pub fn is_partial(&self) -> bool {
        self.listings_left > 0
            || self.rest_left
            || self.links_left > 0
            || self.comment_items_left > 0
    }
}

/// A sync asked to stop after its listings, before the next long step (CI,
/// storing): what it counted, and the rest left -- the repository's record
/// keeps its last finished sync, and the next sync does the work again. Only
/// between steps, never inside a write.
fn stopped_summary(
    issues: usize,
    pull_requests: usize,
    comments: usize,
    commits: usize,
) -> SyncSummary {
    SyncSummary {
        issues,
        pull_requests,
        comments,
        commits,
        rest_left: true,
        ..Default::default()
    }
}

/// The node types a sync writes with a `repo` naming the repository's node:
/// what [`SyncSummary::stored`] counts, beside that node itself.
const REPO_HELD_TYPES: [&str; 10] = [
    gts::ISSUE_TYPE,
    gts::PULL_REQUEST_TYPE,
    gts::FILE_TYPE,
    gts::FILE_CONTENT_TYPE,
    gts::COMMENT_TYPE,
    gts::COMMIT_TYPE,
    gts::WORKFLOW_RUN_TYPE,
    gts::WORKFLOW_JOB_TYPE,
    gts::BUILD_ARTIFACT_TYPE,
    gts::RELEASE_TYPE,
];

/// How long a sync may spend linking pull requests to their files before it
/// stops for this run, short of its deadline: what comes after (comments,
/// CI runs, storing the relations) needs the rest.
const LINK_TAIL: std::time::Duration = std::time::Duration::from_secs(4 * 60);

/// The same for comments read item by item, which come after the links: CI
/// runs and storing the relations need the rest of the attempt.
const COMMENTS_TAIL: std::time::Duration = std::time::Duration::from_secs(2 * 60);

/// An attempt that spent at least [`LONG_LISTING`] on its listings and
/// finished them with less than this left before its deadline hands the rest
/// -- the checkout, classification, links, comments read item by item, CI --
/// on to the next attempt: a first clone alone can take minutes, and the
/// links need a portion's worth before [`LINK_TAIL`].
const REST_TAIL: std::time::Duration = std::time::Duration::from_secs(6 * 60);

/// See [`REST_TAIL`]: a listing quicker than this never hands on, so a small
/// repository syncs in one attempt whatever the deadline says.
const LONG_LISTING: std::time::Duration = std::time::Duration::from_secs(60);

/// A deadline that leaves the listings their time but none for the links and
/// the comments read item by item: what the tests of those passes give a
/// sync to see it stop between portions.
#[cfg(test)]
pub(super) fn out_of_time_for_items() -> std::time::Instant {
    let tail = super::listing_cursor::LISTING_TAIL;
    // Between the listing tail and the comment tail, nearer the comments'.
    std::time::Instant::now() + tail + (COMMENTS_TAIL - tail) * 3 / 4
}

/// Put `repository` (the repository node's `full_path`) on each hit whose
/// `repo` names one of `repos`.
pub fn name_repositories(hits: &mut [GtsNode], repos: &[GtsNode]) {
    for hit in hits {
        let Some(repo) = hit.value.get("repo").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let name = repos
            .iter()
            .find(|r| r.instance_id == repo)
            .and_then(|r| r.value.get("full_path"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        if let (Some(name), Some(obj)) = (name, hit.value.as_object_mut()) {
            obj.entry("repository".to_string())
                .or_insert(serde_json::Value::String(name));
        }
    }
}

pub struct IngestService {
    credstore: Arc<dyn CredStoreClientV1>,
    /// provider key (`github`, …) → driver.
    drivers: HashMap<String, Arc<dyn GitHostDriver>>,
    graph: Arc<dyn GraphStore>,
    /// studio-documents, when that gear is running: a sync ends by asking it
    /// what the prose files it just read are. `None` leaves a repository
    /// ingested but unclassified, which is what a deployment without the
    /// documents database gets.
    classifier: Option<Arc<dyn DocumentClassifier>>,
    /// The root of the project checkouts, `{root}/{project}/{dir}`:
    /// `STUDIO_WORKSPACES_ROOT` when set — the studio-session workspaces
    /// root, so the sync and the IDE share one clone — else the clone volume
    /// (`STUDIO_ARTIFACT_WORKDIR`, the same path as `work_root`), else
    /// `~/.cf-studio-workspaces` (`mod.rs`, `checkout_root`).
    workspaces_root: Option<PathBuf>,
    /// Fallback own-clone volume (`STUDIO_ARTIFACT_WORKDIR`). `None` = no
    /// fallback clone → tree-API metadata when no workspace checkout exists.
    work_root: Option<PathBuf>,
    /// Why `work_root` cannot be written, found at startup: every clone into
    /// it would fail, so every reader is told so rather than to sync again.
    work_root_failure: Option<String>,
    /// The last clone failure of each repository, by its checkout key; gone
    /// once a clone of it succeeds.
    clone_failures: std::sync::Mutex<HashMap<String, String>>,
    /// The connector service, asked whose connection holds the token a sync
    /// reads with (`connectors::sdk::ownership`). `None` refuses every
    /// sync that names a token: nothing could say it is the organization's.
    connectors: Option<super::hosts::Connectors>,
    platform: Option<PlatformClient>,
    /// Where studio-kits answers whether a kit applies: a claim that opts in
    /// (`sync_only_with_kit`, ADR-0071 §4) lets a sync skip the CI runs and
    /// jobs, or the build outputs, where its kit does not. `None` syncs
    /// everything.
    kits: Option<Arc<toolkit::client_hub::ClientHub>>,
    /// Where a sync says its fetch of the shared checkout found the source's
    /// branch gone (#1071's clone status). `None` without the gear's database.
    clone_outcomes: Option<Arc<dyn super::port::CloneOutcomes>>,
    /// Where a sync counts the languages of the commit it read
    /// (`source_languages`). `None` without the gear's database.
    source_languages: Option<Arc<super::source_languages::SourceLanguagesStore>>,
    /// Where a project's artifacts live: its organization's model, whoever
    /// asks ([`Self::org_ctx`]), as the core's proof that the caller reaches
    /// it carries it (`studio_kit_ports::reach`, read off this hub). `None`
    /// keeps every read and write in the caller's tenant, as before.
    reach: Option<Arc<toolkit::client_hub::ClientHub>>,
}

/// This gear, as the kits' claims name it.
const GEAR_NAME: &str = "studio-artifact-ingest";

pub struct PlatformClient {
    /// The configured OAuth client; the Studio PDP recognises the sync by it.
    pub identity: Arc<super::mirror_identity::MirrorSyncIdentity>,
    pub mirror_base_url: String,
}

/// Why a sync may not read with the token it names.
#[derive(Debug)]
pub enum TokenRefused {
    /// The connection holding it is held outside the organization the sync
    /// is for -- the platform's root, or another organization.
    NotOwned(studio_kit_ports::connectors::NotOwned),
    /// No connection the sync's tenant can see holds that reference.
    Unknown,
}

impl std::fmt::Display for TokenRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotOwned(refused) => refused.fmt(f),
            Self::Unknown => f.write_str(
                "no connection of this organization holds that token reference: a repository is read only through a connection held by the organization, one of its workspaces or one of its projects",
            ),
        }
    }
}

/// One spec-quality finding to persist, and a relation between two document
/// nodes a detector derived: the spec-quality port's
/// (`studio_kit_ports::spec_quality`).
pub use studio_kit_ports::spec_quality::{QualityFinding, QualityLink};

/// Validated project-artifact metadata passed from the REST boundary to the
/// graph adapter. Keeping it as one value prevents hierarchy fields from being
/// accidentally reordered or omitted as the contract evolves.
pub struct ProjectArtifact<'a> {
    pub organization_id: &'a str,
    pub workspace_id: &'a str,
    pub project_id: &'a str,
    pub origin: &'a str,
    pub path: &'a str,
    pub size: u64,
    pub object_ref: serde_json::Value,
}

impl IngestService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        credstore: Arc<dyn CredStoreClientV1>,
        drivers: HashMap<String, Arc<dyn GitHostDriver>>,
        graph: Arc<dyn GraphStore>,
        classifier: Option<Arc<dyn DocumentClassifier>>,
        workspaces_root: Option<PathBuf>,
        work_root: Option<PathBuf>,
    ) -> Self {
        Self {
            credstore,
            drivers,
            graph,
            classifier,
            workspaces_root,
            work_root,
            work_root_failure: None,
            clone_failures: std::sync::Mutex::new(HashMap::new()),
            connectors: None,
            platform: None,
            kits: None,
            clone_outcomes: None,
            source_languages: None,
            reach: None,
        }
    }

    /// Read and write each project's artifacts in its organization's model
    /// (see [`Self::org_ctx`]).
    #[must_use]
    pub fn with_orgs(mut self, hub: Option<Arc<toolkit::client_hub::ClientHub>>) -> Self {
        self.reach = hub;
        self
    }

    /// `ctx` acting where `scope`'s artifacts live: the organization the
    /// project (or workspace) hangs under.
    ///
    /// Every write and read of a project's artifacts goes through here. They
    /// used to act in the caller's tenant, which for a platform administrator
    /// is the platform root: a sync of Studioweb wrote its 19 439 objects
    /// there, the start-up sweep (`studio-domain-model rehome`) moved them
    /// into the organization and marked the root's copies deleted, and every
    /// read in the root then found deleted copies or nothing (2026-11-24).
    ///
    /// The caller must reach `scope`: the core reads it as the caller and
    /// makes its proof for the organization above it
    /// (`studio_kit_ports::reach::reach_organization_of`), which carries the
    /// caller acting there. Only the storage scope changes, the subject stays
    /// for `requested_by` and `recorded_by`. A scope that is not a tenant id
    /// (`unscoped`), or a service built without the hub, stays in the
    /// caller's tenant.
    pub async fn org_ctx(
        &self,
        ctx: &SecurityContext,
        scope: Option<&str>,
    ) -> anyhow::Result<SecurityContext> {
        let (Some(hub), Some(scope)) = (
            self.reach.as_ref(),
            scope.and_then(|s| Uuid::parse_str(s.trim()).ok()),
        ) else {
            return Ok(ctx.clone());
        };
        studio_kit_ports::reach::reach_organization_of(hub, ctx, scope)
            .await
            .map(|reached| reached.acting().clone())
            .map_err(|e| anyhow!("the artifacts of {scope} cannot be reached: {e}"))
    }

    /// The tenant a run for `scope` is filed under, as the core's proof that
    /// the caller reaches it (the queue files a run only on one): the
    /// organization its artifacts live in, so the organization's Background
    /// work lists it and the worker acts there. Who asked stays the run's
    /// `requested_by`. A scope that is not a tenant id files the run in the
    /// caller's own tenant, proven the same way; a service built without the
    /// hub has no proof to give, so it files nothing.
    pub async fn run_tenant(
        &self,
        ctx: &SecurityContext,
        scope: Option<&str>,
    ) -> anyhow::Result<studio_kit_ports::reach::Reached> {
        let Some(hub) = self.reach.as_ref() else {
            return Err(anyhow!(
                "a run cannot be filed without the core's reachability check"
            ));
        };
        match scope.and_then(|s| Uuid::parse_str(s.trim()).ok()) {
            Some(scope) => studio_kit_ports::reach::reach_organization_of(hub, ctx, scope)
                .await
                .map_err(|e| anyhow!("the artifacts of {scope} cannot be reached: {e}")),
            None => studio_kit_ports::reach::reach(hub, ctx, ctx.subject_tenant_id())
                .await
                .map_err(|e| anyhow!("the caller's own tenant cannot be reached: {e}")),
        }
    }

    /// [`Self::org_ctx`] for a read: the caller's own context when the
    /// organization cannot be had, which is what every read answered from
    /// before -- for a caller who does not reach the scope, nothing.
    pub(super) async fn read_ctx(
        &self,
        ctx: &SecurityContext,
        scope: Option<&str>,
    ) -> SecurityContext {
        match self.org_ctx(ctx, scope).await {
            Ok(there) => there,
            Err(e) => {
                tracing::debug!(error = %format!("{e:#}"), "studio-artifact-ingest: read in the caller's tenant");
                ctx.clone()
            }
        }
    }

    /// `projects` grouped by where their artifacts live, for a read across
    /// several: one group per organization (in practice one, a workspace's).
    async fn read_groups(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
    ) -> Vec<(SecurityContext, Vec<String>)> {
        let mut groups: Vec<(SecurityContext, Vec<String>)> = Vec::new();
        for p in projects {
            let there = self.read_ctx(ctx, Some(p)).await;
            match groups
                .iter_mut()
                .find(|(c, _)| c.subject_tenant_id() == there.subject_tenant_id())
            {
                Some((_, ps)) => ps.push(p.clone()),
                None => groups.push((there, vec![p.clone()])),
            }
        }
        groups
    }

    /// Ask studio-kits, through `hub`, whether an opted-in claim's kit
    /// applies before an expensive part of a sync (ADR-0071 §4).
    #[must_use]
    pub fn with_kits(mut self, hub: Arc<toolkit::client_hub::ClientHub>) -> Self {
        self.kits = Some(hub);
        self
    }

    /// Whether this sync reads `type_id` where `tenant` is: always, unless the
    /// kit claiming it opted in to `sync_only_with_kit` and does not apply
    /// there. Then the data starts from the first sync after an install.
    async fn sync_wanted(&self, ctx: &SecurityContext, tenant: Uuid, type_id: &str) -> bool {
        let Some(claims) = self
            .kits
            .as_ref()
            .and_then(|hub| hub.get::<dyn studio_kit_ports::claims::SyncClaims>().ok())
        else {
            return true;
        };
        claims.sync_wanted(ctx, tenant, GEAR_NAME, type_id).await
    }

    #[must_use]
    pub fn with_platform(mut self, platform: Option<PlatformClient>) -> Self {
        self.platform = platform;
        self
    }

    #[must_use]
    pub fn with_clone_outcomes(
        mut self,
        outcomes: Option<Arc<dyn super::port::CloneOutcomes>>,
    ) -> Self {
        self.clone_outcomes = outcomes;
        self
    }

    #[must_use]
    pub fn with_source_languages(
        mut self,
        store: Option<Arc<super::source_languages::SourceLanguagesStore>>,
    ) -> Self {
        self.source_languages = store;
        self
    }

    pub async fn platform_auth(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        secret_ref: &str,
    ) -> bool {
        match self.connectors.as_ref().and_then(|c| c.get()) {
            Some(connectors) => connectors.platform_auth(ctx, tenant, secret_ref).await,
            None => false,
        }
    }

    pub async fn platform_token(&self) -> anyhow::Result<String> {
        let platform = self.platform.as_ref().ok_or_else(|| {
            anyhow!(
                "the connection reads with a platform token, but studio-artifact-ingest has no \
                 client_credentials configured"
            )
        })?;
        platform
            .identity
            .exchange()
            .await?
            .bearer_token()
            .map(|t| t.expose_secret().to_string())
            .ok_or_else(|| anyhow!("the client credentials exchange returned no bearer token"))
    }

    pub fn platform_base_url(&self) -> anyhow::Result<String> {
        match self.platform.as_ref() {
            Some(p) if !p.mirror_base_url.is_empty() => Ok(p.mirror_base_url.clone()),
            _ => Err(anyhow!(
                "the connection reads with a platform token, but studio-artifact-ingest has no \
                 mirror_base_url configured; the platform token is sent nowhere else"
            )),
        }
    }

    pub async fn mirror_credential(
        &self,
        organization: Uuid,
        secret_ref: &str,
        token: &str,
    ) -> anyhow::Result<String> {
        let platform = self.platform.as_ref().ok_or_else(|| {
            anyhow!(
                "the connection reads through the GitHub mirror, but studio-artifact-ingest has \
                 no client_credentials configured"
            )
        })?;
        let sync = platform.identity.exchange().await?;
        let key = SecretRef::new(format!("mirror-{}-{secret_ref}", organization.simple()))
            .map_err(|e| anyhow!("bad secret reference: {e}"))?;
        let value = || SecretValue::new(token.as_bytes().to_vec());
        match self
            .credstore
            .create(&sync, &key, value(), SharingMode::Tenant)
            .await
        {
            Ok(()) => {}
            Err(e) if e.is_already_exists() => self
                .credstore
                .put(
                    &sync,
                    &key,
                    value(),
                    SharingMode::Tenant,
                    WritePrecondition::Exists,
                )
                .await
                .map_err(|e| anyhow!("credstore: {e}"))?,
            Err(e) => return Err(anyhow!("credstore: {e}")),
        }
        Ok(key.as_ref().to_owned())
    }

    pub async fn forget_mirror_credential(&self, credential_key: &str) -> anyhow::Result<()> {
        let platform = self.platform.as_ref().ok_or_else(|| {
            anyhow!(
                "the connection reads through the GitHub mirror, but studio-artifact-ingest has \
                 no client_credentials configured"
            )
        })?;
        let sync = platform.identity.exchange().await?;
        let key =
            SecretRef::new(credential_key).map_err(|e| anyhow!("bad secret reference: {e}"))?;
        match self
            .credstore
            .delete(&sync, &key, WritePrecondition::Exists)
            .await
        {
            Ok(()) => Ok(()),
            Err(e) if e.is_not_found() || e.is_precondition_failed() => Ok(()),
            Err(e) => Err(anyhow!("credstore: {e}")),
        }
    }

    /// Record that `work_root` cannot be written (see [`writable`]).
    #[must_use]
    pub fn with_work_root_failure(mut self, failure: Option<String>) -> Self {
        self.work_root_failure = failure;
        self
    }

    /// Why a repository's own clone is missing: the volume, else its last
    /// failed clone.
    fn clone_failure_of(&self, secret_ref: &str, repo_full_path: &str) -> Option<String> {
        if let Some(why) = &self.work_root_failure {
            return Some(why.clone());
        }
        let key = git_checkout::checkout_key(secret_ref, repo_full_path);
        self.clone_failures
            .lock()
            .ok()
            .and_then(|m| m.get(&key).cloned())
    }

    fn note_clone(&self, secret_ref: &str, repo_full_path: &str, failure: Option<String>) {
        let key = git_checkout::checkout_key(secret_ref, repo_full_path);
        if let Ok(mut m) = self.clone_failures.lock() {
            match failure {
                Some(why) => m.insert(key, why),
                None => m.remove(&key),
            };
        }
    }

    /// Ask `connectors` whose token a sync reads with.
    pub fn with_connectors(mut self, connectors: super::hosts::Connectors) -> Self {
        self.connectors = Some(connectors);
        self
    }

    /// Refuse a sync, asked by `caller`, for `tenant` (its project, else
    /// its workspace, else the caller's own tenant), that reads with a
    /// token the organization does not hold. Credstore lends a token to
    /// every tenant below its holder, so without this an organization's
    /// sync could name the platform's token and read a repository with the
    /// platform's rights (`cpt-studio-constraint-connector-own-connections`).
    /// An empty reference reads nothing and passes.
    pub async fn ensure_token_owned(
        &self,
        ctx: &SecurityContext,
        caller: Uuid,
        tenant: Uuid,
        secret_ref: &str,
    ) -> Result<(), TokenRefused> {
        if secret_ref.trim().is_empty() {
            return Ok(());
        }
        let Some(connectors) = self.connectors.as_ref().and_then(|c| c.get()) else {
            return Err(TokenRefused::Unknown);
        };
        match connectors
            .ensure_secret_owned(ctx, caller, tenant, secret_ref)
            .await
        {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(TokenRefused::Unknown),
            Err(refused) => Err(TokenRefused::NotOwned(refused)),
        }
    }

    /// Resolve the connector token from credstore. Needs the request's security
    /// context, so it is done up front (in the handler) before a sync is spawned
    /// into the background.
    ///
    /// `Ok(None)` means the reference resolved to nothing this identity can
    /// read — removed, never stored, or out of scope. That is NOT an error
    /// here: a public repository syncs and clones perfectly well without
    /// credentials, and refusing the whole sync over a missing token turns a
    /// working public repo into a 500. The session gear made the same choice
    /// years-of-code earlier, logging `cloning without credentials` and
    /// carrying on; a private repository still fails, but with the provider's
    /// own 404/401 instead of ours.
    ///
    /// `Err` is reserved for the two cases a caller must treat differently: a
    /// malformed reference (a bug, permanent) and credstore itself being
    /// unreachable (transient, worth retrying).
    pub async fn resolve_token(
        &self,
        ctx: &SecurityContext,
        secret_ref: &str,
    ) -> anyhow::Result<Option<String>> {
        let key = SecretRef::new(secret_ref).map_err(|e| anyhow!("bad secret reference: {e}"))?;
        let Some(secret) = self
            .credstore
            .get(ctx, &key)
            .await
            .map_err(|e| anyhow!("credstore: {e}"))?
        else {
            return Ok(None);
        };
        String::from_utf8(secret.value.as_bytes().to_vec())
            .map(Some)
            .map_err(|_| anyhow!("stored token is not valid UTF-8"))
    }

    /// Pull issues + PRs + files for one repository and upsert them into the
    /// graph, reporting each phase (and the counts so far) to `progress`.
    /// No deadline: everything is linked before it returns.
    #[allow(clippy::too_many_arguments)]
    #[allow(
        dead_code,
        reason = "the no-deadline entry point; the task calls run_sync_until"
    )]
    pub async fn run_sync(
        &self,
        ctx: &SecurityContext,
        provider: &str,
        base_url: Option<&str>,
        connector_id: &str,
        repo_full_path: &str,
        since: Option<&str>,
        token: &str,
        platform_token: Option<&str>,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        repo_dir: Option<&str>,
        progress: &SyncReporter,
    ) -> anyhow::Result<SyncSummary> {
        self.run_sync_until(
            None,
            ctx,
            provider,
            base_url,
            connector_id,
            repo_full_path,
            since,
            token,
            platform_token,
            workspace_id,
            project_id,
            repo_dir,
            progress,
        )
        .await
    }

    /// [`Self::run_sync`] that keeps to `deadline`, so the writes that close
    /// the sync still fit in the run's lease.
    ///
    /// In this order:
    /// 1. The listings -- issues, pull requests, the repository-wide comments
    ///    where the provider has them, commits -- stop asking for pages
    ///    `LISTING_TAIL` before it, and go on from the page they got to on
    ///    the next attempt ([`super::listing_cursor`]). While any is left the
    ///    attempt stops there: the passes below need every item.
    /// 2. With every listing read, the checkout, the links (stopping
    ///    [`LINK_TAIL`] before the deadline), the comments read item by item
    ///    ([`COMMENTS_TAIL`]), CI and the rest. The items an earlier attempt of
    ///    the same walk listed come from the graph, not from the provider. An
    ///    attempt whose listings ran long and ended past [`REST_TAIL`] leaves
    ///    all of this to the next.
    ///
    /// What is left is `listings_left`, `rest_left`, `links_left` and
    /// `comment_items_left` on the answer, and the next sync -- the run's next
    /// attempt -- goes on from there ([`super::pr_links`],
    /// [`super::item_comments`]).
    #[allow(clippy::too_many_arguments)]
    pub async fn run_sync_until(
        &self,
        deadline: Option<std::time::Instant>,
        ctx: &SecurityContext,
        provider: &str,
        base_url: Option<&str>,
        connector_id: &str,
        repo_full_path: &str,
        since: Option<&str>,
        token: &str,
        platform_token: Option<&str>,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        repo_dir: Option<&str>,
        progress: &SyncReporter,
    ) -> anyhow::Result<SyncSummary> {
        // A run asked to stop is out of time: every check below stops where
        // a deadline would, between pages, so what is stored stays whole.
        let past = |at: Option<std::time::Instant>| {
            progress.stop_asked() || at.is_some_and(|at| std::time::Instant::now() >= at)
        };
        let driver = self
            .drivers
            .get(provider)
            .ok_or_else(|| anyhow!("no driver for provider '{provider}' (plugin not linked?)"))?;
        // Everything the sync reads and writes is the project's, in its
        // organization's model -- never the tenant of whoever asked, which
        // for a platform administrator (or a run queued in the root before
        // runs were filed under the organization) is the platform root.
        let org_ctx = self.org_ctx(ctx, project_id.or(workspace_id)).await?;
        let ctx = &org_ctx;

        let base_url = match base_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(b) => b.to_string(),
            None => driver.default_base_url().to_string(),
        };
        let auth = ConnectionAuth {
            base_url: base_url.clone(),
            token: platform_token.unwrap_or(token).to_string(),
        };
        let clone_base_url = match platform_token {
            Some(_) => driver.default_base_url(),
            None => base_url.as_str(),
        };
        let download_auth = ConnectionAuth {
            base_url: clone_base_url.to_string(),
            token: token.to_string(),
        };

        // What the walk turns up, kept for the classification pass at the end.
        //
        // Every file, not only the prose — but a non-prose one carries no
        // content, because the verdict for it is its path. Copying a
        // repository's source bytes to be told what its own extensions already
        // say would still be the expensive way to learn nothing; sending the
        // path is what lets the classifier RECORD the answer instead of
        // silently dropping the file, which left it reading as "not scanned"
        // on the Specs screen forever.
        //
        // Still only from a checkout: a tree-API sync has no text to offer at
        // all, so it has nothing to classify.
        let mut scanned: Vec<IngestedDocument> = Vec::new();

        let mut nodes: Vec<GtsNode> = Vec::new();
        // Relations between the nodes, and the author nodes they reference.
        // `links_pending` and `file_paths` are collected so PR→file
        // (`modifies`) edges can be built once both PRs and the file set are
        // known: the pull requests not linked at their current head yet, and
        // how many of those listed already are (`pr_links`).
        let mut edges: Vec<GtsEdge> = Vec::new();
        let mut users: HashMap<String, GtsNode> = HashMap::new();
        let mut links_pending: Vec<super::pr_links::Pending> = Vec::new();
        let mut links_carried = 0usize;
        // The same for comments, where they are read item by item: the
        // issues and pull requests whose comments are still to be read, how
        // many are read at their current state already, and the marks the
        // stored ones carry (`item_comments`).
        let mut comments_pending: Vec<super::item_comments::Pending> = Vec::new();
        let mut comments_carried = 0usize;
        let mut comment_marks: HashMap<String, String> = HashMap::new();
        let mut file_paths: HashSet<String> = HashSet::new();
        // issue/PR number → its node instance id, so a comment (which only knows
        // the number it is on) can be linked to the right artifact node.
        let mut by_number: HashMap<i64, String> = HashMap::new();
        // The issues among them: only an issue can be closed or be a parent.
        let mut issue_by_number: HashMap<i64, String> = HashMap::new();
        // The pull requests among them. On GitLab issues and merge requests
        // are numbered separately, so issue 5 and merge request 5 are two
        // items: a mention or a comment that says which it means is looked up
        // here or above, never in the shared map.
        let mut pr_by_number: HashMap<i64, String> = HashMap::new();
        // Links read off an issue or a pull request, made edges once the
        // listing is done and every item of this repository has its node
        // (ADR-0047 §3). A target outside the repository, or outside this
        // sync's window, stays on the node's payload without an edge.
        let mut item_links: Vec<(String, &'static str, NumberRef)> = Vec::new();
        let syntax = driver.reference_syntax();
        // The same connector/repository may be attached to more than one
        // Studio project. Include that attachment scope in every deterministic
        // graph key so a sync in one project cannot overwrite the other.
        let source_scope = project_id.or(workspace_id).unwrap_or("unscoped");

        // Link an issue/PR to its author: intern a user node and add an
        // authored_by edge. No-op when the author is unknown.
        let author_edge = |edges: &mut Vec<GtsEdge>,
                           users: &mut HashMap<String, GtsNode>,
                           artifact_id: &str,
                           author: Option<&str>| {
            if let Some(login) = author.map(str::trim).filter(|s| !s.is_empty()) {
                let u = gts::user_node(source_scope, connector_id, provider, login);
                edges.push(gts::authored_by_edge(artifact_id, &u.instance_id));
                users.entry(u.instance_id.clone()).or_insert(u);
            }
        };

        // The node as the last sync left it: what it says about that sync
        // stays until this one finishes (`repo_node_keeping`).
        let repo_id =
            gts::repo_node(source_scope, connector_id, provider, repo_full_path).instance_id;
        let prior = match self.graph.list(ctx, Some(gts::REPO_TYPE)).await {
            Ok(repos) => repos
                .iter()
                .find(|n| n.instance_id == repo_id)
                .map(|n| n.value.clone()),
            Err(e) => {
                tracing::warn!(
                    repo = repo_full_path,
                    error = %e,
                    "studio-artifact-ingest: could not read the repository's last sync; it shows as not synced until this one finishes"
                );
                None
            }
        };
        // Where the listings are: a walk an earlier attempt stopped goes on
        // from where it got to, else a new one starts (`listing_cursor`). The
        // repository node carries it from the start -- it is written now
        // anyway -- and every checkpoint after.
        let mut cursor =
            ListingCursor::resume(prior.as_ref(), since, time::OffsetDateTime::now_utc())
                .unwrap_or_else(|| ListingCursor::fresh(time::OffsetDateTime::now_utc(), since));
        // Whether an earlier attempt of this walk listed items this one will
        // not list again: those are taken from the graph.
        let continuing = cursor.progressed();
        let cursor_node = |cursor: Option<&ListingCursor>| {
            let mut node = gts::repo_node_keeping(
                source_scope,
                connector_id,
                provider,
                repo_full_path,
                prior.as_ref(),
            );
            super::listing_cursor::put(&mut node, cursor);
            node
        };
        nodes.push(cursor_node(Some(&cursor)));
        if continuing {
            info!(
                repo = repo_full_path,
                started_at = %cursor.started_at,
                listed = cursor.listed,
                issues_page = cursor.issues.next,
                pull_requests_page = cursor.pull_requests.next,
                comments_page = cursor.comments.next,
                commits_page = cursor.commits.next,
                "studio-artifact-ingest: going on with the listings where the last attempt stopped"
            );
        }

        // How many nodes this sync has stored so far. `nodes` holds only the
        // ones not stored yet: every flush writes them and empties it, so a
        // sync never keeps a repository's worth of nodes -- file text included
        // -- in memory at once (studio-web#561). Flush the repo node right away.
        let mut flushed = 0usize;
        self.flush_and_report(
            ctx,
            progress,
            &mut nodes,
            &mut flushed,
            workspace_id,
            project_id,
            "pulling issues…",
            0,
            0,
            0,
            0,
            0,
        )
        .await?;

        // Which pull requests an earlier sync linked to their files, and at
        // which head: those are not asked about again while the head stays
        // (`pr_links`). And, where comments are read item by item, which
        // issues and pull requests had them read, and at which state
        // (`item_comments`). Unreadable reads as none done -- the slow way,
        // never the wrong one.
        //
        // Continuing a walk, the stored items themselves are kept too: those
        // an earlier attempt listed are not listed again, and the passes after
        // the listings take them from here (`seed_items`). Unreadable then is
        // an error: going on without them would leave them unlinked for good.
        let per_item_comments = driver.comments_per_item();
        let of_repo = |stored: &[GtsNode]| -> Vec<GtsNode> {
            stored
                .iter()
                .filter(|n| {
                    n.value.get("repo").and_then(serde_json::Value::as_str)
                        == Some(repo_id.as_str())
                })
                .cloned()
                .collect()
        };
        let mut stored_pulls: Vec<GtsNode> = Vec::new();
        let mut stored_issues: Vec<GtsNode> = Vec::new();
        let link_marks = match self.graph.list(ctx, Some(gts::PULL_REQUEST_TYPE)).await {
            Ok(stored) => {
                if per_item_comments {
                    comment_marks.extend(super::item_comments::stored_marks(&stored, &repo_id));
                }
                let marks = super::pr_links::stored_marks(&stored, &repo_id);
                if continuing {
                    stored_pulls = of_repo(&stored);
                }
                marks
            }
            Err(e) if continuing => return Err(e),
            Err(e) => {
                tracing::warn!(
                    repo = repo_full_path,
                    error = %e,
                    "studio-artifact-ingest: could not read which pull requests are linked; linking them all again"
                );
                HashMap::new()
            }
        };
        if per_item_comments || continuing {
            match self.graph.list(ctx, Some(gts::ISSUE_TYPE)).await {
                Ok(stored) => {
                    if per_item_comments {
                        comment_marks.extend(super::item_comments::stored_marks(&stored, &repo_id));
                    }
                    if continuing {
                        stored_issues = of_repo(&stored);
                    }
                }
                Err(e) if continuing => return Err(e),
                Err(e) => tracing::warn!(
                    repo = repo_full_path,
                    error = %e,
                    "studio-artifact-ingest: could not read which issues had their comments read; reading them all again"
                ),
            }
        }
        // What an earlier attempt listed answers to its number, as what this
        // one lists does: a comment, a mention or a parent naming it finds it.
        for n in &stored_issues {
            if let Some(number) = n.value.get("number").and_then(serde_json::Value::as_i64) {
                by_number.insert(number, n.instance_id.clone());
                issue_by_number.insert(number, n.instance_id.clone());
            }
        }
        for n in &stored_pulls {
            if let Some(number) = n.value.get("number").and_then(serde_json::Value::as_i64) {
                by_number.insert(number, n.instance_id.clone());
                pr_by_number.insert(number, n.instance_id.clone());
            }
        }
        // The items this attempt lists: the rest of the stored ones are an
        // earlier attempt's (`seed_items`).
        let mut listed_ids: HashSet<String> = HashSet::new();
        // Mark an issue or pull request node with the state its comments were
        // read at, when that is the state it is in now; otherwise mark it
        // unread and queue it for the comment pass. Nothing where comments
        // come as one listing.
        let queue_comments = |node: &mut GtsNode,
                              number: i64,
                              is_pull_request: bool,
                              updated_at: Option<&str>,
                              pending: &mut Vec<super::item_comments::Pending>,
                              carried: &mut usize| {
            if !per_item_comments {
                return;
            }
            let state = super::item_comments::fingerprint(updated_at);
            let read = state
                .as_deref()
                .filter(|s| comment_marks.get(&node.instance_id).map(String::as_str) == Some(*s));
            super::item_comments::mark(node, read);
            if read.is_some() {
                *carried += 1;
            } else {
                pending.push(super::item_comments::Pending {
                    number,
                    is_pull_request,
                    node: node.clone(),
                    fingerprint: state.clone(),
                });
            }
        };

        // The listings, each from where the walk got to (`listing_cursor`).
        // Before asking for a page each one checks the time: past
        // `LISTING_TAIL` short of the deadline it stops, once this attempt
        // has asked for at least one page past the cursor -- so every attempt
        // gets somewhere, however late it started. Every page is stored as it
        // is read; the edges and authors of what was read, and the cursor,
        // at checkpoints (`checkpoint`) every `CHECKPOINT_EVERY` and when a
        // listing stops.
        let listing_deadline = deadline.map(|d| d.checked_sub(LISTING_TAIL).unwrap_or(d));
        let listing_began = std::time::Instant::now();
        let mut last_checkpoint = listing_began;
        let mut moved = false;
        let mut out_of_time = false;
        let mut users_stored: HashSet<String> = HashSet::new();
        let mut edge_tally = EdgeTally::default();
        let listing = !cursor.listed;
        if per_item_comments && !cursor.comments.done {
            // Read item by item after the listings, not listed.
            cursor.comments.finish(0);
        }
        let svc = self;
        // Store the edges and authors read so far and then the cursor, when
        // the last checkpoint is `CHECKPOINT_EVERY` ago.
        macro_rules! checkpoint_if_due {
            () => {
                if last_checkpoint.elapsed() >= CHECKPOINT_EVERY {
                    flushed += svc
                        .checkpoint(
                            ctx,
                            workspace_id,
                            project_id,
                            &users,
                            &mut users_stored,
                            &mut edges,
                            &mut edge_tally,
                            cursor_node(Some(&cursor)),
                            repo_full_path,
                        )
                        .await?;
                    last_checkpoint = std::time::Instant::now();
                }
            };
        }

        progress.set("pulling issues…");
        let mut issues = cursor.issues.counted;
        let mut pages = Pages::starting_at(repo_full_path, "issues", cursor.issues.first_page());
        while listing && !cursor.issues.done {
            let Some(page) = pages.next_page() else {
                cursor.issues.finish(issues);
                break;
            };
            if moved && past(listing_deadline) {
                out_of_time = true;
                break;
            }
            moved |= cursor.issues.is_new(page);
            // Whether the provider's page held anything: GitHub's issue
            // listing holds pull requests too, which the driver drops, so a
            // page of only those is no issues but not the end.
            let (batch, more) = driver
                .list_issue_page(&auth, repo_full_path, since, page, PER_PAGE)
                .await?;
            if !more || pages.repeats(batch.iter().map(|i| i.id.clone())) {
                cursor.issues.finish(issues);
                break;
            }
            let before = issues;
            issues += batch.len();
            for i in batch {
                let author = i.author.clone();
                let number = i.number;
                let parent = i.parent.clone();
                let updated_at = i.updated_at.clone();
                let mut node =
                    gts::issue_node(source_scope, &repo_id, connector_id, repo_full_path, i);
                queue_comments(
                    &mut node,
                    number,
                    false,
                    updated_at.as_deref(),
                    &mut comments_pending,
                    &mut comments_carried,
                );
                edges.push(gts::artifact_of_edge(&node.instance_id, &repo_id));
                author_edge(&mut edges, &mut users, &node.instance_id, author.as_deref());
                if let Some(parent) = parent {
                    item_links.push((node.instance_id.clone(), gts::REL_PART_OF, parent));
                }
                by_number.insert(number, node.instance_id.clone());
                issue_by_number.insert(number, node.instance_id.clone());
                listed_ids.insert(node.instance_id.clone());
                nodes.push(node);
            }
            // Flush this page of issues immediately — they show up in the graph
            // (and the live count climbs) before the whole sync completes.
            self.flush_and_report(
                ctx,
                progress,
                &mut nodes,
                &mut flushed,
                workspace_id,
                project_id,
                "pulling issues…",
                issues,
                0,
                0,
                0,
                0,
            )
            .await?;
            cursor.issues.read(page, before);
            checkpoint_if_due!();
        }

        // Review threads before the pull requests themselves: the count belongs
        // ON each pull-request node, so it has to be in hand before the nodes
        // are built. Best-effort — a provider that cannot answer, or one that
        // errors, leaves the metric unset and costs the sync nothing else.
        // Only when this attempt lists pull requests; otherwise once the
        // listings are done, for the repository's count alone.
        let reads_threads = listing && !cursor.pull_requests.done && !out_of_time;
        let threads = if reads_threads {
            progress.set("reading review threads…");
            review_threads(driver.as_ref(), &download_auth, repo_full_path).await
        } else {
            None
        };
        // Set by the checkout walk below, which is the only place that can
        // know: the sidecars are files in the repository.
        let mut open_document_threads: Option<usize> = None;
        let mut open_review_threads = threads
            .as_ref()
            .map(|list| list.iter().map(|t| t.open).sum::<usize>());
        let threads_by_number: HashMap<i64, PullRequestThreads> = threads
            .into_iter()
            .flatten()
            .map(|t| (t.number, t))
            .collect();

        progress.set("pulling pull requests…");
        let mut pull_requests = cursor.pull_requests.counted;
        let mut pages = Pages::starting_at(
            repo_full_path,
            "pull requests",
            cursor.pull_requests.first_page(),
        );
        while listing && !out_of_time && !cursor.pull_requests.done {
            let Some(page) = pages.next_page() else {
                cursor.pull_requests.finish(pull_requests);
                break;
            };
            if moved && past(listing_deadline) {
                out_of_time = true;
                break;
            }
            moved |= cursor.pull_requests.is_new(page);
            let batch = driver
                .list_pull_requests(&auth, repo_full_path, since, page, PER_PAGE)
                .await?;
            if batch.is_empty() || pages.repeats(batch.iter().map(|p| p.id.clone())) {
                cursor.pull_requests.finish(pull_requests);
                break;
            }
            let before = pull_requests;
            pull_requests += batch.len();
            for p in batch {
                let author = p.author.clone();
                let number = p.number;
                // Only an open pull request has threads and reviews worth
                // reading; a merged one is nobody's queue, so they stay unset
                // rather than being reported as none.
                let review = threads_by_number.get(&number);
                // Everyone asked to review it, everyone who did, and everyone
                // it is assigned to, each as an account in the graph. The edges
                // only ever accumulate (a re-sync upserts); who is owed what
                // NOW is on the node.
                let mut reviewers: Vec<String> = p.requested_reviewers.clone();
                reviewers.extend(
                    review
                        .iter()
                        .flat_map(|r| r.reviews.iter().map(|rv| rv.login.clone())),
                );
                let assignees = p.assignees.clone();
                let text = format!(
                    "{}
{}",
                    p.title,
                    p.body.as_deref().unwrap_or_default()
                );
                let links: Vec<Mention> = find_references(&text, syntax)
                    .into_iter()
                    // Itself, unless the mention says it is an issue: on GitLab
                    // issue 5 is another item than merge request 5.
                    .filter(|m| {
                        !(m.target.repo.is_none()
                            && m.target.number == number
                            && m.target.kind != RefKind::Issue)
                    })
                    .collect();
                let head = super::pr_links::fingerprint(&p);
                let updated_at = p.updated_at.clone();
                let mut node = gts::pull_request_node(
                    source_scope,
                    &repo_id,
                    connector_id,
                    repo_full_path,
                    p,
                    review,
                    &links,
                );
                let pr_id = node.instance_id.clone();
                // Linked at this head already: the mark goes on, and nobody
                // asks for its files. Otherwise the node is written unmarked
                // now and marked once its links are stored.
                let carried = head
                    .as_deref()
                    .filter(|h| link_marks.get(&pr_id).map(String::as_str) == Some(*h));
                super::pr_links::mark(&mut node, carried);
                // After the link mark and before the links take their copy:
                // each pass's copy then carries the other's mark as listed.
                queue_comments(
                    &mut node,
                    number,
                    true,
                    updated_at.as_deref(),
                    &mut comments_pending,
                    &mut comments_carried,
                );
                if carried.is_some() {
                    links_carried += 1;
                } else {
                    links_pending.push(super::pr_links::Pending {
                        number,
                        node: node.clone(),
                        fingerprint: head.clone(),
                    });
                }
                for m in links {
                    let rel = match m.relation {
                        Relation::Closes => gts::REL_CLOSES,
                        Relation::References => gts::REL_REFERENCES,
                    };
                    item_links.push((pr_id.clone(), rel, m.target));
                }
                edges.push(gts::artifact_of_edge(&pr_id, &repo_id));
                author_edge(&mut edges, &mut users, &pr_id, author.as_deref());
                for (logins, edge) in [
                    (
                        reviewers,
                        gts::reviewed_by_edge as fn(&str, &str) -> GtsEdge,
                    ),
                    (assignees, gts::assigned_to_edge),
                ] {
                    let mut seen = HashSet::new();
                    for login in logins.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
                        if !seen.insert(login.to_lowercase()) {
                            continue;
                        }
                        let u = gts::user_node(source_scope, connector_id, provider, login);
                        edges.push(edge(&pr_id, &u.instance_id));
                        users.entry(u.instance_id.clone()).or_insert(u);
                    }
                }
                by_number.insert(number, pr_id.clone());
                listed_ids.insert(pr_id.clone());
                pr_by_number.insert(number, pr_id);
                nodes.push(node);
            }
            self.flush_and_report(
                ctx,
                progress,
                &mut nodes,
                &mut flushed,
                workspace_id,
                project_id,
                "pulling pull requests…",
                issues,
                pull_requests,
                0,
                0,
                0,
            )
            .await?;
            cursor.pull_requests.read(page, before);
            checkpoint_if_due!();
        }

        // Comments as one repository-wide listing, each linked to
        // the issue/PR node it is on (`comment_on`) and to its author.
        // Best-effort: a provider that will not list them costs the sync its
        // comments, nothing else. Where they are read per item (GitLab, GitHub:
        // `GitHostDriver::comments_per_item`) they are read after the
        // listings instead.
        progress.set("pulling comments…");
        let mut comments = cursor.comments.counted;
        let mut pages =
            Pages::starting_at(repo_full_path, "comments", cursor.comments.first_page());
        while listing && !out_of_time && !cursor.comments.done {
            let Some(page) = pages.next_page() else {
                cursor.comments.finish(comments);
                break;
            };
            if moved && past(listing_deadline) {
                out_of_time = true;
                break;
            }
            moved |= cursor.comments.is_new(page);
            let batch = match driver
                .list_comments(&auth, repo_full_path, since, page, PER_PAGE)
                .await
            {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        "studio-artifact-ingest: comment listing failed — skipping comments"
                    );
                    cursor.comments.finish(comments);
                    break;
                }
            };
            if batch.is_empty() || pages.repeats(batch.iter().map(|c| c.id.clone())) {
                cursor.comments.finish(comments);
                break;
            }
            let before = comments;
            comments += batch.len();
            for c in batch {
                let author = c.author.clone();
                let target = match c.target_is_pull_request {
                    Some(true) => pr_by_number.get(&c.target_number),
                    Some(false) => issue_by_number.get(&c.target_number),
                    None => by_number.get(&c.target_number),
                }
                .cloned();
                let node =
                    gts::comment_node(source_scope, &repo_id, connector_id, repo_full_path, c);
                let comment_id = node.instance_id.clone();
                if let Some(target_id) = target {
                    edges.push(gts::comment_on_edge(&comment_id, &target_id));
                }
                author_edge(&mut edges, &mut users, &comment_id, author.as_deref());
                nodes.push(node);
            }
            self.flush_and_report(
                ctx,
                progress,
                &mut nodes,
                &mut flushed,
                workspace_id,
                project_id,
                "pulling comments…",
                issues,
                pull_requests,
                0,
                comments,
                0,
            )
            .await?;
            cursor.comments.read(page, before);
            checkpoint_if_due!();
        }

        // Commits, each linked to the repo (`artifact_of`) and to its author.
        // Best-effort: a listing that fails ends here. Commit→file links are
        // deferred (one extra call per commit — see the batching plan).
        progress.set("pulling commits…");
        let mut commits = cursor.commits.counted;
        let mut pages = Pages::starting_at(repo_full_path, "commits", cursor.commits.first_page());
        while listing && !out_of_time && !cursor.commits.done {
            let Some(page) = pages.next_page() else {
                cursor.commits.finish(commits);
                break;
            };
            if moved && past(listing_deadline) {
                out_of_time = true;
                break;
            }
            moved |= cursor.commits.is_new(page);
            let batch = match driver
                .list_commits(&auth, repo_full_path, since, page, PER_PAGE)
                .await
            {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        "studio-artifact-ingest: commit listing failed — skipping commits"
                    );
                    cursor.commits.finish(commits);
                    break;
                }
            };
            if batch.is_empty() || pages.repeats(batch.iter().map(|c| c.sha.clone())) {
                cursor.commits.finish(commits);
                break;
            }
            let before = commits;
            commits += batch.len();
            for c in batch {
                let author = c.author.clone();
                let node =
                    gts::commit_node(source_scope, &repo_id, connector_id, repo_full_path, c);
                let commit_id = node.instance_id.clone();
                edges.push(gts::artifact_of_edge(&commit_id, &repo_id));
                author_edge(&mut edges, &mut users, &commit_id, author.as_deref());
                nodes.push(node);
            }
            self.flush_and_report(
                ctx,
                progress,
                &mut nodes,
                &mut flushed,
                workspace_id,
                project_id,
                "pulling commits…",
                issues,
                pull_requests,
                0,
                comments,
                commits,
            )
            .await?;
            cursor.commits.read(page, before);
            checkpoint_if_due!();
        }
        let listed_for = listing_began.elapsed();

        // The items an earlier attempt of this walk listed, from the graph:
        // what they mention and what they are part of, and -- once every
        // listing is read -- whether their files are linked and their
        // comments read. Only when continuing a walk; a walk this attempt
        // began listed every item itself.
        if continuing && cursor.left() == 0 {
            for n in stored_issues
                .iter()
                .filter(|n| !listed_ids.contains(&n.instance_id))
            {
                if let Some(parent) = stored_parent(&n.value) {
                    item_links.push((n.instance_id.clone(), gts::REL_PART_OF, parent));
                }
            }
            for n in stored_pulls
                .iter()
                .filter(|n| !listed_ids.contains(&n.instance_id))
            {
                // As the listing reads them: its title and body, itself left
                // out unless the mention says it is an issue.
                let number = n.value.get("number").and_then(serde_json::Value::as_i64);
                let text = format!(
                    "{}
{}",
                    n.value
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default(),
                    n.value
                        .get("body")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                );
                for m in find_references(&text, syntax).into_iter().filter(|m| {
                    !(m.target.repo.is_none()
                        && Some(m.target.number) == number
                        && m.target.kind != RefKind::Issue)
                }) {
                    let rel = match m.relation {
                        Relation::Closes => gts::REL_CLOSES,
                        Relation::References => gts::REL_REFERENCES,
                    };
                    item_links.push((n.instance_id.clone(), rel, m.target));
                }
            }
        }
        edges.extend(item_link_edges(
            &item_links,
            &issue_by_number,
            &pr_by_number,
            &by_number,
            repo_full_path,
        ));
        if !out_of_time && cursor.left() == 0 && !cursor.listed {
            info!(
                repo = repo_full_path,
                issues,
                pull_requests,
                comments,
                commits,
                seconds = listed_for.as_secs(),
                "studio-artifact-ingest: every listing read to its end"
            );
        }
        cursor.listed = cursor.left() == 0;

        // Out of time with a listing not read to its end -- or with every one
        // read but so late, after a long listing, that the checkout, the links
        // and the comments would not fit: what was read is stored, the cursor
        // says where the walk is, and the next attempt goes on from there.
        // Nothing after the listings runs on a part of the items: the links
        // and the comments must see every one, and the repository's record
        // keeps its last finished sync until this one finishes.
        // A stop asked for while the listings ran leaves the rest too.
        let rest_left = cursor.listed
            && (progress.stop_asked()
                || (listing
                    && listed_for >= LONG_LISTING
                    && past(deadline.map(|d| d.checked_sub(REST_TAIL).unwrap_or(d)))));
        if !cursor.listed || rest_left {
            flushed += self
                .checkpoint(
                    ctx,
                    workspace_id,
                    project_id,
                    &users,
                    &mut users_stored,
                    &mut edges,
                    &mut edge_tally,
                    cursor_node(Some(&cursor)),
                    repo_full_path,
                )
                .await?;
            let left = cursor.left();
            info!(
                repo = repo_full_path,
                listings_left = left,
                rest_left,
                issues,
                pull_requests,
                comments,
                commits,
                issues_page = cursor.issues.next,
                pull_requests_page = cursor.pull_requests.next,
                comments_page = cursor.comments.next,
                commits_page = cursor.commits.next,
                edges = edge_tally.stored,
                edge_errors = edge_tally.errors,
                "studio-artifact-ingest: out of time in the listings; the next attempt goes on from the cursor"
            );
            return Ok(SyncSummary {
                issues,
                pull_requests,
                comments,
                commits,
                open_review_threads,
                stored: self.held_of_repo(ctx, &repo_id, repo_full_path).await,
                nodes_written: flushed,
                listings_left: left,
                rest_left,
                ..Default::default()
            });
        }
        // Every listing read. A long one is worth a checkpoint here, so a
        // crash in what follows does not list it all again.
        if listing && listed_for >= CHECKPOINT_EVERY {
            flushed += self
                .checkpoint(
                    ctx,
                    workspace_id,
                    project_id,
                    &users,
                    &mut users_stored,
                    &mut edges,
                    &mut edge_tally,
                    cursor_node(Some(&cursor)),
                    repo_full_path,
                )
                .await?;
        }
        if !reads_threads {
            progress.set("reading review threads…");
            open_review_threads = review_threads(driver.as_ref(), &download_auth, repo_full_path)
                .await
                .map(|list| list.iter().map(|t| t.open).sum::<usize>());
        }
        // The pull requests and items an earlier attempt listed join the
        // links and the comments read item by item: carried when their mark
        // stands, queued when it does not (`null` -- listed, not done yet).
        // Newest first, as a listing reads them.
        if continuing {
            let mut seeded: Vec<super::pr_links::Pending> = Vec::new();
            for n in stored_pulls
                .iter()
                .filter(|n| !listed_ids.contains(&n.instance_id))
            {
                let number = n.value.get("number").and_then(serde_json::Value::as_i64);
                let Some(number) = number else { continue };
                if link_marks.contains_key(&n.instance_id) {
                    links_carried += 1;
                } else {
                    seeded.push(super::pr_links::Pending {
                        number,
                        node: n.clone(),
                        fingerprint: super::pr_links::stored_fingerprint(n),
                    });
                }
            }
            seeded.sort_by_key(|p| std::cmp::Reverse(p.number));
            links_pending.extend(seeded);
            if per_item_comments {
                let mut seeded: Vec<super::item_comments::Pending> = Vec::new();
                for (n, is_pull_request) in stored_issues
                    .iter()
                    .map(|n| (n, false))
                    .chain(stored_pulls.iter().map(|n| (n, true)))
                    .filter(|(n, _)| !listed_ids.contains(&n.instance_id))
                {
                    let number = n.value.get("number").and_then(serde_json::Value::as_i64);
                    let Some(number) = number else { continue };
                    if comment_marks.contains_key(&n.instance_id) {
                        comments_carried += 1;
                    } else {
                        seeded.push(super::item_comments::Pending {
                            number,
                            is_pull_request,
                            node: n.clone(),
                            fingerprint: super::item_comments::fingerprint(
                                n.value
                                    .get("updated_at")
                                    .and_then(serde_json::Value::as_str),
                            ),
                        });
                    }
                }
                seeded.sort_by_key(|p| (!p.is_pull_request, std::cmp::Reverse(p.number)));
                comments_pending.extend(seeded);
            }
        }
        drop(stored_pulls);
        drop(stored_issues);

        // Files come from the project's ONE checkout on this server
        // (`port::ProjectCheckout`): `{workspaces_root}/{project_id}/{dir}`,
        // the directory the IDE works in too. In order:
        //   1. that checkout, fetched up to the remote when it is there (the
        //      IDE may have cloned it first);
        //   2. that checkout, cloned here when it is not -- whole, or
        //      `STUDIO_CHECKOUT_DEPTH` commits deep;
        //   3. our own legacy shallow clone, when there is no project to put
        //      the checkout under or the clone above failed and a fallback
        //      volume is configured;
        //   4. the connector tree API (metadata only).
        // This is the only place a project's repository is fetched from the
        // provider; every reader reads the commit it marks (`SYNCED_REF`).
        // Best-effort: a failure here never discards the issue/PR nodes.
        let mut files = 0usize;
        // Whether `file_paths` ends up holding EVERY file the repository has.
        // Only then may the sync forget the ones it used to have: each failure
        // below reads as an empty or short listing, and forgetting against one
        // of those would wipe the repository's files from the graph.
        let mut listing_complete = false;
        // The directory is the source's, as the project's config names it:
        // the portal's Re-sync sends none, and a sync that guessed none used
        // to miss the IDE's checkout and fall back to the tree API.
        let source = match project_id {
            Some(project) => self.project_source(ctx, project, repo_full_path).await,
            None => None,
        };
        let repo_dir: Option<String> = repo_dir
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_owned)
            .or_else(|| source.as_ref().map(|s| s.dir.clone()))
            .or_else(|| {
                project_id.map(|_| studio_kit_ports::sources::checkout_dir(repo_full_path))
            });
        // A workspace-level sync (no project) keeps the workspace's layout,
        // as the IDE opened at the workspace does.
        let canonical = project_id
            .or(workspace_id)
            .zip(repo_dir.as_deref())
            .and_then(|(project, dir)| self.project_checkout_path(project, dir));
        let present = canonical.clone().filter(|d| d.join(".git").exists());
        let mut cloned_here: Option<(PathBuf, git_checkout::Walk, Option<String>)> = None;
        if present.is_none()
            && let Some(dir) = canonical.clone()
        {
            progress.set("cloning repository…");
            let branch = source.as_ref().and_then(|s| s.branch.clone());
            let order = super::port::clone_order();
            match self
                .clone_project_files(
                    driver,
                    dir,
                    repo_full_path,
                    clone_base_url,
                    token,
                    branch.clone(),
                )
                .await
            {
                Ok(v) => {
                    self.note_clone(connector_id, repo_full_path, None);
                    cloned_here = Some(v);
                }
                Err(e) => {
                    let error = format!("{e:#}");
                    tracing::warn!(
                        %error,
                        repo = repo_full_path,
                        "studio-artifact-ingest: the project checkout could not be cloned — trying the legacy clone volume, then the tree API"
                    );
                    self.note_clone(
                        connector_id,
                        repo_full_path,
                        Some(format!("the last clone failed: {error}")),
                    );
                    // A cause a person can fix is said on the project's
                    // Sources (clone status): the sync is the server's only
                    // fetch of a project source now.
                    let url = source
                        .as_ref()
                        .map(|s| s.clone_url.clone())
                        .or_else(|| driver.clone_url(clone_base_url, repo_full_path).ok());
                    if let (Some(outcomes), Some(project), Some(url), Some(failure)) = (
                        &self.clone_outcomes,
                        project_id.and_then(|p| Uuid::parse_str(p).ok()),
                        url,
                        clone_failure_cause(&error, branch.as_deref().unwrap_or_default()),
                    ) {
                        use super::port::{CloneChannel, CloneOutcome};
                        let failed = CloneOutcome::failed(CloneChannel::Sync, failure);
                        if let Err(e) = outcomes
                            .record(project, &url, CloneOutcome { order, ..failed })
                            .await
                        {
                            tracing::warn!(%project, error = %format!("{e:#}"), "studio-artifact-ingest: the source's clone status was not recorded");
                        }
                    }
                }
            }
        }
        let on_disk: Option<(PathBuf, git_checkout::Walk, Option<String>)> = if let Some(read) =
            cloned_here
        {
            Some(read)
        } else if let Some(dir) = present {
            progress.set("reading workspace files…");
            let (username, password) = driver.clone_credentials(token);
            let status_of = project_id
                .and_then(|p| Uuid::parse_str(p).ok())
                .zip(driver.clone_url(clone_base_url, repo_full_path).ok());
            match self
                .walk_shared_checkout(dir, username.to_string(), password.to_string(), status_of)
                .await
            {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        "studio-artifact-ingest: reading the workspace checkout failed — skipping files"
                    );
                    // An incomplete walk, so nothing is forgotten over it.
                    Some((PathBuf::new(), git_checkout::Walk::default(), None))
                }
            }
        } else if let Some(work_root) = self.work_root.clone() {
            progress.set("cloning repository…");
            match self
                .clone_files(
                    driver,
                    work_root,
                    connector_id,
                    repo_full_path,
                    clone_base_url,
                    token,
                )
                .await
            {
                Ok(v) => {
                    self.note_clone(connector_id, repo_full_path, None);
                    Some(v)
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        "studio-artifact-ingest: clone failed — skipping files"
                    );
                    self.note_clone(
                        connector_id,
                        repo_full_path,
                        Some(format!("the last clone failed: {e:#}")),
                    );
                    // An incomplete walk, so nothing is forgotten over it.
                    Some((PathBuf::new(), git_checkout::Walk::default(), None))
                }
            }
        } else {
            None
        };

        // Say which commit was read, in the checkout itself: every reader of
        // it (`port::ProjectCheckout`) reads that commit, not wherever the
        // IDE has taken the working copy since.
        if let Some((dir, _, Some(commit))) = on_disk.as_ref()
            && !dir.as_os_str().is_empty()
        {
            let (dir, commit) = (dir.clone(), commit.clone());
            let (count_dir, count_commit) = (dir.clone(), commit.clone());
            match tokio::task::spawn_blocking(move || git_checkout::mark_synced(&dir, &commit))
                .await
            {
                Ok(Ok(())) => {
                    // The languages of the commit just read, once per commit
                    // (the Overview's language bar).
                    let url = source
                        .as_ref()
                        .map(|s| s.clone_url.clone())
                        .or_else(|| driver.clone_url(clone_base_url, repo_full_path).ok());
                    if let (Some(store), Some(project), Some(url)) = (
                        &self.source_languages,
                        project_id.and_then(|p| Uuid::parse_str(p).ok()),
                        url,
                    ) && let Err(e) = store
                        .refresh_after_sync(project, &url, count_dir, count_commit)
                        .await
                    {
                        tracing::warn!(%project, repo = repo_full_path, error = %format!("{e:#}"), "studio-artifact-ingest: the source's languages were not counted");
                    }
                }
                Ok(Err(e)) => tracing::warn!(
                    error = %format!("{e:#}"),
                    repo = repo_full_path,
                    "studio-artifact-ingest: the synced commit could not be marked; readers read the checkout's HEAD"
                ),
                Err(e) => {
                    tracing::warn!(error = %e, repo = repo_full_path, "studio-artifact-ingest: marking the synced commit did not finish")
                }
            }
        }

        // The conversation the repository carries about its own documents.
        //
        // Read from the same walk, before anything is consumed from it: the
        // sidecars and the documents they belong to are both ordinary files in
        // this list, and a count has to be in hand before the document's node
        // is built. `None` when there was no checkout — a repository listed
        // through a connector's tree API has no sidecars to read, and claiming
        // it has no threads would be a different statement from not knowing.
        let mut threads = comment_threads::RepositoryThreads::default();
        if let Some((_, walk, _)) = on_disk.as_ref() {
            threads = comment_threads::fold_repository(
                walk.files
                    .iter()
                    .filter_map(|wf| wf.text.as_deref().map(|text| (wf.path.as_str(), text))),
            );
            open_document_threads =
                Some(threads.documents.values().map(|counts| counts.open).sum());
        }

        // Content nodes an earlier sync of this repository wrote, to retire
        // once its files are rewritten without them. Read before the walk
        // rewrites them, since `has_text` is how a file says it had one.
        let legacy_contents = self.legacy_contents(ctx, source_scope, &repo_id).await;

        match on_disk {
            Some((_dir, walk, commit)) => {
                listing_complete = walk.complete;
                for wf in walk.files {
                    files += 1;
                    let file_id =
                        gts::file_instance_id(source_scope, connector_id, repo_full_path, &wf.path);
                    edges.push(gts::contains_edge(&repo_id, &file_id));
                    file_paths.insert(wf.path.clone());
                    // The graph keeps what a file is, not what it says: the
                    // text stays in the checkout, where everything that reads
                    // a document (the classifier, Spec Quality, the editor)
                    // reads it.
                    nodes.push(gts::file_node_cloned(
                        source_scope,
                        &repo_id,
                        connector_id,
                        repo_full_path,
                        &wf.path,
                        wf.size,
                        commit.as_deref(),
                        threads.documents.get(&wf.path).copied(),
                    ));
                    // What the classifier reads, moved rather than copied.
                    if is_prose_path(&wf.path) {
                        if let Some(content) = wf.text {
                            scanned.push(IngestedDocument {
                                node_id: file_id.clone(),
                                path: wf.path.clone(),
                                content,
                            });
                        }
                        // Prose the walk could not read is left alone rather
                        // than called undetermined: nothing has looked at it.
                    } else {
                        // Not a document, but a CyPilot registry is what
                        // says which files are: the classifier reads it.
                        let content = if is_layout_manifest(&wf.path) {
                            wf.text.unwrap_or_default()
                        } else {
                            String::new()
                        };
                        scanned.push(IngestedDocument {
                            node_id: file_id.clone(),
                            path: wf.path.clone(),
                            content,
                        });
                    }
                    // Store the files as the walk goes rather than after it,
                    // so their nodes and content leave memory a chunk at a time.
                    if nodes.len() >= NODE_CHUNK {
                        self.flush_and_report(
                            ctx,
                            progress,
                            &mut nodes,
                            &mut flushed,
                            workspace_id,
                            project_id,
                            "reading files…",
                            issues,
                            pull_requests,
                            files,
                            0,
                            0,
                        )
                        .await?;
                    }
                }
            }
            None => {
                // No checkout available — fall back to connector metadata.
                progress.set("listing files…");
                match driver
                    .list_files(&download_auth, repo_full_path, None)
                    .await
                {
                    Ok(listing) => {
                        listing_complete = !listing.truncated;
                        for f in listing.files.into_iter().filter(|f| !f.is_dir) {
                            files += 1;
                            let path = f.path.clone();
                            let file_id = gts::file_instance_id(
                                source_scope,
                                connector_id,
                                repo_full_path,
                                &path,
                            );
                            edges.push(gts::contains_edge(&repo_id, &file_id));
                            file_paths.insert(path);
                            nodes.push(gts::file_node(
                                source_scope,
                                &repo_id,
                                connector_id,
                                repo_full_path,
                                f,
                            ));
                            if nodes.len() >= NODE_CHUNK {
                                self.flush_and_report(
                                    ctx,
                                    progress,
                                    &mut nodes,
                                    &mut flushed,
                                    workspace_id,
                                    project_id,
                                    "listing files…",
                                    issues,
                                    pull_requests,
                                    files,
                                    0,
                                    0,
                                )
                                .await?;
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            repo = repo_full_path,
                            "studio-artifact-ingest: file listing failed — skipping files"
                        );
                    }
                }
            }
        }

        // Before anything is classified: the decisions recorded against this
        // repository's files under the ids an older attachment gave them move
        // onto the ids this walk gives them, so the pass below finds them
        // decided rather than guessing again, and the prune of the older
        // attachment at the end has nothing of a person's left to forget.
        if listing_complete {
            self.adopt_moved_bindings(
                ctx,
                workspace_id,
                project_id,
                &repo_id,
                repo_full_path,
                connector_id,
                &file_paths,
            )
            .await;
        }

        // Decide what every file is, now, while the whole repository's text is
        // in hand. Doing it here rather than on someone pressing a button later
        // is the difference between a synced repository whose documents are
        // known and one that merely has files in it.
        //
        // It never fails the sync. The repository is ingested either way, and
        // the pass is idempotent, so a failure costs a re-run of the cheap half
        // rather than the clone.
        if let (Some(classifier), Some(workspace)) = (
            self.classifier.as_ref(),
            workspace_id.and_then(|w| Uuid::parse_str(w).ok()),
        ) && !scanned.is_empty()
        {
            let count = scanned.len();
            progress.set(format!("classifying {count} file(s)…"));
            let project = project_id.and_then(|p| Uuid::parse_str(p).ok());
            match classifier
                .classify_ingested(ctx, workspace, project, std::mem::take(&mut scanned))
                .await
            {
                Ok(counts) => info!(
                    classified = counts.classified,
                    not_documents = counts.not_documents,
                    kept = counts.kept,
                    changed_documents = counts.changed_documents,
                    analyses_queued = counts.analyses_queued,
                    repo = repo_full_path,
                    "studio-artifact-ingest: files classified"
                ),
                Err(e) => warn!(
                    error = %e,
                    repo = repo_full_path,
                    "studio-artifact-ingest: classification failed; the repository is ingested but its documents are unidentified"
                ),
            }
        }

        // Flush the file nodes gathered from the checkout/tree before deriving
        // PR→file links (those are edges, whose endpoints must already exist).
        self.flush_and_report(
            ctx,
            progress,
            &mut nodes,
            &mut flushed,
            workspace_id,
            project_id,
            "reading files…",
            issues,
            pull_requests,
            files,
            0,
            0,
        )
        .await?;

        // The excerpts the files above no longer have. Best-effort, like the
        // prune below: a failure leaves them for the next sync, and costs
        // nothing but the space they already took.
        if !legacy_contents.is_empty() {
            match self.graph.delete_nodes(ctx, &legacy_contents).await {
                Ok(retired) => info!(
                    retired,
                    repo = repo_full_path,
                    "studio-artifact-ingest: retired the file excerpts an earlier sync stored"
                ),
                Err(e) => warn!(
                    error = %e,
                    repo = repo_full_path,
                    "studio-artifact-ingest: could not retire stored file excerpts; the next sync retries"
                ),
            }
        }

        // Forget what the repository no longer has. Everything above only
        // ever adds, so a file deleted or moved away stayed in the graph — and
        // stayed a document on the Specs screen — however often the repository
        // was re-synced.
        progress.set("forgetting deleted files…");
        let pruned = self
            .prune_gone_files(
                ctx,
                &repo_id,
                listing_complete.then_some(&file_paths),
                workspace_id,
                project_id,
                repo_full_path,
            )
            .await;
        // Verdicts whose document went before verdicts went with it
        // (studio-web#706). Best-effort, like the prune: the next sync tries
        // again, and a verdict left over costs one count in the projects table.
        match self
            .sweep_orphan_verdicts(ctx, workspace_id, project_id)
            .await
        {
            Ok(0) => {}
            Ok(swept) => info!(
                repo = repo_full_path,
                swept, "studio-artifact-ingest: forgot verdicts whose document is gone"
            ),
            Err(e) => warn!(
                error = %e,
                repo = repo_full_path,
                "studio-artifact-ingest: could not sweep verdicts whose document is gone; the next sync retries"
            ),
        }

        // PR → file (`modifies`): one API call per PR not yet linked at its
        // head, several in flight, best-effort, and only for files we
        // actually ingested so every edge endpoint exists in the graph. Each
        // portion is stored as it is read, and the pass stops `LINK_TAIL`
        // short of the deadline: what it leaves, the next sync links
        // (`pr_links`).
        let mut links = super::pr_links::Tally {
            total: links_carried + links_pending.len(),
            linked: links_carried,
            ..Default::default()
        };
        if !links_pending.is_empty() && !file_paths.is_empty() {
            let noun = if provider == "gitlab" {
                "merge requests"
            } else {
                "pull requests"
            };
            let stored = flushed;
            let report = |t: &super::pr_links::Tally| {
                progress.set_with(
                    format!(
                        "linking {noun} to files: {} of {} linked…",
                        t.linked, t.total
                    ),
                    SyncSummary {
                        issues,
                        pull_requests,
                        files,
                        nodes_written: stored,
                        links_done: t.linked,
                        links_total: t.total,
                        links_left: t.left,
                        ..Default::default()
                    }
                    .as_detail(),
                );
            };
            report(&links);
            let file_id = |path: &str| {
                file_paths.contains(path).then(|| {
                    gts::file_instance_id(source_scope, connector_id, repo_full_path, path)
                })
            };
            let linking = super::pr_links::Linking {
                graph: self.graph.as_ref(),
                ctx,
                driver: driver.as_ref(),
                auth: &auth,
                repo_full_path,
                workspace_id,
                project_id,
                deadline: deadline.map(|d| d.checked_sub(LINK_TAIL).unwrap_or(d)),
                stopped: &|| progress.stop_asked(),
            };
            let written = super::pr_links::link(
                &linking,
                std::mem::take(&mut links_pending),
                &file_id,
                &mut links,
                &report,
            )
            .await;
            // The comment pass writes some of these nodes again: with the
            // link marks just stored, not the nulls they were listed with.
            for p in comments_pending.iter_mut().filter(|p| p.is_pull_request) {
                if let Some(mark) = written.get(&p.node.instance_id) {
                    super::pr_links::mark(&mut p.node, mark.as_deref());
                }
            }
            info!(
                repo = repo_full_path,
                linked = links.linked,
                total = links.total,
                left = links.left,
                failed = links.failed,
                "studio-artifact-ingest: pull requests linked to their files"
            );
        }
        // Without files to link to (the listing failed) nothing is asked and
        // nothing is left for later: that is not a deadline.

        // Comments read item by item, where the provider keeps them on each
        // issue and pull request (GitLab), or reads them so for the cursor
        // (GitHub). Best-effort, like the listing. (A repository-wide
        // listing was read with the listings.)
        let mut comment_items = super::item_comments::Tally {
            total: comments_carried + comments_pending.len(),
            read: comments_carried,
            ..Default::default()
        };
        if per_item_comments {
            // Item by item: only the items not read at their current
            // state, several in flight, each portion stored as it is read, and
            // the pass stops `COMMENTS_TAIL` short of the deadline. What it
            // leaves, the next sync reads (`item_comments`).
            progress.set("pulling comments…");
            let stored = flushed;
            let report = |t: &super::item_comments::Tally| {
                progress.set_with(
                    format!("reading comments: {} of {} items read…", t.read, t.total),
                    SyncSummary {
                        issues,
                        pull_requests,
                        files,
                        comments: t.comments,
                        nodes_written: stored + t.comments,
                        comment_items_done: t.read,
                        comment_items_total: t.total,
                        comment_items_left: t.left,
                        ..Default::default()
                    }
                    .as_detail(),
                );
            };
            report(&comment_items);
            let reading = super::item_comments::Reading {
                graph: self.graph.as_ref(),
                ctx,
                driver: driver.as_ref(),
                auth: &auth,
                repo_full_path,
                since,
                repo_id: &repo_id,
                source_scope,
                connector_id,
                provider,
                workspace_id,
                project_id,
                deadline: deadline.map(|d| d.checked_sub(COMMENTS_TAIL).unwrap_or(d)),
                stopped: &|| progress.stop_asked(),
            };
            super::item_comments::read(
                &reading,
                std::mem::take(&mut comments_pending),
                &mut comment_items,
                &report,
            )
            .await;
            comments = comment_items.comments;
            flushed += comment_items.comments;
            info!(
                repo = repo_full_path,
                read = comment_items.read,
                total = comment_items.total,
                left = comment_items.left,
                failed = comment_items.failed,
                comments,
                "studio-artifact-ingest: comments read item by item"
            );
            // The summary says how many comments the repository holds, as it
            // says how many pull requests: an item read before and unchanged
            // since is carried and its comments not read again, so what this
            // pass read alone is 0 on a quiet repository with thousands.
            // Counted by the store: the model answers one repository's count
            // rather than every comment of the organization.
            match self
                .graph
                .count_of_repo(ctx, gts::COMMENT_TYPE, &repo_id)
                .await
            {
                Ok(held) => {
                    comments = comments.max(usize::try_from(held).unwrap_or(usize::MAX));
                }
                Err(e) => warn!(
                    repo = repo_full_path,
                    error = %e,
                    "studio-artifact-ingest: could not count the stored comments; the summary counts this pass's"
                ),
            }
        }

        // CI runs (ADR-0045): the newest of each workflow, whatever `since`
        // says -- a run that was in progress at the last sync has finished
        // since, and only reading it again says so. Per workflow, so a busy
        // workflow cannot push the one that builds the product out of the
        // window; repository-wide when the workflows cannot be listed. Best
        // effort: a token that cannot read Actions loses the runs, not the
        // sync, and the repository node says so.
        if progress.stop_asked() {
            return Ok(stopped_summary(issues, pull_requests, comments, commits));
        }
        progress.set("pulling CI runs…");
        let mut runs = 0usize;
        let mut ci_error: Option<String> = None;
        // Completed runs, for their jobs: (created_at, run node, run id, attempt).
        let mut finished_runs: Vec<(Option<String>, String, i64, Option<i64>)> = Vec::new();
        // A kit that claims the runs or the outputs and opted in to
        // `sync_only_with_kit` (ADR-0071 §4) skips them where it does not
        // apply; without the flag they are read as always.
        let kit_tenant = project_id
            .or(workspace_id)
            .and_then(|t| Uuid::parse_str(t).ok())
            .unwrap_or_else(|| ctx.subject_tenant_id());
        let ci_wanted = self.sync_wanted(ctx, kit_tenant, "ci-run").await;
        let outputs_wanted = self.sync_wanted(ctx, kit_tenant, "build-artifact").await;
        let releases_wanted = self.sync_wanted(ctx, kit_tenant, "release").await;
        if !ci_wanted || !outputs_wanted || !releases_wanted {
            tracing::info!(
                repo = repo_full_path,
                ci_wanted,
                outputs_wanted,
                releases_wanted,
                "studio-artifact-ingest: skipping what a kit that is not installed here claims"
            );
        }
        let reads: Vec<(Option<i64>, u32)> = if !ci_wanted {
            Vec::new()
        } else {
            match driver.list_workflows(&auth, repo_full_path).await {
                Ok(workflows) if !workflows.is_empty() => workflows
                    .iter()
                    .filter(|w| w.state.as_deref().is_none_or(|s| s == "active"))
                    .take(MAX_WORKFLOWS)
                    .map(|w| (Some(w.id), 1))
                    .collect(),
                Ok(_) => vec![(None, MAX_RUN_PAGES)],
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        "studio-artifact-ingest: workflow listing failed — reading runs repository-wide"
                    );
                    vec![(None, MAX_RUN_PAGES)]
                }
            }
        };
        'reads: for (workflow, pages) in reads {
            for page in 1..=pages {
                let batch = match driver
                    .list_workflow_runs(&auth, repo_full_path, workflow, page, PER_PAGE)
                    .await
                {
                    Ok(b) => b,
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            repo = repo_full_path,
                            "studio-artifact-ingest: CI run listing failed — skipping CI runs"
                        );
                        ci_error = Some(format!("{e:#}").chars().take(300).collect());
                        break 'reads;
                    }
                };
                if batch.is_empty() {
                    break;
                }
                runs += batch.len();
                for r in batch {
                    let author = r.actor.clone();
                    let finished = r.status.as_deref() == Some("completed");
                    let (external, attempt, created) = (r.id, r.attempt, r.created_at.clone());
                    let node = gts::workflow_run_node(
                        source_scope,
                        &repo_id,
                        connector_id,
                        repo_full_path,
                        r,
                    );
                    let run_id = node.instance_id.clone();
                    edges.push(gts::artifact_of_edge(&run_id, &repo_id));
                    author_edge(&mut edges, &mut users, &run_id, author.as_deref());
                    nodes.push(node);
                    if finished {
                        finished_runs.push((created, run_id, external, attempt));
                    }
                }
                self.flush_and_report(
                    ctx,
                    progress,
                    &mut nodes,
                    &mut flushed,
                    workspace_id,
                    project_id,
                    "pulling CI runs…",
                    issues,
                    pull_requests,
                    files,
                    comments,
                    commits,
                )
                .await?;
            }
        }
        tracing::info!(
            repo = repo_full_path,
            runs,
            "studio-artifact-ingest: pulled CI runs"
        );

        // What the builds produced: the files CI runs kept, and releases with
        // their attachments -- the Artifacts tab's outputs. Read again every
        // sync, like the runs: an artifact expires and a release gains
        // assets. Only descriptions; the bytes stay with the provider and a
        // download is a link it signs. Best effort, like the runs.
        progress.set("pulling build outputs…");
        let mut outputs = 0usize;
        // Pipelines' manifests (ADR-0048 §4): read after the listing.
        let mut manifests: Vec<RemoteBuildArtifact> = Vec::new();
        'artifacts: for page in 1..=(if outputs_wanted { MAX_OUTPUT_PAGES } else { 0 }) {
            let batch = match driver
                .list_build_artifacts(&auth, repo_full_path, page, PER_PAGE)
                .await
            {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        "studio-artifact-ingest: CI artifact listing failed — skipping them"
                    );
                    break 'artifacts;
                }
            };
            let last = batch.len() < PER_PAGE as usize;
            outputs += batch.len();
            for a in batch {
                // Gitea publishes only through the delivery watcher after it
                // matched the pinned workflow, commit and registry digests.
                if provider != "gitea"
                    && a.name == super::builds::MANIFEST_ARTIFACT
                    && !a.expired
                    && a.run_id.is_some()
                {
                    manifests.push(a.clone());
                }
                let mut summary = None;
                if provider == "gitea"
                    && !a.expired
                    && a.name.starts_with("junit-")
                    && a.run_id.is_some()
                    && a.size_in_bytes
                        .is_some_and(|n| (0..=1_048_576).contains(&n))
                {
                    let read = async {
                        let mut response = driver
                            .download(
                                &download_auth,
                                repo_full_path,
                                DownloadTarget::BuildArtifact(a.id),
                            )
                            .await?
                            .error_for_status()?;
                        let mut data = Vec::new();
                        while let Some(chunk) = response.chunk().await? {
                            anyhow::ensure!(
                                data.len() + chunk.len() <= 1_048_576,
                                "JUnit archive too large"
                            );
                            data.extend_from_slice(&chunk);
                        }
                        super::builds::junit_summary(&data)
                    };
                    summary = tokio::time::timeout(std::time::Duration::from_secs(15), read)
                        .await
                        .ok()
                        .and_then(Result::ok);
                }
                let mut node = gts::build_artifact_node(
                    source_scope,
                    &repo_id,
                    connector_id,
                    repo_full_path,
                    a,
                );
                if let Some(summary) = summary {
                    node.value["junit"] = summary;
                }
                edges.push(gts::artifact_of_edge(&node.instance_id, &repo_id));
                nodes.push(node);
            }
            if last {
                break;
            }
        }
        if let Some(project) = project_id
            && !manifests.is_empty()
        {
            self.record_pipeline_builds(
                ctx,
                driver.as_ref(),
                &download_auth,
                repo_full_path,
                project,
                workspace_id,
                manifests,
            )
            .await;
        }
        'releases: for page in 1..=(if releases_wanted { MAX_OUTPUT_PAGES } else { 0 }) {
            let batch = match driver
                .list_releases(&auth, repo_full_path, page, PER_PAGE)
                .await
            {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        "studio-artifact-ingest: release listing failed — skipping releases"
                    );
                    break 'releases;
                }
            };
            let last = batch.len() < PER_PAGE as usize;
            outputs += batch.len();
            for r in batch {
                let node =
                    gts::release_node(source_scope, &repo_id, connector_id, repo_full_path, r);
                edges.push(gts::artifact_of_edge(&node.instance_id, &repo_id));
                nodes.push(node);
            }
            if last {
                break;
            }
        }
        self.flush_and_report(
            ctx,
            progress,
            &mut nodes,
            &mut flushed,
            workspace_id,
            project_id,
            "pulling build outputs…",
            issues,
            pull_requests,
            files,
            comments,
            commits,
        )
        .await?;
        tracing::info!(
            repo = repo_full_path,
            outputs,
            "studio-artifact-ingest: pulled build outputs"
        );

        // The jobs of the newest completed runs: which part of a run failed,
        // and at which step. A finished attempt's jobs never change, so a run
        // whose attempt already has its jobs is not asked again -- a steady
        // sync asks only for the runs that finished since the last one. Best
        // effort, like the runs.
        if ci_error.is_none() && !finished_runs.is_empty() {
            progress.set("pulling CI jobs…");
            // Only the organization's own host and owner can consume its runner allowance.
            let meter = if provider == "gitea"
                && let (Some(hub), Some(project)) = (&self.reach, project_id)
                && Uuid::parse_str(project).is_ok()
                && let (Ok(spaces), Ok(catalog)) = (
                    hub.get::<dyn studio_kit_ports::git_space::GitSpaceProvider>(),
                    hub.get::<dyn studio_kit_ports::connectors::ConnectionCatalog>(),
                ) {
                let org = self.run_tenant(ctx, Some(project)).await?.tenant();
                if let Some(space) = spaces.space_of(org).await?
                    && repo_full_path
                        .split_once('/')
                        .is_some_and(|(owner, _)| owner.eq_ignore_ascii_case(&space.owner))
                    && let Some(info) = catalog.find(ctx, org, space.connection_id).await
                    && info.provider == provider
                    && info.base_url.trim_end_matches('/') == base_url.trim_end_matches('/')
                {
                    Some((org, studio_kit_ports::metering::Usage::new(hub.clone())))
                } else {
                    None
                }
            } else {
                None
            };
            let known: HashSet<(String, Option<i64>)> = match project_id.or(workspace_id) {
                Some(scope) => self
                    .list_in_scope(ctx, Some("workflow_job"), scope)
                    .await
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|n| {
                        let run = n.value.get("run")?.as_str()?.to_string();
                        Some((
                            run,
                            n.value.get("attempt").and_then(serde_json::Value::as_i64),
                        ))
                    })
                    .collect(),
                None => HashSet::new(),
            };
            finished_runs.sort_by(|a, b| b.0.cmp(&a.0));
            let mut jobs = 0usize;
            for (_, run_node, external, attempt) in finished_runs
                .into_iter()
                .filter(|(_, run, _, attempt)| !known.contains(&(run.clone(), *attempt)))
                .take(MAX_JOB_RUNS)
            {
                let batch = match driver
                    .list_workflow_jobs(&auth, repo_full_path, external)
                    .await
                {
                    Ok(b) => b,
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            repo = repo_full_path,
                            "studio-artifact-ingest: CI job listing failed — skipping CI jobs"
                        );
                        break;
                    }
                };
                if let Some((org, usage)) = &meter {
                    let records = batch
                        .iter()
                        .filter_map(|job| {
                            ci_usage(*org, &base_url, repo_full_path, external, attempt, job)
                        })
                        .collect();
                    usage.record(ctx, records).await?;
                    // Leave the run eligible for a later sync until Gitea reports final times.
                    if batch.iter().any(|j| {
                        j.started_at.is_some()
                            && j.completed_at.is_none()
                            && j.conclusion.as_deref() != Some("skipped")
                    }) {
                        continue;
                    }
                }
                jobs += batch.len();
                for j in batch {
                    let node = gts::workflow_job_node(
                        source_scope,
                        &repo_id,
                        connector_id,
                        repo_full_path,
                        &run_node,
                        attempt,
                        j,
                    );
                    edges.push(gts::artifact_of_edge(&node.instance_id, &repo_id));
                    nodes.push(node);
                }
            }
            tracing::info!(
                repo = repo_full_path,
                jobs,
                "studio-artifact-ingest: pulled CI jobs"
            );
        }

        // Author nodes discovered along the way join the batch, then a final
        // flush stores them plus anything appended since the last page. Node
        // tenant-tagging happens inside `store_node_batch`, so every flushed
        // batch is already scoped (see rest.rs `scope`).
        nodes.extend(
            users
                .into_iter()
                .filter(|(id, _)| !users_stored.contains(id))
                .map(|(_, user)| user),
        );
        if progress.stop_asked() {
            return Ok(stopped_summary(issues, pull_requests, comments, commits));
        }
        progress.set("storing…");
        self.flush_and_report(
            ctx,
            progress,
            &mut nodes,
            &mut flushed,
            workspace_id,
            project_id,
            "storing…",
            issues,
            pull_requests,
            files,
            comments,
            commits,
        )
        .await?;

        // Relations, now that every endpoint node is stored -- the listings'
        // own at their checkpoints, if they had any. Additive: a rejected edge
        // chunk is logged and skipped (its nodes are already stored and the
        // sync still succeeds) rather than failing the whole job.
        for chunk in edges.chunks(EDGE_CHUNK) {
            match self.graph.upsert_edges(ctx, chunk).await {
                Ok(()) => edge_tally.stored += chunk.len(),
                Err(e) => {
                    edge_tally.errors += chunk.len();
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        chunk = chunk.len(),
                        "studio-artifact-ingest: edge chunk upsert failed — skipped"
                    );
                }
            }
        }
        drop(edges);

        // Stamp the sync onto the repository node — same instance id, so this
        // upserts over the record written when the sync started. A reader (the
        // project dashboard) then sees "last synced <when>, <what came in>"
        // instead of having to infer it from the presence of child nodes.
        // Last, after the relations: it also clears the walk's cursor, or --
        // with pull requests still to link or comments still to read -- keeps
        // it, saying the listings are done, so the next attempt does not list
        // again (`listing_cursor`).
        let partial = links.left > 0 || comment_items.left > 0;
        let synced_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        let mut synced = gts::repo_synced_node(
            source_scope,
            connector_id,
            provider,
            repo_full_path,
            &synced_at,
            gts::RepoSyncStats {
                issues,
                pull_requests,
                files,
                comments,
                commits,
                open_review_threads,
                open_document_threads,
                ci_runs: ci_error.is_none().then_some(runs),
                ci_error,
            },
            &threads.waiting,
        );
        super::listing_cursor::put(&mut synced, partial.then_some(&cursor));
        nodes.push(synced);
        self.flush_and_report(
            ctx,
            progress,
            &mut nodes,
            &mut flushed,
            workspace_id,
            project_id,
            "storing…",
            issues,
            pull_requests,
            files,
            comments,
            commits,
        )
        .await?;
        let total_nodes = flushed;
        tracing::info!(
            repo = repo_full_path,
            nodes = total_nodes,
            edges = edge_tally.stored + edge_tally.errors,
            edge_errors = edge_tally.errors,
            node_chunk = NODE_CHUNK,
            edge_chunk = EDGE_CHUNK,
            "studio-artifact-ingest: stored graph (chunked)"
        );

        // Only now, with this attachment fully stored: an older attachment of
        // the same repository is still the better answer until then. Never
        // fails the sync — what is left is found again by the next one.
        progress.set("forgetting older copies…");
        if let Err(e) = self
            .prune_superseded(ctx, workspace_id, project_id, &repo_id, repo_full_path)
            .await
        {
            warn!(
                error = %e,
                repo = repo_full_path,
                "studio-artifact-ingest: could not forget an older attachment of this repository"
            );
        }

        Ok(SyncSummary {
            issues,
            pull_requests,
            files,
            comments,
            commits,
            open_review_threads,
            open_document_threads,
            stored: self.held_of_repo(ctx, &repo_id, repo_full_path).await,
            nodes_written: total_nodes,
            pruned,
            links_done: links.linked,
            links_total: links.total,
            links_left: links.left,
            comment_items_done: comment_items.read,
            comment_items_total: comment_items.total,
            comment_items_left: comment_items.left,
            listings_left: 0,
            rest_left: false,
        })
    }

    /// The nodes the graph holds for one repository ([`SyncSummary::stored`]):
    /// its own node and every node whose `repo` names it, counted by the
    /// store one type at a time. `None` when the store would not count one
    /// of them -- the summary then says nothing rather than a short number.
    async fn held_of_repo(
        &self,
        ctx: &SecurityContext,
        repo_id: &str,
        repo_full_path: &str,
    ) -> Option<usize> {
        let counts = futures_util::future::try_join_all(
            REPO_HELD_TYPES
                .iter()
                .map(|t| self.graph.count_of_repo(ctx, t, repo_id)),
        )
        .await;
        match counts {
            Ok(counts) => {
                let held: u64 = counts.into_iter().sum();
                // The repository node itself, written first by every sync.
                Some(
                    usize::try_from(held)
                        .unwrap_or(usize::MAX)
                        .saturating_add(1),
                )
            }
            Err(e) => {
                warn!(
                    repo = repo_full_path,
                    error = %e,
                    "studio-artifact-ingest: could not count the repository's nodes; the summary leaves them out"
                );
                None
            }
        }
    }

    /// Store what the listings read beyond their nodes -- the authors not
    /// stored yet, then the edges gathered so far -- and then `repo_node`,
    /// which carries the walk's cursor (`listing_cursor`): in that order, so
    /// the cursor never says more than the graph holds. Drains `edges`;
    /// returns how many author nodes it stored. A rejected edge chunk is
    /// logged and counted, as at the end of a sync.
    #[allow(clippy::too_many_arguments)]
    async fn checkpoint(
        &self,
        ctx: &SecurityContext,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        users: &HashMap<String, GtsNode>,
        users_stored: &mut HashSet<String>,
        edges: &mut Vec<GtsEdge>,
        tally: &mut EdgeTally,
        repo_node: GtsNode,
        repo_full_path: &str,
    ) -> anyhow::Result<usize> {
        let mut authors: Vec<GtsNode> = users
            .iter()
            .filter(|(id, _)| !users_stored.contains(*id))
            .map(|(_, user)| user.clone())
            .collect();
        self.store_node_batch(ctx, &mut authors, workspace_id, project_id)
            .await?;
        users_stored.extend(authors.iter().map(|u| u.instance_id.clone()));
        for chunk in edges.chunks(EDGE_CHUNK) {
            match self.graph.upsert_edges(ctx, chunk).await {
                Ok(()) => tally.stored += chunk.len(),
                Err(e) => {
                    tally.errors += chunk.len();
                    tracing::warn!(
                        error = %e,
                        repo = repo_full_path,
                        chunk = chunk.len(),
                        "studio-artifact-ingest: edge chunk upsert failed — skipped"
                    );
                }
            }
        }
        edges.clear();
        self.store_node_batch(ctx, &mut [repo_node], workspace_id, project_id)
            .await?;
        Ok(authors.len())
    }

    /// Clone (or update) the repository on a blocking thread, then walk it.
    async fn clone_files(
        &self,
        driver: &Arc<dyn GitHostDriver>,
        work_root: PathBuf,
        connector_id: &str,
        repo_full_path: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<(PathBuf, git_checkout::Walk, Option<String>)> {
        let clone_url = driver.clone_url(base_url, repo_full_path)?;
        let (username, password) = driver.clone_credentials(token);
        let username = username.to_string();
        let password = password.to_string();
        let connector_id = connector_id.to_string();
        let repo = repo_full_path.to_string();

        tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let res = git_checkout::clone_or_update(
                &work_root,
                &connector_id,
                &repo,
                &clone_url,
                &username,
                &password,
                None,
            )?;
            let walked = git_checkout::walk(&res.dir, &synced_text)?;
            Ok((res.dir, walked, res.commit))
        })
        .await
        .map_err(|e| anyhow!("clone task did not finish: {e}"))?
    }

    /// The studio-session checkout for this repo, if it exists on disk:
    /// `{workspaces_root}/{workspace_id}/{repo_dir}`. This is the same working
    /// copy the IDE bind-mounts — reading it means one shared clone. Returns
    /// `None` when nothing names a workspace, no root is configured, the path is
    /// unsafe, or the checkout has not been materialized yet (IDE not opened).
    fn shared_checkout_dir(
        &self,
        workspace_id: Option<&str>,
        repo_dir: Option<&str>,
    ) -> Option<PathBuf> {
        let path = self.project_checkout_path(workspace_id?, repo_dir?)?;
        path.is_dir().then_some(path)
    }

    /// Where the one checkout of a project's source lives, whether or not it
    /// is on disk yet: `{workspaces_root}/{project}/{dir}` (`port::ProjectCheckout`).
    /// `project` may be a workspace id for a workspace-level checkout. `None`
    /// without a root, or for a name that would leave it.
    pub(super) fn project_checkout_path(&self, project: &str, dir: &str) -> Option<PathBuf> {
        let root = self.workspaces_root.as_ref()?;
        checkout_path(root, project, dir)
    }

    /// The sync's legacy own clone of a repository, when there is one on disk.
    fn legacy_clone_dir(&self, secret_ref: &str, repo_full_path: &str) -> Option<PathBuf> {
        let dir = self
            .work_root
            .as_ref()?
            .join(git_checkout::checkout_key(secret_ref, repo_full_path));
        dir.join(".git").is_dir().then_some(dir)
    }

    /// The project's source `repo_full_path`, as its config names it, read
    /// as `ctx`. `None` when there is no account management here, the config
    /// cannot be read, or the repository is none of the project's.
    async fn project_source(
        &self,
        ctx: &SecurityContext,
        project: &str,
        repo_full_path: &str,
    ) -> Option<studio_kit_ports::sources::ProjectSource> {
        let project = Uuid::parse_str(project.trim()).ok()?;
        let am = self.account_management()?;
        let wanted = repo_full_path.trim().trim_matches('/');
        studio_kit_ports::sources::read(am.as_ref(), ctx, project)
            .await?
            .into_iter()
            .find(|s| s.full_path.trim().eq_ignore_ascii_case(wanted))
    }

    /// account-management, through the hub this gear was given.
    /// A project's sources with their connections, as the core resolves them
    /// (`studio_kit_ports::sources::SourceConnections`).
    pub(crate) fn source_connections(
        &self,
    ) -> Option<Arc<dyn studio_kit_ports::sources::SourceConnections>> {
        self.kits
            .as_ref()?
            .get::<dyn studio_kit_ports::sources::SourceConnections>()
            .ok()
    }

    fn account_management(
        &self,
    ) -> Option<Arc<dyn account_management_sdk::AccountManagementClient>> {
        self.kits
            .as_ref()?
            .get::<dyn account_management_sdk::AccountManagementClient>()
            .ok()
    }

    /// Clone a project's source into its one checkout (`dir`), then walk it.
    async fn clone_project_files(
        &self,
        driver: &Arc<dyn GitHostDriver>,
        dir: PathBuf,
        repo_full_path: &str,
        base_url: &str,
        token: &str,
        branch: Option<String>,
    ) -> anyhow::Result<(PathBuf, git_checkout::Walk, Option<String>)> {
        let clone_url = driver.clone_url(base_url, repo_full_path)?;
        let (username, password) = driver.clone_credentials(token);
        let username = username.to_string();
        let password = password.to_string();
        let depth = checkout_depth();
        tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let res = git_checkout::clone_project_checkout(
                &dir,
                &clone_url,
                &username,
                &password,
                branch.as_deref(),
                depth,
            )?;
            let walked = git_checkout::walk(&res.dir, &synced_text)?;
            Ok((res.dir, walked, res.commit))
        })
        .await
        .map_err(|e| anyhow!("clone task did not finish: {e}"))?
    }

    /// Re-sync: pull the shared checkout up to the remote
    /// (`git_checkout::update_shared_checkout`, a fast-forward only when nothing would
    /// be lost), then read it. A failed fetch -- no network, no credential --
    /// reads the checkout as it stands and says so, which is no worse than
    /// before.
    ///
    /// `source` is the project and the source's clone URL: a branch found gone
    /// is recorded as the source's clone status, and a fetch that finds it
    /// again forgets that.
    async fn walk_shared_checkout(
        &self,
        dir: PathBuf,
        username: String,
        password: String,
        source: Option<(Uuid, String)>,
    ) -> anyhow::Result<(PathBuf, git_checkout::Walk, Option<String>)> {
        use super::port::{CloneCause, CloneChannel, CloneFailure, CloneOutcome, clone_order};
        // `None` when the fetch failed for another reason: it says nothing
        // about the branch, so nothing is recorded or forgotten.
        let (read, branch, order) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let branch = match git_checkout::update_shared_checkout(&dir, &username, &password) {
                Ok(git_checkout::CheckoutUpdate::Advanced { from, to }) => {
                    tracing::info!(
                        dir = %dir.display(), %from, %to,
                        "studio-artifact-ingest: pulled the shared checkout up to the remote"
                    );
                    Some(None)
                }
                Ok(git_checkout::CheckoutUpdate::Kept { reason }) => {
                    tracing::warn!(
                        dir = %dir.display(), %reason,
                        "studio-artifact-ingest: shared checkout not updated — reading it as it stands"
                    );
                    Some(None)
                }
                Ok(git_checkout::CheckoutUpdate::Current) => Some(None),
                Ok(git_checkout::CheckoutUpdate::BranchGone { branch }) => {
                    tracing::warn!(
                        dir = %dir.display(), %branch,
                        "studio-artifact-ingest: the shared checkout's branch is gone from the remote — reading it as it stands"
                    );
                    Some(Some(branch))
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e, dir = %dir.display(),
                        "studio-artifact-ingest: could not fetch the shared checkout's branch — reading it as it stands"
                    );
                    None
                }
            };
            // When the fetch learnt it, not when the store gets to it (#1070
            // review): a newer outcome recorded meanwhile -- an IDE launch, a
            // desktop fetch -- must not be overwritten by this one's.
            let order = clone_order();
            let commit = git_checkout::head_commit(&dir);
            let walked = git_checkout::walk(&dir, &synced_text)?;
            Ok(((dir, walked, commit), branch, order))
        })
        .await
        .map_err(|e| anyhow!("workspace read did not finish: {e}"))??;
        if let (Some(outcomes), Some((project, url)), Some(gone)) =
            (&self.clone_outcomes, source, branch)
        {
            let noted = match gone {
                Some(branch) => {
                    let failure = CloneFailure::new(CloneCause::BranchNotFound).with_detail(branch);
                    let failed = CloneOutcome::failed(CloneChannel::Sync, failure);
                    outcomes
                        .record(project, &url, CloneOutcome { order, ..failed })
                        .await
                }
                None => {
                    outcomes
                        .clear_failure(project, &url, CloneChannel::Sync, order)
                        .await
                }
            };
            if let Err(e) = noted {
                tracing::warn!(%project, error = %format!("{e:#}"), "studio-artifact-ingest: the source's clone status was not recorded");
            }
        }
        Ok(read)
    }

    /// Walk an existing checkout on a blocking thread (no clone), reading text
    /// content, and capture its HEAD commit.
    async fn walk_checkout(
        &self,
        dir: PathBuf,
    ) -> anyhow::Result<(PathBuf, git_checkout::Walk, Option<String>)> {
        self.walk_checkout_reading(dir, None).await
    }

    /// [`Self::walk_checkout`], reading the text of the `wanted` paths only
    /// when given: the rest are listed by path, and never loaded.
    async fn walk_checkout_reading(
        &self,
        dir: PathBuf,
        wanted: Option<BTreeSet<String>>,
    ) -> anyhow::Result<(PathBuf, git_checkout::Walk, Option<String>)> {
        tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let commit = git_checkout::head_commit(&dir);
            let read = |path: &str| wanted.as_ref().is_none_or(|w| w.contains(path));
            let walked = git_checkout::walk(&dir, &read)?;
            Ok((dir, walked, commit))
        })
        .await
        .map_err(|e| anyhow!("workspace read did not finish: {e}"))?
    }

    /// The content nodes earlier syncs stored beside this repository's files,
    /// named by the files that still say they have one.
    ///
    /// Read from the index (one query), and empty once a sync has rewritten
    /// every file: a file node written since carries no `has_text`. When no
    /// stored repository has any left, this and its call can go.
    async fn legacy_contents(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        repo_id: &str,
    ) -> Vec<GtsNode> {
        match self
            .graph
            .list_in_scope(ctx, Some(gts::FILE_TYPE), scope)
            .await
        {
            Ok(files) => {
                let ours: Vec<GtsNode> = files
                    .into_iter()
                    .filter(|n| {
                        n.value.get("repo").and_then(serde_json::Value::as_str) == Some(repo_id)
                    })
                    .collect();
                gone_contents(&ours)
            }
            Err(e) => {
                warn!(error = %e, "studio-artifact-ingest: could not read the stored files; their excerpts stay for the next sync");
                Vec::new()
            }
        }
    }

    /// Forget the files the graph holds for this repository that a complete
    /// listing no longer has: their document bindings, then their content
    /// nodes, then their own. Returns how many files were forgotten.
    ///
    /// Best-effort, like every other phase after the issues and pull requests:
    /// a failure is a warning and forgets nothing more, and the next sync
    /// computes the same set again and retries.
    ///
    /// Bindings go first. A binding whose node is gone cannot be found again —
    /// the stale set is read from the graph, and a forgotten node is no longer
    /// in it — so if the documents gear refuses, the nodes are kept for the
    /// next sync to try both. The reverse failure is harmless: a node whose
    /// bindings are already gone is simply forgotten on the next attempt.
    ///
    /// It reads the repository's stored files ([`GraphStore::list_of_repo`]):
    /// one query when the artifacts are domain objects; the whole file
    /// projection on graph-storage, which cannot filter on payload fields
    /// (see [`GraphStore::list`]), paid once per sync, after the file flush
    /// has already dropped the cached projection.
    async fn prune_gone_files(
        &self,
        ctx: &SecurityContext,
        repo_id: &str,
        listed: Option<&HashSet<String>>,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        repo_full_path: &str,
    ) -> usize {
        // `gone_files` would answer "nothing" for a partial listing anyway;
        // asking here first saves the projection read that answer needs.
        if listed.is_none() {
            info!(
                repo = repo_full_path,
                "studio-artifact-ingest: file listing incomplete; nothing forgotten this sync"
            );
            return 0;
        }
        let stored = match self.graph.list_of_repo(ctx, gts::FILE_TYPE, repo_id).await {
            Ok(nodes) => nodes,
            Err(e) => {
                warn!(
                    error = %e,
                    repo = repo_full_path,
                    "studio-artifact-ingest: could not read the stored files; nothing forgotten this sync"
                );
                return 0;
            }
        };
        let gone: Vec<GtsNode> = gone_files(&stored, repo_id, listed)
            .into_iter()
            .cloned()
            .collect();
        if gone.is_empty() {
            return 0;
        }

        let mut bindings = 0usize;
        if let (Some(classifier), Some(workspace)) = (
            self.classifier.as_ref(),
            workspace_id.and_then(|w| Uuid::parse_str(w).ok()),
        ) {
            let project = project_id.and_then(|p| Uuid::parse_str(p).ok());
            let node_ids = gone.iter().map(|n| n.instance_id.clone()).collect();
            match classifier
                .forget_ingested(ctx, workspace, project, node_ids)
                .await
            {
                Ok(n) => bindings = n,
                Err(e) => {
                    warn!(
                        error = %e,
                        repo = repo_full_path,
                        gone = gone.len(),
                        "studio-artifact-ingest: could not forget the bindings of deleted files; \
                         their nodes are kept for the next sync"
                    );
                    return 0;
                }
            }
        }

        // The verdicts on those files, before the files: they are found by
        // the file's id, so a failure here keeps the files for the next sync
        // to find them again by. Left behind, they kept counting in the
        // projects table's `open_findings` for a document the Specs list no
        // longer shows (studio-web#706).
        if let Err(e) = self
            .forget_findings_on(ctx, project_id.or(workspace_id), &gone)
            .await
        {
            warn!(
                error = %e,
                repo = repo_full_path,
                gone = gone.len(),
                bindings,
                "studio-artifact-ingest: could not forget the verdicts on deleted files; \
                 the files are kept for the next sync"
            );
            return 0;
        }

        // Content first, and a failure here keeps the files. The other order
        // could strand it: a retired file is gone from every listing, so no
        // later sync would find it gone again and come back for its content,
        // which would stay searchable and point at nothing.
        let contents = gone_contents(&gone);
        if let Err(e) = self.graph.delete_nodes(ctx, &contents).await {
            warn!(
                error = %e,
                repo = repo_full_path,
                gone = gone.len(),
                bindings,
                "studio-artifact-ingest: could not forget the content of deleted files; \
                 the files are kept for the next sync"
            );
            return 0;
        }

        match self.graph.delete_nodes(ctx, &gone).await {
            Ok(pruned) => {
                info!(
                    repo = repo_full_path,
                    pruned,
                    bindings,
                    "studio-artifact-ingest: forgot files the repository no longer has"
                );
                pruned
            }
            Err(e) => {
                warn!(
                    error = %e,
                    repo = repo_full_path,
                    gone = gone.len(),
                    bindings,
                    "studio-artifact-ingest: could not forget deleted files; the next sync retries"
                );
                0
            }
        }
    }

    /// Forget every repository the attachment scope holds that is not in
    /// `keep`, with everything synced from it.
    ///
    /// The graph keys a repository by attachment scope, connection and path
    /// (see [`gts::repo_node`]), and a sync only ever adds. So detaching a
    /// repository, or attaching the same one again through another connection,
    /// used to leave the old node set standing beside the new one — and every
    /// file of it showing on the Specs screen once per attachment it ever had.
    /// `keep` is what the project has attached now; anything else in its scope
    /// was attached once and is not any more.
    pub async fn prune_detached(
        &self,
        ctx: &SecurityContext,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        keep: &[KeptRepo],
    ) -> anyhow::Result<PruneSummary> {
        let scope = project_id.or(workspace_id).unwrap_or("unscoped");
        let kept: HashSet<String> = keep
            .iter()
            .map(|k| gts::repo_node(scope, &k.connector_id, "", &k.repo_full_path).instance_id)
            .collect();
        self.prune_repos(ctx, workspace_id, project_id, |repo| {
            !kept.contains(&repo.instance_id)
        })
        .await
    }

    /// Forget one repository of a project, by its path, through whichever
    /// connection it was synced: the second half of detaching a source
    /// (`artifact.source_detach`). The path is matched without regard to case,
    /// as providers treat it.
    pub async fn prune_repository(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<PruneSummary> {
        self.prune_repos(ctx, None, Some(project_id), |repo| {
            repo.value
                .get("full_path")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|p| p.eq_ignore_ascii_case(repo_full_path))
        })
        .await
    }

    /// Hand the documents gear the bindings to move after this repository's
    /// files got new ids (see [`DocumentClassifier::adopt_ingested`]).
    ///
    /// Live are the files of every repository the scope has, except older
    /// attachments of this one, which the end of the sync forgets, and this
    /// repository's stored files, which this walk replaces. A path that a
    /// live file of another repository also has is left out: a binding knows
    /// its path but not its repository, so it could belong to either.
    ///
    /// Best-effort, like the prunes: a failure is logged and the next sync
    /// tries again.
    #[allow(clippy::too_many_arguments)]
    async fn adopt_moved_bindings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        repo_id: &str,
        repo_full_path: &str,
        connector_id: &str,
        file_paths: &HashSet<String>,
    ) {
        let (Some(classifier), Some(workspace)) = (
            self.classifier.as_ref(),
            workspace_id.and_then(|w| Uuid::parse_str(w).ok()),
        ) else {
            return;
        };
        if file_paths.is_empty() {
            return;
        }
        let scope = project_id.or(workspace_id).unwrap_or("unscoped");
        let read = async {
            let repos = self
                .graph
                .list_in_scope(ctx, Some(gts::REPO_TYPE), scope)
                .await?;
            let files = self.graph.files_in_scope(ctx, scope).await?;
            anyhow::Ok((repos, files))
        };
        let (repos, files) = match read.await {
            Ok(v) => v,
            Err(e) => {
                warn!(
                    error = %e,
                    repo = repo_full_path,
                    "studio-artifact-ingest: could not read the scope's files; bindings stay where they are this sync"
                );
                return;
            }
        };
        let (alive, by_path) = adoption_inputs(
            &repos,
            &files,
            repo_id,
            repo_full_path,
            file_paths.iter().map(|path| {
                (
                    path.clone(),
                    gts::file_instance_id(scope, connector_id, repo_full_path, path),
                )
            }),
        );
        let project = project_id.and_then(|p| Uuid::parse_str(p).ok());
        match classifier
            .adopt_ingested(ctx, workspace, project, alive, by_path)
            .await
        {
            Ok(0) => {}
            Ok(moved) => info!(
                repo = repo_full_path,
                moved, "studio-artifact-ingest: bindings moved onto the files' new ids"
            ),
            Err(e) => warn!(
                error = %e,
                repo = repo_full_path,
                "studio-artifact-ingest: could not move bindings onto the files' new ids; the next sync retries"
            ),
        }
    }

    /// After a sync of `repo_full_path`: forget the same repository as it was
    /// synced in this scope through any OTHER connection.
    ///
    /// That is always an older attachment of the one just synced — a project
    /// holds a repository once — so it goes without waiting for anybody to
    /// ask, and a re-attached repository stops listing its files twice.
    async fn prune_superseded(
        &self,
        ctx: &SecurityContext,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        current_repo_id: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<PruneSummary> {
        self.prune_repos(ctx, workspace_id, project_id, |repo| {
            repo.instance_id != current_repo_id
                && repo
                    .value
                    .get("full_path")
                    .and_then(serde_json::Value::as_str)
                    == Some(repo_full_path)
        })
        .await
    }

    /// Forget the repository nodes of one attachment scope that `stale`
    /// picks, everything synced from them, and the bindings of their files.
    ///
    /// In `prune_gone_files`' order and for its reasons: bindings first, then
    /// the verdicts on the files, then file content, then the children, and the repository node last — each
    /// step is found again from the one after it, so a failure part-way leaves
    /// something the next prune still finds rather than an orphan nothing does.
    /// `delete_nodes` retires rather than deletes, so attaching the repository
    /// again later syncs over the same keys.
    async fn prune_repos(
        &self,
        ctx: &SecurityContext,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        stale: impl Fn(&GtsNode) -> bool,
    ) -> anyhow::Result<PruneSummary> {
        // `/reconcile` and `artifact.source_detach` come here with the
        // caller's (or the run's) context: the repository is forgotten where
        // a sync of it wrote, the project's organization.
        let org_ctx = self.org_ctx(ctx, project_id.or(workspace_id)).await?;
        let ctx = &org_ctx;
        let listed = self.graph.list(ctx, Some(gts::REPO_TYPE)).await?;
        let repos: Vec<GtsNode> = listed
            .iter()
            .filter(|n| in_attachment(&n.value, workspace_id, project_id) && stale(n))
            .cloned()
            .collect();
        if repos.is_empty() {
            return Ok(PruneSummary::default());
        }
        let doomed: HashSet<&str> = repos.iter().map(|n| n.instance_id.as_str()).collect();

        let mut files: Vec<GtsNode> = Vec::new();
        let mut others: Vec<GtsNode> = Vec::new();
        for type_id in [
            gts::FILE_TYPE,
            gts::ISSUE_TYPE,
            gts::PULL_REQUEST_TYPE,
            gts::COMMENT_TYPE,
            gts::COMMIT_TYPE,
            gts::WORKFLOW_RUN_TYPE,
        ] {
            for node in self.graph.list(ctx, Some(type_id)).await?.iter() {
                let repo = node.value.get("repo").and_then(serde_json::Value::as_str);
                if repo.is_some_and(|r| doomed.contains(r))
                    && in_attachment(&node.value, workspace_id, project_id)
                {
                    if type_id == gts::FILE_TYPE {
                        files.push(node.clone());
                    } else {
                        others.push(node.clone());
                    }
                }
            }
        }

        let mut bindings = 0;
        if let (Some(classifier), Some(workspace)) = (
            self.classifier.as_ref(),
            workspace_id.and_then(|w| Uuid::parse_str(w).ok()),
        ) && !files.is_empty()
        {
            let project = project_id.and_then(|p| Uuid::parse_str(p).ok());
            let node_ids = files.iter().map(|n| n.instance_id.clone()).collect();
            bindings = classifier
                .forget_ingested(ctx, workspace, project, node_ids)
                .await?;
        }
        self.forget_findings_on(ctx, project_id.or(workspace_id), &files)
            .await?;
        self.graph.delete_nodes(ctx, &gone_contents(&files)).await?;
        let mut nodes = self.graph.delete_nodes(ctx, &files).await?;
        nodes += self.graph.delete_nodes(ctx, &others).await?;
        let repos = self.graph.delete_nodes(ctx, &repos).await?;
        info!(
            repos,
            nodes,
            bindings,
            workspace_id,
            project_id,
            "studio-artifact-ingest: forgot repositories no longer attached"
        );
        Ok(PruneSummary {
            repos,
            nodes,
            bindings,
        })
    }

    /// Forget the `spec_finding` verdicts recorded on `documents` in `scope`.
    ///
    /// A verdict is about one document (its `subject`), and nothing else
    /// retires it: a document that leaves keeps its verdicts in the graph,
    /// where the projects table's `open_findings` still counts them and the
    /// Specs list, which has no row for them, does not (studio-web#706).
    ///
    /// One indexed read of the scope's verdicts, then the ones whose subject
    /// is among `documents`. A sync with no scope stamps none on its nodes and
    /// cannot be told apart from another one's, so nothing is forgotten.
    async fn forget_findings_on(
        &self,
        ctx: &SecurityContext,
        scope: Option<&str>,
        documents: &[GtsNode],
    ) -> anyhow::Result<usize> {
        let subjects: Vec<String> = documents.iter().map(|n| n.instance_id.clone()).collect();
        match scope {
            Some(scope) => self.forget_findings(ctx, scope, &subjects).await,
            None => Ok(0),
        }
    }

    /// Forget the verdicts in this sync's scope whose document no longer
    /// exists: verdicts did not go with their document until studio-web#706,
    /// so a project synced before that still has them, counted in the
    /// projects table's `open_findings` and listed nowhere.
    ///
    /// A verdict is about a file node or about `studio-doc:<id>`. A file
    /// verdict is gone when no file node in the WORKSPACE has its id — the
    /// whole workspace rather than the project, so a verdict is never judged
    /// against fewer files than could hold its document. A Studio verdict is
    /// gone when the documents gear says the document is not there; without
    /// that gear, or without a workspace to ask it about, those are left alone.
    /// A subject that is neither is not ours to judge and stays.
    async fn sweep_orphan_verdicts(
        &self,
        ctx: &SecurityContext,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
    ) -> anyhow::Result<usize> {
        let Some(scope) = project_id.or(workspace_id) else {
            return Ok(0);
        };
        let verdicts = self
            .graph
            .list_in_scope(ctx, Some("spec_finding"), scope)
            .await?;
        if verdicts.is_empty() {
            return Ok(0);
        }
        let subject_of = |n: &GtsNode| -> Option<String> {
            n.value
                .get("subject")
                .and_then(serde_json::Value::as_str)
                .map(|s| s.trim().to_owned())
        };

        let files: HashSet<String> = self
            .graph
            .files_in_scope(ctx, workspace_id.unwrap_or(scope))
            .await?
            .into_iter()
            .map(|f| f.node_id)
            .collect();

        // The Studio documents these verdicts name, and which of them exist.
        let authored: Vec<Uuid> = verdicts
            .iter()
            .filter_map(subject_of)
            .filter_map(|s| Uuid::parse_str(s.strip_prefix("studio-doc:")?).ok())
            .collect();
        let existing: Option<HashSet<Uuid>> = match (
            self.classifier.as_ref(),
            workspace_id.and_then(|w| Uuid::parse_str(w).ok()),
        ) {
            (Some(classifier), Some(workspace)) if !authored.is_empty() => Some(
                classifier
                    .existing_documents(ctx, workspace, authored)
                    .await?,
            ),
            _ => None,
        };

        let doomed: Vec<GtsNode> = verdicts
            .into_iter()
            .filter(|n| {
                let Some(subject) = subject_of(n) else {
                    return false;
                };
                match subject.strip_prefix("studio-doc:") {
                    Some(id) => match (&existing, Uuid::parse_str(id)) {
                        (Some(existing), Ok(id)) => !existing.contains(&id),
                        _ => false,
                    },
                    // A file verdict: its node is gone. A subject that is not
                    // a node id of ours at all would read as gone too, which
                    // is why only file-shaped subjects are judged: the
                    // detectors only ever record on file nodes.
                    None => Uuid::parse_str(&subject).is_ok() && !files.contains(&subject),
                }
            })
            .collect();
        if doomed.is_empty() {
            return Ok(0);
        }
        self.graph.delete_nodes(ctx, &doomed).await
    }

    /// Forget every verdict whose `subject` is one of `subjects`, in `scope`.
    /// Returns how many went. Idempotent, as `delete_nodes` is.
    pub async fn forget_findings(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        subjects: &[String],
    ) -> anyhow::Result<usize> {
        if subjects.is_empty() {
            return Ok(0);
        }
        let org_ctx = self.org_ctx(ctx, Some(scope)).await?;
        let ctx = &org_ctx;
        let wanted: HashSet<&str> = subjects.iter().map(|s| s.trim()).collect();
        let doomed: Vec<GtsNode> = self
            .graph
            .list_in_scope(ctx, Some("spec_finding"), scope)
            .await?
            .into_iter()
            .filter(|n| {
                n.value
                    .get("subject")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|s| wanted.contains(s.trim()))
            })
            .collect();
        if doomed.is_empty() {
            return Ok(0);
        }
        self.graph.delete_nodes(ctx, &doomed).await
    }

    /// Tag a batch of freshly-built nodes with their tenant scope and upsert
    /// them to the graph in bounded chunks. The graph embeds each node itself
    /// from the payload paths its type declares. Factored out of the final flush so a sync can store
    /// its objects batch-by-batch as it pulls them, not only at the end.
    async fn store_node_batch(
        &self,
        ctx: &SecurityContext,
        batch: &mut [GtsNode],
        workspace_id: Option<&str>,
        project_id: Option<&str>,
    ) -> anyhow::Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        if workspace_id.is_some() || project_id.is_some() {
            for n in batch.iter_mut() {
                stamp_scope(&mut n.value, workspace_id, project_id);
            }
        }
        for chunk in batch.chunks(NODE_CHUNK) {
            self.graph.upsert_nodes(ctx, chunk).await?;
        }
        Ok(())
    }

    /// Flush the nodes not stored yet to the graph, then report progress on the task: the phase line plus the
    /// running counts, including how many nodes are now stored. This is what
    /// makes a sync's objects appear in the graph — and its counts tick up —
    /// while it is still running, instead of only when it finishes.
    ///
    /// It empties `nodes` and adds them to `flushed`. Emptying is the point as
    /// much as storing: a node that is in the graph has no reason to stay in
    /// this process, and keeping every one until the sync ended held a whole
    /// repository -- its files' text included -- in memory at once
    /// (studio-web#561).
    #[allow(clippy::too_many_arguments)]
    async fn flush_and_report(
        &self,
        ctx: &SecurityContext,
        progress: &SyncReporter,
        nodes: &mut Vec<GtsNode>,
        flushed: &mut usize,
        workspace_id: Option<&str>,
        project_id: Option<&str>,
        phase: &str,
        issues: usize,
        pull_requests: usize,
        files: usize,
        comments: usize,
        commits: usize,
    ) -> anyhow::Result<()> {
        if !nodes.is_empty() {
            self.store_node_batch(ctx, nodes, workspace_id, project_id)
                .await?;
            *flushed += nodes.len();
            nodes.clear();
            // Give the memory back, not only the elements: after a file walk
            // the capacity is a chunk's worth, and after nothing it is less.
            nodes.shrink_to(NODE_CHUNK);
        }
        progress.set_with(
            phase,
            SyncSummary {
                issues,
                pull_requests,
                files,
                comments,
                commits,
                // Not a running count — see the field. The final result
                // carries it; a mid-sync tick has nothing new to say about it.
                open_review_threads: None,
                open_document_threads: None,
                nodes_written: *flushed,
                // The link counts tick in their own phase (`pr_links`); the
                // final result carries them.
                ..Default::default()
            }
            .as_detail(),
        );
        Ok(())
    }

    /// Text files (path + content) from the studio-session checkout of one repo,
    /// for a gear that analyses the actual repository (`port::RepoFileReader`;
    /// there is no REST route to it: the caller has decided who may read it).
    /// Empty when the checkout has not been materialized yet (the IDE has not
    /// cloned it).
    pub async fn read_repo_files(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        Ok(text_only(
            self.read_repo_listing(workspace_id, repo_dir).await?,
        ))
    }

    /// Every file of that checkout, with the text of the ones
    /// [`Self::read_repo_files`] reads.
    pub async fn read_repo_listing(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        let Some(dir) = self.shared_checkout_dir(Some(workspace_id), Some(repo_dir)) else {
            return Ok(Vec::new());
        };
        let (_dir, walked, _commit) = self.walk_checkout(dir).await?;
        Ok(walked.files.into_iter().map(|f| (f.path, f.text)).collect())
    }

    /// Every text file of the clone a sync of `repo_full_path` through
    /// `secret_ref` left under `work_root`, as `(path, text)`. Read as it
    /// stands — no fetch: the sync keeps it current, and a detector asked
    /// about a document wants the text the Specs screen was built from.
    pub async fn read_synced_clone(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        Ok(text_only(
            self.read_synced_clone_listing(secret_ref, repo_full_path)
                .await?,
        ))
    }

    /// Every file of that clone, with the text of the ones
    /// [`Self::read_synced_clone`] reads.
    pub async fn read_synced_clone_listing(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        let Some(root) = self.work_root.as_ref() else {
            return Ok(Vec::new());
        };
        let dir = root.join(git_checkout::checkout_key(secret_ref, repo_full_path));
        if !dir.join(".git").is_dir() {
            return Ok(Vec::new());
        }
        let (_dir, walked, _commit) = self.walk_checkout(dir).await?;
        Ok(walked.files.into_iter().map(|f| (f.path, f.text)).collect())
    }

    /// The nodes of one type set that name `scope` as their workspace or
    /// project — from the index when the tenant has one.
    pub async fn list_in_scope(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        scope: &str,
    ) -> anyhow::Result<Vec<GtsNode>> {
        let ctx = &self.read_ctx(ctx, Some(scope)).await;
        self.graph.list_in_scope(ctx, type_filter, scope).await
    }

    /// One page of a project's activity feed (`GET /activity`): its first
    /// `limit` findings and comments after `after`, and what those comments
    /// are on. What the comments are on is best-effort, as it always was:
    /// losing it leaves comments reading by number.
    pub async fn feed_page(
        &self,
        ctx: &SecurityContext,
        project: &str,
        after: Option<&super::activity::FeedKey>,
        limit: usize,
    ) -> anyhow::Result<(super::graph::FeedPage, super::graph::FeedTargets)> {
        let ctx = &self.read_ctx(ctx, Some(project)).await;
        let page = self.graph.feed_page(ctx, project, after, limit).await?;
        let targets = match self.graph.feed_targets(ctx, project, &page.comments).await {
            Ok(targets) => targets,
            Err(e) => {
                warn!(error = %format!("{e:#}"), "studio-artifact-ingest: what the activity page's comments are on could not be read");
                super::graph::FeedTargets::default()
            }
        };
        Ok((page, targets))
    }

    /// The pull requests of `scope` that may be open, read in the
    /// organization they live in ([`GraphStore::open_pulls_in_scope`]).
    pub async fn open_pulls_in_scope(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<GtsNode>> {
        let ctx = &self.read_ctx(ctx, Some(scope)).await;
        self.graph.open_pulls_in_scope(ctx, scope).await
    }

    /// A window of movement per repository of `scope`
    /// (`/source-activity`), counted where the store can count it.
    pub async fn repo_activity(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        now: i64,
        days: usize,
    ) -> anyhow::Result<std::collections::BTreeMap<String, super::activity::RepoActivity>> {
        let ctx = &self.read_ctx(ctx, Some(scope)).await;
        self.graph.repo_activity(ctx, scope, now, days).await
    }

    /// One page of the listing, as `/nodes` asks for it.
    pub async fn page_nodes(
        &self,
        ctx: &SecurityContext,
        query: &super::graph::NodePageQuery<'_>,
    ) -> anyhow::Result<super::graph::NodePage> {
        let ctx = &self.read_ctx(ctx, query.scope).await;
        self.graph.page(ctx, query).await
    }

    /// Every node of `type_filter` in `scope` (the whole tenant without
    /// one), unpaged: what a listing narrows by owner before it pages, when
    /// the caller may read only some of it.
    pub async fn nodes_of(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        scope: Option<&str>,
    ) -> anyhow::Result<Vec<GtsNode>> {
        match scope {
            Some(scope) => self.list_in_scope(ctx, type_filter, scope).await,
            None => Ok(self.graph.list(ctx, type_filter).await?.as_ref().clone()),
        }
    }

    /// Read the relations between ingested nodes back for the portal
    /// (authored_by / modifies / artifact_of / contains) as endpoint id pairs.
    ///
    /// With `scope`, the relations of its organization's model, where the
    /// scope's nodes are: the same tenant `list_in_scope` reads.
    pub async fn list_relations(
        &self,
        ctx: &SecurityContext,
        scope: Option<&str>,
    ) -> anyhow::Result<Vec<super::graph::GtsEdgeView>> {
        let ctx = &self.read_ctx(ctx, scope).await;
        self.graph.list_relations(ctx).await
    }

    /// [`Self::list_relations`] of `scope` narrowed to the relations whose
    /// both ends are among `ids`, the scope's node instance ids: read from
    /// those nodes' edges where the store can, not the organization's.
    pub async fn list_relations_among(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        ids: &std::collections::HashSet<String>,
    ) -> anyhow::Result<Vec<super::graph::GtsEdgeView>> {
        let ctx = &self.read_ctx(ctx, Some(scope)).await;
        self.graph.list_relations_among(ctx, ids).await
    }

    /// Search the artifact graph. The graph-storage store runs hybrid
    /// retrieval — it embeds the query with the same provider that embedded
    /// the nodes and fuses the vector and lexical arms; the in-memory fallback
    /// matches text.
    /// Each hit that names its repository node (`repo`, an id) also carries
    /// the repository's name, `repository` (`owner/name`, the node's
    /// `full_path`), so a reader with checkouts opens the file in the right
    /// one instead of looking for the path in every checkout.
    pub async fn search(
        &self,
        ctx: &SecurityContext,
        text: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<GtsNode>> {
        let mut hits = self.graph.search(ctx, text, limit).await?;
        if hits.iter().any(|n| {
            n.value
                .get("repo")
                .is_some_and(serde_json::Value::is_string)
        }) {
            // The repository nodes are few, and the listing is cached.
            match self.graph.list(ctx, Some(super::gts::REPO_TYPE)).await {
                Ok(repos) => name_repositories(&mut hits, &repos),
                Err(error) => {
                    tracing::warn!("artifact search: repository names not read: {error:#}");
                }
            }
        }
        Ok(hits)
    }

    /// Register a user-uploaded or Studio-generated project artifact after its
    /// bytes have been finalized by file-storage. Graph Storage receives only
    /// normalized metadata and the durable object reference.
    pub async fn upsert_project_artifact(
        &self,
        ctx: &SecurityContext,
        artifact: ProjectArtifact<'_>,
    ) -> anyhow::Result<String> {
        use super::gts;
        let org_ctx = self.org_ctx(ctx, Some(artifact.project_id)).await?;
        let ctx = &org_ctx;
        let node = gts::project_artifact_file_node(
            artifact.organization_id,
            artifact.workspace_id,
            artifact.project_id,
            artifact.origin,
            artifact.path,
            artifact.size,
            artifact.object_ref,
        );
        let id = node.instance_id.clone();
        self.graph
            .upsert_nodes(ctx, std::slice::from_ref(&node))
            .await?;
        Ok(id)
    }

    /// Persist spec-quality detector results the portal has parsed: one finding
    /// node per (detector, document) plus its `finding_on` edge, and the derived
    /// document↔document relations (`duplicates`, `traces_to`). Idempotent —
    /// re-running a detector upserts the same instances. Returns (nodes, edges).
    pub async fn upsert_quality(
        &self,
        ctx: &SecurityContext,
        findings: &[QualityFinding],
        duplicates: &[QualityLink],
        traces: &[QualityLink],
        workspace_id: Option<&str>,
        project_id: Option<&str>,
    ) -> anyhow::Result<(usize, usize)> {
        use super::gts;
        let org_ctx = self.org_ctx(ctx, project_id.or(workspace_id)).await?;
        let ctx = &org_ctx;
        let mut nodes: Vec<GtsNode> = Vec::new();
        let mut edges: Vec<GtsEdge> = Vec::new();

        // One instant for the whole batch: four detectors reporting on the
        // same document in one run did so together, and stamping each as it is
        // built would scatter them across a few milliseconds for no reason.
        let recorded_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        for f in findings {
            if f.detector.trim().is_empty() || f.subject.trim().is_empty() {
                continue;
            }
            let mut node = gts::spec_finding_node(
                f.detector.trim(),
                f.subject.trim(),
                f.path.as_deref(),
                f.severity.as_deref(),
                f.summary.as_deref(),
                f.score,
                f.details.clone(),
                &recorded_at,
            );
            // Scope the finding to the same tenants as the document it is about,
            // so it survives the graph's `scope` filter instead of vanishing.
            if let Some(obj) = node.value.as_object_mut() {
                if let Some(ws) = workspace_id {
                    obj.insert(
                        "workspace_id".to_string(),
                        serde_json::Value::String(ws.to_string()),
                    );
                }
                if let Some(pr) = project_id {
                    obj.insert(
                        "project_id".to_string(),
                        serde_json::Value::String(pr.to_string()),
                    );
                }
            }
            let finding_id = node.instance_id.clone();
            nodes.push(node);
            // A document written in Studio (`studio-doc:<id>`) lives in the
            // documents gear, not in this graph, so there is no node for the
            // edge to reach; the finding's `subject` is what finds it again.
            if !f.subject.trim().starts_with("studio-doc:") {
                edges.push(gts::finding_on_edge(&finding_id, f.subject.trim()));
            }
        }
        for d in duplicates {
            let (a, b) = (d.from.trim(), d.to.trim());
            if a.is_empty() || b.is_empty() || a == b {
                continue;
            }
            edges.push(gts::duplicates_edge(a, b));
        }
        for t in traces {
            let (from, to) = (t.from.trim(), t.to.trim());
            if from.is_empty() || to.is_empty() || from == to {
                continue;
            }
            edges.push(gts::traces_to_edge(from, to));
        }

        if !nodes.is_empty() {
            self.graph.upsert_nodes(ctx, &nodes).await?;
        }
        if !edges.is_empty() {
            self.graph.upsert_edges(ctx, &edges).await?;
        }
        Ok((nodes.len(), edges.len()))
    }

    /// Record a member's decision on one mapping (`cpt-studio-fr-mapping-decisions`):
    /// a `mapping_decision` node scoped like the document it is about, and a
    /// `decision_on` edge to that document when it is a repository file.
    ///
    /// Deciding the same (document, section, capability, gear) again replaces
    /// the decision. The instance id is returned.
    /// Record one report of a build the IDE ran (ADR-0045 phase 2) in
    /// `project`'s graph: its start, or its end over its start. The caller
    /// has checked that `ctx` reaches the project.
    /// Record the builds pipelines published, one per run that uploaded a
    /// `studio-build` artifact and has no record yet. Best effort: a manifest
    /// that cannot be read is logged and skipped, and tried again next sync.
    #[allow(clippy::too_many_arguments)]
    async fn record_pipeline_builds(
        &self,
        ctx: &SecurityContext,
        driver: &dyn GitHostDriver,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        project_id: &str,
        workspace_id: Option<&str>,
        manifests: Vec<RemoteBuildArtifact>,
    ) {
        use super::{builds, gts};
        let known: HashSet<String> = match self
            .graph
            .list_in_scope(ctx, Some(gts::BUILD_TYPE), project_id)
            .await
        {
            Ok(nodes) => nodes.into_iter().map(|n| n.instance_id).collect(),
            Err(e) => {
                warn!(error = %e, "studio-artifact-ingest: builds unreadable — pipeline manifests skipped");
                return;
            }
        };
        for a in manifests {
            let Some(run) = a.run_id else { continue };
            if known.contains(&gts::build_instance_id(
                project_id,
                &builds::ci_build_id(run),
            )) {
                continue;
            }
            // Through the driver rather than its signed link: a GitLab that
            // serves artifacts itself gives no link, only the bytes.
            let read = async {
                let res = driver
                    .download(auth, repo_full_path, DownloadTarget::BuildArtifact(a.id))
                    .await?;
                if res
                    .content_length()
                    .is_some_and(|n| n > builds::MAX_MANIFEST_BYTES as u64)
                {
                    anyhow::bail!("the artifact is larger than a manifest");
                }
                let bytes = res.bytes().await?;
                if bytes.len() > builds::MAX_MANIFEST_BYTES {
                    anyhow::bail!("the artifact is larger than a manifest");
                }
                builds::manifest_from_zip(&bytes)
            };
            let read = tokio::time::timeout(std::time::Duration::from_secs(30), read);
            let text = match read
                .await
                .unwrap_or_else(|_| Err(anyhow!("the manifest took longer than 30 s")))
            {
                Ok(t) => t,
                Err(e) => {
                    warn!(error = %e, run, repo = repo_full_path, "studio-artifact-ingest: a pipeline's manifest could not be read");
                    continue;
                }
            };
            let report = match builds::manifest_report(
                &text,
                run,
                a.sha.as_deref(),
                a.branch.as_deref(),
                repo_full_path,
            ) {
                Ok(r) => r,
                Err(e) => {
                    warn!(error = ?e, run, "studio-artifact-ingest: a pipeline's manifest is not one");
                    continue;
                }
            };
            if let Err(e) = self
                .record_build(ctx, project_id, workspace_id, &report)
                .await
            {
                warn!(error = ?e, run, "studio-artifact-ingest: a pipeline's build could not be recorded");
                continue;
            }
            // Its images become the project's image records too (ADR-0062 §4),
            // on the core's proof of the project's organization.
            let within = match self.run_tenant(ctx, Some(project_id)).await {
                Ok(within) => within,
                Err(e) => {
                    warn!(error = %format!("{e:#}"), run, "studio-artifact-ingest: a pipeline's images are not recorded");
                    continue;
                }
            };
            studio_kit_ports::builds::record_published(studio_kit_ports::builds::Published {
                project_id,
                build_id: &report.build_id,
                commit: report.commit.as_deref(),
                description_revision: report.description_revision,
                lock_hash: report.lock_hash.as_deref(),
                images: &report.images,
                chart_ref: report.chart_ref.as_deref(),
                chart_version: report.chart_version.as_deref(),
                pushed_by: "ci",
                within: &within,
            })
            .await;
        }
    }

    pub async fn record_build(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        workspace_id: Option<&str>,
        report: &super::builds::BuildReport,
    ) -> Result<GtsNode, super::builds::BuildRefusal> {
        use super::{builds, gts};
        let id = builds::checked_id(report)?;
        // Recorded by the caller (`recorded_by`), kept in the project's
        // organization: what `OrgBuilds` reads.
        let org_ctx = self.org_ctx(ctx, Some(project_id)).await?;
        let ctx = &org_ctx;
        let instance = gts::build_instance_id(project_id, &id);
        // The project's builds, not the tenant's graph: one indexed read.
        let earlier = self
            .graph
            .list_in_scope(ctx, Some(gts::BUILD_TYPE), project_id)
            .await?
            .into_iter()
            .find(|n| n.instance_id == instance);
        let value = builds::record(
            report,
            project_id,
            workspace_id,
            &ctx.subject_id().to_string(),
            time::OffsetDateTime::now_utc(),
            earlier.as_ref().map(|n| &n.value),
        )?;
        let node = gts::build_node(project_id, &id, value);
        self.graph
            .upsert_nodes(ctx, std::slice::from_ref(&node))
            .await?;
        Ok(node)
    }

    /// Build in CI (ADR-0045 phase 3): start the project's build workflow --
    /// or the one `req` names -- through the connection of the project's
    /// repository it is in, on `req`'s ref or that repository's branch.
    /// Only a connection the project's organization owns is used. Returns
    /// the repository, workflow and ref it was started on.
    pub async fn dispatch_build(
        &self,
        ctx: &SecurityContext,
        am: &dyn account_management_sdk::AccountManagementClient,
        project: Uuid,
        req: &super::builds::BuildDispatch,
    ) -> Result<(String, String, String), super::builds::BuildRefusal> {
        use super::builds::{self, BuildRefusal};
        let config = studio_kit_ports::sources::read_config(am, ctx, project)
            .await
            .ok_or_else(|| BuildRefusal::NotFound(format!("project {project} is not found")))?;
        let setting = studio_kit_ports::sources::build_workflow(&config);
        let pick = |given: &Option<String>, set: Option<&str>| {
            given
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(set)
                .map(str::to_owned)
        };
        let repo = pick(&req.repo, setting.as_ref().map(|s| s.repo.as_str()));
        let workflow = pick(&req.workflow, setting.as_ref().map(|s| s.workflow.as_str()));
        let (Some(repo), Some(workflow)) = (repo, workflow) else {
            return Err(BuildRefusal::Invalid(
                "the project names no build workflow: pick the workflow that builds the product \
                 on its Builds tab"
                    .into(),
            ));
        };
        let workflow = builds::workflow_file(&workflow)?;
        let git_ref = builds::checked_ref(req.git_ref.as_deref())?;
        let source = studio_kit_ports::sources::parse(&config)
            .into_iter()
            .find(|s| s.full_path.eq_ignore_ascii_case(repo.trim()))
            .ok_or_else(|| {
                BuildRefusal::NotFound(format!("{repo} is not one of the project's repositories"))
            })?;
        let service = self
            .connectors
            .as_ref()
            .and_then(super::hosts::Connectors::get)
            .ok_or_else(|| BuildRefusal::Internal(anyhow::anyhow!("no connector service")))?;
        service
            .ensure_owned(ctx, project, project, source.connection_id, "github")
            .await
            .map_err(BuildRefusal::NotOwned)?;
        let repository = super::hosts::Repository::open(
            &service,
            ctx,
            project,
            source.connection_id,
            "github",
            &source.full_path,
            source.branch.as_deref(),
        )
        .await
        .map_err(|e| BuildRefusal::Provider(format!("{e:#}")))?;
        let started_on = repository
            .dispatch_workflow(&workflow, git_ref.as_deref())
            .await
            .map_err(|e| BuildRefusal::Provider(format!("{e:#}")))?;
        Ok((source.full_path, workflow, started_on))
    }

    /// What a project's builds produced -- CI artifacts and releases -- as
    /// the last sync kept them, unsorted.
    pub async fn list_outputs(
        &self,
        ctx: &SecurityContext,
        project: &str,
    ) -> anyhow::Result<Vec<super::outputs::Output>> {
        use super::outputs::{OutputKind, output_of};
        let mut outputs = Vec::new();
        for kind in [OutputKind::BuildArtifact, OutputKind::Release] {
            for node in self.list_in_scope(ctx, Some(kind.leaf()), project).await? {
                outputs.extend(output_of(kind, &node.instance_id, &node.value));
            }
        }
        Ok(outputs)
    }

    /// A provider-signed link that downloads one of the project's outputs
    /// (or one asset of a release), asked for through the connection of the
    /// project repository it came from -- only one the project's organization
    /// owns, as for Build in CI. The link lives about a minute; nothing is
    /// downloaded here.
    ///
    /// A provider that serves the file itself gives no such link (a GitLab
    /// with its artifacts on local storage): the answer is then Studio's own
    /// route, `…/outputs/{output_id}/content`, which streams the file through
    /// the same connection ([`Self::output_download`]).
    pub async fn output_download_link(
        &self,
        ctx: &SecurityContext,
        am: &dyn account_management_sdk::AccountManagementClient,
        project: Uuid,
        output_id: &str,
        asset: Option<&str>,
    ) -> Result<String, super::builds::BuildRefusal> {
        use super::builds::BuildRefusal;
        let (repository, target) = self
            .output_repository(ctx, am, project, output_id, asset)
            .await?;
        match repository.download_link(target).await {
            Ok(url) => Ok(url),
            Err(e)
                if e.downcast_ref::<studio_kit_ports::git_host::DownloadNeedsProxy>()
                    .is_some() =>
            {
                let mut url = format!(
                    "/cf/studio-artifact-ingest/v1/outputs/{}/content?project_id={project}",
                    query_value(output_id)
                );
                if let Some(asset) = asset.map(str::trim).filter(|a| !a.is_empty()) {
                    url.push_str("&asset_id=");
                    url.push_str(&query_value(asset));
                }
                Ok(url)
            }
            Err(e) => Err(BuildRefusal::Provider(format!("{e:#}"))),
        }
    }

    /// One output's bytes, fetched through the connection of the project
    /// repository it came from, for Studio to stream on: what a member gets
    /// where the provider signs no link. The same checks as
    /// [`Self::output_download_link`].
    pub async fn output_download(
        &self,
        ctx: &SecurityContext,
        am: &dyn account_management_sdk::AccountManagementClient,
        project: Uuid,
        output_id: &str,
        asset: Option<&str>,
    ) -> Result<reqwest::Response, super::builds::BuildRefusal> {
        let (repository, target) = self
            .output_repository(ctx, am, project, output_id, asset)
            .await?;
        repository
            .download(target)
            .await
            .map_err(|e| super::builds::BuildRefusal::Provider(format!("{e:#}")))
    }

    /// The repository an output came from, opened through its project
    /// source's connection (only one the project's organization owns), and
    /// what in it to download.
    async fn output_repository(
        &self,
        ctx: &SecurityContext,
        am: &dyn account_management_sdk::AccountManagementClient,
        project: Uuid,
        output_id: &str,
        asset: Option<&str>,
    ) -> Result<
        (
            super::hosts::Repository,
            studio_kit_ports::git_host::DownloadTarget,
        ),
        super::builds::BuildRefusal,
    > {
        use super::builds::BuildRefusal;
        let output = self
            .list_outputs(ctx, &project.to_string())
            .await?
            .into_iter()
            .find(|o| o.id == output_id)
            .ok_or_else(|| {
                BuildRefusal::NotFound(format!("output {output_id} is not in project {project}"))
            })?;
        super::download_gate::check(self.reach.as_ref(), ctx, project, output_id, asset).await?;
        let (repo, target) = super::outputs::download_target(&output, asset)
            .map_err(|why| BuildRefusal::Invalid(why.to_string()))?;
        let config = studio_kit_ports::sources::read_config(am, ctx, project)
            .await
            .ok_or_else(|| BuildRefusal::NotFound(format!("project {project} is not found")))?;
        let source = studio_kit_ports::sources::parse(&config)
            .into_iter()
            .find(|s| s.full_path.eq_ignore_ascii_case(repo.trim()))
            .ok_or_else(|| {
                BuildRefusal::NotFound(format!(
                    "{repo} is no longer one of the project's repositories"
                ))
            })?;
        let service = self
            .connectors
            .as_ref()
            .and_then(super::hosts::Connectors::get)
            .ok_or_else(|| BuildRefusal::Internal(anyhow::anyhow!("no connector service")))?;
        service
            .ensure_owned(ctx, project, project, source.connection_id, "github")
            .await
            .map_err(BuildRefusal::NotOwned)?;
        let repository = super::hosts::Repository::open(
            &service,
            ctx,
            project,
            source.connection_id,
            "github",
            &source.full_path,
            None,
        )
        .await
        .map_err(|e| BuildRefusal::Provider(format!("{e:#}")))?;
        Ok((repository, target))
    }

    pub async fn record_mapping_decision(
        &self,
        ctx: &SecurityContext,
        decision: &MappingDecision,
    ) -> anyhow::Result<GtsNode> {
        use super::gts;
        let scope = decision
            .project_id
            .as_deref()
            .unwrap_or(decision.workspace_id.as_str());
        let org_ctx = self.org_ctx(ctx, Some(scope)).await?;
        let ctx = &org_ctx;
        let id = gts::mapping_decision_instance_id(
            &decision.document,
            &decision.section,
            &decision.capability,
            &decision.gear,
        );
        let decided_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        let mut value = serde_json::json!({
            "title": format!("{} → {}: {}", decision.capability, decision.gear, decision.decision),
            "document": decision.document,
            "document_revision": decision.document_revision,
            "section": decision.section,
            "capability": decision.capability,
            "gear": decision.gear,
            "gear_version": decision.gear_version,
            "step": decision.step,
            "decision": decision.decision,
            "decided_by": ctx.subject_id().to_string(),
            "decided_at": decided_at,
            "workspace_id": decision.workspace_id,
        });
        if let (Some(obj), Some(project)) = (value.as_object_mut(), &decision.project_id) {
            obj.insert(
                "project_id".to_string(),
                serde_json::Value::String(project.clone()),
            );
        }
        let node = GtsNode {
            type_id: gts::MAPPING_DECISION_TYPE,
            instance_id: id.clone(),
            value,
        };
        self.graph
            .upsert_nodes(ctx, std::slice::from_ref(&node))
            .await?;
        if let Some(node_id) = &decision.document_node {
            self.graph
                .upsert_edges(ctx, &[gts::decision_on_edge(&id, node_id)])
                .await?;
        }
        Ok(node)
    }

    /// The mapping decisions recorded in a workspace or project.
    pub async fn list_mapping_decisions(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<GtsNode>> {
        self.list_in_scope(ctx, Some("mapping_decision"), scope)
            .await
    }
}

/// What the portfolio counts, answered without a page to count.
///
/// The listing endpoint gives the same number as `total`. Here it is one
/// `COUNT` against the artifact index, or — for a tenant the index has not
/// been filled for yet — one projection read, shared with every other caller
/// through the per-tenant cache.
#[async_trait::async_trait]
impl super::port::ArtifactCounter for IngestService {
    async fn count_nodes(
        &self,
        ctx: &SecurityContext,
        type_leaf: &str,
        scope: &str,
    ) -> anyhow::Result<u32> {
        // The store's own count, through the same scope rule the listing
        // applies: two spellings of "in this scope" is how a count and a list
        // start disagreeing about the same project.
        let ctx = &self.read_ctx(ctx, Some(scope)).await;
        let n = self
            .graph
            .count_in_scope(ctx, Some(type_leaf), scope)
            .await?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    async fn count_nodes_in_projects(
        &self,
        ctx: &SecurityContext,
        type_leaf: &str,
        projects: &[String],
    ) -> HashMap<String, u32> {
        let mut out = HashMap::new();
        for (ctx, projects) in self.read_groups(ctx, projects).await {
            match self
                .graph
                .count_in_projects(&ctx, Some(type_leaf), &projects)
                .await
            {
                Ok(counts) => out.extend(
                    counts
                        .into_iter()
                        .map(|(p, n)| (p, u32::try_from(n).unwrap_or(u32::MAX))),
                ),
                Err(e) => {
                    warn!(error = %format!("{e:#}"), "studio-artifact-ingest: the projects' counts could not be read");
                }
            }
        }
        out
    }
}

/// A project's work, from the same scoped reads: one indexed query per kind.
#[async_trait::async_trait]
impl super::port::ProjectWork for IngestService {
    async fn project_work(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<super::port::WorkItem>> {
        // Three independent queries: asked together, the read waits for the
        // slowest rather than for the sum. Kept in this order, issues and pull
        // requests before commits.
        let (issues, pulls, commits) = tokio::try_join!(
            self.list_in_scope(ctx, Some("issue"), scope),
            self.list_in_scope(ctx, Some("pull_request"), scope),
            self.list_in_scope(ctx, Some("commit"), scope),
        )?;
        let mut out = Vec::with_capacity(issues.len() + pulls.len() + commits.len());
        for (kind, nodes) in [
            ("issue", issues),
            ("pull_request", pulls),
            ("commit", commits),
        ] {
            out.extend(nodes.iter().map(|node| work_item(kind, &node.value)));
        }
        Ok(out)
    }
}

/// One issue, pull request or commit payload as a [`super::port::WorkItem`].
/// Every field is read defensively: a payload from an older sync may lack any
/// of them.
fn work_item(kind: &str, v: &serde_json::Value) -> super::port::WorkItem {
    let text = |key: &str| {
        v.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    super::port::WorkItem {
        kind: kind.to_string(),
        number: v.get("number").and_then(serde_json::Value::as_i64),
        title: text("title").unwrap_or_default(),
        text: text(if kind == "commit" { "message" } else { "body" }).unwrap_or_default(),
        url: text("url"),
        state: text("state"),
        merged: v
            .get("merged")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        sha: text("short_sha"),
    }
}

/// A project's row, folded from the same scoped reads the Sources table and
/// the Activity feed make — one indexed query each.
#[async_trait::async_trait]
impl super::port::ProjectSignalSource for IngestService {
    async fn project_signals(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        days: usize,
    ) -> anyhow::Result<super::port::ProjectSignals> {
        let entries = |nodes: Vec<GtsNode>| -> Vec<(String, serde_json::Value)> {
            nodes
                .into_iter()
                .map(|n| (n.instance_id, n.value))
                .collect()
        };
        let values = |nodes: Vec<GtsNode>| -> Vec<serde_json::Value> {
            nodes.into_iter().map(|n| n.value).collect()
        };
        // Four independent queries, asked together.
        let (findings, comments, pulls, repos) = tokio::try_join!(
            self.list_in_scope(ctx, Some("spec_finding"), scope),
            self.list_in_scope(ctx, Some("comment"), scope),
            self.list_in_scope(ctx, Some("pull_request"), scope),
            self.list_in_scope(ctx, Some("repo"), scope),
        )?;
        let findings = entries(findings);
        let comments = entries(comments);
        let pulls = values(pulls);
        let repos = values(repos);
        Ok(super::activity::project_signals(
            &findings,
            &comments,
            &pulls,
            &repos,
            now_ms(),
            days,
        ))
    }

    async fn project_signals_in(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
        days: usize,
    ) -> HashMap<String, super::port::ProjectSignals> {
        // One instant for every row of the table.
        let now = now_ms();
        // What the fold reads, once for every project of an organization (in
        // practice one: a workspace's projects): only what it uses where the
        // store can narrow (the window's pull requests from a day before
        // its first, so the fold, not the store, draws the line).
        let first_day = (now.div_euclid(super::activity::DAY_MS) + 1)
            .saturating_sub(i64::try_from(days).unwrap_or(i64::MAX));
        let since = super::activity::date_of_day(first_day - 1);
        let (mut findings, mut comments, mut pulls, mut repos) = (
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        );
        let mut known: HashMap<String, bool> = HashMap::new();
        for (ctx, group) in self.read_groups(ctx, projects).await {
            match self.graph.row_inputs_in(&ctx, &group, &since).await {
                Ok(read) => {
                    if let Some(with_pulls) = &read.pulls_known {
                        known.extend(group.iter().map(|p| (p.clone(), with_pulls.contains(p))));
                    }
                    findings.extend(read.findings);
                    comments.extend(read.comments);
                    pulls.extend(read.pulls);
                    repos.extend(read.repos);
                }
                Err(e) => {
                    warn!(error = %format!("{e:#}"), "studio-artifact-ingest: the projects' signals could not be read");
                }
            }
        }
        let entries = |nodes: Option<Vec<GtsNode>>| -> Vec<(String, serde_json::Value)> {
            nodes
                .unwrap_or_default()
                .into_iter()
                .map(|n| (n.instance_id, n.value))
                .collect()
        };
        let values = |nodes: Option<Vec<GtsNode>>| -> Vec<serde_json::Value> {
            nodes
                .unwrap_or_default()
                .into_iter()
                .map(|n| n.value)
                .collect()
        };
        projects
            .iter()
            .map(|p| {
                let mut signals = super::activity::project_signals(
                    &entries(findings.get(p).cloned()),
                    &entries(comments.get(p).cloned()),
                    &values(pulls.get(p).cloned()),
                    &values(repos.get(p).cloned()),
                    now,
                    days,
                );
                // Read narrowed, the pull requests are the window's and the
                // open ones; whether there are any at all is the store's.
                if let Some(any) = known.get(p) {
                    signals.pulls_known = *any;
                }
                (p.clone(), signals)
            })
            .collect()
    }
}

/// Now, in epoch milliseconds.
fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
    )
    .unwrap_or(0)
}

/// The files, offered to the gear that decides what each one is.
///
/// A project's builds by id: one indexed read of its builds.
#[async_trait::async_trait]
impl super::port::BuildRecords for IngestService {
    async fn build(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        build_id: &str,
    ) -> anyhow::Result<Option<super::port::BuildRecord>> {
        let instance = super::gts::build_instance_id(project_id, build_id);
        Ok(self
            .list_in_scope(ctx, Some(super::gts::BUILD_TYPE), project_id)
            .await?
            .into_iter()
            .find(|n| n.instance_id == instance)
            .map(|n| super::port::BuildRecord::of(&n.value)))
    }

    async fn builds(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<super::port::BuildRecord>> {
        let mut nodes: Vec<serde_json::Value> = self
            .list_in_scope(ctx, Some(super::gts::BUILD_TYPE), project_id)
            .await?
            .into_iter()
            .map(|n| n.value)
            .filter(|v| v.get("action").and_then(|a| a.as_str()) != Some("run"))
            .collect();
        nodes.sort_by_key(|v| std::cmp::Reverse(build_time(v)));
        Ok(nodes
            .iter()
            .take(limit)
            .map(super::port::BuildRecord::of)
            .collect())
    }

    async fn record(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        o: &super::port::BuildOutcome,
    ) -> anyhow::Result<()> {
        let report = super::builds::BuildReport {
            build_id: o.build_id.clone(),
            r#where: o.r#where.clone().unwrap_or_else(|| "studio".into()),
            action: Some("build".into()),
            status: o.status.clone(),
            product: o.product.clone(),
            profile: o.profile.clone(),
            repository: o.repository.clone(),
            commit: o.commit.clone(),
            branch: None,
            lock_hash: o.lock_hash.clone(),
            started_at: None,
            finished_at: None,
            failure: o.failure.clone(),
            failure_step: o.failure_step.clone(),
            step: o.step.clone(),
            outputs: o.images.iter().map(|(_, i)| i.clone()).collect(),
            images: o.images.clone(),
            chart_ref: o.chart_ref.clone(),
            chart_version: o.chart_version.clone(),
            charts: o.charts.clone(),
            description_revision: o.description_revision,
            place: o.place.clone(),
        };
        self.record_build(ctx, project_id, None, &report)
            .await
            .map(|_| ())
            .map_err(|e| anyhow!("the build could not be recorded: {e:?}"))
    }
}

/// When a build node last moved, RFC 3339 (which sorts as text): its end,
/// else its start, else nothing, which sorts last.
fn build_time(v: &serde_json::Value) -> String {
    ["finished_at", "started_at", "updated_at"]
        .iter()
        .find_map(|k| v.get(*k).and_then(|t| t.as_str()))
        .unwrap_or_default()
        .to_owned()
}

/// The same store read and the same scope rule as the count beside it — the
/// index's columns when the tenant has them, `node_in_scope` otherwise.
#[async_trait::async_trait]
impl super::port::DeliveryEvidence for IngestService {
    async fn ci_runs(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<super::port::CiRun>> {
        Ok(self
            .list_in_scope(ctx, Some("workflow_run"), scope)
            .await?
            .into_iter()
            .filter_map(|n| super::ci_runs::run_of(&n.instance_id, &n.value))
            .collect())
    }

    async fn pulls_waiting_on_review(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<u32> {
        let pulls: Vec<(String, serde_json::Value)> = self
            .list_in_scope(ctx, Some("pull_request"), scope)
            .await?
            .into_iter()
            .map(|n| (n.instance_id, n.value))
            .collect();
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let waiting = super::pull_request_waits::waiting_pulls(&pulls, now)
            .into_iter()
            .filter(|w| {
                matches!(
                    w.verdict.waiting,
                    super::pull_request_waits::Waiting::Review
                )
            })
            .count();
        Ok(u32::try_from(waiting).unwrap_or(u32::MAX))
    }
}

#[async_trait::async_trait]
impl super::port::OpenPullRequests for IngestService {
    async fn open_pulls(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<super::port::OpenPull>> {
        let pulls = self.list_in_scope(ctx, Some("pull_request"), scope).await?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        Ok(open_pulls_of(pulls, now))
    }

    async fn open_pulls_in(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
    ) -> Vec<super::port::OpenPull> {
        let mut by_project = HashMap::new();
        for (ctx, group) in self.read_groups(ctx, projects).await {
            match self.graph.open_pulls_in_projects(&ctx, &group).await {
                Ok(found) => by_project.extend(found),
                Err(e) => {
                    warn!(error = %format!("{e:#}"), "studio-artifact-ingest: the projects' pull requests could not be read");
                }
            }
        }
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        projects
            .iter()
            .flat_map(|p| open_pulls_of(by_project.remove(p).unwrap_or_default(), now))
            .collect()
    }
}

/// The pull requests among `nodes` that are open, with who each waits on.
fn open_pulls_of(nodes: Vec<GtsNode>, now: i64) -> Vec<super::port::OpenPull> {
    let pulls: Vec<(String, serde_json::Value)> = nodes
        .into_iter()
        .map(|n| (n.instance_id, n.value))
        .collect();
    super::pull_request_waits::waiting_pulls(&pulls, now)
        .into_iter()
        .map(|w| {
            let mut reviewers = w.facts.requested_reviewers.clone();
            for r in w.facts.reviews.iter().flatten() {
                if !reviewers.contains(&r.login) {
                    reviewers.push(r.login.clone());
                }
            }
            super::port::OpenPull {
                id: w.id,
                number: w.number,
                title: w.title,
                url: w.url,
                project_id: w.project_id,
                author: w.facts.author,
                waiting: w.verdict.waiting.as_str().to_owned(),
                waiting_on: w.verdict.on,
                reviewers,
                days_open: w.days_open,
                days_since_update: w.days_since_update,
            }
        })
        .collect()
}

#[async_trait::async_trait]
impl super::port::ArtifactFiles for IngestService {
    async fn list_files(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<super::port::IngestedFile>> {
        let ctx = &self.read_ctx(ctx, Some(scope)).await;
        self.graph.files_in_scope(ctx, scope).await
    }

    async fn repos_of_files(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        node_ids: &[String],
    ) -> anyhow::Result<HashMap<String, String>> {
        let ctx = &self.read_ctx(ctx, Some(scope)).await;
        self.graph.repos_of_files(ctx, scope, node_ids).await
    }

    async fn reviews(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        dismissed: &std::collections::BTreeSet<String>,
    ) -> anyhow::Result<HashMap<String, super::port::ReviewSummary>> {
        let findings: Vec<(String, serde_json::Value)> = self
            .list_in_scope(ctx, Some("spec_finding"), scope)
            .await?
            .into_iter()
            .map(|n| (n.instance_id, n.value))
            .collect();
        Ok(super::activity::review_by_subject_except(
            &findings, dismissed,
        ))
    }

    async fn repo_paths(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<HashMap<String, String>> {
        Ok(self
            .list_in_scope(ctx, Some("repo"), scope)
            .await?
            .into_iter()
            .filter_map(|n| {
                let path = n.value.get("full_path")?.as_str()?.to_owned();
                Some((n.instance_id, path))
            })
            .collect())
    }

    async fn open_pull_files(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<super::port::OpenPullFiles>> {
        let pulls = self.list_in_scope(ctx, Some("pull_request"), scope).await?;
        let open: HashMap<String, (String, i64)> = pulls
            .into_iter()
            .filter(|n| {
                n.value
                    .get("state")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|s| s.eq_ignore_ascii_case("open"))
            })
            .filter_map(|n| {
                let repo = n.value.get("repo")?.as_str()?.to_owned();
                let number = n.value.get("number")?.as_i64()?;
                Some((n.instance_id, (repo, number)))
            })
            .collect();
        if open.is_empty() {
            return Ok(Vec::new());
        }
        let repos = super::port::ArtifactFiles::repo_paths(self, ctx, scope).await?;
        let paths: HashMap<String, String> = self
            .graph
            .files_in_scope(ctx, scope)
            .await?
            .into_iter()
            .map(|f| (f.node_id, f.path))
            .collect();
        // The tenant's relations, narrowed here: a background derivation
        // reads this, never a request.
        let mut changed: HashMap<&str, Vec<String>> = HashMap::new();
        for edge in self.graph.list_relations(ctx).await? {
            if edge.type_id != gts::REL_MODIFIES || !open.contains_key(&edge.from) {
                continue;
            }
            if let (Some((id, _)), Some(path)) =
                (open.get_key_value(&edge.from), paths.get(&edge.to))
            {
                changed.entry(id.as_str()).or_default().push(path.clone());
            }
        }
        let mut out: Vec<super::port::OpenPullFiles> = open
            .iter()
            .filter_map(|(id, (repo, number))| {
                Some(super::port::OpenPullFiles {
                    repo: repos.get(repo)?.clone(),
                    number: *number,
                    paths: changed.remove(id.as_str()).unwrap_or_default(),
                })
            })
            .collect();
        out.sort_by(|a, b| a.repo.cmp(&b.repo).then(a.number.cmp(&b.number)));
        Ok(out)
    }
}

/// Whether a clone volume can be written: a probe file is created and
/// removed. `Some(why)` when it cannot. A claim the pod's fsGroup did not
/// reach mounts `root:root 755`, and every clone into it then fails with
/// "Permission denied" (#854) — found here, at startup, not at each sync.
pub fn writable(dir: &std::path::Path) -> Option<String> {
    let probe = dir.join(".studio-write-probe");
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            None
        }
        Err(e) => Some(format!(
            "the clone volume {} cannot be written: {e}",
            dir.display()
        )),
    }
}

/// The checkout, offered to whoever owns the documents in it.
///
/// A thin forward to the inherent method the REST route already uses: the
/// contract exists so another gear can ask without going out through HTTP and
/// back, not because the reading itself is different.
#[async_trait::async_trait]
impl super::port::RepoFileReader for IngestService {
    async fn clone_failure(&self, secret_ref: &str, repo_full_path: &str) -> Option<String> {
        self.clone_failure_of(secret_ref, repo_full_path)
    }

    async fn read_repo_files(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        IngestService::read_repo_files(self, workspace_id, repo_dir).await
    }

    async fn checkout_revision(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> Option<super::port::GitRevision> {
        let dir = self.shared_checkout_dir(Some(workspace_id), Some(repo_dir))?;
        revision_of(dir).await
    }

    async fn synced_clone_revision(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
    ) -> Option<super::port::GitRevision> {
        let dir = self
            .work_root
            .as_ref()?
            .join(git_checkout::checkout_key(secret_ref, repo_full_path));
        if !dir.join(".git").is_dir() {
            return None;
        }
        revision_of(dir).await
    }

    async fn read_synced_clone(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        IngestService::read_synced_clone(self, secret_ref, repo_full_path).await
    }

    async fn checkout_history(
        &self,
        workspace_id: &str,
        repo_dir: &str,
        max: usize,
    ) -> anyhow::Result<Option<super::port::CheckoutHistory>> {
        let Some(dir) = self.shared_checkout_dir(Some(workspace_id), Some(repo_dir)) else {
            return Ok(None);
        };
        history_of(dir, max).await
    }

    async fn read_repo_listing(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        IngestService::read_repo_listing(self, workspace_id, repo_dir).await
    }

    async fn read_synced_clone_listing(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        IngestService::read_synced_clone_listing(self, secret_ref, repo_full_path).await
    }

    async fn read_repo_listing_of(
        &self,
        workspace_id: &str,
        repo_dir: &str,
        wanted: &BTreeSet<String>,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        let Some(dir) = self.shared_checkout_dir(Some(workspace_id), Some(repo_dir)) else {
            return Ok(Vec::new());
        };
        let (_dir, walked, _commit) = self
            .walk_checkout_reading(dir, Some(wanted.clone()))
            .await?;
        Ok(walked.files.into_iter().map(|f| (f.path, f.text)).collect())
    }

    async fn read_synced_clone_listing_of(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
        wanted: &BTreeSet<String>,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        let Some(root) = self.work_root.as_ref() else {
            return Ok(Vec::new());
        };
        let dir = root.join(git_checkout::checkout_key(secret_ref, repo_full_path));
        if !dir.join(".git").is_dir() {
            return Ok(Vec::new());
        }
        let (_dir, walked, _commit) = self
            .walk_checkout_reading(dir, Some(wanted.clone()))
            .await?;
        Ok(walked.files.into_iter().map(|f| (f.path, f.text)).collect())
    }

    async fn read_repo_file(
        &self,
        workspace_id: &str,
        repo_dir: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        let Some(dir) = self.shared_checkout_dir(Some(workspace_id), Some(repo_dir)) else {
            return Ok(None);
        };
        read_one(dir, path).await
    }

    async fn read_synced_clone_file(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        let Some(root) = self.work_root.as_ref() else {
            return Ok(None);
        };
        let dir = root.join(git_checkout::checkout_key(secret_ref, repo_full_path));
        if !dir.join(".git").is_dir() {
            return Ok(None);
        }
        read_one(dir, path).await
    }
}

/// The files of a listing that were read as text.
fn text_only(listing: Vec<(String, Option<String>)>) -> Vec<(String, String)> {
    listing
        .into_iter()
        .filter_map(|(path, text)| text.map(|t| (path, t)))
        .collect()
}

/// `{root}/{project}/{dir}`: the one checkout of a project's source. The
/// project (or workspace) id is one plain path segment: no separator, not
/// `.` or `..`, nothing a path would read as a drive. The directory may nest
/// (`a/b`), each segment as plain, so it never climbs out or names another
/// project's checkout. `None` for a name that would leave its project.
pub(super) fn checkout_path(root: &std::path::Path, project: &str, dir: &str) -> Option<PathBuf> {
    let project = Some(project.trim()).filter(|s| !s.is_empty())?;
    let dir = Some(dir.trim()).filter(|s| !s.is_empty())?;
    if !plain_segment(project) || project.contains("..") {
        return None;
    }
    if !dir.split(['/', '\\']).all(plain_segment) {
        return None;
    }
    Some(root.join(project).join(dir))
}

/// One path segment that means only itself: not empty, not `.` or `..`, no
/// separator, no drive or stream colon, no NUL, and exactly one normal
/// component as the platform parses it.
fn plain_segment(segment: &str) -> bool {
    use std::path::{Component, Path};
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains(['/', '\\', ':', '\0'])
    {
        return false;
    }
    let mut components = Path::new(segment).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// What a failed clone of a project source says on the project's Sources
/// (clone status), when git's answer names a cause a person can fix: the
/// branch the source names is gone, or the host says the repository is not
/// there. Anything else (a timeout, a full disk) is the server's, not the
/// source's, and is only logged.
pub(super) fn clone_failure_cause(error: &str, branch: &str) -> Option<super::port::CloneFailure> {
    use super::port::{CloneCause, CloneFailure};
    if git_checkout::is_missing_ref(error) {
        return Some(CloneFailure::new(CloneCause::BranchNotFound).with_detail(branch));
    }
    if error.to_ascii_lowercase().contains("repository not found") {
        return Some(CloneFailure::new(CloneCause::RepositoryNotFound));
    }
    None
}

/// How deep the sync clones a project's checkout: `STUDIO_CHECKOUT_DEPTH`
/// commits, or the whole history when it is unset or `0` (what owners, last
/// changes and expert lists read).
fn checkout_depth() -> Option<u32> {
    std::env::var("STUDIO_CHECKOUT_DEPTH")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|d| *d > 0)
}

/// The project's one checkout of each source (see the port's doc).
#[async_trait::async_trait]
impl super::port::ProjectCheckout for IngestService {
    async fn source_checkout(
        &self,
        project: Uuid,
        source: &studio_kit_ports::sources::ProjectSource,
        secret_ref: Option<&str>,
    ) -> Option<super::port::SourceCheckout> {
        use super::port::{CheckoutLayout, SourceCheckout};
        let canonical = self.project_checkout_path(&project.to_string(), &source.dir);
        let legacy = secret_ref.and_then(|s| self.legacy_clone_dir(s, &source.full_path));
        let full_path = source.full_path.clone();
        tokio::task::spawn_blocking(move || {
            canonical
                .and_then(|d| SourceCheckout::at(d, &full_path, CheckoutLayout::Project))
                .or_else(|| {
                    legacy.and_then(|d| {
                        SourceCheckout::at(d, &full_path, CheckoutLayout::LegacySyncClone)
                    })
                })
        })
        .await
        .ok()
        .flatten()
    }

    async fn project_checkouts(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Vec<(
        studio_kit_ports::sources::ProjectSource,
        Option<super::port::SourceCheckout>,
    )> {
        let Some(connections) = self.source_connections() else {
            return Vec::new();
        };
        let Some(resolved) = connections.resolve(ctx, project).await else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(resolved.len());
        for r in resolved {
            let checkout = self
                .source_checkout(project, &r.source, r.secret_ref.as_deref())
                .await;
            out.push((r.source, checkout));
        }
        out
    }
}

/// The commit and branch a checkout is at, off the async runtime.
async fn revision_of(dir: PathBuf) -> Option<super::port::GitRevision> {
    tokio::task::spawn_blocking(move || {
        let commit = git_checkout::head_commit(&dir)?;
        Some(super::port::GitRevision {
            commit,
            git_ref: git_checkout::head_ref(&dir),
        })
    })
    .await
    .ok()
    .flatten()
}

/// A checkout's history ([`git_checkout::log_with_files`]) off the async
/// runtime. `None` when the directory is not a git checkout.
async fn history_of(
    dir: PathBuf,
    max: usize,
) -> anyhow::Result<Option<super::port::CheckoutHistory>> {
    tokio::task::spawn_blocking(move || {
        let commit = git_checkout::head_commit(&dir)?;
        let commits = git_checkout::log_with_files(&dir, max)?;
        Some(super::port::CheckoutHistory {
            commit,
            commits,
            shallow: git_checkout::is_shallow(&dir),
        })
    })
    .await
    .map_err(|e| anyhow!("history read did not finish: {e}"))
}

/// [`git_checkout::read_text_file`] off the async runtime.
async fn read_one(dir: PathBuf, path: &str) -> anyhow::Result<Option<String>> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || git_checkout::read_text_file(&dir, &path))
        .await
        .map_err(|e| anyhow!("file read did not finish: {e}"))
}

/// The edges the links read off this repository's items make, for the
/// targets this sync holds a node of (ADR-0047 §3). Only an issue is closed
/// or is a parent: "closes" naming a pull request is a reference to it, and
/// "part of" a pull request is nothing.
/// A query-string value, percent-encoded but for the unreserved characters.
fn query_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What the sync counted of the edges it stored, at checkpoints and at the
/// end.
#[derive(Debug, Clone, Copy, Default)]
struct EdgeTally {
    stored: usize,
    errors: usize,
}

/// The open pull requests' review threads, or `None` when the provider cannot
/// say or errs: best-effort, the metric is left unset and the sync goes on.
async fn review_threads(
    driver: &dyn GitHostDriver,
    auth: &ConnectionAuth,
    repo_full_path: &str,
) -> Option<Vec<PullRequestThreads>> {
    match driver
        .open_review_threads(auth, repo_full_path, MAX_THREAD_PULLS)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(
                error = %e,
                repo = repo_full_path,
                "studio-artifact-ingest: review threads unavailable — metric left unset"
            );
            None
        }
    }
}

/// The parent a stored issue names (`gts::issue_node`), as the listing read
/// it: for an issue an earlier attempt of a resumed walk listed.
fn stored_parent(value: &serde_json::Value) -> Option<NumberRef> {
    let parent = value.get("parent")?;
    Some(NumberRef {
        repo: parent
            .get("repo")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        number: parent.get("number")?.as_i64()?,
        ..Default::default()
    })
}

fn item_link_edges(
    links: &[(String, &'static str, NumberRef)],
    issue_by_number: &HashMap<i64, String>,
    pr_by_number: &HashMap<i64, String>,
    by_number: &HashMap<i64, String>,
    repo_full_path: &str,
) -> Vec<GtsEdge> {
    let mut out: Vec<GtsEdge> = Vec::new();
    for (from, rel, target) in links {
        if !target.is_in(repo_full_path) {
            continue;
        }
        let (rel, to) = match target.kind {
            // A change request is never closed by another or a parent of
            // anything: naming one is referencing it.
            RefKind::ChangeRequest => match (*rel, pr_by_number.get(&target.number)) {
                (gts::REL_PART_OF, _) | (_, None) => continue,
                (_, Some(pr)) => (gts::REL_REFERENCES, pr),
            },
            RefKind::Issue => match issue_by_number.get(&target.number) {
                Some(issue) => (*rel, issue),
                None => continue,
            },
            RefKind::Any => match (*rel, issue_by_number.get(&target.number)) {
                (gts::REL_CLOSES | gts::REL_PART_OF, Some(issue)) => (*rel, issue),
                (gts::REL_PART_OF, None) => continue,
                (_, _) => match by_number.get(&target.number) {
                    Some(item) => (gts::REL_REFERENCES, item),
                    None => continue,
                },
            },
        };
        if to != from {
            out.push(gts::item_link_edge(rel, from, to));
        }
    }
    out
}

#[cfg(test)]
mod search_hit_tests {
    use super::super::graph::GtsNode;
    use serde_json::json;

    #[test]
    fn a_search_hit_says_which_repository_its_file_is_in() {
        let repos = vec![GtsNode {
            type_id: super::super::gts::REPO_TYPE,
            instance_id: "r1".into(),
            value: json!({"full_path": "acme/web"}),
        }];
        let mut hits = vec![
            GtsNode {
                type_id: super::super::gts::FILE_TYPE,
                instance_id: "f1".into(),
                value: json!({"repo": "r1", "path": "docs/a.md"}),
            },
            GtsNode {
                type_id: super::super::gts::FILE_TYPE,
                instance_id: "f2".into(),
                value: json!({"path": "uploaded.md"}),
            },
        ];
        super::name_repositories(&mut hits, &repos);
        assert_eq!(hits[0].value["repository"], "acme/web");
        assert!(hits[1].value.get("repository").is_none());
    }
}

#[cfg(test)]
mod adoption_input_tests {
    //! What a walk hands `adopt_ingested`: which files the scope keeps and
    //! which paths a dead binding may move to.
    use super::super::graph::GtsNode;
    use super::super::port::IngestedFile;
    use serde_json::json;

    fn repo(id: &str, path: &str) -> GtsNode {
        GtsNode {
            type_id: super::super::gts::REPO_TYPE,
            instance_id: id.into(),
            value: json!({"full_path": path}),
        }
    }

    fn file(id: &str, path: &str, repo: &str) -> IngestedFile {
        IngestedFile {
            node_id: id.into(),
            path: path.into(),
            repo: repo.into(),
        }
    }

    fn walked(pairs: &[(&str, &str)]) -> impl Iterator<Item = (String, String)> {
        pairs
            .iter()
            .map(|(p, n)| ((*p).to_string(), (*n).to_string()))
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn an_older_attachment_of_the_repository_is_not_kept() {
        let repos = [repo("now", "acme/web"), repo("before", "acme/web")];
        let files = [
            file("old-a", "docs/a.md", "before"),
            file("stored-a", "docs/a.md", "now"),
        ];
        let (alive, by_path) = super::adoption_inputs(
            &repos,
            &files,
            "now",
            "acme/web",
            walked(&[("docs/a.md", "new-a")]),
        );
        assert!(
            !alive.contains("old-a"),
            "the older attachment is forgotten"
        );
        assert!(
            !alive.contains("stored-a"),
            "the walk replaces this repo's files"
        );
        assert!(alive.contains("new-a"));
        assert_eq!(by_path.get("docs/a.md").map(String::as_str), Some("new-a"));
    }

    /// A binding knows its path, not its repository: a path another kept
    /// repository has too could be that repository's binding.
    #[test]
    fn a_path_another_repository_has_is_not_offered() {
        let repos = [repo("now", "acme/web"), repo("docs", "acme/docs")];
        let files = [file("docs-readme", "README.md", "docs")];
        let (alive, by_path) = super::adoption_inputs(
            &repos,
            &files,
            "now",
            "acme/web",
            walked(&[("README.md", "web-readme"), ("docs/a.md", "new-a")]),
        );
        assert!(alive.contains("docs-readme"));
        assert!(!by_path.contains_key("README.md"));
        assert!(by_path.contains_key("docs/a.md"));
    }
}

fn ci_usage(
    org: Uuid,
    base: &str,
    repo: &str,
    run: i64,
    attempt: Option<i64>,
    job: &studio_kit_ports::git_host::RemoteWorkflowJob,
) -> Option<studio_kit_ports::metering::UsageRecord> {
    use studio_kit_ports::metering::{Payer, Runtime, Source, UsageRecord};
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};
    if job.id <= 0 || job.conclusion.as_deref() == Some("skipped") {
        return None;
    }
    let started = OffsetDateTime::parse(job.started_at.as_deref()?, &Rfc3339).ok()?;
    let occurred_at = OffsetDateTime::parse(job.completed_at.as_deref()?, &Rfc3339).ok()?;
    let seconds = u64::try_from((occurred_at - started).whole_seconds())
        .ok()
        .filter(|n| *n > 0)?;
    let identity = format!(
        "{}/{}/{run}/{}/{}",
        base.trim_end_matches('/'),
        repo.to_lowercase(),
        attempt.unwrap_or(1),
        job.id
    );
    Some(UsageRecord {
        key: format!("ci:{}", Uuid::new_v5(&org, identity.as_bytes())),
        tenant_id: org,
        person_id: None,
        source: Source::Ci,
        payer: Payer::Organization,
        provider: "gitea".into(),
        item: "ci-runner".into(),
        occurred_at,
        tokens: Default::default(),
        runtime: Runtime {
            seconds,
            ..Default::default()
        },
    })
}
#[test]
fn ci_usage_measures_execution_once_per_attempt() {
    let mut j = studio_kit_ports::git_host::RemoteWorkflowJob {
        id: 2,
        name: "lint".into(),
        status: Some("completed".into()),
        conclusion: Some("failure".into()),
        failed_step: None,
        started_at: Some("2026-12-21T00:00:00Z".into()),
        completed_at: Some("2026-12-21T00:01:30Z".into()),
        url: None,
    };
    let record = |j: &studio_kit_ports::git_host::RemoteWorkflowJob, attempt| {
        ci_usage(Uuid::nil(), "https://git.example", "org/app", 1, attempt, j)
    };
    let r = record(&j, None).unwrap();
    assert_eq!(r.runtime.seconds, 90);
    assert_eq!(r.key, record(&j, Some(1)).unwrap().key);
    assert_ne!(r.key, record(&j, Some(2)).unwrap().key);
    j.completed_at = Some("2026-12-20T23:59:59Z".into());
    assert!(record(&j, None).is_none());
    j.completed_at = None;
    assert!(record(&j, None).is_none());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link becomes an edge only to an item of this repository the sync
    /// holds; closing a pull request is referencing it (ADR-0047 §3).
    #[test]
    fn links_become_edges_to_the_items_this_repository_holds() {
        let here = |number| NumberRef {
            repo: None,
            number,
            ..Default::default()
        };
        let issues = HashMap::from([(1, "i1".to_string()), (2, "i2".to_string())]);
        let mut items = issues.clone();
        items.insert(3, "p3".to_string());
        let links = vec![
            ("p3".to_string(), gts::REL_CLOSES, here(1)),
            ("p3".to_string(), gts::REL_CLOSES, here(4)),
            ("p3".to_string(), gts::REL_REFERENCES, here(2)),
            ("p5".to_string(), gts::REL_CLOSES, here(3)),
            ("p3".to_string(), gts::REL_REFERENCES, here(3)),
            (
                "p3".to_string(),
                gts::REL_CLOSES,
                NumberRef {
                    repo: Some("other/repo".into()),
                    number: 1,
                    ..Default::default()
                },
            ),
            (
                "i2".to_string(),
                gts::REL_PART_OF,
                NumberRef {
                    repo: Some("Acme/Specs".into()),
                    number: 1,
                    ..Default::default()
                },
            ),
            ("i1".to_string(), gts::REL_PART_OF, here(3)),
        ];
        let prs = HashMap::from([(3, "p3".to_string())]);
        let got: Vec<(&str, String, String)> =
            item_link_edges(&links, &issues, &prs, &items, "acme/specs")
                .into_iter()
                .map(|e| (e.type_id, e.from, e.to))
                .collect();
        assert_eq!(
            got,
            vec![
                (gts::REL_CLOSES, "p3".into(), "i1".into()),
                (gts::REL_REFERENCES, "p3".into(), "i2".into()),
                (gts::REL_REFERENCES, "p5".into(), "p3".into()),
                (gts::REL_PART_OF, "i2".into(), "i1".into()),
            ]
        );
    }

    /// On GitLab issue 5 and merge request 5 are two items, and each
    /// mention says which one it names.
    #[test]
    fn a_mention_that_says_its_kind_finds_that_item_and_not_its_namesake() {
        let named = |number, kind| NumberRef {
            repo: None,
            number,
            kind,
        };
        let issues = HashMap::from([(5, "issue-5".to_string())]);
        let prs = HashMap::from([(5, "mr-5".to_string()), (6, "mr-6".to_string())]);
        // The shared map holds whichever was stored last: the merge request.
        let items = prs.clone();
        let links = vec![
            (
                "mr-6".to_string(),
                gts::REL_CLOSES,
                named(5, RefKind::Issue),
            ),
            (
                "mr-6".to_string(),
                gts::REL_CLOSES,
                named(5, RefKind::ChangeRequest),
            ),
            (
                "issue-5".to_string(),
                gts::REL_PART_OF,
                named(6, RefKind::ChangeRequest),
            ),
        ];
        let got: Vec<(&str, String, String)> =
            item_link_edges(&links, &issues, &prs, &items, "g/p")
                .into_iter()
                .map(|e| (e.type_id, e.from, e.to))
                .collect();
        assert_eq!(
            got,
            vec![
                (gts::REL_CLOSES, "mr-6".into(), "issue-5".into()),
                (gts::REL_REFERENCES, "mr-6".into(), "mr-5".into()),
            ]
        );
    }

    const CONNECTOR: &str = "conn-1";
    const REPO: &str = "constructorfabric/studio-web";

    /// A file node exactly as a sync in `scope` stores it.
    fn file(scope: &str, repo: &str, path: &str) -> GtsNode {
        let repo_id = gts::repo_node(scope, CONNECTOR, "github", repo).instance_id;
        gts::file_node_cloned(scope, &repo_id, CONNECTOR, repo, path, 1, None, None)
    }

    fn repo_id(scope: &str) -> String {
        gts::repo_node(scope, CONNECTOR, "github", REPO).instance_id
    }

    fn listing(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|p| (*p).to_string()).collect()
    }

    fn paths<'a>(nodes: &[&'a GtsNode]) -> Vec<&'a str> {
        let mut out: Vec<&str> = nodes
            .iter()
            .filter_map(|n| n.value.get("path").and_then(serde_json::Value::as_str))
            .collect();
        out.sort_unstable();
        out
    }

    /// The observed bug: an ADR moved away weeks ago is still a file node.
    /// Against a complete listing it is gone, and the files that are still
    /// there are not.
    #[test]
    fn a_complete_listing_forgets_what_it_no_longer_has() {
        let stored = [
            file("project-a", REPO, "README.md"),
            file("project-a", REPO, "docs/adr/0010-theia-backend-bridge.md"),
            file("project-a", REPO, "studio-backend/docs/adr/0001.md"),
        ];
        let listed = listing(&["README.md"]);
        let gone = gone_files(&stored, &repo_id("project-a"), Some(&listed));
        assert_eq!(
            paths(&gone),
            [
                "docs/adr/0010-theia-backend-bridge.md",
                "studio-backend/docs/adr/0001.md"
            ]
        );
    }

    /// A walk that failed, or was cut short, forgets nothing — however little
    /// it found. The error paths read as an empty listing, and believing one
    /// would wipe the repository.
    #[test]
    fn a_partial_listing_forgets_nothing() {
        let stored = [
            file("project-a", REPO, "README.md"),
            file("project-a", REPO, "docs/prd.md"),
        ];
        assert!(gone_files(&stored, &repo_id("project-a"), None).is_empty());
    }

    /// Another repository's files in the same project are not this listing's
    /// to judge.
    #[test]
    fn another_repositorys_files_are_left_alone() {
        let stored = [
            file("project-a", REPO, "README.md"),
            file("project-a", "constructorfabric/gears-rust", "Cargo.toml"),
        ];
        let listed = listing(&["README.md"]);
        assert!(gone_files(&stored, &repo_id("project-a"), Some(&listed)).is_empty());
    }

    /// The same repository attached to another project is another graph: its
    /// files are keyed on that scope, and this sync must not reach them.
    #[test]
    fn the_same_repository_in_another_scope_is_left_alone() {
        let stored = [
            file("project-a", REPO, "README.md"),
            file("project-b", REPO, "docs/adr/0010-theia-backend-bridge.md"),
        ];
        let listed = listing(&["README.md"]);
        assert!(gone_files(&stored, &repo_id("project-a"), Some(&listed)).is_empty());
    }

    /// A gone file takes its content node along, named from its own id, and a
    /// file that never had text names none.
    #[test]
    fn a_gone_file_names_its_content_and_a_file_without_text_names_none() {
        let repo_id = repo_id("project-a");
        let mut with_text = gts::file_node_cloned(
            "project-a",
            &repo_id,
            CONNECTOR,
            REPO,
            "docs/prd.md",
            1,
            None,
            None,
        );
        // As a sync before 2026-10-05 stored it.
        with_text.value["has_text"] = serde_json::json!(true);
        let without = file("project-a", REPO, "logo.png");
        let contents = gone_contents(&[with_text.clone(), without]);
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0].type_id, gts::FILE_CONTENT_TYPE);
        assert_eq!(
            contents[0].instance_id,
            gts::file_content_node(&with_text, "# PRD")
                .expect("text has content")
                .instance_id
        );
    }

    /// Only files. A repository's issues and pull requests carry the same
    /// `repo` field and have no path in any listing, and are not gone.
    #[test]
    fn nodes_that_are_not_files_are_left_alone() {
        let mut issue = file("project-a", REPO, "not-a-file");
        issue.type_id = gts::ISSUE_TYPE;
        let listed = listing(&[]);
        assert!(gone_files(&[issue], &repo_id("project-a"), Some(&listed)).is_empty());
    }
}

#[cfg(test)]
mod prune_tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use credstore_sdk::{
        CredStoreError, GetSecretResponse, SecretValue, SharingMode, WriteOptions,
        WritePrecondition,
    };
    use serde_json::json;

    use super::*;
    use crate::artifact_ingest::graph::InMemoryGraphStore;
    use studio_kit_ports::documents::ClassifiedCounts;

    const WS: &str = "00000000-0000-0000-0000-00000000000a";
    const PROJECT: &str = "00000000-0000-0000-0000-00000000000b";
    const OTHER_PROJECT: &str = "00000000-0000-0000-0000-00000000000c";

    pub(super) struct NoSecrets;

    #[async_trait]
    impl CredStoreClientV1 for NoSecrets {
        async fn get(
            &self,
            _ctx: &SecurityContext,
            _key: &SecretRef,
        ) -> Result<Option<GetSecretResponse>, CredStoreError> {
            Ok(None)
        }

        async fn put_opts(
            &self,
            _ctx: &SecurityContext,
            _key: &SecretRef,
            _value: SecretValue,
            _sharing: SharingMode,
            _precondition: WritePrecondition,
            _opts: WriteOptions,
        ) -> Result<(), CredStoreError> {
            Ok(())
        }

        async fn create_opts(
            &self,
            _ctx: &SecurityContext,
            _key: &SecretRef,
            _value: SecretValue,
            _sharing: SharingMode,
            _opts: WriteOptions,
        ) -> Result<(), CredStoreError> {
            Ok(())
        }
    }

    /// Records what it was asked to forget.
    #[derive(Default)]
    struct Forgetful {
        forgot: Mutex<Vec<(Option<Uuid>, Vec<String>)>>,
        /// The Studio documents it says exist.
        existing: Mutex<HashSet<Uuid>>,
    }

    #[async_trait]
    impl DocumentClassifier for Forgetful {
        async fn classify_ingested(
            &self,
            _ctx: &SecurityContext,
            _workspace_id: Uuid,
            _project_id: Option<Uuid>,
            _files: Vec<IngestedDocument>,
        ) -> anyhow::Result<ClassifiedCounts> {
            Ok(ClassifiedCounts::default())
        }

        async fn forget_ingested(
            &self,
            _ctx: &SecurityContext,
            _workspace_id: Uuid,
            project_id: Option<Uuid>,
            mut node_ids: Vec<String>,
        ) -> anyhow::Result<usize> {
            node_ids.sort();
            let n = node_ids.len();
            self.forgot
                .lock()
                .expect("forgot")
                .push((project_id, node_ids));
            Ok(n)
        }

        async fn existing_documents(
            &self,
            _ctx: &SecurityContext,
            _workspace_id: Uuid,
            ids: Vec<Uuid>,
        ) -> anyhow::Result<HashSet<Uuid>> {
            let existing = self.existing.lock().expect("existing");
            Ok(ids.into_iter().filter(|id| existing.contains(id)).collect())
        }
    }

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xca7))
            .subject_type("user")
            .subject_tenant_id(Uuid::parse_str(WS).expect("uuid"))
            .build()
            .expect("security context")
    }

    fn stamped(mut node: GtsNode, project: Option<&str>) -> GtsNode {
        let obj = node.value.as_object_mut().expect("object");
        obj.insert("workspace_id".into(), json!(WS));
        if let Some(p) = project {
            obj.insert("project_id".into(), json!(p));
        }
        node
    }

    /// One repository as a sync of it would store it: the repo node and one
    /// file. Returns (repo id, file id).
    fn synced(
        nodes: &mut Vec<GtsNode>,
        project: Option<&str>,
        connection: &str,
        repo: &str,
    ) -> (String, String) {
        let scope = project.unwrap_or(WS);
        let r = gts::repo_node(scope, connection, "github", repo);
        let repo_id = r.instance_id.clone();
        let mut f = gts::file_node_cloned(
            scope,
            &repo_id,
            connection,
            repo,
            "README.md",
            1,
            None,
            None,
        );
        // As a sync before 2026-10-05 stored it, with an excerpt beside it.
        f.value["has_text"] = json!(true);
        let file_id = f.instance_id.clone();
        nodes.push(stamped(r, project));
        nodes.push(stamped(f, project));
        (repo_id, file_id)
    }

    /// A provider that lists nothing: the sync fails at its first page.
    struct Unreachable;

    #[async_trait]
    impl studio_kit_ports::connectors::ProviderDriver for Unreachable {
        fn provider(&self) -> &'static str {
            "unreachable"
        }
        fn display_name(&self) -> &'static str {
            "Unreachable"
        }
        fn default_base_url(&self) -> &'static str {
            "https://unreachable.example.com"
        }
        fn category(&self) -> studio_kit_ports::connectors::ConnectorCategory {
            studio_kit_ports::connectors::ConnectorCategory::SourceCode
        }
        async fn test(
            &self,
            _: &studio_kit_ports::connectors::ConnectionAuth,
        ) -> anyhow::Result<studio_kit_ports::connectors::DriverIdentity> {
            Err(anyhow!("unreachable"))
        }
    }

    #[async_trait]
    impl GitHostDriver for Unreachable {}

    #[tokio::test]
    async fn a_failed_sync_keeps_when_the_last_one_finished_and_what_it_pulled() {
        let graph = Arc::new(InMemoryGraphStore::default());
        let mut drivers: HashMap<String, Arc<dyn GitHostDriver>> = HashMap::new();
        drivers.insert("unreachable".into(), Arc::new(Unreachable));
        let svc = IngestService::new(
            Arc::new(NoSecrets),
            drivers,
            graph.clone(),
            None,
            None,
            None,
        );
        let last = gts::repo_synced_node(
            "p1",
            "conn",
            "unreachable",
            "acme/app",
            "2026-10-20T10:00:00Z",
            gts::RepoSyncStats {
                issues: 7,
                files: 3,
                ..Default::default()
            },
            &[],
        );
        let repo_id = last.instance_id.clone();
        graph
            .upsert_nodes(&ctx(), &[stamped(last, Some("p1"))])
            .await
            .expect("seed");

        let sync = svc
            .run_sync(
                &ctx(),
                "unreachable",
                None,
                "conn",
                "acme/app",
                None,
                "token",
                None,
                Some(WS),
                Some("p1"),
                None,
                &SyncReporter::detached(),
            )
            .await;
        assert!(sync.is_err(), "the provider lists nothing");

        let repos = graph
            .list(&ctx(), Some(gts::REPO_TYPE))
            .await
            .expect("list");
        let repo = repos
            .iter()
            .find(|n| n.instance_id == repo_id)
            .expect("the repository is still there");
        assert_eq!(repo.value["synced_at"], "2026-10-20T10:00:00Z");
        assert_eq!(repo.value["issues"], 7);
        assert_eq!(repo.value["files"], 3);
        assert_eq!(repo.value["full_path"], "acme/app");
    }

    #[test]
    fn a_first_sync_starts_from_the_bare_repository() {
        let node = gts::repo_node_keeping("p1", "conn", "github", "acme/app", None);
        let bare = gts::repo_node("p1", "conn", "github", "acme/app");
        assert_eq!(node.instance_id, bare.instance_id);
        assert_eq!(node.value, bare.value);
    }

    fn service() -> (IngestService, Arc<InMemoryGraphStore>, Arc<Forgetful>) {
        let graph = Arc::new(InMemoryGraphStore::default());
        let classifier = Arc::new(Forgetful::default());
        let svc = IngestService::new(
            Arc::new(NoSecrets),
            HashMap::new(),
            graph.clone(),
            Some(classifier.clone()),
            None,
            None,
        );
        (svc, graph, classifier)
    }

    /// The nodes anything still lists.
    async fn ids(graph: &InMemoryGraphStore) -> HashSet<String> {
        let mut out = HashSet::new();
        for t in [gts::REPO_TYPE, gts::FILE_TYPE] {
            for n in graph.list(&ctx(), Some(t)).await.expect("list").iter() {
                out.insert(n.instance_id.clone());
            }
        }
        out
    }

    /// A flush stores what it was given and lets it go: the sync used to keep
    /// every node it had stored until it ended, a whole repository's files and
    /// their text at once (studio-web#561).
    #[tokio::test]
    async fn a_token_nobody_can_vouch_for_is_refused_and_no_token_passes() {
        // Without the connector service nothing can say whose connection holds
        // the reference, and credstore would lend it anyway: refuse.
        let (svc, _, _) = service();
        let tenant = Uuid::from_u128(7);
        assert!(matches!(
            svc.ensure_token_owned(&ctx(), tenant, tenant, "secret://root/github")
                .await,
            Err(TokenRefused::Unknown)
        ));
        // A public repository synced without a token reads with nobody's.
        assert!(
            svc.ensure_token_owned(&ctx(), tenant, tenant, "  ")
                .await
                .is_ok()
        );
    }

    #[test]
    fn a_refusal_names_whose_connection_it_was() {
        let refused = TokenRefused::NotOwned(studio_kit_ports::connectors::NotOwned {
            holder: studio_kit_ports::connectors::PLATFORM_ROOT_TENANT,
            organization: Uuid::from_u128(7),
        });
        assert!(
            refused.to_string().contains("the platform's root"),
            "{refused}"
        );
        assert!(
            TokenRefused::Unknown
                .to_string()
                .contains("no connection of this organization")
        );
    }

    #[tokio::test]
    async fn a_flush_stores_the_nodes_and_keeps_none_of_them() {
        let (svc, graph, _) = service();
        let progress = SyncReporter::detached();
        let mut nodes = Vec::new();
        let (repo_id, file_id) = synced(&mut nodes, Some(PROJECT), "conn", "org/studio-web");
        let mut flushed = 0usize;

        svc.flush_and_report(
            &ctx(),
            &progress,
            &mut nodes,
            &mut flushed,
            Some(WS),
            Some(PROJECT),
            "storing…",
            0,
            0,
            0,
            0,
            0,
        )
        .await
        .expect("flush");
        assert!(
            nodes.is_empty(),
            "stored nodes stay behind: {}",
            nodes.len()
        );
        assert_eq!(flushed, 2);
        assert_eq!(ids(&graph).await, HashSet::from([repo_id.clone(), file_id]));

        // The next flush adds to the count, and an empty one changes nothing.
        let more = gts::file_node_cloned(
            "p",
            &repo_id,
            "conn",
            "org/studio-web",
            "docs/a.md",
            1,
            None,
            None,
        );
        let more_id = more.instance_id.clone();
        nodes.push(more);
        svc.flush_and_report(
            &ctx(),
            &progress,
            &mut nodes,
            &mut flushed,
            Some(WS),
            Some(PROJECT),
            "storing…",
            0,
            0,
            0,
            0,
            0,
        )
        .await
        .expect("flush");
        svc.flush_and_report(
            &ctx(),
            &progress,
            &mut nodes,
            &mut flushed,
            Some(WS),
            Some(PROJECT),
            "storing…",
            0,
            0,
            0,
            0,
            0,
        )
        .await
        .expect("empty flush");
        assert!(nodes.is_empty());
        assert_eq!(flushed, 3);
        assert!(ids(&graph).await.contains(&more_id));
    }

    /// The excerpt an earlier sync stored beside a file is found from the file
    /// alone, only for this repository in this scope, and not at all once the
    /// file has been rewritten without one.
    #[tokio::test]
    async fn a_resync_finds_the_excerpts_an_earlier_sync_stored_and_only_those() {
        let (svc, graph, _) = service();
        let mut nodes = Vec::new();
        let (repo_id, file_id) = synced(&mut nodes, Some(PROJECT), "conn", "org/studio-web");
        let (other_repo, _) = synced(&mut nodes, Some(PROJECT), "conn", "org/other");
        let (_, elsewhere) = synced(&mut nodes, Some(OTHER_PROJECT), "conn", "org/studio-web");
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        let legacy = svc.legacy_contents(&ctx(), PROJECT, &repo_id).await;
        assert_eq!(legacy.len(), 1, "{legacy:?}");
        assert_eq!(legacy[0].type_id, gts::FILE_CONTENT_TYPE);
        assert_eq!(
            legacy[0].instance_id,
            gts::file_content_instance_id(&file_id)
        );
        assert_ne!(other_repo, repo_id);
        assert_ne!(
            legacy[0].instance_id,
            gts::file_content_instance_id(&elsewhere)
        );

        // Rewritten by this sync: nothing left to retire.
        let rewritten = stamped(
            gts::file_node_cloned(
                PROJECT,
                &repo_id,
                "conn",
                "org/studio-web",
                "README.md",
                1,
                None,
                None,
            ),
            Some(PROJECT),
        );
        assert_eq!(rewritten.instance_id, file_id);
        graph
            .upsert_nodes(&ctx(), &[rewritten])
            .await
            .expect("upsert");
        assert!(
            svc.legacy_contents(&ctx(), PROJECT, &repo_id)
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_pruned_repository_keeps_its_keys_so_attaching_it_again_can_sync_it() {
        let (svc, graph, _) = service();
        let mut nodes = Vec::new();
        let gone = synced(&mut nodes, Some(PROJECT), "conn", "org/studio-web");
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        svc.prune_detached(&ctx(), Some(WS), Some(PROJECT), &[])
            .await
            .expect("prune");

        assert!(ids(&graph).await.is_empty());

        // Attaching it again is an ordinary sync over the same keys.
        let mut again = Vec::new();
        let back = synced(&mut again, Some(PROJECT), "conn", "org/studio-web");
        graph.upsert_nodes(&ctx(), &again).await.expect("upsert");
        assert_eq!(back, gone);
        assert_eq!(ids(&graph).await, HashSet::from([gone.0, gone.1]));
    }

    #[tokio::test]
    async fn a_detached_repository_and_an_older_attachment_go_and_the_current_one_stays() {
        let (svc, graph, classifier) = service();
        let mut nodes = Vec::new();
        let current = synced(&mut nodes, Some(PROJECT), "conn-new", "org/studio-web");
        let older = synced(&mut nodes, Some(PROJECT), "conn-old", "org/studio-web");
        let fork = synced(&mut nodes, Some(PROJECT), "conn-new", "me/studio-web");
        // The same repository in a sibling project is that project's business.
        let sibling = synced(
            &mut nodes,
            Some(OTHER_PROJECT),
            "conn-old",
            "org/studio-web",
        );
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        let summary = svc
            .prune_detached(
                &ctx(),
                Some(WS),
                Some(PROJECT),
                &[KeptRepo {
                    connector_id: "conn-new".into(),
                    repo_full_path: "org/studio-web".into(),
                }],
            )
            .await
            .expect("prune");

        assert_eq!((summary.repos, summary.nodes), (2, 2));
        let left = ids(&graph).await;
        for id in [&current.0, &current.1, &sibling.0, &sibling.1] {
            assert!(left.contains(id), "{id} should have stayed");
        }
        for id in [&older.0, &older.1, &fork.0, &fork.1] {
            assert!(!left.contains(id), "{id} should be gone");
        }
        let mut forgotten = vec![older.1.clone(), fork.1.clone()];
        forgotten.sort();
        assert_eq!(
            *classifier.forgot.lock().expect("forgot"),
            vec![(Some(Uuid::parse_str(PROJECT).expect("uuid")), forgotten)]
        );
    }

    #[tokio::test]
    async fn detaching_forgets_one_repository_through_every_connection_and_nothing_else() {
        let (svc, graph, _) = service();
        let mut nodes = Vec::new();
        let current = synced(&mut nodes, Some(PROJECT), "conn-new", "org/studio-web");
        let older = synced(&mut nodes, Some(PROJECT), "conn-old", "org/studio-web");
        let other = synced(&mut nodes, Some(PROJECT), "conn-new", "org/other");
        let sibling = synced(
            &mut nodes,
            Some(OTHER_PROJECT),
            "conn-new",
            "org/studio-web",
        );
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        let summary = svc
            .prune_repository(&ctx(), PROJECT, "Org/Studio-Web")
            .await
            .expect("prune");

        assert_eq!((summary.repos, summary.nodes), (2, 2));
        let left = ids(&graph).await;
        for id in [&other.0, &other.1, &sibling.0, &sibling.1] {
            assert!(left.contains(id), "{id} should have stayed");
        }
        for id in [&current.0, &current.1, &older.0, &older.1] {
            assert!(!left.contains(id), "{id} should be gone");
        }
        // Asked again (a retried run), there is nothing left to forget.
        let again = svc
            .prune_repository(&ctx(), PROJECT, "org/studio-web")
            .await
            .expect("prune");
        assert_eq!(again, PruneSummary::default());
    }

    #[tokio::test]
    async fn a_sync_removes_the_same_repository_attached_through_another_connection_only() {
        let (svc, graph, _) = service();
        let mut nodes = Vec::new();
        let current = synced(&mut nodes, Some(PROJECT), "conn-new", "org/studio-web");
        let older = synced(&mut nodes, Some(PROJECT), "conn-old", "org/studio-web");
        let other = synced(&mut nodes, Some(PROJECT), "conn-old", "org/other");
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        svc.prune_superseded(
            &ctx(),
            Some(WS),
            Some(PROJECT),
            &current.0,
            "org/studio-web",
        )
        .await
        .expect("prune");

        let left = ids(&graph).await;
        assert!(left.contains(&current.0) && left.contains(&current.1));
        assert!(left.contains(&other.0) && left.contains(&other.1));
        assert!(!left.contains(&older.0) && !left.contains(&older.1));
    }

    /// A detector's verdict on `subject`, stored as a run in `project` would.
    fn verdict_on(subject: &str, project: Option<&str>) -> GtsNode {
        stamped(
            gts::spec_finding_node(
                "purpose",
                subject,
                None,
                Some("high"),
                None,
                None,
                json!({ "findings": [{ "id": "1" }] }),
                "2026-10-01T00:00:00Z",
            ),
            project,
        )
    }

    /// Whose verdicts are still in the graph.
    async fn verdict_subjects(graph: &InMemoryGraphStore) -> HashSet<String> {
        graph
            .list(&ctx(), Some(gts::SPEC_FINDING_TYPE))
            .await
            .expect("list")
            .iter()
            .filter_map(|n| n.value.get("subject")?.as_str().map(str::to_owned))
            .collect()
    }

    #[tokio::test]
    async fn a_file_the_repository_no_longer_has_takes_its_verdicts_with_it() {
        let (svc, graph, _) = service();
        let mut nodes = Vec::new();
        let (repo_id, file_id) = synced(&mut nodes, Some(PROJECT), "conn", "org/studio-web");
        let (_, kept_file) = synced(&mut nodes, Some(PROJECT), "conn", "org/other");
        nodes.push(verdict_on(&file_id, Some(PROJECT)));
        nodes.push(verdict_on(&kept_file, Some(PROJECT)));
        nodes.push(verdict_on("studio-doc:d1", Some(PROJECT)));
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        // A complete listing without README.md: the file is gone.
        let pruned = svc
            .prune_gone_files(
                &ctx(),
                &repo_id,
                Some(&HashSet::new()),
                Some(WS),
                Some(PROJECT),
                "org/studio-web",
            )
            .await;

        assert_eq!(pruned, 1);
        assert_eq!(
            verdict_subjects(&graph).await,
            HashSet::from([kept_file, "studio-doc:d1".to_owned()])
        );
    }

    #[tokio::test]
    async fn a_detached_repository_takes_the_verdicts_on_its_files_with_it() {
        let (svc, graph, _) = service();
        let mut nodes = Vec::new();
        let (_, gone_file) = synced(&mut nodes, Some(PROJECT), "conn", "org/studio-web");
        let (_, kept_file) = synced(&mut nodes, Some(PROJECT), "conn", "org/other");
        // The same repository in a sibling project, and its verdict, stay.
        let (_, sibling_file) = synced(&mut nodes, Some(OTHER_PROJECT), "conn", "org/studio-web");
        for (subject, project) in [
            (&gone_file, PROJECT),
            (&kept_file, PROJECT),
            (&sibling_file, OTHER_PROJECT),
        ] {
            nodes.push(verdict_on(subject, Some(project)));
        }
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        svc.prune_detached(
            &ctx(),
            Some(WS),
            Some(PROJECT),
            &[KeptRepo {
                connector_id: "conn".into(),
                repo_full_path: "org/other".into(),
            }],
        )
        .await
        .expect("prune");

        assert_eq!(
            verdict_subjects(&graph).await,
            HashSet::from([kept_file, sibling_file])
        );
    }

    #[tokio::test]
    async fn a_sync_sweeps_verdicts_whose_document_went_before_verdicts_went_with_it() {
        let (svc, graph, classifier) = service();
        let kept_doc = Uuid::new_v4();
        let deleted_doc = Uuid::new_v4();
        classifier
            .existing
            .lock()
            .expect("existing")
            .insert(kept_doc);
        let mut nodes = Vec::new();
        let (_, live_file) = synced(&mut nodes, Some(PROJECT), "conn", "org/studio-web");
        // A file in a sibling project of the same workspace still holds its
        // verdict: files are judged across the workspace.
        let (_, sibling_file) = synced(&mut nodes, Some(OTHER_PROJECT), "conn", "org/studio-web");
        let gone_file = Uuid::new_v4().to_string();
        let kept = format!("studio-doc:{kept_doc}");
        let deleted = format!("studio-doc:{deleted_doc}");
        for subject in [
            &live_file,
            &sibling_file,
            &gone_file,
            &kept,
            &deleted,
            // Not a node id of ours: not ours to judge.
            &"legacy-subject".to_owned(),
        ] {
            nodes.push(verdict_on(subject, Some(PROJECT)));
        }
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        let swept = svc
            .sweep_orphan_verdicts(&ctx(), Some(WS), Some(PROJECT))
            .await
            .expect("sweep");

        assert_eq!(swept, 2);
        assert_eq!(
            verdict_subjects(&graph).await,
            HashSet::from([live_file, sibling_file, kept, "legacy-subject".to_owned()])
        );
        // Nothing left to sweep the second time.
        assert_eq!(
            svc.sweep_orphan_verdicts(&ctx(), Some(WS), Some(PROJECT))
                .await
                .expect("again"),
            0
        );
    }

    #[tokio::test]
    async fn a_studio_verdict_nobody_can_vouch_for_is_left_alone() {
        // No documents gear to ask: a Studio document's verdict stays, whether
        // or not the document does.
        let graph = Arc::new(InMemoryGraphStore::default());
        let svc = IngestService::new(
            Arc::new(NoSecrets),
            HashMap::new(),
            graph.clone(),
            None,
            None,
            None,
        );
        let subject = format!("studio-doc:{}", Uuid::new_v4());
        graph
            .upsert_nodes(&ctx(), &[verdict_on(&subject, Some(PROJECT))])
            .await
            .expect("upsert");

        let swept = svc
            .sweep_orphan_verdicts(&ctx(), Some(WS), Some(PROJECT))
            .await
            .expect("sweep");

        assert_eq!(swept, 0);
        assert_eq!(verdict_subjects(&graph).await, HashSet::from([subject]));
    }

    #[tokio::test]
    async fn a_deleted_studio_document_can_have_its_verdicts_forgotten_by_subject() {
        use super::super::port::SpecFindingWriter;
        let (svc, graph, _) = service();
        graph
            .upsert_nodes(
                &ctx(),
                &[
                    verdict_on("studio-doc:d1", Some(PROJECT)),
                    verdict_on("studio-doc:d2", Some(PROJECT)),
                ],
            )
            .await
            .expect("upsert");

        // Recorded under the parent workspace, which is what the documents
        // gear knows a document by.
        let n = svc
            .forget_spec_findings(&ctx(), WS, &["studio-doc:d1".to_owned()])
            .await
            .expect("forget");

        assert_eq!(n, 1);
        assert_eq!(
            verdict_subjects(&graph).await,
            HashSet::from(["studio-doc:d2".to_owned()])
        );
        // Again is nothing, not an error.
        assert_eq!(
            svc.forget_spec_findings(&ctx(), WS, &["studio-doc:d1".to_owned()])
                .await
                .expect("again"),
            0
        );
    }

    #[tokio::test]
    async fn a_workspace_level_prune_never_reaches_into_its_projects() {
        let (svc, graph, _) = service();
        let mut nodes = Vec::new();
        let workspace_level = synced(&mut nodes, None, "conn", "org/ws-repo");
        let in_project = synced(&mut nodes, Some(PROJECT), "conn", "org/studio-web");
        graph.upsert_nodes(&ctx(), &nodes).await.expect("upsert");

        svc.prune_detached(&ctx(), Some(WS), None, &[])
            .await
            .expect("prune");

        let left = ids(&graph).await;
        assert!(!left.contains(&workspace_level.0));
        assert!(left.contains(&in_project.0) && left.contains(&in_project.1));
    }

    /// A detector reads the clone the sync left when no session shares its
    /// checkout — on a Kubernetes stand, always.
    #[tokio::test]
    async fn the_synced_clone_is_readable_by_the_connection_and_path_it_was_synced_with() {
        let root = std::env::temp_dir().join(format!("studio-clone-{}", Uuid::new_v4()));
        let dir = root.join(studio_kit_ports::git_checkout::checkout_key(
            "studio-connection-1",
            "org/repo",
        ));
        std::fs::create_dir_all(dir.join(".git")).expect("git dir");
        std::fs::create_dir_all(dir.join("docs")).expect("docs dir");
        std::fs::write(dir.join("docs/adr.md"), "# Decision").expect("file");
        let svc = IngestService::new(
            Arc::new(NoSecrets),
            HashMap::new(),
            Arc::new(InMemoryGraphStore::default()),
            None,
            None,
            Some(root.clone()),
        );

        let files = svc
            .read_synced_clone("studio-connection-1", "org/repo")
            .await
            .expect("read");
        let other = svc
            .read_synced_clone("studio-connection-2", "org/repo")
            .await
            .expect("read");
        let reader: &dyn crate::artifact_ingest::port::RepoFileReader = &svc;
        let one = reader
            .read_synced_clone_file("studio-connection-1", "org/repo", "docs/adr.md")
            .await
            .expect("read one");
        let absent = reader
            .read_synced_clone_file("studio-connection-1", "org/repo", "docs/missing.md")
            .await
            .expect("read one");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(
            one.as_deref(),
            Some("# Decision"),
            "one file reads as the whole walk read it"
        );
        assert_eq!(absent, None);

        assert_eq!(
            files,
            vec![("docs/adr.md".to_string(), "# Decision".to_string())]
        );
        assert!(
            other.is_empty(),
            "another connection's clone is not this one"
        );
    }

    #[tokio::test]
    async fn a_failed_clone_is_said_until_one_succeeds() {
        use super::super::port::RepoFileReader;
        let (svc, _, _) = service();
        assert_eq!(svc.clone_failure("conn", "org/repo").await, None);
        svc.note_clone(
            "conn",
            "org/repo",
            Some("the last clone failed: Permission denied".into()),
        );
        assert_eq!(
            svc.clone_failure("conn", "org/repo").await.as_deref(),
            Some("the last clone failed: Permission denied")
        );
        assert_eq!(
            svc.clone_failure("conn", "org/other").await,
            None,
            "only that repository"
        );
        svc.note_clone("conn", "org/repo", None);
        assert_eq!(svc.clone_failure("conn", "org/repo").await, None);
    }

    #[tokio::test]
    async fn an_unwritable_volume_is_the_reason_for_every_repository() {
        use super::super::port::RepoFileReader;
        let (svc, _, _) = service();
        let svc = svc.with_work_root_failure(Some("the clone volume /c cannot be written".into()));
        assert_eq!(
            svc.clone_failure("any", "org/repo").await.as_deref(),
            Some("the clone volume /c cannot be written")
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn a_writable_volume_passes_the_probe_and_keeps_nothing() {
        let dir = scratch("probe-ok");
        assert_eq!(writable(&dir), None);
        assert_eq!(
            std::fs::read_dir(&dir).expect("read").count(),
            0,
            "the probe is removed"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_volume_that_cannot_be_written_fails_the_probe() {
        let dir = scratch("probe-missing");
        let missing = dir.join("not-there");
        let why = writable(&missing).expect("a directory that does not exist cannot be written");
        assert!(why.contains("cannot be written"), "{why}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Findings a Spec Quality run records itself. A forward to the method the
/// REST `POST /quality` uses, so both writers produce the same nodes.
#[async_trait::async_trait]
impl super::port::SpecFindingWriter for IngestService {
    async fn write_spec_findings(
        &self,
        ctx: &SecurityContext,
        findings: &[QualityFinding],
        duplicates: &[QualityLink],
        workspace_id: Option<&str>,
        project_id: Option<&str>,
    ) -> anyhow::Result<(usize, usize)> {
        self.upsert_quality(ctx, findings, duplicates, &[], workspace_id, project_id)
            .await
    }

    async fn forget_spec_findings(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        subjects: &[String],
    ) -> anyhow::Result<usize> {
        self.forget_findings(ctx, scope, subjects).await
    }
}

#[async_trait::async_trait]
impl super::port::MappingDecisionStore for IngestService {
    async fn record_decision(
        &self,
        ctx: &SecurityContext,
        decision: &MappingDecision,
    ) -> anyhow::Result<(String, serde_json::Value)> {
        let node = self.record_mapping_decision(ctx, decision).await?;
        Ok((node.instance_id, node.value))
    }

    async fn list_decisions(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<(String, serde_json::Value)>> {
        Ok(self
            .list_mapping_decisions(ctx, scope)
            .await?
            .into_iter()
            .map(|n| (n.instance_id, n.value))
            .collect())
    }
}

#[cfg(test)]
mod project_checkout_tests {
    use std::path::Path;
    use std::process::Command;

    use super::*;
    use crate::artifact_ingest::graph::InMemoryGraphStore;
    use crate::artifact_ingest::port::{CheckoutLayout, ProjectCheckout};
    use studio_kit_ports::sources::ProjectSource;

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?}");
    }

    fn service(root: &Path, legacy: &Path) -> IngestService {
        IngestService::new(
            Arc::new(super::prune_tests::NoSecrets),
            HashMap::new(),
            Arc::new(InMemoryGraphStore::default()),
            None,
            Some(root.to_path_buf()),
            Some(legacy.to_path_buf()),
        )
    }

    fn source(full_path: &str, dir: &str) -> ProjectSource {
        ProjectSource {
            full_path: full_path.into(),
            dir: dir.into(),
            ..Default::default()
        }
    }

    fn repo_at(dir: &Path) {
        std::fs::create_dir_all(dir).expect("dir");
        run_git(dir, &["init", "-q"]);
        std::fs::write(dir.join("README.md"), "one\n").expect("write");
        run_git(dir, &["add", "."]);
        run_git(dir, &["commit", "-q", "-m", "one"]);
    }

    /// The stand's two sources: one pinned to a deleted branch, one whose
    /// repository the host does not show. Both say why on Sources and IDE,
    /// now from the sync, the server's only fetch of a project source.
    #[test]
    fn a_clone_that_failed_on_the_source_says_why() {
        use crate::artifact_ingest::port::CloneCause;
        let gone = clone_failure_cause(
            "git clone failed (exit status: 128): warning: Could not find remote branch AndrejK666/product-infra-gdl to clone.\nfatal: Remote branch AndrejK666/product-infra-gdl not found in upstream origin",
            "AndrejK666/product-infra-gdl",
        )
        .expect("a deleted branch");
        assert_eq!(gone.cause, CloneCause::BranchNotFound);
        assert_eq!(gone.detail, "AndrejK666/product-infra-gdl");
        let missing = clone_failure_cause(
            "git clone failed (exit status: 128): remote: Repository not found.",
            "main",
        )
        .expect("a repository the host does not show");
        assert_eq!(missing.cause, CloneCause::RepositoryNotFound);
        assert!(clone_failure_cause("the clone task timed out", "main").is_none());
    }

    #[test]
    fn the_checkout_path_never_leaves_the_root() {
        let root = Path::new("/w");
        assert_eq!(
            checkout_path(root, "p1", "app"),
            Some(root.join("p1").join("app"))
        );
        assert_eq!(
            checkout_path(root, " p1 ", "a/b"),
            Some(root.join("p1").join("a/b"))
        );
        for (project, dir) in [
            ("", "app"),
            ("p1", ""),
            ("../p1", "app"),
            ("p/1", "app"),
            ("p1", "../app"),
            ("p1", "a//b"),
            ("p1", "/etc"),
        ] {
            assert_eq!(checkout_path(root, project, dir), None, "{project} {dir}");
        }
    }

    /// The project is one plain segment and so is every part of the
    /// directory: the root itself, or a path that names another project's
    /// checkout through it, is refused.
    #[test]
    fn the_checkout_path_is_one_project_and_plain_segments_under_it() {
        let root = Path::new("/w");
        for (project, dir) in [
            (".", "app"),
            (".", "p2/app"),
            ("..", "app"),
            (" . ", "app"),
            ("p\\1", "app"),
            ("p1:x", "app"),
            ("C:", "app"),
            ("p\u{0}1", "app"),
            ("p1", "."),
            ("p1", "./app"),
            ("p1", "a/./b"),
            ("p1", "a/.."),
            ("p1", "a\\..\\b"),
            ("p1", "\\etc"),
            ("p1", "app/"),
            ("p1", "c:/app"),
        ] {
            assert_eq!(
                checkout_path(root, project, dir),
                None,
                "{project:?} {dir:?}"
            );
        }
        assert_eq!(
            checkout_path(
                root,
                "0b3c2e1a-0000-4000-8000-000000000001",
                "group-app/sub_dir"
            ),
            Some(
                root.join("0b3c2e1a-0000-4000-8000-000000000001")
                    .join("group-app/sub_dir")
            )
        );
    }

    /// The IDE's checkout and the sync's are one directory, under the
    /// project; a legacy clone is read only while there is no such checkout.
    #[tokio::test]
    async fn a_source_is_read_from_the_project_checkout_before_a_legacy_clone() {
        let base = std::env::temp_dir().join(format!("checkout-{}", Uuid::new_v4()));
        let (root, legacy) = (base.join("workspaces"), base.join("artifacts"));
        let project = Uuid::new_v4();
        let svc = service(&root, &legacy);
        let app = source("acme/app", "app");

        assert_eq!(svc.source_checkout(project, &app, Some("ref")).await, None);

        let old = legacy.join(git_checkout::checkout_key("ref", "acme/app"));
        repo_at(&old);
        let found = svc
            .source_checkout(project, &app, Some("ref"))
            .await
            .expect("the legacy clone");
        assert_eq!(found.layout, CheckoutLayout::LegacySyncClone);
        assert_eq!(svc.source_checkout(project, &app, None).await, None);

        let here = root.join(project.to_string()).join("app");
        repo_at(&here);
        let found = svc
            .source_checkout(project, &app, Some("ref"))
            .await
            .expect("the project checkout");
        assert_eq!(found.layout, CheckoutLayout::Project);
        assert_eq!(found.dir, here);
        assert_eq!(found.commit.len(), 40);
        assert_eq!(
            found.read_file("README.md").await.expect("read").as_deref(),
            Some("one\n")
        );
        assert_eq!(
            found.authors(10).await.expect("authors"),
            vec![("t".to_owned(), 1)]
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A cluster names no workspaces root, so the project checkouts live on
    /// the clone volume, beside the legacy clones: one root, both layouts,
    /// and the project's checkout still wins.
    #[tokio::test]
    async fn the_clone_volume_holds_project_checkouts_beside_legacy_clones() {
        let volume = std::env::temp_dir().join(format!("clones-{}", Uuid::new_v4()));
        let project = Uuid::new_v4();
        let svc = service(&volume, &volume);
        let app = source("acme/app", "app");

        repo_at(&volume.join(git_checkout::checkout_key("ref", "acme/app")));
        let found = svc
            .source_checkout(project, &app, Some("ref"))
            .await
            .expect("the legacy clone");
        assert_eq!(found.layout, CheckoutLayout::LegacySyncClone);

        let here = volume.join(project.to_string()).join("app");
        assert_eq!(
            svc.project_checkout_path(&project.to_string(), "app"),
            Some(here.clone())
        );
        repo_at(&here);
        let found = svc
            .source_checkout(project, &app, Some("ref"))
            .await
            .expect("the project checkout");
        assert_eq!(found.layout, CheckoutLayout::Project);
        assert_eq!(found.dir, here);
        let _ = std::fs::remove_dir_all(&volume);
    }
}

// Its PostgreSQL comes from `test-support` (`crate::test_pg`).
#[cfg(all(test, feature = "test-support"))]
#[path = "org_scope_tests.rs"]
mod org_scope_tests;

#[cfg(test)]
#[path = "pr_links_tests.rs"]
mod pr_links_tests;

#[cfg(test)]
#[path = "item_comments_tests.rs"]
mod item_comments_tests;

#[cfg(test)]
#[path = "listing_cursor_tests.rs"]
mod listing_cursor_tests;
