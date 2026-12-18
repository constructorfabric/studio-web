//! The noted events' buffer (ADR-0092 D6): bounded, flushed in batches, a
//! failed batch retried for up to 15 minutes.
//!
//! What is dropped (the buffer full, or an event older than the retry
//! window) is counted, in all and per tenant. Once the store answers again,
//! the flusher writes one `audit.events_dropped` event per organization with
//! its count, so the gap is in the trail itself. The count is also in
//! `GET /studio-audit/v1/status` (`dropped_total`): the backend has no
//! metrics registry for a `studio_audit_dropped_total` counter yet.
//!
//! At least once: a batch that fails is sent again whole, and the store
//! absorbs what it already has by `id`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use studio_kit_ports::audit::{AuditAction, AuditEvent, Gate};
use time::OffsetDateTime;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::recorder::Resolver;
use crate::store::{Keep, Kept};

/// `audit.events_dropped`: what the buffer could not keep, per organization.
pub const EVENTS_DROPPED: &str = "audit.events_dropped";

inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: EVENTS_DROPPED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["count"],
        summary: "Events the audit could not keep: the buffer was full, or the store did not answer for the retry window",
    }
}

/// The subject this gear writes its own events as.
pub const GEAR_SUBJECT: Uuid = Uuid::from_u128(0x5714_a0d1_0000_4000_8000_0000_0000_c0de);

/// The buffer's bounds.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    /// Events held at most.
    pub capacity: usize,
    /// Events per batch.
    pub batch: usize,
    /// How long an event is retried before it is dropped.
    pub retry_for: Duration,
    /// The first pause after a failed batch; doubled up to `max_pause`.
    pub pause: Duration,
    pub max_pause: Duration,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            capacity: 10_000,
            batch: 200,
            retry_for: Duration::from_secs(15 * 60),
            pause: Duration::from_secs(1),
            max_pause: Duration::from_secs(30),
        }
    }
}

struct Pending {
    ctx: SecurityContext,
    event: AuditEvent,
    since: Instant,
}

/// What the status route shows of the buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BufferState {
    pub buffered: u64,
    pub capacity: u64,
    pub kept_total: u64,
    pub dropped_total: u64,
    pub last_error: Option<String>,
    pub last_kept_at: Option<OffsetDateTime>,
}

/// The buffer.
pub struct Buffer {
    bounds: Bounds,
    queue: Mutex<VecDeque<Pending>>,
    /// Dropped and not yet recorded, by tenant.
    dropped: Mutex<HashMap<Uuid, u64>>,
    dropped_total: AtomicU64,
    kept_total: AtomicU64,
    last: Mutex<(Option<String>, Option<OffsetDateTime>)>,
    wake: Notify,
}

impl Buffer {
    pub fn new(bounds: Bounds) -> Self {
        Self {
            bounds,
            queue: Mutex::new(VecDeque::new()),
            dropped: Mutex::new(HashMap::new()),
            dropped_total: AtomicU64::new(0),
            kept_total: AtomicU64::new(0),
            last: Mutex::new((None, None)),
            wake: Notify::new(),
        }
    }

    /// Hold `event` for the flusher; dropped and counted when the buffer is
    /// full.
    pub fn push(&self, ctx: SecurityContext, event: AuditEvent) {
        let tenant = event.tenant;
        {
            let mut queue = lock(&self.queue);
            if queue.len() < self.bounds.capacity {
                queue.push_back(Pending {
                    ctx,
                    event,
                    since: Instant::now(),
                });
                drop(queue);
                self.wake.notify_one();
                return;
            }
        }
        self.drop_one(tenant, "the buffer is full");
    }

    fn drop_one(&self, tenant: Uuid, why: &str) {
        let total = self.dropped_total.fetch_add(1, Ordering::Relaxed) + 1;
        *lock(&self.dropped).entry(tenant).or_default() += 1;
        // Once per power of two, not once per event: a full buffer drops
        // thousands.
        if total.is_power_of_two() {
            tracing::warn!(
                dropped_total = total,
                "audit: an event was dropped ({why}); recorded as {EVENTS_DROPPED} once the store answers"
            );
        }
    }

    /// The gated path kept something: the store answers.
    pub fn kept_now(&self) {
        lock(&self.last).1 = Some(OffsetDateTime::now_utc());
    }

    pub fn state(&self) -> BufferState {
        let (last_error, last_kept_at) = lock(&self.last).clone();
        BufferState {
            buffered: lock(&self.queue).len() as u64,
            capacity: self.bounds.capacity as u64,
            kept_total: self.kept_total.load(Ordering::Relaxed),
            dropped_total: self.dropped_total.load(Ordering::Relaxed),
            last_error,
            last_kept_at,
        }
    }

    /// Drop what has waited past the retry window, from the front.
    fn expire(&self) {
        let mut expired = Vec::new();
        {
            let mut queue = lock(&self.queue);
            while queue
                .front()
                .is_some_and(|p| p.since.elapsed() >= self.bounds.retry_for)
            {
                if let Some(p) = queue.pop_front() {
                    expired.push(p.event.tenant);
                }
            }
        }
        for tenant in expired {
            self.drop_one(tenant, "the store did not answer for the retry window");
        }
    }

    /// One batch from the front, without taking it out.
    fn peek(&self) -> Vec<(SecurityContext, AuditEvent)> {
        lock(&self.queue)
            .iter()
            .take(self.bounds.batch)
            .map(|p| (p.ctx.clone(), p.event.clone()))
            .collect()
    }

    fn done(&self, n: usize) {
        let mut queue = lock(&self.queue);
        for _ in 0..n {
            queue.pop_front();
        }
    }

    /// Flush one batch: `Ok(true)` when something was kept, `Ok(false)` when
    /// there was nothing to keep.
    pub async fn flush_once(&self, resolver: &Resolver, store: &dyn Keep) -> anyhow::Result<bool> {
        self.expire();
        let batch = self.peek();
        let n = batch.len();
        let outcome = keep_batch(resolver, store, batch).await;
        match outcome {
            Ok(new) => {
                self.done(n);
                self.kept_total.fetch_add(new, Ordering::Relaxed);
                let reported = self.report_dropped(resolver, store).await;
                let mut last = lock(&self.last);
                match reported {
                    Err(e) => last.0 = Some(e.to_string()),
                    Ok(wrote) if wrote || n > 0 => last.0 = None,
                    Ok(_) => {}
                }
                if n > 0 {
                    last.1 = Some(OffsetDateTime::now_utc());
                }
                Ok(n > 0)
            }
            Err(e) => {
                lock(&self.last).0 = Some(e.to_string());
                Err(e)
            }
        }
    }

    /// One `audit.events_dropped` per organization with what was dropped
    /// since the last one; `true` when there was any to write. Counted again
    /// when it was not written.
    async fn report_dropped(&self, resolver: &Resolver, store: &dyn Keep) -> anyhow::Result<bool> {
        let dropped: HashMap<Uuid, u64> = std::mem::take(&mut *lock(&self.dropped));
        if dropped.is_empty() {
            return Ok(false);
        }
        let result = async {
            let mut per_org: BTreeMap<Uuid, u64> = BTreeMap::new();
            for (tenant, count) in &dropped {
                *per_org
                    .entry(resolver.chain_of(*tenant).await?)
                    .or_default() += count;
            }
            let ctx = gear_ctx(Uuid::nil())?;
            let events: Vec<Kept> = per_org
                .into_iter()
                .map(|(organization, count)| Kept {
                    event: AuditEvent::new(&ctx, organization, crate::GEAR, EVENTS_DROPPED)
                        .with(json!({ "count": count })),
                    organization,
                    person: None,
                })
                .collect();
            store.keep(events).await
        }
        .await;
        if let Err(e) = result {
            let mut back = lock(&self.dropped);
            for (tenant, count) in dropped {
                *back.entry(tenant).or_default() += count;
            }
            return Err(e);
        }
        Ok(true)
    }

    /// The flusher: batches while there are events, a growing pause after a
    /// failure, until `stop`; then one last try at what is left, for up to
    /// five seconds.
    pub async fn run(
        self: Arc<Self>,
        resolver: Arc<Resolver>,
        store: Arc<dyn Keep>,
        stop: CancellationToken,
    ) {
        let mut pause = self.bounds.pause;
        loop {
            let wait = match self.flush_once(&resolver, store.as_ref()).await {
                Ok(true) => {
                    pause = self.bounds.pause;
                    continue;
                }
                Ok(false) => Duration::from_secs(1),
                Err(e) => {
                    tracing::warn!(error = %e, pause_s = pause.as_secs(), "audit: a batch was not kept; retrying");
                    let wait = pause;
                    pause = (pause * 2).min(self.bounds.max_pause);
                    wait
                }
            };
            tokio::select! {
                () = stop.cancelled() => break,
                () = self.wake.notified(), if wait == Duration::from_secs(1) => {}
                () = tokio::time::sleep(wait) => {}
            }
        }
        let last =
            async { while let Ok(true) = self.flush_once(&resolver, store.as_ref()).await {} };
        let _ = tokio::time::timeout(Duration::from_secs(5), last).await;
    }
}

/// This gear acting in `tenant` as itself: the subject of its own events.
pub fn gear_ctx(tenant: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(GEAR_SUBJECT)
        .subject_type("service")
        .subject_tenant_id(tenant)
        .build()
        .map_err(|e| anyhow::anyhow!("audit: cannot build this gear's context: {e}"))
}

async fn keep_batch(
    resolver: &Resolver,
    store: &dyn Keep,
    batch: Vec<(SecurityContext, AuditEvent)>,
) -> anyhow::Result<u64> {
    if batch.is_empty() {
        return Ok(0);
    }
    let mut kept = Vec::with_capacity(batch.len());
    for (ctx, event) in batch {
        kept.push(Kept {
            organization: resolver.chain_of(event.tenant).await?,
            person: resolver.person_of(&ctx).await,
            event,
        });
    }
    store.keep(kept).await
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
#[path = "buffer_tests.rs"]
mod tests;
