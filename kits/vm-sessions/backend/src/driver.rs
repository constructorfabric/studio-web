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
}

/// How long a runtime's answer on closed egress is kept before it is read
/// again. Only an answer is kept: a read that fails says `false` and is
/// retried at the next launch.
const EGRESS_TTL: Duration = Duration::from_secs(60);

pub fn user_data(
    spec: &LaunchSpec,
    settings: &Settings,
    serial: &str,
    new: bool,
) -> Result<String> {
    ensure!(
        spec.env
            .iter()
            .all(|line| !line.contains(['\r', '\n', '\0']) && line.contains('=')),
        "invalid guest environment"
    );
    if spec
        .size
        .as_ref()
        .and_then(|s| settings.sizes.get(&s.id))
        .is_some_and(|s| s.windows_image.is_some())
    {
        let config = json!({"env":spec.env,"serial":serial,"new":new,"port":spec.runtime.container_port,"backend":settings.backend_ip});
        return Ok(include_str!("../../image/windows.ps1")
            .replace("__CONFIG__", &STANDARD.encode(config.to_string())));
    }
    let mut files = vec![];
    let mut file = |name: &str, value: String| {
        files.push(json!({"path": format!("/run/studio/{name}"),"permissions":"0600","encoding":"b64","content":STANDARD.encode(format!("{value}\n"))}));
    };
    if let Some(enrollment) = spec
        .env
        .first()
        .and_then(|v| v.strip_prefix("STUDIO_POOL_KEY="))
        .filter(|_| spec.labels.contains_key("cf.studio.pool"))
    {
        file("enroll", enrollment.to_owned());
    } else {
        file("session.env", spec.env.join("\n"));
    }
    file("port", spec.runtime.container_port.to_string());
    file("backend-ip", settings.backend_ip.to_string());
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
        let settings: Settings = serde_json::from_value(raw)?;
        settings.validate()?;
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
        });
        pool::start(&driver, runtime);
        Ok(Some((name, driver)))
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
        ensure!(
            spec.local_binds.is_empty(),
            "local sources cannot be mounted in a virtual machine"
        );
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
        self.cloud.state(handle).await.ok().flatten()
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
        }
        let d = Driver {
            pool: pool::Pool::default(),
            cloud: Box::new(Shared(runtime.clone())),
            vault: Arc::new(NoStorage),
            settings: crate::fake::settings(),
            probe: client().build().unwrap(),
            egress: Default::default(),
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
    async fn an_answer_is_kept_for_a_minute() {
        let (d, runtime) = driver(Ok(true));
        assert!(d.egress_closed().await);
        *runtime.answer.lock().unwrap() = Ok(false);
        assert!(d.egress_closed().await);
        assert_eq!(runtime.reads.load(Ordering::SeqCst), 1);
        *d.egress.lock().await = Some((Instant::now() - EGRESS_TTL, true));
        assert!(!d.egress_closed().await);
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
