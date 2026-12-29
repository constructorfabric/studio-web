//! What the engine does for a project without a model: checks, reviews, the
//! profile read from the repository, and the index. The jobs with one are in
//! [`crate::jobs`].

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};
use spec_graph_engine::graph::GraphView;
use spec_graph_engine::index::{Found, clear_others, index, keep_findings, make_way};
use spec_graph_engine::infer::{Inferred, infer};
use spec_graph_engine::profile::Profile;
use spec_graph_engine::project::{ProjectError, Repository};
use spec_graph_engine::rules::{
    Check, Comparison, Decided, DocumentFindings, Finding, Gate, Judgment, Registry,
    Settings as InForce, SpecFinding, by_document, check, compare, graphs, shown_lines, threads,
};
use spec_graph_engine::storage::{Storage, StorageError};
use spec_graph_engine::stored::{
    InDocument, Judged, ModelFinding, fingerprints, judgments, model_findings, still_true,
};
use studio_kit_ports::project::SourceSnapshot;
use tokio::sync::{Semaphore, SemaphorePermit};
use toolkit_canonical_errors::CanonicalError;
use uuid::Uuid;

use crate::graph::ProjectGraph;
use crate::scope::Reading;
use crate::store::{Settings, now};

/// Repositories read at once. Each takes a processor and the graph's memory.
const AT_ONCE: usize = 2;
static SLOTS: Semaphore = Semaphore::const_new(AT_ONCE);

/// The repository's own settings of the rules and the profile.
const CONFIG: &str = ".spec-quality.json";

/// A source at a commit, as the engine reads it.
#[derive(Clone)]
pub struct Commit(pub Arc<dyn SourceSnapshot>);

impl Repository for Commit {
    fn revision(&self) -> &str {
        self.0.commit()
    }
    fn time(&self) -> &str {
        self.0.committed_at()
    }
    fn files(&self) -> Vec<String> {
        self.0.files()
    }
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0.read(path)
    }
}

/// A project with what is set and decided for it.
#[derive(Clone)]
pub struct Project {
    pub id: Uuid,
    pub settings: Settings,
    pub reading: Reading,
    pub decided: Decided,
}

impl Project {
    pub fn in_force<'a>(&'a self, judgments: &'a [Judgment]) -> InForce<'a> {
        InForce {
            profile: Some(&self.settings.profile),
            rules: &self.settings.rules,
            decided: Some(&self.decided),
            judgments,
            trace: self.reading.trace.as_deref(),
            ..InForce::default()
        }
    }
}

/// What the models' runs left in the graph.
#[derive(Default)]
pub struct FromModels {
    judgments: Vec<Judgment>,
    findings: Vec<ModelFinding>,
    /// The fingerprints of all the graph holds, the rules' too.
    stored: HashSet<String>,
}

impl FromModels {
    /// Nothing where the project was never indexed.
    pub async fn read(graph: &ProjectGraph) -> Result<Self, StorageError> {
        let read = async {
            Ok(Self {
                judgments: judgments(graph).await?,
                findings: model_findings(graph).await?,
                stored: fingerprints(graph).await?,
            })
        };
        read.await.or_else(|e| match e {
            e if never_written(&e) => Ok(Self::default()),
            e => Err(e),
        })
    }
}

impl FromModels {
    pub fn into_judgments(self) -> Vec<Judgment> {
        self.judgments
    }
}

/// graph-storage knows no tenant nothing was written to.
pub fn never_written(e: &StorageError) -> bool {
    let StorageError::Other(e) = e else {
        return false;
    };
    let e = e.downcast_ref::<CanonicalError>();
    e.is_some_and(|e| matches!(e, CanonicalError::NotFound { .. }))
}

/// A turn to read a repository.
pub async fn slot() -> anyhow::Result<SemaphorePermit<'static>> {
    Ok(SLOTS.acquire().await?)
}

/// Reads a repository off the async runtime, a few at a time.
async fn reading<T: Send + 'static>(
    read: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let _slot = slot().await?;
    tokio::task::spawn_blocking(read).await?
}

fn count_blocking<'f>(findings: impl Iterator<Item = &'f Finding>) -> usize {
    findings.filter(|f| f.gate == Gate::Block).count()
}

/// Every finding at a commit; how requirements are traced is in `trace`.
pub async fn checked(
    project: Project,
    commit: Commit,
    from_models: FromModels,
) -> anyhow::Result<Value> {
    reading(move || {
        let settings = project.in_force(&from_models.judgments);
        let found = check(&commit, &project.reading.scope, settings)?;
        let seen: HashSet<&str> = found.findings.iter().map(|f| &*f.fingerprint).collect();
        let (mut kept, mut judged): (Vec<InDocument>, Judged) =
            still_true(from_models.findings, &commit, &seen)?;
        let all = found.findings.len() + kept.len();
        let decided = &found.decided;
        let mut left_out: Vec<InDocument> = kept
            .extract_if(.., |(_, f)| decided.dismissed.contains_key(&f.id))
            .collect();
        let mut outdated = std::mem::take(&mut judged.outdated);
        outdated.retain(|(_, f)| !decided.dismissed.contains_key(&f.id));
        judged.stale = outdated.len();
        let new = seen.iter().filter(|id| !from_models.stored.contains(**id));
        let mut new: Vec<&str> = new.copied().collect();
        new.sort_unstable();
        let open = found.decided.open(&found.findings);
        let count = open.len() + kept.len();
        let shown = |f: &Finding| {
            let path = f.locations.first().map(|l| l.path.clone());
            (path, SpecFinding::of(f, &found.registry))
        };
        let marked = |(path, f)| (path, decided.marked(f));
        let dismissed = |f: &&Finding| decided.dismissed.contains_key(&f.fingerprint);
        let of_rules = open.iter().map(|f| shown(f));
        left_out.extend(found.findings.iter().filter(dismissed).map(shown));
        Ok(json!({
            "revision": commit.revision(),
            "count": count,
            "dismissed": all - count,
            "blocking": count_blocking(open.iter().copied()),
            "documents": DocumentFindings::group(of_rules.chain(kept).map(marked)),
            "dismissed_documents": DocumentFindings::group(left_out.into_iter().map(marked)),
            "outdated_documents": DocumentFindings::group(outdated.into_iter().map(marked)),
            "not_in_graph": new,
            "config_errors": found.problems,
            "trace": found.trace,
            "judged": judged,
        }))
    })
    .await
}

/// What `head` brings over `base`, and the threads to post on it.
pub async fn reviewed(project: Project, base: Commit, head: Commit) -> anyhow::Result<Value> {
    reading(move || {
        let settings = project.in_force(&[]);
        let change = compare(&base, &head, &project.reading.scope, settings)?;
        review_answer(&base, &head, &change)
    })
    .await
}

/// A review as the routes answer it.
pub fn review_answer(base: &Commit, head: &Commit, change: &Comparison) -> anyhow::Result<Value> {
    let registry = &change.head.registry;
    let open = change.head.decided.open(&change.new);
    let shown = head.0.patches(base.revision())?;
    let shown: BTreeMap<_, _> = shown
        .into_iter()
        .map(|(path, patch)| (path, shown_lines(&patch)))
        .collect();
    let gone: Vec<&str> = change.gone.iter().map(|f| &*f.fingerprint).collect();
    let mut out = json!(threads(&open, &shown, registry));
    let more = json!({
        "base": base.revision(),
        "head": head.revision(),
        "count": open.len(),
        "dismissed": change.new.len() - open.len(),
        "blocking": count_blocking(open.iter().copied()),
        "gone": gone,
        "documents": by_document(&open, registry),
    });
    if let (Value::Object(out), Value::Object(more)) = (&mut out, more) {
        out.extend(more);
    }
    Ok(out)
}

/// The profile a repository shows.
pub async fn inferred(project: Project, commit: Commit, effect: bool) -> anyhow::Result<Inferred> {
    reading(move || {
        let settings = project.in_force(&[]);
        Ok(infer(&commit, &project.reading.scope, settings, effect)?)
    })
    .await
}

/// What a repository says of its own rules, profile and decisions.
#[derive(Default)]
pub struct Own {
    config: Option<String>,
    pub decided: Decided,
}

impl Own {
    /// Under the project's own decisions; without a commit, those alone.
    pub async fn read(commit: Option<Commit>, decided: Decided) -> anyhow::Result<Self> {
        let Some(commit) = commit else {
            let config = None;
            return Ok(Self { config, decided });
        };
        reading(move || {
            let config = match commit.read(CONFIG) {
                Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            let decided = decided.with_repository(&commit)?;
            Ok(Self { config, decided })
        })
        .await
    }

    pub fn profile(&self, root: Option<&str>, overrides: &Value) -> (Profile, Vec<String>) {
        Profile::resolve(self.config.as_deref(), root, Some(overrides))
    }

    pub fn registry(&self, rules: &[Value]) -> Registry {
        Registry::new(self.config.as_deref(), rules, &self.decided)
    }
}

/// The problems of a project's changes to its profile, by themselves.
pub fn wrong_profile(root: Option<&str>, overrides: &Value) -> Vec<String> {
    Profile::resolve(None, root, Some(overrides)).1
}

/// The problems of a project's changes to rules, by themselves and its labels.
pub fn wrong_rules(rules: &[Value], decided: &Decided) -> Vec<String> {
    Registry::new(None, rules, decided).errors
}

/// Why a run ended early.
#[derive(Debug)]
pub enum Stopped {
    /// Asked to.
    Cancelled,
    Storage(StorageError),
    Other(anyhow::Error),
}

impl From<StorageError> for Stopped {
    fn from(e: StorageError) -> Self {
        Self::Storage(e)
    }
}

impl From<anyhow::Error> for Stopped {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(e)
    }
}

/// Follows a run: told of each step, it says whether to go on.
#[async_trait::async_trait]
pub trait Follow: Send + Sync {
    async fn step(&self, stage: &str, done: usize, of: usize) -> bool;
}

/// What an index wrote.
pub struct Indexed {
    /// As a run answers it; `trace` is how requirements are traced.
    pub answer: Value,
    pub check: Check,
}

/// Grows with every write of a graph.
pub fn generation() -> anyhow::Result<i64> {
    let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
    Ok(i64::try_from(now)?)
}

/// Writes a project's graph and its findings to `storage`.
pub async fn indexed<S: Storage + Sync>(
    project: Project,
    commit: Commit,
    storage: &S,
    judgments: Vec<Judgment>,
    follow: &dyn Follow,
) -> Result<Indexed, Stopped> {
    let label = format!("{}/rules", project.id);
    let revision = commit.revision().to_owned();
    let read = move || {
        let settings = project.in_force(&judgments);
        let places = graphs(&commit, &project.reading.scope, settings)?;
        let found = check(&commit, &project.reading.scope, settings)?;
        Ok((places, found))
    };
    go_on(follow, "rules", 0, 0).await?;
    let (places, found): (Vec<(String, GraphView)>, Check) = reading(read).await?;

    storage.register_types().await?;
    let (_, written) = now();
    let generation = generation()?;
    let names: Vec<String> = places.iter().map(|(name, _)| name.clone()).collect();
    let of = places.len() + 1;
    go_on(follow, "graph", 0, of).await?;
    make_way(storage, &places, generation).await?;
    let (mut nodes, mut edges) = (0, 0);
    for (i, (place, graph)) in places.into_iter().enumerate() {
        go_on(follow, "graph", i + 1, of).await?;
        nodes += graph.nodes.len();
        edges += graph.edges.len();
        index(storage, &place, graph, generation).await?;
    }
    go_on(follow, "findings", 0, 0).await?;
    let findings = Found {
        findings: &found.findings,
        label: &label,
        revision: &revision,
        at: &written,
    };
    keep_findings(storage, findings, &found.graph, &found.registry).await?;
    let kept: Vec<&str> = names.iter().map(String::as_str).collect();
    clear_others(storage, &kept, generation + 1).await?;
    let answer = json!({
        "job": "index",
        "revision": revision,
        "places": names,
        "nodes": nodes,
        "edges": edges,
        "findings": found.findings.len(),
        "blocking": count_blocking(found.findings.iter()),
        "config_errors": found.problems,
        "trace": found.trace,
    });
    Ok(Indexed {
        answer,
        check: found,
    })
}

async fn go_on(follow: &dyn Follow, stage: &str, done: usize, of: usize) -> Result<(), Stopped> {
    if follow.step(stage, done, of).await {
        Ok(())
    } else {
        Err(Stopped::Cancelled)
    }
}

/// The repository could not be read, in the caller's words.
pub fn unreadable(e: &anyhow::Error) -> Option<&ProjectError> {
    e.downcast_ref::<ProjectError>()
}
