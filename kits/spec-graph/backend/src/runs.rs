//! The index without a model as a background run (`studio-tasks`). A run
//! belongs to its project's tenant, and one of a project goes at a time.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use spec_graph_engine::storage::StorageError;
use studio_kit_ports::reach::{Reached, RunReach};
use studio_kit_ports::tasks::{
    NewRun, RecentRuns, RunRecord, RunState, TASK_QUEUE_INSTANCE_ID, TaskContext, TaskHandler,
    TaskOutcome, TaskQueue,
};
use toolkit::client_hub::{ClientHub, ClientScope};
use tracing::warn;
use uuid::Uuid;

use crate::graph::ProjectGraph;
use crate::rest::State;
use crate::store::rfc3339;
use crate::work::{Follow, FromModels, Stopped, indexed};

/// Kept with every run: renaming it orphans what is queued.
const INDEX: &str = "spec_graph.index";
/// The job it does, as the routes name it.
pub const MODEL_FREE: &str = "index";
/// Runs looked through for one of them.
const RECENT: u64 = 200;
const POLL: Duration = Duration::from_millis(500);

/// What a run carries.
#[derive(Debug, Serialize, Deserialize)]
struct Payload {
    /// The commit the branch was at when the run was asked for.
    revision: String,
    params: Value,
}

pub struct IndexTask(pub Arc<State>);

struct Progress<'a>(&'a TaskContext);

#[async_trait]
impl Follow for Progress<'_> {
    async fn step(&self, stage: &str, done: usize, of: usize) -> bool {
        let phase = if of == 0 {
            stage.to_owned()
        } else {
            format!("{stage} {done}/{of}")
        };
        self.0.progress(phase).await;
        !self.0.cancelled()
    }
}

impl IndexTask {
    async fn index(&self, ctx: &TaskContext) -> Result<Value, Stopped> {
        let (st, id) = (&self.0, ctx.tenant);
        let said = |e: toolkit_canonical_errors::CanonicalError| Stopped::Other(e.into());
        let project = st.project(id).await.map_err(said)?;
        let commit = st.head(&ctx.security, &project, None).await.map_err(said)?;
        let reached = ctx.reach.as_ref().map(RunReach::home).ok_or_else(|| {
            anyhow::anyhow!("the run came without the core's proof of its project")
        })?;
        let graph = ProjectGraph::to_write(&st.hub, ctx.security.clone(), reached).await?;
        let judgments = FromModels::read(&graph).await?.into_judgments();
        let result = indexed(project, commit, &graph, judgments, &Progress(ctx))
            .await?
            .answer;
        st.keep_trace(id, &result).await;
        Ok(result)
    }
}

#[async_trait]
impl TaskHandler for IndexTask {
    fn task_type(&self) -> &'static str {
        INDEX
    }

    fn max_attempts(&self) -> i16 {
        3
    }

    async fn run(&self, ctx: &TaskContext) -> TaskOutcome {
        match self.index(ctx).await {
            Ok(result) => {
                let of = |key: &str| result.get(key).and_then(Value::as_u64).unwrap_or(0);
                let summary = format!("{} nodes, {} findings", of("nodes"), of("findings"));
                TaskOutcome::done_with(summary, result)
            }
            // the queue knows a run it was asked to cancel; this one goes again
            Err(Stopped::Cancelled) => TaskOutcome::Retry("the backend is stopping".to_owned()),
            // graph-storage was too busy to embed what it was given
            Err(Stopped::Storage(e @ StorageError::OutOfTime)) => TaskOutcome::Retry(e.to_string()),
            Err(Stopped::Storage(e)) => failed(&ctx.tenant, &e.to_string()),
            Err(Stopped::Other(e)) => failed(&ctx.tenant, &format!("{e:#}")),
        }
    }
}

fn failed(project: &Uuid, why: &str) -> TaskOutcome {
    warn!(%project, "studio-spec-graph: an index run failed: {why}");
    TaskOutcome::Failed(why.to_owned())
}

/// The project's index runs.
pub struct Runs {
    queue: Arc<dyn TaskQueue>,
    recent: Arc<dyn RecentRuns>,
    project: Reached,
}

impl Runs {
    /// `None` where the deployment keeps no background runs.
    pub fn of(hub: &ClientHub, project: Reached) -> Option<Self> {
        let scope = ClientScope::gts_id(TASK_QUEUE_INSTANCE_ID);
        Some(Self {
            queue: hub.get_scoped::<dyn TaskQueue>(&scope).ok()?,
            recent: hub.get::<dyn RecentRuns>().ok()?,
            project,
        })
    }

    pub async fn start(
        &self,
        revision: &str,
        params: Value,
        key: Option<&str>,
    ) -> anyhow::Result<Value> {
        let tenant = self.project.tenant();
        let payload = Payload {
            revision: revision.to_owned(),
            params,
        };
        let run = NewRun {
            tenant,
            task_type: INDEX,
            payload: serde_json::to_value(&payload)?,
            partition_key: Some(&tenant.to_string()),
            idempotency_key: key,
            coalesce_queued: false,
            notify_workspace_id: None,
        };
        let id = self.queue.enqueue(&self.project, run).await?;
        let run = self.get(id, Duration::ZERO).await?;
        run.ok_or_else(|| anyhow::anyhow!("run {id} was queued and cannot be read"))
    }

    /// Newest first.
    pub async fn list(&self, limit: u64) -> anyhow::Result<Vec<Value>> {
        let runs = self.recent.runs_of_type(&self.project, INDEX, 0, limit);
        let (runs, _) = runs.await?;
        Ok(runs.iter().map(|r| self.shown(r)).collect())
    }

    /// Whether one has not ended yet.
    pub async fn going(&self) -> anyhow::Result<bool> {
        let runs = self.recent.runs_of_type(&self.project, INDEX, 0, RECENT);
        for run in runs.await?.0 {
            if !RunState::parse(&run.state)?.is_terminal() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A run, after waiting so long for it to end; `None` when it is none of
    /// the project's index runs.
    pub async fn get(&self, id: Uuid, wait: Duration) -> anyhow::Result<Option<Value>> {
        let until = tokio::time::Instant::now() + wait;
        loop {
            let runs = self.recent.runs_of_type(&self.project, INDEX, 0, RECENT);
            let (runs, _) = runs.await?;
            let Some(run) = runs.iter().find(|r| r.id == id) else {
                return Ok(None);
            };
            let ended = RunState::parse(&run.state)?.is_terminal();
            if ended || tokio::time::Instant::now() + POLL > until {
                return Ok(Some(self.shown(run)));
            }
            tokio::time::sleep(POLL).await;
        }
    }

    pub async fn cancel(&self, id: Uuid) -> anyhow::Result<Option<Value>> {
        let Some(run) = self.get(id, Duration::ZERO).await? else {
            return Ok(None);
        };
        let state = run.get("state").and_then(Value::as_str).unwrap_or("");
        if RunState::parse(state)?.is_terminal() {
            return Ok(Some(run));
        }
        self.queue.request_cancel(&self.project, id).await?;
        self.get(id, Duration::ZERO).await
    }

    fn shown(&self, run: &RunRecord) -> Value {
        shown(self.project.tenant(), run)
    }
}

fn shown(project: Uuid, run: &RunRecord) -> Value {
    let at = |t: Option<time::OffsetDateTime>| t.map(rfc3339);
    let result = run.result.as_ref();
    let revision = result.and_then(|r| r.get("revision"));
    json!({
        "id": run.id,
        "project": project,
        "job": MODEL_FREE,
        "state": run.state,
        "params": run.payload.get("params"),
        "revision": revision.or_else(|| run.payload.get("revision")),
        "created": rfc3339(run.created_at),
        "finished": at(run.finished_at),
        "progress": run.progress.as_deref().map(progress),
        "result": result,
        "error": run.last_error,
    })
}

/// `graph 2/5`, as [`Progress`] writes it.
fn progress(phase: &str) -> Value {
    let (stage, counter) = phase.split_once(' ').unwrap_or((phase, ""));
    let counter = counter.split_once('/');
    let number = |n: Option<&str>| n.and_then(|n| n.parse::<u64>().ok());
    json!({
        "stage": stage,
        "done": number(counter.map(|c| c.0)),
        "total": number(counter.map(|c| c.1)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_shows_its_stage_and_where_it_is() {
        let record = RunRecord {
            id: Uuid::from_u128(1),
            state: "running".into(),
            payload: json!({"revision": "abc", "params": {"facts": false}}),
            progress: Some("graph 2/5".into()),
            summary: None,
            result: None,
            last_error: None,
            requested_by: Uuid::nil(),
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            finished_at: None,
        };
        let run = shown(Uuid::from_u128(7), &record);
        assert_eq!(
            run["progress"],
            json!({"stage": "graph", "done": 2, "total": 5})
        );
        assert_eq!(run["revision"], "abc");
        assert_eq!(run["created"], "1970-01-01T00:00:00Z");
        assert_eq!(
            progress("rules"),
            json!({"stage": "rules", "done": null, "total": null})
        );
    }
}
