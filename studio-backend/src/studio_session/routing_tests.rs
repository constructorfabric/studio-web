//! Where a launch runs, and where a running session's calls go (ADR-0096
//! amendment).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};

use super::*;

/// A runtime that records what it was asked.
#[derive(Default)]
struct Recorder {
    sizes: Vec<SessionSize>,
    launched: Mutex<Vec<String>>,
    destroyed: Mutex<Vec<String>>,
}

#[async_trait]
impl SessionDriver for Recorder {
    fn sizes(&self, _: Option<Uuid>) -> Vec<SessionSize> {
        self.sizes.clone()
    }
    async fn egress_closed(&self) -> bool {
        true
    }
    async fn image_present(&self) -> bool {
        true
    }
    async fn refresh_image(&self) -> anyhow::Result<()> {
        Ok(())
    }
    async fn launch(&self, spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
        self.launched.lock().unwrap().push(spec.name.clone());
        Ok(LaunchedSession {
            handle: spec.name.clone(),
            address: SessionAddress::Service {
                host: "h".into(),
                port: 1,
            },
        })
    }
    async fn is_running(&self, _: &str) -> bool {
        true
    }
    async fn is_reachable(&self, _: &SessionAddress) -> bool {
        true
    }
    async fn destroy(&self, handle: &str) -> anyhow::Result<()> {
        self.destroyed.lock().unwrap().push(handle.to_owned());
        Ok(())
    }
    async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
        Ok(vec![])
    }
}

fn size(id: &str, default: bool) -> SessionSize {
    SessionSize {
        id: id.into(),
        vcpus: 4,
        memory_gib: 8,
        gpus: 0,
        default,
        held: vec![],
        runtime: None,
    }
}

/// The kit's stored settings, which the test changes between launches. A
/// document with `"broken": true` does not build, as invalid settings do not.
struct Stored {
    config: Mutex<Option<DriverConfig>>,
    vm: Arc<Recorder>,
}

#[async_trait]
impl VmSource for Arc<Stored> {
    async fn config(&self) -> anyhow::Result<Option<DriverConfig>> {
        Ok(self.config.lock().unwrap().clone())
    }
    async fn build(
        &self,
        (raw, _): DriverConfig,
    ) -> anyhow::Result<Option<(&'static str, Arc<dyn SessionDriver>)>> {
        anyhow::ensure!(raw.get("broken").is_none(), "unknown default size");
        Ok(Some((
            "openstack",
            self.vm.clone() as Arc<dyn SessionDriver>,
        )))
    }
}

struct Stand {
    routing: Routing,
    cluster: Arc<Recorder>,
    stored: Arc<Stored>,
}

impl Stand {
    fn new(settings: Option<Value>) -> Self {
        let cluster = Arc::new(Recorder::default());
        let stored = Arc::new(Stored {
            config: Mutex::new(settings.map(|s| (s, None))),
            vm: Arc::new(Recorder {
                sizes: vec![size("vm-large", true)],
                ..Recorder::default()
            }),
        });
        let routing = Routing::new(
            Ok((
                "kubernetes".into(),
                cluster.clone() as Arc<dyn SessionDriver>,
            )),
            size(POD_SIZE, true),
            Some(Box::new(stored.clone())),
        );
        Self {
            routing,
            cluster,
            stored,
        }
    }

    async fn set(&self, settings: Value) {
        *self.stored.config.lock().unwrap() = Some((settings, None));
        self.routing.reload().await;
    }
}

fn spec(name: &str, size: Option<SessionSize>) -> LaunchSpec {
    LaunchSpec {
        size,
        image: "ide".into(),
        runtime: crate::ide_runtime::resolve(None).unwrap(),
        workspace_dir: "w".into(),
        env: vec![],
        workspace_host_dir: String::new(),
        local_binds: vec![],
        labels: HashMap::new(),
        name: name.into(),
        port: 0,
    }
}

fn unavailable(e: &anyhow::Error) -> &RuntimeUnavailable {
    e.downcast_ref::<RuntimeUnavailable>()
        .expect("refused as an unavailable runtime")
}

#[tokio::test]
async fn an_unconfigured_kit_runs_sessions_as_pods() {
    let stand = Stand::new(None);
    stand.routing.reload().await;
    assert_eq!(stand.routing.choice(), Choice::Pods);
    assert!(
        stand.routing.sizes(None).is_empty(),
        "the cluster's own sizes"
    );
    let launched = stand.routing.launch(&spec("a", None)).await.unwrap();
    assert_eq!(launched.handle, "a");
    assert_eq!(*stand.cluster.launched.lock().unwrap(), ["a"]);
    assert!(!stand.routing.per_person_for(None));
}

#[tokio::test]
async fn configured_vm_settings_without_a_choice_still_run_pods() {
    // A document saved before the choice existed: Pods, the VMs kept cold.
    let stand = Stand::new(Some(json!({"sizes": {"vm-large": {"warm": 2}}})));
    stand.routing.reload().await;
    assert_eq!(stand.routing.choice(), Choice::Pods);
    stand.routing.launch(&spec("a", None)).await.unwrap();
    assert_eq!(stand.cluster.launched.lock().unwrap().len(), 1);
    assert!(stand.stored.vm.launched.lock().unwrap().is_empty());
}

#[test]
fn pods_keep_no_virtual_machine_warm() {
    let raw = cold(json!({"sizes": {"a": {"warm": 3}, "b": {"warm": 1}}}));
    assert_eq!(raw, json!({"sizes": {"a": {"warm": 0}, "b": {"warm": 0}}}));
}

#[tokio::test]
async fn vms_route_launches_to_the_kit_and_record_the_runtime() {
    let stand = Stand::new(Some(json!({"runtime": "vms"})));
    stand.routing.reload().await;
    let sizes = stand.routing.sizes(None);
    assert_eq!(sizes.len(), 1);
    assert_eq!(sizes[0].runtime.as_deref(), Some(RUNTIME_VM));
    let launched = stand
        .routing
        .launch(&spec("b", Some(sizes[0].clone())))
        .await
        .unwrap();
    assert_eq!(launched.handle, "vm:b");
    assert_eq!(*stand.stored.vm.launched.lock().unwrap(), ["b"]);
    assert!(stand.cluster.launched.lock().unwrap().is_empty());
    assert_eq!(
        stand.routing.driver_of(&launched.handle).as_deref(),
        Some("openstack")
    );
    assert!(stand.routing.per_person_for(None));
    // Pods are not on offer while VMs are chosen.
    let pod = stand.routing.cluster_for_launch().err().unwrap();
    assert_eq!(pod.runtime, RUNTIME_POD);
}

#[tokio::test]
async fn both_lists_each_runtime_and_the_pick_decides() {
    let stand = Stand::new(Some(json!({"runtime": "both"})));
    stand.routing.reload().await;
    let sizes = stand.routing.sizes(None);
    let ids: Vec<(&str, Option<&str>, bool)> = sizes
        .iter()
        .map(|s| (s.id.as_str(), s.runtime.as_deref(), s.default))
        .collect();
    assert_eq!(
        ids,
        [
            (POD_SIZE, Some(RUNTIME_POD), true),
            ("vm-large", Some(RUNTIME_VM), false)
        ]
    );
    // No pick, or the Pod entry (which the service turns into no size):
    // a Pod, shared as the cluster decides.
    assert!(!stand.routing.per_person_for(None));
    assert!(!stand.routing.per_person_for(Some(POD_SIZE)));
    stand.routing.launch(&spec("p", None)).await.unwrap();
    // A VM size: a VM, one person's.
    assert!(stand.routing.per_person_for(Some("vm-large")));
    let vm = stand
        .routing
        .launch(&spec("v", Some(sizes[1].clone())))
        .await
        .unwrap();
    assert_eq!(vm.handle, "vm:v");
    assert_eq!(*stand.cluster.launched.lock().unwrap(), ["p"]);
    assert_eq!(*stand.stored.vm.launched.lock().unwrap(), ["v"]);
    assert!(stand.routing.egress_closed_for(Some(&sizes[1])).await);
}

#[tokio::test]
async fn invalid_vm_settings_refuse_only_vm_launches() {
    let stand = Stand::new(Some(json!({"runtime": "both", "broken": true})));
    stand.routing.reload().await;
    // Only the Pod entry is offered, and Pods launch.
    let sizes = stand.routing.sizes(None);
    assert_eq!(sizes.len(), 1);
    assert_eq!(sizes[0].id, POD_SIZE);
    stand.routing.launch(&spec("p", None)).await.unwrap();
    assert_eq!(stand.cluster.launched.lock().unwrap().len(), 1);
    // A VM launch is refused with the reason.
    let mut vm = size("vm-large", false);
    vm.runtime = Some(RUNTIME_VM.into());
    let error = stand
        .routing
        .launch(&spec("v", Some(vm)))
        .await
        .unwrap_err();
    let refused = unavailable(&error);
    assert_eq!(refused.runtime, RUNTIME_VM);
    assert!(refused.reason.contains("invalid"), "{}", refused.reason);

    // VMs chosen and their settings broken: VM launches are refused, never
    // turned into Pods, and nothing reaches the cluster.
    stand.set(json!({"runtime": "vms", "broken": true})).await;
    let error = stand.routing.launch(&spec("w", None)).await.unwrap_err();
    assert_eq!(unavailable(&error).runtime, RUNTIME_VM);
    assert_eq!(stand.cluster.launched.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_change_applies_at_the_next_launch_without_a_restart() {
    let stand = Stand::new(None);
    stand.routing.reload().await;
    stand.routing.launch(&spec("a", None)).await.unwrap();
    stand.set(json!({"runtime": "vms"})).await;
    assert_eq!(stand.routing.choice(), Choice::Vms);
    let launched = stand.routing.launch(&spec("b", None)).await.unwrap();
    assert_eq!(launched.handle, "vm:b");
}

#[tokio::test]
async fn a_session_is_stopped_on_the_runtime_it_started_on() {
    let stand = Stand::new(Some(json!({"runtime": "both"})));
    stand.routing.reload().await;
    let mut vm = size("vm-large", false);
    vm.runtime = Some(RUNTIME_VM.into());
    let on_vm = stand.routing.launch(&spec("v", Some(vm))).await.unwrap();
    let on_pod = stand.routing.launch(&spec("p", None)).await.unwrap();
    // The platform goes back to Pods: running VM sessions keep their driver.
    stand.set(json!({"runtime": "pods"})).await;
    stand.routing.destroy(&on_vm.handle).await.unwrap();
    stand.routing.destroy(&on_pod.handle).await.unwrap();
    assert_eq!(*stand.stored.vm.destroyed.lock().unwrap(), ["v"]);
    assert_eq!(*stand.cluster.destroyed.lock().unwrap(), ["p"]);
    assert!(stand.routing.is_running(&on_vm.handle).await);
    assert_eq!(
        stand.routing.driver_of(&on_pod.handle).as_deref(),
        Some("kubernetes")
    );
}

#[test]
fn the_choice_is_read_from_the_document_alone() {
    assert_eq!(Choice::of(None), Choice::Pods);
    assert_eq!(Choice::of(Some(&json!({}))), Choice::Pods);
    assert_eq!(Choice::of(Some(&json!({"runtime": "vms"}))), Choice::Vms);
    assert_eq!(
        Choice::of(Some(&json!({"runtime": "both", "provider": 7}))),
        Choice::Both
    );
    assert_eq!(Choice::of(Some(&json!({"runtime": "mars"}))), Choice::Pods);
}
