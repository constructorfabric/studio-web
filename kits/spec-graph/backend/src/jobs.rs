//! The jobs that ask a model, from a project's repository to its graph.

use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use serde_json::{Value, json};
use spec_graph_engine::index::{Found, keep_findings};
use spec_graph_engine::judge::contradictions::contradictions;
use spec_graph_engine::judge::layer::{index_facts, keep_realization, keep_status, prepare};
use spec_graph_engine::judge::realization::{Realized, realization};
use spec_graph_engine::judge::review::{Change, changed_lines, review};
use spec_graph_engine::judge::status::{Built, status};
use spec_graph_engine::judge::{JobError, Stop};
use spec_graph_engine::project::Repository;
use spec_graph_engine::rules::{Check, Finding, Scope, check, compare};
use spec_graph_engine::stored::judgments;

use crate::asking::Asking;
use crate::graph::ProjectGraph;
use crate::store::now;
use crate::work::{
    Commit, FromModels, Indexed, Project, Stopped, generation, indexed, review_answer, slot,
};

/// The pairs of passages judged when nobody says how many.
const PAIRS: u64 = 150;
const MOST_PAIRS: u64 = 2000;
/// The answers of the realization judge a run lists.
const ANSWERS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// The graph, with the facts of its documents.
    Index,
    /// The facts and their vectors, for the reviews to come.
    Prepare,
    Contradictions,
    Realization,
    Status,
    Review,
}

impl Job {
    /// Those a run is asked for by name; a review has its own route.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "index" => Self::Index,
            "prepare" => Self::Prepare,
            "contradictions" => Self::Contradictions,
            "realization" => Self::Realization,
            "status" => Self::Status,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Prepare => "prepare",
            Self::Contradictions => "contradictions",
            Self::Realization => "realization",
            Self::Status => "status",
            Self::Review => "review",
        }
    }

    /// It pairs facts by the closeness of their names.
    pub fn needs_vectors(self) -> bool {
        matches!(self, Self::Prepare | Self::Contradictions | Self::Review)
    }

    /// Why the project cannot have it.
    pub fn refused(self, scope: &Scope) -> Option<&'static str> {
        let documents = matches!(scope, Scope::Documents { .. });
        (self == Self::Status && documents).then_some(
            "whether requirements are built is judged for gears' documents only \
             (a scope like `gears/a gears/b`)",
        )
    }
}

impl From<JobError> for Stopped {
    fn from(e: JobError) -> Self {
        match e {
            JobError::Stopped(Stop::Cancelled) => Self::Cancelled,
            JobError::Stopped(Stop::NoModel(why)) => Self::Other(anyhow::Error::msg(why)),
            JobError::Project(e) => Self::Other(e.into()),
            JobError::Storage(e) => Self::Storage(e),
        }
    }
}

/// What a job works on.
pub struct Work {
    pub project: Project,
    pub commit: Commit,
    /// A review's other side.
    pub base: Option<Commit>,
    pub graph: ProjectGraph,
    pub params: Value,
}

impl Work {
    pub async fn run(&self, job: Job, m: &Asking) -> Result<Value, Stopped> {
        let mut out = match job {
            Job::Index => self.index(m).await?,
            Job::Prepare => {
                let read = prepare(m, &self.commit, &self.project.reading.scope).await?;
                json!({
                    "documents": read.documents, "facts": read.facts, "dropped": read.dropped,
                    "unread": read.unread,
                })
            }
            Job::Contradictions => self.contradictions(m).await?,
            Job::Realization => self.realization(m).await?,
            Job::Status => self.status(m).await?,
            Job::Review => self.review(m).await?,
        };
        if let Some(why) = m.luck.none() {
            return Err(Stopped::Other(anyhow::Error::msg(why)));
        }
        out["job"] = json!(job.name());
        out["revision"] = json!(self.commit.revision());
        if job.needs_vectors() {
            out["embeddings"] = json!(m.embedder.is_some());
        }
        Ok(out)
    }

    /// The graph at the commit: what a model says is added to one that is.
    async fn indexed(&self, m: &Asking) -> Result<Indexed, Stopped> {
        let known = FromModels::read(&self.graph).await?.into_judgments();
        let (project, commit) = (self.project.clone(), self.commit.clone());
        indexed(project, commit, &self.graph, known, &*m.progress).await
    }

    async fn index(&self, m: &Asking) -> Result<Value, Stopped> {
        let Indexed {
            mut answer, check, ..
        } = self.indexed(m).await?;
        let scope = &self.project.reading.scope;
        let read = index_facts(
            m,
            &self.graph,
            &self.commit,
            scope,
            &check.graph,
            generation()?,
        );
        let read = read.await?;
        answer["facts"] = json!(read.facts);
        answer["dropped"] = json!(read.dropped);
        answer["unread"] = json!(read.unread);
        Ok(answer)
    }

    async fn keep(&self, findings: &[Finding], of: &str, check: &Check) -> Result<(), Stopped> {
        let found = Found {
            findings,
            label: &format!("{}/{of}", self.project.id),
            revision: self.commit.revision(),
            at: &now().1,
        };
        Ok(keep_findings(&self.graph, found, &check.graph, &check.registry).await?)
    }

    async fn contradictions(&self, m: &Asking) -> Result<Value, Stopped> {
        let check = self.indexed(m).await?.check;
        let cap = self.params.get("cap").and_then(Value::as_u64);
        let cap = cap.unwrap_or(PAIRS).clamp(1, MOST_PAIRS);
        let most = usize::try_from(cap).unwrap_or(usize::MAX);
        let scope = &self.project.reading.scope;
        let found = contradictions(m, &self.commit, scope, &check, most).await?;
        self.keep(&found.findings, "contradictions", &check).await?;
        Ok(json!({
            "confirmed": found.findings.len(), "pairs": found.pairs, "judged": found.judged,
            "undecided": found.undecided,
        }))
    }

    /// The rules' check, by what the models answered before.
    async fn check(&self, judged: &[spec_graph_engine::rules::Judgment]) -> Result<Check, Stopped> {
        let _slot = slot().await?;
        let settings = self.project.in_force(judged);
        let check = check(&self.commit, &self.project.reading.scope, settings);
        Ok(check.map_err(anyhow::Error::from)?)
    }

    async fn realization(&self, m: &Asking) -> Result<Value, Stopped> {
        self.indexed(m).await?;
        let before = judgments(&self.graph).await?;
        // without the answers there are: each is asked about again
        let open = self.check(&[]).await?;
        let scope = &self.project.reading.scope;
        let found = realization(m, &self.graph, &self.commit, scope, &open).await?;
        let (revision, at) = (self.commit.revision(), now().1);
        keep_realization(&self.graph, &found, &open.graph, revision, &at).await?;
        let known = judgments(&self.graph).await?;
        let settled = self.check(&known).await?;
        self.keep(&settled.findings, "rules", &settled).await?;
        let yes = found.judgments.iter().filter(|j| j.realized).count();
        let before = before.iter().filter(|j| j.realized);
        let before: HashSet<&str> = before.map(|j| j.requirement.as_str()).collect();
        Ok(json!({
            "asked": found.asked.len(), "judged": found.judgments.len(), "confirmed": yes,
            "answers": answers(&found, &open, &before),
        }))
    }

    async fn status(&self, m: &Asking) -> Result<Value, Stopped> {
        let check = self.indexed(m).await?.check;
        let scope = &self.project.reading.scope;
        let found = status(m, &self.commit, scope, &check).await?;
        let (revision, at) = (self.commit.revision(), now().1);
        keep_status(&self.graph, &found, &check.graph, revision, &at).await?;
        let of = |built: Built| found.found.iter().filter(|s| s.built == built).count();
        Ok(json!({
            "asked": found.asked.len(), "judged": found.found.len(),
            "built": of(Built::Yes), "partial": of(Built::Partial), "not_built": of(Built::No),
        }))
    }

    async fn review(&self, m: &Asking) -> Result<Value, Stopped> {
        let started = Instant::now();
        let base = self.base.as_ref();
        let base = base.ok_or_else(|| anyhow::anyhow!("a review without a base"))?;
        let scope = &self.project.reading.scope;
        let (mut compared, lines) = {
            let _slot = slot().await?;
            let settings = self.project.in_force(&[]);
            let compared = compare(base, &self.commit, scope, settings);
            let compared = compared.map_err(anyhow::Error::from)?;
            let patches = self.commit.0.patches(base.revision())?;
            let lines = patches
                .into_iter()
                .map(|(p, text)| (p, changed_lines(&text)));
            (compared, lines.collect::<BTreeMap<_, _>>())
        };
        let change = Change {
            base,
            head: &self.commit,
            scope,
            compared: &compared,
            lines: &lines,
        };
        let found = review(m, change).await?;
        compared.new.extend(found.findings);
        let mut out = review_answer(base, &self.commit, &compared)?;
        out["project"] = json!(self.project.id);
        out["seconds"] = json!(started.elapsed().as_secs());
        out["pairs"] = json!(found.pairs);
        out["judged"] = json!(found.judged);
        out["undecided"] = json!(found.undecided);
        Ok(out)
    }
}

/// What a run said of each requirement, for people to read: those it confirms
/// first, the new ones before those confirmed in an earlier run (`before`).
fn answers(found: &Realized, check: &Check, before: &HashSet<&str>) -> Vec<Value> {
    let mut said: Vec<_> = found
        .judgments
        .iter()
        .map(|j| (j, j.realized && !before.contains(j.requirement.as_str())))
        .collect();
    said.sort_by_key(|(j, new)| (!j.realized, !new, j.requirement.as_str()));
    let title = |key: &str| {
        let node = check.graph.nodes.get(key);
        node.and_then(|n| n.payload.get("title"))
    };
    said.into_iter()
        .take(ANSWERS)
        .map(|(j, new)| {
            json!({
                "requirement": j.requirement, "title": title(&j.requirement),
                "realized": j.realized, "new": new, "elements": j.elements,
                "quote": j.quote, "path": j.path, "line": j.lines.first(),
            })
        })
        .collect()
}
