//! Session driver abstraction (ADR-0003).
//!
//! [`SessionService`](super::service::SessionService) owns everything that is
//! independent of *how* a session container runs — validation, the workspace
//! manifest, the in-memory registry, tenant isolation, credstore-resolved
//! tokens, the reaper. A [`SessionDriver`] owns the one thing that is not:
//! launching, probing, destroying, and re-adopting the actual runtime.
//!
//! The Docker driver ([`super::docker::DockerDriver`]) is the MVP: one
//! container per workspace on the local daemon, published on a loopback port.
//! The Kubernetes driver is its successor: one Pod+Service per session behind
//! the backend's authenticated proxy. Both satisfy this trait, so the REST
//! surface and the portal flow do not change with the backend.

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
    /// The IDE image (`config.image`).
    pub image: String,
    /// The IDE the session runs (ADR-0080): the port its gate holds in the
    /// container and the container's name come from it, and its id is on the
    /// session as the [`crate::ide_runtime::LABEL`] label.
    pub runtime: &'static crate::ide_runtime::IdeRuntime,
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
    /// names ([`adopted_control_token`]); empty when the bridge was off for
    /// this session, or when the driver cannot read it back. Without it an
    /// adopted session keeps running but the backend can no longer issue
    /// control calls to its IDE.
    pub control_token: String,
    /// The [`crate::ide_runtime::LABEL`] label as the runtime has it: `None`
    /// for a session launched before the label existed.
    pub ide: Option<String>,
    /// The `cf.studio.owner` label: the person a one-person session is for
    /// (ADR-0080 §7); `None` for a shared one.
    pub owner: Option<String>,
    /// The `cf.studio.limit_org` label: the organization whose limits count
    /// this session (ADR-0085), set only when a unit was held for it.
    pub limit_org: Option<Uuid>,
    /// Human-readable source summaries, rebuilt from the session's env by
    /// [`adopted_sources`].
    pub sources: Vec<String>,
}

/// The control token a session was launched with, read back from the env its
/// runtime names, first found wins (ADR-0080 §4: a session started before the
/// switch to v2 keeps its bridge). Empty for a runtime this build no longer
/// has: nothing here could speak to it.
pub fn adopted_control_token<'a>(
    ide_label: Option<&str>,
    env_value: impl Fn(&str) -> Option<&'a str>,
) -> String {
    crate::ide_runtime::of_label(ide_label)
        .and_then(|runtime| {
            runtime
                .adopt_token_envs
                .iter()
                .find_map(|name| env_value(name).filter(|v| !v.is_empty()))
        })
        .unwrap_or_default()
        .to_string()
}

/// Rebuild a session's source summaries from the env it was launched with.
///
/// The launch path derives these from the request; adoption has only the
/// runtime, so it reads back the same two variables the entrypoint uses.
/// `STUDIO_SOURCES` is JSON — an array of objects with a `name` — and its
/// tokens are ignored here: only names reach the summary.
///
/// Local binds are not represented. They are Docker-only, live nowhere in the
/// env, and the Kubernetes driver rejects them at launch — so on the path that
/// actually runs multi-replica this is the complete list.
pub fn adopted_sources(root_url: Option<&str>, studio_sources: Option<&str>) -> Vec<String> {
    let root = root_url
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(|_| "workspace root (git)".to_string());

    let listed = studio_sources
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            entry
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(|name| format!("{name} (git)"))
        });

    root.into_iter().chain(listed).collect()
}

/// The runtime behind [`SessionService`](super::service::SessionService).
#[async_trait]
pub trait SessionDriver: Send + Sync {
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
    /// The container runs: the workspace is prepared and the IDE boots
    /// behind the gate until the readiness probe passes.
    StartingEditor,
}

impl LaunchStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scheduling => "scheduling",
            Self::AttachingVolume => "attaching_volume",
            Self::StartingEditor => "starting_editor",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{adopted_control_token, adopted_sources};

    #[test]
    fn adoption_reads_the_token_from_the_env_the_runtime_names() {
        use crate::ide_runtime::testing;

        let env = [
            ("FAKE_V1_TOKEN", "v1-token"),
            ("STUDIO_IDE_CONTROL_TOKEN", "v2-token"),
        ];
        let lookup = |name: &str| env.iter().find(|(k, _)| *k == name).map(|(_, v)| *v);
        // No label: the session predates it and is the default runtime's,
        // whose own token env comes first.
        assert_eq!(adopted_control_token(None, lookup), "v1-token");
        assert_eq!(
            adopted_control_token(Some(testing::MINIMAL), lookup),
            "v2-token"
        );
        // A runtime this build no longer has: nothing could speak to it.
        assert_eq!(adopted_control_token(Some("emacs"), lookup), "");
        // A v2-only session of the default runtime still keeps its bridge.
        let v2_only = |name: &str| (name == "STUDIO_IDE_CONTROL_TOKEN").then_some("v2-token");
        assert_eq!(adopted_control_token(None, v2_only), "v2-token");
    }

    const TWO: &str = r#"[{"name":"docs","dir":"docs","url":"https://git/docs.git","branch":null,"token":"secret"},
                          {"name":"api","dir":"api","url":"https://git/api.git","branch":"main","token":null}]"#;

    #[test]
    fn lists_the_root_first_then_each_named_source() {
        assert_eq!(
            adopted_sources(Some("https://git/root.git"), Some(TWO)),
            ["workspace root (git)", "docs (git)", "api (git)"]
        );
    }

    #[test]
    fn each_variable_stands_on_its_own() {
        assert_eq!(
            adopted_sources(Some("https://git/root.git"), None),
            ["workspace root (git)"]
        );
        assert_eq!(
            adopted_sources(None, Some(TWO)),
            ["docs (git)", "api (git)"]
        );
        assert!(adopted_sources(None, None).is_empty());
    }

    /// A session launched with no root repository has the variable set to an
    /// empty string rather than left out, so blank must read as absent.
    #[test]
    fn treats_a_blank_root_url_as_absent() {
        assert!(adopted_sources(Some("   "), None).is_empty());
    }

    /// Adoption must never fail over a summary. Anything unreadable in
    /// `STUDIO_SOURCES` costs the names, not the session.
    #[test]
    fn survives_a_payload_it_cannot_read() {
        assert!(adopted_sources(None, Some("not json")).is_empty());
        assert!(adopted_sources(None, Some(r#"{"name":"docs"}"#)).is_empty());
        assert_eq!(
            adopted_sources(None, Some(r#"[{"dir":"docs"},{"name":"api"}]"#)),
            ["api (git)"]
        );
    }

    /// The tokens in `STUDIO_SOURCES` are read past, not carried: a summary
    /// ends up in an API response, and the env it came from does not.
    #[test]
    fn carries_no_token_into_the_summary() {
        for summary in adopted_sources(Some("https://git/root.git"), Some(TWO)) {
            assert!(!summary.contains("secret"), "{summary} leaked a token");
        }
    }
}
