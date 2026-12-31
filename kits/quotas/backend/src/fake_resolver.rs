//! A quota-resolver for tests: the SDK's own platform-plane routes on a free
//! port, over an in-memory resolver with one cap per tenant. What the kit's
//! client sends is what a platform deployment would receive.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use quota_resolver_sdk::PlatformQuotaResolverApi;
use quota_resolver_sdk::models::{
    DenialReason, LeaseOutcome, PlatformAcquireLeaseRequest, PlatformCommitLeaseRequest,
    PlatformDebitRequest, PlatformQuotaStateRequest, PlatformReleaseLeaseRequest,
    PlatformReturnRequest, QuotaDecision, QuotaState, QuotaSubject, SubjectInput,
};
use quota_resolver_sdk::rest::register_platform_quota_resolver_api_rest_routes;
use toolkit::api::OpenApiRegistryImpl;
use toolkit::{Page, PageInfo};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::{PlatformSecurityContext, SecurityContext};
use uuid::Uuid;

/// One cap on every metric (`None`: no quota applies), what is held of it,
/// and every call as a line.
#[derive(Default)]
pub struct FakePlatform {
    pub cap: Option<u64>,
    pub held: Mutex<u64>,
    /// Leases acquired and not yet committed or released: token → amount.
    pub leases: Mutex<Vec<(String, u64)>>,
    pub calls: Mutex<Vec<String>>,
    /// The `X-ToolKit-Internal-Token` of every request.
    pub tokens: Mutex<Vec<Option<String>>>,
}

impl FakePlatform {
    pub fn capped(cap: u64, held: u64) -> Arc<Self> {
        Arc::new(Self {
            cap: Some(cap),
            held: Mutex::new(held),
            ..Self::default()
        })
    }
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    pub fn held(&self) -> u64 {
        *self.held.lock().unwrap()
    }
    fn note(&self, line: String) {
        self.calls.lock().unwrap().push(line);
    }
}

/// The one subject the kit names: the request's tenant.
fn subject_of(tenant: Uuid, subjects: &[SubjectInput]) -> String {
    match subjects {
        [SubjectInput::Quota(q)] if q.id == tenant.to_string() => q.subject_type.clone(),
        other => format!("unexpected subjects {other:?}"),
    }
}

#[async_trait]
impl PlatformQuotaResolverApi for FakePlatform {
    async fn debit(
        &self,
        _ctx: PlatformSecurityContext,
        r: PlatformDebitRequest,
    ) -> Result<QuotaDecision, CanonicalError> {
        self.note(format!("debit {} {}", r.items[0].amount, r.idempotency_key));
        Ok(QuotaDecision::allowed())
    }

    async fn acquire_lease(
        &self,
        _ctx: PlatformSecurityContext,
        r: PlatformAcquireLeaseRequest,
    ) -> Result<LeaseOutcome, CanonicalError> {
        let amount = u64::try_from(r.items[0].amount).unwrap_or(0);
        self.note(format!(
            "acquire {} {} {} {} {} {}",
            r.tenant_id,
            subject_of(r.tenant_id, &r.subjects),
            r.items[0].metric.metric_type,
            amount,
            r.ttl_secs,
            r.idempotency_key
        ));
        let Some(cap) = self.cap else {
            return Ok(LeaseOutcome::Denied {
                decision: QuotaDecision::denied(DenialReason::NoApplicableQuota),
            });
        };
        let mut held = self.held.lock().unwrap();
        if *held + amount > cap {
            return Ok(LeaseOutcome::Denied {
                decision: QuotaDecision::denied(DenialReason::QuotaExceeded),
            });
        }
        *held += amount;
        let token = format!("lease-{}", r.idempotency_key);
        self.leases.lock().unwrap().push((token.clone(), amount));
        Ok(LeaseOutcome::Acquired {
            token,
            expires_at: chrono::Utc::now(),
        })
    }

    async fn commit_lease(
        &self,
        _ctx: PlatformSecurityContext,
        r: PlatformCommitLeaseRequest,
    ) -> Result<(), CanonicalError> {
        self.note(format!("commit {} {}", r.token, r.idempotency_key));
        self.leases.lock().unwrap().retain(|(t, _)| *t != r.token);
        Ok(())
    }

    async fn release_lease(
        &self,
        _ctx: PlatformSecurityContext,
        r: PlatformReleaseLeaseRequest,
    ) -> Result<(), CanonicalError> {
        self.note(format!("release {} {}", r.token, r.idempotency_key));
        let mut leases = self.leases.lock().unwrap();
        if let Some(i) = leases.iter().position(|(t, _)| *t == r.token) {
            let (_, amount) = leases.remove(i);
            *self.held.lock().unwrap() -= amount;
        }
        Ok(())
    }

    async fn return_amount(
        &self,
        _ctx: PlatformSecurityContext,
        r: PlatformReturnRequest,
    ) -> Result<(), CanonicalError> {
        let amount = u64::try_from(r.amounts[0].amount).unwrap_or(0);
        self.note(format!(
            "return {:?} {} {} {}",
            r.charge.operation, r.charge.idempotency_key, amount, r.idempotency_key
        ));
        let mut held = self.held.lock().unwrap();
        *held = held.saturating_sub(amount);
        Ok(())
    }

    async fn quota_state(
        &self,
        _ctx: PlatformSecurityContext,
        r: PlatformQuotaStateRequest,
    ) -> Result<Page<QuotaState>, CanonicalError> {
        self.note(format!("state {}", r.metrics[0].metric_type));
        let items = self
            .cap
            .map(|cap| QuotaState {
                quota_id: "q-sessions".to_owned(),
                subject: QuotaSubject {
                    subject_type: quota_resolver_sdk::QUOTA_TENANT_SUBJECT_TYPE_ID.to_owned(),
                    id: r.tenant_id.to_string(),
                },
                metric_type: r.metrics[0].metric_type.clone(),
                cap: Some(cap),
                consumed: self.held(),
                remaining: Some(cap.saturating_sub(self.held())),
                period: None,
                metadata: None,
            })
            .into_iter()
            .collect();
        Ok(Page {
            items,
            page_info: PageInfo {
                next_cursor: None,
                prev_cursor: None,
                limit: 50,
            },
        })
    }
}

/// Serve `fake` on a free port; its base URL.
pub async fn serve(fake: Arc<FakePlatform>) -> String {
    let seen = Arc::clone(&fake);
    let platform = axum::middleware::from_fn(
        move |mut req: axum::http::Request<axum::body::Body>, next: axum::middleware::Next| {
            let seen = Arc::clone(&seen);
            async move {
                let token = req
                    .headers()
                    .get(toolkit_security::constants::INTERNAL_TOKEN_HEADER)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                seen.tokens.lock().unwrap().push(token);
                req.extensions_mut()
                    .insert(PlatformSecurityContext::outbound_marker());
                req.extensions_mut().insert(SecurityContext::anonymous());
                next.run(req).await
            }
        },
    );
    let openapi = OpenApiRegistryImpl::new();
    let api: Arc<dyn PlatformQuotaResolverApi> = fake;
    let app = register_platform_quota_resolver_api_rest_routes(Router::new(), &openapi, api)
        .layer(platform);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// A base URL nothing listens at. The port stays bound, never listening,
/// for the rest of the test run: a port only freed would be the next one a
/// parallel test's [`serve`] may be given, and the "dead" resolver would
/// answer.
pub async fn dead_url() -> String {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = socket.local_addr().unwrap();
    std::mem::forget(socket);
    format!("http://{addr}")
}
