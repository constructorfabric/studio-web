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
}

#[async_trait]
impl SessionDriver for Runtime {
    async fn image_present(&self) -> bool {
        true
    }
    async fn refresh_image(&self) -> anyhow::Result<()> {
        Ok(())
    }
    async fn launch(&self, spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
        if self.refuse_launch {
            anyhow::bail!("the runtime refused the launch");
        }
        let label = |k: &str| spec.labels.get(k).and_then(|v| v.parse::<Uuid>().ok());
        self.listed.lock().unwrap().push(AdoptedSession {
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
}

impl Limit {
    fn of(cap: u64) -> Arc<Self> {
        Arc::new(Self {
            cap,
            held: Mutex::new(0),
            down: false,
            calls: Mutex::new(Vec::new()),
        })
    }
    fn note(&self, call: &str, allocation: &Allocation) {
        assert_eq!(allocation.org, ORG);
        assert_eq!(allocation.resource, resources::SESSIONS_RUNNING);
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

// ── Over the quotas kit and a quota-resolver on the wire (#1179) ──
//
// The same session paths, counted by the kit's real port and its SDK client
// against the SDK's own routes over a fake resolver: what a platform
// deployment of quota-resolver would be sent.

mod over_the_kit {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio_util::sync::CancellationToken;
    use toolkit::client_hub::ClientHub;

    use super::*;
    use crate::quotas::fake_resolver::{FakePlatform, dead_url, serve};
    use crate::quotas::port::{QuotaAdmission, Settings};
    use crate::quotas::remote::{Credential, Remote, RemoteSettings};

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
        // No studio-kits in the hub: the kit applies wherever it runs.
        let port: Arc<dyn AdmissionPort> = Arc::new(QuotaAdmission::new(
            Some(Arc::new(remote)),
            Arc::new(ClientHub::new()),
            Settings::default(),
        ));
        Admission::fixed(port)
    }

    async fn service_with(
        admission: Admission,
        max_session_secs: Option<u64>,
    ) -> (Arc<Runtime>, Arc<SessionService>, std::path::PathBuf) {
        let runtime = Arc::new(Runtime::default());
        let root = std::env::temp_dir().join(format!("studio-session-kit-{}", Uuid::new_v4()));
        let mut cfg = StudioSessionConfig {
            workspaces_root: root.to_string_lossy().into_owned(),
            registry_ttl_secs: 0,
            ..StudioSessionConfig::default()
        };
        if let Some(secs) = max_session_secs {
            cfg.max_session_secs = secs;
        }
        let service = SessionService::new(cfg, runtime.clone());
        service.set_workspace_access(Arc::new(Everyone)).await;
        service.set_admission(admission, ORG);
        (runtime, service, root)
    }

    #[tokio::test]
    async fn a_session_takes_a_lease_and_gives_it_back_when_stopped() {
        let fake = FakePlatform::capped(1, 0);
        let (_, service, root) = service_with(kit(serve(fake.clone()).await).await, None).await;
        let (session, _) = service
            .create(&ctx(), WS, None, None, vec![])
            .await
            .unwrap();
        assert_eq!(session.limit_org, Some(ORG));
        assert_eq!(fake.held(), 1, "counted while it runs");
        assert!(service.stop(&ctx(), session.id).await.unwrap());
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
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn an_exhausted_limit_refuses_the_session_with_429() {
        let fake = FakePlatform::capped(1, 1);
        let (runtime, service, root) =
            service_with(kit(serve(fake.clone()).await).await, None).await;
        let err = service
            .create(&ctx(), WS, None, None, vec![])
            .await
            .unwrap_err();
        assert!(
            runtime.listed.lock().unwrap().is_empty(),
            "nothing launched"
        );
        let response = limit_problem(&err).expect("a limit").into_response();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("ORGANIZATION_LIMIT_EXHAUSTED"), "{body}");
        assert!(body.contains("limit 1, used 1"), "{body}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_resolver_that_is_down_refuses_the_session_with_503() {
        let (runtime, service, root) = service_with(kit(dead_url().await).await, None).await;
        let err = service
            .create(&ctx(), WS, None, None, vec![])
            .await
            .unwrap_err();
        assert!(runtime.listed.lock().unwrap().is_empty(), "fail closed");
        let response = limit_problem(&err).expect("a limit").into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(
            String::from_utf8_lossy(&body).contains("ORGANIZATION_LIMITS_UNAVAILABLE"),
            "{body:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn enforce_off_admits_every_session_and_asks_nothing() {
        let off = crate::quotas::QuotasConfig::default();
        assert!(!off.enforce, "off is the default");
        let resolver = crate::quotas::resolver(&off, &CancellationToken::new())
            .await
            .unwrap();
        let port: Arc<dyn AdmissionPort> = Arc::new(crate::quotas::admission(
            &off,
            resolver,
            Arc::new(ClientHub::new()),
        ));
        let (runtime, service, root) = service_with(Admission::fixed(port), None).await;
        for ws in [WS, Uuid::from_u128(0x5f), Uuid::from_u128(0x60)] {
            let (session, _) = service
                .create(&ctx(), ws, None, None, vec![])
                .await
                .unwrap();
            assert_eq!(session.limit_org, None, "not counted, not labelled");
        }
        assert_eq!(runtime.listed.lock().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn the_reaper_gives_the_lease_back() {
        let fake = FakePlatform::capped(1, 0);
        let (_, service, root) = service_with(kit(serve(fake.clone()).await).await, Some(1)).await;
        service
            .create(&ctx(), WS, None, None, vec![])
            .await
            .unwrap();
        assert_eq!(fake.held(), 1);
        let outcome = service.reap_expired().await.unwrap();
        assert_eq!(outcome.stopped, 1);
        assert_eq!(fake.held(), 0, "the reaper gave it back");
        assert!(
            fake.calls()
                .iter()
                .any(|c| c.starts_with("return LeaseCommit ")),
            "{:?}",
            fake.calls()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
