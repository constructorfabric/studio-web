use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{
    Admission, AdmissionPort, Allocation, LIMIT_EXHAUSTED, LIMITS_UNAVAILABLE, Lease, LimitState,
    LimitsUnavailable, Refusal, Verdict, resources,
};

fn allocation() -> Allocation {
    Allocation {
        org: Uuid::from_u128(7),
        resource: resources::SESSIONS_RUNNING.to_owned(),
        amount: 1,
        key: "session:a:b".to_owned(),
    }
}

/// Counts what it was asked, and holds a token for every reservation.
#[derive(Default)]
struct Counting {
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait]
impl AdmissionPort for Counting {
    async fn reserve(&self, _ctx: &SecurityContext, allocation: Allocation) -> Verdict {
        self.calls.lock().unwrap().push("reserve");
        Verdict::Admitted(Lease {
            allocation,
            token: Some("t".to_owned()),
        })
    }
    async fn commit(&self, _lease: &Lease) -> anyhow::Result<()> {
        self.calls.lock().unwrap().push("commit");
        Ok(())
    }
    async fn release(&self, _lease: &Lease) -> anyhow::Result<()> {
        self.calls.lock().unwrap().push("release");
        Ok(())
    }
    async fn give_back(&self, _allocation: &Allocation) -> anyhow::Result<()> {
        self.calls.lock().unwrap().push("give_back");
        Ok(())
    }
    async fn debit(&self, _ctx: &SecurityContext, allocation: Allocation) -> Verdict {
        self.calls.lock().unwrap().push("debit");
        Verdict::Admitted(Lease::unlimited(allocation))
    }
    async fn state(&self, _ctx: &SecurityContext, _org: Uuid) -> anyhow::Result<Vec<LimitState>> {
        self.calls.lock().unwrap().push("state");
        Ok(vec![LimitState {
            resource: resources::SESSIONS_RUNNING.to_owned(),
            limit: Some(3),
            used: 1,
        }])
    }
}

/// THE DEFAULT ADMITS (ADR-0085 §8): an assembly without the quotas kit
/// creates as before, and nothing is held, so nothing has to be given back.
#[tokio::test]
async fn without_a_port_everything_is_admitted_and_nothing_held() {
    let ctx = SecurityContext::anonymous();
    let admission = Admission::none();
    let Verdict::Admitted(lease) = admission.reserve(&ctx, allocation()).await else {
        panic!("refused without a port");
    };
    assert!(!lease.holds());
    admission.commit(&lease).await.unwrap();
    admission.release(&lease).await.unwrap();
    admission.give_back(&allocation()).await.unwrap();
    assert!(matches!(
        admission.debit(&ctx, allocation()).await,
        Verdict::Admitted(_)
    ));
    assert!(admission.state(&ctx, Uuid::nil()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_port_in_the_hub_is_asked() {
    let ctx = SecurityContext::anonymous();
    let hub = Arc::new(ClientHub::new());
    let port = Arc::new(Counting::default());
    hub.register::<dyn AdmissionPort>(port.clone());
    let admission = Admission::new(hub);
    let lease = admission
        .reserve(&ctx, allocation())
        .await
        .into_lease()
        .unwrap();
    assert!(lease.holds());
    admission.commit(&lease).await.unwrap();
    admission.give_back(&lease.allocation).await.unwrap();
    assert_eq!(admission.state(&ctx, Uuid::nil()).await.unwrap().len(), 1);
    assert_eq!(
        *port.calls.lock().unwrap(),
        ["reserve", "commit", "give_back", "state"]
    );
}

/// A lease that holds nothing is not committed or released: the kit said
/// there was nothing to count.
#[tokio::test]
async fn a_lease_that_holds_nothing_is_not_passed_on() {
    let port = Arc::new(Counting::default());
    let admission = Admission::fixed(port.clone());
    let lease = Lease::unlimited(allocation());
    admission.commit(&lease).await.unwrap();
    admission.release(&lease).await.unwrap();
    assert!(port.calls.lock().unwrap().is_empty());
}

#[test]
fn a_refusal_names_the_resource_the_limit_and_the_use() {
    let refusal = Refusal {
        org: Uuid::nil(),
        resource: resources::SESSIONS_RUNNING.to_owned(),
        limit: Some(3),
        used: Some(3),
    };
    let (subject, description) = refusal.violation();
    assert_eq!(subject, "studio.sessions.running");
    assert!(description.starts_with(LIMIT_EXHAUSTED), "{description}");
    assert!(description.contains("limit 3, used 3"), "{description}");
    assert!(
        description.contains("ask your administrator"),
        "{description}"
    );
    let err = Verdict::Refused(refusal.clone()).into_lease().unwrap_err();
    assert_eq!(err.downcast_ref::<Refusal>(), Some(&refusal));
}

#[test]
fn unavailable_limits_are_an_error_with_their_code() {
    let err = Verdict::Unavailable("down".to_owned())
        .into_lease()
        .unwrap_err();
    let unavailable = err.downcast_ref::<LimitsUnavailable>().unwrap();
    assert!(unavailable.detail().starts_with(LIMITS_UNAVAILABLE));
    assert!(unavailable.detail().contains("down"));
}
