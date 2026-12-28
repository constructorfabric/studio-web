//! An IDE session counted against its organization's limits (ADR-0085 §11):
//! held at launch, committed once it runs, released when the launch fails,
//! given back when the session ends; refused with 429 at the limit and 503
//! when the limits cannot be read.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::to_bytes;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use studio_kit_ports::reach::Reached;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::access::WorkspaceAccess;
use super::config::StudioSessionConfig;
use super::driver::{AdoptedSession, LaunchSpec, LaunchedSession, SessionAddress, SessionDriver};
use super::rest::limit_problem;
use super::service::{LIMIT_ORG_LABEL, SessionService};
use crate::admission::{
    Admission, AdmissionPort, Allocation, Lease, LimitState, Refusal, Verdict, resources,
};

const ORG: Uuid = Uuid::from_u128(0x0e);
const WS: Uuid = Uuid::from_u128(0x5e);

/// A runtime that launches, or refuses to, and lists what it launched with
/// its labels, as Docker does.
#[derive(Default)]
struct Runtime {
    listed: Mutex<Vec<AdoptedSession>>,
    refuse_launch: bool,
    sized: bool,
    /// Why VM sizes are missing, as a routing driver with broken VM
    /// settings says it.
    vm_fault: Option<&'static str>,
    /// Each launch's environment.
    env: Mutex<Vec<Vec<String>>>,
}

#[async_trait]
impl SessionDriver for Runtime {
    fn sizes(&self, _: Option<Uuid>) -> Vec<super::driver::SessionSize> {
        if !self.sized {
            return vec![];
        }
        vec![super::driver::SessionSize {
            id: "large".into(),
            vcpus: 4,
            memory_gib: 16,
            gpus: 2,
            default: true,
            held: vec![],
            runtime: None,
        }]
    }
    fn size_refusal(&self, _: &str) -> Option<super::driver::RuntimeUnavailable> {
        self.vm_fault
            .map(|reason| super::driver::RuntimeUnavailable {
                runtime: super::driver::RUNTIME_VM,
                reason: reason.into(),
            })
    }
    async fn image_present(&self) -> bool {
        true
    }
    async fn refresh_image(&self) -> anyhow::Result<()> {
        Ok(())
    }
    async fn launch(&self, spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
        self.env.lock().unwrap().push(spec.env.clone());
        if self.refuse_launch {
            anyhow::bail!("the runtime refused the launch");
        }
        let label = |k: &str| spec.labels.get(k).and_then(|v| v.parse::<Uuid>().ok());
        self.listed.lock().unwrap().push(AdoptedSession {
            size: None,
            workspace_id: WS,
            tenant_id: Uuid::nil(),
            handle: spec.name.clone(),
            address: SessionAddress::Loopback { port: spec.port },
            running: true,
            created_at_epoch_secs: 1_700_000_000,
            launch_id: label("cf.studio.launch_id"),
            session_token: String::new(),
            control_token: String::new(),
            ide: None,
            owner: None,
            limit_org: label(LIMIT_ORG_LABEL),
            sources: Vec::new(),
        });
        Ok(LaunchedSession {
            handle: spec.name.clone(),
            address: SessionAddress::Loopback { port: spec.port },
        })
    }
    async fn is_running(&self, handle: &str) -> bool {
        self.listed
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.handle == handle)
    }
    async fn is_reachable(&self, _address: &SessionAddress) -> bool {
        false
    }
    async fn destroy(&self, handle: &str) -> anyhow::Result<()> {
        self.listed.lock().unwrap().retain(|s| s.handle != handle);
        Ok(())
    }
    async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
        Ok(self.listed.lock().unwrap().clone())
    }
}

/// An organization's limit on running sessions, as a kit that counts would
/// answer: `cap` units, or unreadable.
struct Limit {
    cap: u64,
    held: Mutex<u64>,
    down: bool,
    calls: Mutex<Vec<String>>,
    quantities: Mutex<Vec<ReservationEvent>>,
    sized: bool,
}

type ReservationEvent = (String, String, u64, String);

impl Limit {
    fn of(cap: u64) -> Arc<Self> {
        Arc::new(Self {
            cap,
            held: Mutex::new(0),
            down: false,
            calls: Mutex::new(Vec::new()),
            quantities: Mutex::default(),
            sized: false,
        })
    }
    fn note(&self, call: &str, allocation: &Allocation) {
        assert_eq!(allocation.org, ORG);
        if !self.sized {
            assert_eq!(allocation.resource, resources::SESSIONS_RUNNING);
        }
        self.quantities.lock().unwrap().push((
            call.into(),
            allocation.resource.clone(),
            allocation.amount,
            allocation.key.clone(),
        ));
        self.calls.lock().unwrap().push(call.to_owned());
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl AdmissionPort for Limit {
    async fn reserve(&self, within: &Reached, allocation: Allocation) -> Verdict {
        // On the core's proof of the organization, as the person launching.
        assert_eq!(within.tenant(), ORG);
        assert_eq!(within.caller().subject_id(), ctx().subject_id());
        self.note("reserve", &allocation);
        if self.down {
            return Verdict::Unavailable("quota-resolver is down".to_owned());
        }
        let mut held = self.held.lock().unwrap();
        if *held >= self.cap {
            return Verdict::Refused(Refusal {
                org: allocation.org,
                resource: allocation.resource,
                limit: Some(self.cap),
                used: Some(*held),
            });
        }
        *held += 1;
        Verdict::Admitted(Lease {
            allocation,
            token: Some("lease".to_owned()),
        })
    }
    async fn commit(&self, lease: &Lease) -> anyhow::Result<()> {
        self.note("commit", &lease.allocation);
        Ok(())
    }
    async fn release(&self, lease: &Lease) -> anyhow::Result<()> {
        self.note("release", &lease.allocation);
        *self.held.lock().unwrap() -= 1;
        Ok(())
    }
    async fn give_back(&self, allocation: &Allocation) -> anyhow::Result<()> {
        self.note("give_back", allocation);
        *self.held.lock().unwrap() -= 1;
        Ok(())
    }
    async fn debit(&self, _within: &Reached, allocation: Allocation) -> Verdict {
        Verdict::Admitted(Lease::unlimited(allocation))
    }
    async fn state(&self, _within: &Reached) -> anyhow::Result<Vec<LimitState>> {
        Ok(Vec::new())
    }
}

struct Everyone;

#[async_trait]
impl WorkspaceAccess for Everyone {
    async fn may_reach(&self, _ctx: &SecurityContext, _workspace_id: Uuid) -> bool {
        true
    }
}

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xC0))
        .subject_type("user")
        .subject_tenant_id(Uuid::from_u128(0x11))
        .build()
        .expect("security context")
}

async fn service(
    runtime: Arc<Runtime>,
    limit: &Arc<Limit>,
) -> (Arc<SessionService>, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("studio-session-limits-{}", Uuid::new_v4()));
    let service = SessionService::new(
        StudioSessionConfig {
            workspaces_root: root.to_string_lossy().into_owned(),
            registry_ttl_secs: 0,
            ..StudioSessionConfig::default()
        },
        runtime,
    );
    service.set_workspace_access(Arc::new(Everyone)).await;
    let port: Arc<dyn AdmissionPort> = limit.clone();
    service.set_admission(Admission::fixed(port), ORG);
    (service, root)
}

#[tokio::test]
async fn a_session_is_counted_while_it_runs_and_given_back_when_stopped() {
    let runtime = Arc::new(Runtime::default());
    let limit = Limit::of(1);
    let (service, root) = service(runtime.clone(), &limit).await;

    let (session, reused) = service
        .create(&ctx(), WS, None, None, vec![])
        .await
        .unwrap();
    assert!(!reused);
    assert_eq!(
        session.limit_org,
        Some(ORG),
        "the runtime carries whose limit counts it"
    );
    assert_eq!(limit.calls(), ["reserve", "commit"]);
    assert_eq!(*limit.held.lock().unwrap(), 1);

    assert!(service.stop(&ctx(), session.id).await.unwrap());
    assert_eq!(limit.calls(), ["reserve", "commit", "give_back"]);
    assert_eq!(*limit.held.lock().unwrap(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn at_the_limit_the_launch_is_refused_with_429() {
    let runtime = Arc::new(Runtime::default());
    let limit = Limit::of(0);
    let (service, root) = service(runtime.clone(), &limit).await;

    let err = service
        .create(&ctx(), WS, None, None, vec![])
        .await
        .unwrap_err();
    assert!(
        runtime.listed.lock().unwrap().is_empty(),
        "nothing was launched"
    );
    let response = limit_problem(&err)
        .expect("a limit problem")
        .into_response();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("ORGANIZATION_LIMIT_EXHAUSTED"), "{body}");
    assert!(body.contains("studio.sessions.running"), "{body}");
    assert!(body.contains("limit 0, used 0"), "{body}");
    assert!(body.contains("ask your administrator"), "{body}");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn unreadable_limits_refuse_the_launch_with_503() {
    let runtime = Arc::new(Runtime::default());
    let limit = Arc::new(Limit {
        down: true,
        ..Arc::into_inner(Limit::of(5)).unwrap()
    });
    let (service, root) = service(runtime.clone(), &limit).await;

    let err = service
        .create(&ctx(), WS, None, None, vec![])
        .await
        .unwrap_err();
    assert!(runtime.listed.lock().unwrap().is_empty(), "fail closed");
    let response = limit_problem(&err)
        .expect("a limit problem")
        .into_response();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(
        String::from_utf8_lossy(&body).contains("ORGANIZATION_LIMITS_UNAVAILABLE"),
        "{body:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_launch_that_fails_releases_its_unit() {
    let runtime = Arc::new(Runtime {
        refuse_launch: true,
        ..Runtime::default()
    });
    let limit = Limit::of(1);
    let (service, root) = service(runtime, &limit).await;

    let err = service
        .create(&ctx(), WS, None, None, vec![])
        .await
        .unwrap_err();
    assert!(
        limit_problem(&err).is_none(),
        "a launch failure is not a limit"
    );
    assert_eq!(limit.calls(), ["reserve", "release"]);
    assert_eq!(*limit.held.lock().unwrap(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn the_reaper_gives_back_what_it_ends() {
    let runtime = Arc::new(Runtime::default());
    let limit = Limit::of(1);
    let root = std::env::temp_dir().join(format!("studio-session-limits-{}", Uuid::new_v4()));
    let service = SessionService::new(
        StudioSessionConfig {
            workspaces_root: root.to_string_lossy().into_owned(),
            registry_ttl_secs: 0,
            // Every session is past its age.
            max_session_secs: 1,
            ..StudioSessionConfig::default()
        },
        runtime.clone(),
    );
    service.set_workspace_access(Arc::new(Everyone)).await;
    let port: Arc<dyn AdmissionPort> = limit.clone();
    service.set_admission(Admission::fixed(port), ORG);

    service
        .create(&ctx(), WS, None, None, vec![])
        .await
        .unwrap();
    let outcome = service.reap_expired().await.unwrap();
    assert_eq!(outcome.stopped, 1);
    assert_eq!(limit.calls(), ["reserve", "commit", "give_back"]);
    assert_eq!(*limit.held.lock().unwrap(), 0);
    let _ = std::fs::remove_dir_all(root);
}

/// Without a kit that counts nothing is held, nothing is labelled, and
/// nothing is given back.
#[tokio::test]
async fn without_a_port_a_session_is_not_counted() {
    let runtime = Arc::new(Runtime::default());
    let root = std::env::temp_dir().join(format!("studio-session-limits-{}", Uuid::new_v4()));
    let service = SessionService::new(
        StudioSessionConfig {
            workspaces_root: root.to_string_lossy().into_owned(),
            registry_ttl_secs: 0,
            ..StudioSessionConfig::default()
        },
        runtime,
    );
    service.set_workspace_access(Arc::new(Everyone)).await;
    service.set_admission(Admission::none(), ORG);
    let (session, _) = service
        .create(&ctx(), WS, None, None, vec![])
        .await
        .unwrap();
    assert_eq!(session.limit_org, None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_refusal_alone_is_a_429_and_other_errors_are_not_limits() {
    let refusal: anyhow::Error = Refusal {
        org: ORG,
        resource: resources::SESSIONS_RUNNING.to_owned(),
        limit: Some(2),
        used: Some(2),
    }
    .into();
    assert_eq!(
        limit_problem(&refusal).unwrap().into_response().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert!(limit_problem(&anyhow::anyhow!("boom")).is_none());
}

#[tokio::test]
async fn failed_sized_launch_releases_each_reservation_by_its_original_key() {
    let runtime = Arc::new(Runtime {
        refuse_launch: true,
        sized: true,
        ..Runtime::default()
    });
    let mut limit = Limit::of(4);
    Arc::get_mut(&mut limit).unwrap().sized = true;
    let (service, root) = service(runtime, &limit).await;
    let error = service
        .create_sized(&ctx(), WS, None, None, vec![], Some("large".into()))
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("the runtime refused the launch"));
    let events = limit.quantities.lock().unwrap();
    assert_eq!(events.len(), 8);
    for (resource, amount) in [
        (resources::SESSIONS_RUNNING, 1),
        (resources::SESSION_VCPUS, 4),
        (resources::SESSION_MEMORY_GIB, 16),
        (resources::SESSION_GPUS, 2),
    ] {
        let matching: Vec<_> = events.iter().filter(|event| event.1 == resource).collect();
        assert_eq!(matching.len(), 2);
        assert_eq!(matching[0].0, "reserve");
        assert_eq!(matching[1].0, "release");
        assert_eq!(matching[0].2, amount);
        assert_eq!(matching[1].2, amount);
        assert_eq!(matching[0].3, matching[1].3);
    }
    assert_eq!(*limit.held.lock().unwrap(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_vm_size_missing_for_a_fault_is_refused_with_it_and_holds_nothing() {
    let runtime = Arc::new(Runtime {
        sized: true,
        vm_fault: Some("the virtual machine settings are invalid (no flavor)"),
        ..Runtime::default()
    });
    let limit = Limit::of(4);
    let (service, root) = service(runtime, &limit).await;
    let error = service
        .create_sized(&ctx(), WS, None, None, vec![], Some("vm-gpu".into()))
        .await
        .unwrap_err();
    let off = error
        .downcast_ref::<super::driver::RuntimeUnavailable>()
        .expect("the runtime's fault");
    assert!(off.reason.contains("no flavor"), "{}", off.reason);
    assert!(limit.quantities.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_shared_session_never_carries_a_persons_own_git_token() {
    let runtime = Arc::new(Runtime::default());
    let limit = Limit::of(4);
    let (service, root) = service(runtime.clone(), &limit).await;
    let own = super::service::RepoSpec {
        name: "docs".into(),
        kind: super::service::RepoKind::Git,
        url: Some("https://git.example/docs.git".into()),
        path: None,
        target: None,
        branch: None,
        token: Some("the-persons-own".into()),
        person_token: false,
        own_token: true,
    };
    let (session, _) = service
        .create_sized(&ctx(), WS, None, None, vec![own], None)
        .await
        .unwrap();
    assert!(session.owner.is_none(), "a shared session");
    let env = runtime.env.lock().unwrap().concat();
    let sources = env
        .iter()
        .find(|e| e.starts_with("STUDIO_SOURCES="))
        .expect("the sources");
    assert!(!sources.contains("the-persons-own"), "{sources}");
    assert!(sources.contains("\"person\":true"), "{sources}");
    let _ = std::fs::remove_dir_all(root);
}
