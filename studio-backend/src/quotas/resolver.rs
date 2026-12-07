//! What the `quotas` kit asks of the platform's `quota-resolver` gear, in the
//! shape of its platform plane (`PlatformQuotaResolverApi`: acquire, commit
//! and release a lease, return an amount, debit, read the state), narrowed to
//! what Studio sends: one tenant subject, one metric item.
//!
//! **Not connected yet (ADR-0085 §12, phase 1).** `cf-gears-quota-resolver-sdk`
//! 0.1.0 is on crates.io, but it and the resolver gear need
//! `cf-gears-toolkit ^0.16`; studio-backend links `=0.13.1`
//! (`platform-release.toml`), so neither the gear in process nor the SDK's
//! trait from the ClientHub fits until the toolkit moves. The way in that
//! does not wait is the resolver's platform-plane REST
//! (`POST {base}/quota-resolver/v1/platform/{acquire-lease,commit-lease,
//! release-lease,return-amount,debit,quota-state}`, credential in
//! `X-ToolKit-Internal-Token`) to a quota-resolver + quota-enforcement
//! deployment of the platform. Either one is a [`QuotaResolver`]; until one
//! is written, [`NotConnected`] answers every call with an error, which the
//! kit's port turns into `503 ORGANIZATION_LIMITS_UNAVAILABLE` when it is
//! told to enforce.

// The skeleton's contract: no client constructs its answers yet.
#![cfg_attr(not(test), allow(dead_code))]

use async_trait::async_trait;
use uuid::Uuid;

/// Why a lease or a debit was denied, as the resolver's `DenialReason` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denial {
    /// A quota of the organization is spent.
    QuotaExceeded,
    /// No quota applies: the organization has no limit on the metric.
    NoApplicableQuota,
    /// A reason this kit does not know: read as a denial.
    Other(String),
}

/// The resolver's `LeaseOutcome`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaseOutcome {
    Acquired { token: String },
    Denied(Denial),
}

/// One quota that applies, as the resolver's `QuotaState` reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaReading {
    /// `None`: unbounded.
    pub cap: Option<u64>,
    pub consumed: u64,
}

/// The platform plane of `quota-resolver`, for a tenant subject: every call
/// names the organization's tenant as both the tenant and the subject. An
/// `Err` is a failure to decide, never a denial.
#[async_trait]
pub trait QuotaResolver: Send + Sync {
    async fn acquire_lease(
        &self,
        tenant: Uuid,
        metric: &str,
        amount: u64,
        ttl_secs: u64,
        idempotency_key: &str,
    ) -> anyhow::Result<LeaseOutcome>;

    async fn commit_lease(
        &self,
        tenant: Uuid,
        token: &str,
        idempotency_key: &str,
    ) -> anyhow::Result<()>;

    async fn release_lease(
        &self,
        tenant: Uuid,
        token: &str,
        idempotency_key: &str,
    ) -> anyhow::Result<()>;

    /// Give back `amount` of the charge a lease commit with
    /// `commit_idempotency_key` wrote.
    async fn return_amount(
        &self,
        tenant: Uuid,
        commit_idempotency_key: &str,
        metric: &str,
        amount: u64,
        idempotency_key: &str,
    ) -> anyhow::Result<()>;

    /// `None` when allowed.
    async fn debit(
        &self,
        tenant: Uuid,
        metric: &str,
        amount: u64,
        idempotency_key: &str,
    ) -> anyhow::Result<Option<Denial>>;

    async fn quota_state(&self, tenant: Uuid, metric: &str) -> anyhow::Result<Vec<QuotaReading>>;
}

/// The resolver this build has: none yet (see the module docs).
pub struct NotConnected;

const NOT_CONNECTED: &str = "this Studio build has no quota-resolver client yet \
     (ADR-0085 phase 1: the platform's quota-resolver needs toolkit 0.16)";

#[async_trait]
impl QuotaResolver for NotConnected {
    async fn acquire_lease(
        &self,
        _tenant: Uuid,
        _metric: &str,
        _amount: u64,
        _ttl_secs: u64,
        _key: &str,
    ) -> anyhow::Result<LeaseOutcome> {
        anyhow::bail!(NOT_CONNECTED)
    }
    async fn commit_lease(&self, _tenant: Uuid, _token: &str, _key: &str) -> anyhow::Result<()> {
        anyhow::bail!(NOT_CONNECTED)
    }
    async fn release_lease(&self, _tenant: Uuid, _token: &str, _key: &str) -> anyhow::Result<()> {
        anyhow::bail!(NOT_CONNECTED)
    }
    async fn return_amount(
        &self,
        _tenant: Uuid,
        _commit_key: &str,
        _metric: &str,
        _amount: u64,
        _key: &str,
    ) -> anyhow::Result<()> {
        anyhow::bail!(NOT_CONNECTED)
    }
    async fn debit(
        &self,
        _tenant: Uuid,
        _metric: &str,
        _amount: u64,
        _key: &str,
    ) -> anyhow::Result<Option<Denial>> {
        anyhow::bail!(NOT_CONNECTED)
    }
    async fn quota_state(&self, _tenant: Uuid, _metric: &str) -> anyhow::Result<Vec<QuotaReading>> {
        anyhow::bail!(NOT_CONNECTED)
    }
}
