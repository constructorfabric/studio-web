//! Session runtime contract and driver registration.

use std::collections::HashMap;

use async_trait::async_trait;
use uuid::Uuid;

/// The runtime refused the session because there is no room for it.
///
/// Distinct from every other launch failure on purpose. A namespace that has
/// reached its CPU or memory quota is not a bug in Studio, is not the caller's
/// mistake, and IS worth retrying later — so it must not reach the browser as
/// "an internal error occurred", which is what every launch failure used to
/// look like. On a stand where the quota fits two sessions, that message was
/// the only thing a person saw when the second one would not start.
///
/// Carried through `anyhow` rather than the trait's error type: every driver
/// can hit it, it has no data beyond an explanation, and threading a typed
/// error through `SessionDriver` would change every implementation to describe
/// one leaf case. The REST layer recovers it with `downcast_ref`.
#[derive(Debug)]
pub struct NoCapacity {
    /// What the runtime said, verbatim — the quota it names is the thing an
    /// operator has to raise, so it is not worth paraphrasing.
    pub detail: String,
}

impl std::fmt::Display for NoCapacity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no capacity for a session: {}", self.detail)
    }
}

impl std::error::Error for NoCapacity {}

/// Where a launched session listens, as the driver exposes it.
#[derive(Debug, Clone)]
pub enum SessionAddress {
    /// Docker: published on the backend host's loopback at this port. The
    /// portal opens `http://<public_host>:<port>/` directly (single-host MVP).
    Loopback { port: u16 },
    /// Kubernetes: reachable in-cluster at this Service DNS `host:port`. The
    /// browser never touches it directly — the backend proxies `/studio/{id}`
    /// to it after checking the caller owns the session. Constructed by the
    /// Kubernetes driver (added with it); the match arms that read it ship now
    /// so the service is address-driven from the start.
    #[allow(dead_code)]
    Service { host: String, port: u16 },
}

impl SessionAddress {
    /// Where the BACKEND dials this session.
    ///
    /// Not the same thing as where the browser goes. A `Loopback` session is
    /// published on the backend HOST's loopback, which is only `127.0.0.1`
    /// when the backend runs on that host; in compose it runs in a container
    /// of its own, where `127.0.0.1` is itself and nothing answers. The probe
    /// used to hardcode it and so could never see a healthy session come up —
    /// the record stayed `starting` until the caller gave up, with a
    /// perfectly good IDE listening on the other side of the bridge.
    ///
    /// `reach_host` is [`StudioSessionConfig::control_reach_host`], which
    /// already names that host for the control API on this very port.
    pub fn dial_target(&self, reach_host: &str) -> String {
        match self {
            Self::Loopback { port } => format!("{reach_host}:{port}"),
            Self::Service { host, port } => format!("{host}:{port}"),
        }
    }
}

#[cfg(test)]
mod address_tests {
    use super::SessionAddress;

    #[test]
    fn loopback_is_dialled_on_the_configured_reach_host() {
        let address = SessionAddress::Loopback { port: 41_000 };
        // Backend on the host: unchanged.
        assert_eq!(address.dial_target("127.0.0.1"), "127.0.0.1:41000");
        // Backend in a container: the published port lives on the host.
        assert_eq!(
            address.dial_target("host.docker.internal"),
            "host.docker.internal:41000"
        );
    }

    #[test]
    fn a_service_address_names_its_own_host() {
        let address = SessionAddress::Service {
            host: "session-abc.studio.svc".into(),
            port: 3003,
        };
        // In-cluster DNS is already absolute — the reach host must not apply.
        assert_eq!(
            address.dial_target("host.docker.internal"),
            "session-abc.studio.svc:3003"
        );
    }
}

/// A local source directory bind-mounted into the workspace. Docker-only: the
/// Kubernetes driver has no host filesystem to bind and rejects a non-empty
/// list at launch.
#[derive(Debug, Clone)]
pub struct LocalBind {
    /// Absolute path on the backend host.
    pub host_path: String,
    /// Mount point relative to the workspace root (e.g. `docs`).
    pub target: String,
}

/// Everything a driver needs to launch one IDE session. The service builds
/// this; drivers translate it into a container spec or a Pod spec.
pub struct LaunchSpec {
    pub size: Option<SessionSize>,
    /// The IDE image (`config.image`).
    pub image: String,
    /// The IDE the session runs (ADR-0080): the port its gate holds in the
    /// container and the container's name come from it, and its id is on the
    /// session as the `cf.studio.ide` label.
    pub runtime: &'static crate::ide::IdeRuntime,
    /// The session's directory name under the workspaces root: the
    /// workspace id for a shared session, the workspace id and a suffix of
    /// its own for a one-person session (ADR-0080 §7). The Docker driver gets
    /// the full path in `workspace_host_dir`; a shared Kubernetes claim uses
    /// this as the subPath.
    pub workspace_dir: String,
    /// `STUDIO_*` variables the entrypoint reads.
    pub env: Vec<String>,
    /// Host directory to mount at `/workspace` (Docker). The Kubernetes
    /// driver uses an ephemeral `emptyDir` and ignores this.
    pub workspace_host_dir: String,
    /// Local source binds (Docker only).
    pub local_binds: Vec<LocalBind>,
    /// Labels stamped on the container/Pod so [`SessionDriver::list_adoptable`]
    /// can find them after a backend restart.
    pub labels: HashMap<String, String>,
    /// Deterministic per-workspace name (`cf-studio-session-<workspace>`) —
    /// the Docker container name and the Kubernetes Pod name.
    pub name: String,
    /// Loopback port the Docker driver publishes; the Kubernetes driver
    /// ignores it (the Service always targets the fixed in-container port).
    pub port: u16,
}

/// A freshly launched session as the driver sees it.
#[derive(Debug, Clone)]
pub struct LaunchedSession {
    /// Container id (Docker) or Pod name (Kubernetes) — the destroy/probe key.
    pub handle: String,
    pub address: SessionAddress,
}

/// A session recovered from the runtime at boot (labeled container / Pod),
/// so a backend restart does not orphan running IDE sessions.
#[derive(Debug, Clone)]
pub struct AdoptedSession {
    pub size: Option<SessionSize>,
    pub workspace_id: Uuid,
    pub tenant_id: Uuid,
    pub handle: String,
    pub address: SessionAddress,
    pub running: bool,
    pub created_at_epoch_secs: u64,
    /// `cf.studio.launch_id` — one per launch; `None` for a session launched
    /// by a backend that did not write it.
    pub launch_id: Option<Uuid>,
    /// `STUDIO_SESSION_TOKEN` recovered from the runtime (empty if the driver
    /// cannot read it back — the session is then adopted ungated).
    pub session_token: String,
    /// The control token recovered the same way, from the env its runtime
    /// names (`adopted_control_token`); empty when the bridge was off for
    /// this session, or when the driver cannot read it back. Without it an
    /// adopted session keeps running but the backend can no longer issue
    /// control calls to its IDE.
    pub control_token: String,
    /// The `cf.studio.ide` label as the runtime has it: `None`
    /// for a session launched before the label existed.
    pub ide: Option<String>,
    /// The `cf.studio.owner` label: the person a one-person session is for
    /// (ADR-0080 §7); `None` for a shared one.
    pub owner: Option<String>,
    /// The `cf.studio.limit_org` label: the organization whose limits count
    /// this session (ADR-0085), set only when a unit was held for it.
    pub limit_org: Option<Uuid>,
    /// Human-readable source summaries, rebuilt from the session's env by
    /// `adopted_sources`.
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SessionSize {
    pub id: String,
    pub vcpus: u16,
    pub memory_gib: u32,
    pub gpus: u16,
    pub default: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    /// Where a session of this size runs ([`RUNTIME_POD`] or [`RUNTIME_VM`]),
    /// set by the host's routing when the platform runs sessions on both
    /// (ADR-0096 amendment); unset, the installation's one runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
}

/// A session that runs as a Pod (or a Docker container) of the cluster driver.
pub const RUNTIME_POD: &str = "pod";
/// A session that runs in a virtual machine of the vm-sessions kit.
pub const RUNTIME_VM: &str = "vm";

/// The runtime a launch was routed to cannot take it now: the platform does
/// not run sessions there, or its settings are missing or invalid. Only that
/// runtime's launches are refused; the other keeps launching. The REST layer
/// recovers it with `downcast_ref` and answers 503 with the reason.
#[derive(Debug)]
pub struct RuntimeUnavailable {
    pub runtime: &'static str,
    pub reason: String,
}

impl std::fmt::Display for RuntimeUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let place = if self.runtime == RUNTIME_VM {
            "virtual machine"
        } else {
            "Pod"
        };
        write!(f, "{place} sessions are unavailable: {}", self.reason)
    }
}

impl std::error::Error for RuntimeUnavailable {}

/// The word an edition's file says, in `guarantees`, when a session's egress
/// is closed there (#1224): a session reaches only DNS, the backend, the
/// installation Git and the mirrors the installation names, never another
/// session, and a launch on a runtime that does not confine it
/// ([`SessionDriver::egress_closed`]) is refused.
pub const EGRESS_CLOSED_GUARANTEE: &str = "session-egress-closed";

/// The runtime behind the session service.
#[async_trait]
pub trait SessionDriver: Send + Sync {
    fn sizes(&self, _org: Option<Uuid>) -> Vec<SessionSize> {
        Vec::new()
    }

    /// Require a separate runtime for each person even if the IDE supports sharing.
    fn per_person(&self) -> bool {
        false
    }

    /// Does this runtime confine a session's egress to the installation's
    /// allow-list (DNS, the backend, the installation Git, the mirrors it
    /// names) and keep sessions from reaching each other? Asked before every
    /// launch where the edition guarantees [`EGRESS_CLOSED_GUARANTEE`]; `false`
    /// (the default) refuses the launch there. A runtime that cannot tell
    /// answers `false`.
    async fn egress_closed(&self) -> bool {
        false
    }

    /// A sanitized, terminal failure after the provider accepted a launch.
    async fn launch_fault(&self, _handle: &str) -> Option<String> {
        None
    }

    /// Is the image usable *right now*? The launch path calls this and never
    /// blocks on a pull. Docker inspects the local image; Kubernetes returns
    /// `true` (the kubelet pulls on Pod create per `imagePullPolicy`).
    async fn image_present(&self) -> bool;

    /// One image refresh. Docker pulls from the registry; Kubernetes is a
    /// no-op. Driven by the service's image keeper, never by a launch.
    async fn refresh_image(&self) -> anyhow::Result<()>;

    /// Launch one session. Idempotency and reuse are the service's job — the
    /// driver always creates a fresh runtime for the given spec.
    async fn launch(&self, spec: &LaunchSpec) -> anyhow::Result<LaunchedSession>;

    /// Is this handle's runtime alive? Used to discard a registered session
    /// whose container/Pod vanished out of band before reusing its address.
    async fn is_running(&self, handle: &str) -> bool;

    /// Has the session's port started accepting connections? Drives the
    /// `starting → running` transition on GET.
    async fn is_reachable(&self, address: &SessionAddress) -> bool;

    /// Stop and remove the runtime. Idempotent: an already-gone handle is Ok.
    async fn destroy(&self, handle: &str) -> anyhow::Result<()>;

    /// List labeled sessions surviving from a previous backend run.
    async fn list_adoptable(&self) -> anyhow::Result<Vec<AdoptedSession>>;

    /// Where a starting session's runtime is on its way up, for the portal's
    /// loader (the `session.await_ready` run reports it as its phase). `None`
    /// when the runtime cannot say — Docker starts a container in one step —
    /// and the run then reports a plain `starting`.
    async fn launch_stage(&self, _handle: &str) -> Option<LaunchStage> {
        None
    }

    /// How long the session behind `handle` may take to answer, where its
    /// runtime knows it needs longer than the default wait (a VM booting
    /// from a volume made from a large image). `None` (the default) keeps the
    /// `session.await_ready` run's usual attempts.
    async fn start_wait(&self, _handle: &str) -> Option<StartWait> {
        None
    }

    /// Re-read whatever decides where the next launch runs (the platform's
    /// runtime choice and the VM settings), so a change applies without a
    /// restart. Called before sizes are listed and before a launch.
    async fn reload(&self) {}

    /// [`Self::per_person`] for a launch that asked for `size` (`None`: the
    /// default size), counted against `org` (the sizes a routing driver offers
    /// depend on it): a routing driver answers for the runtime the size runs on.
    fn per_person_for(&self, _size: Option<&str>, _org: Option<Uuid>) -> bool {
        self.per_person()
    }

    /// Whether a launch of `size` for `org` runs on the image
    /// [`Self::image_present`] checks; `false` for one a routing driver sends
    /// to a runtime with its own image (a VM boots its cloud image).
    fn uses_cluster_image(&self, _size: Option<&str>, _org: Option<Uuid>) -> bool {
        true
    }

    /// Why a size not in [`Self::sizes`] is missing, when that is a runtime
    /// that is off rather than an id nobody offers: a routing driver names the
    /// VM settings' fault.
    fn size_refusal(&self, _id: &str) -> Option<RuntimeUnavailable> {
        None
    }

    /// [`Self::egress_closed`] for the runtime a launch of `size` runs on.
    async fn egress_closed_for(&self, _size: Option<&SessionSize>) -> bool {
        self.egress_closed().await
    }

    /// [`Self::is_reachable`] for the session behind `handle`: a routing
    /// driver probes it the way its own runtime does.
    async fn is_reachable_at(&self, _handle: &str, address: &SessionAddress) -> bool {
        self.is_reachable(address).await
    }

    /// The driver the session behind `handle` runs on (`kubernetes`,
    /// `openstack`, …), when it is not the installation's one driver.
    fn driver_of(&self, _handle: &str) -> Option<String> {
        None
    }
}

/// How long a starting session may take, from its launch, before the wait for
/// it fails ([`SessionDriver::start_wait`]), and why, for the failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartWait {
    pub within: std::time::Duration,
    /// What makes it slow, for a person: `boot volume from a 16 GiB image`.
    pub why: String,
}

/// How far a starting session's runtime has come. A wire contract: each one's
/// [`LaunchStage::as_str`] is the readiness run's `progress`, which the portal
/// words as the step it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchStage {
    /// Not yet placed on a node.
    Scheduling,
    /// Placed; the kubelet attaches and mounts the workspace volume and
    /// creates the container (`ContainerCreating`).
    AttachingVolume,
    /// A virtual machine's disk is being made from its guest image (Cinder
    /// copying the image onto the boot volume): minutes for a large image.
    CreatingDisk,
    Booting,
    /// The container runs: the workspace is prepared and the IDE boots
    /// behind the gate until the readiness probe passes.
    StartingEditor,
}

impl LaunchStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scheduling => "scheduling",
            Self::AttachingVolume => "attaching_volume",
            Self::CreatingDisk => "creating_disk",
            Self::Booting => "booting",
            Self::StartingEditor => "starting_editor",
        }
    }
}

/// A kit's session runtime, built from its stored settings. The host keeps
/// its own cluster driver and routes a launch to this one beside it, as the
/// platform's runtime choice says (ADR-0096 amendment); it builds again when
/// the stored settings change, so no restart is needed. `Ok(None)` declines.
#[async_trait]
pub trait DriverFactory: Sync {
    async fn configured(
        &self,
        storage: std::sync::Arc<dyn DriverStorage>,
        config: Option<DriverConfig>,
        runtime: &'static crate::ide::IdeRuntime,
    ) -> anyhow::Result<Option<(&'static str, std::sync::Arc<dyn SessionDriver>)>>;
}

pub struct DriverRegistration(pub &'static dyn DriverFactory, pub &'static str);

inventory::collect!(DriverRegistration);

/// Public configuration. Only the presence of a stored credential is observable.
pub struct PlatformSettings {
    pub settings: serde_json::Value,
    pub credential_set: bool,
}

/// Retention is conditional on the exact settings the administrator validated.
pub enum CredentialChange {
    Clear,
    Replace(String, String),
    Retain(serde_json::Value),
}

/// Bound to one registered kit by the host. No arbitrary key; the secret is
/// lent only to the kit's own server side ([`SettingsStore::credential`]).
#[async_trait]
pub trait SettingsStore: Send + Sync {
    async fn current(
        &self,
        caller: &toolkit_security::SecurityContext,
    ) -> anyhow::Result<Option<PlatformSettings>>;
    async fn save(
        &self,
        caller: &toolkit_security::SecurityContext,
        settings: serde_json::Value,
        change: CredentialChange,
    ) -> anyhow::Result<PlatformSettings>;
    /// The stored credential, for the kit's own calls to its provider on a
    /// platform administrator's behalf (discovering the cloud, checking
    /// readiness: ADR-0096 amendment 2026-12-29). Platform administrators
    /// only, like the rest of this store; the kit never puts it in a
    /// response. A host that does not lend it answers an error.
    async fn credential(
        &self,
        caller: &toolkit_security::SecurityContext,
    ) -> anyhow::Result<Option<(String, String)>> {
        let _ = caller;
        anyhow::bail!("this host does not lend the stored credential")
    }
}

/// Only the session driver gets the credential at initialization. Launch records
/// are addressed by UUID, independent of the administrator's settings.
#[async_trait]
pub trait DriverStorage: Send + Sync {
    async fn settings(&self) -> anyhow::Result<Option<serde_json::Value>>;
    async fn launch(&self, id: Uuid) -> anyhow::Result<Option<Vec<u8>>>;
    async fn create(&self, id: Uuid, record: Vec<u8>) -> anyhow::Result<()>;
    async fn remove(&self, id: Uuid) -> anyhow::Result<()>;
    /// Replace the stored settings with `settings`, keeping the credential,
    /// only while they are still exactly `expected`: for a value the kit
    /// derives on its own, with no administrator's request to carry it (the
    /// guest image a background sync published). `Ok(false)`: they changed
    /// meanwhile, and nothing is written. A host that does not let the kit
    /// write answers an error.
    async fn record(
        &self,
        expected: &serde_json::Value,
        settings: serde_json::Value,
    ) -> anyhow::Result<bool> {
        let _ = (expected, settings);
        anyhow::bail!("this host does not let the kit record derived settings")
    }
}

/// Configuration and optional application credential supplied once at startup.
pub type DriverConfig = (serde_json::Value, Option<(String, String)>);

/// The entry of [`SessionCodeOrigin::origin_env`] that names the revisions of
/// a vendor's code imported into the repository, comma-separated.
pub const VENDOR_REVISION_ENV: &str = "STUDIO_VENDOR_REVISION";

/// The revisions [`VENDOR_REVISION_ENV`] names among `entries`, as a
/// [`SessionCodeOrigin`] answered them: what another reader of the vendor's
/// code (a build's log masking, #1306) takes from the same answer. Only
/// commit ids pass: anything else in the entry is dropped.
pub fn vendor_revisions(entries: &[String]) -> Vec<String> {
    let prefix = format!("{VENDOR_REVISION_ENV}=");
    entries
        .iter()
        .filter_map(|e| e.strip_prefix(&prefix))
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|r| r.len() >= 7 && r.len() <= 64 && r.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .collect()
}

/// What a session must be told of the code it opens that only a kit knows,
/// as entries of the session's container environment: the vendor-code kit's
/// revision of a vendor's code imported into the repository
/// (`STUDIO_VENDOR_REVISION`, which the Glasshouse answers filter reads:
/// ADR-0094 D11, #1320). Contributed on the ClientHub by that kit; absent, a
/// session is told nothing and the filter counts every tracked code file as
/// the vendor's. Asked as the person launching, for the session's
/// `workspace_id` and every repository it opens (`repository_urls`: the
/// workspace's root, when it names one, and each git source, as configured;
/// #1333). Only revisions, never content.
#[async_trait]
pub trait SessionCodeOrigin: Send + Sync {
    async fn origin_env(
        &self,
        caller: &toolkit_security::SecurityContext,
        workspace_id: Uuid,
        repository_urls: &[String],
    ) -> Vec<String>;
}

/// A vendor's code imported into one repository, as build protection reads
/// it (#1306): the revisions of each import, and the vendor's files that may
/// ship as they are in a running product (`*` globs on repository paths, set
/// by the vendor on its share). Empty `revisions`: no vendor's code is there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct VendorImport {
    pub revisions: Vec<String>,
    pub runtime_paths: Vec<String>,
}

impl VendorImport {
    pub fn new(revisions: Vec<String>, runtime_paths: Vec<String>) -> Self {
        Self {
            revisions,
            runtime_paths,
        }
    }
}

/// What a kit knows of the vendor's code imported into a repository: the
/// vendor-code kit's answer, on the ClientHub, asked as the caller for the
/// repository at `repository_url` in workspace `workspace_id`. Absent, no
/// repository holds a vendor's code. An error: the kit's records could not be
/// read, and a reader that protects the vendor's code refuses (fails closed).
#[async_trait]
pub trait VendorCodeImports: Send + Sync {
    async fn import_of(
        &self,
        caller: &toolkit_security::SecurityContext,
        workspace_id: Uuid,
        repository_url: &str,
    ) -> anyhow::Result<VendorImport>;
}

/// A project's protected code, line by line, as build protection reads it
/// (#1306): the vendor's code where the project's checkouts hold the
/// vendor's revisions, else every code file of the checkouts. Asked only
/// whether a line is one of them, and whether it reads files at a path; it
/// never hands a line out.
pub trait VendorLines: Send + Sync {
    fn holds(&self, line: &str) -> bool;
    /// Whether the index reads the file at repository path `path` (a code
    /// file): a line of any other file (a document, configuration) is not
    /// in it, so its absence says nothing.
    fn covers(&self, path: &str) -> bool;
    /// Whether every file the index would read was read. An incomplete index
    /// covers no file, and an exit that leans on it says it fell back.
    fn complete(&self) -> bool {
        true
    }
}

/// The protected code of a project, for an exit that answers outside
/// Glasshouse (the Studio MCP's safe answers): contributed on the ClientHub
/// by the delivery kit, asked as the caller. `None`: there is nothing to read
/// it from (a source never synced here, a checkout that cannot be read), and
/// the exit withholds every code line instead (fails closed).
#[async_trait]
pub trait ProjectVendorLines: Send + Sync {
    async fn vendor_lines(
        &self,
        caller: &toolkit_security::SecurityContext,
        project_id: Uuid,
    ) -> Option<std::sync::Arc<dyn VendorLines>>;
}
