//! The second way the guest image gets into Glance: through a Cinder volume,
//! for clouds whose Glance policy refuses `upload_image` to the project's
//! roles (docs/design/vm-sessions.md §9.3). A child of [`super`] (the sync),
//! which calls [`import`] where it used to upload.
//!
//! **Choosing** ([`Strategy`], the chart's `backend.vmSessions.guestImageImport`,
//! [`IMPORT_ENV`]): `direct` streams the disk to `PUT /v2/images/{id}/file`
//! as before; `volume` takes the path below; `auto` (the default) uploads one
//! byte to a throwaway image first, since a client streaming gigabytes sees
//! Glance's 403 only as a connection reset: 403 picks `volume`, success
//! `direct`. The answer is remembered per cloud for the process; a direct
//! upload that is refused later switches too.
//!
//! **The volume path**:
//!   1. reads the qcow2 header off the layer (a few KiB of the stream) for
//!      the disk's virtual size, and creates a Cinder volume of it, rounded up
//!      to GiB, of the settings' volume type;
//!   2. boots a one-shot helper server: the smallest flavor with 1 GiB
//!      (`crate::probe`'s choice), from a volume of the newest public Debian
//!      or Ubuntu cloud image, its port in the session network under a
//!      temporary security group (any IPv4 egress, ingress on 3003 from the
//!      backend), the target volume as its second disk, and a config drive
//!      whose cloud-init runs [`SCRIPT`]: it pulls the layer by digest
//!      (anonymously, or with a pull token the backend minted, never the
//!      long-lived credential), checks the layer's SHA-256 and the disk's
//!      SHA-512 against the build's, writes the disk as raw onto the volume
//!      (its own qcow2 reader; `qemu-img` only for features it lacks), zeroes
//!      the rest, and hashes the whole volume, answering the backend's poll on
//!      3003 as the network probe does;
//!   3. deletes the helper (the volume detaches), asks Cinder to upload the
//!      volume to Glance (`os-volume_upload_image`) as qcow2, so Cinder's
//!      converter leaves the zeroed space out and the image is small (a raw
//!      image is the volume's whole size, and every boot volume copies it);
//!      where the cloud refuses qcow2 (the action fails or the image ends
//!      `killed`) it retries once as raw, and says so; waits for it to be
//!      active;
//!   4. sets the properties the direct sync sets at creation, plus
//!      `cf_studio_disk_sha512` (the build's qcow2 SHA-512),
//!      `cf_studio_raw_sha512` (the volume the helper read back),
//!      `cf_studio_import=volume`, and `min_disk` from the image's virtual
//!      size;
//!   5. pins Glance's `os_hash_value`, which launches compare. The build's
//!      SHA-512 is checked in the helper, before a byte reaches the volume.
//!      A raw image must hash as the helper read the volume back; a qcow2
//!      one is not byte-predictable (Cinder's converter decides its layout),
//!      so Glance's hash of what Cinder made of the verified volume, in the
//!      same project with no untrusted hop, is what the pin trusts, and its
//!      virtual size must be the volume's;
//!   6. always deletes the helper server, its port, the temporary group and
//!      the volume: on success, on error, on timeout; a cancelled sync leaves
//!      the cleanup to a spawned task, and each run first sweeps what an
//!      interrupted one left (tagged [`IMPORT_TAG`]).
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::StreamExt;
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Client, Method, StatusCode};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Artifact, Cloud, CloudSettings, Env, Layer, Progress, Reference, Registry};
use super::{cloud_key, lock, lower_hex, permanent};
use crate::egress::Protocol;
use crate::openstack::{Catalog, root_volume, uuid};
use crate::security_group::{self as group, Rule};
use crate::settings::{Provider, Settings};

/// The import strategy, forced: `auto` (default), `direct` or `volume`. The
/// chart's `backend.vmSessions.guestImageImport`.
pub const IMPORT_ENV: &str = "STUDIO_VM_GUEST_IMAGE_IMPORT";
/// The helper's script, written to its config drive.
pub const SCRIPT: &str = include_str!("image_import_volume.py");
/// The tag of the helper server: what a sweep looks for.
pub const IMPORT_TAG: &str = "cf-studio-vm-import";
/// The throwaway image `auto` tests an upload with.
const PROBE_IMAGE: &str = "cf-studio-upload-probe";
const PORT: u16 = crate::probe::PORT;
const GIB: u64 = 1 << 30;
/// Where the backend's address may come from when it is not known yet.
const PRIVATE: [&str; 4] = [
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "100.64.0.0/10",
];

// ---------------------------------------------------------------- strategy

/// How the disk gets into Glance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Strategy {
    /// Try an upload; where Glance refuses it, through a volume.
    #[default]
    Auto,
    /// `PUT /v2/images/{id}/file`, streamed out of the layer.
    Direct,
    /// Through a Cinder volume and `os-volume_upload_image`.
    Volume,
}

impl Strategy {
    pub fn parse(text: Option<&str>) -> Result<Self> {
        match text.map(str::trim).filter(|t| !t.is_empty()) {
            None | Some("auto") => Ok(Self::Auto),
            Some("direct") => Ok(Self::Direct),
            Some("volume") => Ok(Self::Volume),
            Some(other) => bail!("{IMPORT_ENV} is auto, direct or volume, not {other}"),
        }
    }
}

/// What `auto` learnt per cloud (identity, project, Glance endpoint).
fn learnt() -> &'static Mutex<HashMap<String, Strategy>> {
    static ONE: OnceLock<Mutex<HashMap<String, Strategy>>> = OnceLock::new();
    ONE.get_or_init(Mutex::default)
}

/// What the volume path needs of the settings: the one place it reads them.
#[derive(Clone, Debug, Default)]
pub(super) struct Target {
    pub(super) network: Option<Uuid>,
    pub(super) volume_type: Option<String>,
    pub(super) backend_ip: Option<Ipv4Addr>,
}

impl Target {
    pub(super) fn of(settings: &Settings) -> Self {
        match &settings.provider {
            Provider::OpenStack {
                network,
                volume_type,
                ..
            } => Self {
                network: *network,
                volume_type: volume_type.clone(),
                backend_ip: settings.backend_ip,
            },
            Provider::KubeVirt { .. } => Self::default(),
        }
    }
}

/// A new image in Glance.
pub(super) struct Imported {
    pub(super) id: Uuid,
    /// What Glance stores (`os_hash_value`): what the pin records.
    pub(super) sha512: String,
    pub(super) strategy: Strategy,
}

/// An active image an earlier volume import made of this build: its Glance
/// SHA-512, to pin. Either format: a qcow2 image, or a raw one an older
/// release uploaded (replaced with the next build's import).
pub(super) fn reusable(image: &Value, art: &Artifact) -> Option<String> {
    let sum = image["os_hash_value"].as_str()?;
    (image["cf_studio_import"] == "volume"
        && image["cf_studio_disk_sha512"] == art.sha512.as_str()
        && image["os_hash_algo"] == "sha512"
        && sum.len() == 128
        && sum.bytes().all(lower_hex))
    .then(|| sum.to_owned())
}

/// Publish the disk as a new image, the way the cloud allows.
#[allow(clippy::too_many_arguments)]
pub(super) async fn import(
    env: &Env,
    settings: &CloudSettings,
    credential: &(String, String),
    registry: &mut Registry,
    cloud: &Cloud,
    reference: &Reference,
    art: &Artifact,
    progress: &Progress,
    created: &Mutex<Option<(Cloud, Uuid)>>,
) -> Result<Imported> {
    let key = format!("{}|{}", cloud_key(settings), cloud.image);
    let chosen = match env.import {
        Strategy::Auto => {
            let known = lock(learnt()).get(&key).copied();
            match known {
                Some(s) => s,
                None => {
                    progress.phase("checking whether Glance takes uploads");
                    let s = upload_allowed(cloud).await?;
                    lock(learnt()).insert(key.clone(), s);
                    s
                }
            }
        }
        forced => forced,
    };
    if chosen == Strategy::Direct {
        match super::upload(registry, cloud, reference, art, progress, created).await {
            Ok(id) => {
                return Ok(Imported {
                    id,
                    sha512: art.sha512.clone(),
                    strategy: Strategy::Direct,
                });
            }
            Err(e) if env.import == Strategy::Auto && format!("{e:#}").contains("HTTP 403") => {
                lock(learnt()).insert(key, Strategy::Volume);
            }
            Err(e) => {
                if env.import == Strategy::Auto {
                    // Asked again next time: a reset may be a refusal.
                    lock(learnt()).remove(&key);
                }
                return Err(e);
            }
        }
    }
    let (id, sha512) = through_volume(
        env, settings, credential, registry, cloud, reference, art, progress, created,
    )
    .await?;
    Ok(Imported {
        id,
        sha512,
        strategy: Strategy::Volume,
    })
}

/// One byte to a throwaway image: Glance's answer, before gigabytes. The
/// image is deleted whatever happens (and a leftover one first).
async fn upload_allowed(cloud: &Cloud) -> Result<Strategy> {
    for image in cloud.images(&[("name", PROBE_IMAGE)]).await? {
        if image["name"] == PROBE_IMAGE && image["cf_studio_upload_probe"] == "yes" {
            let _ = cloud.delete(uuid(&image["id"])?).await;
        }
    }
    let id = cloud
        .create(&json!({
            "name": PROBE_IMAGE,
            "visibility": "private",
            "disk_format": "raw",
            "container_format": "bare",
            "cf_studio_upload_probe": "yes",
        }))
        .await?;
    let reply = cloud
        .request(Method::PUT, &format!("{}/images/{id}/file", cloud.image))
        .header(CONTENT_TYPE, "application/octet-stream")
        .body(vec![0u8])
        .timeout(Duration::from_secs(60))
        .send()
        .await;
    let _ = cloud.delete(id).await;
    match reply {
        Ok(r) if r.status().is_success() => Ok(Strategy::Direct),
        Ok(r) if r.status() == StatusCode::FORBIDDEN => Ok(Strategy::Volume),
        Ok(r) => bail!(
            "Glance answered HTTP {} to a one-byte test upload",
            r.status()
        ),
        Err(e) => bail!("a one-byte test upload to Glance failed: {e}"),
    }
}

// ---------------------------------------------------------------- the disk

/// The qcow2 in the layer: its virtual size and its file size, read off the
/// first bytes of the layer, which is then dropped.
async fn disk_sizes(registry: &mut Registry, art: &Artifact) -> Result<(u64, u64)> {
    let reply = registry.blob(&art.layer_digest).await?;
    let mut layer = Layer::new(&art.layer_media_type)?;
    let mut head: Vec<u8> = vec![];
    let mut stream = reply.bytes_stream();
    while head.len() < 64 {
        let Some(chunk) = stream.next().await else {
            break;
        };
        let chunk = chunk.map_err(|e| anyhow!("reading the disk layer failed: {e}"))?;
        layer
            .write_all(&chunk)
            .map_err(|e| permanent(e.to_string()))?;
        let tar = layer.tar();
        head.extend(std::mem::take(&mut tar.out));
        if tar.done {
            break;
        }
    }
    let file = layer
        .tar()
        .found
        .ok_or_else(|| permanent(format!("the containerDisk holds no {}", super::DISK)))?;
    Ok((qcow2_size(&head)?, file))
}

/// A qcow2 header's virtual size; a disk with a backing file is refused.
fn qcow2_size(head: &[u8]) -> Result<u64> {
    ensure!(
        head.len() >= 32 && head[..4] == *b"QFI\xfb",
        permanent("the guest disk is not a qcow2 image")
    );
    let be = |at: usize| u64::from_be_bytes(head[at..at + 8].try_into().unwrap_or_default());
    ensure!(be(8) == 0, permanent("the guest disk has a backing file"));
    let size = be(24);
    ensure!(
        size > 0 && size <= 2048 * GIB,
        permanent("the guest disk's virtual size is out of range")
    );
    Ok(size)
}

/// How the helper reaches the registry: anonymously (it runs the token flow
/// itself), or with the bearer token the backend's pull just minted, which
/// the registry expires. A long-lived credential never goes into user-data.
fn helper_pull(env: &Env, registry: &Registry, art: &Artifact) -> Result<Value> {
    let token = match (&env.registry_auth, &registry.token) {
        (None, _) | (Some(_), None) => None,
        (Some(auth), Some(token)) => {
            let token = token.to_str().unwrap_or_default();
            match token.strip_prefix("Bearer ") {
                Some(minted) if auth.contains(':') => Some(minted.to_owned()),
                _ => {
                    return Err(permanent(
                        "importing through a volume needs a registry the helper VM can pull \
                         from anonymously, or one with a token service: the configured pull \
                         credential is not handed to a VM",
                    ));
                }
            }
        }
    };
    Ok(json!({
        "base": registry.base,
        "repository": registry.repository,
        "digest": art.layer_digest,
        "media_type": art.layer_media_type,
        "size": art.layer_size,
        "token": token,
    }))
}

// ---------------------------------------------------------------- the cloud

/// A signed-in catalogue that outlives a borrow, so a cancelled import can
/// still clean up from a spawned task.
#[derive(Clone)]
struct Owned {
    http: Client,
    services: Value,
    token: HeaderValue,
    project: (Uuid, String),
}

impl Owned {
    async fn open(
        settings: &CloudSettings,
        credential: &(String, String),
        env: &Env,
    ) -> Result<Self> {
        #[cfg(test)]
        if let Some(url) = &env.cloud {
            return Ok(Self {
                http: crate::driver::client().build()?,
                services: Value::Array(
                    ["volumev3", "image", "compute", "network"]
                        .map(|k| json!({"type": k, "endpoints": [{"interface": "public", "url": url}]}))
                        .into(),
                ),
                token: HeaderValue::from_static("test"),
                project: (Uuid::nil(), String::new()),
            });
        }
        #[cfg(not(test))]
        let _ = env;
        let http = crate::driver::client().https_only(true).build()?;
        let Catalog {
            services,
            token,
            project,
            ..
        } = crate::openstack::sign_in(&http, &settings.auth_url, credential).await?;
        if let Some(wanted) = settings.project {
            ensure!(project.0 == wanted, "unexpected project");
        }
        Ok(Self {
            http,
            services,
            token,
            project,
        })
    }

    fn api(&self) -> Catalog<'_> {
        Catalog {
            http: &self.http,
            services: self.services.clone(),
            token: self.token.clone(),
            project: self.project.clone(),
        }
    }
}

/// Timing; tests shorten it and point the poll at a stand-in.
struct Options {
    /// From the volume's creation to the helper's answer.
    helper: Duration,
    /// Cinder's upload to Glance.
    upload: Duration,
    poll_every: Duration,
    cleanup_wait: Duration,
    reach: Option<String>,
}

impl Options {
    fn of(env: &Env) -> Self {
        #[cfg(test)]
        if let Some(reach) = &env.helper {
            return Self {
                helper: Duration::from_secs(5),
                upload: Duration::from_secs(5),
                poll_every: Duration::from_millis(20),
                cleanup_wait: Duration::from_millis(500),
                reach: Some(reach.clone()),
            };
        }
        #[cfg(not(test))]
        let _ = env;
        Self {
            helper: Duration::from_secs(90 * 60),
            upload: Duration::from_secs(90 * 60),
            poll_every: Duration::from_secs(5),
            cleanup_wait: Duration::from_secs(180),
            reach: None,
        }
    }
}

fn name() -> String {
    format!("studio-vm-import-{}", group::installation())
}

fn tags() -> Vec<String> {
    vec![
        IMPORT_TAG.to_owned(),
        group::installation_tag(&group::installation()),
    ]
}

/// What the import made in the cloud, besides the image.
#[derive(Default)]
struct Made {
    server: Option<Uuid>,
    port: Option<Uuid>,
    group: Option<Uuid>,
    volume: Option<Uuid>,
}

impl Made {
    fn is_empty(&self) -> bool {
        self.server.is_none()
            && self.port.is_none()
            && self.group.is_none()
            && self.volume.is_none()
    }
}

/// Cleans up what it holds when dropped before [`Guard::clean`]: a
/// cancelled sync drops the import mid-way.
struct Guard {
    owned: Owned,
    made: Made,
    wait: Duration,
    every: Duration,
}

impl Guard {
    async fn clean(&mut self) {
        let made = std::mem::take(&mut self.made);
        cleanup(&self.owned.api(), made, self.wait, self.every).await;
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let made = std::mem::take(&mut self.made);
        if made.is_empty() {
            return;
        }
        let (owned, wait, every) = (self.owned.clone(), self.wait, self.every);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { cleanup(&owned.api(), made, wait, every).await });
        }
    }
}

async fn status(api: &Catalog<'_>, kind: &str, path: &str, field: &str) -> Result<Option<String>> {
    Ok(api
        .call(kind, Method::GET, path, None)
        .await?
        .map(|v| v[field]["status"].as_str().unwrap_or_default().to_owned()))
}

/// Delete the server (and wait for it to go: its volumes detach), its port,
/// the group, then the volume once Cinder lets it go.
async fn cleanup(api: &Catalog<'_>, made: Made, wait: Duration, every: Duration) {
    if let Some(server) = made.server {
        let path = format!("servers/{server}");
        let _ = api.call("compute", Method::DELETE, &path, None).await;
        let until = tokio::time::Instant::now() + wait;
        while tokio::time::Instant::now() < until {
            if matches!(
                api.call("compute", Method::GET, &path, None).await,
                Ok(None)
            ) {
                break;
            }
            tokio::time::sleep(every).await;
        }
    }
    if let Some(port) = made.port {
        let _ = api
            .call("network", Method::DELETE, &format!("ports/{port}"), None)
            .await;
    }
    if let Some(id) = made.group {
        let _ = group::remove(api, id, &tags()).await;
    }
    if let Some(volume) = made.volume {
        let path = format!("volumes/{volume}");
        let until = tokio::time::Instant::now() + wait;
        loop {
            match status(api, "volumev3", &path, "volume").await {
                Ok(None) => break,
                Ok(Some(s)) if s == "available" || s.starts_with("error") => {
                    let _ = api.call("volumev3", Method::DELETE, &path, None).await;
                    break;
                }
                _ if tokio::time::Instant::now() >= until => {
                    let _ = api.call("volumev3", Method::DELETE, &path, None).await;
                    break;
                }
                _ => tokio::time::sleep(every).await,
            }
        }
    }
}

/// Delete what an interrupted import left: this installation's helper
/// servers (with their ports), its import volumes, its group.
async fn sweep(api: &Catalog<'_>, wait: Duration, every: Duration) {
    let name = name();
    let installation = group::installation();
    if let Ok(list) = api
        .get("compute", &format!("servers/detail?tags={IMPORT_TAG}"))
        .await
    {
        for server in list["servers"].as_array().into_iter().flatten() {
            if server["name"] != name.as_str() {
                continue;
            }
            let meta = &server["metadata"];
            let id = |key: &str| meta[key].as_str().and_then(|v| v.parse().ok());
            let left = Made {
                server: server["id"].as_str().and_then(|s| s.parse().ok()),
                port: id("cf.studio.port_id"),
                group: None,
                volume: id("cf.studio.volume_id"),
            };
            cleanup(api, left, wait, every).await;
        }
    }
    if let Ok(list) = api
        .get("volumev3", &format!("volumes/detail?name={name}"))
        .await
    {
        for volume in list["volumes"].as_array().into_iter().flatten() {
            if volume["name"] == name.as_str()
                && volume["metadata"]["cf.studio.import"] == installation.as_str()
                && let Ok(id) = uuid(&volume["id"])
            {
                let left = Made {
                    volume: Some(id),
                    ..Made::default()
                };
                cleanup(api, left, wait, every).await;
            }
        }
    }
    if let Ok(Some(old)) = group::find(api, &name, &tags()).await
        && let Ok(id) = uuid(&old["id"])
    {
        let _ = group::remove(api, id, &tags()).await;
    }
}

const DISTRIBUTIONS: [(&str, u32, u32); 2] = [("debian", 1999, 2), ("ubuntu", 2000, 1)];

/// The helper's image: the newest active Debian or Ubuntu cloud image the
/// project sees (public ones first), by release, then upload time; with the
/// root volume it needs (`crate::probe`'s minimum).
fn helper_image(list: &Value) -> Option<(Uuid, u32)> {
    let release = |image: &Value| -> Option<u32> {
        let words = format!(
            "{} {} {}",
            image["name"].as_str().unwrap_or_default(),
            image["os_distro"].as_str().unwrap_or_default(),
            image["os_version"].as_str().unwrap_or_default()
        )
        .to_ascii_lowercase();
        if words.contains("windows") {
            return None;
        }
        let (_, base, step) = DISTRIBUTIONS.iter().find(|(d, ..)| words.contains(d))?;
        // The release year: Debian n came out in 1999 + 2n, Ubuntu yy.mm in 20yy.
        let number: u32 = words
            .split(|c: char| !c.is_ascii_digit())
            .find(|n| !n.is_empty() && n.len() <= 2)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        Some(if number == 0 { 0 } else { base + step * number })
    };
    list["images"]
        .as_array()?
        .iter()
        .filter(|i| i["status"] == "active")
        .filter_map(|i| Some((release(i)?, i)))
        .max_by(|(a, x), (b, y)| {
            (x["visibility"] == "public", a, x["created_at"].as_str()).cmp(&(
                y["visibility"] == "public",
                b,
                y["created_at"].as_str(),
            ))
        })
        .and_then(|(_, i)| Some((i["id"].as_str()?.parse().ok()?, crate::probe::volume_gib(i))))
}

/// The helper's config drive: the script, its config, and a command that
/// starts it as a transient unit.
fn user_data(config: &Value) -> String {
    let file = |path: &str, mode: &str, content: &str| {
        json!({"path": path, "permissions": mode, "encoding": "b64",
            "content": STANDARD.encode(content)})
    };
    let start = "mkdir -p /var/lib/studio-import; \
        systemd-run --unit=studio-import /usr/bin/env python3 /run/studio-import/import.py \
        || (nohup python3 /run/studio-import/import.py >/var/lib/studio-import/log 2>&1 &)";
    format!(
        "#cloud-config\n{}",
        json!({
            "write_files": [
                file("/run/studio-import/import.py", "0700", SCRIPT),
                file("/run/studio-import/config.json", "0600", &config.to_string()),
            ],
            "runcmd": [["sh", "-c", start]],
        })
    )
}

fn token() -> Result<String> {
    let mut bytes = [0u8; 24];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .map_err(|_| anyhow!("no randomness"))?;
    Ok(hex::encode(bytes))
}

/// What the helper read back off the volume.
struct Written {
    sha512: String,
    bytes: u64,
}

const STEP: &str = "through a volume";

fn phase(progress: &Progress, what: &str) {
    progress.phase(&format!("{STEP}: {what}"));
}

/// The volume path, from the disk's size to an active, verified image: its
/// id and Glance SHA-512.
#[allow(clippy::too_many_arguments)]
async fn through_volume(
    env: &Env,
    settings: &CloudSettings,
    credential: &(String, String),
    registry: &mut Registry,
    cloud: &Cloud,
    reference: &Reference,
    art: &Artifact,
    progress: &Progress,
    created: &Mutex<Option<(Cloud, Uuid)>>,
) -> Result<(Uuid, String)> {
    let network = settings.volume.network.ok_or_else(|| {
        permanent(
            "importing the guest image through a volume needs the session network: pick it \
             under Advanced, or let the check discover it",
        )
    })?;
    phase(progress, "reading the disk's size");
    let (virtual_size, file_size) = disk_sizes(registry, art).await?;
    let pull = helper_pull(env, registry, art)?;
    let options = Options::of(env);
    let owned = Owned::open(settings, credential, env).await?;
    sweep(&owned.api(), options.cleanup_wait, options.poll_every).await;
    let mut guard = Guard {
        owned: owned.clone(),
        made: Made::default(),
        wait: options.cleanup_wait,
        every: options.poll_every,
    };
    let api = owned.api();
    let gib = virtual_size.div_ceil(GIB);
    let helped = tokio::time::timeout(
        options.helper,
        helper(
            &api,
            &settings.volume,
            network,
            &options,
            &mut guard.made,
            progress,
            &json!({
                "registry": pull,
                "disk": super::DISK,
                "disk_sha512": art.sha512,
                "disk_bytes": file_size,
                "volume_bytes": gib * GIB,
            }),
            gib,
            file_size,
        ),
    )
    .await;
    let written = match helped {
        Ok(Ok(written)) => written,
        Ok(Err(e)) => {
            guard.clean().await;
            return Err(e);
        }
        Err(_) => {
            guard.clean().await;
            bail!(
                "the helper VM did not finish within {} minutes",
                options.helper.as_secs() / 60
            );
        }
    };
    // The helper goes; its volume detaches and is Cinder's to upload.
    phase(progress, "deleting the helper VM");
    let server = Made {
        server: guard.made.server.take(),
        port: guard.made.port.take(),
        group: guard.made.group.take(),
        volume: None,
    };
    cleanup(&api, server, options.cleanup_wait, options.poll_every).await;
    let Some(volume) = guard.made.volume else {
        bail!("the import volume is gone");
    };
    let uploaded = tokio::time::timeout(
        options.upload,
        upload(
            &api, cloud, reference, art, volume, &written, &options, progress, created,
        ),
    )
    .await
    .unwrap_or_else(|_| {
        Err(anyhow!(
            "Cinder did not upload the volume to Glance within {} minutes",
            options.upload.as_secs() / 60
        ))
    });
    let half = lock(created).take();
    let result = match uploaded {
        Ok(found) => Ok(found),
        Err(e) => match half {
            Some((_, id)) => match cloud.delete(id).await {
                Ok(()) => Err(e.context(format!("image {id} was deleted"))),
                Err(_) => {
                    Err(e.context(format!("deleting image {id} failed too: delete it by hand")))
                }
            },
            None => Err(e),
        },
    };
    phase(progress, "cleaning up");
    guard.clean().await;
    result
}

/// Make the volume, boot the helper on it, follow it to its answer.
#[allow(clippy::too_many_arguments)]
async fn helper(
    api: &Catalog<'_>,
    target: &Target,
    network: Uuid,
    options: &Options,
    made: &mut Made,
    progress: &Progress,
    config: &Value,
    gib: u64,
    file_size: u64,
) -> Result<Written> {
    let name = name();
    phase(progress, "creating the volume");
    let flavor = crate::probe::flavor(&api.get("compute", "flavors/detail").await?)
        .ok_or_else(|| anyhow!("no enabled flavor with at least 512 MiB of memory"))?;
    let (image, root_gib) = helper_image(
        &api.get("image", "images?status=active&limit=200").await?,
    )
    .ok_or_else(|| {
        permanent(
            "importing through a volume needs a Debian or Ubuntu cloud image in the project \
                 to boot its helper VM from",
        )
    })?;
    // Room for the qcow2 file beside the system.
    let root_gib = u64::from(root_gib) + file_size.div_ceil(GIB) + 2;
    let mut volume = json!({"name": name, "size": gib,
        "description": "Constructor Studio: the guest image on its way into Glance. Deleted when the import ends.",
        "metadata": {"cf.studio.import": group::installation()}});
    if let Some(kind) = &target.volume_type {
        volume["volume_type"] = json!(kind);
    }
    let made_volume = uuid(
        &api.post("volumev3", "volumes", json!({"volume": volume}))
            .await?["volume"]["id"],
    )?;
    made.volume = Some(made_volume);
    loop {
        match status(api, "volumev3", &format!("volumes/{made_volume}"), "volume")
            .await?
            .as_deref()
        {
            Some("available") => break,
            Some("creating") => tokio::time::sleep(options.poll_every).await,
            other => bail!("the import volume is {}", other.unwrap_or("gone")),
        }
    }
    phase(progress, "starting the helper VM");
    let ingress: Vec<String> = match target.backend_ip {
        Some(ip) => vec![format!("{ip}/32")],
        None => PRIVATE.map(str::to_owned).into(),
    };
    let mut rules = vec![Rule::open_egress()];
    rules.extend(ingress.into_iter().map(|cidr| Rule {
        ingress: true,
        protocol: Some(Protocol::Tcp),
        min: PORT,
        max: PORT,
        cidr,
    }));
    made.group = Some(group::ensure(api, &name, &tags(), &rules).await?.id);
    let port = api
        .post(
            "network",
            "ports",
            json!({"port": {"name": name, "network_id": network,
                "security_groups": [made.group], "port_security_enabled": true}}),
        )
        .await?;
    let port_id = uuid(&port["port"]["id"])?;
    made.port = Some(port_id);
    let fixed: Ipv4Addr =
        serde_json::from_value(port["port"]["fixed_ips"][0]["ip_address"].clone())?;
    let token = token()?;
    let mut config = config.clone();
    config["token"] = json!(token);
    config["port"] = json!(PORT);
    config["volume_id"] = json!(made_volume);
    let server = api
        .post(
            "compute",
            "servers",
            json!({"server": {
                "name": name, "flavorRef": flavor, "networks": [{"port": port_id}],
                "config_drive": true, "user_data": STANDARD.encode(user_data(&config)),
                "tags": [IMPORT_TAG],
                "metadata": {"cf.studio.port_id": port_id, "cf.studio.volume_id": made_volume},
                "block_device_mapping_v2": [
                    root_volume(image, u32::try_from(root_gib).unwrap_or(u32::MAX), target.volume_type.as_deref()),
                    {"uuid": made_volume, "source_type": "volume", "destination_type": "volume",
                     "boot_index": -1, "delete_on_termination": false}
                ]
            }}),
        )
        .await?;
    let server_id = uuid(&server["server"]["id"])?;
    made.server = Some(server_id);
    let base = options
        .reach
        .clone()
        .unwrap_or_else(|| format!("http://{fixed}:{PORT}"));
    let http = crate::driver::client()
        .timeout(Duration::from_secs(5))
        .build()?;
    loop {
        let state = api.get("compute", &format!("servers/{server_id}")).await?;
        match state["server"]["status"].as_str() {
            Some("ERROR") => {
                let fault = state["server"]["fault"]["message"]
                    .as_str()
                    .unwrap_or("no reason given");
                bail!(
                    "the helper VM failed to start: {}",
                    fault.chars().take(200).collect::<String>()
                );
            }
            Some("SHUTOFF") => bail!("the helper VM stopped before it answered"),
            _ => {}
        }
        if state["server"]["status"] == "ACTIVE"
            && let Ok(reply) = http
                .get(format!("{base}/"))
                .header("X-Studio-Probe", &token)
                .send()
                .await
            && reply.status().is_success()
            && let Ok(answer) = reply.json::<Value>().await
        {
            if let Some(what) = answer["phase"].as_str() {
                phase(progress, &format!("{what} in the helper VM"));
            }
            progress
                .done
                .store(answer["done"].as_u64().unwrap_or(0), Ordering::Relaxed);
            progress
                .total
                .store(answer["total"].as_u64().unwrap_or(0), Ordering::Relaxed);
            if answer["finished"] == true {
                let error = answer["error"].as_str().unwrap_or("no reason given");
                if answer["ok"] != true {
                    let message = format!("the helper VM failed: {error}");
                    return Err(if answer["permanent"] == true {
                        permanent(message)
                    } else {
                        anyhow!(message)
                    });
                }
                let sha512 = answer["raw_sha512"].as_str().unwrap_or_default();
                let bytes = answer["raw_bytes"].as_u64().unwrap_or(0);
                ensure!(
                    sha512.len() == 128 && sha512.bytes().all(lower_hex) && bytes >= gib * GIB,
                    "the helper VM gave no hash of the volume"
                );
                return Ok(Written {
                    sha512: sha512.to_owned(),
                    bytes,
                });
            }
        }
        tokio::time::sleep(options.poll_every).await;
    }
}

/// The format Cinder converts the volume to on its way into Glance. qcow2
/// first: Cinder's `qemu-img convert` leaves the zeroed space out, so the
/// image is a few GiB instead of the volume's whole size, and every boot
/// volume made of it copies that much. Raw where the cloud refuses qcow2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Qcow2,
    Raw,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Format::Qcow2 => "qcow2",
            Format::Raw => "raw",
        }
    }
}

/// Wait for the volume to be free to upload: detached, not uploading.
async fn available(api: &Catalog<'_>, path: &str, options: &Options) -> Result<()> {
    loop {
        match status(api, "volumev3", path, "volume").await?.as_deref() {
            Some("available") => return Ok(()),
            Some("in-use" | "detaching" | "attaching" | "reserved" | "uploading") => {
                tokio::time::sleep(options.poll_every).await;
            }
            other => bail!("the import volume is {}", other.unwrap_or("gone")),
        }
    }
}

/// One `os-volume_upload_image` in `format`, followed to an active image.
async fn send(
    api: &Catalog<'_>,
    cloud: &Cloud,
    path: &str,
    image_name: &str,
    format: Format,
    options: &Options,
    created: &Mutex<Option<(Cloud, Uuid)>>,
) -> Result<(Uuid, Value)> {
    let answer = api
        .post(
            "volumev3",
            &format!("{path}/action"),
            json!({"os-volume_upload_image": {"image_name": image_name, "force": false,
                "disk_format": format.name(), "container_format": "bare"}}),
        )
        .await?;
    let id: Uuid = uuid(&answer["os-volume_upload_image"]["image_id"])?;
    *lock(created) = Some((cloud.clone(), id));
    loop {
        let image = cloud
            .image(id)
            .await?
            .ok_or_else(|| anyhow!("Glance lost the image Cinder uploads"))?;
        match image["status"].as_str().unwrap_or_default() {
            "active" => return Ok((id, image)),
            state @ ("killed" | "deleted") => bail!("Glance marked the image {state}"),
            _ => tokio::time::sleep(options.poll_every).await,
        }
    }
}

/// Cinder's upload of the detached volume, the properties, Glance's hash:
/// the image's id and the SHA-512 Glance stores, which the pin records.
///
/// The integrity chain: the helper checked the build's qcow2 SHA-512 before
/// writing a byte, and read the volume back (`cf_studio_raw_sha512`). A raw
/// upload is byte for byte that volume, so Glance's hash must be the
/// helper's. A qcow2 upload is not byte-predictable (Cinder's converter
/// decides the layout), so Glance's hash of what Cinder produced from the
/// verified volume, in the same project with no untrusted hop between, is
/// trusted as the pin; its virtual size must be the volume's.
#[allow(clippy::too_many_arguments)]
async fn upload(
    api: &Catalog<'_>,
    cloud: &Cloud,
    reference: &Reference,
    art: &Artifact,
    volume: Uuid,
    written: &Written,
    options: &Options,
    progress: &Progress,
    created: &Mutex<Option<(Cloud, Uuid)>>,
) -> Result<(Uuid, String)> {
    let path = format!("volumes/{volume}");
    available(api, &path, options).await?;
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(0, Ordering::Relaxed);
    // Named as the direct sync names it, so pruning finds it.
    let image_name = reference.glance_name(&art.revision);
    let mut format = Format::Qcow2;
    let (id, image) = loop {
        phase(
            progress,
            &format!(
                "Cinder is uploading the volume to Glance as {}",
                format.name()
            ),
        );
        match send(api, cloud, &path, &image_name, format, options, created).await {
            Ok(found) => break found,
            Err(e) if format == Format::Qcow2 => {
                phase(
                    progress,
                    &format!("the cloud did not take a qcow2 image ({e:#}); uploading it as raw"),
                );
                let half = lock(created).take();
                if let Some((_, half)) = half {
                    let _ = cloud.delete(half).await;
                }
                available(api, &path, options).await?;
                format = Format::Raw;
            }
            Err(e) => return Err(e),
        }
    };
    phase(progress, "setting the image's properties");
    let virtual_size = image["virtual_size"].as_u64().filter(|v| *v > 0);
    let add =
        |key: &str, value: Value| json!({"op": "add", "path": format!("/{key}"), "value": value});
    let ops = json!([
        {"op": "replace", "path": "/visibility", "value": "private"},
        {"op": "replace", "path": "/min_disk",
         "value": virtual_size.unwrap_or(written.bytes).div_ceil(GIB)},
        add("cf_studio_artifact", json!(art.artifact)),
        add("cf_studio_session_image", json!(art.session_image)),
        add("cf_studio_revision", json!(art.revision)),
        add("cf_studio_disk_sha512", json!(art.sha512)),
        add("cf_studio_raw_sha512", json!(written.sha512)),
        add("cf_studio_import", json!("volume")),
        add("hw_qemu_guest_agent", json!("yes")),
        add("hw_disk_bus", json!("virtio")),
        add("hw_vif_model", json!("virtio")),
        add("os_type", json!("linux")),
    ]);
    cloud
        .json(
            cloud
                .request(Method::PATCH, &format!("{}/images/{id}", cloud.image))
                .header(CONTENT_TYPE, "application/openstack-images-v2.1-json-patch")
                .body(serde_json::to_vec(&ops)?),
        )
        .await?
        .ok_or_else(|| anyhow!("Glance lost the image Cinder uploaded"))?;
    phase(progress, "verifying Glance's hash");
    let image = cloud
        .image(id)
        .await?
        .ok_or_else(|| anyhow!("Glance lost the image Cinder uploaded"))?;
    let stored = image["os_hash_value"].as_str().unwrap_or_default();
    ensure!(
        image["os_hash_algo"] == "sha512" && stored.len() == 128 && stored.bytes().all(lower_hex),
        permanent(
            "Glance stored the volume's image without a SHA-512 (a Cinder-backed image store \
             does not hash): launches cannot verify it"
        )
    );
    match format {
        Format::Raw => {
            ensure!(
                stored == written.sha512,
                permanent("Glance did not store the volume with the SHA-512 the helper wrote")
            );
            if let Some(size) = image["size"].as_u64() {
                ensure!(
                    size == written.bytes,
                    permanent("Glance did not store the whole volume")
                );
            }
        }
        Format::Qcow2 => {
            if let Some(size) = image["virtual_size"].as_u64().filter(|v| *v > 0) {
                ensure!(
                    size == written.bytes,
                    permanent(
                        "Glance's qcow2 image is not the size of the volume the helper wrote"
                    )
                );
            }
        }
    }
    let stored = stored.to_owned();
    lock(created).take();
    Ok((id, stored))
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn the_strategy_parses_and_defaults_to_auto() {
        assert_eq!(Strategy::parse(None).unwrap(), Strategy::Auto);
        assert_eq!(Strategy::parse(Some(" ")).unwrap(), Strategy::Auto);
        assert_eq!(Strategy::parse(Some("volume")).unwrap(), Strategy::Volume);
        assert_eq!(Strategy::parse(Some("direct")).unwrap(), Strategy::Direct);
        assert!(Strategy::parse(Some("cinder")).is_err());
    }

    #[test]
    fn a_qcow2_header_gives_its_virtual_size() {
        let mut head = vec![0u8; 72];
        head[..4].copy_from_slice(b"QFI\xfb");
        head[4..8].copy_from_slice(&3u32.to_be_bytes());
        head[24..32].copy_from_slice(&(16 * GIB).to_be_bytes());
        assert_eq!(qcow2_size(&head).unwrap(), 16 * GIB);
        let mut backed = head.clone();
        backed[8..16].copy_from_slice(&512u64.to_be_bytes());
        assert!(qcow2_size(&backed).is_err());
        assert!(qcow2_size(b"not a disk").is_err());
    }

    #[test]
    fn the_newest_debian_or_ubuntu_boots_the_helper() {
        let images = json!({"images": [
            {"id": Uuid::from_u128(1), "name": "Debian 10", "status": "active", "visibility": "public", "created_at": "2026-01-01T00:00:00Z"},
            {"id": Uuid::from_u128(2), "name": "Debian 12", "status": "active", "visibility": "public", "created_at": "2024-01-01T00:00:00Z", "min_disk": 3},
            {"id": Uuid::from_u128(3), "name": "Debian 11", "status": "active", "visibility": "public", "created_at": "2025-01-01T00:00:00Z"},
            {"id": Uuid::from_u128(4), "name": "Ubuntu 18.04", "status": "active", "visibility": "public"},
            {"id": Uuid::from_u128(5), "name": "debian-13-mine", "status": "active", "visibility": "private"},
            {"id": Uuid::from_u128(6), "name": "Debian 14", "status": "queued", "visibility": "public"},
            {"id": Uuid::from_u128(7), "name": "Windows 2022", "status": "active", "visibility": "public"}
        ]});
        assert_eq!(helper_image(&images), Some((Uuid::from_u128(2), 10)));
        let ubuntu = json!({"images": [
            {"id": Uuid::from_u128(1), "name": "Debian 11", "status": "active", "visibility": "public"},
            {"id": Uuid::from_u128(2), "name": "Ubuntu 24.04", "status": "active", "visibility": "public"}
        ]});
        assert_eq!(helper_image(&ubuntu).map(|i| i.0), Some(Uuid::from_u128(2)));
        assert_eq!(helper_image(&json!({"images": []})), None);
    }
}
