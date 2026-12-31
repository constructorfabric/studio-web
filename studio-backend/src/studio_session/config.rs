use serde::Deserialize;

/// Configuration for the studio-session gear.
#[derive(Debug, Clone, Deserialize)]
pub struct StudioSessionConfig {
    /// Master switch. `false` (environments that do not allow session Pods or
    /// hosts without Docker): the gear boots, REST stays mounted, every
    /// session operation answers 503 with a clear message instead of the
    /// whole backend failing on a missing /var/run/docker.sock.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Which runtime launches sessions: `docker` (local daemon, the MVP) or
    /// `kubernetes` (one Pod+Service per session in the backend's namespace,
    /// reached through the backend's authenticated proxy). Default `docker`.
    #[serde(default = "default_driver")]
    pub driver: String,
    /// Kubernetes driver: namespace to create session Pods in. Unset = the
    /// backend's own namespace (from the mounted ServiceAccount token).
    #[serde(default)]
    pub k8s_namespace: Option<String>,
    /// Kubernetes driver: name of a `dockerconfigjson` Secret in the namespace
    /// for pulling the (private) session image. Unset = no pull secret.
    #[serde(default)]
    pub k8s_image_pull_secret: Option<String>,
    /// Keep a session's `/workspace` on a PersistentVolumeClaim instead of
    /// an ephemeral `emptyDir`. Kubernetes only — the Docker driver already
    /// mounts a host directory and is persistent by construction.
    ///
    /// Off by default, and deliberately: it turns a session's scratch space
    /// into cluster storage that outlives the session, which is a decision
    /// for whoever owns the cluster's quota, not a default. With it on, a
    /// second launch of the same workspace finds its clones already there
    /// (the entrypoint skips materialized sources), so agent worktrees and
    /// uncommitted work survive both a relaunch and the reaper.
    #[serde(default)]
    pub k8s_workspace_persistent: bool,
    /// Size requested for that claim. Ignored unless
    /// [`Self::k8s_workspace_persistent`] is set.
    #[serde(default = "default_workspace_volume_size")]
    pub k8s_workspace_volume_size: String,
    /*
     * What one session Pod asks for, and what it may burst to.
     *
     * Configurable rather than fixed because these four numbers are the unit
     * a namespace quota is sized in — `limits.cpu` per session times the
     * people expected at once — and tuning them used to mean a code change and
     * a release. An operator who has to raise a quota should be able to lower
     * a limit instead, and compare.
     *
     * REQUESTS are what the scheduler reserves, so they are what has to fit
     * the hardware; LIMITS are the burst ceiling and what a ResourceQuota
     * counts. The defaults are what the driver used before they could be set:
     * a quarter CPU reserved, two CPUs available for the seconds when an IDE
     * is actually compiling something.
     */
    #[serde(default = "default_session_cpu_request")]
    pub k8s_session_cpu_request: String,
    #[serde(default = "default_session_cpu_limit")]
    pub k8s_session_cpu_limit: String,
    #[serde(default = "default_session_memory_request")]
    pub k8s_session_memory_request: String,
    #[serde(default = "default_session_memory_limit")]
    pub k8s_session_memory_limit: String,
    /// StorageClass for that claim; `None` leaves it to the cluster default.
    /// A class with `ReadWriteOnce` is enough — one session at a time holds
    /// a workspace.
    #[serde(default)]
    pub k8s_workspace_storage_class: Option<String>,
    /// More environment for every session container, as `NAME=value` entries
    /// separated by `;` or newlines (Kubernetes only). For what an
    /// installation tunes about its sessions without a new image: a Rust
    /// toolchain's `CARGO_HOME` / `CARGO_TARGET_DIR` on a persistent
    /// `/workspace`, `CARGO_BUILD_JOBS` matched to the CPU limit. Empty: none.
    ///
    /// It never overrides what the session sets itself, and never names a
    /// `STUDIO_*` variable: those are the session's contract with its image,
    /// and an installation that could rewrite them could hand a session
    /// another session's token or gateway.
    #[serde(default)]
    pub k8s_session_extra_env: String,
    /// The NetworkPolicy that closes session egress (#1224), in the session
    /// namespace. Where the edition guarantees `session-egress-closed`, the
    /// driver reads it before every launch and refuses the launch unless it
    /// selects session Pods, limits their egress and their ingress, and says
    /// `cf.studio/session-egress: closed`. Helm sets it in `closed` mode.
    /// Empty: the driver does not confine egress.
    #[serde(default)]
    pub k8s_session_egress_policy: Option<String>,
    /// A claim the BACKEND also mounts, shared by every workspace through a
    /// `subPath` of the workspace id. Set, it wins over the per-workspace claim
    /// above.
    ///
    /// This is what makes one checkout serve both sides: the IDE clones into
    /// `/workspace`, and artifact-ingest reads the same tree at
    /// `{workspaces_root}/{workspace_id}/{repo_dir}` — the layout that gear
    /// already looks for. Per-workspace claims cannot do that, because they are
    /// created per launch and a long-running backend Pod cannot mount a volume
    /// that did not exist when it started.
    ///
    /// The cost is [`Self::k8s_node_name`]: a `ReadWriteOnce` volume attaches to
    /// one node, so every session has to run on the backend's node. With an
    /// ReadWriteMany class that constraint disappears and this claim is all
    /// that is needed.
    #[serde(default)]
    pub k8s_workspace_shared_claim: Option<String>,
    /// The node the backend itself runs on (`spec.nodeName`, injected by the
    /// chart). Sessions are pinned here while [`Self::k8s_workspace_shared_claim`]
    /// is in use, because that is where its volume can be attached.
    ///
    /// Unset with a shared claim configured, the launch refuses rather than
    /// scheduling a Pod that would sit `Pending` on a multi-attach error — a
    /// clear error beats a session that never starts.
    #[serde(default)]
    pub k8s_node_name: Option<String>,
    /// The IDE a session runs (ADR-0080 §6): an IDE runtime's id, `theia` or
    /// `vscode`. Unset: the runtime that declares itself the default (Theia).
    /// A session keeps the IDE it started with; this picks the next launch's.
    ///
    /// A plain key for now: the deployment's composition switch (ADR-0079 §5,
    /// the kits a deployment turns on) sets it once that switch lands.
    #[serde(default)]
    pub ide: Option<String>,
    /// The session image. Empty: the chosen IDE runtime's own image (for
    /// Theia the legacy CI-published `cf-studio-theia:edge`). Kubernetes
    /// deployments inject this repository's matching immutable image; a
    /// locally-built `cf-studio-theia:latest` also works.
    #[serde(default)]
    pub image: String,
    /// Refresh the image on every launch attempt — for mutable tags like
    /// `edge`, where pull-on-missing alone would pin a stale image forever.
    /// A failed refresh falls back to the local copy (offline-friendly).
    #[serde(default = "default_always_pull")]
    pub always_pull: bool,
    /// Registry credentials for the pull, read from these env vars. The
    /// Docker API does NOT use `docker login`'s client-side credential
    /// store, so private registries (ghcr) need explicit credentials here:
    ///   export STUDIO_REGISTRY_USER=<github user>
    ///   export STUDIO_REGISTRY_TOKEN=<PAT with read:packages>
    /// Unset = anonymous pull (public images only).
    #[serde(default = "default_registry_user_env")]
    pub registry_user_env: String,
    #[serde(default = "default_registry_token_env")]
    pub registry_token_env: String,
    /// Host directory that stores per-workspace content; a subdirectory named
    /// by workspace id is bind-mounted into the container at /workspace.
    /// NB: when the backend itself runs in a container, this must be a HOST
    /// path that is also mounted into the backend at the same location.
    #[serde(default = "default_workspaces_root")]
    pub workspaces_root: String,
    /// Host interface the session port is published on. Keep loopback: the
    /// Theia PoC has no authentication of its own.
    #[serde(default = "default_bind_host")]
    pub bind_host: String,
    /// Hostname the browser uses to reach sessions (what we put in the URL).
    #[serde(default = "default_public_host")]
    pub public_host: String,
    /// Studio API gateway as reached from inside a session container. Docker
    /// uses the host gateway; Kubernetes injects the backend Service DNS.
    #[serde(default = "default_gateway_url")]
    pub gateway_url: String,
    /// Where the session API listener binds (`0.0.0.0:8091`), the only port
    /// of the backend a closed session network reaches (#1330,
    /// [`super::session_api`]). Where the edition guarantees closed session
    /// egress it lets a session's call on to the API only on the routes the
    /// core and the running kits allow, and a launch is refused while it is
    /// unset; elsewhere it forwards every call. Empty: no listener.
    #[serde(default)]
    pub session_api_bind: String,
    /// The backend's own API, as the session API listener forwards to it
    /// (`127.0.0.1:8090`, the api-gateway's port).
    #[serde(default = "default_session_api_upstream")]
    pub session_api_upstream: String,
    /// Portal origins a session lets frame it and talk to it (#324), handed
    /// to the container as `STUDIO_ALLOWED_ORIGINS`: comma-separated bare
    /// origins, which Theia validates at start. Empty = the session's own
    /// origin only, which is right wherever the portal reaches the IDE through
    /// its own domain (Kubernetes, the Vite stand proxy). The Docker driver
    /// publishes the IDE on a loopback port of its own, so a local portal has
    /// to be listed.
    #[serde(default)]
    pub allowed_origins: String,
    /// The IDE's boundary policy (#1146), handed to every session as
    /// `STUDIO_IDE_BOUNDARY`: a JSON object (`enabled`, `locked`,
    /// `shellAllow`, `protectedPaths`, `textFiles`, `terminal`, `commandMode`; see
    /// kits/ide/theia/README.md, "Glasshouse boundary"). Empty = this installation has
    /// no boundary, and the session gets `off`. The IDE only applies what it
    /// gets, so a product on Go or .NET lists its own commands here instead of
    /// rebuilding the IDE image. Helm `backend.sessions.boundary`; the
    /// Glasshouse edition's values carry its lists.
    #[serde(default)]
    pub ide_boundary: String,
    /// Git addresses a session clones from that it must reach another way,
    /// as `<from> <to>` pairs separated by `;` or newlines: a source or root
    /// URL that starts with `<from>` is handed to the session with `<to>` in
    /// its place (the first pair that matches). For closed session egress
    /// (#1224): the installation Git's public address becomes its in-cluster
    /// Service, so the session needs no route out. Helm renders it from
    /// `backend.sessions.networkPolicy` in `closed` mode. Empty: none.
    #[serde(default)]
    pub git_url_rewrites: String,
    /// What a shared session acts as (`STUDIO_ACTOR_ID`): Studio's service
    /// identity, not the person who happened to launch it (ADR-0030). The same
    /// subject `studio-user` seeds as "Constructor Studio (service)".
    #[serde(
        default = "default_service_actor",
        deserialize_with = "crate::user_profile::service_subject_or_default"
    )]
    pub service_actor: String,
    /// Inclusive host port range for sessions.
    #[serde(default = "default_port_start")]
    pub port_range_start: u16,
    #[serde(default = "default_port_end")]
    pub port_range_end: u16,
    /// Stop sessions older than this (seconds), whether a browser has one
    /// open or not: the hard cap. 0 disables it.
    ///
    /// Twelve hours by default, a working day with room to spare. It used to
    /// be four, which stopped sessions people were working in and left every
    /// open tab on a token the relaunch had replaced. A session nobody has
    /// open is stopped much sooner by `idle_session_secs`.
    #[serde(default = "default_max_session_secs")]
    pub max_session_secs: u64,
    /// Stop a session no browser has had open for this long (seconds). 0
    /// disables it.
    ///
    /// The portal starts a project's session before anyone asks for the IDE —
    /// when the project or its Specs tab is opened — so the IDE is up by the
    /// time someone clicks a document. Most of those are never opened, and
    /// without this each would hold its Pod for `max_session_secs`.
    ///
    /// Two witnesses say how long a session has gone without a browser. A
    /// Kubernetes session is reached only through this backend's IDE proxy,
    /// and the chart runs one replica while sessions are on, so the proxy's
    /// record (`presence.rs`) answers for it: an open websocket or a request
    /// within this window keeps it, and nothing for the whole window stops
    /// it. Otherwise the session reports it itself (the control API's
    /// `getRuntimeStatus`, with the bridge on). A session neither can speak
    /// for (a Docker one without the bridge, or any right after this process
    /// started) is left to `max_session_secs`.
    #[serde(default = "default_idle_session_secs")]
    pub idle_session_secs: u64,
    /// How long the IDE proxy lets a spliced websocket go with no byte moving
    /// either way, or a write to one side stay blocked, before it closes both
    /// sides (seconds). 0 never closes one.
    ///
    /// Theia's socket.io pings every 30 s, so a healthy socket is never quiet
    /// for long. A browser that stopped reading used to leave its pair open
    /// for good: the session side's FIN queued behind megabytes nobody read.
    #[serde(default = "default_ide_proxy_ws_idle_secs")]
    pub ide_proxy_ws_idle_secs: u64,
    /// How long a listing of the runtime's sessions is reused before the next
    /// read asks the driver again.
    ///
    /// The runtime — the Docker daemon or the Kubernetes API — is what knows
    /// which sessions exist; this process only caches the answer. Longer means
    /// fewer calls and a staler view; 0 asks on every read, which the IDE proxy
    /// makes expensive. Sessions change on the order of minutes, so seconds of
    /// staleness cost nothing a reload does not fix.
    #[serde(default = "default_registry_ttl_secs")]
    pub registry_ttl_secs: u64,
    /// STUDIO_GIT_MODE passed to the container: disabled | commit | push.
    #[serde(default = "default_git_mode")]
    pub git_mode: String,
    /// Unused since ADR-0030: the agents reach their providers through
    /// studio-llm-proxy on the caller's token. Kept only for `agent_env`,
    /// which is dead code (ADR-0039 follow-up: remove both).
    #[serde(default = "default_agent_secrets")]
    pub agent_secrets: Vec<AgentSecret>,
    /// Run an Orca runtime (github.com/stablyai/orca) inside each session, so
    /// the IDE's Agents panel has something to drive.
    ///
    /// Off by default, and deliberately: the runtime is only present in images
    /// built with the Orca layer, and a session without it degrades to "not
    /// reachable" in the panel rather than failing to start. Orca runs the
    /// same `codex` / `claude` CLIs, which reach their providers through
    /// studio-llm-proxy.
    #[serde(default)]
    pub orca_enabled: bool,
    /// Port the in-container Orca runtime binds. Container-local and never
    /// published: the only client is the IDE's own backend in the same
    /// container.
    #[serde(default = "default_orca_port")]
    pub orca_port: u16,

    /// Enable the IDE's backend-control bridge (ADR-0022): mint a per-session
    /// S2S control token, inject it into the container in the env the IDE
    /// runtime names (its `control.token_env`), and let the bridge gear
    /// discover the session's internal control endpoint. Default off; the
    /// IDE must also serve the control API for calls to succeed. Still read
    /// under its name before ADR-0080, `theia_control_enabled`.
    #[serde(default, alias = "theia_control_enabled")]
    pub ide_control_enabled: bool,

    /// Host studio-backend uses to DIAL a Loopback session — both the
    /// readiness probe that moves it from `starting` to `running` and the
    /// control API (Docker MVP), which share the session's port.
    ///
    /// Default `127.0.0.1` (backend on the host); set to
    /// `host.docker.internal` when the backend itself runs in a container,
    /// where its own loopback is not the host that published the port.
    #[serde(default = "default_control_reach_host")]
    pub control_reach_host: String,

    /// Open an IDE only from Construct Browser (`device.rs`): a launch, and
    /// every request through the IDE proxy, without `Construct/<version>` in
    /// its User-Agent answers 403 `DEVICE_NOT_TRUSTED`. Off by default, and
    /// not implied by the Glasshouse edition. A demo-grade check: a
    /// User-Agent is spoofable, so this keeps honest people in the right
    /// browser and proves nothing about the device.
    #[serde(default)]
    pub require_construct_browser: bool,
    /*
     * Docker driver only, and opt-in: what a session container gets beyond
     * its workspace. Empty everywhere except an installation that asks —
     * docker-compose.glasshouse.yml, where the people in the IDE build gears
     * and run them on the host (docs/glasshouse/demo-a.md).
     *
     * Comma-separated, each item verbatim as Docker takes it:
     *   docker_extra_binds   `source:target[:mode]` (a host path or a volume name)
     *   docker_extra_env     `KEY=value` (values cannot contain a comma)
     *   docker_extra_groups  supplementary groups, names or GIDs (`group_add`)
     *   docker_extra_networks  Docker networks the session also joins (the
     *                        local Glasshouse stand: `kind`, where its Gitea is)
     *
     * A bind of /var/run/docker.sock hands every session root on the host.
     * That is the point on a single-host demo and unacceptable anywhere else.
     */
    #[serde(default)]
    pub docker_extra_binds: String,
    #[serde(default)]
    pub docker_extra_env: String,
    #[serde(default)]
    pub docker_extra_groups: String,
    #[serde(default)]
    pub docker_extra_networks: String,
}

impl Default for StudioSessionConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            driver: default_driver(),
            k8s_namespace: None,
            k8s_image_pull_secret: None,
            k8s_workspace_persistent: false,
            k8s_workspace_volume_size: default_workspace_volume_size(),
            k8s_session_cpu_request: default_session_cpu_request(),
            k8s_session_cpu_limit: default_session_cpu_limit(),
            k8s_session_memory_request: default_session_memory_request(),
            k8s_session_memory_limit: default_session_memory_limit(),
            k8s_workspace_storage_class: None,
            k8s_session_extra_env: String::new(),
            k8s_session_egress_policy: None,
            k8s_workspace_shared_claim: None,
            k8s_node_name: None,
            ide: None,
            image: String::new(),
            always_pull: default_always_pull(),
            registry_user_env: default_registry_user_env(),
            registry_token_env: default_registry_token_env(),
            workspaces_root: default_workspaces_root(),
            bind_host: default_bind_host(),
            public_host: default_public_host(),
            gateway_url: default_gateway_url(),
            session_api_bind: String::new(),
            session_api_upstream: default_session_api_upstream(),
            allowed_origins: String::new(),
            ide_boundary: String::new(),
            git_url_rewrites: String::new(),
            service_actor: default_service_actor(),
            port_range_start: default_port_start(),
            port_range_end: default_port_end(),
            max_session_secs: default_max_session_secs(),
            idle_session_secs: default_idle_session_secs(),
            ide_proxy_ws_idle_secs: default_ide_proxy_ws_idle_secs(),
            registry_ttl_secs: default_registry_ttl_secs(),
            git_mode: default_git_mode(),
            agent_secrets: default_agent_secrets(),
            orca_enabled: false,
            orca_port: default_orca_port(),
            ide_control_enabled: false,
            control_reach_host: default_control_reach_host(),
            require_construct_browser: false,
            docker_extra_binds: String::new(),
            docker_extra_env: String::new(),
            docker_extra_groups: String::new(),
            docker_extra_networks: String::new(),
        }
    }
}

/// One of the comma-separated `docker_extra_*` lists, blanks dropped.
pub(super) fn comma_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn default_enabled() -> bool {
    true
}
fn default_driver() -> String {
    "docker".into()
}
fn default_always_pull() -> bool {
    true // the default image tag (edge) is mutable
}
fn default_registry_user_env() -> String {
    "STUDIO_REGISTRY_USER".into()
}
fn default_registry_token_env() -> String {
    "STUDIO_REGISTRY_TOKEN".into()
}

impl StudioSessionConfig {
    /// The image a session of `runtime` starts from: the configured one, else
    /// the runtime's own.
    pub fn image_for(&self, runtime: &crate::ide_runtime::IdeRuntime) -> String {
        match self.image.trim() {
            "" => runtime.default_image.to_owned(),
            configured => configured.to_owned(),
        }
    }

    /// Registry credentials for the image pull, when both env vars are set.
    pub fn registry_credentials(&self) -> Option<bollard::auth::DockerCredentials> {
        let read = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let username = read(&self.registry_user_env)?;
        let password = read(&self.registry_token_env)?;
        Some(bollard::auth::DockerCredentials {
            username: Some(username),
            password: Some(password),
            ..Default::default()
        })
    }
}
fn default_workspaces_root() -> String {
    "~/.cf-studio-workspaces".into()
}
fn default_bind_host() -> String {
    "127.0.0.1".into()
}
fn default_public_host() -> String {
    "localhost".into()
}
fn default_service_actor() -> String {
    crate::user_profile::STUDIO_SERVICE_SUBJECT.to_owned()
}
fn default_gateway_url() -> String {
    "http://host.docker.internal:8090/cf".into()
}
fn default_session_api_upstream() -> String {
    "127.0.0.1:8090".into()
}
fn default_port_start() -> u16 {
    41000
}
fn default_port_end() -> u16 {
    41099
}
fn default_orca_port() -> u16 {
    6768
}
fn default_session_cpu_request() -> String {
    "250m".to_string()
}
fn default_session_cpu_limit() -> String {
    "2".to_string()
}
fn default_session_memory_request() -> String {
    "512Mi".to_string()
}
fn default_session_memory_limit() -> String {
    "2Gi".to_string()
}
fn default_max_session_secs() -> u64 {
    12 * 3600
}
fn default_idle_session_secs() -> u64 {
    15 * 60
}
fn default_ide_proxy_ws_idle_secs() -> u64 {
    120
}
fn default_registry_ttl_secs() -> u64 {
    3
}
fn default_workspace_volume_size() -> String {
    "10Gi".into()
}
fn default_git_mode() -> String {
    "disabled".into()
}
fn default_control_reach_host() -> String {
    "127.0.0.1".into()
}

/// One `environment variable <- credstore reference` binding.
#[derive(Debug, Clone, Deserialize)]
pub struct AgentSecret {
    /// Variable name as seen by the process inside the container.
    pub env: String,
    /// credstore reference holding the value.
    #[serde(rename = "ref")]
    pub secret_ref: String,
}

fn default_agent_secrets() -> Vec<AgentSecret> {
    vec![
        AgentSecret {
            env: "OPENAI_API_KEY".into(),
            secret_ref: "openai-key".into(),
        },
        AgentSecret {
            env: "ANTHROPIC_API_KEY".into(),
            secret_ref: "anthropic-key".into(),
        },
    ]
}

impl StudioSessionConfig {
    /// Expand a leading `~` against $HOME (same convention the toolkit uses
    /// for `server.home_dir`).
    pub fn workspaces_root_expanded(&self) -> String {
        if let Some(rest) = self.workspaces_root.strip_prefix("~/")
            && let Ok(home) = std::env::var("HOME")
        {
            return format!("{home}/{rest}");
        }
        self.workspaces_root.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{StudioSessionConfig, comma_list};

    /// The Docker extras are off unless configured, and an unset compose
    /// variable (`"${X:-}"` -> "") is the same as not configuring them.
    #[test]
    fn docker_extras_are_empty_unless_listed() {
        let cfg: StudioSessionConfig = serde_json::from_value(serde_json::json!({
            "docker_extra_binds": "",
            "docker_extra_env": " STUDIO_EDITION=glasshouse , GEAR_DEMO_PORT=80,",
        }))
        .unwrap();
        assert!(comma_list(&cfg.docker_extra_binds).is_empty());
        assert!(comma_list(&cfg.docker_extra_groups).is_empty());
        assert_eq!(
            comma_list(&cfg.docker_extra_env),
            ["STUDIO_EDITION=glasshouse", "GEAR_DEMO_PORT=80"]
        );
        assert_eq!(
            comma_list(
                "/var/run/docker.sock:/var/run/docker.sock,studio-glasshouse-target:/workspace/.target"
            ),
            [
                "/var/run/docker.sock:/var/run/docker.sock",
                "studio-glasshouse-target:/workspace/.target"
            ]
        );
    }

    /// The bridge switch kept its old name for the configs that spell it so
    /// (ADR-0080: the old keys are read for one release).
    #[test]
    fn the_bridge_switch_is_read_under_its_old_name_too() {
        for key in ["theia_control_enabled", "ide_control_enabled"] {
            let cfg: StudioSessionConfig =
                serde_json::from_value(serde_json::json!({ key: true })).unwrap();
            assert!(cfg.ide_control_enabled, "{key}");
        }
        assert!(!StudioSessionConfig::default().ide_control_enabled);
    }

    /// No IDE named is the default runtime's, and no image named is the
    /// runtime's own: a deployment that only names its IDE gets that IDE's
    /// image, and one that says nothing gets the default runtime's.
    #[test]
    fn the_image_is_the_configured_one_or_the_runtimes_own() {
        use crate::ide_runtime::testing;

        let cfg = StudioSessionConfig::default();
        let default = crate::ide_runtime::resolve(cfg.ide.as_deref()).unwrap();
        assert_eq!(default.id, testing::DEFAULT);
        assert_eq!(cfg.image_for(default), "example.test/fake-default:1");
        let cfg = StudioSessionConfig {
            ide: Some(testing::MINIMAL.to_owned()),
            ..StudioSessionConfig::default()
        };
        let minimal = crate::ide_runtime::resolve(cfg.ide.as_deref()).unwrap();
        assert_eq!(minimal.id, testing::MINIMAL);
        assert_eq!(cfg.image_for(minimal), "example.test/fake-minimal:1");
        let cfg: StudioSessionConfig =
            serde_json::from_value(serde_json::json!({ "image": " example.test/own:local " }))
                .unwrap();
        assert_eq!(cfg.image_for(default), "example.test/own:local");
    }

    /// The chart sizes a namespace quota from these four numbers, and shows the
    /// arithmetic in `deploy/helm/studio-web/values.yaml`:
    ///
    ///     platform baseline + (concurrent sessions + 1) x session limits
    ///
    /// A default changed here without that file changing leaves the quota
    /// describing a session size that no longer exists — and the symptom is not
    /// a wrong number in a comment, it is sessions refused with `exceeded
    /// quota` on a stand nobody has touched. So the two are pinned together.
    #[test]
    fn the_session_footprint_the_quota_was_sized_against() {
        let cfg = StudioSessionConfig::default();
        assert_eq!(cfg.k8s_session_cpu_request, "250m");
        assert_eq!(cfg.k8s_session_cpu_limit, "2");
        assert_eq!(cfg.k8s_session_memory_request, "512Mi");
        assert_eq!(cfg.k8s_session_memory_limit, "2Gi");
    }

    /// The chart sets `STUDIO_SERVICE_SUBJECT` empty by default, and expansion
    /// keeps an empty value, so an empty actor must mean the fixed subject.
    /// Passed through, it gave every shared session `STUDIO_ACTOR_ID=` and an
    /// IDE that would not start.
    #[test]
    fn a_blank_service_actor_is_the_fixed_subject() {
        let fixed = crate::user_profile::STUDIO_SERVICE_SUBJECT;
        for blank in ["", "  "] {
            let cfg: StudioSessionConfig =
                serde_json::from_value(serde_json::json!({ "service_actor": blank })).unwrap();
            assert_eq!(cfg.service_actor, fixed);
        }
        let cfg: StudioSessionConfig =
            serde_json::from_value(serde_json::json!({ "service_actor": " sa-42 " })).unwrap();
        assert_eq!(cfg.service_actor, "sa-42");
        let cfg: StudioSessionConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(cfg.service_actor, fixed);

        let account: crate::user_profile::ServiceAccount =
            serde_json::from_value(serde_json::json!({ "subject": "" })).unwrap();
        assert_eq!(account.subject, fixed);
    }
}
