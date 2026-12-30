use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow, ensure};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use studio_kit_ports::session::*;
use uuid::Uuid;

use crate::settings::{Provider, Settings, Size};

pub const READY: &str = "/__studio_session_ready__";

pub fn client() -> reqwest::ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
}

pub async fn response(request: reqwest::RequestBuilder) -> Result<Option<Value>> {
    let reply = request
        .send()
        .await
        .map_err(|_| anyhow!("provider unavailable"))?;
    let status = reply.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        let message = reply.text().await.unwrap_or_default().to_ascii_lowercase();
        if status == StatusCode::TOO_MANY_REQUESTS
            || message.contains("quota")
            || message.contains("no valid host")
        {
            return Err(NoCapacity {
                detail: "provider quota or placement limit reached".into(),
            }
            .into());
        }
        anyhow::bail!("provider returned HTTP {status}");
    }
    let body = reply.bytes().await?;
    Ok(Some(if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)?
    }))
}

pub struct Machine {
    pub handle: String,
    pub host: String,
    pub launch: Uuid,
    pub live: bool,
}

#[async_trait]
pub trait Cloud: Send + Sync {
    async fn available(&self) -> Result<bool>;
    async fn create(&self, spec: &LaunchSpec, size: &Size, launch: Uuid) -> Result<Machine>;
    async fn attach(&self, machine: &Machine, spec: &LaunchSpec) -> Result<(String, bool)>;
    async fn list(&self) -> Result<Vec<Machine>>;
    async fn state(&self, handle: &str) -> Result<Option<LaunchStage>>;
    async fn delete(&self, handle: &str) -> Result<()>;
    /// Whether the runtime's own rules confine a session's egress to the
    /// installation's allow-list ([`crate::egress`]). A runtime that cannot
    /// tell says `false`.
    async fn egress_closed(&self) -> Result<bool> {
        Ok(false)
    }
    /// Bring what the runtime keeps for sessions in line with the settings
    /// the driver was just built from (the Studio-managed security group,
    /// [`crate::security_group`]); `port` is the IDE runtime's. Launches do
    /// it again, so a failure here only waits for the next one.
    async fn prepare(&self, _port: u16) -> Result<()> {
        Ok(())
    }
    /// The image the server behind `handle` boots from, where the runtime
    /// boots from one: what it was created with, not what a launch would
    /// pick now (the image choice or a finished sync may have moved since).
    /// `None` for a runtime whose start the default wait covers.
    async fn booted_image(&self, _handle: &str) -> Result<Option<String>> {
        Ok(None)
    }
    /// What a boot volume copies from `image`, GiB ([`crate::boot::image_gib`]).
    async fn image_gib(&self, _image: &str) -> Result<Option<u64>> {
        Ok(None)
    }
    /// [`Self::state`] for the portal's loader, finer where the runtime can
    /// tell more (the guest already listening on the session `port`: the IDE
    /// is starting).
    async fn launch_stage(&self, handle: &str, _port: u16) -> Result<Option<LaunchStage>> {
        self.state(handle).await
    }
}

/// How long a runtime's answer on closed egress is kept before it is read
/// again. Only an answer is kept: a read that fails says `false` and is
/// retried at the next launch.
const EGRESS_TTL: Duration = Duration::from_secs(60);

/// The session's environment as a guest must read it, the one place its
/// Studio URLs are moved. The backend writes them as a container in the
/// cluster reaches Studio: `STUDIO_GATEWAY_URL`, and every value it derived
/// from that base (the model proxy's `ANTHROPIC_BASE_URL` and
/// `OPENAI_BASE_URL`, and any other a kit adds under the gateway). A VM on a
/// cloud network cannot resolve that name, so with the settings'
/// `gateway_url` every occurrence of the base, in any value, becomes that
/// URL. Without one, or without a gateway in the environment, nothing moves.
pub fn guest_env(env: &[String], gateway: Option<&str>) -> Vec<String> {
    let from = env
        .iter()
        .find_map(|line| line.strip_prefix("STUDIO_GATEWAY_URL="))
        .map(|url| url.trim_end_matches('/'))
        .filter(|url| !url.is_empty());
    let (Some(from), Some(to)) = (from, gateway) else {
        return env.to_vec();
    };
    env.iter()
        .map(|line| match line.split_once('=') {
            Some((name, value)) => format!("{name}={}", rebase(value, from, to)),
            None => line.clone(),
        })
        .collect()
}

/// `value` with each `from` that ends where a URL's authority or path segment
/// may end (`/`, a quote, the end) replaced by `to`; `http://a-backend/cf`
/// leaves `http://a-backend/cfx` and `http://a-backend/cf.x` alone.
fn rebase(value: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find(from) {
        let after = &rest[at + from.len()..];
        let ends = after.chars().next().is_none_or(|c| {
            !(c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':' | '@' | '%'))
        });
        out.push_str(&rest[..at]);
        out.push_str(if ends { to } else { from });
        rest = after;
    }
    out.push_str(rest);
    out
}

pub fn user_data(
    spec: &LaunchSpec,
    settings: &Settings,
    serial: &str,
    new: bool,
) -> Result<String> {
    let gateway = settings
        .gateway_url
        .as_deref()
        .map(|url| url.trim_end_matches('/'));
    let env = guest_env(&spec.env, gateway);
    ensure!(
        env.iter()
            .all(|line| !line.contains(['\r', '\n', '\0']) && line.contains('=')),
        "invalid guest environment"
    );
    if spec
        .size
        .as_ref()
        .and_then(|s| settings.sizes.get(&s.id))
        .is_some_and(|s| s.windows_image.is_some())
    {
        let config = json!({"env":env,"serial":serial,"new":new,"port":spec.runtime.container_port,"backend":settings.backend()?,"backend_source":settings.backend_source()?});
        return Ok(include_str!("../../image/windows.ps1")
            .replace("__CONFIG__", &STANDARD.encode(config.to_string())));
    }
    let mut files = vec![];
    let mut file = |name: &str, value: String| {
        files.push(json!({"path": format!("/run/studio/{name}"),"permissions":"0600","encoding":"b64","content":STANDARD.encode(format!("{value}\n"))}));
    };
    if let Some(enrollment) = env
        .first()
        .and_then(|v| v.strip_prefix("STUDIO_POOL_KEY="))
        .filter(|_| spec.labels.contains_key("cf.studio.pool"))
    {
        file("enroll", enrollment.to_owned());
    } else {
        file("session.env", env.join("\n"));
    }
    file("port", spec.runtime.container_port.to_string());
    file("backend-ip", settings.backend()?.to_string());
    // The network the IDE's port admits where it is wider than the backend's
    // address (`backend_cidr`); a guest image without it admits the address.
    if let Some(cidr) = &settings.backend_cidr {
        file("backend-cidr", cidr.clone());
    }
    if let Some(allow) = &settings.egress_allow {
        file("egress", crate::egress::guest_lines(allow));
    }
    file("workspace-serial", serial.into());
    if new {
        file("new-volume", "1".into());
    }
    Ok(format!("#cloud-config\n{}", json!({"write_files": files})))
}

#[derive(Serialize, Deserialize)]
struct Record {
    launch_id: Uuid,
    size: Option<SessionSize>,
    workspace_id: Uuid,
    tenant_id: Uuid,
    owner: String,
    limit_org: Option<Uuid>,
    ide: String,
    port: u16,
    created: u64,
    session_token: String,
    control_token: String,
}

mod pool;

struct Driver {
    pool: pool::Pool,
    cloud: Box<dyn Cloud>,
    vault: Arc<dyn DriverStorage>,
    settings: Settings,
    probe: Client,
    egress: tokio::sync::Mutex<Option<(Instant, bool)>>,
    /// [`Cloud::image_gib`] of each image a session booted, once read: an
    /// image in Glance does not change size.
    boot_gib: tokio::sync::Mutex<std::collections::HashMap<String, u64>>,
    /// The IDE runtime's session port.
    port: u16,
}

struct Factory;
inventory::submit! { DriverRegistration(&Factory,"vm-sessions") }

#[async_trait]
impl DriverFactory for Factory {
    async fn configured(
        &self,
        vault: Arc<dyn DriverStorage>,
        config: Option<DriverConfig>,
        runtime: &'static studio_kit_ports::ide::IdeRuntime,
    ) -> Result<Option<(&'static str, Arc<dyn SessionDriver>)>> {
        let Some((raw, credential)) = config else {
            return Ok(None);
        };
        let mut settings: Settings = serde_json::from_value(raw)?;
        settings.validate()?;
        // The guest image of this release, synced into the cloud where the
        // settings leave it to Studio (crate::image_sync); before the launch
        // check, so a cloud still waiting for its image gets it.
        // The settings store keeps its pin across restarts.
        crate::image_sync::installation().attach(vault.clone());
        crate::image_sync::installation().configure(&settings, credential.as_ref());
        // Every value Studio derives must be resolved before the driver is
        // built; until then only VM launches are refused, with what is missing.
        settings.launchable()?;
        // Unset, the gateway URL defaults to the chart's session API Service
        // for VMs (backend.sessionApi.vmService), where it has an address.
        if settings.gateway_url.is_none() {
            settings.gateway_url = crate::gateway::default_url().await;
        }
        let (name, cloud): (_, Box<dyn Cloud>) = match &settings.provider {
            Provider::KubeVirt { .. } => (
                "kubevirt",
                Box::new(crate::kubevirt::Cluster::new(settings.clone())?),
            ),
            Provider::OpenStack { .. } => (
                "openstack",
                Box::new(crate::openstack::CloudApi::new(
                    settings.clone(),
                    credential.ok_or_else(|| anyhow!("missing application credential"))?,
                )?),
            ),
        };
        let driver = Arc::new(Driver {
            pool: pool::Pool::default(),
            cloud,
            vault,
            settings,
            probe: client().timeout(Duration::from_secs(2)).build()?,
            egress: Default::default(),
            boot_gib: Default::default(),
            port: runtime.container_port,
        });
        pool::start(&driver, runtime);
        let prepared = driver.clone();
        let port = runtime.container_port;
        tokio::spawn(async move {
            let _ = prepared.cloud.prepare(port).await;
        });
        Ok(Some((name, driver)))
    }
}

impl Driver {
    /// A launch, `closed` where the edition guarantees closed session egress:
    /// there a guest without a way to Studio inside its egress is never
    /// started ([`Settings::guest_gateway`]), whatever the runtime's rules.
    async fn launch_with(&self, spec: &LaunchSpec, closed: bool) -> Result<LaunchedSession> {
        ensure!(
            spec.local_binds.is_empty(),
            "local sources cannot be mounted in a virtual machine"
        );
        self.settings.guest_gateway(closed)?;
        let label = |name: &str| {
            spec.labels
                .get(name)
                .ok_or_else(|| anyhow!("missing session identity"))
        };
        let launch = label("cf.studio.launch_id")?.parse()?;
        let limit_org = spec
            .labels
            .get("cf.studio.limit_org")
            .map(|s| s.parse())
            .transpose()?;
        let size_id = spec
            .labels
            .get("cf.studio.size")
            .unwrap_or(&self.settings.default_size);
        let size = self.settings.allowed_size(size_id, limit_org)?;
        let env = |name: &str| {
            spec.env
                .iter()
                .filter_map(|s| s.split_once('='))
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_owned())
        };
        let record = Record {
            launch_id: launch,
            size: spec.size.clone(),
            workspace_id: label("cf.studio.workspace_id")?.parse()?,
            tenant_id: label("cf.studio.tenant_id")?.parse()?,
            owner: label("cf.studio.owner")?.clone(),
            limit_org,
            ide: spec.runtime.id.into(),
            port: spec.runtime.container_port,
            created: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_secs(),
            session_token: env("STUDIO_SESSION_TOKEN")
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("gate authentication required"))?,
            control_token: spec
                .runtime
                .adopt_token_envs
                .iter()
                .find_map(|k| env(k))
                .unwrap_or_default(),
        };
        if let Some(guest) = self.pool.take(size_id).await {
            return self.claim(guest, spec, &record).await;
        }
        self.vault
            .create(launch, serde_json::to_vec(&record)?)
            .await?;
        let machine = match self.cloud.create(spec, size, launch).await {
            Ok(machine) => machine,
            Err(error) => {
                let _ = self.vault.remove(launch).await;
                return Err(error);
            }
        };
        Ok(LaunchedSession {
            handle: machine.handle,
            address: SessionAddress::Service {
                host: machine.host,
                port: record.port,
            },
        })
    }
}

#[async_trait]
impl SessionDriver for Driver {
    fn sizes(&self, org: Option<Uuid>) -> Vec<SessionSize> {
        self.settings
            .sizes
            .iter()
            .filter(|(id, _)| self.settings.allowed_size(id, org).is_ok())
            .map(|(id, s)| SessionSize {
                id: id.clone(),
                vcpus: s.vcpus,
                memory_gib: s.memory_gib,
                gpus: s.gpus,
                default: id == &self.settings.default_size,
                held: vec![],
                runtime: None,
            })
            .collect()
    }
    fn per_person(&self) -> bool {
        true
    }
    async fn image_present(&self) -> bool {
        self.cloud.available().await.unwrap_or(false)
    }
    /// The runtime's rules, read at most once a minute: the session security
    /// group on OpenStack, the namespace's policy on KubeVirt. A read that
    /// fails is `false`, so the launch is refused rather than let out.
    async fn egress_closed(&self) -> bool {
        let mut kept = self.egress.lock().await;
        if let Some((at, closed)) = *kept
            && at.elapsed() < EGRESS_TTL
        {
            return closed;
        }
        match self.cloud.egress_closed().await {
            Ok(closed) => {
                *kept = Some((Instant::now(), closed));
                closed
            }
            Err(_) => {
                *kept = None;
                false
            }
        }
    }
    async fn refresh_image(&self) -> Result<()> {
        Ok(())
    }
    async fn launch(&self, spec: &LaunchSpec) -> Result<LaunchedSession> {
        self.launch_with(
            spec,
            studio_kit_ports::composition::guaranteed(EGRESS_CLOSED_GUARANTEE),
        )
        .await
    }
    async fn is_running(&self, handle: &str) -> bool {
        !matches!(self.cloud.state(handle).await, Ok(None))
    }
    async fn is_reachable(&self, address: &SessionAddress) -> bool {
        let SessionAddress::Service { .. } = address else {
            return false;
        };
        self.probe
            .get(format!("http://{}{READY}", address.dial_target("")))
            .send()
            .await
            .is_ok_and(|r| r.status() == StatusCode::NO_CONTENT)
    }
    async fn destroy(&self, handle: &str) -> Result<()> {
        let launch = self
            .cloud
            .list()
            .await?
            .into_iter()
            .find(|m| m.handle == handle)
            .map(|m| m.launch);
        self.cloud.delete(handle).await?;
        if let Some(id) = launch {
            self.vault.remove(id).await?;
        }
        Ok(())
    }
    async fn list_adoptable(&self) -> Result<Vec<AdoptedSession>> {
        let mut sessions = Vec::new();
        for m in self.cloud.list().await? {
            let Some(data) = self.vault.launch(m.launch).await? else {
                continue;
            };
            let r: Record = serde_json::from_slice(&data)?;
            sessions.push(AdoptedSession {
                size: r.size,
                workspace_id: r.workspace_id,
                tenant_id: r.tenant_id,
                handle: m.handle,
                address: SessionAddress::Service {
                    host: m.host,
                    port: r.port,
                },
                running: m.live,
                created_at_epoch_secs: r.created,
                launch_id: Some(r.launch_id),
                session_token: r.session_token,
                control_token: r.control_token,
                ide: Some(r.ide),
                owner: Some(r.owner),
                limit_org: r.limit_org,
                sources: vec![],
            });
        }
        Ok(sessions)
    }
    async fn launch_stage(&self, handle: &str) -> Option<LaunchStage> {
        self.cloud
            .launch_stage(handle, self.port)
            .await
            .ok()
            .flatten()
    }
    /// A server boots from a volume Cinder makes from the guest image: the
    /// wait grows with the image the session actually boots
    /// ([`crate::boot::Timing`]), so a slow copy is a slow start, not a
    /// failed one.
    async fn start_wait(&self, handle: &str) -> Option<StartWait> {
        let image = self.cloud.booted_image(handle).await.ok().flatten()?;
        let gib = {
            let mut kept = self.boot_gib.lock().await;
            match kept.get(&image) {
                Some(gib) => *gib,
                None => {
                    let gib = self.cloud.image_gib(&image).await.ok().flatten()?;
                    kept.insert(image, gib);
                    gib
                }
            }
        };
        Some(StartWait {
            within: crate::boot::Timing::REAL.within(gib),
            why: format!("boot volume from a {gib} GiB image"),
        })
    }
    async fn launch_fault(&self, handle: &str) -> Option<String> {
        self.cloud
            .state(handle)
            .await
            .err()?
            .downcast_ref::<NoCapacity>()
            .map(|_| "No room for a session of this size".into())
    }
}

#[cfg(test)]
mod egress_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A runtime whose answer on closed egress the test sets: an answer, or a
    /// read that fails. It counts the reads.
    struct Runtime {
        answer: std::sync::Mutex<Result<bool, ()>>,
        reads: AtomicUsize,
    }

    #[async_trait]
    impl Cloud for Runtime {
        async fn available(&self) -> Result<bool> {
            Ok(true)
        }
        async fn create(&self, _: &LaunchSpec, _: &Size, _: Uuid) -> Result<Machine> {
            anyhow::bail!("not used")
        }
        async fn attach(&self, _: &Machine, _: &LaunchSpec) -> Result<(String, bool)> {
            anyhow::bail!("not used")
        }
        async fn list(&self) -> Result<Vec<Machine>> {
            Ok(vec![])
        }
        async fn state(&self, _: &str) -> Result<Option<LaunchStage>> {
            Ok(None)
        }
        async fn delete(&self, _: &str) -> Result<()> {
            Ok(())
        }
        async fn egress_closed(&self) -> Result<bool> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            (*self.answer.lock().unwrap()).map_err(|()| anyhow!("provider unavailable"))
        }
    }

    struct NoStorage;
    #[async_trait]
    impl DriverStorage for NoStorage {
        async fn settings(&self) -> Result<Option<Value>> {
            Ok(None)
        }
        async fn launch(&self, _: Uuid) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        async fn create(&self, _: Uuid, _: Vec<u8>) -> Result<()> {
            Ok(())
        }
        async fn remove(&self, _: Uuid) -> Result<()> {
            Ok(())
        }
    }

    fn driver(answer: Result<bool, ()>) -> (Driver, Arc<Runtime>) {
        let runtime = Arc::new(Runtime {
            answer: std::sync::Mutex::new(answer),
            reads: AtomicUsize::new(0),
        });
        struct Shared(Arc<Runtime>);
        #[async_trait]
        impl Cloud for Shared {
            async fn available(&self) -> Result<bool> {
                self.0.available().await
            }
            async fn create(&self, s: &LaunchSpec, z: &Size, l: Uuid) -> Result<Machine> {
                self.0.create(s, z, l).await
            }
            async fn attach(&self, m: &Machine, s: &LaunchSpec) -> Result<(String, bool)> {
                self.0.attach(m, s).await
            }
            async fn list(&self) -> Result<Vec<Machine>> {
                self.0.list().await
            }
            async fn state(&self, h: &str) -> Result<Option<LaunchStage>> {
                self.0.state(h).await
            }
            async fn delete(&self, h: &str) -> Result<()> {
                self.0.delete(h).await
            }
            async fn egress_closed(&self) -> Result<bool> {
                self.0.egress_closed().await
            }
            async fn booted_image(&self, handle: &str) -> Result<Option<String>> {
                // A server started before the image choice moved boots the
                // image it was created with.
                Ok(Some(
                    if handle.starts_with("old") {
                        "small"
                    } else {
                        "guest"
                    }
                    .into(),
                ))
            }
            async fn image_gib(&self, image: &str) -> Result<Option<u64>> {
                Ok(Some(if image == "small" { 2 } else { 16 }))
            }
        }
        let d = Driver {
            pool: pool::Pool::default(),
            cloud: Box::new(Shared(runtime.clone())),
            vault: Arc::new(NoStorage),
            settings: crate::fake::settings(),
            probe: client().build().unwrap(),
            egress: Default::default(),
            boot_gib: Default::default(),
            port: 3003,
        };
        (d, runtime)
    }

    #[tokio::test]
    async fn a_failed_read_is_open_and_read_again() {
        let (d, runtime) = driver(Err(()));
        assert!(!d.egress_closed().await);
        assert!(!d.egress_closed().await);
        assert_eq!(runtime.reads.load(Ordering::SeqCst), 2);
        *runtime.answer.lock().unwrap() = Ok(true);
        assert!(d.egress_closed().await);
    }

    #[tokio::test]
    async fn a_vm_session_waits_for_a_boot_from_its_image() {
        let (d, _) = driver(Ok(true));
        let wait = d.start_wait("server:port").await.unwrap();
        // The 16 GiB guest image: 5 minutes and 8 more.
        assert_eq!(wait.within, Duration::from_secs(13 * 60));
        assert_eq!(wait.why, "boot volume from a 16 GiB image");
        assert_eq!(d.boot_gib.lock().await.get("guest"), Some(&16));
        // Another session's server booted another image: its own size.
        let old = d.start_wait("old-server:port").await.unwrap();
        assert_eq!(old.why, "boot volume from a 2 GiB image");
        assert_eq!(old.within, crate::boot::Timing::REAL.within(2));
    }

    #[tokio::test]
    async fn an_answer_is_kept_for_a_minute() {
        let (d, runtime) = driver(Ok(true));
        assert!(d.egress_closed().await);
        *runtime.answer.lock().unwrap() = Ok(false);
        assert!(d.egress_closed().await);
        assert_eq!(runtime.reads.load(Ordering::SeqCst), 1);
        *d.egress.lock().await = Some((Instant::now() - EGRESS_TTL, true));
        assert!(!d.egress_closed().await);
    }

    /// The environment the backend writes in closed mode, as the session
    /// service and the model proxy kit build it.
    fn cluster_env() -> Vec<String> {
        [
            "STUDIO_WORKSPACE_ID=00000000-0000-0000-0000-000000000003",
            "STUDIO_SESSION_TOKEN=secret",
            "STUDIO_GATEWAY_URL=http://studio-backend:8091/cf",
            "STUDIO_LLM_AUTH=bearer",
            "ANTHROPIC_BASE_URL=http://studio-backend:8091/cf/studio-llm/v1/workspaces/w/providers/anthropic",
            "OPENAI_BASE_URL=http://studio-backend:8091/cf/studio-llm/v1/workspaces/w/providers/openai",
            r#"STUDIO_SOURCES=[{"url":"http://studio-backend:8091/cf/git/a.git"},{"url":"http://studio-backend:8091/cfx"}]"#,
            "STUDIO_ROOT_URL=https://git.example.com/a.git",
            "STUDIO_ROOT_BRANCH=main",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn every_studio_url_moves_onto_the_guest_gateway() {
        let env = cluster_env();
        let moved = guest_env(&env, Some("http://192.0.2.10:8091/cf"));
        assert_eq!(
            moved,
            [
                "STUDIO_WORKSPACE_ID=00000000-0000-0000-0000-000000000003",
                "STUDIO_SESSION_TOKEN=secret",
                "STUDIO_GATEWAY_URL=http://192.0.2.10:8091/cf",
                "STUDIO_LLM_AUTH=bearer",
                "ANTHROPIC_BASE_URL=http://192.0.2.10:8091/cf/studio-llm/v1/workspaces/w/providers/anthropic",
                "OPENAI_BASE_URL=http://192.0.2.10:8091/cf/studio-llm/v1/workspaces/w/providers/openai",
                // Inside a value too; a longer path that only starts alike stays.
                r#"STUDIO_SOURCES=[{"url":"http://192.0.2.10:8091/cf/git/a.git"},{"url":"http://studio-backend:8091/cfx"}]"#,
                "STUDIO_ROOT_URL=https://git.example.com/a.git",
                "STUDIO_ROOT_BRANCH=main",
            ]
        );
        assert!(
            moved
                .iter()
                .all(|line| !line.contains("studio-backend:8091/cf/"))
        );
        // No gateway URL, or no gateway in the environment: nothing moves.
        assert_eq!(guest_env(&env, None), env);
        let pool = vec!["STUDIO_POOL_KEY=abc".to_owned()];
        assert_eq!(guest_env(&pool, Some("http://192.0.2.10:8091/cf")), pool);
        // A trailing slash on the backend's base still matches.
        let slashed = vec![
            "STUDIO_GATEWAY_URL=http://studio-backend/cf/".to_owned(),
            "ANTHROPIC_BASE_URL=http://studio-backend/cf/studio-llm".to_owned(),
        ];
        assert_eq!(
            guest_env(&slashed, Some("https://studio.example.com/cf")),
            [
                "STUDIO_GATEWAY_URL=https://studio.example.com/cf/",
                "ANTHROPIC_BASE_URL=https://studio.example.com/cf/studio-llm",
            ]
        );
    }

    #[test]
    fn the_config_drive_carries_the_guest_gateway_env() {
        let mut settings = crate::fake::settings();
        settings.gateway_url = Some("http://192.0.2.10:8091/cf/".into());
        let mut spec = crate::fake::launch();
        spec.env = cluster_env();
        let data = user_data(&spec, &settings, "workspace", false).unwrap();
        let doc: Value = serde_json::from_str(data.trim_start_matches("#cloud-config\n")).unwrap();
        let file = doc["write_files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == "/run/studio/session.env")
            .unwrap();
        let text =
            String::from_utf8(STANDARD.decode(file["content"].as_str().unwrap()).unwrap()).unwrap();
        assert!(text.contains("STUDIO_GATEWAY_URL=http://192.0.2.10:8091/cf\n"));
        assert!(text.contains("OPENAI_BASE_URL=http://192.0.2.10:8091/cf/studio-llm/"));
        assert!(!text.contains("studio-backend:8091/cf/studio-llm"));
    }

    #[tokio::test]
    async fn closed_egress_refuses_a_launch_without_a_guest_gateway() {
        let (mut d, _) = driver(Ok(true));
        let spec = crate::fake::launch();
        let refused = d.launch_with(&spec, true).await.err().unwrap().to_string();
        assert!(refused.contains("gateway URL"), "{refused}");
        d.settings.gateway_url = Some("http://192.0.2.10:8091/cf".into());
        let refused = d.launch_with(&spec, true).await.err().unwrap().to_string();
        assert!(refused.contains("outside the session egress"), "{refused}");
        // Inside the egress (the backend's address) the launch goes on, to
        // the next check: this spec names no launch.
        d.settings.gateway_url = Some("http://10.0.0.1:8091/cf".into());
        let next = d.launch_with(&spec, true).await.err().unwrap().to_string();
        assert!(next.contains("missing session identity"), "{next}");
        // Without the guarantee a missing gateway URL is no refusal.
        d.settings.gateway_url = None;
        let next = d.launch_with(&spec, false).await.err().unwrap().to_string();
        assert!(next.contains("missing session identity"), "{next}");
    }

    #[test]
    fn the_guest_gets_the_list_only_where_egress_is_closed() {
        let mut settings = crate::fake::settings();
        let spec = crate::fake::launch();
        let files = |settings: &Settings| -> Vec<Value> {
            let data = user_data(&spec, settings, "workspace", false).unwrap();
            let doc: Value =
                serde_json::from_str(data.trim_start_matches("#cloud-config\n")).unwrap();
            doc["write_files"].as_array().unwrap().clone()
        };
        assert!(
            files(&settings)
                .iter()
                .all(|f| f["path"] != "/run/studio/egress")
        );
        settings.egress_allow = Some(
            serde_json::from_value(json!([{"cidr":"192.0.2.0/24","ports":[443,8443]}])).unwrap(),
        );
        let egress = files(&settings)
            .into_iter()
            .find(|f| f["path"] == "/run/studio/egress")
            .unwrap();
        assert_eq!(
            STANDARD
                .decode(egress["content"].as_str().unwrap())
                .unwrap(),
            b"tcp 192.0.2.0/24 443,8443\n"
        );
        // An empty list still closes the guest: only the backend is reached.
        settings.egress_allow = Some(vec![]);
        assert!(
            files(&settings)
                .iter()
                .any(|f| f["path"] == "/run/studio/egress")
        );
    }
}
