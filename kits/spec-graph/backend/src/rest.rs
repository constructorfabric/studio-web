//! The routes under `/studio-spec-graph/v1`: a project's spec graph, its
//! checks, reviews, runs and findings.
//!
//! Every route takes `?project_id=` and first shows that the caller reaches the
//! project (`ProjectReach::project_workspace`, Application model's). The reads stay
//! open to whoever reaches it; the writes are refused by the kit registry's
//! shared check where the Spec graph kit does not apply (ADR-0071 §4).
//!
//! The kit's engine answers them from the project's repository, its graph and
//! what is set and decided for it. The jobs that ask a model go as the caller,
//! on a key of theirs (`crate::model_runs`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query};
use axum::http::{HeaderMap, HeaderValue};
use axum::{Extension, Router};
use serde::Serialize;
use serde_json::{Value, json};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::mcp::api_as;
use studio_kit_ports::models::{KeyOption, ModelProviders, no_key_message, not_offered};
use studio_kit_ports::project::{ProjectReach, ProjectSources, SnapshotAt};
use studio_kit_ports::reach::{NotReached, Reached};

use spec_graph_engine::explore;
use spec_graph_engine::rules::{Answer, Decided, Dismissal, Label, Origin};
use spec_graph_engine::storage::{Direction, StorageError};
use spec_graph_engine::stored::{metrics, stored_findings};

use crate::embed::Embedders;
use crate::graph::ProjectGraph;
use crate::jobs::Job;
use crate::model_runs::{self, Asked};
use crate::runs::{MODEL_FREE, Runs};
use crate::scope::{Folder, Found, MANIFESTS, Reading};
use crate::store::{Settings, Store, now};
use crate::work::{self, Commit, FromModels, Own, Project, never_written};

#[resource_error(gts_id!("cf.studio._.spec_graph.v1~"))]
pub struct SpecGraphError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// The longest a route waits for a run: under the gateway's 30 s.
const MAX_WAIT: u32 = 25;
/// How long a cancelled run is waited for: it hears of it at its next beat.
const CANCELLED: Duration = Duration::from_secs(4);
/// The longest note or reason kept with a finding, in characters.
const MAX_NOTE: usize = 2000;
/// Model reviews looked through for the latest of each branch.
const REVIEWS: u64 = 100;

pub struct State {
    pub embedders: Embedders,
    pub hub: Arc<ClientHub>,
    /// `None` where the gear has no database.
    pub store: Option<Store>,
}

impl State {
    fn store(&self) -> ApiResult<&Store> {
        self.store.as_ref().ok_or_else(|| {
            unavailable(
                "studio-spec-graph has no database: configure \
                 gears.studio-spec-graph.database (dbname studio_spec_graph)",
            )
        })
    }

    /// How the project is read; `None` when it is not set up.
    async fn settings(&self, project_id: Uuid) -> ApiResult<Option<Settings>> {
        self.store()?.settings(project_id).await.map_err(internal)
    }

    /// The project with what is set and decided for it.
    pub async fn project(&self, project_id: Uuid) -> ApiResult<Project> {
        let settings = self
            .settings(project_id)
            .await?
            .ok_or_else(|| not_set_up("project", "PUT /studio-spec-graph/v1/project first"))?;
        let reading = Reading::parse(&settings.scope).map_err(|e| {
            let again = format!("its documents cannot be read ({e}): set it up again");
            not_set_up("scope", &again)
        })?;
        let decided = self.store()?.decided(project_id).await.map_err(internal)?;
        Ok(Project {
            id: project_id,
            settings,
            reading,
            decided,
        })
    }

    async fn commit(
        &self,
        ctx: &SecurityContext,
        project: &Project,
        at: SnapshotAt<'_>,
    ) -> ApiResult<Option<Commit>> {
        let sources = self
            .hub
            .get::<dyn ProjectSources>()
            .map_err(|_| unavailable("projects' sources are not available in this deployment"))?;
        let source = &project.settings.source;
        let found = sources.snapshot(ctx, project.id, source, at).await;
        Ok(found
            .map_err(|e| unavailable(format!("reading the source `{source}`: {e:#}")))?
            .map(Commit))
    }

    /// The head of the project's branch, or of another.
    pub async fn head(
        &self,
        ctx: &SecurityContext,
        project: &Project,
        branch: Option<&str>,
    ) -> ApiResult<Commit> {
        let named = branch.map(str::trim).filter(|b| !b.is_empty());
        let branch = named.unwrap_or(&project.settings.branch);
        let found = self.commit(ctx, project, SnapshotAt::Branch(branch));
        found.await?.ok_or_else(|| {
            let source = &project.settings.source;
            let why =
                format!("the source `{source}` has no branch `{branch}`, or was never synced");
            invalid("branch", why)
        })
    }

    /// What the repository itself says, as last synced: the screens that show
    /// settings do not wait for its host.
    async fn own(&self, ctx: &SecurityContext, project: &Project) -> ApiResult<Own> {
        let commit = self.commit(ctx, project, SnapshotAt::Synced).await?;
        let own = Own::read(commit, project.decided.clone()).await;
        own.map_err(internal)
    }

    /// How requirements are traced, for the project's page; it can do without.
    pub async fn keep_trace(&self, project_id: Uuid, said: &Value) {
        let (Some(store), Some(trace)) = (&self.store, said.get("trace")) else {
            return;
        };
        if let Err(error) = store.keep_trace(project_id, trace).await {
            tracing::warn!(%project_id, "studio-spec-graph: the trace mode was not kept: {error:#}");
        }
    }

    /// The project as the routes answer it.
    fn shown(project_id: Uuid, s: &Settings) -> Value {
        json!({
            "project_id": project_id,
            "tenant": project_id,
            "name": s.source,
            "repository": {"ref": s.branch},
            "scope": s.scope,
            "trace": s.trace,
        })
    }
}

// ── errors and checks ─────────────────────────────────────────────────────

fn invalid(field: &str, why: impl Into<String>) -> CanonicalError {
    SpecGraphError::invalid_argument()
        .with_field_violation(field, why.into(), "INVALID")
        .create()
}

fn unavailable(why: impl Into<String>) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(why.into())
        .create()
}

fn internal(e: anyhow::Error) -> CanonicalError {
    CanonicalError::internal(format!("{e:#}")).create()
}

fn not_set_up(what: &str, why: &str) -> CanonicalError {
    SpecGraphError::failed_precondition()
        .with_precondition_violation(
            what,
            format!("the project is not set up for the spec graph: {why}"),
            "NOT_SET_UP",
        )
        .create()
}

/// What stopped the engine: the caller's repository, or this backend.
fn unread(e: anyhow::Error) -> CanonicalError {
    match work::unreadable(&e) {
        Some(e) => invalid("repository", e.to_string()),
        None => internal(e),
    }
}

fn parse_project(raw: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(raw.trim())
        .map_err(|_| invalid("project_id", format!("`{}` is not a uuid", raw.trim())))
}

fn no_project() -> CanonicalError {
    SpecGraphError::not_found("no such project, or not one the caller reaches")
        .with_resource("project")
        .create()
}

/// The project, after showing the caller reaches it: one answer for a project
/// that does not exist and one that is not theirs. This is every route's
/// check: the reads stay open to whoever reaches the project (ADR-0071 §4),
/// and the kit claims the writes and the MCP tools (`with_claimed_routes`).
async fn reach(st: &State, ctx: &SecurityContext, raw: &str) -> ApiResult<Uuid> {
    let project_id = parse_project(raw)?;
    let docs = st
        .hub
        .get::<dyn ProjectReach>()
        .map_err(|_| unavailable("the documents gear is not part of this deployment"))?;
    docs.project_workspace(ctx, project_id)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        .ok_or_else(no_project)?;
    Ok(project_id)
}

/// `owner/name` of the project's source the graph reads (`ProjectSource::dir`
/// is the source's name in the Git proxy). Best effort: `None` when the
/// source is gone, or the config is not read.
async fn repository_of(
    st: &State,
    ctx: &SecurityContext,
    project_id: Uuid,
    name: &str,
) -> Option<String> {
    let sources = st
        .hub
        .get::<dyn ProjectSources>()
        .ok()?
        .sources(ctx, project_id)
        .await?;
    sources
        .into_iter()
        .find(|s| s.dir == name)
        .map(|s| s.full_path)
}

/// Where the documents of the project's source `source` are (its name in the
/// Git proxy; the first source when `None`), read off the server's checkout of
/// it. Best effort: a source never synced, or a config the caller does not
/// read, has none, and proposes `docs`.
async fn found(st: &State, ctx: &SecurityContext, project_id: Uuid, source: Option<&str>) -> Found {
    let nothing = |source: &str| Found::read(&[], None, source);
    let Ok(sources) = st.hub.get::<dyn ProjectSources>() else {
        return nothing("");
    };
    let source = match source {
        Some(name) => name.to_owned(),
        None => match sources.sources(ctx, project_id).await {
            Some(all) if !all.is_empty() => all[0].dir.clone(),
            _ => return nothing(""),
        },
    };
    let Ok(Some(tree)) = sources.synced_tree(ctx, project_id, &source).await else {
        return nothing(&source);
    };
    let kept = MANIFESTS.map(str::to_owned);
    let texts = sources.synced_texts(ctx, project_id, &source, &tree.commit, &kept);
    let texts = texts.await.unwrap_or_default();
    // in the order asked: the first found wins
    let registry = texts.first().map(|(_, text)| text.as_str());
    Found::read(&tree.files, registry, &source)
}

fn caller(headers: &HeaderMap) -> Option<HeaderValue> {
    headers.get(axum::http::header::AUTHORIZATION).cloned()
}

fn idempotency_key(headers: &HeaderMap) -> Option<String> {
    let key = headers.get("Idempotency-Key")?.to_str().ok()?.trim();
    (!key.is_empty()).then(|| key.chars().take(200).collect())
}

/// A run's or a review's part a DTO carries as it is.
fn field(v: &mut Value, key: &str) -> Value {
    v.get_mut(key).map(Value::take).unwrap_or_default()
}

fn count_of(v: &Value, key: &str) -> u32 {
    let n = v.get(key).and_then(Value::as_u64);
    n.map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// A page's length, as the lists say it.
fn total(items: &[Value]) -> u32 {
    u32::try_from(items.len()).unwrap_or(u32::MAX)
}

fn items_of(v: &Value, key: &str) -> Vec<Value> {
    v.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

// ── DTOs ──────────────────────────────────────────────────────────────────

#[derive(serde::Deserialize)]
pub struct ProjectQuery {
    pub project_id: String,
}

#[derive(serde::Deserialize)]
pub struct FindingsQuery {
    pub project_id: String,
    pub limit: Option<u32>,
    pub dismissed: Option<bool>,
}

#[derive(serde::Deserialize)]
pub struct RunQuery {
    pub project_id: String,
    pub wait: Option<u32>,
}

#[derive(serde::Deserialize)]
pub struct KeyQuery {
    pub project_id: String,
    pub key: String,
}

#[derive(serde::Deserialize)]
pub struct FactsQuery {
    pub project_id: String,
    pub key: Option<String>,
    pub query: Option<String>,
    pub limit: Option<u32>,
}

#[derive(serde::Deserialize)]
pub struct NodeQuery {
    pub project_id: String,
    pub key: String,
    pub direction: Option<String>,
    /// Edge type names, comma-separated: only those are followed.
    pub edges: Option<String>,
}

#[derive(serde::Deserialize)]
pub struct SubgraphQuery {
    pub project_id: String,
    pub key: String,
    pub depth: Option<u32>,
    /// Node type names, comma-separated: only those of what is found.
    pub types: Option<String>,
    /// Edge type names, comma-separated: only those are followed.
    pub edges: Option<String>,
    pub limit: Option<u32>,
}

#[derive(serde::Deserialize)]
pub struct LinksQuery {
    pub project_id: String,
    /// Edge type names, comma-separated.
    pub edges: String,
    pub limit: Option<u32>,
}

#[derive(serde::Deserialize)]
pub struct OverviewQuery {
    pub project_id: String,
    /// Node type names, comma-separated; every type but sections, facts and concepts when absent.
    pub types: Option<String>,
    pub limit: Option<u32>,
}

#[derive(serde::Deserialize)]
pub struct RunListQuery {
    pub project_id: String,
    pub job: Option<String>,
    pub limit: Option<u32>,
}

#[derive(serde::Deserialize)]
pub struct CalibrationQuery {
    pub project_id: String,
    pub rule: Option<String>,
}

/// How the project is read: which of its sources, at which branch, and which
/// documents: folders of them (`--docs-root docs --docs-root architecture
/// --name LABEL`), parts of the repository with a `docs/` of their own
/// (`gears/a gears/b`), or both.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphProjectRequest {
    /// The source's name (`GET /studio-git/v1/sources`); the first when absent.
    pub source: Option<String>,
    /// The branch to read; the source's own when absent.
    pub branch: Option<String>,
    /// The documents; when absent or blank, `proposed_scope`.
    pub scope: Option<String>,
}

/// The project as it is set up for the spec graph.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphProjectDto {
    pub project_id: String,
    /// It is set up.
    pub registered: bool,
    /// `{tenant, name, repository {ref}, scope, trace}`, or null.
    pub project: Value,
    /// The repository the graph reads, as the provider names it (`owner/name`),
    /// from the project's source; null when the source is no longer among the
    /// project's. A pull request of another repository is not this graph's.
    pub repository: Option<String>,
    /// The scope a setup with none takes, for the source the graph reads (the
    /// first source before setup): the chosen ones of `folders`
    /// (`--docs-root docs --name shop gears/pay`), else `docs`.
    pub proposed_scope: String,
    /// The folders of documents the repository has, as last synced: named as
    /// such, or by its CyPilot registry.
    pub folders: Vec<SpecGraphFolderDto>,
    /// Deprecated, always null: the kit runs the jobs with a model itself.
    pub service: Value,
}

/// A folder of a repository's documents. In a scope, `gears/pay/docs` is
/// `gears/pay`, and any other is a `--docs-root`.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphFolderDto {
    pub path: String,
    /// The Markdown files in it.
    pub documents: u32,
    /// The PRDs, designs, features and decisions among them.
    pub specs: u32,
    /// It is in `proposed_scope`.
    pub chosen: bool,
}

impl From<Folder> for SpecGraphFolderDto {
    fn from(f: Folder) -> Self {
        Self {
            path: f.path,
            documents: f.documents,
            specs: f.specs,
            chosen: f.chosen,
        }
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphCheckRequest {
    /// Another branch than the project's.
    pub branch: Option<String>,
}

/// Every deterministic finding now, one entry per document, each finding in
/// the shape Studio keeps under `spec_finding` `details.findings[]`.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphCheckDto {
    pub revision: String,
    pub count: u32,
    pub blocking: u32,
    pub dismissed: u32,
    pub documents: Vec<Value>,
    /// The dismissed findings, in the same shape: each with its `decision`
    /// `{decision, reason, by, at, from}`.
    pub dismissed_documents: Vec<Value>,
    /// The judges' stored findings whose passages read differently now, in the
    /// same shape: not counted.
    pub outdated_documents: Vec<Value>,
    /// The ids of the findings the graph does not hold yet: an index adds them.
    pub not_in_graph: Vec<String>,
    /// The judges' stored findings among them: `{shown, stale, revision}`.
    pub judged: Option<Value>,
}

/// The findings stored in the project's graph, one entry per document.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphFindingListDto {
    pub items: Vec<Value>,
    pub total: u32,
    pub dismissed: u32,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphReviewRequest {
    /// The pull request's base branch.
    pub base: String,
    /// Its head branch.
    pub head: String,
    /// Also the model's rules (contradictions): a run, minutes and model cost.
    pub model: Option<bool>,
    /// The key its questions go out on, an id of `GET /studio-llm/v1/keys`;
    /// the first of the caller's when absent.
    pub key: Option<String>,
}

/// A pull request's review: the findings it brings and the threads to post
/// (`review`), or, with the model, the run that computes them (`run`).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphReviewDto {
    pub review: Value,
    pub run: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphRunRequest {
    /// `index`, `prepare` (the facts and embeddings a model review reads, made ahead),
    /// `contradictions` or `realization`.
    pub job: String,
    /// The job's options: `facts` (index; `false` asks no model), `cap`
    /// (contradictions; the pairs judged at most: 150 when absent, up to 2000).
    pub params: Option<Value>,
    /// The key a job with a model asks on, an id of `GET /studio-llm/v1/keys`;
    /// the first of the caller's when absent.
    pub key: Option<String>,
}

/// A project's runs, newest first; a running one with its `progress`.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphRunListDto {
    pub items: Vec<Value>,
    pub total: u32,
}

/// The latest review of each pull request branch: `{kind: review|model, base, head, head_rev,
/// at, result | run}`, newest first.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphReviewListDto {
    pub items: Vec<Value>,
    pub total: u32,
}

/// A run: `{id, job, state, revision, progress, result, error}`, one with a model also
/// with its `model` (`provider/model`).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphRunDto {
    pub run: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphDecisionRequest {
    /// `confirmed` or `dismissed`.
    pub decision: String,
    /// The finding's rule: the decision is also a label for its calibration.
    pub rule: String,
    pub note: Option<String>,
}

/// The decision as Application model recorded it, and the label kept for the rule.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphDecisionDto {
    pub decision: Value,
    pub label: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphLabelRequest {
    /// `real`, `not` or `unsure`.
    pub verdict: String,
    pub rule: String,
    pub note: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphLabelDto {
    pub label: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphSearchRequest {
    pub query: String,
    /// Node types (`section`, `requirement`, …); every type when absent.
    pub types: Option<Vec<String>>,
    pub limit: Option<u32>,
}

/// The answer as the engine gives it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SpecGraphAnswerDto {
    pub answer: Value,
}

/// A project's profile overrides: how its repository maps onto the spec graph's model (document
/// kinds, id grammar, code marker languages, vocabulary, anchors, trace mode), over its preset.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphProfileRequest {
    /// The overrides, as an object; an empty object clears them.
    pub overrides: Value,
}

/// A project's rule overrides: `{rule, gate}` or `{rule, enabled}`.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphRulesRequest {
    /// The overrides, as a list; an empty list clears them.
    pub rules: Value,
}

/// What to work out from the repository.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SpecGraphProfileInferRequest {
    /// Also run the rules under the proposed profile and answer what would change (default true).
    pub effect: Option<bool>,
}

// ── handlers ──────────────────────────────────────────────────────────────

/// The project's page: what is set, and what a set-up would propose.
async fn project_page(
    st: &State,
    ctx: &SecurityContext,
    project_id: Uuid,
    settings: Option<&Settings>,
) -> SpecGraphProjectDto {
    let source = settings.map(|s| s.source.as_str());
    let repository = match source {
        Some(name) => repository_of(st, ctx, project_id, name).await,
        None => None,
    };
    let found = found(st, ctx, project_id, source).await;
    SpecGraphProjectDto {
        project_id: project_id.to_string(),
        registered: settings.is_some(),
        project: settings.map_or(Value::Null, |s| State::shown(project_id, s)),
        repository,
        proposed_scope: found.scope(),
        folders: found.folders.into_iter().map(Into::into).collect(),
        service: Value::Null,
    }
}

async fn get_project(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphProjectDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let settings = st.settings(project_id).await?;
    Ok(Json(
        project_page(&st, &ctx, project_id, settings.as_ref()).await,
    ))
}

async fn upsert_project(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphProjectRequest>,
) -> ApiResult<JsonBody<SpecGraphProjectDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let before = st.settings(project_id).await?;
    // The project's Git sources as the caller reads them.
    let api = api_as(caller(&headers)).ok_or_else(|| {
        unavailable("studio-mcp is not running here, or the request has no token")
    })?;
    let sources = api
        .get(
            "/studio-git/v1/sources",
            &[("project_id".to_owned(), project_id.to_string())],
        )
        .await
        .map_err(|e| unavailable(format!("reading the project's sources: {}", e.0)))?;
    let items = items_of(&sources, "items");
    let text = |s: &Value, key: &str| s.get(key).and_then(Value::as_str).map(str::to_owned);
    let source = match &req.source {
        Some(name) => items
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some(name.as_str())),
        None => items.first(),
    }
    .ok_or_else(|| {
        invalid(
            "source",
            match &req.source {
                Some(n) => format!("the project has no source `{n}`"),
                None => "the project has no Git source".to_owned(),
            },
        )
    })?;
    let name = text(source, "name").ok_or_else(|| unavailable("the source has no name"))?;
    let given = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let branch = given(req.branch).or_else(|| text(source, "branch"));
    // No scope named: the one its files propose.
    let scope = match given(req.scope) {
        Some(scope) => scope,
        None => found(&st, &ctx, project_id, Some(&name)).await.scope(),
    };
    Reading::parse(&scope).map_err(|e| invalid("scope", e))?;
    let settings = Settings {
        source: name,
        branch: branch.unwrap_or_else(|| "main".to_owned()),
        scope,
        ..before.unwrap_or_default()
    };
    let store = st.store()?;
    store
        .register(project_id, &settings)
        .await
        .map_err(internal)?;
    Ok(Json(
        project_page(&st, &ctx, project_id, Some(&settings)).await,
    ))
}

async fn run_check(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphCheckRequest>,
) -> ApiResult<JsonBody<SpecGraphCheckDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    let commit = st.head(&ctx, &project, req.branch.as_deref()).await?;
    let own_branch = req
        .branch
        .as_ref()
        .is_none_or(|b| *b == project.settings.branch);
    // without a graph there is nothing of the models' to show
    let from_models = match ProjectGraph::of(&st.hub, ctx, project_id) {
        Some(graph) => FromModels::read(&graph).await.map_err(refused)?,
        None => FromModels::default(),
    };
    let mut said = work::checked(project, commit, from_models)
        .await
        .map_err(unread)?;
    if own_branch {
        st.keep_trace(project_id, &said).await;
    }
    Ok(Json(SpecGraphCheckDto {
        revision: field(&mut said, "revision")
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        count: count_of(&said, "count"),
        blocking: count_of(&said, "blocking"),
        dismissed: count_of(&said, "dismissed"),
        documents: items_of(&said, "documents"),
        dismissed_documents: items_of(&said, "dismissed_documents"),
        outdated_documents: items_of(&said, "outdated_documents"),
        not_in_graph: items_of(&said, "not_in_graph")
            .iter()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect(),
        judged: Some(field(&mut said, "judged")),
    }))
}

async fn list_findings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<FindingsQuery>,
) -> ApiResult<JsonBody<SpecGraphFindingListDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    let decided = st.own(&ctx, &project).await?.decided;
    let graph = graph_of(&st, ctx, project_id)?;
    let limit = q.limit.unwrap_or(200).min(500) as usize;
    let stored = match stored_findings(&graph, &decided, limit).await {
        Ok(stored) => serde_json::to_value(stored).map_err(|e| internal(e.into()))?,
        // never indexed
        Err(e) if never_written(&e) => Value::Null,
        Err(e) => return Err(refused(e)),
    };
    let listed = if q.dismissed == Some(true) {
        "dismissed_documents"
    } else {
        "documents"
    };
    Ok(Json(SpecGraphFindingListDto {
        items: items_of(&stored, listed),
        total: count_of(&stored, "count"),
        dismissed: count_of(&stored, "dismissed"),
    }))
}

async fn run_review(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphReviewRequest>,
) -> ApiResult<JsonBody<SpecGraphReviewDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let (base, head) = (req.base.trim(), req.head.trim());
    if base.is_empty() || head.is_empty() {
        let field = if base.is_empty() { "base" } else { "head" };
        return Err(invalid(field, "the pull request's branch"));
    }
    let project = st.project(project_id).await?;
    if req.model.unwrap_or(false) {
        // a branch that cannot be read is said now
        for branch in [base, head] {
            st.head(&ctx, &project, Some(branch)).await?;
        }
        let params = json!({"base": base, "head": head});
        let key = req.key.as_deref();
        let run = ask(&st, &ctx, &headers, &project, (Job::Review, params, key)).await?;
        return Ok(Json(SpecGraphReviewDto {
            review: Value::Null,
            run,
        }));
    }
    let started = Instant::now();
    let at_base = st.head(&ctx, &project, Some(base)).await?;
    let at_head = st.head(&ctx, &project, Some(head)).await?;
    let mut review = work::reviewed(project, at_base, at_head)
        .await
        .map_err(unread)?;
    review["project"] = json!(project_id);
    review["seconds"] = json!((started.elapsed().as_secs_f64() * 10.0).round() / 10.0);
    let (at, written) = now();
    let record = json!({
        "kind": "review",
        "base": base,
        "head": head,
        "head_rev": review["head"],
        "at": written,
        "result": review,
    });
    st.store()?
        .keep_review(project_id, head, at, record)
        .await
        .map_err(internal)?;
    Ok(Json(SpecGraphReviewDto {
        review,
        run: Value::Null,
    }))
}

/// The project's background runs in this backend; `None` where it keeps none.
async fn own_runs(st: &State, ctx: &SecurityContext, project_id: Uuid) -> ApiResult<Option<Runs>> {
    let reached: Reached = studio_kit_ports::reach::reach(&st.hub, ctx, project_id)
        .await
        .map_err(|e| match e {
            NotReached::Refused(_) => no_project(),
            NotReached::Unavailable(why) => unavailable(why),
        })?;
    Ok(Runs::of(&st.hub, reached))
}

/// The key a job is to ask on, one of the caller's.
async fn key_of(
    providers: &dyn ModelProviders,
    ctx: &SecurityContext,
    chosen: Option<&str>,
) -> ApiResult<KeyOption> {
    let mut keys = providers.available_keys(ctx).await;
    let chosen = chosen.map(str::trim).filter(|k| !k.is_empty());
    let at = match chosen {
        Some(id) => keys.iter().position(|k| k.id == id),
        None => (!keys.is_empty()).then_some(0),
    };
    match (at, chosen) {
        (Some(at), _) => Ok(keys.swap_remove(at)),
        (None, Some(id)) => Err(invalid("key", not_offered(id))),
        (None, None) => Err(SpecGraphError::failed_precondition()
            .with_precondition_violation("key", no_key_message("model"), "NO_MODEL_KEY")
            .create()),
    }
}

/// Starts a job that asks a model, as the caller and on a key of theirs.
async fn ask(
    st: &Arc<State>,
    ctx: &SecurityContext,
    headers: &HeaderMap,
    project: &Project,
    (job, params, key): (Job, Value, Option<&str>),
) -> ApiResult<Value> {
    let providers = st.hub.get::<dyn ModelProviders>();
    let providers =
        providers.map_err(|_| unavailable("no model provider is part of this deployment"))?;
    let key = key_of(&*providers, ctx, key).await?;
    let store = st.store()?;
    if store.going(project.id).await.map_err(internal)?.len() >= model_runs::WAITING {
        return Err(SpecGraphError::failed_precondition()
            .with_precondition_violation(
                "run",
                "too many runs of this project wait already: start this when they end",
                "RUNS_WAITING",
            )
            .create());
    }
    let asked = Asked {
        ctx: ctx.clone(),
        project: project.id,
        job,
        params,
        key,
        providers,
        idempotency_key: idempotency_key(headers),
        index_runs: own_runs(st, ctx, project.id).await?,
    };
    let run = model_runs::start(st, store, asked).await;
    run.map_err(internal)
}

async fn start_run(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphRunRequest>,
) -> ApiResult<JsonBody<SpecGraphRunDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let job = Job::named(&req.job).ok_or_else(|| {
        let known = "index, prepare, contradictions or realization";
        invalid("job", known)
    })?;
    let project = st.project(project_id).await?;
    let params = req.params.unwrap_or_else(|| json!({}));
    // as the caller: a branch that cannot be read is said now
    let head = st.head(&ctx, &project, None).await?;
    if job != Job::Index || params.get("facts") != Some(&json!(false)) {
        let key = req.key.as_deref();
        let run = ask(&st, &ctx, &headers, &project, (job, params, key)).await?;
        return Ok(Json(SpecGraphRunDto { run }));
    }
    // both would write the graph
    if !st
        .store()?
        .going(project_id)
        .await
        .map_err(internal)?
        .is_empty()
    {
        return Err(SpecGraphError::failed_precondition()
            .with_precondition_violation(
                "run",
                "a run with a model is working on the project's graph: start this when it ends",
                "MODEL_RUN_GOING",
            )
            .create());
    }
    let runs = own_runs(&st, &ctx, project_id)
        .await?
        .ok_or_else(|| unavailable("background work is not available in this deployment"))?;
    let key = idempotency_key(&headers);
    let run = runs
        .start(head.0.commit(), params, key.as_deref())
        .await
        .map_err(internal)?;
    Ok(Json(SpecGraphRunDto { run }))
}

fn no_run() -> CanonicalError {
    SpecGraphError::not_found("no such run for this project")
        .with_resource("run")
        .create()
}

fn parse_run(raw: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(raw.trim()).map_err(|_| no_run())
}

async fn get_run(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Path(run_id): Path<String>,
    Query(q): Query<RunQuery>,
) -> ApiResult<JsonBody<SpecGraphRunDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let run_id = parse_run(&run_id)?;
    let wait = Duration::from_secs(q.wait.unwrap_or(0).min(MAX_WAIT).into());
    let asked = model_runs::get(st.store()?, project_id, run_id, wait).await;
    if let Some(run) = asked.map_err(internal)? {
        return Ok(Json(SpecGraphRunDto { run }));
    }
    let runs = own_runs(&st, &ctx, project_id).await?.ok_or_else(no_run)?;
    let run = runs.get(run_id, wait).await.map_err(internal)?;
    let run = run.ok_or_else(no_run)?;
    Ok(Json(SpecGraphRunDto { run }))
}

/// Newest first. All write times alike: RFC 3339, in UTC.
fn newest_first(items: &mut [Value], by: &str) {
    let at = |v: &Value| v.get(by).and_then(Value::as_str).unwrap_or("").to_owned();
    items.sort_by_cached_key(|v| std::cmp::Reverse(at(v)));
}

async fn list_runs(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<RunListQuery>,
) -> ApiResult<JsonBody<SpecGraphRunListDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let limit = q.limit.unwrap_or(20).min(100);
    let job = q.job.filter(|j| !j.is_empty());
    let mut items = Vec::new();
    if job.as_deref().is_none_or(|j| j == MODEL_FREE)
        && let Some(runs) = own_runs(&st, &ctx, project_id).await?
    {
        items = runs.list(limit.into()).await.map_err(internal)?;
    }
    let store = st.store()?;
    store.going(project_id).await.map_err(internal)?;
    let asked = store.runs(project_id, job.as_deref(), limit.into()).await;
    items.extend(asked.map_err(internal)?.iter().map(model_runs::shown));
    newest_first(&mut items, "created");
    items.truncate(limit as usize);
    let total = total(&items);
    Ok(Json(SpecGraphRunListDto { items, total }))
}

async fn list_reviews(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphReviewListDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let store = st.store()?;
    let mut items = store.reviews(project_id).await.map_err(internal)?;
    store.going(project_id).await.map_err(internal)?;
    let asked = store
        .runs(project_id, Some(Job::Review.name()), REVIEWS)
        .await;
    items.extend(model_runs::reviews(&asked.map_err(internal)?));
    newest_first(&mut items, "at");
    let total = total(&items);
    Ok(Json(SpecGraphReviewListDto { items, total }))
}

async fn cancel_run(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Path(run_id): Path<String>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphRunDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let run_id = parse_run(&run_id)?;
    let store = st.store()?;
    let known = store.run(project_id, run_id).await.map_err(internal)?;
    if known.is_some() {
        let cancelled = store.cancel_run(project_id, run_id).await;
        cancelled.map_err(internal)?;
        let run = model_runs::get(store, project_id, run_id, CANCELLED).await;
        let run = run.map_err(internal)?.ok_or_else(no_run)?;
        return Ok(Json(SpecGraphRunDto { run }));
    }
    let runs = own_runs(&st, &ctx, project_id).await?.ok_or_else(no_run)?;
    let run = runs.cancel(run_id).await.map_err(internal)?;
    let run = run.ok_or_else(no_run)?;
    Ok(Json(SpecGraphRunDto { run }))
}

fn is_fingerprint(fingerprint: &str) -> ApiResult<()> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if fingerprint.is_empty() || fingerprint.len() > 128 || !fingerprint.chars().all(plain) {
        return Err(invalid("fingerprint", "the finding's id"));
    }
    Ok(())
}

/// What a decision names: a finding by its fingerprint, and its rule.
fn finding(fingerprint: &str, rule: &str) -> ApiResult<()> {
    is_fingerprint(fingerprint)?;
    if rule.trim().is_empty() {
        return Err(invalid("rule", "the finding's rule"));
    }
    Ok(())
}

fn note(field: &str, text: Option<String>) -> ApiResult<String> {
    let text = text.map(|t| t.trim().to_owned()).unwrap_or_default();
    if text.chars().count() > MAX_NOTE {
        let why = format!("at most {MAX_NOTE} characters");
        return Err(invalid(field, why));
    }
    Ok(text)
}

/// Keeps a label for the project.
async fn keep_label(
    st: &State,
    ctx: &SecurityContext,
    project_id: Uuid,
    label: (&str, String, Answer, String),
) -> ApiResult<Value> {
    let (fingerprint, rule, verdict, note) = label;
    let label = Label {
        fingerprint: fingerprint.to_owned(),
        rule: rule.trim().to_owned(),
        verdict,
        note,
        by: Some(ctx.subject_id().to_string()),
        at: Some(now().1),
        from: Origin::Service,
    };
    let kept = st.store()?.label(project_id, &label).await;
    kept.map_err(internal)?;
    serde_json::to_value(label).map_err(|e| internal(e.into()))
}

async fn decide_finding(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(fingerprint): Path<String>,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphDecisionRequest>,
) -> ApiResult<JsonBody<SpecGraphDecisionDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let verdict = match req.decision.as_str() {
        "confirmed" => Answer::Real,
        "dismissed" => Answer::Not,
        _ => return Err(invalid("decision", "confirmed or dismissed")),
    };
    finding(&fingerprint, &req.rule)?;
    let note = note("note", req.note.clone())?;
    st.project(project_id).await?;
    // The decision is Application model's (the kit requires it): one decision table
    // for every finding a project's people decide.
    let api = api_as(caller(&headers)).ok_or_else(|| {
        unavailable("studio-mcp is not running here, or the request has no token")
    })?;
    let decision = api
        .post(
            &format!("/studio-documents/v1/project-domain-model/findings/{fingerprint}/decision"),
            &[],
            &json!({"project_id": project_id.to_string(), "decision": req.decision, "note": req.note}),
        )
        .await
        .map_err(|e| invalid("decision", e.0))?;
    // Kept here too: a label calibrates the rule, and a dismissal leaves the
    // finding out of checks and reviews.
    let given = (&*fingerprint, req.rule, verdict, note.clone());
    let label = keep_label(&st, &ctx, project_id, given).await?;
    if req.decision == "dismissed" {
        let dismissal = Dismissal {
            fingerprint,
            reason: note,
            by: Some(ctx.subject_id().to_string()),
            at: Some(now().1),
            from: Origin::Service,
        };
        let kept = st.store()?.dismiss(project_id, &dismissal).await;
        kept.map_err(internal)?;
    } else {
        // real after all: one dismissed before shows again
        let kept = st.store()?.show_again(project_id, &fingerprint).await;
        kept.map_err(internal)?;
    }
    Ok(Json(SpecGraphDecisionDto { decision, label }))
}

async fn delete_decision(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(fingerprint): Path<String>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<StatusCode> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    is_fingerprint(&fingerprint)?;
    st.project(project_id).await?;
    let api = api_as(caller(&headers)).ok_or_else(|| {
        unavailable("studio-mcp is not running here, or the request has no token")
    })?;
    api.delete(
        &format!("/studio-documents/v1/project-domain-model/findings/{fingerprint}/decision"),
        &[("project_id".to_owned(), project_id.to_string())],
    )
    .await
    .map_err(|e| invalid("fingerprint", e.0))?;
    // Its label goes too: it said what the decision did.
    let gone = st.store()?.undecide(project_id, &fingerprint).await;
    gone.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn upsert_label(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Path(fingerprint): Path<String>,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphLabelRequest>,
) -> ApiResult<JsonBody<SpecGraphLabelDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let verdict = match req.verdict.as_str() {
        "real" => Answer::Real,
        "not" => Answer::Not,
        "unsure" => Answer::Unsure,
        _ => return Err(invalid("verdict", "real, not or unsure")),
    };
    finding(&fingerprint, &req.rule)?;
    let note = note("note", req.note)?;
    st.project(project_id).await?;
    let given = (&*fingerprint, req.rule, verdict, note);
    let label = keep_label(&st, &ctx, project_id, given).await?;
    Ok(Json(SpecGraphLabelDto { label }))
}

async fn get_calibration(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<CalibrationQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    let own = st.own(&ctx, &project).await?;
    let rules = &project.settings.rules;
    let mut answer = own.registry(rules).report(&own.decided);
    if let (Some(rule), Some(all)) = (&q.rule, answer["rules"].as_object_mut()) {
        all.retain(|name, _| name == rule);
    }
    answer["overrides"] = json!(rules);
    Ok(Json(SpecGraphAnswerDto { answer }))
}

async fn get_profile(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    let overrides = &project.settings.profile;
    let own = st.own(&ctx, &project).await?;
    let (profile, errors) = own.profile(project.reading.root(), overrides);
    Ok(Json(SpecGraphAnswerDto {
        answer: json!({"profile": profile, "overrides": overrides, "errors": errors}),
    }))
}

async fn update_profile(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphProfileRequest>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    if !req.overrides.is_object() {
        return Err(invalid("overrides", "an object"));
    }
    let wrong = work::wrong_profile(project.reading.root(), &req.overrides);
    if !wrong.is_empty() {
        return Err(invalid("overrides", wrong.join("; ")));
    }
    let kept = st.store()?.set_profile(project_id, &req.overrides).await;
    kept.map_err(internal)?;
    Ok(Json(SpecGraphAnswerDto {
        answer: json!({"profile": req.overrides}),
    }))
}

async fn get_rules(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    Ok(Json(SpecGraphAnswerDto {
        answer: json!({"rules": project.settings.rules}),
    }))
}

async fn update_rules(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphRulesRequest>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    let rules = req.rules.as_array();
    let rules = rules.filter(|r| r.iter().all(Value::is_object));
    let rules =
        rules.ok_or_else(|| invalid("rules", "a list of {rule, gate} or {rule, enabled}"))?;
    let decided: Decided = st.own(&ctx, &project).await?.decided;
    let wrong = work::wrong_rules(rules, &decided);
    if !wrong.is_empty() {
        return Err(invalid("rules", wrong.join("; ")));
    }
    let kept = st.store()?.set_rules(project_id, rules).await;
    kept.map_err(internal)?;
    Ok(Json(SpecGraphAnswerDto {
        answer: json!({"rules": rules}),
    }))
}

async fn analyze_profile(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphProfileInferRequest>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    let commit = st.head(&ctx, &project, None).await?;
    let inferred = work::inferred(project, commit, req.effect.unwrap_or(true));
    let inferred = inferred.await.map_err(unread)?;
    let answer = serde_json::to_value(inferred).map_err(|e| internal(e.into()))?;
    Ok(Json(SpecGraphAnswerDto { answer }))
}

/// The project's graph in graph-storage, as the caller may see it.
fn graph_of(st: &State, ctx: SecurityContext, project_id: Uuid) -> ApiResult<ProjectGraph> {
    ProjectGraph::of(&st.hub, ctx, project_id)
        .ok_or_else(|| unavailable("graph-storage is not part of this deployment"))
}

/// What the engine says of the graph, as the routes answer it.
fn answer<T: Serialize>(said: Result<T, StorageError>) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let answer = serde_json::to_value(said.map_err(refused)?)
        .map_err(|e| CanonicalError::internal(e.to_string()).create())?;
    Ok(Json(SpecGraphAnswerDto { answer }))
}

fn not_in_graph(what: &str) -> CanonicalError {
    SpecGraphError::not_found(format!("{what} (build it with an index run)"))
        .with_resource("spec-graph")
        .create()
}

/// A refusal of graph-storage's stays what it is.
fn refused(e: StorageError) -> CanonicalError {
    match e {
        // the screen knows a missing node by these words
        StorageError::Missing(key) => not_in_graph(&format!("not in the project's graph: {key}")),
        StorageError::OutOfTime => unavailable(e.to_string()),
        StorageError::Other(e) => match e.downcast::<CanonicalError>() {
            // the caller reaches the project: nothing was ever written to its graph
            Ok(e) if matches!(*e, CanonicalError::NotFound { .. }) => {
                not_in_graph("not in the project's graph: anything")
            }
            Ok(e) => *e,
            Err(e) => CanonicalError::internal(e.to_string()).create(),
        },
    }
}

async fn search_graph(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
    Json(req): Json<SpecGraphSearchRequest>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    let types = req.types.unwrap_or_default();
    let limit = req.limit.unwrap_or(10);
    answer(explore::search(&graph, &req.query, &types, limit).await)
}

async fn get_graph_node(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<KeyQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    answer(explore::node(&graph, &q.key).await)
}

async fn get_graph_neighbors(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<NodeQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    let direction = Direction::named(q.direction.as_deref().unwrap_or_default());
    let edges = edge_list(q.edges.as_deref())?;
    answer(explore::neighbors(&graph, &q.key, direction, &edges).await)
}

async fn get_graph_facts(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<FactsQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    let given = |said: Option<String>| said.filter(|s| !s.trim().is_empty());
    match (given(q.key), given(q.query)) {
        (Some(key), None) => answer(explore::facts(&graph, &key).await),
        (None, Some(query)) => {
            answer(explore::matching_facts(&graph, &query, q.limit.unwrap_or(10)).await)
        }
        _ => Err(invalid("query", "give either `key` or `query`")),
    }
}

async fn get_shared_concepts(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    answer(explore::shared_concepts(&graph).await)
}

async fn get_fact_map(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    answer(explore::fact_map(&graph).await)
}

async fn get_links(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<LinksQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    let edges = edge_list(Some(&q.edges))?;
    if edges.is_empty() {
        return Err(invalid("edges", "name at least one edge type"));
    }
    let limit = q.limit.unwrap_or(300) as usize;
    answer(explore::links(&graph, &edges, limit).await)
}

/// The edge types named. One the ontology does not have is refused: left out,
/// it would mean every edge.
fn edge_list(raw: Option<&str>) -> Result<Vec<String>, CanonicalError> {
    let edges = type_list(raw);
    match explore::unknown_edge(&edges) {
        Some(name) => Err(invalid(
            "edges",
            format!("`{name}` is no edge type: graph/ontology lists them"),
        )),
        None => Ok(edges),
    }
}

/// `a, b ,c` -> `["a", "b", "c"]`.
fn type_list(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

async fn get_subgraph(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<SubgraphQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    let types = type_list(q.types.as_deref());
    let depth = u8::try_from(q.depth.unwrap_or(2)).unwrap_or(u8::MAX);
    let limit = q.limit.unwrap_or(300);
    let edges = edge_list(q.edges.as_deref())?;
    answer(explore::subgraph(&graph, &q.key, depth, &types, &edges, limit).await)
}

async fn get_overview(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<OverviewQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    let types = type_list(q.types.as_deref());
    let limit = q.limit.map_or(usize::MAX, |l| l as usize);
    answer(explore::overview(&graph, &types, limit).await)
}

async fn get_ontology(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let graph = graph_of(&st, ctx, project_id)?;
    answer(explore::ontology_with_counts(&graph).await)
}

async fn get_metrics(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<SpecGraphAnswerDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let project = st.project(project_id).await?;
    let decided = st.own(&ctx, &project).await?.decided;
    let graph = graph_of(&st, ctx, project_id)?;
    // the runs keep the project's findings under its id
    answer(metrics(&graph, &project_id.to_string(), &decided).await)
}

// ── routes ────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_lines)] // one builder per route, as the other gears register them
pub fn register_routes(router: Router, openapi: &dyn OpenApiRegistry, state: Arc<State>) -> Router {
    let router = OperationBuilder::get("/studio-spec-graph/v1/project")
        .operation_id("studio_spec_graph.get_project")
        .summary("Whether a project is set up for the spec graph")
        .description(
            "How the project is read (`registered`, and its repository, branch \
         and scope), the repository it reads as the provider names it (`repository`, \
         `owner/name`), the folders of documents the repository has (`folders`) and the \
         scope of the chosen ones, which a setup with none takes (`proposed_scope`).",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(get_project)
        .json_response_with_schema::<SpecGraphProjectDto>(openapi, StatusCode::OK, "The project")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-spec-graph/v1/project")
        .operation_id("studio_spec_graph.upsert_project")
        .summary("Set a project up for the spec graph: which source, branch and documents")
        .description(
            "Says what to read: one of the project's Git sources (the first when `source` is \
         absent), at `branch` (the source's own when absent), reading the documents \
         `scope` names (folders, `--docs-root docs --docs-root specs --name LABEL`, parts of the \
         repository with a `docs/` of their own, `gears/a gears/b`, or both; when absent, \
         `proposed_scope`). The graph lives in the project's tenant. Again replaces it.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(upsert_project)
        .json_request::<SpecGraphProjectRequest>(openapi, "The source, branch and documents")
        .json_response_with_schema::<SpecGraphProjectDto>(
            openapi,
            StatusCode::OK,
            "The project as registered",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-graph/v1/checks")
        .operation_id("studio_spec_graph.run_check")
        .summary("Every deterministic spec finding of a project now, by document")
        .description(
            "Runs the deterministic rules (traceability, links and anchors, supersession, rules as \
         data) over the project's repository at its branch, or `branch`, in seconds. One entry per \
         document, each finding in the shape Studio keeps under spec_finding details.findings: \
         id (the fingerprint), rule, severity, gate, anchor, related, suggestion. Dismissed \
         findings are left out and counted.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(run_check)
        .json_request::<SpecGraphCheckRequest>(openapi, "Another branch, optionally")
        .json_response_with_schema::<SpecGraphCheckDto>(openapi, StatusCode::OK, "The findings")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/findings")
        .operation_id("studio_spec_graph.list_findings")
        .summary("The spec findings stored in a project's graph, by document")
        .description(
            "What the project's runs stored in its graph: contradictions confirmed by the judges, \
         with both passages, and the other rules' findings. One entry per document; dismissed \
         findings left out and counted. A finding somebody decided on carries its `decision` \
         {decision, reason, by, at, from}.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param(
            "limit",
            false,
            "At most this many findings (default 200, at most 500)",
        )
        .query_param(
            "dismissed",
            false,
            "`true` for the dismissed findings alone (default false)",
        )
        .handler(list_findings)
        .json_response_with_schema::<SpecGraphFindingListDto>(
            openapi,
            StatusCode::OK,
            "The findings",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-graph/v1/reviews")
    .operation_id("studio_spec_graph.run_review")
    .summary("Review a pull request of a project: its findings and the threads to post")
    .description(
        "The findings a pull request brings (head against base), and the review threads to post \
         on its head: path, line, body with specq fingerprint markers, computed from the diff. \
         `fingerprints` lists every finding the change brings, so open threads whose fingerprints \
         are gone can be resolved. With `model`, the model's rules too (contradictions): then a \
         run, answered in `run`, whose result holds the threads.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .handler(run_review)
    .json_request::<SpecGraphReviewRequest>(openapi, "The pull request's branches")
    .json_response_with_schema::<SpecGraphReviewDto>(openapi, StatusCode::OK, "The review, or its run")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-graph/v1/runs")
    .operation_id("studio_spec_graph.start_run")
    .summary("Start a long spec-graph job on a project: index, contradictions or a judge")
    .description(
        "A run at the head of the project's branch: `index` builds the \
         project's graph (`params.facts: false` for the structure only, without a model), `prepare` makes the \
         facts and embeddings a review with the model reads, ahead of the first one (minutes and \
         model cost once; the reviews after it take a minute), `contradictions` judges \
         the corpus (`params.cap`), `realization` asks which requirements the design answers in prose. Minutes, and \
         model cost for all but a structure index: those ask as the caller, on the key `key` names \
         (an id of GET /studio-llm/v1/keys), else the first of theirs, and go one after another. The same Idempotency-Key header answers the \
         same run. Follow it with GET /studio-spec-graph/v1/runs/{run_id}.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .handler(start_run)
    .json_request::<SpecGraphRunRequest>(openapi, "The job and its options")
    .json_response_with_schema::<SpecGraphRunDto>(openapi, StatusCode::OK, "The run, queued")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/runs/{run_id}")
        .operation_id("studio_spec_graph.get_run")
        .summary("A spec-graph run's state, steps and result")
        .description(
            "The run's state (queued, running, succeeded, failed, cancelled, interrupted), its \
         progress and its result (counts, revision; for a review, the threads); of a run with a \
         model also the model. `wait` waits up to that many seconds (at most 25) for it to \
         end. A run of another project reads as absent.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .path_param("run_id", "The run")
        .query_param(
            "wait",
            false,
            "Seconds to wait for the run to end, at most 25",
        )
        .handler(get_run)
        .json_response_with_schema::<SpecGraphRunDto>(openapi, StatusCode::OK, "The run")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-graph/v1/runs/{run_id}/cancel")
        .operation_id("studio_spec_graph.cancel_run")
        .summary("Cancel a project's spec-graph run")
        .description(
            "A queued run is dropped; a running one is stopped and reads \
         `cancelled`. A run that already ended is answered as it is.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .path_param("run_id", "The run")
        .handler(cancel_run)
        .json_response_with_schema::<SpecGraphRunDto>(openapi, StatusCode::OK, "The run")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-graph/v1/findings/{fingerprint}/decision")
        .operation_id("studio_spec_graph.decide_finding")
        .summary("Confirm or dismiss a spec-graph finding of a project")
        .description(
            "Records the decision in Application model's decision table (one table for every finding a \
         project's people decide), and for the spec graph: a label for the rule's \
         calibration (confirmed: real; dismissed: not), and for a dismissal, the finding left \
         out of checks and reviews while its fingerprint keeps appearing.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .path_param("fingerprint", "The finding's fingerprint")
        .handler(decide_finding)
        .json_request::<SpecGraphDecisionRequest>(openapi, "The decision")
        .json_response_with_schema::<SpecGraphDecisionDto>(
            openapi,
            StatusCode::OK,
            "What was recorded",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::delete("/studio-spec-graph/v1/findings/{fingerprint}/decision")
        .operation_id("studio_spec_graph.delete_finding_decision")
        .summary("Take back a decision on a spec-graph finding of a project")
        .description(
            "Forgets the project's decision in Application model's decision table, and its label and \
         dismissal here: a dismissed finding shows again, and its rule's calibration no longer \
         counts it. A decision the repository commits (`.spec-quality/`) stays in force. Taking \
         back what was not decided changes nothing.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .path_param("fingerprint", "The finding's fingerprint")
        .handler(delete_decision)
        .no_content_response(StatusCode::NO_CONTENT, "Taken back")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-spec-graph/v1/findings/{fingerprint}/label")
        .operation_id("studio_spec_graph.upsert_finding_label")
        .summary("Say whether a spec-graph finding is real, to calibrate its rule")
        .description(
            "A label (real, not or unsure) kept for the project. With at \
         least 10 decided labels and a 95 % lower bound of precision of 0.7, a model's rule may \
         be made blocking. Does not hide the finding; a decision does.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .path_param("fingerprint", "The finding's fingerprint")
        .handler(upsert_label)
        .json_request::<SpecGraphLabelRequest>(openapi, "The label")
        .json_response_with_schema::<SpecGraphLabelDto>(openapi, StatusCode::OK, "The label")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/calibration")
        .operation_id("studio_spec_graph.get_calibration")
        .summary("Precision of each spec-graph rule from a project's labels")
        .description(
            "Per rule: decided labels, precision, its 95 % lower bound, and whether the rule may \
         block (at least 10 decided labels and a lower bound of 0.7), from the project's labels \
         and those the repository commits.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param("rule", false, "One rule")
        .handler(get_calibration)
        .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The calibration")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/profile")
        .operation_id("studio_spec_graph.get_profile")
        .summary("A project's spec-graph profile: how its repository maps onto the model")
        .description(
            "The profile in force (its preset, the repository's optional .spec-quality.json \
         profile, the project's overrides) with where each key came from, \
         and the overrides themselves.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(get_profile)
        .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The profile")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-spec-graph/v1/profile")
        .operation_id("studio_spec_graph.update_profile")
        .summary("Set a project's spec-graph profile overrides")
        .description(
            "Keeps the overrides for the project (nothing is written to the \
         repository); an empty object clears them. Refused when they would break the profile.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(update_profile)
        .json_request::<SpecGraphProfileRequest>(openapi, "The overrides")
        .json_response_with_schema::<SpecGraphAnswerDto>(
            openapi,
            StatusCode::OK,
            "The overrides kept",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/rules")
        .operation_id("studio_spec_graph.get_rules")
        .summary("A project's spec-graph rule overrides")
        .description(
            "The project's overrides ({rule, gate} or {rule, enabled}), \
         applied after the repository's .spec-quality.json.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(get_rules)
        .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The overrides")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-spec-graph/v1/rules")
        .operation_id("studio_spec_graph.update_rules")
        .summary("Set a project's spec-graph rule overrides")
        .description(
            "Keeps the overrides for the project, for example a rule its labels \
         show to be mostly wrong made advice. Refused when the registry refuses them (a rule that \
         rests on a model blocks only once calibrated). An empty list clears them.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(update_rules)
        .json_request::<SpecGraphRulesRequest>(openapi, "The overrides")
        .json_response_with_schema::<SpecGraphAnswerDto>(
            openapi,
            StatusCode::OK,
            "The overrides kept",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-graph/v1/profile/infer")
        .operation_id("studio_spec_graph.analyze_profile")
        .summary("Work a project's spec-graph profile out from its repository")
        .description(
            "Reads the repository at its branch: the profile in force, a proposal on clear \
         signals (code marker languages, decision folders named otherwise), `accept` (the \
         overrides to keep if accepted), the evidence with numbers, and what accepting would change \
         in the findings. Nothing is stored.",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(analyze_profile)
        .json_request::<SpecGraphProfileInferRequest>(openapi, "Whether to measure the effect")
        .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The proposal")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-graph/v1/graph/search")
    .operation_id("studio_spec_graph.search_graph")
    .summary("Search a project's spec graph: sections, requirements, decisions")
    .description(
        "Hybrid search (full text and vectors) over the project's graph, optionally only some node \
         types (`section`, `requirement`, `decision`, `design_element`, `finding`, …). Each hit has \
         its key, type, file and line; open one with GET /studio-spec-graph/v1/graph/node.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .handler(search_graph)
    .json_request::<SpecGraphSearchRequest>(openapi, "The query")
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The hits")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/node")
    .operation_id("studio_spec_graph.get_graph_node")
    .summary("One node of a project's spec graph")
    .description(
        "A node by its key (a CPT id, `doc:<path>`, `sec:<path>#<anchor>`, …): its type, file, line, \
         verbatim quote and text.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .query_param("key", true, "The node's key")
    .handler(get_graph_node)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The node")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/facts")
    .operation_id("studio_spec_graph.get_graph_facts")
    .summary("The facts a project's documents state: about a concept, or answering a question")
    .description(
        "What the documents state about a concept (`concept:<place>:<name>`), or what a section \
         states: each fact's aspect, value, status and verbatim quote with its file, lines and \
         section, and the sections whose headings name the concept. At most 200 facts. With \
         `query` instead of `key`, the facts nearest to a question in words. A graph indexed \
         without a model has none.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .query_param("key", false, "The concept's or the section's key")
    .query_param("query", false, "What is asked, instead of a key")
    .query_param("limit", false, "At most this many facts for a `query` (10, at most 50)")
    .handler(get_graph_facts)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The facts")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/shared-concepts")
    .operation_id("studio_spec_graph.get_graph_shared_concepts")
    .summary("The concepts that several documents of a project state something of")
    .description(
        "Each concept with facts in two documents or more: its key, name, how many facts, and the \
         documents' paths; those in the most documents first. A graph indexed without a model has none.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .handler(get_shared_concepts)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The concepts")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/fact-map")
    .operation_id("studio_spec_graph.get_graph_fact_map")
    .summary("Every fact of a project's spec graph with its links, to be drawn")
    .description(
        "Each fact's key, subject, aspect, value (its first 120 characters), status, file and line, \
         with the concept it is about and the section it is stated in. No quotes: `graph/facts` has them. \
         A graph indexed without a model has none.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .handler(get_fact_map)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The facts")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/neighbors")
    .operation_id("studio_spec_graph.get_graph_neighbors")
    .summary("The edges at a node of a project's spec graph")
    .description(
        "The node's edges grouped by type and direction: what realizes or addresses it, where it \
         is defined, what links to it; an analysis edge (a judge's conclusion) with its verdict, \
         quote and provenance.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .query_param("key", true, "The node's key")
    .query_param("direction", false, "incoming, outgoing or either (default)")
    .query_param("edges", false, "Edge type names, comma-separated (default all)")
    .handler(get_graph_neighbors)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The edges")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/subgraph")
    .operation_id("studio_spec_graph.get_subgraph")
    .summary("The graph around one node of a project's spec graph")
    .description(
        "The nodes `depth` hops out from a node (1-4, default 2), both directions, and the edges \
         between them: each node with its key, type, name and file; each edge static (from the \
         documents) or analysis (a judge's conclusion). `types` (comma-separated node type names) \
         keeps only those of the nodes found; `edges` (comma-separated edge type names) follows \
         only those: `about,stated_in` goes from a concept to its facts and where they are stated; at most `limit` nodes (300 by default, 1000 at most), \
         `truncated` when there were more.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .query_param("key", true, "The node's key")
    .query_param("depth", false, "Hops out, 1-4 (default 2)")
    .query_param("types", false, "Node type names, comma-separated")
    .query_param("edges", false, "Edge type names to follow, comma-separated (default all)")
    .query_param("limit", false, "At most this many nodes (default 300, at most 1000)")
    .handler(get_subgraph)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The nodes and edges")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/links")
    .operation_id("studio_spec_graph.get_graph_links")
    .summary("Every edge of some types in a project's spec graph")
    .description(
        "The edges of the types named in `edges` (comma-separated: `supersedes`) over the whole graph, \
         each static or analysis (a judge's conclusion), with the nodes they join (key, type, name, \
         file) and the count of each type. At most `limit` edges (300 by default, 1000 at most), \
         `truncated` when there were more; the counts are of all. A node of type \
         phantom_node is named by an edge and defined nowhere.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .query_param("edges", true, "Edge type names, comma-separated")
    .query_param("limit", false, "At most this many edges (default 300, at most 1000)")
    .handler(get_links)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The edges and the nodes they join")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/overview")
    .operation_id("studio_spec_graph.get_graph_overview")
    .summary("A project's whole spec graph, or the nodes of some types")
    .description(
        "Every node of the given types (comma-separated names) and the edges between them, with \
         the count of each type in the graph. Without `types`, sections, facts and concepts are left out: \
         they are most of the nodes. At most `limit` nodes (4000).",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .query_param("types", false, "Node type names, comma-separated")
    .query_param("limit", false, "At most this many nodes (4000)")
    .handler(get_overview)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The nodes and edges")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/graph/ontology")
        .operation_id("studio_spec_graph.get_graph_ontology")
        .summary("The spec graph's ontology, with a project's count of each node type")
        .description(
            "The node types (document, section, requirement, design element, decision, …) and edge \
         types the spec graph is built of, what each edge connects and whether it is static or a \
         judge's conclusion, how keys are formed, how many nodes of each type the project's \
         graph holds, and what its `phantom_node`s stand for (`undefined`).",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(get_ontology)
        .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The ontology")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/runs")
        .operation_id("studio_spec_graph.list_runs")
        .summary("A project's runs, newest first")
        .description(
            "The project's runs (index, prepare, reviews with the model, \
         judges), newest first, optionally of one `job`; a running one with its `progress` \
         (stage, done, total).",
        )
        .tag("StudioSpecGraph")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param("job", false, "Only runs of this job")
        .query_param(
            "limit",
            false,
            "At most this many (default 20, at most 100)",
        )
        .handler(list_runs)
        .json_response_with_schema::<SpecGraphRunListDto>(openapi, StatusCode::OK, "The runs")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/reviews")
    .operation_id("studio_spec_graph.list_reviews")
    .summary("The latest review of each pull request branch")
    .description(
        "For each pull request branch reviewed: the latest deterministic review (its threads) and \
         the latest review with the model (its run, finished or still going), newest first.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .handler(list_reviews)
    .json_response_with_schema::<SpecGraphReviewListDto>(openapi, StatusCode::OK, "The reviews")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-graph/v1/metrics")
    .operation_id("studio_spec_graph.get_metrics")
    .summary("A project's spec quality in numbers")
    .description(
        "Findings per rule and gate, p1 requirements realized in the markup and with the judges' \
         verdicts, and the share of conflicting pairs whose sections do \
         not link to each other, from the project's graph.",
    )
    .tag("StudioSpecGraph")
    .authenticated()
    .require_license_features::<License>([])
    .query_param("project_id", true, "The project")
    .handler(get_metrics)
    .json_response_with_schema::<SpecGraphAnswerDto>(openapi, StatusCode::OK, "The metrics")
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    router.layer(Extension(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_lists_are_comma_separated() {
        assert_eq!(
            type_list(Some(" document, requirement ,,")),
            ["document", "requirement"]
        );
        assert!(type_list(Some(" , ")).is_empty());
        assert!(type_list(None).is_empty());
    }

    #[test]
    fn a_decision_names_its_finding() {
        assert!(finding("0a1b2c3d4e5f6071", "link.resolves").is_ok());
        assert!(finding("../x", "link.resolves").is_err());
        assert!(finding("", "link.resolves").is_err());
        assert!(finding("0a1b", " ").is_err());
        assert!(note("note", Some("я".repeat(MAX_NOTE))).is_ok());
        assert!(note("note", Some("я".repeat(MAX_NOTE + 1))).is_err());
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "rest_tests.rs"]
mod with_a_database;
