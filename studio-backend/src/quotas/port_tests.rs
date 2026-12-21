use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use studio_kit_ports::admission::{AdmissionPort, Allocation, Lease, Verdict, resources};
use studio_kit_ports::claims::{KitGate, KitRefused};
use studio_kit_ports::reach::Reached;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::super::resolver::{Denial, LeaseOutcome, NotConnected, QuotaReading, QuotaResolver};
use super::{QUOTAS_KIT, QuotaAdmission, SESSIONS_RUNNING_METRIC, Settings};

const ORG: Uuid = Uuid::from_u128(0x0a);

fn allocation() -> Allocation {
    Allocation {
        org: ORG,
        resource: resources::SESSIONS_RUNNING.to_owned(),
        amount: 1,
        key: "studio-session:s:l".to_owned(),
    }
}

/// A quota-resolver: one cap on the sessions metric, or none, or down.
#[derive(Default)]
struct FakeResolver {
    /// `None`: no quota applies.
    cap: Option<u64>,
    held: Mutex<u64>,
    down: bool,
    calls: Mutex<Vec<String>>,
}

impl FakeResolver {
    fn capped(cap: u64, held: u64) -> Arc<Self> {
        Arc::new(Self {
            cap: Some(cap),
            held: Mutex::new(held),
            ..Self::default()
        })
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn note(&self, call: String) -> anyhow::Result<()> {
        self.calls.lock().unwrap().push(call);
        if self.down {
            anyhow::bail!("connection refused");
        }
        Ok(())
    }
}

#[async_trait]
impl QuotaResolver for FakeResolver {
    async fn acquire_lease(
        &self,
        tenant: Uuid,
        metric: &str,
        amount: u64,
        ttl_secs: u64,
        key: &str,
    ) -> anyhow::Result<LeaseOutcome> {
        self.note(format!(
            "acquire {tenant} {metric} {amount} {ttl_secs} {key}"
        ))?;
        let Some(cap) = self.cap else {
            return Ok(LeaseOutcome::Denied(Denial::NoApplicableQuota));
        };
        let mut held = self.held.lock().unwrap();
        if *held + amount > cap {
            return Ok(LeaseOutcome::Denied(Denial::QuotaExceeded));
        }
        *held += amount;
        Ok(LeaseOutcome::Acquired {
            token: "lease-1".to_owned(),
        })
    }
    async fn commit_lease(&self, _tenant: Uuid, token: &str, key: &str) -> anyhow::Result<()> {
        self.note(format!("commit {token} {key}"))
    }
    async fn release_lease(&self, _tenant: Uuid, token: &str, key: &str) -> anyhow::Result<()> {
        self.note(format!("release {token} {key}"))?;
        *self.held.lock().unwrap() -= 1;
        Ok(())
    }
    async fn return_amount(
        &self,
        _tenant: Uuid,
        commit_key: &str,
        _metric: &str,
        amount: u64,
        key: &str,
    ) -> anyhow::Result<()> {
        self.note(format!("return {commit_key} {amount} {key}"))?;
        *self.held.lock().unwrap() -= amount;
        Ok(())
    }
    async fn debit(
        &self,
        _tenant: Uuid,
        _metric: &str,
        _amount: u64,
        _key: &str,
    ) -> anyhow::Result<Option<Denial>> {
        self.note("debit".to_owned())?;
        Ok(None)
    }
    async fn quota_state(&self, _tenant: Uuid, _metric: &str) -> anyhow::Result<Vec<QuotaReading>> {
        self.note("state".to_owned())?;
        Ok(self
            .cap
            .map(|cap| QuotaReading {
                cap: Some(cap),
                consumed: *self.held.lock().unwrap(),
            })
            .into_iter()
            .collect())
    }
}

/// studio-kits' answer: which organizations have the quotas kit.
struct Installed(bool);

#[async_trait]
impl KitGate for Installed {
    async fn applies(&self, _ctx: &SecurityContext, _t: Uuid, kit: &str) -> anyhow::Result<bool> {
        Ok(self.0 && kit == QUOTAS_KIT)
    }
    async fn require(
        &self,
        _ctx: &SecurityContext,
        _t: Uuid,
        _kit: &str,
    ) -> Result<(), KitRefused> {
        Ok(())
    }
}

fn port(resolver: Option<Arc<dyn QuotaResolver>>, installed: bool) -> QuotaAdmission {
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn KitGate>(Arc::new(Installed(installed)));
    QuotaAdmission::new(resolver, hub, Settings::default())
}

/// The core's proof that a person reaches the organization.
fn within() -> Reached {
    let person = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xC0))
        .subject_type("user")
        .subject_tenant_id(ORG)
        .build()
        .unwrap();
    Reached::vouch(crate::org_scope::voucher(), &person, ORG).unwrap()
}

#[tokio::test]
async fn under_the_limit_a_session_is_admitted_committed_and_given_back() {
    let resolver = FakeResolver::capped(2, 1);
    let port = port(Some(resolver.clone()), true);
    let Verdict::Admitted(lease) = port.reserve(&within(), allocation()).await else {
        panic!("refused under the limit");
    };
    assert_eq!(lease.token.as_deref(), Some("lease-1"));
    port.commit(&lease).await.unwrap();
    port.give_back(&lease.allocation).await.unwrap();
    assert_eq!(
        *resolver.held.lock().unwrap(),
        1,
        "the session's unit came back"
    );
    assert_eq!(
        resolver.calls(),
        [
            format!("acquire {ORG} {SESSIONS_RUNNING_METRIC} 1 300 studio-session:s:l:reserve"),
            "commit lease-1 studio-session:s:l:commit".to_owned(),
            // The return names the commit's charge by the commit's key.
            "return studio-session:s:l:commit 1 studio-session:s:l:return".to_owned(),
        ]
    );
}

#[tokio::test]
async fn at_the_limit_the_refusal_carries_the_limit_and_the_use() {
    let resolver = FakeResolver::capped(2, 2);
    let port = port(Some(resolver), true);
    let Verdict::Refused(refusal) = port.reserve(&within(), allocation()).await else {
        panic!("admitted at the limit");
    };
    assert_eq!(refusal.resource, resources::SESSIONS_RUNNING);
    assert_eq!((refusal.limit, refusal.used), (Some(2), Some(2)));
}

#[tokio::test]
async fn a_resolver_that_cannot_answer_is_unavailable() {
    let resolver = Arc::new(FakeResolver {
        down: true,
        ..FakeResolver::default()
    });
    let port = port(Some(resolver), true);
    assert!(matches!(
        port.reserve(&within(), allocation()).await,
        Verdict::Unavailable(_)
    ));
    // Enforcing with no resolver URL configured is the same answer.
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn KitGate>(Arc::new(Installed(true)));
    let enforcing = super::super::QuotasConfig {
        enforce: true,
        ..super::super::QuotasConfig::default()
    };
    let resolver = super::super::resolver(&enforcing, &tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();
    let port = super::super::admission(&enforcing, resolver, hub);
    assert!(matches!(
        port.reserve(&within(), allocation()).await,
        Verdict::Unavailable(why) if why.contains("no quota-resolver client")
    ));
}

#[tokio::test]
async fn a_failed_create_releases_its_lease() {
    let resolver = FakeResolver::capped(1, 0);
    let port = port(Some(resolver.clone()), true);
    let lease = port
        .reserve(&within(), allocation())
        .await
        .into_lease()
        .unwrap();
    port.release(&lease).await.unwrap();
    assert_eq!(*resolver.held.lock().unwrap(), 0);
    assert!(
        matches!(
            port.reserve(&within(), allocation()).await,
            Verdict::Admitted(_)
        ),
        "the released unit is free again"
    );
}

/// ADR-0085 §10: an organization without a limit set is unlimited.
#[tokio::test]
async fn no_quota_for_the_organization_admits_uncounted() {
    let port = port(Some(Arc::new(FakeResolver::default())), true);
    let Verdict::Admitted(lease) = port.reserve(&within(), allocation()).await else {
        panic!("refused without a quota");
    };
    assert!(!lease.holds());
}

/// The core's proof is for the organization counted: an allocation of
/// another one is unavailable, and the resolver is not asked.
#[tokio::test]
async fn an_allocation_of_another_organization_is_not_counted() {
    let resolver = FakeResolver::capped(2, 0);
    let port = port(Some(resolver.clone()), true);
    let mut other = allocation();
    other.org = Uuid::from_u128(0x0b);
    assert!(matches!(
        port.reserve(&within(), other.clone()).await,
        Verdict::Unavailable(_)
    ));
    assert!(matches!(
        port.debit(&within(), other).await,
        Verdict::Unavailable(_)
    ));
    assert!(resolver.calls().is_empty());
}

/// Opt-in: an organization that does not have the kit is not asked about.
#[tokio::test]
async fn where_the_kit_is_not_installed_nothing_is_asked() {
    let resolver = FakeResolver::capped(0, 0);
    let port = port(Some(resolver.clone()), false);
    let Verdict::Admitted(lease) = port.reserve(&within(), allocation()).await else {
        panic!("refused where the kit does not apply");
    };
    assert!(!lease.holds());
    assert!(resolver.calls().is_empty());
}

#[tokio::test]
async fn without_a_resolver_it_admits_and_holds_nothing() {
    let port = port(None, true);
    let Verdict::Admitted(lease) = port.reserve(&within(), allocation()).await else {
        panic!("refused with enforcement off");
    };
    assert_eq!(lease, Lease::unlimited(allocation()));
}

#[tokio::test]
async fn a_resource_the_kit_does_not_limit_is_admitted() {
    let resolver = FakeResolver::capped(0, 0);
    let port = port(Some(resolver.clone()), true);
    let mut other = allocation();
    other.resource = "studio.something.else".to_owned();
    assert!(matches!(
        port.reserve(&within(), other).await,
        Verdict::Admitted(l) if !l.holds()
    ));
    assert!(resolver.calls().is_empty());
}

#[tokio::test]
async fn the_state_lists_each_limited_resource() {
    let port = port(Some(FakeResolver::capped(3, 1)), true);
    let state = port.state(&within()).await.unwrap();
    assert_eq!(state.len(), 2);
    assert_eq!(state[1].resource, resources::PREVIEWS_RUNNING);
    assert_eq!(state[0].resource, resources::SESSIONS_RUNNING);
    assert_eq!((state[0].limit, state[0].used), (Some(3), 1));
}

/// `enforce: false`, whatever else is configured: no resolver, nothing
/// asked, everything admitted.
#[tokio::test]
async fn enforce_off_asks_nothing_and_admits_everything() {
    let off = super::super::QuotasConfig {
        enforce: false,
        resolver_url: "http://127.0.0.1:9".to_owned(),
        ..super::super::QuotasConfig::default()
    };
    let resolver = super::super::resolver(&off, &tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();
    assert!(resolver.is_none());
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn KitGate>(Arc::new(Installed(true)));
    let port = super::super::admission(&off, resolver, hub);
    assert!(!port.enforces());
    for _ in 0..3 {
        assert!(matches!(
            port.reserve(&within(), allocation()).await,
            Verdict::Admitted(l) if !l.holds()
        ));
    }
    assert!(port.state(&within()).await.unwrap().is_empty());
    // Enforcing without a URL is the one place `NotConnected` answers.
    let _: Arc<dyn QuotaResolver> = Arc::new(NotConnected);
}

/// A give-back quota-enforcement does not take is kept and retried with the
/// same key until it is taken; the retry does not count it twice.
#[tokio::test]
async fn a_give_back_that_fails_is_retried_until_it_is_taken() {
    let resolver = Arc::new(Flaky {
        inner: FakeResolver {
            cap: Some(2),
            held: Mutex::new(1),
            ..FakeResolver::default()
        },
        failures: Mutex::new(2),
    });
    let port = port(Some(resolver.clone()), true);
    assert!(port.give_back(&allocation()).await.is_err());
    assert_eq!(port.owed(), 1, "kept to retry");
    port.retry_owed().await;
    assert_eq!(port.owed(), 1, "still down");
    port.retry_owed().await;
    assert_eq!(port.owed(), 0, "taken");
    assert_eq!(*resolver.inner.held.lock().unwrap(), 0, "returned once");
    let returns: Vec<String> = resolver
        .inner
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("return"))
        .collect();
    assert_eq!(
        returns,
        ["return studio-session:s:l:commit 1 studio-session:s:l:return"],
        "only the call that landed counted, under the one key"
    );
}

/// A resolver whose first `failures` give-backs fail.
struct Flaky {
    inner: FakeResolver,
    failures: Mutex<u32>,
}

#[async_trait]
impl QuotaResolver for Flaky {
    async fn acquire_lease(
        &self,
        t: Uuid,
        m: &str,
        a: u64,
        ttl: u64,
        k: &str,
    ) -> anyhow::Result<LeaseOutcome> {
        self.inner.acquire_lease(t, m, a, ttl, k).await
    }
    async fn commit_lease(&self, t: Uuid, tok: &str, k: &str) -> anyhow::Result<()> {
        self.inner.commit_lease(t, tok, k).await
    }
    async fn release_lease(&self, t: Uuid, tok: &str, k: &str) -> anyhow::Result<()> {
        self.inner.release_lease(t, tok, k).await
    }
    async fn return_amount(
        &self,
        t: Uuid,
        c: &str,
        m: &str,
        a: u64,
        k: &str,
    ) -> anyhow::Result<()> {
        {
            let mut left = self.failures.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                anyhow::bail!("connection refused");
            }
        }
        self.inner.return_amount(t, c, m, a, k).await
    }
    async fn debit(&self, t: Uuid, m: &str, a: u64, k: &str) -> anyhow::Result<Option<Denial>> {
        self.inner.debit(t, m, a, k).await
    }
    async fn quota_state(&self, t: Uuid, m: &str) -> anyhow::Result<Vec<QuotaReading>> {
        self.inner.quota_state(t, m).await
    }
}

/// A denial whose reason this kit does not know is a refusal, never an
/// admission.
#[tokio::test]
async fn an_unknown_denial_is_a_refusal() {
    struct Odd;
    #[async_trait]
    impl QuotaResolver for Odd {
        async fn acquire_lease(
            &self,
            _t: Uuid,
            _m: &str,
            _a: u64,
            _ttl: u64,
            _k: &str,
        ) -> anyhow::Result<LeaseOutcome> {
            Ok(LeaseOutcome::Denied(Denial::Other(
                "policy_said_no".to_owned(),
            )))
        }
        async fn commit_lease(&self, _t: Uuid, _tok: &str, _k: &str) -> anyhow::Result<()> {
            Ok(())
        }
        async fn release_lease(&self, _t: Uuid, _tok: &str, _k: &str) -> anyhow::Result<()> {
            Ok(())
        }
        async fn return_amount(
            &self,
            _t: Uuid,
            _c: &str,
            _m: &str,
            _a: u64,
            _k: &str,
        ) -> anyhow::Result<()> {
            Ok(())
        }
        async fn debit(
            &self,
            _t: Uuid,
            _m: &str,
            _a: u64,
            _k: &str,
        ) -> anyhow::Result<Option<Denial>> {
            Ok(None)
        }
        async fn quota_state(&self, _t: Uuid, _m: &str) -> anyhow::Result<Vec<QuotaReading>> {
            anyhow::bail!("unreadable")
        }
    }
    let port = port(Some(Arc::new(Odd)), true);
    let Verdict::Refused(refusal) = port.reserve(&within(), allocation()).await else {
        panic!("an unknown denial admitted");
    };
    assert_eq!((refusal.limit, refusal.used), (None, None));
}

#[tokio::test]
async fn a_preview_uses_its_own_metric_and_returns_the_same_charge() {
    let resolver = FakeResolver::capped(1, 0);
    let port = port(Some(resolver.clone()), true);
    let a = Allocation {
        org: ORG,
        resource: resources::PREVIEWS_RUNNING.into(),
        amount: 1,
        key: "preview:test".into(),
    };
    let lease = port.reserve(&within(), a).await.into_lease().unwrap();
    port.commit(&lease).await.unwrap();
    port.give_back(&lease.allocation).await.unwrap();
    assert_eq!(*resolver.held.lock().unwrap(), 0);
    assert!(resolver.calls()[0].contains("cf.studio.preview.running.v1"));
    assert_eq!(
        resolver.calls()[2],
        "return preview:test:commit 1 preview:test:return"
    );
}
