//! Where a session runs (ADR-0096 amendment, 2026-12-28).
//!
//! The vm-sessions kit ADDS virtual machines as a place for IDE sessions; it
//! never takes Pods away. The cluster driver (Kubernetes, or Docker on a
//! compose stand) is always built; a kit's VM driver sits beside it, and
//! [`Routing`] decides per launch:
//!
//! - the platform's choice (`runtime` in the kit's stored settings): `pods`
//!   (the default, and what an installed but unconfigured kit means), `vms`,
//!   or `both`;
//! - with `both`, the size the person picked: VM sizes come from the kit's
//!   catalogue, and the Pod runtime is one entry, [`POD_SIZE`], sized from the
//!   ADR-0085 session quantities. Without a pick the Pod entry is the default:
//!   Pods stay the platform's default runtime, VMs are added.
//!
//! Both are re-read from the kit's storage before sizes are listed and before
//! each launch ([`SessionDriver::reload`]), so a change applies without a
//! restart; a changed VM document rebuilds the VM driver, and the previous one
//! is kept so its standby pool drains itself.
//!
//! Settings that are missing or do not validate refuse only VM launches
//! ([`RuntimeUnavailable`]); Pod launches go on. A running session stays on the
//! runtime it started on: a VM session's handle carries [`VM_HANDLE`], so stop,
//! inspect, reconnect and the probes reach the driver that launched it, on any
//! replica and after a restart, whatever the choice is now.
//!
//! The choice is platform-wide. A per-organization override would narrow it
//! in [`Routing::choice_for`] from the organization the launch is counted
//! against (the `org` `sizes` already receives), the way `gpu_organizations`
//! narrows the VM sizes.

use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use super::driver::{
    AdoptedSession, DriverConfig, LaunchSpec, LaunchStage, LaunchedSession, RUNTIME_POD,
    RUNTIME_VM, RuntimeUnavailable, SessionAddress, SessionDriver, SessionSize, StartWait,
};

/// The prefix of a VM session's handle as Studio records it. A Pod name
/// cannot contain `:`, so the two never collide.
pub const VM_HANDLE: &str = "vm:";

/// The id of the Pod runtime's entry in a `both` catalogue.
pub const POD_SIZE: &str = "pod";

/// The platform's choice of where sessions run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    Pods,
    Vms,
    Both,
}

impl Choice {
    /// The choice a stored settings document makes: its `runtime` field,
    /// read on its own so a document that does not validate still says it.
    /// Anything else, or no document, is `Pods`.
    pub fn of(settings: Option<&Value>) -> Self {
        match settings
            .and_then(|s| s.get("runtime"))
            .and_then(Value::as_str)
        {
            Some("vms") => Self::Vms,
            Some("both") => Self::Both,
            _ => Self::Pods,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pods => "pods",
            Self::Vms => "vms",
            Self::Both => "both",
        }
    }
}

/// Where the VM driver comes from: a kit's settings and its factory.
#[async_trait]
pub trait VmSource: Send + Sync {
    /// The stored settings and credential; `None` when none are saved.
    async fn config(&self) -> anyhow::Result<Option<DriverConfig>>;
    /// A VM driver for `config`; `None` when the kit declines it.
    async fn build(
        &self,
        config: DriverConfig,
    ) -> anyhow::Result<Option<(&'static str, Arc<dyn SessionDriver>)>>;
}

#[derive(Default)]
struct State {
    /// The document the state was built from; `None` before the first read.
    seen: Option<Option<DriverConfig>>,
    choice: Choice,
    /// The VM driver running sessions reach: the last one that built, kept
    /// when newer settings do not validate.
    vm: Option<(&'static str, Arc<dyn SessionDriver>)>,
    /// Why VM launches are refused now, when they are.
    fault: Option<String>,
    /// Drivers replaced by newer settings, kept so their pools drain.
    retired: Vec<Arc<dyn SessionDriver>>,
}

/// One runtime could not be listed and the other could: what was listed,
/// so a caller that only shows sessions can still find them, while the
/// listing as a whole is an error to everybody who acts on it (cleanup,
/// metering, a deletion's sweep).
pub struct PartialListing {
    pub listed: Vec<AdoptedSession>,
    pub error: anyhow::Error,
}

impl std::fmt::Debug for PartialListing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "PartialListing({} listed, {:#})",
            self.listed.len(),
            self.error
        )
    }
}

impl std::fmt::Display for PartialListing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the sessions are listed only in part: {:#}", self.error)
    }
}

impl std::error::Error for PartialListing {}

pub struct Routing {
    cluster: Option<(String, Arc<dyn SessionDriver>)>,
    /// Why Pod launches are refused when there is no cluster driver.
    cluster_fault: String,
    pod_size: SessionSize,
    source: Option<Box<dyn VmSource>>,
    state: RwLock<State>,
    reloading: tokio::sync::Mutex<()>,
}

impl Routing {
    pub fn new(
        cluster: Result<(String, Arc<dyn SessionDriver>), String>,
        pod_size: SessionSize,
        source: Option<Box<dyn VmSource>>,
    ) -> Self {
        let (cluster, cluster_fault) = match cluster {
            Ok(c) => (Some(c), String::new()),
            Err(fault) => (None, fault),
        };
        Self {
            cluster,
            cluster_fault,
            pod_size: SessionSize {
                id: POD_SIZE.into(),
                runtime: Some(RUNTIME_POD.into()),
                ..pod_size
            },
            source,
            state: RwLock::default(),
            reloading: tokio::sync::Mutex::new(()),
        }
    }

    /// The cluster driver's name (`kubernetes`, `docker`), or `vm` when only
    /// virtual machines are available.
    pub fn cluster_name(&self) -> String {
        self.cluster
            .as_ref()
            .map_or_else(|| RUNTIME_VM.into(), |(name, _)| name.clone())
    }

    pub fn choice(&self) -> Choice {
        self.read().choice
    }

    /// The choice for a launch counted against `org`: the platform's today.
    fn choice_for(&self, _org: Option<Uuid>) -> Choice {
        self.choice()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn vm(&self) -> Option<Arc<dyn SessionDriver>> {
        self.read().vm.as_ref().map(|(_, d)| Arc::clone(d))
    }

    /// The VM driver for a launch, or why there is none.
    fn vm_for_launch(&self) -> Result<Arc<dyn SessionDriver>, RuntimeUnavailable> {
        let state = self.read();
        let refuse = |reason: String| RuntimeUnavailable {
            runtime: RUNTIME_VM,
            reason,
        };
        if state.choice == Choice::Pods {
            return Err(refuse(
                "the platform runs IDE sessions as Pods (Virtual machines screen)".into(),
            ));
        }
        if let Some(fault) = &state.fault {
            return Err(refuse(fault.clone()));
        }
        state
            .vm
            .as_ref()
            .map(|(_, d)| Arc::clone(d))
            .ok_or_else(|| refuse("the virtual machine settings are not configured".into()))
    }

    fn cluster_for_launch(&self) -> Result<Arc<dyn SessionDriver>, RuntimeUnavailable> {
        if self.choice() == Choice::Vms {
            return Err(RuntimeUnavailable {
                runtime: RUNTIME_POD,
                reason: "the platform runs IDE sessions in virtual machines".into(),
            });
        }
        self.cluster
            .as_ref()
            .map(|(_, d)| Arc::clone(d))
            .ok_or_else(|| RuntimeUnavailable {
                runtime: RUNTIME_POD,
                reason: self.cluster_fault.clone(),
            })
    }

    /// The VM sizes, each marked as one.
    fn vm_sizes(&self, org: Option<Uuid>) -> Vec<SessionSize> {
        let state = self.read();
        if state.fault.is_some() {
            return Vec::new();
        }
        state
            .vm
            .as_ref()
            .map(|(_, d)| d.sizes(org))
            .unwrap_or_default()
            .into_iter()
            .map(|s| SessionSize {
                runtime: Some(RUNTIME_VM.into()),
                ..s
            })
            .collect()
    }

    /// Whether a launch that asked for `size` (`None`: the default), counted
    /// against `org`, runs in a VM. The catalogue is `org`'s: a size only some
    /// organizations get (a GPU one) is a VM size for them.
    fn runs_in_vm(&self, size: Option<&str>, org: Option<Uuid>) -> bool {
        match (self.choice_for(org), size) {
            (Choice::Pods, _) => false,
            (Choice::Vms, _) => true,
            (Choice::Both, None) => false,
            (Choice::Both, Some(id)) => {
                id != POD_SIZE && self.vm_sizes(org).iter().any(|s| s.id == id)
            }
        }
    }

    fn route(&self, handle: &str) -> Option<(Arc<dyn SessionDriver>, String)> {
        match handle.strip_prefix(VM_HANDLE) {
            Some(raw) => self.vm().map(|d| (d, raw.to_owned())),
            None => self
                .cluster
                .as_ref()
                .map(|(_, d)| (Arc::clone(d), handle.to_owned())),
        }
    }
}

/// `raw` with every size's standby target at zero: with Pods chosen, the VM
/// driver is kept for running VM sessions but keeps no machines warm.
fn cold(mut raw: Value) -> Value {
    if let Some(sizes) = raw.get_mut("sizes").and_then(Value::as_object_mut) {
        for size in sizes.values_mut() {
            if let Some(size) = size.as_object_mut() {
                size.insert("warm".into(), Value::from(0));
            }
        }
    }
    raw
}

#[async_trait]
impl SessionDriver for Routing {
    fn sizes(&self, org: Option<Uuid>) -> Vec<SessionSize> {
        let pods = || {
            self.cluster
                .as_ref()
                .map(|(_, d)| d.sizes(org))
                .unwrap_or_default()
        };
        match self.choice_for(org) {
            Choice::Pods => pods(),
            Choice::Vms => self.vm_sizes(org),
            Choice::Both => {
                let mut sizes = vec![SessionSize {
                    default: true,
                    ..self.pod_size.clone()
                }];
                sizes.extend(
                    self.vm_sizes(org)
                        .into_iter()
                        .filter(|s| s.id != POD_SIZE)
                        .map(|s| SessionSize {
                            default: false,
                            ..s
                        }),
                );
                sizes
            }
        }
    }

    fn per_person(&self) -> bool {
        // A VM session is always one person's; with VMs on offer a person's
        // own Git token is the one handed out.
        self.choice() != Choice::Pods || self.cluster.as_ref().is_some_and(|(_, d)| d.per_person())
    }

    fn per_person_for(&self, size: Option<&str>, org: Option<Uuid>) -> bool {
        if self.runs_in_vm(size, org) {
            return true;
        }
        self.cluster.as_ref().is_some_and(|(_, d)| d.per_person())
    }

    fn uses_cluster_image(&self, size: Option<&str>, org: Option<Uuid>) -> bool {
        !self.runs_in_vm(size, org)
    }

    fn size_refusal(&self, id: &str) -> Option<RuntimeUnavailable> {
        let state = self.read();
        let vm_size = match state.choice {
            Choice::Pods => false,
            Choice::Vms => true,
            // Not the Pod entry, so it can only be a VM size.
            Choice::Both => id != POD_SIZE,
        };
        state
            .fault
            .clone()
            .filter(|_| vm_size)
            .map(|reason| RuntimeUnavailable {
                runtime: RUNTIME_VM,
                reason,
            })
    }

    async fn egress_closed(&self) -> bool {
        self.egress_closed_for(None).await
    }

    async fn egress_closed_for(&self, size: Option<&SessionSize>) -> bool {
        let vm = match size {
            Some(s) => s.runtime.as_deref() == Some(RUNTIME_VM) || self.choice() == Choice::Vms,
            None => self.choice() == Choice::Vms,
        };
        let driver = if vm {
            self.vm_for_launch().ok()
        } else {
            self.cluster_for_launch().ok()
        };
        match driver {
            Some(d) => d.egress_closed().await,
            None => false,
        }
    }

    async fn launch_fault(&self, handle: &str) -> Option<String> {
        let (driver, raw) = self.route(handle)?;
        driver.launch_fault(&raw).await
    }

    async fn image_present(&self) -> bool {
        match &self.cluster {
            Some((_, d)) => d.image_present().await,
            // Only VMs: their own check runs at launch.
            None => true,
        }
    }

    async fn refresh_image(&self) -> anyhow::Result<()> {
        match &self.cluster {
            Some((_, d)) => d.refresh_image().await,
            None => Ok(()),
        }
    }

    async fn launch(&self, spec: &LaunchSpec) -> anyhow::Result<LaunchedSession> {
        let to_vm = match spec.size.as_ref() {
            Some(s) if s.runtime.is_some() => s.runtime.as_deref() == Some(RUNTIME_VM),
            _ => self.choice() == Choice::Vms,
        };
        if !to_vm {
            return self.cluster_for_launch()?.launch(spec).await;
        }
        let driver = self.vm_for_launch()?;
        // The service checked closed egress on the VM driver of that moment;
        // settings reloaded since may have replaced it. Launch only through a
        // driver whose egress is checked: this one (its answer is cached).
        if studio_kit_ports::composition::guaranteed(
            studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE,
        ) && !driver.egress_closed().await
        {
            return Err(super::service::EgressNotClosed.into());
        }
        if !driver.image_present().await {
            return Err(RuntimeUnavailable {
                runtime: RUNTIME_VM,
                reason: "the virtual machine provider does not answer".into(),
            }
            .into());
        }
        let launched = driver.launch(spec).await?;
        tracing::info!(handle = %launched.handle, "studio-session: launched in a virtual machine");
        Ok(LaunchedSession {
            handle: format!("{VM_HANDLE}{}", launched.handle),
            address: launched.address,
        })
    }

    async fn is_running(&self, handle: &str) -> bool {
        match self.route(handle) {
            Some((driver, raw)) => driver.is_running(&raw).await,
            // A VM session while no VM driver builds: not known to be gone,
            // so it is not discarded.
            None => handle.starts_with(VM_HANDLE),
        }
    }

    async fn is_reachable(&self, address: &SessionAddress) -> bool {
        match &self.cluster {
            Some((_, d)) => d.is_reachable(address).await,
            None => false,
        }
    }

    async fn is_reachable_at(&self, handle: &str, address: &SessionAddress) -> bool {
        match self.route(handle) {
            Some((driver, _)) => driver.is_reachable(address).await,
            None => false,
        }
    }

    async fn destroy(&self, handle: &str) -> anyhow::Result<()> {
        match self.route(handle) {
            Some((driver, raw)) => driver.destroy(&raw).await,
            None => Err(RuntimeUnavailable {
                runtime: RUNTIME_VM,
                reason: "this session runs in a virtual machine and the virtual machine \
                         settings are not available to stop it"
                    .into(),
            }
            .into()),
        }
    }

    /// Each runtime is asked whatever the other answers. One that fails
    /// makes the listing an error ([`PartialListing`], with what the other
    /// listed): never a stale or partial listing passed off as complete.
    async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>> {
        let cluster = match &self.cluster {
            Some((_, d)) => d.list_adoptable().await,
            None => Ok(Vec::new()),
        };
        let vm = match self.vm() {
            Some(vm) => vm.list_adoptable().await.map(|listed| {
                listed
                    .into_iter()
                    .map(|mut s| {
                        s.handle = format!("{VM_HANDLE}{}", s.handle);
                        s
                    })
                    .collect()
            }),
            None => Ok(Vec::new()),
        };
        match (cluster, vm) {
            (Ok(mut sessions), Ok(vms)) => {
                sessions.extend(vms);
                Ok(sessions)
            }
            (Ok(listed), Err(error)) | (Err(error), Ok(listed)) => {
                Err(PartialListing { listed, error }.into())
            }
            (Err(error), Err(_)) => Err(error),
        }
    }

    async fn launch_stage(&self, handle: &str) -> Option<LaunchStage> {
        let (driver, raw) = self.route(handle)?;
        driver.launch_stage(&raw).await
    }

    async fn start_wait(&self, handle: &str) -> Option<StartWait> {
        let (driver, raw) = self.route(handle)?;
        driver.start_wait(&raw).await
    }

    async fn reload(&self) {
        let Some(source) = &self.source else {
            return;
        };
        let _one = self.reloading.lock().await;
        let config = match source.config().await {
            Ok(config) => config,
            // Unreadable now: keep what was read last.
            Err(e) => {
                tracing::warn!("studio-session: cannot read the session runtime settings ({e:#})");
                return;
            }
        };
        if self.read().seen.as_ref() == Some(&config) {
            return;
        }
        let choice = Choice::of(config.as_ref().map(|(raw, _)| raw));
        let built = match config.clone() {
            None => Ok(None),
            Some((raw, credential)) => {
                let raw = if choice == Choice::Pods {
                    cold(raw)
                } else {
                    raw
                };
                source.build((raw, credential)).await
            }
        };
        let mut state = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.seen = Some(config);
        state.choice = choice;
        match built {
            Ok(Some(driver)) => {
                if let Some((_, old)) = state.vm.replace(driver) {
                    state.retired.push(old);
                }
                state.fault = None;
            }
            Ok(None) => {
                state.fault = Some("the virtual machine settings are not configured".into());
            }
            Err(e) => {
                tracing::warn!("studio-session: virtual machine settings rejected ({e:#})");
                state.fault = Some(format!("the virtual machine settings are invalid ({e:#})"));
            }
        }
        tracing::info!(
            runtime = choice.as_str(),
            vm_ready = state.fault.is_none(),
            "studio-session: session runtime settings applied"
        );
    }

    fn driver_of(&self, handle: &str) -> Option<String> {
        if handle.starts_with(VM_HANDLE) {
            Some(
                self.read()
                    .vm
                    .as_ref()
                    .map_or_else(|| RUNTIME_VM.to_owned(), |(name, _)| (*name).to_owned()),
            )
        } else {
            Some(self.cluster_name())
        }
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
