//! The kit's client on the wire: the SDK's REST client against the SDK's own
//! routes over a fake resolver (`fake_resolver`).

use std::sync::Arc;
use std::time::Duration;

use studio_kit_ports::admission::{AdmissionPort, Allocation, Verdict, resources};
use studio_kit_ports::reach::Reached;
use tokio_util::sync::CancellationToken;
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use super::{Credential, Remote, RemoteSettings, is_final};
use crate::fake_resolver::{FakePlatform, dead_url, serve};
use crate::port::{QuotaAdmission, SESSIONS_RUNNING_METRIC, Settings};
use crate::resolver::{Denial, LeaseOutcome, QuotaResolver};

const ORG: Uuid = Uuid::from_u128(0x0a);
const TENANT_SUBJECT: &str = "gts.cf.core.quota.subj.v1~cf.core.quota.tenant.v1~";

async fn remote(url: String, credential: Credential) -> Remote {
    Remote::connect(
        &RemoteSettings {
            url,
            credential,
            timeout: Duration::from_secs(2),
        },
        &CancellationToken::new(),
    )
    .await
    .unwrap()
}

fn allocation() -> Allocation {
    Allocation {
        org: ORG,
        resource: resources::SESSIONS_RUNNING.to_owned(),
        amount: 1,
        key: "studio-session:s:l".to_owned(),
    }
}

/// Over HTTP and with no studio-kits, so the kit applies everywhere.
fn port(remote: Remote) -> QuotaAdmission {
    QuotaAdmission::new(
        Some(Arc::new(remote)),
        Arc::new(ClientHub::new()),
        Settings::default(),
    )
}

#[tokio::test]
async fn a_lease_is_taken_committed_given_back_and_released_on_the_wire() {
    let fake = FakePlatform::capped(2, 0);
    let url = serve(fake.clone()).await;
    let client = remote(url, Credential::Secret("s3cret".to_owned().into())).await;

    let LeaseOutcome::Acquired { token } = client
        .acquire_lease(ORG, SESSIONS_RUNNING_METRIC, 1, 300, "k:reserve")
        .await
        .unwrap()
    else {
        panic!("denied under the cap");
    };
    client.commit_lease(ORG, &token, "k:commit").await.unwrap();
    client
        .return_amount(ORG, "k:commit", SESSIONS_RUNNING_METRIC, 1, "k:return")
        .await
        .unwrap();
    assert_eq!(fake.held(), 0, "the unit came back");

    let LeaseOutcome::Acquired { token } = client
        .acquire_lease(ORG, SESSIONS_RUNNING_METRIC, 1, 300, "k2:reserve")
        .await
        .unwrap()
    else {
        panic!("denied under the cap");
    };
    client
        .release_lease(ORG, &token, "k2:release")
        .await
        .unwrap();
    assert_eq!(fake.held(), 0, "a released lease holds nothing");

    assert_eq!(
        fake.calls(),
        [
            format!("acquire {ORG} {TENANT_SUBJECT} {SESSIONS_RUNNING_METRIC} 1 300 k:reserve"),
            "commit lease-k:reserve k:commit".to_owned(),
            "return LeaseCommit k:commit 1 k:return".to_owned(),
            format!("acquire {ORG} {TENANT_SUBJECT} {SESSIONS_RUNNING_METRIC} 1 300 k2:reserve"),
            "release lease-k2:reserve k2:release".to_owned(),
        ]
    );
    // The platform-plane credential on every call, never `Authorization`.
    let tokens = fake.tokens.lock().unwrap().clone();
    assert_eq!(tokens.len(), 5);
    assert!(
        tokens.iter().all(|t| t.as_deref() == Some("s3cret")),
        "{tokens:?}"
    );
}

#[tokio::test]
async fn a_projected_token_file_is_the_credential() {
    let file = std::env::temp_dir().join(format!("quota-resolver-token-{}", Uuid::new_v4()));
    std::fs::write(&file, "projected-token").unwrap();
    let fake = FakePlatform::capped(1, 0);
    let url = serve(fake.clone()).await;
    let client = remote(url, Credential::TokenFile(file.clone())).await;
    client
        .quota_state(ORG, SESSIONS_RUNNING_METRIC)
        .await
        .unwrap();
    let token = fake.tokens.lock().unwrap()[0].clone().unwrap_or_default();
    assert_eq!(token.trim(), "projected-token");
    let _ = std::fs::remove_file(file);
}

#[tokio::test]
async fn denials_are_answers_not_errors() {
    let full = serve(FakePlatform::capped(1, 1)).await;
    let client = remote(full, Credential::None).await;
    assert_eq!(
        client
            .acquire_lease(ORG, SESSIONS_RUNNING_METRIC, 1, 300, "k:reserve")
            .await
            .unwrap(),
        LeaseOutcome::Denied(Denial::QuotaExceeded)
    );
    let unlimited = serve(Arc::new(FakePlatform::default())).await;
    let client = remote(unlimited, Credential::None).await;
    assert_eq!(
        client
            .acquire_lease(ORG, SESSIONS_RUNNING_METRIC, 1, 300, "k:reserve")
            .await
            .unwrap(),
        LeaseOutcome::Denied(Denial::NoApplicableQuota)
    );
}

/// Exhausted: the port's refusal carries the cap and the use the resolver's
/// quota state reads.
#[tokio::test]
async fn at_the_limit_the_port_refuses_with_the_limit_and_the_use() {
    let url = serve(FakePlatform::capped(3, 3)).await;
    let port = port(remote(url, Credential::None).await);
    let Verdict::Refused(refusal) = port.reserve(&within(), allocation()).await else {
        panic!("admitted at the limit");
    };
    assert_eq!((refusal.limit, refusal.used), (Some(3), Some(3)));
    let state = port.state(&within()).await.unwrap();
    assert_eq!(state.len(), 5);
    assert_eq!(state[2].resource, resources::SESSION_VCPUS);
    assert_eq!(state[3].resource, resources::SESSION_MEMORY_GIB);
    assert_eq!(state[4].resource, resources::SESSION_GPUS);
    assert_eq!(state[1].resource, resources::PREVIEWS_RUNNING);
    assert_eq!((state[0].limit, state[0].used), (Some(3), 3));
}

/// Down: the port cannot decide, so the creation is refused (fail closed),
/// and a give-back is kept to retry.
#[tokio::test]
async fn a_resolver_that_is_down_is_unavailable_and_owed_give_backs_wait() {
    let port = port(remote(dead_url().await, Credential::None).await);
    assert!(matches!(
        port.reserve(&within(), allocation()).await,
        Verdict::Unavailable(_)
    ));
    let err = port.give_back(&allocation()).await.unwrap_err();
    assert!(!is_final(&err), "a transport failure is retried: {err:#}");
    assert_eq!(port.owed(), 1);
}

#[test]
fn only_a_refusal_the_resolver_understood_is_final() {
    use toolkit_canonical_errors::CanonicalError;
    let gone = anyhow::Error::new(CanonicalError::internal("x").create())
        .context("quota-resolver return-amount");
    assert!(!is_final(&gone), "5xx is retried");
    assert!(!is_final(&anyhow::anyhow!("connection refused")));
    let unavailable = anyhow::Error::new(
        CanonicalError::service_unavailable()
            .with_detail("backend")
            .create(),
    );
    assert!(!is_final(&unavailable));
}

/// The core's proof that a person reaches the organization.
fn within() -> Reached {
    let person = toolkit_security::SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xC0))
        .subject_type("user")
        .subject_tenant_id(ORG)
        .build()
        .unwrap();
    Reached::vouch(crate::test_voucher(), &person, ORG).unwrap()
}
