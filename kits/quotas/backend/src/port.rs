//! The `quotas` kit's [`AdmissionPort`]: Studio's resources as the
//! platform's quota metrics, asked of a [`QuotaResolver`] (ADR-0085 §8).
//!
//! - **Opt-in per organization.** The kit is a built-in kit nobody has until
//!   it is installed (Studio's edition lists it as optional): where it does
//!   not apply, everything is admitted and nothing is held. Whether it
//!   applies is studio-kits' [`KitGate`]; an answer it cannot give is
//!   unavailable (fail closed).
//! - **On the core's proof.** A reservation, a debit and a read of the
//!   limits act in the organization the core's proof is for ([`Reached`]):
//!   an allocation of another organization is unavailable, never counted.
//! - **No resolver** (`enforce: false`, the default while no client exists):
//!   admitted, nothing held, and a log line says what would have been asked.
//! - **A resolver that fails** to decide: unavailable. A denial is not a
//!   failure: `QuotaExceeded` is a refusal with the limit and the use read
//!   from the quota state; `NoApplicableQuota` -- no limit set for the
//!   organization -- admits unless `admit_without_quota` is off (ADR-0085
//!   §10: an organization without a template is unlimited).
//!
//! Every idempotency key is the allocation's key with a suffix per call, so
//! a retried call is the same call and a give-back finds the commit's charge
//! by its key alone, from any process.
//!
//! **What is lost is found again** (ADR-0085 §8):
//!
//! - a lease that is never committed nor released (the launch died, the
//!   release failed) expires in quota-enforcement after `lease_ttl_secs`;
//! - a give-back quota-enforcement did not take (down, overloaded, a
//!   timeout) is kept and retried every `give_back_retry_secs` until it is
//!   taken, for up to `give_back_for_secs`. The retry is the same call with
//!   the same key, so a give-back that did land and is sent again is not
//!   counted twice. One the resolver refused as such (`4xx`: no such
//!   charge) is not retried. The owed list lives in this process: a restart
//!   with give-backs owed loses them, and the phase 2 sweep, which compares
//!   what quota-enforcement holds with the sessions that run, finds those.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use studio_kit_ports::admission::{
    AdmissionPort, Allocation, Lease, LimitState, Refusal, Verdict, resources,
};
use studio_kit_ports::claims::KitGate;
use studio_kit_ports::reach::Reached;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::resolver::{Denial, LeaseOutcome, QuotaResolver};

/// The Limits kit (ADR-0085), whose `kit.json` says it is opt-in: it counts
/// only for an organization it is installed for.
pub const QUOTAS_KIT: &str = "quotas";

/// The quota metric type a resource is counted as: a GTS type derived from
/// the resolver's metric base, owned by Studio (quota-enforcement ADR-0013).
/// `None`: the kit does not limit it.
pub fn metric_of(resource: &str) -> Option<&'static str> {
    match resource {
        // A gauge: how many run at once.
        resources::SESSIONS_RUNNING => Some(SESSIONS_RUNNING_METRIC),
        resources::SESSION_VCPUS => Some("gts.cf.core.quota.metric.v1~cf.studio.session.vcpus.v1~"),
        resources::SESSION_MEMORY_GIB => {
            Some("gts.cf.core.quota.metric.v1~cf.studio.session.memory_gib.v1~")
        }
        resources::SESSION_GPUS => Some("gts.cf.core.quota.metric.v1~cf.studio.session.gpus.v1~"),
        resources::PREVIEWS_RUNNING => {
            Some("gts.cf.core.quota.metric.v1~cf.studio.preview.running.v1~")
        }
        _ => None,
    }
}

/// `studio.sessions.running`, as quota-enforcement counts it.
pub const SESSIONS_RUNNING_METRIC: &str =
    "gts.cf.core.quota.metric.v1~cf.studio.session.running.v1~";

/// Every resource the kit limits.
const LIMITED: &[&str] = &[
    resources::SESSIONS_RUNNING,
    resources::PREVIEWS_RUNNING,
    resources::SESSION_VCPUS,
    resources::SESSION_MEMORY_GIB,
    resources::SESSION_GPUS,
];

/// How the port behaves; the gear's configuration.
#[derive(Clone, Debug)]
pub struct Settings {
    /// How long a reservation holds before quota-enforcement frees it by
    /// itself: longer than a launch takes.
    pub lease_ttl_secs: u64,
    /// No quota for the organization admits (`true`) or refuses.
    pub admit_without_quota: bool,
    /// How often a give-back that failed is tried again.
    pub give_back_retry_secs: u64,
    /// How long a failed give-back is tried before it is left to the sweep.
    pub give_back_for_secs: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lease_ttl_secs: 300,
            admit_without_quota: true,
            give_back_retry_secs: 60,
            give_back_for_secs: 24 * 60 * 60,
        }
    }
}

/// The most give-backs kept to retry; past it a failed one is only logged.
const MAX_OWED: usize = 10_000;

/// Give-backs quota-enforcement has not taken yet, by allocation key.
#[derive(Default)]
struct Owed {
    entries: Mutex<HashMap<String, (Allocation, Instant)>>,
    /// Whether a retry loop runs.
    sweeping: AtomicBool,
}

impl Owed {
    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Allocation, Instant)>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keep `allocation` to retry; `false` when the list is full.
    fn keep(&self, allocation: &Allocation) -> bool {
        let mut entries = self.entries();
        if entries.len() >= MAX_OWED && !entries.contains_key(&allocation.key) {
            return false;
        }
        entries
            .entry(allocation.key.clone())
            .or_insert_with(|| (allocation.clone(), Instant::now()));
        true
    }

    /// Try every owed give-back once.
    async fn pass(&self, resolver: &dyn QuotaResolver, give_up_after: Duration) {
        let due: Vec<(Allocation, Instant)> = self.entries().values().cloned().collect();
        for (allocation, since) in due {
            let Some(metric) = metric_of(&allocation.resource) else {
                self.entries().remove(&allocation.key);
                continue;
            };
            match return_amount(resolver, metric, &allocation).await {
                Ok(()) => {
                    tracing::info!(key = %allocation.key, org = %allocation.org, "quotas: an owed give-back was taken");
                }
                Err(e) if super::remote::is_final(&e) => {
                    tracing::warn!(key = %allocation.key, org = %allocation.org, "quotas: an owed give-back was refused, not retried: {e:#}");
                }
                Err(e) if since.elapsed() >= give_up_after => {
                    tracing::error!(key = %allocation.key, org = %allocation.org, "quotas: an owed give-back still fails and is left to the sweep: {e:#}");
                }
                Err(_) => continue,
            }
            self.entries().remove(&allocation.key);
        }
    }
}

/// Give `allocation` back: quota-enforcement's `return-amount` against the
/// charge its commit wrote, both named by the allocation's key.
async fn return_amount(
    resolver: &dyn QuotaResolver,
    metric: &str,
    allocation: &Allocation,
) -> anyhow::Result<()> {
    resolver
        .return_amount(
            allocation.org,
            &key(allocation, "commit"),
            metric,
            allocation.amount,
            &key(allocation, "return"),
        )
        .await
}

pub struct QuotaAdmission {
    /// `None`: no resolver; admit and log.
    resolver: Option<Arc<dyn QuotaResolver>>,
    /// Where [`KitGate`] is found, per call (studio-kits may register
    /// after this gear).
    hub: Arc<ClientHub>,
    settings: Settings,
    owed: Arc<Owed>,
}

impl QuotaAdmission {
    pub fn new(
        resolver: Option<Arc<dyn QuotaResolver>>,
        hub: Arc<ClientHub>,
        settings: Settings,
    ) -> Self {
        Self {
            resolver,
            hub,
            settings,
            owed: Arc::default(),
        }
    }

    /// Whether creations are asked of a resolver (`enforce` on): off, the
    /// port admits everything.
    pub fn enforces(&self) -> bool {
        self.resolver.is_some()
    }

    /// How many give-backs are owed, waiting for a retry.
    #[cfg(test)]
    pub fn owed(&self) -> usize {
        self.owed.entries().len()
    }

    /// Retry every owed give-back once, now.
    #[cfg(test)]
    pub async fn retry_owed(&self) {
        if let Some(resolver) = &self.resolver {
            self.owed
                .pass(
                    resolver.as_ref(),
                    Duration::from_secs(self.settings.give_back_for_secs),
                )
                .await;
        }
    }

    /// Keep a give-back that failed and make sure a loop retries it.
    fn owe(&self, resolver: &Arc<dyn QuotaResolver>, allocation: &Allocation) {
        if !self.owed.keep(allocation) {
            tracing::error!(key = %allocation.key, org = %allocation.org, "quotas: too many give-backs owed; this one is left to the sweep");
            return;
        }
        if self.owed.sweeping.swap(true, Ordering::AcqRel) {
            return;
        }
        let owed = Arc::clone(&self.owed);
        let resolver = Arc::clone(resolver);
        let every = Duration::from_secs(self.settings.give_back_retry_secs.max(1));
        let give_up_after = Duration::from_secs(self.settings.give_back_for_secs);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                owed.pass(resolver.as_ref(), give_up_after).await;
                if !owed.entries().is_empty() {
                    continue;
                }
                owed.sweeping.store(false, Ordering::Release);
                // Something owed since the check, with no loop to see it:
                // this one goes on, unless another took over.
                if owed.entries().is_empty() || owed.sweeping.swap(true, Ordering::AcqRel) {
                    return;
                }
            }
        });
    }

    /// Whether the kit applies to the organization: `Err` when that cannot
    /// be read. An assembly without studio-kits has no installations to
    /// read, so the kit applies wherever it runs.
    pub async fn applies(&self, ctx: &SecurityContext, org: Uuid) -> Result<bool, String> {
        let Ok(gate) = self.hub.get::<dyn KitGate>() else {
            return Ok(true);
        };
        gate.applies(ctx, org, QUOTAS_KIT)
            .await
            .map_err(|e| format!("whether the quotas kit applies could not be read: {e:#}"))
    }

    /// The organization's limits and their use, as `ctx`, who reaches it:
    /// empty when nothing is asked (enforce off) or the kit does not apply.
    pub async fn limits_of(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> anyhow::Result<Vec<LimitState>> {
        let Some(resolver) = &self.resolver else {
            return Ok(Vec::new());
        };
        if !self.applies(ctx, org).await.map_err(anyhow::Error::msg)? {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for resource in LIMITED {
            let Some(metric) = metric_of(resource) else {
                continue;
            };
            let quotas = resolver.quota_state(org, metric).await?;
            if quotas.is_empty() {
                continue;
            }
            out.push(LimitState {
                resource: (*resource).to_owned(),
                limit: quotas.iter().filter_map(|q| q.cap).min(),
                used: quotas.iter().map(|q| q.consumed).max().unwrap_or(0),
            });
        }
        Ok(out)
    }

    /// The resolver and the metric for `allocation`, or the verdict that
    /// answers without asking.
    async fn target(
        &self,
        within: &Reached,
        allocation: &Allocation,
    ) -> Result<(Arc<dyn QuotaResolver>, &'static str), Verdict> {
        if let Err(why) = allocation.proven_by(within) {
            return Err(Verdict::Unavailable(why));
        }
        let admit = || Verdict::Admitted(Lease::unlimited(allocation.clone()));
        let Some(metric) = metric_of(&allocation.resource) else {
            return Err(admit());
        };
        match self.applies(within.caller(), allocation.org).await {
            Ok(true) => {}
            Ok(false) => return Err(admit()),
            Err(why) => return Err(Verdict::Unavailable(why)),
        }
        let Some(resolver) = &self.resolver else {
            tracing::info!(
                org = %allocation.org,
                resource = %allocation.resource,
                amount = allocation.amount,
                "quotas: no quota-resolver in this deployment (enforce off) — admitted uncounted"
            );
            return Err(admit());
        };
        Ok((Arc::clone(resolver), metric))
    }

    /// The verdict for a denial: a refusal with the limit and the use, or an
    /// admission when no quota applies and that is allowed.
    async fn denied(
        &self,
        resolver: &dyn QuotaResolver,
        metric: &str,
        allocation: Allocation,
        denial: Denial,
    ) -> Verdict {
        if denial == Denial::NoApplicableQuota && self.settings.admit_without_quota {
            return Verdict::Admitted(Lease::unlimited(allocation));
        }
        // The tightest quota that applies; best effort -- a refusal stands
        // even when its numbers cannot be read.
        let tightest = match resolver.quota_state(allocation.org, metric).await {
            Ok(quotas) => quotas
                .into_iter()
                .filter_map(|q| q.cap.map(|cap| (cap, q.consumed)))
                .min_by_key(|(cap, used)| cap.saturating_sub(*used)),
            Err(e) => {
                tracing::warn!(org = %allocation.org, metric, "quotas: the refused quota's state could not be read: {e:#}");
                None
            }
        };
        Verdict::Refused(Refusal {
            org: allocation.org,
            resource: allocation.resource,
            limit: tightest.map(|(cap, _)| cap),
            used: tightest.map(|(_, used)| used),
        })
    }
}

fn key(allocation: &Allocation, call: &str) -> String {
    format!("{}:{call}", allocation.key)
}

#[async_trait]
impl AdmissionPort for QuotaAdmission {
    async fn reserve(&self, within: &Reached, allocation: Allocation) -> Verdict {
        let (resolver, metric) = match self.target(within, &allocation).await {
            Ok(target) => target,
            Err(verdict) => return verdict,
        };
        match resolver
            .acquire_lease(
                allocation.org,
                metric,
                allocation.amount,
                self.settings.lease_ttl_secs,
                &key(&allocation, "reserve"),
            )
            .await
        {
            Ok(LeaseOutcome::Acquired { token }) => Verdict::Admitted(Lease {
                allocation,
                token: Some(token),
            }),
            Ok(LeaseOutcome::Denied(denial)) => {
                self.denied(resolver.as_ref(), metric, allocation, denial)
                    .await
            }
            Err(e) => Verdict::Unavailable(format!("{e:#}")),
        }
    }

    async fn commit(&self, lease: &Lease) -> anyhow::Result<()> {
        let (Some(resolver), Some(token)) = (&self.resolver, &lease.token) else {
            return Ok(());
        };
        resolver
            .commit_lease(
                lease.allocation.org,
                token,
                &key(&lease.allocation, "commit"),
            )
            .await
    }

    async fn release(&self, lease: &Lease) -> anyhow::Result<()> {
        let (Some(resolver), Some(token)) = (&self.resolver, &lease.token) else {
            return Ok(());
        };
        resolver
            .release_lease(
                lease.allocation.org,
                token,
                &key(&lease.allocation, "release"),
            )
            .await
    }

    async fn give_back(&self, allocation: &Allocation) -> anyhow::Result<()> {
        let (Some(resolver), Some(metric)) = (&self.resolver, metric_of(&allocation.resource))
        else {
            return Ok(());
        };
        match return_amount(resolver.as_ref(), metric, allocation).await {
            Ok(()) => Ok(()),
            Err(e) if super::remote::is_final(&e) => Err(e),
            Err(e) => {
                self.owe(resolver, allocation);
                Err(e.context("kept, and retried until quota-enforcement takes it"))
            }
        }
    }

    async fn debit(&self, within: &Reached, allocation: Allocation) -> Verdict {
        let (resolver, metric) = match self.target(within, &allocation).await {
            Ok(target) => target,
            Err(verdict) => return verdict,
        };
        match resolver
            .debit(
                allocation.org,
                metric,
                allocation.amount,
                &key(&allocation, "debit"),
            )
            .await
        {
            Ok(None) => Verdict::Admitted(Lease::unlimited(allocation)),
            Ok(Some(denial)) => {
                self.denied(resolver.as_ref(), metric, allocation, denial)
                    .await
            }
            Err(e) => Verdict::Unavailable(format!("{e:#}")),
        }
    }

    async fn state(&self, within: &Reached) -> anyhow::Result<Vec<LimitState>> {
        self.limits_of(within.caller(), within.tenant()).await
    }
}

#[cfg(test)]
#[path = "port_tests.rs"]
mod tests;
