//! The `quotas` kit's [`AdmissionPort`]: Studio's resources as the
//! platform's quota metrics, asked of a [`QuotaResolver`] (ADR-0085 §8).
//!
//! - **Opt-in per organization.** The kit is a built-in kit nobody has until
//!   it is installed (`"opt_in": true` in its `kit.json`): where it does not apply, everything
//!   is admitted and nothing is held. Whether it applies is studio-kits'
//!   [`KitPresence`]; an answer it cannot give is unavailable (fail closed).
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

use std::sync::Arc;

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::resolver::{Denial, LeaseOutcome, QuotaResolver};
use crate::admission::{AdmissionPort, Allocation, Lease, LimitState, Refusal, Verdict, resources};
use crate::kit_registry::port::KitPresence;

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
        _ => None,
    }
}

/// `studio.sessions.running`, as quota-enforcement counts it.
pub const SESSIONS_RUNNING_METRIC: &str =
    "gts.cf.core.quota.metric.v1~cf.studio.session.running.v1~";

/// Every resource the kit limits.
#[cfg_attr(not(test), allow(dead_code))]
const LIMITED: &[&str] = &[resources::SESSIONS_RUNNING];

/// How the port behaves; the gear's configuration.
#[derive(Clone, Debug)]
pub struct Settings {
    /// How long a reservation holds before quota-enforcement frees it by
    /// itself: longer than a launch takes.
    pub lease_ttl_secs: u64,
    /// No quota for the organization admits (`true`) or refuses.
    pub admit_without_quota: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lease_ttl_secs: 300,
            admit_without_quota: true,
        }
    }
}

pub struct QuotaAdmission {
    /// `None`: no resolver; admit and log.
    resolver: Option<Arc<dyn QuotaResolver>>,
    /// Where [`KitPresence`] is found, per call (studio-kits may register
    /// after this gear).
    hub: Arc<ClientHub>,
    settings: Settings,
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
        }
    }

    /// Whether the kit applies to the organization: `Err` when that cannot
    /// be read. An assembly without studio-kits has no installations to
    /// read, so the kit applies wherever it runs.
    async fn applies(&self, ctx: &SecurityContext, org: Uuid) -> Result<bool, String> {
        let Ok(presence) = self.hub.get::<dyn KitPresence>() else {
            return Ok(true);
        };
        presence
            .applies(ctx, org, QUOTAS_KIT)
            .await
            .map_err(|e| format!("whether the quotas kit applies could not be read: {e:#}"))
    }

    /// The resolver and the metric for `allocation`, or the verdict that
    /// answers without asking.
    async fn target(
        &self,
        ctx: &SecurityContext,
        allocation: &Allocation,
    ) -> Result<(Arc<dyn QuotaResolver>, &'static str), Verdict> {
        let admit = || Verdict::Admitted(Lease::unlimited(allocation.clone()));
        let Some(metric) = metric_of(&allocation.resource) else {
            return Err(admit());
        };
        match self.applies(ctx, allocation.org).await {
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
    async fn reserve(&self, ctx: &SecurityContext, allocation: Allocation) -> Verdict {
        let (resolver, metric) = match self.target(ctx, &allocation).await {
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

    async fn debit(&self, ctx: &SecurityContext, allocation: Allocation) -> Verdict {
        let (resolver, metric) = match self.target(ctx, &allocation).await {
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

    async fn state(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<LimitState>> {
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
}

#[cfg(test)]
#[path = "port_tests.rs"]
mod tests;
