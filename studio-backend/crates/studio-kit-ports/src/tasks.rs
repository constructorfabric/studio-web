//! The task contract, the registry that binds a task type to code, the
//! queue's client traits as the ClientHub publishes them (`studio-tasks`), and
//! the schedules a gear keeps ([`Schedules`], `studio-scheduler`).
//!
//! ## Why the registry is a process-global
//!
//! A handler needs runtime state — the service that actually does the work —
//! so it cannot be submitted at link time the way `inventory` submits gears.
//! It has to be registered during some gear's `init`. But gear `init` order is
//! a topological sort over declared dependencies, and a handler's owner has no
//! reason to depend on `studio-tasks`: `studio-connector` does not need the
//! task manager to serve its REST surface, it only wants its imports to
//! survive a restart.
//!
//! Publishing the registry on the ClientHub would therefore be a race: a gear
//! whose `init` ran before `studio-tasks`' could not find it. So the registry
//! is a process-global in this crate, the one place the core and a kit's
//! crate both reach. That is honest for a single-binary
//! assembly — it is the same scope `inventory` already uses for the gear set
//! itself — and it removes the ordering question rather than answering it.
//!
//! Registration is idempotent per task type and refuses a second, different
//! handler for the same type: two gears claiming one task type is a bug that
//! should be loud at boot, not a coin toss at dispatch.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use serde_json::Value;
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use toolkit_security::SecurityContext;
use tracing::info;
use uuid::Uuid;

use crate::reach::Reached;

/// What a handler did with a task.
#[derive(Debug, Clone)]
pub enum TaskOutcome {
    /// Finished. `summary` is one line for a person — "412 nodes, 39 edges",
    /// not a log. `result` is for a program, and its shape belongs to the task
    /// type: this gear stores it and does not read it.
    ///
    /// Built through [`TaskOutcome::done`] / [`TaskOutcome::done_with`] /
    /// [`TaskOutcome::nothing`] rather than by hand.
    Done {
        summary: Option<String>,
        result: Option<Value>,
    },
    /// Did not finish, but might next time: a rate limit, a provider that is
    /// down, a lock somebody else holds. Retried with backoff up to the
    /// dispatcher's cap.
    Retry(String),
    /// Will not finish without a human. Goes straight to the dead-letter table
    /// and the run reads `failed`.
    Failed(String),
}

impl TaskOutcome {
    /// Finished, with a line for the history.
    pub fn done(summary: impl Into<String>) -> Self {
        Self::Done {
            summary: Some(summary.into()),
            result: None,
        }
    }

    /// Finished, with a line for a person and a result for a program.
    pub fn done_with(summary: impl Into<String>, result: Value) -> Self {
        Self::Done {
            summary: Some(summary.into()),
            result: Some(result),
        }
    }
}

/// Everything a handler is given, and the only things it may assume.
pub struct TaskContext {
    /// Tenant the run belongs to. Every read and write a handler makes must be
    /// scoped to it.
    pub tenant: Uuid,
    pub run_id: Uuid,
    /// Which task type this run is. Redundant for a handler that serves one
    /// type — which is all of them today — and there for the diagnostics a
    /// handler puts in its own logs.
    pub task_type: String,
    /// Whatever the caller enqueued. The handler owns its own shape and is
    /// responsible for refusing a payload it does not recognise — a task
    /// enqueued by an older version of the code is a real case.
    pub payload: Value,
    /// 1 on the first attempt. A handler that wants to behave differently on a
    /// later attempt (skip an expensive precheck, say) reads this.
    pub attempt: i16,
    /// What the run had recorded when this attempt began: the last
    /// [`SyncReporter::set_with`] detail, or the result of an earlier
    /// attempt. A retry (`POST /runs/{id}/retry`) keeps it, so a handler that
    /// records each step it finished continues where the last attempt
    /// stopped. `None` on a first attempt.
    pub recorded: Option<Value>,
    /// The worker's identity for this tenant. Not the identity of whoever
    /// asked: see the module note in `studio-tasks`' dispatcher.
    ///
    /// Used by any handler that calls another gear — a repository import
    /// reaching `studio-connector`, a delivery reaching the notifier. The
    /// retention sweep touches only its own tables, so nothing reads it yet.
    pub security: SecurityContext,
    /// The core's proof of the run's tenant, its worker acting there, and of
    /// who asked for the run ([`crate::reach::RunReach`]): what a handler
    /// hands a port that acts in a tenant, and asks the core with for any
    /// other tenant ([`crate::reach::reach_for_run`]). Made by the
    /// dispatcher; `None` in a test's context.
    pub reach: Option<crate::reach::RunReach>,
    /// Cancelled when somebody asked the run to stop, and when the process is
    /// shutting down. **Cooperative**: a handler that never checks it cannot be
    /// stopped, and cancellation will report as a request that was not honoured.
    pub cancel: CancellationToken,
    /// Report the current phase, for the poll endpoint. Cheap to call but not
    /// free — one UPDATE — so call it per phase, not per item.
    #[doc(hidden)]
    pub progress: Arc<dyn ProgressSink>,
}

impl TaskContext {
    /// Record what the run is doing now.
    pub async fn progress(&self, phase: impl Into<String>) {
        self.progress
            .set(self.tenant, self.run_id, phase.into(), None)
            .await;
    }

    /// Record what the run is doing now and what it has counted so far: the
    /// detail lands in the run's `result` and in the `task.progress` event,
    /// as [`SyncReporter::set_with`]'s does. One UPDATE each, so a caller
    /// that counts per item throttles first.
    pub async fn progress_with(&self, phase: impl Into<String>, detail: Value) {
        self.progress
            .set(self.tenant, self.run_id, phase.into(), Some(detail))
            .await;
    }

    /// A progress handle for code that cannot await, and the task that drains
    /// it.
    ///
    /// Work that predates runs reports its phase from a plain `fn` — a
    /// `&dyn Fn(String)` callback, or a `&self` method deep in a pipeline —
    /// which cannot await a database write. The [`SyncReporter`] takes those
    /// calls without blocking and the returned task turns each one into a
    /// progress update.
    ///
    /// The channel is unbounded because a report must never make the work wait,
    /// and the work reports per phase, not per item. Drop the reporter and await
    /// the handle to be sure the last line was written:
    ///
    /// ```ignore
    /// let (progress, drain) = ctx.progress_bridge();
    /// let outcome = walk(&progress).await;
    /// drop(progress);
    /// let _ = drain.await;
    /// ```
    pub fn progress_bridge(&self) -> (SyncReporter, JoinHandle<()>) {
        let (tx, mut rx) = mpsc::unbounded_channel::<(String, Option<Value>)>();
        let sink = Arc::clone(&self.progress);
        let (tenant, run_id) = (self.tenant, self.run_id);
        let drain = tokio::spawn(async move {
            while let Some((phase, detail)) = rx.recv().await {
                sink.set(tenant, run_id, phase, detail).await;
            }
        });
        (
            SyncReporter {
                tx,
                stop: self.cancel.clone(),
            },
            drain,
        )
    }

    /// Whether a person asked this run to stop -- read from the run, unlike
    /// [`Self::cancelled`], which a shutdown of the process trips too. A
    /// handler that can go on in a later attempt hands over on a shutdown
    /// and stops for good only when this says so.
    pub async fn stop_requested(&self) -> bool {
        self.progress.stop_requested(self.tenant, self.run_id).await
    }

    /// Whether somebody has asked this run to stop.
    ///
    /// A long-running handler should check this between units of work and
    /// return [`TaskOutcome::Failed`] with a reason mentioning cancellation, or
    /// finish early with [`TaskOutcome::Done`] — whichever leaves the world in
    /// a coherent state.
    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// A context for driving a handler's own methods in a unit test, with no
    /// queue behind it.
    ///
    /// Only the dispatcher may build a real one -- `progress` is this
    /// module's -- and that is right for the product: a handler must not be
    /// able to forge a run. A test of what a handler WRITES, though, needs a
    /// context to hand it and no database to report progress into, so its
    /// progress goes nowhere and it is never cancelled.
    #[cfg(feature = "test-support")]
    pub fn for_tests(payload: Value, security: SecurityContext) -> Self {
        struct Nowhere;
        #[async_trait]
        impl ProgressSink for Nowhere {
            async fn set(&self, _: Uuid, _: Uuid, _: String, _: Option<Value>) {}
        }
        Self {
            tenant: security.subject_tenant_id(),
            run_id: Uuid::new_v4(),
            task_type: String::new(),
            payload,
            attempt: 1,
            recorded: None,
            security,
            reach: None,
            cancel: CancellationToken::new(),
            progress: Arc::new(Nowhere),
        }
    }
}

/// Progress reporting from code that cannot await. Built by
/// [`TaskContext::progress_bridge`].
#[derive(Clone)]
pub struct SyncReporter {
    tx: mpsc::UnboundedSender<(String, Option<Value>)>,
    /// The run's token ([`TaskContext::cancelled`]), for walks that hold
    /// only the reporter and must stop at their next safe point.
    stop: CancellationToken,
}

impl SyncReporter {
    /// Record the current phase.
    pub fn set(&self, phase: impl Into<String>) {
        self.send(phase.into(), None);
    }

    /// Record the current phase and what the run has counted so far.
    ///
    /// The detail lands in the run's `result`, where a poll endpoint reads it:
    /// partial while the run works, replaced by the handler's own result when
    /// it finishes. That is why the two want the same shape — an import's poll
    /// response must not lose its comment count the moment it succeeds.
    pub fn set_with(&self, phase: impl Into<String>, detail: Value) {
        self.send(phase.into(), Some(detail));
    }

    /// Whether the run was asked to stop (a person's cancel or a shutdown).
    /// A walk checks it where it checks its deadline -- between pages and
    /// portions, never inside a write -- and stops as if out of time, so
    /// what it stored stays consistent and the next attempt goes on.
    pub fn stop_asked(&self) -> bool {
        self.stop.is_cancelled()
    }

    /// A reporter nobody reads, for tests of code that reports progress.
    #[cfg(feature = "test-support")]
    pub fn detached() -> Self {
        let (tx, _rx) = mpsc::unbounded_channel();
        Self {
            tx,
            stop: CancellationToken::new(),
        }
    }

    /// A [`Self::detached`] reporter whose run was asked to stop.
    #[cfg(feature = "test-support")]
    pub fn detached_stopped() -> Self {
        let r = Self::detached();
        r.stop.cancel();
        r
    }

    fn send(&self, phase: String, detail: Option<Value>) {
        // A closed channel means the drain is gone, which happens on the way
        // out. Losing a progress line then is not worth noticing.
        let _ = self.tx.send((phase, detail));
    }
}

/// How a [`TaskContext`] writes progress back. A trait so the contract does not
/// drag a database handle through every handler signature.
#[async_trait]
#[doc(hidden)]
pub trait ProgressSink: Send + Sync + 'static {
    /// `detail`, when given, replaces the run's `result`; `None` leaves
    /// whatever is there alone, so a phase line does not erase counts an
    /// earlier one reported.
    async fn set(&self, tenant: Uuid, run_id: Uuid, phase: String, detail: Option<Value>);

    /// Whether the run's cancel flag is set. Here because the sink is the
    /// one handle a context has on its run's row.
    async fn stop_requested(&self, _tenant: Uuid, _run_id: Uuid) -> bool {
        false
    }
}

/// A run the queue ended without its handler saying so: given up on after
/// attempts that never reported back, out of attempts, or cancelled.
pub struct EndedByQueue<'a> {
    pub tenant: Uuid,
    pub run_id: Uuid,
    /// What the run was enqueued with.
    pub payload: &'a Value,
    /// What the run had recorded: its last progress detail.
    pub recorded: Option<&'a Value>,
    /// `true` when somebody cancelled it; `false` when it failed.
    pub cancelled: bool,
    /// Why, in words.
    pub reason: &'a str,
    /// The worker's identity in the run's tenant.
    pub security: &'a SecurityContext,
    /// The core's proof of the run's tenant as its worker reaches it: what
    /// the handler records the ending on (`records::KitRecords` and the
    /// like), as a run does on `RunReach::home`. `None` when the core could
    /// not make one.
    pub reach: Option<&'a crate::reach::Reached>,
}

/// One kind of background work.
#[async_trait]
pub trait TaskHandler: Send + Sync + 'static {
    /// Stable identifier, `<gear>.<verb>` — `connector.graph_sync`,
    /// `notify.deliver`. It is stored on every run and on every queue payload,
    /// so it is a wire contract: renaming one orphans the runs already queued
    /// under the old name.
    fn task_type(&self) -> &'static str;

    /// Do the work.
    ///
    /// Runs outside any database transaction, with a lease — so it may take as
    /// long as it needs, and it must be safe to run twice. A handler that
    /// cannot be made idempotent has to make its own writes conditional.
    async fn run(&self, ctx: &TaskContext) -> TaskOutcome;

    /// How many attempts this kind of work gets before it is dead-lettered.
    ///
    /// The default suits work that is expensive and rarely transient — a
    /// repository import that has failed five times is not usually about to
    /// succeed. Work whose failures are mostly rate limits wants more: a chat
    /// platform's 429 clears on its own, and giving up on a notification after
    /// five backoffs would drop a message the platform was only asking us to
    /// slow down about.
    fn max_attempts(&self) -> i16 {
        DEFAULT_MAX_ATTEMPTS
    }

    /// Whether its runs take a queue partition of their own instead of the
    /// one their key hashes to: work that is long and about a whole tenant
    /// rather than one thing in it (a component catalog sync), so that it
    /// holds up nothing but itself. A partition runs one thing at a time;
    /// every solo type shares the one partition kept for them.
    fn solo(&self) -> bool {
        false
    }

    /// The queue ended a run of this type without this handler saying how
    /// it ended (see [`EndedByQueue`]). A handler that keeps a record of its
    /// own work elsewhere -- a build's record that says `running` -- closes
    /// it here, so the record never outlives the run. Called at most once
    /// per ending, best-effort; must tolerate a record already closed.
    async fn ended_by_queue(&self, _ended: &EndedByQueue<'_>) {}
}

/// The process-wide task-type → handler map.
static HANDLERS: RwLock<BTreeMap<&'static str, Arc<dyn TaskHandler>>> =
    RwLock::new(BTreeMap::new());

/// Make a task type executable. Called by the gear that owns the work, during
/// its `init`.
///
/// # Errors
///
/// Refuses a second handler for a task type that already has one.
pub fn register(handler: Arc<dyn TaskHandler>) -> anyhow::Result<()> {
    let task_type = handler.task_type();
    let mut handlers = HANDLERS
        .write()
        .map_err(|_| anyhow::anyhow!("studio-tasks: handler registry poisoned"))?;
    if handlers.contains_key(task_type) {
        return Err(anyhow::anyhow!(
            "studio-tasks: task type '{task_type}' already has a handler — two gears \
             cannot own one task type"
        ));
    }
    handlers.insert(task_type, handler);
    info!(task_type, "studio-tasks: handler registered");
    Ok(())
}

/// The handler for a task type, if this deployment has one.
pub fn handler(task_type: &str) -> Option<Arc<dyn TaskHandler>> {
    HANDLERS.read().ok()?.get(task_type).cloned()
}

/// Every registered task type, for the REST surface and for refusing an
/// enqueue of something nothing can run.
pub fn known_task_types() -> Vec<&'static str> {
    HANDLERS
        .read()
        .map(|h| h.keys().copied().collect())
        .unwrap_or_default()
}

/// How many times a run is attempted before it is dead-lettered, unless its
/// handler says otherwise ([`TaskHandler::max_attempts`]).
///
/// Five, because a task is usually expensive — a repository import is tens of
/// seconds — and something that has failed five times for a transient-looking
/// reason is not usually transient.
pub const DEFAULT_MAX_ATTEMPTS: i16 = 5;

/// One request to run something.
#[derive(Debug, Clone)]
pub struct NewRun<'a> {
    pub tenant: Uuid,
    /// Must be a registered task type; an enqueue of something nothing can run
    /// is refused rather than parked.
    pub task_type: &'a str,
    pub payload: Value,
    /// Anything that must not run concurrently with itself — a connection id,
    /// a repository path. Runs sharing a key share a partition and therefore
    /// run in order. `None` spreads by run id, i.e. maximum parallelism.
    pub partition_key: Option<&'a str>,
    /// Makes a repeated enqueue one run. The scheduler always sets it.
    pub idempotency_key: Option<&'a str>,
    /// Hand back a run that is still waiting to start, instead of queueing a
    /// second one, when it has the same task type, partition key and payload.
    ///
    /// For work whose result depends only on when it runs, not on how often it
    /// was asked for: a repository sync asked for twice while the first is
    /// still queued produces the same graph once. Unlike `idempotency_key` it
    /// only ever joins a run that has not started, so asking again after one
    /// began still reads whatever changed meanwhile.
    ///
    /// With an `idempotency_key` too: a waiting run with no key is joined and
    /// takes this key, so a replay after it started still answers it; a
    /// waiting run under a different key is a different intent and is not
    /// joined.
    pub coalesce_queued: bool,
    /// Where to say so when this run ends, if anywhere: the workspace whose IDE
    /// session should be told.
    ///
    /// Carried, not derived. This gear does not read payloads — it runs work,
    /// it does not understand it — and a workspace is not something it could
    /// work out anyway: a run has a tenant, and a tenant is not a session. The
    /// caller knows which workspace its work was for, so the caller says.
    ///
    /// `None` means nobody is told, which is every run with no one waiting in
    /// an editor.
    pub notify_workspace_id: Option<Uuid>,
}

impl NewRun<'_> {
    /// Whether this run may be queued on `reached`: only in the tenant it
    /// proves. A kit queues work only where the core showed its caller (or
    /// its run) reaches (ADR-0079 Amendment 3); every queue refuses the rest
    /// with this answer.
    pub fn within(&self, reached: &Reached) -> anyhow::Result<()> {
        if self.tenant == reached.tenant() {
            Ok(())
        } else {
            Err(anyhow::anyhow!(
                "a run of '{}' in tenant {} cannot be queued on the proof of tenant {}: \
                 work is queued only in a tenant its caller reaches",
                self.task_type,
                self.tenant,
                reached.tenant()
            ))
        }
    }
}

/// ClientHub key under which the queue is published for other gears.
///
/// Not a plugin — nothing selects between implementations — so, like
/// the core's `NOTIFY_SENDER_INSTANCE_ID`, this id is the hub's scope
/// key and is not registered with the types-registry.
pub const TASK_QUEUE_INSTANCE_ID: &str = "cf.studio._.task_queue.v1~";

/// Enqueuing, for gears that produce work — including `studio-scheduler`.
///
/// Every call acts in one tenant on the core's proof of it ([`Reached`],
/// ADR-0079 Amendment 3): a run is queued only in the tenant proven, and a
/// run is read, stopped or retried by its id only within it -- a run of
/// another tenant answers as one that is not there. A route hands on the
/// proof it acts on; a run hands on its own
/// ([`crate::reach::RunReach::home`]) or the core's proof of another tenant
/// for it ([`crate::reach::reach_for_run`]).
#[async_trait]
pub trait TaskQueue: Send + Sync + 'static {
    /// Record and queue one run in `run.tenant`, returning its id, asked for
    /// by `reached`'s subject. Refused unless `run.tenant` is the tenant
    /// `reached` proves ([`NewRun::within`]).
    async fn enqueue(&self, reached: &Reached, run: NewRun<'_>) -> anyhow::Result<Uuid>;

    /// One run of the tenant `reached` proves, as another gear sees it — or
    /// `None` if it is gone, or is another tenant's.
    ///
    /// Here because a consumer that owns a task type has to answer for it: a
    /// scheduler's `forbid` policy is a statement about the run it produced
    /// last time, and a gear that kept its own poll endpoint has to serve it
    /// from the run rather than from a second copy of the truth.
    async fn run(&self, reached: &Reached, run: Uuid) -> anyhow::Result<Option<RunView>>;

    /// Ask a run of the tenant `reached` proves to stop, for a `replace`
    /// policy. Cooperative, like the REST verb it mirrors: it records the
    /// request and returns.
    async fn request_cancel(&self, reached: &Reached, run: Uuid) -> anyhow::Result<()>;

    /// Put a failed or cancelled run back on the queue, as
    /// `POST /runs/{id}/retry` does: for a gear whose caller asked for the
    /// same work again (the same idempotency key) after it gave up. The run
    /// keeps its recorded result, so a handler that records its steps
    /// continues where it stopped. Only a run of the tenant `reached` proves.
    async fn retry(&self, _reached: &Reached, _run: Uuid) -> anyhow::Result<()> {
        Err(anyhow::anyhow!("this queue cannot retry a run"))
    }

    /// The run of the tenant `reached` proves enqueued under
    /// `idempotency_key`, with its id: how a gear that keyed its run by its
    /// own record's id finds the run again (a build record says `running`;
    /// is its run still going?).
    async fn run_by_key(
        &self,
        _reached: &Reached,
        _idempotency_key: &str,
    ) -> anyhow::Result<Option<KeyedRun>> {
        Ok(None)
    }
}

/// The newest runs of a tenant, for a gear that summarizes what broke.
///
/// Separate from [`TaskQueue`] because it reads rather than adds work, and is
/// asked by a gear composing an overview for somebody the core has shown to
/// reach the tenant: the proof ([`Reached`]) is the tenant read (the
/// organization's overview walks its tree, one proof per tenant).
/// The runs themselves stay this gear's; the consumer gets what each did.
#[async_trait]
pub trait RecentRuns: Send + Sync + 'static {
    /// Up to `limit` runs of the tenant `reached` proves, newest first.
    async fn recent_runs(&self, reached: &Reached, limit: u64) -> anyhow::Result<Vec<RunSummary>>;

    /// One page (`offset`, up to `limit`) of the runs of one task type in the
    /// tenant `reached` proves, newest first, with what each ended with, and
    /// how many runs of that type the tenant has in all: for the gear that
    /// owns the task type and lists its own work (the vendor's snapshots).
    async fn runs_of_type(
        &self,
        reached: &Reached,
        task_type: &str,
        offset: u64,
        limit: u64,
    ) -> anyhow::Result<(Vec<RunRecord>, u64)>;
}

/// One run of a task type, as [`RecentRuns::runs_of_type`] answers it.
#[derive(Debug, Clone)]
pub struct RunRecord {
    pub id: Uuid,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub state: String,
    /// What the handler was given; its shape belongs to the task type.
    pub payload: serde_json::Value,
    /// The phase the handler last reported.
    pub progress: Option<String>,
    pub summary: Option<String>,
    /// The handler's structured result; its shape belongs to the task type.
    pub result: Option<serde_json::Value>,
    pub last_error: Option<String>,
    pub requested_by: Uuid,
    pub created_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
}

/// One run, as [`RecentRuns`] answers it.
#[derive(Debug, Clone)]
pub struct RunSummary {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub task_type: String,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub state: String,
    /// What the handler was given; its shape belongs to the task type.
    pub payload: serde_json::Value,
    pub last_error: Option<String>,
    pub created_at: OffsetDateTime,
}

/// A run found by its idempotency key ([`TaskQueue::run_by_key`]).
#[derive(Debug, Clone)]
pub struct KeyedRun {
    pub id: Uuid,
    /// What it was enqueued with.
    pub payload: serde_json::Value,
    pub view: RunView,
}

/// One run as another gear sees it. Deliberately not the entity: a consumer
/// reads what a run *did*, not the bookkeeping around it.
#[derive(Debug, Clone)]
pub struct RunView {
    pub state: RunState,
    /// The handler's structured result, where it has one.
    pub result: Option<serde_json::Value>,
    pub last_error: Option<String>,
}

/// Where a run has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    /// On the queue: never started, or failed an attempt and waiting for the
    /// next one.
    Queued,
    /// A handler has it now.
    Running,
    Succeeded,
    /// Given up on: a permanent refusal from the handler, or out of attempts.
    Failed,
    /// Somebody asked it to stop, and it stopped.
    Cancelled,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw.trim().to_lowercase().as_str() {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(anyhow::anyhow!(
                "unknown run state '{other}' \
                 (expected queued | running | succeeded | failed | cancelled)"
            )),
        }
    }

    /// Whether the run is over. Decides whether `finished_at` is stamped, and
    /// whether cancel and retry are allowed.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

/* ── schedules (studio-scheduler) ── */

// What a gear may do with schedules, in-process: find the one it keeps, and
// make sure it exists at the expression and enabled state it wants.
// Schedules are platform-level: a gear that keeps one for an organization
// names the organization in the payload, under SCHEDULE_TENANT_KEY, and that
// gear writes it. Published on the ClientHub by the core's studio-scheduler.

/// The payload field a schedule kept for a tenant names it under: what
/// [`Schedules::find`] answers by, on the proof of that tenant.
pub const SCHEDULE_TENANT_KEY: &str = "organization_id";

/// Whether a schedule's `payload` names `tenant` as the tenant it is kept for
/// ([`SCHEDULE_TENANT_KEY`]).
pub fn kept_for(payload: &Value, tenant: Uuid) -> bool {
    payload
        .get(SCHEDULE_TENANT_KEY)
        .and_then(Value::as_str)
        .and_then(|t| Uuid::parse_str(t).ok())
        == Some(tenant)
}

/// A schedule, as the gear that keeps it sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleView {
    pub id: Uuid,
    pub expression: String,
    pub enabled: bool,
    /// RFC 3339.
    pub next_run_at: String,
    pub last_run_id: Option<Uuid>,
}

/// The schedule a gear wants: a cron expression in UTC, at most one run at a
/// time, missed firings skipped.
#[derive(Clone, Debug)]
pub struct ScheduleSpec {
    pub name: String,
    pub task_type: &'static str,
    pub payload: Value,
    pub cron: String,
    pub enabled: bool,
}

#[async_trait]
pub trait Schedules: Send + Sync {
    /// The schedule of this task type kept for the tenant `reached` proves
    /// ([`kept_for`]) whose payload holds every field of `matching` with the
    /// same value. Another tenant's schedule is not found.
    async fn find(
        &self,
        reached: &Reached,
        task_type: &str,
        matching: &Value,
    ) -> anyhow::Result<Option<ScheduleView>>;

    /// Create it, or bring the one `find` answers to this expression and
    /// enabled state, as the subject `reached` proves. The schedule is kept
    /// for the tenant proven: its payload names that tenant under
    /// [`SCHEDULE_TENANT_KEY`], and a payload naming another is refused, so
    /// the tenant its runs are handed to ([`crate::reach::RunReach::kept_for`])
    /// is one the caller reaches. Only a proof of the platform's root keeps
    /// a schedule whose payload names no tenant: the platform's own.
    async fn ensure(&self, reached: &Reached, spec: ScheduleSpec) -> anyhow::Result<ScheduleView>;
}

/// Whether `payload` holds every field of `matching`.
pub fn payload_matches(payload: &Value, matching: &Value) -> bool {
    match (payload, matching) {
        (Value::Object(p), Value::Object(m)) => m.iter().all(|(k, v)| p.get(k) == Some(v)),
        _ => payload == matching,
    }
}
