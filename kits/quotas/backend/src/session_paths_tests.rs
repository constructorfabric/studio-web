//! An IDE session's paths over this kit and a quota-resolver on the wire:
//! what studio-session asks of the admission port at a launch, a stop and
//! the reaper's end, through the handle it holds
//! (`studio_kit_ports::admission::Admission`), answered by this kit's port
//! and its SDK client against the SDK's own routes over a fake resolver --
//! what a platform deployment of quota-resolver would be sent. The session's
//! side of the same paths (its 429 and 503, its labels, its reaper) is the
//! core's, over a fake port (`studio_session/limits_tests.rs`).

use std::sync::Arc;
use std::time::Duration;

use studio_kit_ports::admission::{
    Admission, AdmissionPort, Allocation, LIMIT_EXHAUSTED, LIMITS_UNAVAILABLE, Lease,
    LimitsUnavailable, Refusal, resources,
};
use studio_kit_ports::reach::Reached;
use tokio_util::sync::CancellationToken;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::fake_resolver::{FakePlatform, dead_url, serve};
use crate::port::{QuotaAdmission, Settings};
use crate::remote::{Credential, Remote, RemoteSettings};

const ORG: Uuid = Uuid::from_u128(0x0e);

/// What studio-session holds of launch `n`: one running session of its
/// organization's limit, keyed by the session and the launch.
fn launch(n: u128) -> Allocation {
    Allocation {
        org: ORG,
        resource: resources::SESSIONS_RUNNING.to_owned(),
        amount: 1,
        key: format!(
            "studio-session:{}:{}",
            Uuid::from_u128(n),
            Uuid::from_u128(0x100 + n)
        ),
    }
}

/// The core's proof that the person launching reaches the organization.
fn within() -> Reached {
    let person = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xC0))
        .subject_type("user")
        .subject_tenant_id(Uuid::from_u128(0x11))
        .build()
        .unwrap();
    Reached::vouch(crate::test_voucher(), &person, ORG).unwrap()
}

/// The kit as studio-session finds it on the ClientHub: its port over the
/// SDK client, with no studio-kits, so it applies wherever it runs.
async fn kit(url: String) -> Admission {
    let remote = Remote::connect(
        &RemoteSettings {
            url,
            credential: Credential::Secret("platform-plane".to_owned().into()),
            timeout: Duration::from_secs(2),
        },
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let port: Arc<dyn AdmissionPort> = Arc::new(QuotaAdmission::new(
        Some(Arc::new(remote)),
        Arc::new(ClientHub::new()),
        Settings::default(),
    ));
    Admission::fixed(port)
}

/// A launch: reserved before, committed once it runs. The lease is what the
/// session keeps; it is labelled with its organization when it holds.
async fn start(admission: &Admission, allocation: Allocation) -> anyhow::Result<Lease> {
    let lease = admission
        .reserve(&within(), allocation)
        .await
        .into_lease()?;
    admission.commit(&lease).await?;
    Ok(lease)
}

#[tokio::test]
async fn a_session_takes_a_lease_and_gives_it_back_when_stopped() {
    let fake = FakePlatform::capped(1, 0);
    let admission = kit(serve(fake.clone()).await).await;
    let lease = start(&admission, launch(1)).await.unwrap();
    assert!(lease.holds(), "counted, so labelled with its organization");
    assert_eq!(fake.held(), 1, "counted while it runs");
    // Stopped: the session gives back what its labels name.
    admission.give_back(&launch(1)).await.unwrap();
    assert_eq!(fake.held(), 0, "given back on stop");
    let calls = fake.calls();
    assert!(calls[0].starts_with("acquire "), "{calls:?}");
    assert!(calls[1].starts_with("commit "), "{calls:?}");
    assert!(calls[2].starts_with("return LeaseCommit "), "{calls:?}");
    assert!(
        fake.tokens
            .lock()
            .unwrap()
            .iter()
            .all(|t| t.as_deref() == Some("platform-plane"))
    );
}

/// The refusal the core answers with 429 `ORGANIZATION_LIMIT_EXHAUSTED`.
#[tokio::test]
async fn an_exhausted_limit_refuses_the_session() {
    let fake = FakePlatform::capped(1, 1);
    let admission = kit(serve(fake.clone()).await).await;
    let err = start(&admission, launch(1)).await.unwrap_err();
    let refusal = err.downcast_ref::<Refusal>().expect("a refusal");
    assert_eq!((refusal.limit, refusal.used), (Some(1), Some(1)));
    let (subject, description) = refusal.violation();
    assert_eq!(subject, resources::SESSIONS_RUNNING);
    assert!(description.starts_with(LIMIT_EXHAUSTED), "{description}");
    assert!(description.contains("limit 1, used 1"), "{description}");
    assert_eq!(fake.held(), 1, "nothing more is held");
}

/// What the core answers with 503 `ORGANIZATION_LIMITS_UNAVAILABLE`.
#[tokio::test]
async fn a_resolver_that_is_down_refuses_the_session_as_unavailable() {
    let admission = kit(dead_url().await).await;
    let err = start(&admission, launch(1)).await.unwrap_err();
    let unavailable = err
        .downcast_ref::<LimitsUnavailable>()
        .expect("unavailable");
    assert!(unavailable.detail().starts_with(LIMITS_UNAVAILABLE));
}

/// A launch that failed lets go of its unit, uncounted.
#[tokio::test]
async fn a_launch_that_fails_releases_its_unit() {
    let fake = FakePlatform::capped(1, 0);
    let admission = kit(serve(fake.clone()).await).await;
    let lease = admission
        .reserve(&within(), launch(1))
        .await
        .into_lease()
        .unwrap();
    assert_eq!(fake.held(), 1);
    admission.release(&lease).await.unwrap();
    assert_eq!(fake.held(), 0, "released");
    assert!(start(&admission, launch(2)).await.is_ok(), "free again");
}

#[tokio::test]
async fn enforce_off_admits_every_session_and_asks_nothing() {
    let off = crate::QuotasConfig::default();
    assert!(!off.enforce, "off is the default");
    let resolver = crate::resolver(&off, &CancellationToken::new())
        .await
        .unwrap();
    let port: Arc<dyn AdmissionPort> =
        Arc::new(crate::admission(&off, resolver, Arc::new(ClientHub::new())));
    let admission = Admission::fixed(port);
    for n in 1..=3 {
        let lease = start(&admission, launch(n)).await.unwrap();
        assert!(!lease.holds(), "not counted, not labelled");
    }
}

/// The reaper ends a session with no caller, maybe in another process: the
/// give-back finds the commit's charge by the allocation's key alone.
#[tokio::test]
async fn the_reaper_gives_the_lease_back() {
    let fake = FakePlatform::capped(1, 0);
    let url = serve(fake.clone()).await;
    start(&kit(url.clone()).await, launch(1)).await.unwrap();
    assert_eq!(fake.held(), 1);
    let reaper = kit(url).await;
    reaper.give_back(&launch(1)).await.unwrap();
    assert_eq!(fake.held(), 0, "the reaper gave it back");
    assert!(
        fake.calls()
            .iter()
            .any(|c| c.starts_with("return LeaseCommit ")),
        "{:?}",
        fake.calls()
    );
}
