use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::super::resolver::{Denial, LeaseOutcome, NotConnected, QuotaReading, QuotaResolver};
use super::{QUOTAS_KIT, QuotaAdmission, SESSIONS_RUNNING_METRIC, Settings};
use crate::admission::{AdmissionPort, Allocation, Lease, Verdict, resources};
use crate::kit_registry::port::KitPresence;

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
impl KitPresence for Installed {
    async fn applies(&self, _ctx: &SecurityContext, _t: Uuid, kit: &str) -> anyhow::Result<bool> {
        Ok(self.0 && kit == QUOTAS_KIT)
    }
    async fn effective(&self, _ctx: &SecurityContext, _t: Uuid) -> anyhow::Result<Vec<String>> {
        Ok(Vec::new())
    }
}

fn port(resolver: Option<Arc<dyn QuotaResolver>>, installed: bool) -> QuotaAdmission {
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn KitPresence>(Arc::new(Installed(installed)));
    QuotaAdmission::new(resolver, hub, Settings::default())
}

fn ctx() -> SecurityContext {
    SecurityContext::anonymous()
}

#[tokio::test]
async fn under_the_limit_a_session_is_admitted_committed_and_given_back() {
    let resolver = FakeResolver::capped(2, 1);
    let port = port(Some(resolver.clone()), true);
    let Verdict::Admitted(lease) = port.reserve(&ctx(), allocation()).await else {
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
    let Verdict::Refused(refusal) = port.reserve(&ctx(), allocation()).await else {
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
        port.reserve(&ctx(), allocation()).await,
        Verdict::Unavailable(_)
    ));
    // Enforcing with no client in this build is the same answer.
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn KitPresence>(Arc::new(Installed(true)));
    let enforcing = super::super::QuotasConfig {
        enforce: true,
        ..super::super::QuotasConfig::default()
    };
    let port = super::super::admission(&enforcing, hub);
    assert!(matches!(
        port.reserve(&ctx(), allocation()).await,
        Verdict::Unavailable(why) if why.contains("no quota-resolver client")
    ));
}

#[tokio::test]
async fn a_failed_create_releases_its_lease() {
    let resolver = FakeResolver::capped(1, 0);
    let port = port(Some(resolver.clone()), true);
    let lease = port
        .reserve(&ctx(), allocation())
        .await
        .into_lease()
        .unwrap();
    port.release(&lease).await.unwrap();
    assert_eq!(*resolver.held.lock().unwrap(), 0);
    assert!(
        matches!(
            port.reserve(&ctx(), allocation()).await,
            Verdict::Admitted(_)
        ),
        "the released unit is free again"
    );
}

/// ADR-0085 §10: an organization without a limit set is unlimited.
#[tokio::test]
async fn no_quota_for_the_organization_admits_uncounted() {
    let port = port(Some(Arc::new(FakeResolver::default())), true);
    let Verdict::Admitted(lease) = port.reserve(&ctx(), allocation()).await else {
        panic!("refused without a quota");
    };
    assert!(!lease.holds());
}

/// Opt-in: an organization that does not have the kit is not asked about.
#[tokio::test]
async fn where_the_kit_is_not_installed_nothing_is_asked() {
    let resolver = FakeResolver::capped(0, 0);
    let port = port(Some(resolver.clone()), false);
    let Verdict::Admitted(lease) = port.reserve(&ctx(), allocation()).await else {
        panic!("refused where the kit does not apply");
    };
    assert!(!lease.holds());
    assert!(resolver.calls().is_empty());
}

#[tokio::test]
async fn without_a_resolver_it_admits_and_holds_nothing() {
    let port = port(None, true);
    let Verdict::Admitted(lease) = port.reserve(&ctx(), allocation()).await else {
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
        port.reserve(&ctx(), other).await,
        Verdict::Admitted(l) if !l.holds()
    ));
    assert!(resolver.calls().is_empty());
}

#[tokio::test]
async fn the_state_lists_each_limited_resource() {
    let port = port(Some(FakeResolver::capped(3, 1)), true);
    let state = port.state(&ctx(), ORG).await.unwrap();
    assert_eq!(state.len(), 1);
    assert_eq!(state[0].resource, resources::SESSIONS_RUNNING);
    assert_eq!((state[0].limit, state[0].used), (Some(3), 1));
}

#[test]
fn not_connected_is_the_only_resolver_this_build_has() {
    // A marker that the skeleton exists and is a resolver.
    let _: Arc<dyn QuotaResolver> = Arc::new(NotConnected);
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
    let Verdict::Refused(refusal) = port.reserve(&ctx(), allocation()).await else {
        panic!("an unknown denial admitted");
    };
    assert_eq!((refusal.limit, refusal.used), (None, None));
}
