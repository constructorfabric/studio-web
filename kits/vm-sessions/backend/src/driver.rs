use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow, ensure};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use studio_kit_ports::session::*;
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use crate::admin::{CONFIG, Stored, Vault};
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
}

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

fn key(launch: Uuid) -> String {
    format!("studio-vm-launch-{launch}")
}

mod pool;

struct Driver {
    pool: pool::Pool,
    cloud: Box<dyn Cloud>,
    vault: Vault,
    settings: Settings,
    probe: Client,
}

struct Factory;
inventory::submit! { DriverRegistration(&Factory) }

#[async_trait]
impl DriverFactory for Factory {
    async fn configured(
        &self,
        hub: &ClientHub,
        runtime: &'static studio_kit_ports::ide::IdeRuntime,
    ) -> Result<Option<(&'static str, Arc<dyn SessionDriver>)>> {
        if !studio_kit_ports::composition::kit_on("vm-sessions") {
            return Ok(None);
        }
        let Ok(vault) = Vault::new(hub) else {
            return Ok(None);
        };
        let Some(Stored {
            settings,
            credential,
        }) = vault.read(CONFIG).await?
        else {
            return Ok(None);
        };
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
        self.vault.write(&key(launch), &record, false).await?;
        let machine = match self.cloud.create(spec, size, launch).await {
            Ok(machine) => machine,
            Err(error) => {
                let _ = self.vault.remove(&key(launch)).await;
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
            self.vault.remove(&key(id)).await?;
        }
        Ok(())
    }
    async fn list_adoptable(&self) -> Result<Vec<AdoptedSession>> {
        let mut sessions = Vec::new();
        for m in self.cloud.list().await? {
            let Some(r): Option<Record> = self.vault.read(&key(m.launch)).await? else {
                continue;
            };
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
