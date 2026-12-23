//! The quotas kit's [`QuotaResolver`] on the platform's `quota-resolver`
//! (ADR-0085 phase 1b, #1179): its SDK's REST client
//! (`cf-gears-quota-resolver-sdk`, `rest-client`) to the resolver's platform
//! plane, `POST {url}/quota-resolver/v1/platform/{acquire-lease,commit-lease,
//! release-lease,return-amount,debit,quota-state}`.
//!
//! Every call names the organization's tenant as the tenant and as the one
//! quota subject (`gts.cf.core.quota.subj.v1~cf.core.quota.tenant.v1~`): a
//! limit is on the organization (ADR-0085 §4). The credential is the
//! deployment's platform-plane one, attached by the client as
//! `X-ToolKit-Internal-Token` (never `Authorization`): a projected
//! ServiceAccount token the client re-reads as the kubelet rotates it, or a
//! shared secret read from an environment variable. Neither is ever in the
//! YAML.
//!
//! A denial is a 200 answer, never an error. An error -- the resolver down,
//! a timeout, a refusal of the credential, an answer this kit cannot read --
//! is a failure to decide, which the port turns into `503
//! ORGANIZATION_LIMITS_UNAVAILABLE` (fail closed, ADR-0085 §6). Errors keep
//! the resolver's [`CanonicalError`] as their source, so [`is_final`] can
//! tell one that a retry cannot fix.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use quota_resolver_sdk::PlatformQuotaResolverApi;
use quota_resolver_sdk::QUOTA_TENANT_SUBJECT_TYPE_ID;
use quota_resolver_sdk::models::{
    ChargeOperation, ChargeRef, DenialReason, LeaseOutcome as SdkLeaseOutcome, MetricAmount,
    MetricItem, MetricObject, PlatformAcquireLeaseRequest, PlatformCommitLeaseRequest,
    PlatformDebitRequest, PlatformQuotaStateRequest, PlatformReleaseLeaseRequest,
    PlatformReturnRequest, QuotaDecision, QuotaStateMetric, QuotaSubject, SubjectInput,
};
use quota_resolver_sdk::rest::PlatformQuotaResolverApiRestClient;
use secrecy::SecretString;
use toolkit_canonical_errors::CanonicalError;
use toolkit_contract::runtime::config::{ClientConfig, InternalTokenProvider};
use toolkit_security::PlatformSecurityContext;
use uuid::Uuid;

use super::resolver::{Denial, LeaseOutcome, QuotaReading, QuotaResolver};

/// Where the resolver is and how Studio proves who it is there.
#[derive(Clone, Debug)]
pub struct RemoteSettings {
    /// The base URL the platform serves `/quota-resolver/v1/platform/*` at.
    pub url: String,
    pub credential: Credential,
    /// Per attempt; the client retries a failed attempt twice.
    pub timeout: Duration,
}

/// The platform-plane credential the client presents.
#[derive(Clone, Debug)]
pub enum Credential {
    /// A projected ServiceAccount token: read at start, re-read as it
    /// rotates (the `kube` provider's `present.token_path`).
    TokenFile(PathBuf),
    /// A shared secret (a deployment without Kubernetes), from the
    /// environment.
    Secret(SecretString),
    /// None: the resolver is reached without one (a test, or a deployment
    /// whose quota-resolver takes no platform credential).
    None,
}

/// The pages of quota state read at most; a tenant has a handful of quotas
/// on one metric.
const STATE_PAGES: usize = 8;

/// The resolver's platform plane through the SDK's REST client.
pub struct Remote {
    client: Arc<dyn PlatformQuotaResolverApi>,
}

impl Remote {
    /// A client for `settings`; `cancel` stops the token file's re-reads.
    pub async fn connect(
        settings: &RemoteSettings,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<Self> {
        let provider = match &settings.credential {
            Credential::TokenFile(path) => {
                let auth = toolkit_security::InternalAuthConfig::Kube {
                    verify: None,
                    present: Some(toolkit_security::KubePresent {
                        token_path: path.clone(),
                    }),
                };
                Some(
                    toolkit_contract::runtime::platform_credential::build_internal_token_provider(
                        &auth, cancel,
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!("the quota-resolver credential: {e}"))?,
                )
            }
            Credential::Secret(secret) => Some(InternalTokenProvider::from_token(secret.clone())),
            Credential::None => None,
        };
        let config = ClientConfig::new(settings.url.trim_end_matches('/'))
            .with_timeout(settings.timeout)
            .with_internal_token_provider(provider);
        let client = PlatformQuotaResolverApiRestClient::new(config)
            .map_err(|e| anyhow::anyhow!("the quota-resolver client: {e}"))?;
        Ok(Self::over(Arc::new(client)))
    }

    /// Over any implementation of the platform plane.
    pub fn over(client: Arc<dyn PlatformQuotaResolverApi>) -> Self {
        Self { client }
    }
}

fn ctx() -> PlatformSecurityContext {
    PlatformSecurityContext::outbound_marker()
}

/// The organization as its own quota subject.
fn tenant_subject(tenant: Uuid) -> SubjectInput {
    SubjectInput::Quota(QuotaSubject {
        subject_type: QUOTA_TENANT_SUBJECT_TYPE_ID.to_owned(),
        id: tenant.to_string(),
    })
}

fn item(metric: &str, amount: u64) -> anyhow::Result<MetricItem> {
    Ok(MetricItem {
        metric: MetricObject {
            metric_type: metric.to_owned(),
            id: None,
            metadata: serde_json::Map::new(),
            extra: serde_json::Map::new(),
        },
        amount: amount_of(amount)?,
    })
}

fn amount_of(amount: u64) -> anyhow::Result<i64> {
    i64::try_from(amount).map_err(|_| anyhow::anyhow!("amount {amount} is out of range"))
}

/// The call that failed, with the resolver's error kept as the source.
fn failed(call: &'static str) -> impl FnOnce(CanonicalError) -> anyhow::Error {
    move |e| anyhow::Error::new(e).context(format!("quota-resolver {call}"))
}

/// A denial in this kit's words.
fn denial(decision: &QuotaDecision) -> Denial {
    match decision.reason {
        Some(DenialReason::QuotaExceeded) => Denial::QuotaExceeded,
        Some(DenialReason::NoApplicableQuota) => Denial::NoApplicableQuota,
        Some(DenialReason::PrincipalNotMapped) => Denial::Other("principal_not_mapped".to_owned()),
        _ => Denial::Other("unknown".to_owned()),
    }
}

/// Whether `e` is an answer a retry of the same call cannot change: the
/// resolver understood the call and refused it (`400`, `404`, `409`, ...),
/// as opposed to being unreachable, overloaded or failing (`5xx`, `408`,
/// `429`, a transport error).
pub fn is_final(e: &anyhow::Error) -> bool {
    e.chain()
        .find_map(|cause| cause.downcast_ref::<CanonicalError>())
        .is_some_and(|c| {
            let status = c.status_code();
            (400..500).contains(&status) && status != 408 && status != 429
        })
}

#[async_trait]
impl QuotaResolver for Remote {
    async fn acquire_lease(
        &self,
        tenant: Uuid,
        metric: &str,
        amount: u64,
        ttl_secs: u64,
        idempotency_key: &str,
    ) -> anyhow::Result<LeaseOutcome> {
        let outcome = self
            .client
            .acquire_lease(
                ctx(),
                PlatformAcquireLeaseRequest {
                    tenant_id: tenant,
                    subjects: vec![tenant_subject(tenant)],
                    items: vec![item(metric, amount)?],
                    ttl_secs,
                    idempotency_key: idempotency_key.to_owned(),
                },
            )
            .await
            .map_err(failed("acquire-lease"))?;
        match outcome {
            SdkLeaseOutcome::Acquired { token, .. } => Ok(LeaseOutcome::Acquired { token }),
            SdkLeaseOutcome::Denied { decision } => Ok(LeaseOutcome::Denied(denial(&decision))),
            // An outcome newer than this kit: whether anything is held is
            // unknown, so nothing is decided (fail closed). An acquired
            // lease nobody commits expires by itself.
            _ => anyhow::bail!("quota-resolver acquire-lease: an outcome this Studio cannot read"),
        }
    }

    async fn commit_lease(
        &self,
        tenant: Uuid,
        token: &str,
        idempotency_key: &str,
    ) -> anyhow::Result<()> {
        self.client
            .commit_lease(
                ctx(),
                PlatformCommitLeaseRequest {
                    tenant_id: tenant,
                    token: token.to_owned(),
                    // The held amounts, as reserved.
                    amounts: None,
                    idempotency_key: idempotency_key.to_owned(),
                },
            )
            .await
            .map_err(failed("commit-lease"))
    }

    async fn release_lease(
        &self,
        tenant: Uuid,
        token: &str,
        idempotency_key: &str,
    ) -> anyhow::Result<()> {
        self.client
            .release_lease(
                ctx(),
                PlatformReleaseLeaseRequest {
                    tenant_id: tenant,
                    token: token.to_owned(),
                    idempotency_key: idempotency_key.to_owned(),
                },
            )
            .await
            .map_err(failed("release-lease"))
    }

    async fn return_amount(
        &self,
        tenant: Uuid,
        commit_idempotency_key: &str,
        metric: &str,
        amount: u64,
        idempotency_key: &str,
    ) -> anyhow::Result<()> {
        self.client
            .return_amount(
                ctx(),
                PlatformReturnRequest {
                    tenant_id: tenant,
                    charge: ChargeRef {
                        operation: ChargeOperation::LeaseCommit,
                        idempotency_key: commit_idempotency_key.to_owned(),
                    },
                    amounts: vec![MetricAmount {
                        metric_type: metric.to_owned(),
                        amount: amount_of(amount)?,
                    }],
                    idempotency_key: idempotency_key.to_owned(),
                },
            )
            .await
            .map_err(failed("return-amount"))
    }

    async fn debit(
        &self,
        tenant: Uuid,
        metric: &str,
        amount: u64,
        idempotency_key: &str,
    ) -> anyhow::Result<Option<Denial>> {
        let decision = self
            .client
            .debit(
                ctx(),
                PlatformDebitRequest {
                    tenant_id: tenant,
                    subjects: vec![tenant_subject(tenant)],
                    items: vec![item(metric, amount)?],
                    idempotency_key: idempotency_key.to_owned(),
                },
            )
            .await
            .map_err(failed("debit"))?;
        Ok((!decision.allowed).then(|| denial(&decision)))
    }

    async fn quota_state(&self, tenant: Uuid, metric: &str) -> anyhow::Result<Vec<QuotaReading>> {
        let mut readings = Vec::new();
        let mut cursor = None;
        for _ in 0..STATE_PAGES {
            let page = self
                .client
                .quota_state(
                    ctx(),
                    PlatformQuotaStateRequest {
                        tenant_id: tenant,
                        subject: tenant_subject(tenant),
                        metrics: vec![QuotaStateMetric::of(metric)],
                        limit: None,
                        cursor: cursor.take(),
                    },
                )
                .await
                .map_err(failed("quota-state"))?;
            readings.extend(page.items.into_iter().map(|q| QuotaReading {
                cap: q.cap,
                consumed: q.consumed,
            }));
            match page.page_info.next_cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => break,
            }
        }
        Ok(readings)
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "remote_tests.rs"]
mod tests;
