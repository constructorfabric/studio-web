//! The guest image of this backend's own release, published by the backend
//! into the installation's Glance (docs/design/vm-sessions.md §9.3, #1341
//! part C). What `scripts/openstack/publish-session-image.sh` and the
//! `vm-image-glance` workflow do by hand, done here so nobody runs them; both
//! stay as fallbacks.
//!
//! One sync:
//!   1. names the containerDisk of this release ([`release_reference`]): the
//!      chart's `backend.vmSessions.guestImage` ([`GUEST_IMAGE_ENV`]), whole;
//!      else `backend.vmSessions.guestImageRepository`
//!      ([`GUEST_REPOSITORY_ENV`]) with the edition's name
//!      (`cf-studio-session-vm[-<edition>]`) and this backend's own release
//!      tag (`sha-<commit>` of the commit it was built from), so each
//!      promotion moves the guest image with it; else the session image's
//!      registry, path and tag with the edition's name, which the delivery
//!      workflow tags like the session image;
//!   2. reads it from the registry over its HTTP API (anonymous, or with the
//!      pull credential [`REGISTRY_AUTH_ENV`]; no Docker daemon), checking the
//!      manifest and config digests, and takes the build's SHA-512, session
//!      image and revision from the config's labels;
//!   3. reuses an active private image of the same artifact whose Glance
//!      SHA-512 is the build's; otherwise creates one (qcow2, bare, the
//!      `cf_studio_*` properties and the guest hints) and streams the disk to
//!      `PUT /v2/images/{id}/file` straight out of the gzip'd layer, chunked,
//!      never holding the disk in memory; a disk whose SHA-512 is not the
//!      build's aborts the upload before its last chunk, and a new image that
//!      fails anywhere is deleted;
//!   4. checks Glance's own `os_hash_value` against the build's SHA-512 and
//!      pins the image for launches ([`ImageSync::pinned`]);
//!      where Glance refuses uploads, step 3 goes through a Cinder volume
//!      instead ([`import_volume`]), and the pin records the SHA-512 Glance
//!      stores of the image Cinder made of the volume (qcow2, or raw where
//!      the cloud refuses qcow2);
//!   5. prunes this repository's images of releases older than the previous
//!      two that no server boots from and no setting names.
//!
//! The image a launch boots ([`effective_image`]) never waits on a sync: the
//! settings keep the last image that synced and verified
//! (`last_good_image`), which launches boot while this release's is still
//! syncing, unpublished or failed, and the readiness check then warns
//! instead of failing. An administrator may instead choose the image
//! (`image_mode: pinned`, [`choice`]); pruning keeps both.
//!
//! The job runs in the background, one at a time per backend (the backend
//! runs one replica while sessions are on), with progress, three attempts
//! and cancellation. It starts when the driver is configured with cloud
//! settings that leave the image to Studio, and on demand: REST under
//! [`SYNC_PATH`] and the MCP tools `vm_image_sync*`.
use std::collections::HashSet;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail, ensure};
use async_trait::async_trait;
use axum::{Extension, Router};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, WWW_AUTHENTICATE};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use studio_kit_ports::mcp::{Effect, Run, Tool, ToolError, ToolSet, object};
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use studio_kit_ports::runtime::{GEAR, KitFunction, KitHost, KitRoutes, Refusal};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::readiness::{Check, Context, Probe, Registration};
use crate::settings::{GuestImage, ImageMode, Provider, Settings};

/// The containerDisk to publish, whole (`<registry>/<path>/cf-studio-session-vm…:<tag>`
/// or `…@sha256:<digest>`): the chart's `backend.vmSessions.guestImage`.
pub const GUEST_IMAGE_ENV: &str = "STUDIO_VM_GUEST_IMAGE";
/// The repository the guest images live under (`<registry>/<path>`, e.g.
/// `ghcr.io/constructorfabric/studio-web` or a pull-through proxy of it):
/// the chart's `backend.vmSessions.guestImageRepository`. The backend adds
/// `/cf-studio-session-vm[-<edition>]:<its own release tag>`.
pub const GUEST_REPOSITORY_ENV: &str = "STUDIO_VM_GUEST_REPOSITORY";
/// The backend image's tag (the chart's `backend.image.tag`): the release tag
/// when the binary carries no commit (a build without `STUDIO_BUILD_COMMIT`).
const BACKEND_IMAGE_TAG_ENV: &str = "STUDIO_BACKEND_IMAGE_TAG";
/// The commit CI built this binary from (the same `STUDIO_BUILD_COMMIT` the
/// core's `studio-assembly` reports); unset in a local build.
const BUILD_COMMIT: Option<&str> = option_env!("STUDIO_BUILD_COMMIT");
/// The registry pull credential, `<user>:<token>` (or a bare bearer token):
/// the chart's appSecrets key `vm_guest_registry_auth`. Unset, anonymous.
pub const REGISTRY_AUTH_ENV: &str = "STUDIO_VM_GUEST_REGISTRY_AUTH";
const SESSION_IMAGE_ENV: &str = "STUDIO_SESSION_IMAGE";
const EDITION_ENV: &str = "STUDIO_EDITION";
/// The containerDisk's repository name for the studio edition; another
/// edition's is `cf-studio-session-vm-<edition>`.
const NAME: &str = "cf-studio-session-vm";
/// The file the containerDisk's one layer carries (kits/vm-sessions/image/Containerfile).
const DISK: &str = "disk/session.qcow2";
/// Releases kept besides the current one.
const KEEP_PREVIOUS: usize = 2;
const ATTEMPTS: u32 = 3;
/// Where the REST surface lives; claimed in kit.json.
pub const SYNC_PATH: &str = "/studio-kits/v1/session-image-sync";

// ---------------------------------------------------------------- reference

/// An image reference, `host[:port]/path[:tag][@sha256:…]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub registry: String,
    pub repository: String,
    pub tag: Option<String>,
    pub digest: Option<String>,
}

impl Reference {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        ensure!(
            !text.is_empty() && !text.contains(char::is_whitespace),
            "an image reference has no spaces"
        );
        let (rest, digest) = match text.split_once('@') {
            Some((rest, digest)) => {
                ensure!(
                    digest
                        .strip_prefix("sha256:")
                        .is_some_and(|h| h.len() == 64 && h.bytes().all(lower_hex)),
                    "an image digest is sha256:<64 lowercase hex>"
                );
                (rest, Some(digest.to_owned()))
            }
            None => (text, None),
        };
        let (path, tag) = match rest.rsplit_once(':') {
            Some((path, tag)) if !tag.contains('/') => (path, Some(tag.to_owned())),
            _ => (rest, None),
        };
        let (registry, repository) = path
            .split_once('/')
            .filter(|(host, _)| host.contains('.') || host.contains(':') || *host == "localhost")
            .ok_or_else(|| anyhow!("an image reference names its registry host: {text}"))?;
        ensure!(
            !repository.is_empty()
                && repository.split('/').all(|s| {
                    !s.is_empty()
                        && s.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b)
                        })
                })
                && tag.as_deref().is_none_or(|t| {
                    !t.is_empty()
                        && t.len() <= 128
                        && t.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                }),
            "invalid image reference {text}"
        );
        ensure!(
            tag.is_some() || digest.is_some(),
            "an image reference needs a tag or a digest: {text}"
        );
        Ok(Self {
            registry: registry.to_owned(),
            repository: repository.to_owned(),
            tag,
            digest,
        })
    }

    /// `host/path`, as `cf_studio_artifact` starts.
    pub fn repo(&self) -> String {
        format!("{}/{}", self.registry, self.repository)
    }

    /// The last path segment: `cf-studio-session-vm[-<edition>]`.
    fn name(&self) -> &str {
        self.repository
            .rsplit('/')
            .next()
            .unwrap_or(&self.repository)
    }

    /// What the names of this repository's Glance images start with.
    fn glance_prefix(&self) -> String {
        format!("{}-", self.name())
    }

    /// The Glance name of this repository's image of `revision`:
    /// `<prefix><revision[..12]>`, the one name every import gives, so
    /// pruning finds them all.
    pub(super) fn glance_name(&self, revision: &str) -> String {
        let short: String = revision.chars().take(12).collect();
        format!(
            "{}{}",
            self.glance_prefix(),
            if short.is_empty() {
                "unknown"
            } else {
                short.as_str()
            }
        )
    }
}

fn lower_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

/// This backend's own release tag, the one the delivery workflow tags its
/// images with: `sha-<commit>` of the commit the binary was built from, else
/// the backend image's tag. `None` when it knows neither.
pub fn own_release_tag(commit: Option<&str>, image_tag: Option<&str>) -> Option<String> {
    let commit = commit
        .map(str::trim)
        .filter(|c| (7..=64).contains(&c.len()) && c.bytes().all(lower_hex));
    if let Some(commit) = commit {
        return Some(format!("sha-{commit}"));
    }
    image_tag
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// `cf-studio-session-vm` for the studio edition (or none),
/// `cf-studio-session-vm-<edition>` for another.
fn guest_name(edition: Option<&str>) -> Result<String> {
    Ok(match edition.map(str::trim).filter(|e| !e.is_empty()) {
        None | Some("studio") => NAME.to_owned(),
        Some(e) => {
            ensure!(
                e.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "invalid edition {e}"
            );
            format!("{NAME}-{e}")
        }
    })
}

/// Where the containerDisk of this backend's release is named from, in the
/// order [`release_reference`] takes them.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReleaseSources<'a> {
    /// `backend.vmSessions.guestImage`: the reference, whole.
    pub guest: Option<&'a str>,
    /// `backend.vmSessions.guestImageRepository`: `<registry>/<path>`.
    pub repository: Option<&'a str>,
    /// This backend's own release tag ([`own_release_tag`]).
    pub release_tag: Option<&'a str>,
    /// The session image the backend hands its sessions.
    pub session: Option<&'a str>,
    /// `STUDIO_EDITION`.
    pub edition: Option<&'a str>,
}

/// The containerDisk of this backend's release: `guest` when the chart names
/// one; else `repository` with the edition's name and this backend's own
/// release tag; else the session image's registry and path with the
/// edition's name and the session image's tag (the delivery workflow tags
/// the containerDisk like the session image it carries).
pub fn release_reference(src: ReleaseSources<'_>) -> Result<String> {
    let set = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    if let Some(guest) = set(src.guest) {
        Reference::parse(&guest)?;
        return Ok(guest);
    }
    let name = guest_name(src.edition)?;
    if let Some(repository) = set(src.repository) {
        let repository = repository.trim_end_matches('/');
        ensure!(
            !repository.contains('@') && !repository.rsplit('/').next().unwrap_or("").contains(':'),
            "backend.vmSessions.guestImageRepository is a repository (<registry>/<path>), \
             without a tag or digest: {repository}"
        );
        let tag = set(src.release_tag).ok_or_else(|| {
            anyhow!(
                "this backend knows no release tag of its own (it was built without \
                 STUDIO_BUILD_COMMIT and no backend image tag is set) to find its guest image \
                 under {repository}"
            )
        })?;
        let reference = format!("{repository}/{name}:{tag}");
        Reference::parse(&reference)?;
        return Ok(reference);
    }
    let session = set(src.session).ok_or_else(|| {
        anyhow!("this backend knows no session image to name its guest image after")
    })?;
    let parsed = Reference::parse(&session)?;
    let tag = parsed.tag.ok_or_else(|| {
        anyhow!("the session image is pinned by digest only, so its guest image has no tag to find")
    })?;
    let prefix = parsed
        .repository
        .rsplit_once('/')
        .map(|(p, _)| format!("{p}/"))
        .unwrap_or_default();
    Ok(format!("{}/{prefix}{name}:{tag}", parsed.registry))
}

/// What one sync works from: the release's containerDisk and the pull
/// credential. Production reads the backend's environment.
#[derive(Clone, Default)]
pub struct Env {
    pub reference: String,
    pub registry_auth: Option<String>,
    /// How the disk gets into Glance ([`import_volume::IMPORT_ENV`]).
    pub import: import_volume::Strategy,
    /// A test's fake Glance and Nova, instead of Keystone's catalog.
    #[cfg(test)]
    pub cloud: Option<String>,
    /// A test's stand-in for the volume import's helper VM.
    #[cfg(test)]
    pub helper: Option<String>,
}

fn env_from_process() -> Result<Env> {
    let var = |name| std::env::var(name).ok();
    Ok(Env {
        reference: {
            let release_tag = own_release_tag(BUILD_COMMIT, var(BACKEND_IMAGE_TAG_ENV).as_deref());
            release_reference(ReleaseSources {
                guest: var(GUEST_IMAGE_ENV).as_deref(),
                repository: var(GUEST_REPOSITORY_ENV).as_deref(),
                release_tag: release_tag.as_deref(),
                session: var(SESSION_IMAGE_ENV).as_deref(),
                edition: var(EDITION_ENV).as_deref(),
            })?
        },
        registry_auth: var(REGISTRY_AUTH_ENV).filter(|a| !a.trim().is_empty()),
        import: import_volume::Strategy::parse(var(import_volume::IMPORT_ENV).as_deref())?,
        #[cfg(test)]
        cloud: None,
        #[cfg(test)]
        helper: None,
    })
}

// ---------------------------------------------------------------- errors

/// A failure a retry does not mend: a hash that does not match, an image that
/// is not a guest image build.
#[derive(Debug)]
struct Permanent(String);

impl std::fmt::Display for Permanent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Permanent {}

fn permanent(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Permanent(message.into()))
}

fn is_permanent(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|c| c.is::<Permanent>() || c.is::<NotPublished>())
}

/// The registry has no image under the reference: this release's guest
/// image was never published (or is gone). Permanent, and the readiness
/// check words it as such.
#[derive(Debug)]
struct NotPublished(String);

impl std::fmt::Display for NotPublished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotPublished {}

fn is_not_published(error: &anyhow::Error) -> bool {
    error.chain().any(|c| c.is::<NotPublished>())
}

// ---------------------------------------------------------------- registry

/// One blob or manifest as a manifest names it.
#[derive(Clone, Debug, Deserialize)]
struct Descriptor {
    #[serde(rename = "mediaType", default)]
    media_type: String,
    digest: String,
    #[serde(default)]
    size: u64,
}

/// The release's containerDisk, as the registry describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Artifact {
    /// `host/path@sha256:…`: what `cf_studio_artifact` holds.
    pub artifact: String,
    pub sha512: String,
    pub session_image: String,
    pub revision: String,
    layer_digest: String,
    layer_media_type: String,
    layer_size: u64,
}

const MANIFEST_TYPES: &str = "application/vnd.oci.image.index.v1+json, \
    application/vnd.oci.image.manifest.v1+json, \
    application/vnd.docker.distribution.manifest.list.v2+json, \
    application/vnd.docker.distribution.manifest.v2+json";

struct Registry {
    http: Client,
    base: String,
    repository: String,
    basic: Option<HeaderValue>,
    token: Option<HeaderValue>,
}

impl Registry {
    fn new(reference: &Reference, auth: Option<&str>) -> Result<Self> {
        let local = cfg!(test) && reference.registry.starts_with("127.0.0.1:");
        let scheme = if local { "http" } else { "https" };
        // Registries redirect blobs to a CDN; reqwest drops Authorization on
        // a redirect to another host.
        let http = Client::builder()
            .https_only(!local)
            .redirect(reqwest::redirect::Policy::limited(5))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(120))
            .build()?;
        let (basic, token) = match auth.map(str::trim).filter(|a| !a.is_empty()) {
            None => (None, None),
            Some(a) if a.contains(':') => (
                Some(secret(&format!("Basic {}", STANDARD.encode(a)))?),
                None,
            ),
            Some(a) => (None, Some(secret(&format!("Bearer {a}"))?)),
        };
        Ok(Self {
            http,
            base: format!("{scheme}://{}", reference.registry),
            repository: reference.repository.clone(),
            basic,
            token,
        })
    }

    async fn get(&mut self, path: &str, accept: &str) -> Result<reqwest::Response> {
        let url = format!("{}/v2/{}/{path}", self.base, self.repository);
        for _ in 0..2 {
            let mut request = self.http.get(&url).header(ACCEPT, accept);
            if let Some(token) = &self.token {
                request = request.header(AUTHORIZATION, token.clone());
            }
            let reply = request
                .send()
                .await
                .map_err(|e| anyhow!("the image registry is unreachable: {e}"))?;
            if reply.status() == StatusCode::UNAUTHORIZED && self.token.is_none() {
                let challenge = reply
                    .headers()
                    .get(WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                self.token = Some(self.login(&challenge).await?);
                continue;
            }
            match reply.status() {
                s if s.is_success() => return Ok(reply),
                StatusCode::NOT_FOUND => {
                    return Err(anyhow::Error::new(NotPublished(format!(
                        "the registry has no {}/{path}: this release's guest image is not \
                         published (the delivery workflow's session_vm_images)",
                        self.repository
                    ))));
                }
                s => bail!("the image registry answered HTTP {s} for {path}"),
            }
        }
        bail!("the image registry refused the pull credential")
    }

    /// A token for the registry's challenge (the distribution token flow).
    async fn login(&self, challenge: &str) -> Result<HeaderValue> {
        let (scheme, params) = challenge.split_once(' ').unwrap_or((challenge, ""));
        if scheme.eq_ignore_ascii_case("basic") {
            return self.basic.clone().ok_or_else(|| {
                anyhow!("the image registry needs a pull credential ({REGISTRY_AUTH_ENV})")
            });
        }
        ensure!(
            scheme.eq_ignore_ascii_case("bearer"),
            "the image registry asks for an unsupported authentication"
        );
        let params = challenge_params(params);
        let find = |key: &str| {
            params
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };
        let realm =
            find("realm").ok_or_else(|| anyhow!("the registry's challenge names no realm"))?;
        let realm_url = reqwest::Url::parse(&realm)?;
        ensure!(
            realm_url.scheme() == "https" || (cfg!(test) && realm_url.scheme() == "http"),
            "the registry's token service is not https"
        );
        let scope = find("scope").unwrap_or_else(|| format!("repository:{}:pull", self.repository));
        let mut query = vec![("scope", scope)];
        if let Some(service) = find("service") {
            query.push(("service", service));
        }
        let mut request = self.http.get(realm_url).query(&query);
        if let Some(basic) = &self.basic {
            request = request.header(AUTHORIZATION, basic.clone());
        }
        let reply = request
            .send()
            .await
            .map_err(|e| anyhow!("the registry's token service is unreachable: {e}"))?;
        ensure!(
            reply.status().is_success(),
            "the registry's token service answered HTTP {}{}",
            reply.status(),
            if self.basic.is_none() {
                " to an anonymous pull"
            } else {
                ""
            }
        );
        let body: Value = reply.json().await?;
        let token = body["token"]
            .as_str()
            .or_else(|| body["access_token"].as_str())
            .ok_or_else(|| anyhow!("the registry's token service gave no token"))?;
        secret(&format!("Bearer {token}"))
    }

    async fn manifest(&mut self, reference: &str) -> Result<(Vec<u8>, Value)> {
        let reply = self
            .get(&format!("manifests/{reference}"), MANIFEST_TYPES)
            .await?;
        let header_type = reply
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = limited(reply, 4 << 20).await?;
        let mut doc: Value = serde_json::from_slice(&bytes)
            .map_err(|_| permanent("the registry's manifest is not JSON"))?;
        if doc.get("mediaType").is_none() {
            doc["mediaType"] = json!(header_type);
        }
        Ok((bytes, doc))
    }

    async fn blob(&mut self, digest: &str) -> Result<reqwest::Response> {
        self.get(&format!("blobs/{digest}"), "*/*").await
    }

    /// The containerDisk `reference` names, checked digest by digest.
    async fn resolve(&mut self, reference: &Reference) -> Result<Artifact> {
        let wanted = reference
            .digest
            .clone()
            .or_else(|| reference.tag.clone())
            .ok_or_else(|| anyhow!("no tag or digest"))?;
        let (bytes, mut doc) = self.manifest(&wanted).await?;
        let digest = sha256_digest(&bytes);
        if let Some(pinned) = &reference.digest {
            ensure!(
                *pinned == digest,
                permanent("the manifest does not match its digest")
            );
        }
        let artifact = format!("{}@{digest}", reference.repo());
        if is_index(&doc) {
            let chosen = pick(&doc)?;
            let (bytes, inner) = self.manifest(&chosen.digest).await?;
            ensure!(
                sha256_digest(&bytes) == chosen.digest,
                permanent("the image manifest does not match its digest")
            );
            doc = inner;
        }
        let config: Descriptor = serde_json::from_value(doc["config"].clone())
            .map_err(|_| permanent("the manifest names no config"))?;
        let config_bytes = limited(self.blob(&config.digest).await?, 4 << 20).await?;
        ensure!(
            sha256_digest(&config_bytes) == config.digest,
            permanent("the image config does not match its digest")
        );
        let config_doc: Value = serde_json::from_slice(&config_bytes)
            .map_err(|_| permanent("the image config is not JSON"))?;
        let labels = &config_doc["config"]["Labels"];
        let annotations = &doc["annotations"];
        let field = |key: &str| {
            labels[key]
                .as_str()
                .or_else(|| annotations[key].as_str())
                .unwrap_or_default()
                .to_owned()
        };
        let sha512 = field("studio.disk.sha512");
        ensure!(
            sha512.len() == 128 && sha512.bytes().all(lower_hex),
            permanent("the image carries no studio.disk.sha512 label: not a guest image build")
        );
        let session_image = field("studio.session.image");
        ensure!(
            session_image.contains("@sha256:"),
            permanent("the image carries no pinned studio.session.image label")
        );
        let layers: Vec<Descriptor> = serde_json::from_value(doc["layers"].clone())
            .map_err(|_| permanent("the manifest names no layers"))?;
        // FROM scratch + one COPY: the disk is in the last (only) layer.
        let layer = layers
            .last()
            .cloned()
            .ok_or_else(|| permanent("the containerDisk has no layer"))?;
        Ok(Artifact {
            artifact,
            sha512,
            session_image,
            revision: field("org.opencontainers.image.revision"),
            layer_digest: layer.digest,
            layer_media_type: layer.media_type,
            layer_size: layer.size,
        })
    }
}

fn secret(value: &str) -> Result<HeaderValue> {
    let mut header = HeaderValue::from_str(value)?;
    header.set_sensitive(true);
    Ok(header)
}

fn sha256_digest(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

fn is_index(doc: &Value) -> bool {
    doc["manifests"].is_array()
        || matches!(
            doc["mediaType"].as_str(),
            Some(
                "application/vnd.oci.image.index.v1+json"
                    | "application/vnd.docker.distribution.manifest.list.v2+json"
            )
        )
}

/// The linux/amd64 image of an index, attestations left out; or its one image.
fn pick(index: &Value) -> Result<Descriptor> {
    let images: Vec<&Value> = index["manifests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["annotations"]["vnd.docker.reference.type"] != "attestation-manifest")
        .collect();
    let chosen = images
        .iter()
        .find(|m| m["platform"]["os"] == "linux" && m["platform"]["architecture"] == "amd64")
        .or(match images.as_slice() {
            [one] => Some(one),
            _ => None,
        })
        .ok_or_else(|| permanent("the image index has no linux/amd64 image"))?;
    serde_json::from_value((*chosen).clone()).map_err(|_| permanent("invalid image index"))
}

/// `realm="…",service="…",scope="…"`, commas inside quotes kept.
fn challenge_params(text: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut rest = text.trim();
    while !rest.is_empty() {
        let Some((key, after)) = rest.split_once('=') else {
            break;
        };
        let key = key
            .trim()
            .trim_start_matches(',')
            .trim()
            .to_ascii_lowercase();
        let (value, tail) = if let Some(quoted) = after.strip_prefix('"') {
            match quoted.split_once('"') {
                Some((v, tail)) => (v.to_owned(), tail),
                None => (quoted.to_owned(), ""),
            }
        } else {
            match after.split_once(',') {
                Some((v, tail)) => (v.trim().to_owned(), tail),
                None => (after.trim().to_owned(), ""),
            }
        };
        out.push((key, value));
        rest = tail.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
    }
    out
}

async fn limited(reply: reqwest::Response, cap: usize) -> Result<Vec<u8>> {
    let mut stream = reply.bytes_stream();
    let mut out = vec![];
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| anyhow!("reading from the registry failed: {e}"))?;
        ensure!(
            out.len() + chunk.len() <= cap,
            permanent("a manifest or config is too large")
        );
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

// ---------------------------------------------------------------- tar

/// A tar stream, written to it in pieces, with one entry's bytes taken out
/// into `out` as they arrive. Ustar, PAX (`path`, `size`) and GNU long names.
struct TarTake {
    want: &'static str,
    state: TarState,
    header: Vec<u8>,
    meta: Vec<u8>,
    long_name: Option<String>,
    pax_path: Option<String>,
    pax_size: Option<u64>,
    /// The wanted entry's size, once its header is read.
    found: Option<u64>,
    /// The wanted entry is wholly taken.
    done: bool,
    out: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Kind {
    Skip,
    Take,
    Pax,
    LongName,
}

enum TarState {
    Header,
    Data {
        remaining: u64,
        pad: u64,
        kind: Kind,
    },
    Pad(u64),
    End,
}

impl TarTake {
    fn new(want: &'static str) -> Self {
        Self {
            want,
            state: TarState::Header,
            header: Vec::with_capacity(512),
            meta: vec![],
            long_name: None,
            pax_path: None,
            pax_size: None,
            found: None,
            done: false,
            out: vec![],
        }
    }

    fn header(&mut self) -> std::io::Result<()> {
        let h = std::mem::take(&mut self.header);
        if h.iter().all(|b| *b == 0) {
            self.state = TarState::End;
            return Ok(());
        }
        let invalid = |m: &str| std::io::Error::other(format!("the disk layer is not a tar: {m}"));
        let stored = octal(&h[148..156]).ok_or_else(|| invalid("checksum"))?;
        let sum: u64 = h
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    u64::from(*b)
                }
            })
            .sum();
        if sum != stored {
            return Err(invalid("checksum"));
        }
        let text = |bytes: &[u8]| {
            let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..end]).into_owned()
        };
        let mut name = text(&h[0..100]);
        if &h[257..262] == b"ustar" {
            let prefix = text(&h[345..500]);
            if !prefix.is_empty() {
                name = format!("{prefix}/{name}");
            }
        }
        let typeflag = h[156];
        let size = match self.pax_size.take() {
            Some(size) if !matches!(typeflag, b'x' | b'g' | b'L') => size,
            _ => size_field(&h[124..136]).ok_or_else(|| invalid("size"))?,
        };
        let kind = match typeflag {
            b'x' => Kind::Pax,
            b'L' => Kind::LongName,
            b'g' => Kind::Skip,
            b'0' | 0 | b'7' => {
                let name = self
                    .pax_path
                    .take()
                    .or(self.long_name.take())
                    .unwrap_or(name);
                if name.trim_start_matches("./").trim_start_matches('/') == self.want {
                    if self.found.is_some() {
                        return Err(invalid("the disk is in the layer twice"));
                    }
                    self.found = Some(size);
                    Kind::Take
                } else {
                    Kind::Skip
                }
            }
            _ => {
                self.pax_path = None;
                self.long_name = None;
                Kind::Skip
            }
        };
        let pad = (512 - size % 512) % 512;
        self.state = TarState::Data {
            remaining: size,
            pad,
            kind,
        };
        if size == 0 {
            self.end_data(kind);
            self.state = TarState::Header;
        }
        Ok(())
    }

    fn end_data(&mut self, kind: Kind) {
        let meta = std::mem::take(&mut self.meta);
        match kind {
            Kind::Take => self.done = true,
            Kind::LongName => {
                self.long_name = Some(
                    String::from_utf8_lossy(&meta)
                        .trim_end_matches('\0')
                        .to_owned(),
                );
            }
            Kind::Pax => {
                // Records: "<len> <key>=<value>\n".
                for record in String::from_utf8_lossy(&meta).lines() {
                    let Some((_, kv)) = record.split_once(' ') else {
                        continue;
                    };
                    match kv.split_once('=') {
                        Some(("path", v)) => self.pax_path = Some(v.to_owned()),
                        Some(("size", v)) => self.pax_size = v.parse().ok(),
                        _ => {}
                    }
                }
            }
            Kind::Skip => {}
        }
    }
}

fn octal(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?;
    let text = text.trim_matches(|c: char| c == '\0' || c == ' ');
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text, 8).ok()
}

/// Octal, or GNU base-256 for an entry of 8 GiB or more.
fn size_field(field: &[u8]) -> Option<u64> {
    if field[0] & 0x80 != 0 {
        let mut value: u64 = u64::from(field[0] & 0x7f);
        for b in &field[1..] {
            value = value.checked_mul(256)?.checked_add(u64::from(*b))?;
        }
        return Some(value);
    }
    octal(field)
}

impl Write for TarTake {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut rest = buf;
        while !rest.is_empty() {
            match &mut self.state {
                TarState::End => break,
                TarState::Header => {
                    let n = (512 - self.header.len()).min(rest.len());
                    self.header.extend_from_slice(&rest[..n]);
                    rest = &rest[n..];
                    if self.header.len() == 512 {
                        self.header()?;
                    }
                }
                TarState::Data {
                    remaining,
                    pad,
                    kind,
                } => {
                    let n = usize::try_from(*remaining)
                        .unwrap_or(usize::MAX)
                        .min(rest.len());
                    let kind = *kind;
                    match kind {
                        Kind::Take => self.out.extend_from_slice(&rest[..n]),
                        Kind::Pax | Kind::LongName => {
                            if self.meta.len() + n > 1 << 20 {
                                return Err(std::io::Error::other("a tar header is too long"));
                            }
                            self.meta.extend_from_slice(&rest[..n]);
                        }
                        Kind::Skip => {}
                    }
                    rest = &rest[n..];
                    *remaining -= n as u64;
                    if *remaining == 0 {
                        let pad = *pad;
                        self.state = if pad == 0 {
                            TarState::Header
                        } else {
                            TarState::Pad(pad)
                        };
                        self.end_data(kind);
                    }
                }
                TarState::Pad(left) => {
                    let n = usize::try_from(*left).unwrap_or(usize::MAX).min(rest.len());
                    rest = &rest[n..];
                    *left -= n as u64;
                    if *left == 0 {
                        self.state = TarState::Header;
                    }
                }
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The layer's bytes on their way to the tar reader: gunzipped, or as they are.
enum Layer {
    Gzip(Box<flate2::write::MultiGzDecoder<TarTake>>),
    Plain(TarTake),
}

impl Layer {
    fn new(media_type: &str) -> Result<Self> {
        let tar = TarTake::new(DISK);
        if media_type.ends_with("gzip") {
            Ok(Self::Gzip(Box::new(flate2::write::MultiGzDecoder::new(
                tar,
            ))))
        } else if media_type.ends_with(".tar")
            || media_type.ends_with("tar.v1")
            || media_type.is_empty()
        {
            Ok(Self::Plain(tar))
        } else {
            Err(permanent(format!(
                "the disk layer's compression is not supported: {media_type}"
            )))
        }
    }
    fn write_all(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        match self {
            Self::Gzip(gz) => gz.write_all(chunk),
            Self::Plain(tar) => tar.write_all(chunk),
        }
    }
    fn finish(&mut self) -> std::io::Result<()> {
        match self {
            Self::Gzip(gz) => gz.try_finish(),
            Self::Plain(_) => Ok(()),
        }
    }
    fn tar(&mut self) -> &mut TarTake {
        match self {
            Self::Gzip(gz) => gz.get_mut(),
            Self::Plain(tar) => tar,
        }
    }
}

// ---------------------------------------------------------------- progress

/// What a running sync has done so far.
#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    phase: Mutex<Option<String>>,
    artifact: Mutex<Option<String>>,
}

impl Progress {
    fn phase(&self, phase: &str) {
        *lock(&self.phase) = Some(phase.to_owned());
    }
    fn reset(&self) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        *lock(&self.phase) = None;
        *lock(&self.artifact) = None;
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

type Chunk = std::result::Result<Vec<u8>, std::io::Error>;

/// Feed the disk out of the layer `reply` into `sink`, hashing it. The last
/// chunk is held back until the hash is known: a disk that is not the build's
/// ends the upload with an error, so Glance never activates it.
async fn stream_disk(
    reply: reqwest::Response,
    media_type: &str,
    want_sha512: &str,
    progress: &Progress,
    sink: mpsc::Sender<Chunk>,
) -> Result<()> {
    let result = feed(reply, media_type, want_sha512, progress, &sink).await;
    if result.is_err() {
        let _ = sink
            .send(Err(std::io::Error::other("upload aborted")))
            .await;
    }
    result
}

async fn feed(
    reply: reqwest::Response,
    media_type: &str,
    want_sha512: &str,
    progress: &Progress,
    sink: &mpsc::Sender<Chunk>,
) -> Result<()> {
    let mut layer = Layer::new(media_type)?;
    let mut hasher = Sha512::new();
    let mut held: Vec<u8> = vec![];
    let mut stream = reply.bytes_stream();
    let gone = || anyhow!("Glance stopped reading the upload");
    let mut drain = |layer: &mut Layer, held: &mut Vec<u8>| -> Option<Vec<u8>> {
        let tar = layer.tar();
        if let Some(size) = tar.found {
            progress.total.store(size, Ordering::Relaxed);
        }
        let out = std::mem::take(&mut tar.out);
        if out.is_empty() {
            return None;
        }
        hasher.update(&out);
        progress.done.fetch_add(out.len() as u64, Ordering::Relaxed);
        Some(std::mem::replace(held, out)).filter(|c| !c.is_empty())
    };
    loop {
        let Some(chunk) = stream.next().await else {
            layer.finish().map_err(|e| permanent(e.to_string()))?;
            if let Some(ready) = drain(&mut layer, &mut held) {
                sink.send(Ok(ready)).await.map_err(|_| gone())?;
            }
            break;
        };
        let chunk = chunk.map_err(|e| anyhow!("reading the disk layer failed: {e}"))?;
        layer
            .write_all(&chunk)
            .map_err(|e| permanent(e.to_string()))?;
        if let Some(ready) = drain(&mut layer, &mut held) {
            sink.send(Ok(ready)).await.map_err(|_| gone())?;
        }
        if layer.tar().done {
            break;
        }
    }
    ensure!(
        layer.tar().done,
        permanent(format!("the containerDisk holds no complete {DISK}"))
    );
    let got = hex::encode(hasher.finalize());
    ensure!(
        got == want_sha512,
        permanent("the disk in the containerDisk does not match its recorded SHA-512")
    );
    if !held.is_empty() {
        sink.send(Ok(held)).await.map_err(|_| gone())?;
    }
    Ok(())
}

// ---------------------------------------------------------------- cloud

/// Glance and Nova, as an application credential reaches them.
#[derive(Clone)]
struct Cloud {
    http: Client,
    image: String,
    compute: String,
    token: HeaderValue,
}

impl Cloud {
    async fn open(cloud: &CloudSettings, credential: &(String, String), env: &Env) -> Result<Self> {
        #[cfg(test)]
        if let Some(url) = &env.cloud {
            return Ok(Self {
                http: Client::builder().no_proxy().build()?,
                image: format!("{url}/v2"),
                compute: format!("{url}/v2.1"),
                token: HeaderValue::from_static("test"),
            });
        }
        #[cfg(not(test))]
        let _ = env;
        let http = Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(300))
            .build()?;
        // One sign-in for the kit ([`crate::openstack::sign_in`]).
        let catalog = crate::openstack::sign_in(&http, &cloud.auth_url, credential).await?;
        if let Some(project) = cloud.project {
            ensure!(catalog.project.0 == project, "unexpected project");
        }
        let endpoint = |kind: &str, version: &str| -> Result<String> {
            let url = catalog
                .services
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["type"] == kind)
                .flat_map(|s| s["endpoints"].as_array().into_iter().flatten())
                .find(|e| e["interface"] == "public")
                .and_then(|e| e["url"].as_str())
                .ok_or_else(|| anyhow!("missing {kind} endpoint"))?;
            let mut base = url.trim_end_matches('/').to_owned();
            if !base.contains(version) {
                base.push_str(version);
            }
            Ok(base)
        };
        let (image, compute, token) = (
            endpoint("image", "/v2")?,
            endpoint("compute", "/v2.1")?,
            catalog.token.clone(),
        );
        Ok(Self {
            image,
            compute,
            token,
            http,
        })
    }

    fn request(&self, method: Method, url: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, url)
            .header("X-Auth-Token", self.token.clone())
    }

    async fn json(&self, request: reqwest::RequestBuilder) -> Result<Option<Value>> {
        let reply = request
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| anyhow!("the cloud is unreachable: {e}"))?;
        match reply.status() {
            StatusCode::NOT_FOUND => Ok(None),
            s if s.is_success() => {
                let bytes = reply.bytes().await?;
                Ok(Some(if bytes.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes)?
                }))
            }
            s => bail!("the cloud answered HTTP {s}"),
        }
    }

    /// Glance's images matching `filters`, every page.
    async fn images(&self, filters: &[(&str, &str)]) -> Result<Vec<Value>> {
        let mut url = reqwest::Url::parse(&format!("{}/images", self.image))?;
        url.query_pairs_mut()
            .extend_pairs(filters.iter().copied())
            .append_pair("limit", "100");
        let root = self.image.trim_end_matches("/v2").to_owned();
        let mut next = Some(url.to_string());
        let mut all = vec![];
        for _ in 0..100 {
            let Some(page) = next.take() else { break };
            let body = self
                .json(self.request(Method::GET, &page))
                .await?
                .ok_or_else(|| anyhow!("Glance has no image list"))?;
            all.extend(body["images"].as_array().cloned().unwrap_or_default());
            next = body["next"].as_str().map(|n| {
                if n.starts_with("http") {
                    n.to_owned()
                } else {
                    format!("{root}{n}")
                }
            });
        }
        Ok(all)
    }

    async fn image(&self, id: Uuid) -> Result<Option<Value>> {
        self.json(self.request(Method::GET, &format!("{}/images/{id}", self.image)))
            .await
    }

    async fn create(&self, body: &Value) -> Result<Uuid> {
        let made = self
            .json(
                self.request(Method::POST, &format!("{}/images", self.image))
                    .json(body),
            )
            .await?
            .ok_or_else(|| anyhow!("Glance created no image"))?;
        uuid(&made["id"])
    }

    /// The disk, chunked as it arrives.
    async fn upload(&self, id: Uuid, body: reqwest::Body) -> Result<()> {
        let reply = self
            .request(Method::PUT, &format!("{}/images/{id}/file", self.image))
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(body)
            .send()
            .await
            .map_err(|e| anyhow!("uploading to Glance failed: {e}"))?;
        ensure!(
            reply.status().is_success(),
            "Glance answered HTTP {} to the upload",
            reply.status()
        );
        Ok(())
    }

    async fn delete(&self, id: Uuid) -> Result<()> {
        self.json(self.request(Method::DELETE, &format!("{}/images/{id}", self.image)))
            .await
            .map(drop)
    }

    /// Whether a server boots from the image. One booted from a volume holds
    /// its own copy and does not keep the image.
    async fn booted_from(&self, id: Uuid) -> Result<bool> {
        let body = self
            .json(
                self.request(Method::GET, &format!("{}/servers?image={id}", self.compute))
                    .header("OpenStack-API-Version", "compute 2.61"),
            )
            .await?
            .ok_or_else(|| anyhow!("Nova has no server list"))?;
        Ok(body["servers"].as_array().is_some_and(|s| !s.is_empty()))
    }
}

fn uuid(v: &Value) -> Result<Uuid> {
    Ok(v.as_str()
        .ok_or_else(|| anyhow!("missing image id"))?
        .parse()?)
}

fn hash_matches(image: &Value, sha512: &str) -> bool {
    image["os_hash_algo"] == "sha512" && image["os_hash_value"] == sha512
}

/// The firmware a guest image boots with, as Glance properties Nova reads:
/// UEFI on a q35 machine. The disk boots under BIOS too, but an older build's
/// did not on every cloud (the server went ACTIVE with an empty console);
/// UEFI boots it through the ESP whatever the build.
pub(super) const BOOT_HINTS: [(&str, &str); 2] =
    [("hw_firmware_type", "uefi"), ("hw_machine_type", "q35")];

/// Whether `image` lacks one of [`BOOT_HINTS`].
fn lacks_boot_hints(image: &Value) -> bool {
    BOOT_HINTS.iter().any(|(key, value)| image[*key] != *value)
}

impl Cloud {
    /// JSON-patch `ops` onto image `id`.
    async fn patch(&self, id: Uuid, ops: &Value) -> Result<Value> {
        self.json(
            self.request(Method::PATCH, &format!("{}/images/{id}", self.image))
                .header(CONTENT_TYPE, "application/openstack-images-v2.1-json-patch")
                .body(serde_json::to_vec(ops)?),
        )
        .await?
        .ok_or_else(|| anyhow!("Glance has no image {id}"))
    }

    /// [`BOOT_HINTS`] set on image `id` in place: an image an older release
    /// published keeps its disk and gains the firmware hints. `add` replaces
    /// a property that is there already (Glance's v2.1 patch).
    async fn hint_boot(&self, id: Uuid) -> Result<()> {
        let ops: Vec<Value> = BOOT_HINTS
            .iter()
            .map(|(key, value)| json!({"op": "add", "path": format!("/{key}"), "value": value}))
            .collect();
        self.patch(id, &Value::Array(ops))
            .await
            .map(drop)
            .map_err(|e| e.context(format!("setting the firmware hints on image {id} failed")))
    }
}

// ---------------------------------------------------------------- settings

/// The cloud settings a sync reads. The one place this file reads
/// [`Settings`]: where the settings let Studio manage the image, the explicit
/// pin is `None`.
struct CloudSettings {
    auth_url: String,
    project: Option<Uuid>,
    /// The image and SHA-512 the administrator pinned, if any.
    explicit: Option<(Uuid, String)>,
    /// What an import through a volume needs.
    volume: import_volume::Target,
}

fn cloud_settings(settings: &Settings) -> Option<CloudSettings> {
    match &settings.provider {
        Provider::OpenStack {
            auth_url,
            project,
            image,
            sha512,
            ..
        } => Some(CloudSettings {
            auth_url: auth_url.clone(),
            project: *project,
            explicit: image.zip(sha512.clone()),
            volume: import_volume::Target::of(settings),
        }),
        Provider::KubeVirt { .. } => None,
    }
}

fn cloud_key(cloud: &CloudSettings) -> String {
    format!(
        "{}#{}",
        cloud.auth_url.trim_end_matches('/'),
        cloud.project.map(|p| p.to_string()).unwrap_or_default()
    )
}

/// Whether a recorded image's cloud is `key`'s: the same identity URL, and
/// the same project where both name one (the project is derived after the
/// first sign-in). A record without a cloud is taken as this one's.
fn same_cloud(recorded: Option<&str>, key: &str) -> bool {
    let Some(recorded) = recorded else {
        return true;
    };
    let (url_a, project_a) = recorded.split_once('#').unwrap_or((recorded, ""));
    let (url_b, project_b) = key.split_once('#').unwrap_or((key, ""));
    url_a == url_b && (project_a.is_empty() || project_b.is_empty() || project_a == project_b)
}

/// The last good image the settings keep, where it is this cloud's.
fn last_good(settings: &Settings, key: &str) -> Option<GuestImage> {
    settings
        .last_good_image
        .clone()
        .filter(|g| same_cloud(g.cloud.as_deref(), key))
}

/// A Glance image as a [`GuestImage`] with `sha512`, its release read from
/// its `cf_studio_*` properties.
fn guest_image(id: Uuid, sha512: &str, info: &Value, key: &str) -> GuestImage {
    let text = |k: &str| {
        info[k]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    GuestImage {
        image: id,
        sha512: sha512.to_owned(),
        artifact: text("cf_studio_artifact"),
        revision: text("cf_studio_revision"),
        cloud: Some(key.to_owned()),
    }
}

/// Active in Glance with `sha512` as Glance's own hash.
fn verified(info: &Value, sha512: &str) -> bool {
    info["status"] == "active" && hash_matches(info, sha512)
}

/// A release reference's name for a person: its tag (`sha-<commit>`), else
/// its digest.
fn release_label(reference: &Reference) -> String {
    reference
        .tag
        .clone()
        .or_else(|| {
            reference
                .digest
                .as_deref()
                .map(|d| d.chars().take(19).collect())
        })
        .unwrap_or_else(|| reference.repo())
}

// ---------------------------------------------------------------- sync

/// What one sync did.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SyncOutcome {
    pub image_id: Uuid,
    /// The SHA-512 Glance stores, which launches check: the build's disk's
    /// for a direct upload; through a volume, Glance's hash of the image
    /// Cinder made of it (qcow2, or raw).
    pub sha512: String,
    /// The build's qcow2 SHA-512 (`studio.disk.sha512`).
    pub disk_sha512: String,
    /// How the image got into Glance.
    pub import: import_volume::Strategy,
    pub artifact: String,
    pub revision: String,
    /// An image already in Glance was taken; nothing was uploaded.
    pub reused: bool,
    pub pruned: Vec<Uuid>,
    /// Pruning failed; the image is published all the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prune_error: Option<String>,
}

/// The image launches use where the settings leave it to Studio.
#[derive(Clone, Debug, PartialEq)]
pub struct Pinned {
    pub image: Uuid,
    pub sha512: String,
    pub artifact: String,
    /// The release's commit (`cf_studio_revision`), where known.
    pub revision: Option<String>,
    cloud: String,
}

impl Pinned {
    fn guest(&self) -> GuestImage {
        GuestImage {
            image: self.image,
            sha512: self.sha512.clone(),
            artifact: Some(self.artifact.clone()).filter(|a| !a.is_empty()),
            revision: self.revision.clone(),
            cloud: Some(self.cloud.clone()),
        }
    }
}

/// The sync, once, in the foreground: for a caller that wants the answer
/// (`sync(settings, credential)` of #1341). The background job runs this with
/// retries and cancellation.
pub async fn sync(settings: &Settings, credential: &(String, String)) -> Result<SyncOutcome> {
    let env = env_from_process()?;
    let cloud = cloud_settings(settings).ok_or_else(|| anyhow!("not OpenStack settings"))?;
    let progress = Progress::default();
    let created = Mutex::new(None);
    publish(&env, &cloud, credential, &[], &progress, &created).await
}

async fn publish(
    env: &Env,
    settings: &CloudSettings,
    credential: &(String, String),
    keep: &[Uuid],
    progress: &Progress,
    created: &Mutex<Option<(Cloud, Uuid)>>,
) -> Result<SyncOutcome> {
    let reference = Reference::parse(&env.reference)?;
    progress.phase("resolving");
    let mut registry = Registry::new(&reference, env.registry_auth.as_deref())?;
    let art = registry.resolve(&reference).await?;
    *lock(&progress.artifact) = Some(art.artifact.clone());
    progress.phase("connecting");
    let cloud = Cloud::open(settings, credential, env).await?;
    progress.phase("looking for a published image");
    let mut found = None;
    // Asked once, whatever the status: the active ones to reuse, the half
    // uploads to clear.
    let images = published(&cloud, &art.artifact).await?;
    for image in images.iter().filter(|i| i["status"] == "active") {
        let reusable =
            hash_matches(image, &art.sha512) || import_volume::reusable(image, &art).is_some();
        if reusable && lacks_boot_hints(image) {
            progress.phase("setting the image's firmware hints");
            cloud.hint_boot(uuid(&image["id"])?).await?;
        }
        if hash_matches(image, &art.sha512) {
            found = Some((
                uuid(&image["id"])?,
                art.sha512.clone(),
                import_volume::Strategy::Direct,
            ));
            break;
        }
        if let Some(sum) = import_volume::reusable(image, &art) {
            found = Some((uuid(&image["id"])?, sum, import_volume::Strategy::Volume));
            break;
        }
    }
    if found.is_none() {
        // An upload a restarted backend never finished: the image waits
        // half-filled, holding quota, never to become active.
        for image in &images {
            if matches!(
                image["status"].as_str(),
                Some("queued" | "saving" | "killed")
            ) {
                let _ = cloud.delete(uuid(&image["id"])?).await;
            }
        }
    }
    let (image_id, sha512, import, reused) = match found {
        Some((id, sum, how)) => (id, sum, how, true),
        None => {
            let made = import_volume::import(
                env,
                settings,
                credential,
                &mut registry,
                &cloud,
                &reference,
                &art,
                progress,
                created,
            )
            .await?;
            (made.id, made.sha512, made.strategy, false)
        }
    };
    progress.phase("pruning");
    let mut keep = keep.to_vec();
    keep.push(image_id);
    let (pruned, prune_error) = match prune(&cloud, &reference, Some(&art.artifact), &keep).await {
        Ok(p) => (p, None),
        Err(e) => (vec![], Some(format!("{e:#}"))),
    };
    Ok(SyncOutcome {
        image_id,
        sha512,
        disk_sha512: art.sha512,
        import,
        artifact: art.artifact,
        revision: art.revision,
        reused,
        pruned,
        prune_error,
    })
}

/// This project's private images of `artifact`, whatever their status. Asked
/// with Glance's property filter, and checked here: a Glance that refuses
/// the filter or ignores it is listed whole.
async fn published(cloud: &Cloud, artifact: &str) -> Result<Vec<Value>> {
    let filtered = cloud
        .images(&[("visibility", "private"), ("cf_studio_artifact", artifact)])
        .await
        .unwrap_or_default();
    let mine = |images: Vec<Value>| -> Vec<Value> {
        images
            .into_iter()
            .filter(|i| i["cf_studio_artifact"] == artifact)
            .collect()
    };
    let found = mine(filtered);
    if !found.is_empty() {
        return Ok(found);
    }
    Ok(mine(cloud.images(&[("visibility", "private")]).await?))
}

async fn upload(
    registry: &mut Registry,
    cloud: &Cloud,
    reference: &Reference,
    art: &Artifact,
    progress: &Progress,
    created: &Mutex<Option<(Cloud, Uuid)>>,
) -> Result<Uuid> {
    let name = reference.glance_name(&art.revision);
    progress.phase("creating the image");
    let id = cloud
        .create(&json!({
            "name": name,
            "visibility": "private",
            "disk_format": "qcow2",
            "container_format": "bare",
            "cf_studio_artifact": art.artifact,
            "cf_studio_session_image": art.session_image,
            "cf_studio_revision": art.revision,
            "hw_qemu_guest_agent": "yes",
            "hw_disk_bus": "virtio",
            "hw_vif_model": "virtio",
            "hw_firmware_type": BOOT_HINTS[0].1,
            "hw_machine_type": BOOT_HINTS[1].1,
            "os_type": "linux",
        }))
        .await?;
    *lock(created) = Some((cloud.clone(), id));
    let result: Result<()> = async {
        let blob = registry.blob(&art.layer_digest).await?;
        progress.phase("uploading");
        progress.total.store(art.layer_size, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel::<Chunk>(4);
        let body =
            reqwest::Body::wrap_stream(futures_util::stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|item| (item, rx))
            }));
        let (sent, fed) = tokio::join!(
            cloud.upload(id, body),
            stream_disk(blob, &art.layer_media_type, &art.sha512, progress, tx)
        );
        // The feeder's reason first: a hash mismatch also fails the upload.
        fed?;
        sent?;
        progress.phase("verifying");
        let mut status = String::new();
        for _ in 0..120 {
            let image = cloud
                .image(id)
                .await?
                .ok_or_else(|| permanent("Glance lost the new image"))?;
            status = image["status"].as_str().unwrap_or_default().to_owned();
            match status.as_str() {
                "active" => {
                    ensure!(
                        hash_matches(&image, &art.sha512),
                        permanent("Glance did not store the image with the build's SHA-512")
                    );
                    return Ok(());
                }
                "killed" | "deleted" => {
                    return Err(permanent(format!("Glance marked the image {status}")));
                }
                _ => tokio::time::sleep(poll_interval()).await,
            }
        }
        bail!("the image is {status}, not active")
    }
    .await;
    lock(created).take();
    match result {
        Ok(()) => Ok(id),
        Err(e) => match cloud.delete(id).await {
            Ok(()) => Err(e.context(format!("image {id} was deleted"))),
            Err(_) => Err(e.context(format!("deleting image {id} failed too: delete it by hand"))),
        },
    }
}

fn poll_interval() -> Duration {
    if cfg!(test) {
        Duration::from_millis(5)
    } else {
        Duration::from_secs(5)
    }
}

/// This repository's images of releases older than the previous two, which no
/// server boots from and `keep` does not name, deleted. Candidates by the
/// name a sync gives (the edition's prefix, then the revision), owned by the
/// artifact's repository; newest first.
async fn prune(
    cloud: &Cloud,
    reference: &Reference,
    current: Option<&str>,
    keep: &[Uuid],
) -> Result<Vec<Uuid>> {
    let prefix = reference.glance_prefix();
    let repo = reference.repo();
    let keep_releases = if current.is_some() {
        KEEP_PREVIOUS
    } else {
        KEEP_PREVIOUS + 1
    };
    let mut kept: Vec<String> = vec![];
    let mut pruned = vec![];
    for image in cloud
        .images(&[
            ("visibility", "private"),
            ("sort_key", "created_at"),
            ("sort_dir", "desc"),
        ])
        .await?
    {
        let Some(rest) = image["name"].as_str().and_then(|n| n.strip_prefix(&prefix)) else {
            continue;
        };
        if !(rest == "unknown" || (!rest.is_empty() && rest.bytes().all(lower_hex))) {
            continue;
        }
        let id = uuid(&image["id"])?;
        if keep.contains(&id) {
            continue;
        }
        let artifact = image["cf_studio_artifact"].as_str().unwrap_or_default();
        if artifact.split_once('@').map(|(r, _)| r) != Some(repo.as_str()) {
            continue;
        }
        if Some(artifact) == current || kept.iter().any(|k| k == artifact) {
            continue;
        }
        if kept.len() < keep_releases {
            kept.push(artifact.to_owned());
            continue;
        }
        if cloud.booted_from(id).await? {
            continue;
        }
        cloud.delete(id).await?;
        pruned.push(id);
    }
    Ok(pruned)
}

// ---------------------------------------------------------------- job

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Idle,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// The sync job as the screen and the agent see it.
#[derive(Clone, Debug, Serialize)]
pub struct SyncStatus {
    pub state: JobState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<String>,
    pub bytes_done: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    pub attempt: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<SyncOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at_epoch_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at_epoch_secs: Option<u64>,
}

impl SyncStatus {
    fn idle() -> Self {
        Self {
            state: JobState::Idle,
            phase: None,
            artifact: None,
            bytes_done: 0,
            bytes_total: None,
            attempt: 0,
            outcome: None,
            error: None,
            started_at_epoch_secs: None,
            finished_at_epoch_secs: None,
        }
    }
}

#[derive(Clone)]
struct Config {
    settings: Settings,
    credential: (String, String),
}

/// The installation's image sync: the cloud it was configured with, the job,
/// and the image it pinned.
pub struct ImageSync {
    env: fn() -> Result<Env>,
    #[cfg(test)]
    test_env: Mutex<Option<Env>>,
    config: Mutex<Option<Config>>,
    status: Mutex<SyncStatus>,
    cancel: Mutex<Option<CancellationToken>>,
    progress: Progress,
    pinned: Mutex<Option<Pinned>>,
    /// The release's artifact once resolved, for the readiness check.
    resolved: Mutex<Option<Artifact>>,
    /// Images the settings may name that are Studio guest images (the sync's
    /// or the fallback script's, [`studio_image`]): such a setting is
    /// Studio's to replace, unlike an administrator's own image.
    studio: Mutex<HashSet<Uuid>>,
    /// Where a finished sync records its pin, so a restart finds it: the
    /// kit's settings store, as the driver gets it ([`ImageSync::attach`]).
    store: Mutex<Option<Arc<dyn studio_kit_ports::session::DriverStorage>>>,
}

/// The sync's phase while it looks at the image the settings record.
const CHECKING: &str = "checking the image the settings record";

/// The backend's one sync.
pub fn installation() -> &'static Arc<ImageSync> {
    static ONE: OnceLock<Arc<ImageSync>> = OnceLock::new();
    ONE.get_or_init(|| Arc::new(ImageSync::new(env_from_process)))
}

/// The image and SHA-512 a launch boots (§9.3). With `image_mode: pinned`,
/// the chosen image, always. Following the release: the administrator's own
/// image, else the one this backend synced for the same cloud (also where
/// the settings record a Studio guest image, possibly of an earlier
/// release), else the last good image the settings keep, so a release whose
/// image is still syncing, unpublished or failed boots the previous one.
/// `None`: no image yet.
pub fn effective_image(settings: &Settings) -> Option<(Uuid, String)> {
    installation().effective(settings)
}

/// Whether a Glance image is a Studio guest image of this repository: made
/// by the sync or by the fallback script, both of which set
/// `cf_studio_artifact` to `<repository>@<digest>`.
fn studio_image(info: &Value, repo: &str) -> bool {
    info["cf_studio_artifact"]
        .as_str()
        .and_then(|a| a.split_once('@'))
        .is_some_and(|(r, _)| r == repo)
}

/// The images settings keep out of pruning beside what launches boot: the
/// chosen one and the last good one.
fn kept_images(settings: &Settings) -> Vec<Uuid> {
    [&settings.pinned_image, &settings.last_good_image]
        .into_iter()
        .flatten()
        .map(|g| g.image)
        .collect()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl ImageSync {
    fn new(env: fn() -> Result<Env>) -> Self {
        Self {
            env,
            #[cfg(test)]
            test_env: Mutex::new(None),
            config: Mutex::new(None),
            status: Mutex::new(SyncStatus::idle()),
            cancel: Mutex::new(None),
            progress: Progress::default(),
            pinned: Mutex::new(None),
            resolved: Mutex::new(None),
            studio: Mutex::new(HashSet::new()),
            store: Mutex::new(None),
        }
    }

    /// The kit's settings store, where a finished sync records the image it
    /// pinned as Studio-managed values ([`ImageSync::persist`]). The driver
    /// hands it over each time it is built, before [`ImageSync::configure`].
    pub fn attach(&self, store: Arc<dyn studio_kit_ports::session::DriverStorage>) {
        *lock(&self.store) = Some(store);
    }

    /// Record the pin in the stored settings (`provider.image` and
    /// `provider.sha512`, as the readiness check records them, and
    /// `last_good_image` with its release), so a backend restart (every
    /// deploy) finds the image instead of syncing from nothing, and launches
    /// keep booting it while a later release's image is not there yet. Only
    /// where the stored settings are for this cloud and leave the image to
    /// Studio (none set, or a Studio guest image), and only while they are
    /// what was read: an administrator's save in between wins.
    async fn persist(&self, outcome: &SyncOutcome, cloud: &CloudSettings) -> Result<bool> {
        let Some(store) = lock(&self.store).clone() else {
            return Ok(false);
        };
        lock(&self.studio).insert(outcome.image_id);
        for _ in 0..3 {
            let Some(raw) = store.settings().await? else {
                return Ok(false);
            };
            let Ok(mut settings) = serde_json::from_value::<Settings>(raw.clone()) else {
                return Ok(false);
            };
            let Some(stored) = self.cloud_of(&settings) else {
                return Ok(false);
            };
            if cloud_key(&stored) != cloud_key(cloud) || stored.explicit.is_some() {
                return Ok(false);
            }
            let good = GuestImage {
                image: outcome.image_id,
                sha512: outcome.sha512.clone(),
                artifact: Some(outcome.artifact.clone()),
                revision: Some(outcome.revision.clone()).filter(|r| !r.is_empty()),
                cloud: Some(cloud_key(cloud)),
            };
            let recorded_good = settings.last_good_image.as_ref() == Some(&good);
            let Provider::OpenStack { image, sha512, .. } = &mut settings.provider else {
                return Ok(false);
            };
            if *image == Some(outcome.image_id)
                && sha512.as_deref() == Some(&outcome.sha512)
                && recorded_good
            {
                return Ok(false);
            }
            *image = Some(outcome.image_id);
            *sha512 = Some(outcome.sha512.clone());
            settings.last_good_image = Some(good);
            if store.record(&raw, serde_json::to_value(&settings)?).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The cloud settings as the sync takes them: an image the settings
    /// record that is known to be a Studio guest image is left to Studio.
    fn cloud_of(&self, settings: &Settings) -> Option<CloudSettings> {
        let mut cloud = cloud_settings(settings)?;
        if cloud
            .explicit
            .as_ref()
            .is_some_and(|(id, _)| lock(&self.studio).contains(id))
        {
            cloud.explicit = None;
        }
        Some(cloud)
    }

    fn effective(&self, settings: &Settings) -> Option<(Uuid, String)> {
        let cloud = self.cloud_of(settings)?;
        if settings.image_mode == ImageMode::Pinned {
            return settings
                .pinned_image
                .as_ref()
                .map(|p| (p.image, p.sha512.clone()));
        }
        let key = cloud_key(&cloud);
        cloud
            .explicit
            .clone()
            .or_else(|| {
                lock(&self.pinned)
                    .as_ref()
                    .filter(|p| p.cloud == key)
                    .map(|p| (p.image, p.sha512.clone()))
            })
            .or_else(|| last_good(settings, &key).map(|g| (g.image, g.sha512)))
    }

    fn env(&self) -> Result<Env> {
        #[cfg(test)]
        if let Some(env) = lock(&self.test_env).clone() {
            return Ok(env);
        }
        (self.env)()
    }

    /// The driver's settings and credential, each time it is configured. With
    /// cloud settings that leave the image to Studio and no image pinned for
    /// that cloud yet, the sync starts. An image the settings record is
    /// looked up first: a Studio guest image (an earlier release's, after an
    /// upgrade) is Studio's to replace, so the sync starts then too.
    pub fn configure(self: &Arc<Self>, settings: &Settings, credential: Option<&(String, String)>) {
        let cloud = self.cloud_of(settings);
        let config = match (&cloud, credential) {
            (Some(_), Some(c)) => Some(Config {
                settings: settings.clone(),
                credential: c.clone(),
            }),
            _ => None,
        };
        *lock(&self.config) = config.clone();
        let Some(cloud) = cloud.filter(|_| config.is_some()) else {
            return;
        };
        let pinned_here = lock(&self.pinned)
            .as_ref()
            .is_some_and(|p| p.cloud == cloud_key(&cloud));
        match (&cloud.explicit, config) {
            (None, _) if !pinned_here => {
                let _ = self.start();
            }
            (Some((image, _)), Some(config)) => {
                self.checking();
                let (this, image) = (self.clone(), *image);
                tokio::spawn(async move { this.classify(image, &cloud, &config).await });
            }
            _ => {}
        }
    }

    /// Whether the image the settings record is a Studio guest image; if so
    /// it is remembered as Studio's and this release's is synced.
    ///
    /// A Studio guest image active in Glance with the recorded SHA-512 (the
    /// pin a sync or a check recorded before a restart) is pinned again at
    /// once, so launches keep booting it; the sync then starts, and finds
    /// this release's image in Glance before it would download anything
    /// ([`publish`]): after a restart it takes seconds, not a new upload.
    async fn classify(self: Arc<Self>, image: Uuid, cloud: &CloudSettings, config: &Config) {
        self.clone().classify_now(image, cloud, config).await;
        let mut status = lock(&self.status);
        if status.state != JobState::Running && status.phase.as_deref() == Some(CHECKING) {
            status.phase = None;
        }
    }

    /// Say a recorded image is being looked at, so the sync's status has
    /// something to show from the moment the backend starts.
    fn checking(&self) {
        let mut status = lock(&self.status);
        if status.state != JobState::Running {
            status.phase = Some(CHECKING.into());
        }
    }

    async fn classify_now(self: Arc<Self>, image: Uuid, cloud: &CloudSettings, config: &Config) {
        let Ok(env) = self.env() else { return };
        let Ok(reference) = Reference::parse(&env.reference) else {
            return;
        };
        let Ok(api) = Cloud::open(cloud, &config.credential, &env).await else {
            return;
        };
        if let Ok(Some(info)) = api.image(image).await
            && studio_image(&info, &reference.repo())
        {
            lock(&self.studio).insert(image);
            let pinned_here = lock(&self.pinned)
                .as_ref()
                .is_some_and(|p| p.cloud == cloud_key(cloud));
            if !pinned_here {
                let recorded = cloud_settings(&config.settings)
                    .and_then(|c| c.explicit)
                    .filter(|(id, _)| *id == image)
                    .map(|(_, sum)| sum);
                if let Some(sha512) = recorded
                    && info["status"] == "active"
                    && hash_matches(&info, &sha512)
                {
                    *lock(&self.pinned) = Some(Pinned {
                        image,
                        sha512,
                        artifact: info["cf_studio_artifact"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                        revision: info["cf_studio_revision"]
                            .as_str()
                            .filter(|r| !r.is_empty())
                            .map(str::to_owned),
                        cloud: cloud_key(cloud),
                    });
                }
                let _ = self.start();
            }
        }
    }

    /// Start a sync, or answer the one running.
    pub fn start(self: &Arc<Self>) -> Result<SyncStatus> {
        let config = lock(&self.config).clone().ok_or_else(|| {
            anyhow!("save the OpenStack settings with an application credential first")
        })?;
        {
            let mut slot = lock(&self.cancel);
            if slot.is_some() {
                drop(slot);
                return Ok(self.status());
            }
            let token = CancellationToken::new();
            *slot = Some(token.clone());
            self.progress.reset();
            self.progress.phase("starting");
            *lock(&self.status) = SyncStatus {
                state: JobState::Running,
                started_at_epoch_secs: Some(now()),
                ..SyncStatus::idle()
            };
            let this = self.clone();
            tokio::spawn(async move { this.run(config, token).await });
        }
        Ok(self.status())
    }

    /// Cancel the running sync; a half-uploaded image is deleted.
    pub fn cancel(&self) -> SyncStatus {
        if let Some(token) = lock(&self.cancel).as_ref() {
            token.cancel();
        }
        self.status()
    }

    pub fn status(&self) -> SyncStatus {
        let mut status = lock(&self.status).clone();
        if status.state == JobState::Running {
            status.phase = lock(&self.progress.phase).clone();
            status.artifact = lock(&self.progress.artifact).clone();
            status.bytes_done = self.progress.done.load(Ordering::Relaxed);
            status.bytes_total =
                Some(self.progress.total.load(Ordering::Relaxed)).filter(|t| *t > 0);
        }
        status
    }

    /// The image this backend synced, for launches where the settings leave
    /// it to Studio.
    pub fn pinned(&self) -> Option<Pinned> {
        lock(&self.pinned).clone()
    }

    fn finish(&self, state: JobState, outcome: Option<SyncOutcome>, error: Option<String>) {
        let mut status = lock(&self.status);
        status.state = state;
        status.phase = None;
        status.artifact = lock(&self.progress.artifact).clone();
        status.bytes_done = self.progress.done.load(Ordering::Relaxed);
        status.bytes_total = Some(self.progress.total.load(Ordering::Relaxed)).filter(|t| *t > 0);
        status.outcome = outcome;
        status.error = error;
        status.finished_at_epoch_secs = Some(now());
        drop(status);
        lock(&self.cancel).take();
    }

    async fn run(self: Arc<Self>, config: Config, token: CancellationToken) {
        let Some(cloud) = self.cloud_of(&config.settings) else {
            return self.finish(
                JobState::Failed,
                None,
                Some("not OpenStack settings".into()),
            );
        };
        for attempt in 1..=ATTEMPTS {
            lock(&self.status).attempt = attempt;
            let created: Mutex<Option<(Cloud, Uuid)>> = Mutex::new(None);
            let result = tokio::select! {
                r = self.once(&cloud, &config, &created) => Some(r),
                () = token.cancelled() => None,
            };
            match result {
                None => {
                    let half = lock(&created).take();
                    if let Some((api, id)) = half {
                        let _ = api.delete(id).await;
                    }
                    return self.finish(JobState::Cancelled, None, None);
                }
                Some(Ok(outcome)) => {
                    *lock(&self.pinned) = Some(Pinned {
                        image: outcome.image_id,
                        sha512: outcome.sha512.clone(),
                        artifact: outcome.artifact.clone(),
                        revision: Some(outcome.revision.clone()).filter(|r| !r.is_empty()),
                        cloud: cloud_key(&cloud),
                    });
                    // Kept across restarts, not only by a readiness run.
                    *lock(&self.progress.phase) =
                        Some("recording the image in the settings".into());
                    let _ = self.persist(&outcome, &cloud).await;
                    return self.finish(JobState::Succeeded, Some(outcome), None);
                }
                Some(Err(e)) if is_permanent(&e) || attempt == ATTEMPTS => {
                    return self.finish(JobState::Failed, None, Some(format!("{e:#}")));
                }
                Some(Err(e)) => {
                    *lock(&self.progress.phase) = Some(format!("retrying after: {e:#}"));
                    let wait = if cfg!(test) {
                        Duration::from_millis(10)
                    } else {
                        Duration::from_secs(30 * u64::from(attempt))
                    };
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        () = token.cancelled() => return self.finish(JobState::Cancelled, None, None),
                    }
                }
            }
        }
    }

    async fn once(
        &self,
        cloud: &CloudSettings,
        config: &Config,
        created: &Mutex<Option<(Cloud, Uuid)>>,
    ) -> Result<SyncOutcome> {
        let env = self.env()?;
        // What the settings record (also a Studio image launches still boot
        // until this sync pins its own) and the current pin stay.
        let mut keep: Vec<Uuid> = cloud_settings(&config.settings)
            .and_then(|c| c.explicit)
            .map(|(id, _)| id)
            .into_iter()
            .collect();
        keep.extend(lock(&self.pinned).as_ref().map(|p| p.image));
        // The chosen image and the last good one are never pruned: those the
        // driver was configured with, and those stored now (a choice made
        // since).
        keep.extend(kept_images(&config.settings));
        let store = lock(&self.store).clone();
        if let Some(store) = store
            && let Ok(Some(raw)) = store.settings().await
            && let Ok(stored) = serde_json::from_value::<Settings>(raw)
        {
            keep.extend(kept_images(&stored));
        }
        let outcome = publish(
            &env,
            cloud,
            &config.credential,
            &keep,
            &self.progress,
            created,
        )
        .await?;
        Ok(outcome)
    }

    async fn release_artifact(&self, env: &Env) -> Result<Artifact> {
        let reference = Reference::parse(&env.reference)?;
        if let Some(art) = lock(&self.resolved).clone()
            && (reference.digest.is_none()
                || art
                    .artifact
                    .ends_with(reference.digest.as_deref().unwrap_or_default()))
            && art.artifact.starts_with(&reference.repo())
        {
            return Ok(art);
        }
        let art = Registry::new(&reference, env.registry_auth.as_deref())?
            .resolve(&reference)
            .await?;
        *lock(&self.resolved) = Some(art.clone());
        Ok(art)
    }

    /// The readiness check `image` for `settings` (§9.3).
    ///
    /// Following the release: this release's guest image active in Glance
    /// with the build's SHA-512, and the image and checksum to record in the
    /// settings. Where it is not there yet the sync starts (or goes on); the
    /// check is then a warning while a last good image is usable (launches
    /// boot it: "syncing <release>; launches use <previous>'s image", or
    /// "<release>'s guest image is not published; …"), and a failure only
    /// where no image can boot at all. An image of the administrator's own
    /// (not a Studio guest image) is only checked.
    ///
    /// With `image_mode: pinned`: the chosen image is active with its
    /// SHA-512, and whether this release's image is there besides.
    pub(crate) async fn readiness(
        self: &Arc<Self>,
        settings: &Settings,
        credential: Option<&(String, String)>,
    ) -> (Check, Option<(Uuid, String)>) {
        const ID: &str = "image";
        let fail = |detail: String, fix: &str| (Check::fail(ID, detail, fix), None);
        let reached =
            "Check the identity URL and the application credential (Cloud, or vm_connect)";
        let Some(credential) = credential else {
            return fail(
                "no application credential is stored".into(),
                "Connect the cloud with an application credential (Cloud, or vm_connect)",
            );
        };
        let Some(mut cloud) = cloud_settings(settings) else {
            return fail(
                "not an OpenStack cloud".into(),
                "Connect an OpenStack cloud",
            );
        };
        if settings.image_mode == ImageMode::Pinned {
            return self.chosen_readiness(settings, &cloud, credential).await;
        }
        let env = match self.env() {
            Ok(env) => env,
            Err(e) => {
                return fail(
                    format!("this backend cannot name its guest image: {e:#}"),
                    "Set the chart value backend.vmSessions.guestImageRepository to the \
                     repository the guest images are published under (ghcr.io/constructorfabric/\
                     studio-web, or a pull-through proxy of it), or backend.vmSessions.guestImage \
                     to this release's containerDisk",
                );
            }
        };
        let reference = match Reference::parse(&env.reference) {
            Ok(reference) => reference,
            Err(e) => return fail(format!("the guest image reference is invalid: {e:#}"), ""),
        };
        let (repo, release) = (reference.repo(), release_label(&reference));
        let api = match Cloud::open(&cloud, credential, &env).await {
            Ok(api) => api,
            Err(e) => return fail(format!("the cloud cannot be reached: {e:#}"), reached),
        };
        if let Some((image, sha512)) = cloud.explicit.clone() {
            match api.image(image).await {
                Err(e) => return fail(format!("Glance cannot be read: {e:#}"), reached),
                Ok(Some(info)) if !studio_image(&info, &repo) => {
                    // The administrator's own image: launches boot it as it is.
                    return if verified(&info, &sha512) {
                        let detail = format!(
                            "image {image} the settings name is active with its SHA-512 \
                             (not a Studio guest image: Studio leaves it as it is)"
                        );
                        (firmware_warning(Check::pass(ID, detail), &info), None)
                    } else {
                        fail(
                            format!(
                                "image {image} the settings name is not active with the SHA-512 \
                                 they give"
                            ),
                            "Correct the image and its SHA-512 under Advanced",
                        )
                    };
                }
                // A Studio guest image (perhaps an earlier release's), or one
                // gone from Glance: Studio's to replace.
                Ok(_) => {
                    lock(&self.studio).insert(image);
                    cloud.explicit = None;
                }
            }
        }
        let key = cloud_key(&cloud);
        let art = match self.release_artifact(&env).await {
            Ok(art) => art,
            Err(e) => {
                let (detail, fix) = if is_not_published(&e) {
                    (
                        format!("{release}'s guest image is not published"),
                        "Publish this release's guest image (the delivery workflow's \
                         session_vm_images), or choose an image to boot (Image, or \
                         vm_image_choose)",
                    )
                } else {
                    (
                        format!(
                            "{release}'s guest image {} cannot be read: {e:#}",
                            env.reference
                        ),
                        "Point the chart value backend.vmSessions.guestImageRepository at a \
                         repository that has this release's guest image (ghcr.io/\
                         constructorfabric/studio-web, or a pull-through proxy of it), let the \
                         backend reach that registry or give it a pull credential (appSecrets \
                         key vm_guest_registry_auth), or publish the guest image with the \
                         delivery workflow's session_vm_images",
                    )
                };
                return self
                    .fallback_or_fail(&api, settings, &key, detail, fix)
                    .await;
            }
        };
        let pinned = lock(&self.pinned)
            .clone()
            .filter(|p| p.cloud == key && p.artifact == art.artifact);
        if let Some(pin) = pinned {
            match api.image(pin.image).await {
                Ok(Some(mut info)) if verified(&info, &pin.sha512) => {
                    // Pinned before Studio set the firmware hints: set now.
                    if lacks_boot_hints(&info) && api.hint_boot(pin.image).await.is_ok() {
                        for (key, value) in BOOT_HINTS {
                            info[key] = json!(value);
                        }
                    }
                    let detail = format!(
                        "image {} of {release} ({}) is active",
                        pin.image, art.artifact
                    );
                    return (
                        firmware_warning(Check::pass(ID, detail), &info),
                        Some((pin.image, pin.sha512)),
                    );
                }
                // Gone or changed in Glance: synced again below.
                Ok(_) => {
                    lock(&self.pinned).take();
                }
                Err(e) => return fail(format!("Glance cannot be read: {e:#}"), reached),
            }
        }
        // Not in place: sync it (or follow the sync running).
        let last = self.status();
        *lock(&self.config) = Some(Config {
            settings: settings.clone(),
            credential: credential.clone(),
        });
        let status = match self.start() {
            Ok(status) => status,
            Err(e) => return fail(format!("{e:#}"), reached),
        };
        // The phase names the import's way (`through a volume: …`) and step.
        let progress = match (status.phase, status.bytes_total) {
            (phase, Some(total)) if total > 0 => format!(
                ", {}{}% ({} of {} MiB)",
                phase.map(|p| format!("{p}: ")).unwrap_or_default(),
                status.bytes_done.saturating_mul(100) / total,
                status.bytes_done >> 20,
                total >> 20
            ),
            (Some(p), _) => format!(", {p}"),
            _ => String::new(),
        };
        let detail = match (last.state, last.error) {
            (JobState::Failed, Some(e)) => {
                format!(
                    "the last sync of {release} failed ({e}); syncing {} again{progress}",
                    art.artifact
                )
            }
            _ => format!("syncing {release} ({}) into Glance{progress}", art.artifact),
        };
        self.fallback_or_fail(
            &api,
            settings,
            &key,
            detail,
            "Wait for the sync to finish (vm_image_sync shows its progress), then check again",
        )
        .await
    }

    /// The image launches boot while this release's is not in place: the
    /// image this backend pinned, the last good one the settings keep, or a
    /// Studio guest image the settings record; the first active in Glance
    /// with its SHA-512.
    async fn fallback(&self, api: &Cloud, settings: &Settings, key: &str) -> Option<GuestImage> {
        let mut candidates: Vec<GuestImage> = vec![];
        candidates.extend(
            lock(&self.pinned)
                .as_ref()
                .filter(|p| p.cloud == key)
                .map(Pinned::guest),
        );
        candidates.extend(last_good(settings, key));
        if let Some((image, sha512)) = cloud_settings(settings).and_then(|c| c.explicit)
            && lock(&self.studio).contains(&image)
        {
            candidates.push(GuestImage {
                image,
                sha512,
                artifact: None,
                revision: None,
                cloud: Some(key.to_owned()),
            });
        }
        for candidate in candidates {
            if let Ok(Some(info)) = api.image(candidate.image).await
                && verified(&info, &candidate.sha512)
            {
                return Some(guest_image(candidate.image, &candidate.sha512, &info, key));
            }
        }
        None
    }

    /// A warning that launches boot the last good image, where one is
    /// usable; else the failure `detail` and `fix` describe.
    async fn fallback_or_fail(
        &self,
        api: &Cloud,
        settings: &Settings,
        key: &str,
        detail: String,
        fix: &str,
    ) -> (Check, Option<(Uuid, String)>) {
        const ID: &str = "image";
        match self.fallback(api, settings, key).await {
            Some(good) => (
                Check::warn(
                    ID,
                    format!(
                        "{detail}; launches use {}'s image ({})",
                        good.release(),
                        good.image
                    ),
                    fix,
                ),
                None,
            ),
            None => (Check::fail(ID, detail, fix), None),
        }
    }

    /// The check for `image_mode: pinned`: the chosen image active with its
    /// SHA-512, and this release's image beside it, if Glance has it.
    async fn chosen_readiness(
        &self,
        settings: &Settings,
        cloud: &CloudSettings,
        credential: &(String, String),
    ) -> (Check, Option<(Uuid, String)>) {
        const ID: &str = "image";
        let choose = "Choose another image, or follow this Studio version (Image on the Virtual \
                      machines screen, or vm_image_choose)";
        let Some(chosen) = settings.pinned_image.clone() else {
            return (
                Check::fail(
                    ID,
                    "sessions boot a chosen image, but none is chosen",
                    choose,
                ),
                None,
            );
        };
        let env = self.env().unwrap_or_default();
        let api = match Cloud::open(cloud, credential, &env).await {
            Ok(api) => api,
            Err(e) => {
                return (
                    Check::fail(
                        ID,
                        format!("the cloud cannot be reached: {e:#}"),
                        "Check the identity URL and the application credential (Cloud, or \
                         vm_connect)",
                    ),
                    None,
                );
            }
        };
        let info = match api.image(chosen.image).await {
            Ok(Some(info)) if verified(&info, &chosen.sha512) => info,
            Ok(_) => {
                return (
                    Check::fail(
                        ID,
                        format!(
                            "the chosen image {} ({}) is not active in Glance with its SHA-512",
                            chosen.image,
                            chosen.release()
                        ),
                        choose,
                    ),
                    None,
                );
            }
            Err(e) => {
                return (
                    Check::fail(ID, format!("Glance cannot be read: {e:#}"), choose),
                    None,
                );
            }
        };
        let mut detail = format!(
            "image {} ({}) is chosen: launches boot it whatever the Studio version",
            chosen.image,
            chosen.release()
        );
        if let Ok(env) = self.env()
            && let Ok(reference) = Reference::parse(&env.reference)
            && let Ok(art) = self.release_artifact(&env).await
        {
            let release = release_label(&reference);
            if chosen.artifact.as_deref() == Some(art.artifact.as_str()) {
                detail.push_str("; it is this Studio version's image");
            } else {
                let newer = published(&api, &art.artifact)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .find(|i| i["status"] == "active");
                match newer.as_ref().map(|i| i["id"].as_str().unwrap_or_default()) {
                    Some(id) => detail.push_str(&format!(
                        "; this Studio version's image {release} is available (image {id}): \
                         choose it, or follow this Studio version"
                    )),
                    None => detail.push_str(&format!(
                        "; this Studio version's image {release} is not in Glance yet"
                    )),
                }
            }
        }
        (firmware_warning(Check::pass(ID, detail), &info), None)
    }
}

/// A passing image check, with a warning where the image does not ask for
/// UEFI: some clouds' BIOS boot of a guest image ends before the kernel.
fn firmware_warning(mut check: Check, info: &Value) -> Check {
    if info["hw_firmware_type"] != "uefi" {
        check.detail.push_str(
            "; warning: the image lacks hw_firmware_type=uefi, so the cloud boots it with \
             BIOS, where some clouds start a guest image that never reaches the kernel",
        );
        check.fix = Some(
            "Set the image's firmware hints: openstack image set --property \
             hw_firmware_type=uefi --property hw_machine_type=q35 <image>"
                .into(),
        );
    }
    check
}

/// `image` (order 100): this release's guest image in Glance, recorded in
/// `provider.image` and `provider.sha512` ([`ImageSync::readiness`]).
struct ImageProbe;

#[async_trait]
impl Probe for ImageProbe {
    fn id(&self) -> &'static str {
        "image"
    }
    fn applies(&self, settings: &Settings) -> bool {
        matches!(settings.provider, Provider::OpenStack { .. })
    }
    async fn run(&self, ctx: &mut Context) -> Check {
        let (check, record) = installation()
            .readiness(&ctx.settings, ctx.credential.as_ref())
            .await;
        if let (Some((id, sum)), Provider::OpenStack { image, sha512, .. }) =
            (record, &mut ctx.settings.provider)
        {
            *image = Some(id);
            *sha512 = Some(sum);
        }
        check
    }
}

inventory::submit! { Registration { order: 100, probe: &ImageProbe } }

// ---------------------------------------------------------------- REST + MCP

inventory::submit! {
    KitFunction {
        kit: "vm-sessions",
        order: 87,
        start: |host: &KitHost| Ok(Arc::new(SyncRoutes {
            hub: host.hub.clone(),
            refused: host.refused,
        })),
    }
}

inventory::submit! {
    ToolSet {
        gear: GEAR,
        order: 153,
        tools: || vec![Tool {
            name: "vm_image_sync",
            description: "This Studio release's VM guest image in the cloud's Glance: action status (default) reads the sync (state, progress, the pinned image); start publishes it (reuses one already there, prunes old releases) in the background; cancel stops it and deletes a half-uploaded image. vm_check starts it too where the image is missing.",
            input_schema: || object(json!({
                "action": {"type": "string", "enum": ["status", "start", "cancel"]}
            }), &[]),
            effect: Effect::Write,
            experimental: true,
            run: Run::Custom(|api, args| Box::pin(async move {
                match args.get("action").and_then(Value::as_str).unwrap_or("status") {
                    "status" => api.get(SYNC_PATH, &[]).await,
                    "start" => api.post(SYNC_PATH, &[], &json!({})).await,
                    "cancel" => api.delete(SYNC_PATH, &[]).await,
                    _ => Err(ToolError::new("action must be status, start or cancel")),
                }
            })),
        }],
    }
}

#[derive(Clone)]
struct SyncRoutes {
    hub: Arc<ClientHub>,
    refused: fn(Refusal) -> CanonicalError,
}

impl SyncRoutes {
    async fn authorize(&self, ctx: &SecurityContext) -> Result<(), CanonicalError> {
        let denied = || (self.refused)(Refusal::Forbidden("PLATFORM_ADMIN_REQUIRED"));
        let authority = self
            .hub
            .get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
            .map_err(|_| denied())?;
        if !authority.may_administer_platform(ctx).await {
            return Err(denied());
        }
        Ok(())
    }
}

#[toolkit_macros::api_dto(response)]
struct VmImageSyncView {
    /// The job: state, phase, bytes, the outcome or the error.
    sync: Value,
    /// The image launches boot where the settings leave it to Studio.
    pinned: Option<Value>,
}

fn sync_view(sync: &ImageSync) -> VmImageSyncView {
    VmImageSyncView {
        sync: json!(sync.status()),
        pinned: sync
            .pinned()
            .map(|p| json!({"image_id": p.image, "sha512": p.sha512, "artifact": p.artifact})),
    }
}

async fn get_sync(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<SyncRoutes>,
) -> ApiResult<JsonBody<VmImageSyncView>> {
    routes.authorize(&ctx).await?;
    Ok(Json(sync_view(installation())))
}

async fn start_sync(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<SyncRoutes>,
) -> ApiResult<JsonBody<VmImageSyncView>> {
    routes.authorize(&ctx).await?;
    let sync = installation();
    sync.start().map_err(|e| {
        (routes.refused)(Refusal::Precondition(
            "vm_settings",
            e.to_string(),
            "VM_SETTINGS_MISSING",
        ))
    })?;
    Ok(Json(sync_view(sync)))
}

async fn cancel_sync(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<SyncRoutes>,
) -> ApiResult<JsonBody<VmImageSyncView>> {
    routes.authorize(&ctx).await?;
    let sync = installation();
    sync.cancel();
    Ok(Json(sync_view(sync)))
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

impl KitRoutes for SyncRoutes {
    fn register_rest(&self, router: Router, openapi: &dyn OpenApiRegistry) -> Router {
        let router = OperationBuilder::get("/studio-kits/v1/session-image-sync")
            .operation_id("studio_kits.get_session_image_sync")
            .summary("Read the VM guest image sync")
            .description(
                "Platform administrators only. The sync's state and progress and the image it \
                 pinned; the readiness check (image) says whether it is in place.",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(get_sync)
            .json_response_with_schema::<VmImageSyncView>(openapi, StatusCode::OK, "Sync")
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        let router = OperationBuilder::post("/studio-kits/v1/session-image-sync")
            .operation_id("studio_kits.start_session_image_sync")
            .summary("Publish this release's VM guest image into Glance")
            .description("Platform administrators only. Starts the background sync, or answers the one running.")
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(start_sync)
            .json_response_with_schema::<VmImageSyncView>(openapi, StatusCode::OK, "Sync")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        OperationBuilder::delete("/studio-kits/v1/session-image-sync")
            .operation_id("studio_kits.cancel_session_image_sync")
            .summary("Cancel the VM guest image sync")
            .description("Platform administrators only. A half-uploaded image is deleted.")
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(cancel_sync)
            .json_response_with_schema::<VmImageSyncView>(openapi, StatusCode::OK, "Sync")
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi)
            .layer(Extension(self.clone()))
    }
}

#[path = "image_import_volume.rs"]
mod import_volume;

#[path = "image_choice.rs"]
pub mod choice;

#[cfg(test)]
#[path = "image_sync_tests.rs"]
mod tests;
