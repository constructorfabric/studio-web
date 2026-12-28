//! The runs of the jobs that ask a model. Each goes in this process as the
//! person who asked for it, on a key of theirs: a queue's worker reaches no
//! person's key. The run's row says where it is, and that it is alive; one
//! whose backend stopped reads `interrupted`, and what its model had answered
//! is kept for the next.
//!
//! A project's runs go one after another, in the order asked for.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use studio_kit_ports::models::{KeyOption, ModelProviders};
use studio_kit_ports::reach::reach;
use tokio::sync::Semaphore;
use tokio::time::MissedTickBehavior;
use toolkit_security::SecurityContext;
use tracing::{info, warn};
use uuid::Uuid;

use crate::asking::{Asking, Luck, Progress};
use crate::graph::ProjectGraph;
use crate::jobs::{Job, Work};
use crate::rest::State;
use crate::runs::Runs;
use crate::store::{NewRun, Store, rfc3339, runs};
use crate::work::Stopped;

/// Jobs at once in this process: each holds a repository and its facts.
const AT_ONCE: usize = 2;
static JOBS: Semaphore = Semaphore::const_new(AT_ONCE);
/// Runs of a project that wait for their turn.
pub const WAITING: usize = 10;
const BEAT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(500);

/// A job as a person asked for it.
pub struct Asked {
    pub ctx: SecurityContext,
    pub project: Uuid,
    pub job: Job,
    pub params: Value,
    pub key: KeyOption,
    pub providers: Arc<dyn ModelProviders>,
    pub idempotency_key: Option<String>,
    /// The index runs of the project, which go first.
    pub index_runs: Option<Runs>,
}

/// Starts a run and follows it to its end in the background.
pub async fn start(st: &Arc<State>, store: &Store, asked: Asked) -> anyhow::Result<Value> {
    let model = asked.key.model.as_deref().unwrap_or("");
    let run = NewRun {
        job: asked.job.name().to_owned(),
        params: asked.params.clone(),
        model: format!("{}/{model}", asked.key.provider),
        asked_by: asked.ctx.subject_id(),
        idempotency_key: asked.idempotency_key.clone(),
    };
    let (run, new) = store.add_run(asked.project, run).await?;
    let answer = shown(&run);
    if new {
        tokio::spawn(follow(Arc::clone(st), store.clone(), run.id, asked));
    }
    Ok(answer)
}

async fn follow(st: Arc<State>, store: Store, id: Uuid, asked: Asked) {
    let (project, job) = (asked.project, asked.job.name());
    let progress = Arc::new(Progress::default());
    let mut work = std::pin::pin!(work(&st, &store, id, asked, &progress));
    let mut beat = tokio::time::interval(BEAT);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let ended = loop {
        tokio::select! {
            ended = &mut work => break ended,
            _ = beat.tick() => match store.beat(project, id, progress.take(), None).await {
                Ok(true) => {}
                Ok(false) => progress.cancel.cancel(),
                Err(error) => warn!(%project, "studio-spec-graph: a run's sign of life was lost: {error:#}"),
            },
        }
    };
    let kept = match ended {
        Ok(result) => {
            info!(%project, job, "studio-spec-graph: a run succeeded");
            store
                .finish_run(project, id, "succeeded", Some(result), None)
                .await
        }
        Err(Stopped::Cancelled) => store.finish_run(project, id, "cancelled", None, None).await,
        Err(Stopped::Storage(e)) => failed(&store, project, id, job, &e.to_string()).await,
        Err(Stopped::Other(e)) => failed(&store, project, id, job, &format!("{e:#}")).await,
    };
    if let Err(error) = kept {
        warn!(%project, job, "studio-spec-graph: how a run ended was not kept: {error:#}");
    }
    if let Err(error) = store.forget(project).await {
        warn!(%project, "studio-spec-graph: old runs were not dropped: {error:#}");
    }
}

async fn failed(
    store: &Store,
    project: Uuid,
    id: Uuid,
    job: &str,
    why: &str,
) -> anyhow::Result<()> {
    warn!(%project, job, "studio-spec-graph: a run failed: {why}");
    store
        .finish_run(project, id, "failed", None, Some(why))
        .await
}

/// Waits until the run is the project's first.
async fn turn(store: &Store, id: Uuid, asked: &Asked, progress: &Progress) -> Result<(), Stopped> {
    loop {
        let going = store.going(asked.project).await?;
        let first = going.first().is_none_or(|r| r.id == id);
        let index = match &asked.index_runs {
            Some(runs) if first => runs.going().await?,
            _ => false,
        };
        if first && !index {
            return Ok(());
        }
        tokio::select! {
            () = progress.cancel.cancelled() => return Err(Stopped::Cancelled),
            () = tokio::time::sleep(BEAT) => {}
        }
    }
}

async fn work(
    st: &Arc<State>,
    store: &Store,
    id: Uuid,
    asked: Asked,
    progress: &Arc<Progress>,
) -> Result<Value, Stopped> {
    turn(store, id, &asked, progress).await?;
    let _slot = tokio::select! {
        () = progress.cancel.cancelled() => return Err(Stopped::Cancelled),
        slot = JOBS.acquire() => slot.map_err(anyhow::Error::from)?,
    };
    store.start_run(asked.project, id).await?;
    let said = |e: toolkit_canonical_errors::CanonicalError| Stopped::Other(e.into());
    let (ctx, job) = (asked.ctx, asked.job);
    let project = st.project(asked.project).await.map_err(said)?;
    let branch = |name: &str| asked.params.get(name).and_then(Value::as_str);
    let commit = st.head(&ctx, &project, branch("head")).await;
    let commit = commit.map_err(said)?;
    let base = match branch("base") {
        Some(base) => Some(st.head(&ctx, &project, Some(base)).await.map_err(said)?),
        None => None,
    };
    let revision = commit.0.commit().to_owned();
    store.beat(asked.project, id, None, Some(revision)).await?;
    let reached = reach(&st.hub, &ctx, asked.project)
        .await
        .map_err(anyhow::Error::from)?;
    let graph = ProjectGraph::to_write(&st.hub, ctx.clone(), &reached).await?;
    let embedder = if job.needs_vectors() {
        st.embedders.get().await?
    } else {
        None
    };
    let (store, progress) = (store.clone(), Arc::clone(progress));
    let runtime = tokio::runtime::Handle::current();
    // a thread of its own: the engine reads and compares between questions
    let done = tokio::task::spawn_blocking(move || {
        let asking = Asking {
            providers: asked.providers,
            ctx,
            key: asked.key,
            store,
            project: asked.project,
            embedder,
            progress,
            luck: Luck::default(),
        };
        let work = Work {
            project,
            commit,
            base,
            graph,
            params: asked.params,
        };
        runtime.block_on(work.run(job, &asking))
    });
    let result = done.await.map_err(anyhow::Error::from)??;
    st.keep_trace(asked.project, &result).await;
    Ok(result)
}

/// A run, after waiting so long for it to end.
pub async fn get(
    store: &Store,
    project: Uuid,
    id: Uuid,
    wait: Duration,
) -> anyhow::Result<Option<Value>> {
    let until = tokio::time::Instant::now() + wait;
    store.going(project).await?;
    loop {
        let Some(run) = store.run(project, id).await? else {
            return Ok(None);
        };
        if run.finished.is_some() || tokio::time::Instant::now() + POLL > until {
            return Ok(Some(shown(&run)));
        }
        tokio::time::sleep(POLL).await;
    }
}

/// As an index run is shown.
pub fn shown(run: &runs::Model) -> Value {
    json!({
        "id": run.id,
        "project": run.project,
        "job": run.job,
        "state": run.state,
        "params": run.params,
        "model": run.model,
        "revision": run.revision,
        "created": rfc3339(run.created),
        "started": run.started.map(rfc3339),
        "finished": run.finished.map(rfc3339),
        "progress": run.progress,
        "result": run.result,
        "error": run.error,
    })
}

/// The latest model review of each branch, as the list of reviews has them.
pub fn reviews(runs: &[runs::Model]) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let latest = runs
        .iter()
        .filter(|r| seen.insert(r.params["head"].clone()));
    latest
        .map(|r| {
            json!({
                "kind": "model",
                "base": r.params["base"],
                "head": r.params["head"],
                "head_rev": r.revision,
                "at": rfc3339(r.finished.unwrap_or(r.created)),
                "run": shown(r),
            })
        })
        .collect()
}
