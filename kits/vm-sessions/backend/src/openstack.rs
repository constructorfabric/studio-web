use std::time::Duration;

use anyhow::{Result, anyhow, ensure};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use studio_kit_ports::session::{LaunchSpec, LaunchStage, NoCapacity};
use uuid::Uuid;

use crate::driver::{Cloud, Machine, client, response, user_data};
use crate::settings::{Provider, Settings, Size};

pub struct CloudApi {
    settings: Settings,
    http: Client,
    credential: (String, String),
    #[cfg(test)]
    local: Option<String>,
}

/// A signed-in session on the cloud: the token's service catalogue and the
/// project the application credential is bound to. Shared with the
/// Studio-managed security group and the readiness checks.
pub(crate) struct Catalog<'a> {
    pub(crate) http: &'a Client,
    pub(crate) services: Value,
    pub(crate) token: reqwest::header::HeaderValue,
    /// The credential's project: its id and name.
    pub project: (Uuid, String),
}

/// Sign in with an application credential at an identity endpoint
/// (`https://<host>/v3`, with or without the version).
pub(crate) async fn sign_in<'a>(
    http: &'a Client,
    auth_url: &str,
    credential: &(String, String),
) -> Result<Catalog<'a>> {
    let root = auth_url.trim_end_matches('/').trim_end_matches("/v3");
    let result = http
        .post(format!("{root}/v3/auth/tokens"))
        .json(&json!({
            "auth":{"identity":{"methods":["application_credential"],"application_credential":{
                "id":credential.0,"secret":credential.1
            }}}
        }))
        .send()
        .await
        .map_err(|_| anyhow!("identity service unavailable"))?;
    ensure!(
        result.status().is_success(),
        "application credential rejected"
    );
    let mut token = result
        .headers()
        .get("x-subject-token")
        .ok_or_else(|| anyhow!("missing identity response"))?
        .clone();
    token.set_sensitive(true);
    let body: Value = result.json().await?;
    let project = &body["token"]["project"];
    Ok(Catalog {
        http,
        services: body["token"]["catalog"].clone(),
        token,
        project: (
            uuid(&project["id"])?,
            project["name"].as_str().unwrap_or_default().to_owned(),
        ),
    })
}

impl CloudApi {
    pub fn new(settings: Settings, credential: (String, String)) -> Result<Self> {
        Ok(Self {
            settings,
            credential,
            http: client().https_only(true).build()?,
            #[cfg(test)]
            local: None,
        })
    }
    pub(crate) async fn auth(&self) -> Result<Catalog<'_>> {
        #[cfg(test)]
        if let Some(url) = &self.local {
            return Ok(Catalog {
                http: &self.http,
                services: Value::Array(["volumev3","image","compute","network"].map(|kind|
                    json!({"type":kind,"endpoints":[{"interface":"public","url":url}]})).into()),
                token: reqwest::header::HeaderValue::from_static(""),
                project: (Uuid::nil(), String::new()),
            });
        }
        let Provider::OpenStack {
            auth_url, project, ..
        } = &self.settings.provider
        else {
            anyhow::bail!("expected cloud settings")
        };
        let catalog = sign_in(&self.http, auth_url, &self.credential).await?;
        ensure!(
            project.is_none_or(|id| catalog.project.0 == id),
            "unexpected project"
        );
        Ok(catalog)
    }
}

impl CloudApi {
    /// The guest image a launch boots and its SHA-512
    /// ([`crate::image_sync::effective_image`]): the administrator's own, or
    /// this release's as Studio synced it.
    fn guest_image(&self) -> Result<(Uuid, String)> {
        self.settings.provider.cloud()?;
        crate::image_sync::effective_image(&self.settings).ok_or_else(|| {
            anyhow!(
                "VM sessions are not ready: the guest image of this Studio release is not synced \
                 yet; it syncs in the background (vm_image_sync shows its progress)"
            )
        })
    }

    /// Whether `image` is active in Glance with `sha512` as its own hash.
    async fn verified(&self, image: Uuid, sha512: &str) -> Result<bool> {
        let info = self
            .auth()
            .await?
            .get("image", &format!("images/{image}"))
            .await?;
        Ok(info["status"] == "active"
            && info["os_hash_algo"] == "sha512"
            && info["os_hash_value"] == sha512)
    }

    /// The session server behind a handle (`<server>:<port>`), as Nova shows
    /// it; `None` once it is gone.
    async fn server(&self, handle: &str) -> Result<Option<Value>> {
        let (id, _) = handle
            .split_once(':')
            .ok_or_else(|| anyhow!("invalid handle"))?;
        Ok(self
            .auth()
            .await?
            .call("compute", Method::GET, &format!("servers/{id}"), None)
            .await?
            .map(|body| body["server"].clone()))
    }

    /// The settings the client was built with.
    pub(crate) fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The security group the settings name for sessions, `None` where Studio
    /// manages it ([`crate::security_group`]): unset, or the id of Studio's
    /// own group (the readiness check records it there), which carries
    /// Studio's name and tags. Any other group, or one Studio cannot tell
    /// is its own, is the administrator's: only checked, never changed.
    pub(crate) async fn named_group(&self, api: &Catalog<'_>) -> Option<Uuid> {
        let Provider::OpenStack {
            security_group: Some(id),
            ..
        } = &self.settings.provider
        else {
            return None;
        };
        match self.managed_group(api).await {
            Ok(Some(group)) if uuid(&group["id"]).is_ok_and(|m| m == *id) => None,
            _ => Some(*id),
        }
    }

    /// Studio's own session group, if it exists (`security_group` of
    /// Neutron's answer).
    async fn managed_group(&self, api: &Catalog<'_>) -> Result<Option<Value>> {
        let installation = crate::security_group::installation();
        crate::security_group::find(
            api,
            &crate::security_group::session_group_name(&installation),
            &crate::security_group::session_tags(&installation),
        )
        .await
    }

    /// The session group's rules as Studio wants them where it manages the
    /// group: the backend's ingress on `port` (once its address is known),
    /// the gateway, the egress list.
    pub(crate) fn managed_rules(&self, port: u16) -> Result<Vec<crate::security_group::Rule>> {
        let gateway = self
            .settings
            .gateway_url
            .as_deref()
            .filter(|_| self.settings.egress_allow.is_some())
            .map(crate::security_group::gateway_target)
            .transpose()?;
        let allow = self.settings.egress_allow.as_deref();
        match self.settings.backend_source() {
            Ok(source) => crate::security_group::session_rules(&source, port, gateway, allow),
            // The readiness probe detects the address after this group is
            // set up; until then the group admits nobody.
            Err(_) => crate::security_group::egress_rules(gateway, allow),
        }
    }

    /// Create or reconcile the Studio-managed session group; `None` where the
    /// settings name another one, which Studio never changes.
    pub(crate) async fn reconcile_group(
        &self,
        api: &Catalog<'_>,
        port: u16,
    ) -> Result<Option<crate::security_group::Outcome>> {
        if self.named_group(api).await.is_some() {
            return Ok(None);
        }
        let installation = crate::security_group::installation();
        crate::security_group::ensure(
            api,
            &crate::security_group::session_group_name(&installation),
            &crate::security_group::session_tags(&installation),
            &self.managed_rules(port)?,
        )
        .await
        .map(Some)
    }

    /// The session group as it stands (`security_group` of Neutron's answer),
    /// without changing it: the named one, or the managed one if it exists.
    pub(crate) async fn read_session_group(&self, api: &Catalog<'_>) -> Result<Option<Value>> {
        if let Some(id) = self.named_group(api).await {
            return Ok(Some(
                api.get("network", &format!("security-groups/{id}")).await?["security_group"]
                    .clone(),
            ));
        }
        self.managed_group(api).await
    }

    /// The group a session port joins, checked for this launch: a named group
    /// must already admit the backend alone (and close egress where the list
    /// is set); a managed one is reconciled first, then checked the same way.
    async fn session_group(&self, api: &Catalog<'_>, port: u16) -> Result<Uuid> {
        let named = self.named_group(api).await;
        if named.is_none() {
            self.reconcile_group(api, port).await?;
        }
        let group = match named {
            Some(id) => {
                api.get("network", &format!("security-groups/{id}")).await?["security_group"]
                    .clone()
            }
            None => self
                .managed_group(api)
                .await?
                .ok_or_else(|| anyhow!("the session security group is missing"))?,
        };
        self.check_session_rules(&group["security_group_rules"], port)?;
        match named {
            Some(id) => Ok(id),
            None => uuid(&group["id"]),
        }
    }

    /// A session group's rules as a launch needs them: the backend's ingress
    /// alone, and where the installation closes egress, egress inside the
    /// list (a group changed since the last answer stops the launch here too).
    pub(crate) fn check_session_rules(&self, rules: &Value, port: u16) -> Result<()> {
        let backend = self.settings.backend()?;
        check_group(rules, &self.settings.backend_source()?, port)?;
        if let Some(allow) = &self.settings.egress_allow {
            ensure!(
                crate::egress::group_closes(rules, backend, allow),
                "the session security group does not close egress"
            );
        }
        Ok(())
    }

    /// What a session group (`security_group` of Neutron's answer, `None`
    /// when there is none) says of closed egress: ingress the backend's
    /// alone, and every egress rule inside the installation's allow-list.
    /// The one evaluation behind [`Cloud::egress_closed`] and the readiness
    /// check `closed_egress`. An error when the backend address is unknown.
    pub(crate) fn group_egress(&self, group: Option<&Value>) -> Result<GroupEgress> {
        let Some(allow) = &self.settings.egress_allow else {
            return Ok(GroupEgress::NoList);
        };
        let backend_ip = self.settings.backend()?;
        let Some(group) = group else {
            return Ok(GroupEgress::NoGroup);
        };
        let rules = &group["security_group_rules"];
        let backend = self.settings.backend_source()?;
        let wider = rules
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["direction"] == "ingress")
            .find(|r| {
                !(r["protocol"] == "tcp"
                    && r["remote_ip_prefix"] == backend.as_str()
                    && r["remote_group_id"].is_null()
                    && r["port_range_min"] == r["port_range_max"])
            });
        if let Some(rule) = wider {
            return Ok(GroupEgress::IngressBeyondBackend(rule.clone()));
        }
        Ok(match crate::egress::open_rules(rules, backend_ip, allow) {
            None => GroupEgress::Unreadable,
            Some(open) if open.is_empty() => GroupEgress::Closed,
            Some(open) => GroupEgress::Opens(open.into_iter().cloned().collect()),
        })
    }

    #[cfg(test)]
    pub(crate) fn local(settings: Settings, url: String) -> Self {
        Self {
            settings,
            http: client().build().unwrap(),
            credential: Default::default(),
            local: Some(url),
        }
    }
}

/// What a session group says of closed egress ([`CloudApi::group_egress`]).
#[derive(Debug, PartialEq)]
pub(crate) enum GroupEgress {
    /// The settings name no allow-list: egress is not closed.
    NoList,
    /// There is no session group yet.
    NoGroup,
    /// An ingress rule admits more than the backend (the rule).
    IngressBeyondBackend(Value),
    /// The group's rules are not a list.
    Unreadable,
    /// These egress rules let out more than the list.
    Opens(Vec<Value>),
    /// Ingress the backend's alone, egress inside the list.
    Closed,
}

pub(crate) fn uuid(v: &Value) -> Result<Uuid> {
    Ok(v.as_str()
        .ok_or_else(|| anyhow!("missing provider identifier"))?
        .parse()?)
}

impl Catalog<'_> {
    /// Whether the catalogue lists a public endpoint of this service type.
    pub(crate) fn has(&self, kind: &str) -> bool {
        self.services
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["type"] == kind || (kind == "volumev3" && s["type"] == "block-storage"))
            .flat_map(|s| s["endpoints"].as_array().into_iter().flatten())
            .any(|e| e["interface"] == "public" && e["url"].is_string())
    }
    pub(crate) async fn call(
        &self,
        kind: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Option<Value>> {
        let url = self
            .services
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["type"] == kind || (kind == "volumev3" && s["type"] == "block-storage"))
            .flat_map(|s| s["endpoints"].as_array().into_iter().flatten())
            .find(|e| e["interface"] == "public")
            .and_then(|e| e["url"].as_str())
            .ok_or_else(|| anyhow!("missing {kind} endpoint"))?;
        let mut base = url.trim_end_matches('/').to_owned();
        for (service, version) in [("image", "/v2"), ("network", "/v2.0"), ("compute", "/v2.1")] {
            if service == kind && !base.contains(version) {
                base.push_str(version);
            }
        }
        let mut req = self
            .http
            .request(method, format!("{base}/{path}"))
            .header("X-Auth-Token", self.token.clone());
        if kind == "compute" {
            req = req.header("OpenStack-API-Version", compute_microversion(body.as_ref()));
        }
        if let Some(value) = body {
            req = req.json(&value);
        }
        response(req).await
    }
    pub(crate) async fn get(&self, kind: &str, path: &str) -> Result<Value> {
        self.call(kind, Method::GET, path, None)
            .await?
            .ok_or_else(|| anyhow!("missing {kind} resource"))
    }
    pub(crate) async fn post(&self, kind: &str, path: &str, body: Value) -> Result<Value> {
        self.call(kind, Method::POST, path, Some(body))
            .await?
            .ok_or_else(|| anyhow!("missing {kind} resource"))
    }
    async fn volume(
        &self,
        spec: &LaunchSpec,
        gib: u32,
        windows: bool,
        volume_type: Option<&str>,
    ) -> Result<(Uuid, bool)> {
        let name = format!(
            "studio-{}{}",
            if windows { "win-" } else { "" },
            spec.workspace_dir
        );
        let listed = self
            .get("volumev3", &format!("volumes/detail?name={name}"))
            .await?;
        let all = listed["volumes"]
            .as_array()
            .ok_or_else(|| anyhow!("invalid volume list"))?;
        // A volume is new to the guest until a session has mounted it: one
        // made by a launch whose guest never got that far (a boot that
        // failed before boot.sh ran) is still blank, and a guest formats only
        // a new volume (boot.sh: never an unrecognized filesystem). The guest
        // still formats only a disk without any signature.
        let mut mounted = false;
        let id = match all.as_slice() {
            [] => {
                let mut volume = json!({"name":name,"size":gib,"metadata":{
                    "workspace":spec.labels["cf.studio.workspace_id"],"owner":spec.labels["cf.studio.owner"]
                }});
                if let Some(kind) = volume_type {
                    volume["volume_type"] = json!(kind);
                }
                uuid(
                    &self
                        .post("volumev3", "volumes", json!({"volume":volume}))
                        .await?["volume"]["id"],
                )?
            }
            [v] => {
                ensure!(
                    v["name"] == name
                        && v["metadata"]["workspace"] == spec.labels["cf.studio.workspace_id"]
                        && v["metadata"]["owner"] == spec.labels["cf.studio.owner"],
                    "unexpected volume owner"
                );
                mounted = was_mounted(v);
                uuid(&v["id"])?
            }
            _ => anyhow::bail!("ambiguous workspace volume"),
        };
        for _ in 0..30 {
            let v = self.get("volumev3", &format!("volumes/{id}")).await?;
            match v["volume"]["status"].as_str() {
                Some("available") => return Ok((id, !mounted)),
                Some("creating" | "detaching") => tokio::time::sleep(Duration::from_secs(1)).await,
                _ => anyhow::bail!("workspace volume unavailable"),
            }
        }
        anyhow::bail!("workspace volume timed out")
    }
}

/// The workspace volume's metadata key a session sets once its guest has
/// mounted the volume (its session port answers only after the mount).
const MOUNTED: &str = "cf.studio.mounted";
/// The server metadata key naming the workspace volume a session mounts.
const WORKSPACE_VOLUME: &str = "cf.studio.workspace_volume";

/// Whether a session's guest has mounted this workspace volume.
fn was_mounted(volume: &Value) -> bool {
    volume["metadata"][MOUNTED] == "yes"
}

#[test]
fn a_volume_no_guest_has_mounted_is_still_new() {
    // Made by a launch whose guest never ran boot.sh: still blank.
    assert!(!was_mounted(
        &json!({"metadata": {"workspace": "w", "owner": "o"}})
    ));
    assert!(was_mounted(
        &json!({"metadata": {"cf.studio.mounted": "yes"}})
    ));
}

/// The root disk: a volume Nova makes from the image and deletes with the
/// server, since a flavor may have no local disk. Always boot index 0.
/// The compute microversion a request asks for: 2.61, or 2.67 where a block
/// device mapping names a volume type (`volume_type` in
/// `block_device_mapping_v2` came with 2.67; 2.61 rejects it as an unknown
/// property).
fn compute_microversion(body: Option<&Value>) -> &'static str {
    let typed = body
        .and_then(|b| b["server"]["block_device_mapping_v2"].as_array())
        .is_some_and(|mapping| mapping.iter().any(|m| m.get("volume_type").is_some()));
    if typed {
        "compute 2.67"
    } else {
        "compute 2.61"
    }
}

pub(crate) fn root_volume(image: Uuid, gib: u32, volume_type: Option<&str>) -> Value {
    let mut root = json!({"uuid":image,"source_type":"image","destination_type":"volume",
        "boot_index":0,"volume_size":gib,"delete_on_termination":true});
    if let Some(kind) = volume_type {
        root["volume_type"] = json!(kind);
    }
    root
}

/// Where a session server is on its way up, from Nova's view of it. `BUILD`
/// in `block_device_mapping` is Cinder making the boot volume from the guest
/// image (and the workspace volume attaching): with a large image, minutes.
fn stage_of(server: &Value) -> Result<Option<LaunchStage>> {
    Ok(match server["status"].as_str() {
        Some("BUILD") if server["OS-EXT-STS:task_state"] == "block_device_mapping" => {
            Some(LaunchStage::CreatingDisk)
        }
        Some("BUILD") => Some(LaunchStage::Scheduling),
        Some("ACTIVE") => Some(LaunchStage::Booting),
        Some("ERROR") => {
            return Err(NoCapacity {
                detail: "server placement failed".into(),
            }
            .into());
        }
        _ => None,
    })
}

/// Whether something accepts TCP on `ip:port` within a second.
async fn listening(ip: std::net::Ipv4Addr, port: u16) -> bool {
    tokio::time::timeout(
        Duration::from_secs(1),
        tokio::net::TcpStream::connect((ip, port)),
    )
    .await
    .is_ok_and(|connected| connected.is_ok())
}

fn volume_type(provider: &Provider) -> Option<&str> {
    match provider {
        Provider::OpenStack { volume_type, .. } => volume_type.as_deref(),
        Provider::KubeVirt { .. } => None,
    }
}

pub(crate) fn check_group(rules: &Value, source: &str, port: u16) -> Result<()> {
    let mut allowed = false;
    for rule in rules
        .as_array()
        .ok_or_else(|| anyhow!("invalid security group"))?
    {
        if rule["direction"] == "ingress" {
            ensure!(
                rule["protocol"] == "tcp"
                    && rule["port_range_min"] == port
                    && rule["port_range_max"] == port
                    && rule["remote_ip_prefix"] == source
                    && rule["remote_group_id"].is_null(),
                "session ingress must be backend only"
            );
            allowed = true;
        } else {
            let cidr = rule["remote_ip_prefix"]
                .as_str()
                .ok_or_else(|| anyhow!("unrestricted egress"))?;
            let (ip, bits) = cidr
                .split_once('/')
                .ok_or_else(|| anyhow!("invalid egress network"))?;
            let prefix: u32 = bits.parse()?;
            ensure!((1..=32).contains(&prefix), "invalid egress prefix");
            let mask = u32::MAX << (32 - prefix);
            ensure!(
                u32::from(ip.parse::<std::net::Ipv4Addr>()?) & mask != 0xa9fea9fe & mask,
                "metadata must be closed"
            );
        }
    }
    ensure!(allowed, "no session ingress");
    Ok(())
}

#[async_trait]
impl Cloud for CloudApi {
    /// The session security group, read now: ingress the backend's alone, and
    /// every egress rule inside the installation's allow-list. Without a list
    /// the installation has not closed egress, so the answer is `false`.
    async fn egress_closed(&self) -> Result<bool> {
        if self.settings.egress_allow.is_none() {
            return Ok(false);
        }
        self.settings.backend()?;
        let api = self.auth().await?;
        let group = self.read_session_group(&api).await?;
        Ok(self.group_egress(group.as_ref())? == GroupEgress::Closed)
    }
    /// On a settings change: the managed session group follows them now
    /// rather than at the next launch.
    async fn prepare(&self, port: u16) -> Result<()> {
        let api = self.auth().await?;
        self.reconcile_group(&api, port).await.map(|_| ())
    }
    async fn available(&self) -> Result<bool> {
        let Provider::OpenStack { .. } = &self.settings.provider else {
            return Ok(false);
        };
        let (image, sha512) = self.guest_image()?;
        self.verified(image, &sha512).await
    }
    async fn create(&self, spec: &LaunchSpec, size: &Size, launch: Uuid) -> Result<Machine> {
        let Provider::OpenStack {
            boot_gib,
            volume_type,
            ..
        } = &self.settings.provider
        else {
            anyhow::bail!("expected cloud settings")
        };
        let network = self.settings.provider.cloud()?.network;
        // Picked once: the image checked is the image booted.
        let (image, sha512) = self.guest_image()?;
        ensure!(
            self.verified(image, &sha512).await?,
            "image unavailable or checksum mismatch"
        );
        let api = self.auth().await?;
        let image = if let Some(id) = &size.windows_image {
            let win = api.get("image", &format!("images/{id}")).await?;
            ensure!(
                win["status"] == "active"
                    && win["os_hash_algo"] == "sha512"
                    && win["os_hash_value"].as_str() == size.windows_sha512.as_deref(),
                "Windows image verification failed"
            );
            Uuid::parse_str(id)?
        } else {
            image
        };
        let security_group = self
            .session_group(&api, spec.runtime.container_port)
            .await?;
        let pooled = spec.labels.contains_key("cf.studio.pool");
        let mut mapping = vec![root_volume(image, *boot_gib, volume_type.as_deref())];
        let mut workspace = None;
        let data = if pooled {
            user_data(spec, &self.settings, "pending", false)?
        } else {
            let (volume, new) = api
                .volume(
                    spec,
                    self.settings.workspace_gib,
                    size.windows_image.is_some(),
                    volume_type.as_deref(),
                )
                .await?;
            mapping.push(json!({"uuid":volume,"source_type":"volume","destination_type":"volume","boot_index":-1,"delete_on_termination":false}));
            workspace = Some(volume);
            user_data(spec, &self.settings, &volume.to_string()[..20], new)?
        };
        let name = format!("studio-{}", launch.simple());
        let port=api.post("network","ports",json!({"port":{"name":name,"network_id":network,"security_groups":[security_group],"port_security_enabled":true}})).await?;
        let port_id = uuid(&port["port"]["id"])?;
        let result:Result<Machine>=async {
            let fixed:std::net::Ipv4Addr=serde_json::from_value(port["port"]["fixed_ips"][0]["ip_address"].clone())?;
            ensure!(fixed.is_private(),"private session network required");
            let mut metadata=json!({"cf.studio.launch_id":launch,"cf.studio.port_id":port_id,"cf.studio.fixed_ip":fixed,"cf.studio.image":image,
                "cf.studio.workspace_id":spec.labels["cf.studio.workspace_id"],"cf.studio.owner":spec.labels["cf.studio.owner"]});
            if let Some(volume) = workspace {
                metadata[WORKSPACE_VOLUME] = json!(volume);
            }
            let server=api.post("compute","servers",json!({"server":{
                "name":name,"flavorRef":size.flavor,"networks":[{"port":port_id}],
                "config_drive":true,"user_data":STANDARD.encode(data),"tags":["cf-studio-session"],
                "metadata":metadata,
                "block_device_mapping_v2":mapping
            }})).await?;
            Ok(Machine{handle:format!("{}:{port_id}",uuid(&server["server"]["id"])?),host:fixed.to_string(),launch,live:true})
        }.await;
        if result.is_err() {
            let _ = api
                .call("network", Method::DELETE, &format!("ports/{port_id}"), None)
                .await;
        }
        result
    }
    async fn attach(&self, machine: &Machine, spec: &LaunchSpec) -> Result<(String, bool)> {
        let api = self.auth().await?;
        let (volume, new) = api
            .volume(
                spec,
                self.settings.workspace_gib,
                false,
                volume_type(&self.settings.provider),
            )
            .await?;
        let (server, _) = machine
            .handle
            .split_once(':')
            .ok_or_else(|| anyhow!("invalid server handle"))?;
        api.post(
            "compute",
            &format!("servers/{server}/os-volume_attachments"),
            json!({"volumeAttachment":{"volumeId":volume}}),
        )
        .await?;
        api.post(
            "compute",
            &format!("servers/{server}/metadata"),
            json!({"metadata":{WORKSPACE_VOLUME:volume}}),
        )
        .await?;
        Ok((volume.to_string()[..20].into(), new))
    }
    async fn list(&self) -> Result<Vec<Machine>> {
        let api = self.auth().await?;
        let list = api
            .get("compute", "servers/detail?tags=cf-studio-session")
            .await?;
        let mut machines = vec![];
        for server in list["servers"]
            .as_array()
            .ok_or_else(|| anyhow!("invalid server list"))?
        {
            let meta = &server["metadata"];
            let launch = uuid(&meta["cf.studio.launch_id"])?;
            let port = uuid(&meta["cf.studio.port_id"])?;
            let fixed: std::net::Ipv4Addr =
                serde_json::from_value(meta["cf.studio.fixed_ip"].clone())?;
            ensure!(fixed.is_private(), "invalid session address");
            let binding = api.get("network", &format!("ports/{port}")).await?;
            let binding = &binding["port"];
            let network = self.settings.provider.cloud()?.network;
            ensure!(
                binding["device_id"] == server["id"]
                    && uuid(&binding["network_id"])? == network
                    && binding["fixed_ips"][0]["ip_address"] == meta["cf.studio.fixed_ip"],
                "server port binding changed"
            );
            machines.push(Machine {
                handle: format!("{}:{port}", uuid(&server["id"])?),
                host: fixed.to_string(),
                launch,
                live: matches!(server["status"].as_str(), Some("BUILD" | "ACTIVE")),
            });
        }
        Ok(machines)
    }
    async fn state(&self, handle: &str) -> Result<Option<LaunchStage>> {
        match self.server(handle).await? {
            Some(server) => stage_of(&server),
            None => Ok(None),
        }
    }
    async fn booted_image(&self, handle: &str) -> Result<Option<String>> {
        // Recorded at creation; a server from before the record boots what a
        // launch would pick.
        let recorded = self
            .server(handle)
            .await?
            .and_then(|s| s["metadata"]["cf.studio.image"].as_str().map(str::to_owned));
        match recorded {
            Some(image) => Ok(Some(image)),
            None => Ok(Some(self.guest_image()?.0.to_string())),
        }
    }
    async fn image_gib(&self, image: &str) -> Result<Option<u64>> {
        let id: Uuid = image.parse()?;
        let info = self
            .auth()
            .await?
            .get("image", &format!("images/{id}"))
            .await?;
        Ok(Some(crate::boot::image_gib(&info)))
    }
    /// An ACTIVE server whose guest already listens on the session port is
    /// starting its IDE (the session's gate answers before the IDE does).
    async fn launch_stage(&self, handle: &str, port: u16) -> Result<Option<LaunchStage>> {
        let Some(server) = self.server(handle).await? else {
            return Ok(None);
        };
        let stage = stage_of(&server)?;
        if stage == Some(LaunchStage::Booting)
            && let Some(ip) = server["metadata"]["cf.studio.fixed_ip"]
                .as_str()
                .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
            && listening(ip, port).await
        {
            // Best effort: a mark that fails is set again by the next poll,
            // and an unmarked volume only tells the guest it may format a
            // disk that carries no filesystem signature at all.
            if let Some(volume) = server["metadata"][WORKSPACE_VOLUME].as_str()
                && let Ok(api) = self.auth().await
            {
                let _ = api
                    .post(
                        "volumev3",
                        &format!("volumes/{volume}/metadata"),
                        json!({"metadata":{MOUNTED:"yes"}}),
                    )
                    .await;
            }
            return Ok(Some(LaunchStage::StartingEditor));
        }
        Ok(stage)
    }
    async fn delete(&self, handle: &str) -> Result<()> {
        let (id, port) = handle
            .split_once(':')
            .ok_or_else(|| anyhow!("invalid handle"))?;
        let api = self.auth().await?;
        let path = format!("servers/{id}");
        api.call("compute", Method::DELETE, &path, None).await?;
        for _ in 0..60 {
            if api
                .call("compute", Method::GET, &path, None)
                .await?
                .is_none()
            {
                api.call("network", Method::DELETE, &format!("ports/{port}"), None)
                    .await?;
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        anyhow::bail!("server deletion still pending")
    }
}

#[tokio::test]
async fn a_session_server_says_its_disk_boot_and_ide_apart() {
    let stage = |s: Value| stage_of(&s).unwrap();
    assert_eq!(
        stage(json!({"status": "BUILD", "OS-EXT-STS:task_state": "block_device_mapping"})),
        Some(LaunchStage::CreatingDisk)
    );
    assert_eq!(
        stage(json!({"status": "BUILD", "OS-EXT-STS:task_state": "scheduling"})),
        Some(LaunchStage::Scheduling)
    );
    assert_eq!(
        stage(json!({"status": "ACTIVE"})),
        Some(LaunchStage::Booting)
    );
    assert_eq!(stage(json!({"status": "SHUTOFF"})), None);
    assert!(stage_of(&json!({"status": "ERROR"})).is_err());
    // The guest listening on the session port: the IDE is starting.
    let open = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = open.local_addr().unwrap().port();
    assert!(listening(std::net::Ipv4Addr::LOCALHOST, port).await);
    drop(open);
    assert!(!listening(std::net::Ipv4Addr::LOCALHOST, port).await);
}

#[test]
fn metadata_and_broad_ingress_are_rejected() {
    let mut rules = json!([{"direction":"ingress","protocol":"tcp","port_range_min":3003,"port_range_max":3003,"remote_ip_prefix":"10.0.0.1/32"}]);
    assert!(check_group(&rules, "10.0.0.1/32", 3003).is_ok());
    assert!(check_group(&rules, "10.0.0.2/32", 3003).is_err());
    rules
        .as_array_mut()
        .unwrap()
        .push(json!({"direction":"egress","remote_ip_prefix":"169.254.0.0/16"}));
    assert!(check_group(&rules, "10.0.0.1/32", 3003).is_err());
}

#[tokio::test]
async fn nova_uses_verified_image_and_releases_only_the_private_port() {
    let (local, requests, versions) = crate::fake::server_with_versions().await;
    let mut settings = crate::fake::settings();
    settings.provider = Provider::OpenStack {
        auth_url: "https://keystone.example.com".into(),
        project: Some(Uuid::from_u128(1)),
        network: Some(Uuid::from_u128(2)),
        security_group: Some(Uuid::from_u128(3)),
        image: Some(Uuid::from_u128(4)),
        sha512: Some("a".repeat(128)),
        boot_gib: 40,
        volume_type: Some("standard".into()),
    };
    let mut size = settings.sizes["standard"].clone();
    size.flavor = Some("standard".into());
    let api = CloudApi {
        settings,
        http: client().build().unwrap(),
        credential: Default::default(),
        local: Some(local),
    };
    let machine = api
        .create(&crate::fake::launch(), &size, Uuid::from_u128(6))
        .await
        .unwrap();
    assert_eq!(machine.host, "10.0.0.9");
    api.delete(&machine.handle).await.unwrap();
    let seen = requests.lock().unwrap();
    let server = &seen.iter().find(|r| r.1 == "/v2.1/servers").unwrap().2["server"];
    assert_eq!(server["networks"][0]["port"], json!(Uuid::from_u128(7)));
    // The flavor has no local disk: no imageRef, the server boots from a volume
    // Nova makes from the verified image and deletes with it.
    assert!(server.get("imageRef").is_none());
    assert_eq!(
        server["block_device_mapping_v2"],
        json!([
            {"uuid":Uuid::from_u128(4),"source_type":"image","destination_type":"volume",
             "boot_index":0,"volume_size":40,"volume_type":"standard","delete_on_termination":true},
            {"uuid":Uuid::from_u128(5),"source_type":"volume","destination_type":"volume",
             "boot_index":-1,"delete_on_termination":false}
        ])
    );
    let workspace = &seen
        .iter()
        .find(|r| r.0 == Method::POST && r.1 == "/volumes")
        .unwrap()
        .2;
    assert_eq!(workspace["volume"]["volume_type"], "standard");
    // A typed root volume needs compute 2.67; other compute calls keep 2.61.
    let versions = versions.lock().unwrap();
    let created = versions
        .iter()
        .find(|v| v.0 == Method::POST && v.1 == "/v2.1/servers")
        .unwrap();
    assert_eq!(created.2, "compute 2.67");
    assert!(
        versions
            .iter()
            .filter(|v| v.0 == Method::DELETE)
            .all(|v| v.2 == "compute 2.61")
    );
    // Reached on the port's fixed address through the backend: no floating IP.
    assert!(seen.iter().all(|r| !r.1.contains("floatingip")));
    let deleted: Vec<_> = seen
        .iter()
        .filter(|r| r.0 == Method::DELETE)
        .map(|r| r.1.clone())
        .collect();
    assert_eq!(
        deleted,
        [
            format!("/v2.1/servers/{}", Uuid::from_u128(8)),
            format!("/v2.0/ports/{}", Uuid::from_u128(7))
        ]
    );
}

#[tokio::test]
async fn cinder_creates_a_workspace_disk_and_waits_for_available() {
    let (local, requests) = crate::fake::server().await;
    let http = client().build().unwrap();
    let api = Catalog {
        http: &http,
        services: json!([{"type":"volumev3","endpoints":[{"interface":"public","url":local}]}]),
        token: reqwest::header::HeaderValue::from_static(""),
        project: (Uuid::nil(), String::new()),
    };
    let (_, new) = api
        .volume(&crate::fake::launch(), 20, false, None)
        .await
        .unwrap();
    assert!(new);
    let seen = requests.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[1].2["volume"]["size"], 20);
    assert_eq!(seen[1].2["volume"]["metadata"]["owner"], "owner");
    // No type named: none is sent, and the cloud's default applies.
    assert!(seen[1].2["volume"].get("volume_type").is_none());
    assert_eq!(seen[2].0, Method::GET);
}

#[tokio::test]
async fn mismatched_linux_or_windows_pin_stops_before_provisioning() {
    let (local, requests) = crate::fake::server().await;
    let mut settings = crate::fake::settings();
    settings.provider = Provider::OpenStack {
        auth_url: "https://keystone.example.com".into(),
        project: Some(Uuid::from_u128(1)),
        network: Some(Uuid::from_u128(2)),
        security_group: Some(Uuid::from_u128(3)),
        image: Some(Uuid::from_u128(4)),
        sha512: Some("b".repeat(128)),
        boot_gib: crate::settings::DEFAULT_BOOT_GIB,
        volume_type: None,
    };
    let mut size = settings.sizes["standard"].clone();
    let mut api = CloudApi {
        settings,
        http: client().build().unwrap(),
        credential: Default::default(),
        local: Some(local),
    };
    let spec = crate::fake::launch();
    assert!(api.create(&spec, &size, Uuid::nil()).await.is_err());
    if let Provider::OpenStack { sha512, .. } = &mut api.settings.provider {
        *sha512 = Some("a".repeat(128));
    }
    size.windows_image = Some(Uuid::from_u128(9).to_string());
    size.windows_sha512 = Some("b".repeat(128));
    assert!(api.create(&spec, &size, Uuid::nil()).await.is_err());
    let seen = requests.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(
        seen.iter()
            .all(|r| r.0 == Method::GET && r.1.starts_with("/v2/images/"))
    );
    assert!(seen[2].1.ends_with(&Uuid::from_u128(9).to_string()));
}

#[tokio::test]
async fn a_pooled_server_boots_from_its_root_volume_alone() {
    let (local, requests, versions) = crate::fake::server_with_versions().await;
    let mut settings = crate::fake::settings();
    settings.provider = Provider::OpenStack {
        auth_url: "https://keystone.example.com".into(),
        project: Some(Uuid::from_u128(1)),
        network: Some(Uuid::from_u128(2)),
        security_group: Some(Uuid::from_u128(3)),
        image: Some(Uuid::from_u128(4)),
        sha512: Some("a".repeat(128)),
        boot_gib: 60,
        volume_type: None,
    };
    let mut size = settings.sizes["standard"].clone();
    size.flavor = Some("standard".into());
    let api = CloudApi {
        settings,
        http: client().build().unwrap(),
        credential: Default::default(),
        local: Some(local),
    };
    let mut spec = crate::fake::launch();
    spec.labels
        .insert("cf.studio.pool".into(), "standard".into());
    api.create(&spec, &size, Uuid::from_u128(6)).await.unwrap();
    let seen = requests.lock().unwrap();
    let server = &seen.iter().find(|r| r.1 == "/v2.1/servers").unwrap().2["server"];
    assert_eq!(
        server["block_device_mapping_v2"],
        json!([{"uuid":Uuid::from_u128(4),"source_type":"image","destination_type":"volume",
            "boot_index":0,"volume_size":60,"delete_on_termination":true}])
    );
    // No volume type named: the server is created at compute 2.61.
    assert!(
        versions
            .lock()
            .unwrap()
            .iter()
            .any(|v| v.0 == Method::POST && v.1 == "/v2.1/servers" && v.2 == "compute 2.61")
    );
    assert!(
        seen.iter()
            .all(|r| r.1 != "/volumes" && !r.1.contains("floatingip"))
    );
}

/// A pooled server with a named volume type asks for compute 2.67 too.
#[tokio::test]
async fn a_typed_pooled_server_asks_for_the_microversion_that_takes_the_type() {
    let (local, _, versions) = crate::fake::server_with_versions().await;
    let mut settings = crate::fake::settings();
    settings.provider = Provider::OpenStack {
        auth_url: "https://keystone.example.com".into(),
        project: Some(Uuid::from_u128(1)),
        network: Some(Uuid::from_u128(2)),
        security_group: Some(Uuid::from_u128(3)),
        image: Some(Uuid::from_u128(4)),
        sha512: Some("a".repeat(128)),
        boot_gib: 60,
        volume_type: Some("lowlatency".into()),
    };
    let mut size = settings.sizes["standard"].clone();
    size.flavor = Some("standard".into());
    let api = CloudApi {
        settings,
        http: client().build().unwrap(),
        credential: Default::default(),
        local: Some(local),
    };
    let mut spec = crate::fake::launch();
    spec.labels
        .insert("cf.studio.pool".into(), "standard".into());
    api.create(&spec, &size, Uuid::from_u128(6)).await.unwrap();
    assert!(
        versions
            .lock()
            .unwrap()
            .iter()
            .any(|v| v.0 == Method::POST && v.1 == "/v2.1/servers" && v.2 == "compute 2.67")
    );
}

#[tokio::test]
async fn the_session_group_answers_whether_egress_is_closed() {
    let (local, _) = crate::fake::server().await;
    let mut settings = crate::fake::settings();
    settings.provider = Provider::OpenStack {
        auth_url: "https://keystone.example.com".into(),
        project: Some(Uuid::from_u128(1)),
        network: Some(Uuid::from_u128(2)),
        security_group: Some(Uuid::from_u128(3)),
        image: Some(Uuid::from_u128(4)),
        sha512: Some("a".repeat(128)),
        boot_gib: 40,
        volume_type: None,
    };
    let api = |settings: Settings, local: Option<String>| CloudApi {
        settings,
        http: client().build().unwrap(),
        credential: Default::default(),
        local,
    };
    // No list: the installation has not closed egress.
    assert!(
        !api(settings.clone(), Some(local.clone()))
            .egress_closed()
            .await
            .unwrap()
    );
    // The fake group has the backend's ingress and no egress rule.
    settings.egress_allow = Some(vec![]);
    assert!(
        api(settings.clone(), Some(local))
            .egress_closed()
            .await
            .unwrap()
    );
    // A cloud that does not answer is an error, which the driver takes as open.
    assert!(
        api(settings, Some("http://127.0.0.1:9".into()))
            .egress_closed()
            .await
            .is_err()
    );
}
