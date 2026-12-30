//! Non-secret administrator input. Credentials are deliberately outside this schema.
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// The backend's private IPv4 address as a guest sees it: the only
    /// source the session port admits. Unset, Studio derives it: the
    /// readiness probe detects it (ADR-0096 amendment 2026-12-29); a launch
    /// is refused until it is known ([`Settings::launchable`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_ip: Option<Ipv4Addr>,
    /// The private IPv4 network the session port admits instead of
    /// `backend_ip/32` (`192.0.2.0/23`): where the backend's traffic leaves
    /// from an address that moves, as on Kubernetes, whose nodes SNAT a Pod's
    /// traffic to their own address. The administrator's own value: the
    /// readiness check suggests one when it sees the address move, and never
    /// sets it. At most a /16, inside the private ranges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_cidr: Option<String>,
    pub default_size: String,
    pub sizes: BTreeMap<String, Size>,
    #[serde(default)]
    pub gpu_organizations: BTreeSet<Uuid>,
    #[serde(default = "default_workspace_gib")]
    pub workspace_gib: u32,
    pub provider: Provider,
    /// Where a session may open connections, beside the backend (#1224). Unset,
    /// the guest's egress stays open and the driver does not say it is closed;
    /// set, even empty, the guest drops everything else and the driver says
    /// egress is closed only when the runtime's own rules confine it to this
    /// list ([`crate::egress`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress_allow: Option<Vec<crate::egress::EgressRule>>,
    /// The base URL a guest reaches Studio's session API on
    /// (`http://192.0.2.10:8091/cf`): the session API port exposed to the VM
    /// network on a stable address, by an internal load balancer or a
    /// NodePort. The backend writes a session's Studio URLs as a container in
    /// the cluster reaches them (`http://<release>-backend:8091/cf`), a name
    /// a VM on a cloud network cannot resolve; the driver moves every one of
    /// them onto this base ([`crate::driver::guest_env`]). Required where
    /// the edition guarantees closed session egress, and there its host must
    /// be an address the egress list reaches ([`Settings::guest_gateway`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_url: Option<String>,
    /// Where the platform runs IDE sessions (ADR-0096 amendment): `pods`, the
    /// default and what a settings document without the field means; `vms`;
    /// or `both`, where each size says its runtime and the person opening a
    /// session picks one. The host reads this field from the stored document
    /// before each launch, even when the rest of it does not validate, so a
    /// broken VM configuration refuses only VM launches. Platform-wide: a
    /// per-organization narrowing would sit beside `gpu_organizations`.
    #[serde(default)]
    pub runtime: SessionRuntime,
    /// The last readiness check's answer, written only by the check itself
    /// ([`crate::readiness`]): an administrator's save keeps the stored one,
    /// whatever the request carries. `vms` and `both` are chosen only while
    /// it is green for these settings ([`crate::readiness::guard`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readiness: Option<crate::readiness::Report>,
    /// Which guest image an OpenStack session boots (§9.3): `follow_release`,
    /// the default, boots this Studio version's image once it is synced and
    /// the last good one until then; `pinned` always boots
    /// [`Settings::pinned_image`]. Set only through the image choice
    /// (`PUT /session-images/choice`, `vm_image_choose`), which checks the
    /// image first: an administrator's settings save keeps the stored one.
    #[serde(default, skip_serializing_if = "ImageMode::is_follow")]
    pub image_mode: ImageMode,
    /// The image `pinned` boots, as the choice found it in Glance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_image: Option<GuestImage>,
    /// The last guest image Studio synced and verified for this cloud, kept so
    /// launches go on booting it while a new release's image is still
    /// syncing, is not published, or failed to sync. Written only by the
    /// sync ([`crate::image_sync`]); a save keeps the stored one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_good_image: Option<GuestImage>,
}

/// Which guest image sessions boot ([`Settings::image_mode`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    /// This Studio version's image once synced, else the last good one.
    #[default]
    FollowRelease,
    /// The image the administrator chose, whatever the release.
    Pinned,
}

impl ImageMode {
    pub fn is_follow(&self) -> bool {
        *self == ImageMode::FollowRelease
    }
}

/// A guest image in the cloud's Glance, as Studio verified it: active, with
/// this SHA-512 (Glance's own `os_hash_value`, which launches check again).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestImage {
    pub image: Uuid,
    pub sha512: String,
    /// The containerDisk it was made from (`cf_studio_artifact`,
    /// `<repository>@sha256:…`); absent for an administrator's own image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<String>,
    /// The commit of the Studio release it belongs to (`cf_studio_revision`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The cloud it lives in (`<identity URL>#<project>`): another cloud's
    /// image is never booted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<String>,
}

impl GuestImage {
    /// The release it belongs to, for a person: `sha-<12 hex>` of its
    /// revision, else its artifact's digest, else its id.
    pub fn release(&self) -> String {
        release_name(self.revision.as_deref(), self.artifact.as_deref())
            .unwrap_or_else(|| self.image.to_string())
    }
}

/// `sha-<12 hex>` of a revision, else the short digest of an artifact.
pub fn release_name(revision: Option<&str>, artifact: Option<&str>) -> Option<String> {
    if let Some(rev) = revision.map(str::trim).filter(|r| !r.is_empty()) {
        return Some(format!("sha-{}", rev.chars().take(12).collect::<String>()));
    }
    artifact
        .and_then(|a| a.split_once("@sha256:"))
        .map(|(_, digest)| format!("sha256:{}", digest.chars().take(12).collect::<String>()))
}

/// The platform's choice of where IDE sessions run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionRuntime {
    /// Sessions run as Pods of the cluster driver; the VM settings are kept.
    #[default]
    Pods,
    /// Sessions run in virtual machines.
    Vms,
    /// Both: each size in the catalogue names its runtime.
    Both,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    /// `0` with a flavor: taken from the flavor when the settings are saved
    /// with a working credential ([`crate::discovery::Discovery::fill_sizes`]).
    #[serde(default)]
    pub vcpus: u16,
    #[serde(default)]
    pub memory_gib: u32,
    #[serde(default)]
    pub gpus: u16,
    #[serde(default)]
    pub warm: u16,
    #[serde(default)]
    pub flavor: Option<String>,
    #[serde(default)]
    pub windows_image: Option<String>,
    #[serde(default)]
    pub windows_sha512: Option<String>,
    #[serde(default)]
    pub gpu_resource: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "driver", rename_all = "lowercase", deny_unknown_fields)]
pub enum Provider {
    /// Only `auth_url` is the administrator's to give (with the application
    /// credential); every identifier is optional, and unset means Studio
    /// manages it (ADR-0096 amendment 2026-12-29): the project is the
    /// credential's, a single network or volume type is picked by discovery,
    /// the security group is Studio's own, the image is the guest image of
    /// this Studio release synced into Glance, its checksum Glance's. A
    /// launch is refused until each is resolved ([`Settings::launchable`]).
    OpenStack {
        auth_url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        security_group: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha512: Option<String>,
        /// The root volume Nova creates from the image for each server, in GiB:
        /// a flavor may have no local disk, so a server always boots from a
        /// volume, deleted with the server.
        #[serde(default = "default_boot_gib")]
        boot_gib: u32,
        /// The Cinder volume type of the root and workspace volumes. Unset, the
        /// cloud's default type is used, which a project may have no quota for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume_type: Option<String>,
    },
    KubeVirt {
        namespace: String,
        storage_class: String,
        image: String,
        /// The namespace's NetworkPolicy that closes the launcher Pods' egress:
        /// the chart's closed session policy when the VMs share its namespace,
        /// or one like it selecting `cf.studio.vm: "1"`. Unset, the driver does
        /// not say egress is closed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        egress_policy: Option<String>,
    },
}

/// The root volume's size when the settings name none.
pub const DEFAULT_BOOT_GIB: u32 = 40;

fn default_boot_gib() -> u32 {
    DEFAULT_BOOT_GIB
}

/// The workspace volume's size when the settings name none.
pub const DEFAULT_WORKSPACE_GIB: u32 = 20;

fn default_workspace_gib() -> u32 {
    DEFAULT_WORKSPACE_GIB
}

/// The resolved identifiers a cloud launch needs, once every derived one is
/// known ([`Provider::cloud`]).
/// The guest image is not among them: which one a launch boots is
/// [`crate::image_sync::effective_image`]'s answer.
pub struct CloudIds {
    pub network: Uuid,
    pub security_group: Uuid,
}

impl Provider {
    /// The cloud launch's identifiers, or what is still missing.
    pub fn cloud(&self) -> Result<CloudIds> {
        let Provider::OpenStack {
            network,
            security_group,
            ..
        } = self
        else {
            anyhow::bail!("expected cloud settings")
        };
        let missing = |what: &str| {
            anyhow!(
                "VM sessions are not ready: the {what} is not known yet; run the readiness check \
                 on the Virtual machines screen (vm_check)"
            )
        };
        Ok(CloudIds {
            network: network.ok_or_else(|| missing("network"))?,
            security_group: security_group.ok_or_else(|| missing("session security group"))?,
        })
    }
}

fn not_ready(what: &str) -> anyhow::Error {
    anyhow!(
        "VM sessions are not ready: the {what} is not known yet; run the readiness check on the \
         Virtual machines screen (vm_check)"
    )
}

/// The narrowest a `backend_cidr` may be widened to.
pub const WIDEST_BACKEND_PREFIX: u8 = 16;

/// A `backend_cidr` as its network address and prefix: canonical IPv4 CIDR
/// (no host bits), at most a /16, wholly inside the private ranges.
pub fn backend_network(cidr: &str) -> Result<(Ipv4Addr, u8)> {
    let invalid = || {
        anyhow!(
            "backend_cidr must be a private IPv4 network in CIDR form, at most a \
             /{WIDEST_BACKEND_PREFIX} (192.0.2.0/23 style)"
        )
    };
    let (ip, bits) = cidr.split_once('/').ok_or_else(invalid)?;
    let ip: Ipv4Addr = ip.parse().map_err(|_| invalid())?;
    ensure!(
        !bits.is_empty() && bits.bytes().all(|b| b.is_ascii_digit()),
        invalid()
    );
    let prefix: u8 = bits.parse().map_err(|_| invalid())?;
    ensure!(
        (WIDEST_BACKEND_PREFIX..=32).contains(&prefix),
        "backend_cidr may be at most a /{WIDEST_BACKEND_PREFIX}"
    );
    let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
    let network = Ipv4Addr::from(u32::from(ip) & mask);
    ensure!(
        network == ip,
        "backend_cidr has host bits set: use {network}/{prefix}"
    );
    let last = Ipv4Addr::from(u32::from(ip) | !mask);
    ensure!(
        network.is_private() && last.is_private(),
        "backend_cidr must lie inside the private ranges (10.0.0.0/8, 172.16.0.0/12, \
         192.168.0.0/16)"
    );
    Ok((network, prefix))
}

/// Whether `addr` lies in the network `cidr` names (an invalid one holds
/// nothing).
pub fn contains(cidr: &str, addr: Ipv4Addr) -> bool {
    backend_network(cidr).is_ok_and(|(net, prefix)| {
        let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
        u32::from(addr) & mask == u32::from(net)
    })
}

fn dns(s: &str) -> bool {
    let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    !s.is_empty()
        && s.len() <= 63
        && valid(s.as_bytes()[0])
        && valid(s.as_bytes()[s.len() - 1])
        && s.bytes().all(|b| valid(b) || b == b'-')
}

fn digest(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// A guest's way to Studio, as the settings may name it: http or https, a
/// host, no user, query or fragment, nothing the URL parser would quietly
/// drop (whitespace).
fn gateway(url: &str) -> Result<reqwest::Url> {
    let invalid = "the gateway URL must be http(s) with a host and no user, query or fragment";
    ensure!(!url.contains(char::is_whitespace), invalid);
    let parsed = reqwest::Url::parse(url).map_err(|_| anyhow!(invalid))?;
    ensure!(
        matches!(parsed.scheme(), "http" | "https")
            && parsed.host_str().is_some_and(|h| !h.is_empty())
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none(),
        invalid
    );
    Ok(parsed)
}

impl Settings {
    /// The base a guest's Studio URLs move onto ([`crate::driver::guest_env`]),
    /// checked for a launch; `None` leaves them as the backend wrote them.
    /// Where the edition guarantees closed session egress (`closed`) it is
    /// required, and its host must be an IPv4 address the guest's egress
    /// reaches on its port: the backend's address, or an entry of the list
    /// ([`crate::egress::reaches`]). A host name is refused there: neither the
    /// security group nor the guest's firewall matches a name, and the guest
    /// may not reach a resolver.
    pub fn guest_gateway(&self, closed: bool) -> Result<Option<String>> {
        let Some(url) = self.gateway_url.as_deref() else {
            ensure!(
                !closed,
                "VM sessions need a gateway URL on this installation: the address a virtual \
                 machine reaches Studio's session API on (gateway_url on the Virtual machines \
                 screen)"
            );
            return Ok(None);
        };
        let parsed = gateway(url)?;
        if closed {
            let host = parsed
                .host_str()
                .and_then(|h| h.parse::<Ipv4Addr>().ok())
                .ok_or_else(|| {
                    anyhow!(
                        "with closed session egress the gateway URL must name an IPv4 address, \
                         not a host name"
                    )
                })?;
            let port = parsed.port_or_known_default().unwrap_or(80);
            let allow = self.egress_allow.as_deref().unwrap_or_default();
            ensure!(
                crate::egress::reaches(host, port, self.backend_ip, allow),
                "the gateway URL {host}:{port} is outside the session egress: use the backend \
                 address or add a TCP entry for it to the egress allow-list"
            );
        }
        Ok(Some(url.trim_end_matches('/').to_owned()))
    }

    /// What a readiness report was made for: the settings without what does
    /// not change whether VMs can run (where sessions run, the report
    /// itself, GPU grants, standby targets). A report whose fingerprint
    /// differs is outdated ([`crate::readiness::guard`]).
    pub fn fingerprint(&self) -> String {
        let mut checked = self.clone();
        checked.runtime = SessionRuntime::Pods;
        checked.readiness = None;
        // Studio's own record, not a setting: a sync that finishes does not
        // outdate the report.
        checked.last_good_image = None;
        checked.gpu_organizations.clear();
        for size in checked.sizes.values_mut() {
            size.warm = 0;
        }
        let bytes = serde_json::to_vec(&checked).unwrap_or_default();
        ring::digest::digest(&ring::digest::SHA256, &bytes)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The backend's address, once known ([`Settings::backend_ip`]).
    pub fn backend(&self) -> Result<Ipv4Addr> {
        self.backend_ip.ok_or_else(|| {
            anyhow!(
                "VM sessions are not ready: the backend address is not known yet; run the \
                 readiness check on the Virtual machines screen (vm_check)"
            )
        })
    }

    /// The network the session port admits on the IDE's port: `backend_cidr`
    /// where it is set, else `backend_ip/32` ([`Settings::backend`]).
    pub fn backend_source(&self) -> Result<String> {
        match &self.backend_cidr {
            Some(cidr) => Ok(cidr.clone()),
            None => Ok(format!("{}/32", self.backend()?)),
        }
    }

    /// Whether a launch has everything it needs: [`Settings::validate`], and
    /// every value Studio derives resolved. The driver is built only then; a
    /// broken or unfinished VM configuration refuses only VM launches.
    pub fn launchable(&self) -> Result<()> {
        self.validate()?;
        self.backend()?;
        if let Provider::OpenStack { image, sha512, .. } = &self.provider {
            self.provider.cloud()?;
            // An image to boot: the one recorded, the chosen one, or the last
            // good one ([`crate::image_sync::effective_image`] picks).
            let known = match self.image_mode {
                ImageMode::Pinned => self.pinned_image.is_some(),
                ImageMode::FollowRelease => {
                    (image.is_some() && sha512.is_some()) || self.last_good_image.is_some()
                }
            };
            if !known {
                return Err(if image.is_some() {
                    not_ready("guest image checksum")
                } else {
                    not_ready("guest image")
                });
            }
        }
        Ok(())
    }

    /// The shape of what is set: saving takes settings Studio has not
    /// finished deriving ([`Settings::launchable`] is the launch's check).
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.backend_ip.is_none_or(|ip| ip.is_private()),
            "a private backend IPv4 address is required"
        );
        if let Some(cidr) = &self.backend_cidr {
            backend_network(cidr)?;
        }
        ensure!(self.workspace_gib > 0, "workspace size must be positive");
        ensure!(
            self.sizes.contains_key(&self.default_size),
            "unknown default size"
        );
        match &self.provider {
            Provider::OpenStack {
                auth_url,
                project,
                network,
                security_group,
                image,
                sha512,
                boot_gib,
                volume_type,
            } => {
                let url = reqwest::Url::parse(auth_url)?;
                // The kit's tests sign in to a fake cloud on the loopback.
                let test_loopback = cfg!(test) && url.host_str() == Some("127.0.0.1");
                ensure!(
                    (url.scheme() == "https" || test_loopback)
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none()
                        && url.host_str().is_some(),
                    "invalid identity endpoint"
                );
                ensure!(
                    [project, network, security_group, image]
                        .iter()
                        .all(|id| id.is_none_or(|id| !id.is_nil())),
                    "invalid cloud identifier"
                );
                ensure!(
                    sha512.as_deref().is_none_or(|hash| digest(hash, 128)),
                    "Glance requires a SHA-512 checksum"
                );
                ensure!(
                    (10..=2048).contains(boot_gib),
                    "root volume size must be 10 to 2048 GiB"
                );
                ensure!(
                    volume_type
                        .as_deref()
                        .is_none_or(|t| !t.trim().is_empty() && t.len() <= 255 && t.trim() == t),
                    "invalid volume type"
                );
            }
            Provider::KubeVirt {
                namespace,
                storage_class,
                image,
                egress_policy,
            } => {
                ensure!(
                    egress_policy
                        .as_deref()
                        .is_none_or(|p| p.len() <= 253 && p.split('.').all(dns)),
                    "invalid egress policy name"
                );
                ensure!(
                    dns(namespace)
                        && storage_class.len() <= 253
                        && storage_class.split('.').all(dns),
                    "invalid namespace or storage class"
                );
                ensure!(
                    image.split_once("@sha256:").is_some_and(|(name, hash)| {
                        !name.is_empty()
                            && name.contains('/')
                            && !name.contains('@')
                            && !name.contains(char::is_whitespace)
                            && digest(hash, 64)
                    }),
                    "containerDisk must be pinned by SHA-256"
                );
            }
        }
        for chosen in [&self.pinned_image, &self.last_good_image]
            .into_iter()
            .flatten()
        {
            ensure!(
                !chosen.image.is_nil() && digest(&chosen.sha512, 128),
                "a guest image needs a Glance ID and its SHA-512"
            );
        }
        if self.image_mode == ImageMode::Pinned {
            ensure!(
                matches!(self.provider, Provider::OpenStack { .. }),
                "a chosen guest image is for OpenStack clouds"
            );
            ensure!(
                self.pinned_image.is_some(),
                "image_mode pinned needs the chosen image (pinned_image)"
            );
        }
        if let Some(allow) = &self.egress_allow {
            crate::egress::validate(allow)?;
        }
        if let Some(url) = &self.gateway_url {
            gateway(url)?;
        }
        for (id, size) in &self.sizes {
            ensure!(
                dns(id) && size.vcpus > 0 && size.memory_gib > 0,
                "invalid size or resource quantity: size {id} needs vCPUs and memory, or a flavor \
                 Studio can read them from"
            );
            if let Some(image) = &size.windows_image {
                ensure!(size.warm == 0, "Windows uses cold starts");
                match self.provider {
                    Provider::OpenStack { .. } => ensure!(
                        Uuid::parse_str(image).is_ok_and(|id| !id.is_nil())
                            && size
                                .windows_sha512
                                .as_deref()
                                .is_some_and(|hash| digest(hash, 128)),
                        "Windows requires a Glance ID and checksum"
                    ),
                    Provider::KubeVirt { .. } => ensure!(
                        image
                            .split_once("@sha256:")
                            .is_some_and(|(name, hash)| name.contains('/')
                                && !name.contains('@')
                                && !name.contains(char::is_whitespace)
                                && digest(hash, 64)),
                        "Windows requires a pinned containerDisk"
                    ),
                }
            }
            match self.provider {
                Provider::OpenStack { .. } => ensure!(
                    size.flavor.as_ref().is_some_and(|f| !f.trim().is_empty()),
                    "missing flavor"
                ),
                Provider::KubeVirt { .. } if size.gpus > 0 => {
                    ensure!(
                        size.gpu_resource.as_deref().is_some_and(|r| r
                            .split_once('/')
                            .is_some_and(|(domain, name)| domain.split('.').all(dns) && dns(name))),
                        "missing GPU device resource"
                    );
                }
                Provider::KubeVirt { .. } => {}
            }
        }
        Ok(())
    }

    pub fn allowed_size(&self, id: &str, organization: Option<Uuid>) -> Result<&Size> {
        let size = self
            .sizes
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("unknown session size"))?;
        ensure!(
            size.gpus == 0 || organization.is_some_and(|org| self.gpu_organizations.contains(&org)),
            "GPU access has not been granted"
        );
        Ok(size)
    }
}

#[test]
fn gpu_grants_are_organization_specific_and_images_immutable() {
    let mut settings: Settings = serde_json::from_value(serde_json::json!({
        "backend_ip": "10.0.0.1", "default_size": "large", "workspace_gib": 20,
        "sizes": {"large": {"vcpus": 4, "memory_gib": 16, "gpus": 1, "warm": 0, "gpu_resource": "example.com/gpu"}},
        "gpu_organizations": [],
        "provider": {"driver": "kubevirt", "namespace": "sessions", "storage_class": "fast",
            "image": format!("registry.example.com/session@sha256:{}", "a".repeat(64))}
    })).unwrap();
    settings.validate().unwrap();
    let org = Uuid::from_u128(1);
    assert!(settings.allowed_size("large", Some(org)).is_err());
    settings.gpu_organizations.insert(org);
    assert!(settings.allowed_size("large", Some(org)).is_ok());
    assert!(settings.allowed_size("large", None).is_err());
    if let Provider::KubeVirt { image, .. } = &mut settings.provider {
        *image = "registry.example.com/session:latest".into();
    }
    assert!(settings.validate().is_err());
}

#[test]
fn container_disk_pins_are_required_for_both_guest_systems() {
    let mut settings = crate::fake::settings();
    let size = settings.sizes.get_mut("standard").unwrap();
    size.windows_image = Some(format!(
        "registry.example.com/windows@sha256:{}",
        "b".repeat(64)
    ));
    settings.validate().unwrap();
    for pin in [
        "latest".to_owned(),
        "a".repeat(63),
        "z".repeat(64),
        "A".repeat(64),
    ] {
        let invalid = format!("registry.example.com/guest@sha256:{pin}");
        let mut linux = settings.clone();
        if let Provider::KubeVirt { image, .. } = &mut linux.provider {
            *image = invalid.clone();
        }
        assert!(linux.validate().is_err());
        settings.sizes.get_mut("standard").unwrap().windows_image = Some(invalid);
        assert!(settings.validate().is_err());
        settings.sizes.get_mut("standard").unwrap().windows_image = None;
    }
}

#[test]
fn a_cloud_root_volume_has_a_size_and_an_optional_type() {
    let cloud = |extra: serde_json::Value| -> Settings {
        let mut provider = serde_json::json!({"driver": "openstack",
            "auth_url": "https://keystone.example.com/v3",
            "project": Uuid::from_u128(1), "network": Uuid::from_u128(2),
            "security_group": Uuid::from_u128(3), "image": Uuid::from_u128(4),
            "sha512": "a".repeat(128)});
        provider
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(serde_json::json!({
            "backend_ip": "10.0.0.1", "default_size": "standard", "workspace_gib": 20,
            "gpu_organizations": [],
            "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "gpus": 0, "warm": 0, "flavor": "m1"}},
            "provider": provider
        }))
        .unwrap()
    };
    let plain = cloud(serde_json::json!({}));
    plain.validate().unwrap();
    let Provider::OpenStack {
        boot_gib,
        volume_type,
        ..
    } = &plain.provider
    else {
        unreachable!()
    };
    assert_eq!(
        (*boot_gib, volume_type.as_deref()),
        (DEFAULT_BOOT_GIB, None)
    );
    assert!(
        serde_json::to_value(&plain).unwrap()["provider"]
            .get("volume_type")
            .is_none()
    );
    cloud(serde_json::json!({"boot_gib": 60, "volume_type": "standard"}))
        .validate()
        .unwrap();
    for bad in [
        serde_json::json!({"boot_gib": 0}),
        serde_json::json!({"boot_gib": 4096}),
        serde_json::json!({"volume_type": ""}),
        serde_json::json!({"volume_type": " standard"}),
    ] {
        assert!(cloud(bad).validate().is_err());
    }
}

#[test]
fn the_egress_list_and_policy_name_are_checked_with_the_settings() {
    let mut settings = crate::fake::settings();
    settings.validate().unwrap();
    assert!(
        serde_json::to_value(&settings)
            .unwrap()
            .get("egress_allow")
            .is_none()
    );
    settings.egress_allow = Some(
        serde_json::from_value(serde_json::json!([{"cidr": "0.0.0.0/0", "ports": [443]}])).unwrap(),
    );
    assert!(settings.validate().is_err());
    settings.egress_allow = Some(
        serde_json::from_value(serde_json::json!([{"cidr": "192.0.2.0/24", "ports": []}])).unwrap(),
    );
    assert!(settings.validate().is_err());
    settings.egress_allow = Some(vec![]);
    settings.validate().unwrap();
    if let Provider::KubeVirt { egress_policy, .. } = &mut settings.provider {
        *egress_policy = Some("Not A Name".into());
    }
    assert!(settings.validate().is_err());
    if let Provider::KubeVirt { egress_policy, .. } = &mut settings.provider {
        *egress_policy = Some("studio-session-egress".into());
    }
    settings.validate().unwrap();
}

#[test]
fn a_guest_gateway_url_is_http_with_a_host_and_nothing_else() {
    let mut settings = crate::fake::settings();
    for good in [
        "http://192.0.2.10:8091/cf",
        "https://studio-sessions.example.com/cf/",
    ] {
        settings.gateway_url = Some(good.into());
        settings.validate().unwrap();
    }
    for bad in [
        "ftp://192.0.2.10/cf",
        "http://user:pass@192.0.2.10:8091/cf",
        "http://user@192.0.2.10:8091/cf",
        "http://192.0.2.10:8091/cf?x=1",
        "http://192.0.2.10:8091/cf#x",
        "http://192.0.2.10:8091/c f",
        "http://192.0.2.10:8091/cf\n",
        "/cf",
        "file:///cf",
        "",
    ] {
        settings.gateway_url = Some(bad.into());
        assert!(settings.validate().is_err(), "{bad}");
    }
    // Unset, nothing is written: settings saved before the field still load.
    settings.gateway_url = None;
    assert!(
        serde_json::to_value(&settings)
            .unwrap()
            .get("gateway_url")
            .is_none()
    );
}

#[test]
fn closed_egress_requires_a_guest_gateway_the_egress_reaches() {
    let mut settings = crate::fake::settings();
    // Open egress: optional, and a host name is fine.
    assert_eq!(settings.guest_gateway(false).unwrap(), None);
    settings.gateway_url = Some("https://studio-sessions.example.com/cf/".into());
    assert_eq!(
        settings.guest_gateway(false).unwrap().as_deref(),
        Some("https://studio-sessions.example.com/cf")
    );
    // Closed: required, an IPv4 address, inside the egress.
    settings.gateway_url = None;
    let missing = settings.guest_gateway(true).unwrap_err().to_string();
    assert!(missing.contains("gateway URL"), "{missing}");
    settings.gateway_url = Some("https://studio-sessions.example.com/cf".into());
    assert!(settings.guest_gateway(true).is_err());
    // The backend's own address passes on any port.
    settings.gateway_url = Some("http://10.0.0.1:8091/cf".into());
    assert_eq!(
        settings.guest_gateway(true).unwrap().as_deref(),
        Some("http://10.0.0.1:8091/cf")
    );
    // Another address only with a TCP entry on its port.
    settings.gateway_url = Some("http://192.0.2.10:8091/cf".into());
    let outside = settings.guest_gateway(true).unwrap_err().to_string();
    assert!(outside.contains("outside the session egress"), "{outside}");
    settings.egress_allow = Some(
        serde_json::from_value(serde_json::json!([{"cidr": "192.0.2.0/24", "ports": [443]}]))
            .unwrap(),
    );
    assert!(settings.guest_gateway(true).is_err());
    settings.egress_allow = Some(
        serde_json::from_value(serde_json::json!([{"cidr": "192.0.2.0/24", "ports": [8091]}]))
            .unwrap(),
    );
    settings.guest_gateway(true).unwrap();
    // https without a port is checked on 443.
    settings.gateway_url = Some("https://192.0.2.10/cf".into());
    assert!(settings.guest_gateway(true).is_err());
}

#[test]
fn settings_stored_before_setup_from_studio_still_load_and_launch() {
    // Every field as the screen used to require it.
    let old = serde_json::json!({
        "backend_ip": "10.0.0.1", "default_size": "standard", "workspace_gib": 20,
        "gpu_organizations": [],
        "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "gpus": 0, "warm": 1, "flavor": "m1",
            "windows_image": null, "windows_sha512": null, "gpu_resource": null}},
        "provider": {"driver": "openstack", "auth_url": "https://keystone.example.com/v3",
            "project": Uuid::from_u128(1), "network": Uuid::from_u128(2),
            "security_group": Uuid::from_u128(3), "image": Uuid::from_u128(4),
            "sha512": "a".repeat(128), "boot_gib": 40},
        "gateway_url": "http://192.0.2.10:8091/cf", "runtime": "vms"
    });
    let settings: Settings = serde_json::from_value(old).unwrap();
    settings.launchable().unwrap();
    assert_eq!(settings.runtime, SessionRuntime::Vms);
    assert!(settings.readiness.is_none());
    // A KubeVirt document too.
    crate::fake::settings().launchable().unwrap();
}

#[test]
fn unset_derived_values_save_but_do_not_launch() {
    let settings: Settings = serde_json::from_value(serde_json::json!({
        "default_size": "standard",
        "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "flavor": "m1"}},
        "provider": {"driver": "openstack", "auth_url": "https://keystone.example.com/v3"}
    }))
    .unwrap();
    settings.validate().unwrap();
    assert_eq!(settings.workspace_gib, DEFAULT_WORKSPACE_GIB);
    let missing = settings.launchable().unwrap_err().to_string();
    assert!(missing.contains("backend address"), "{missing}");
    let mut with_backend = settings.clone();
    with_backend.backend_ip = Some(Ipv4Addr::new(10, 0, 0, 1));
    let missing = with_backend.launchable().unwrap_err().to_string();
    assert!(
        missing.contains("network") && missing.contains("vm_check"),
        "{missing}"
    );
    // Nothing unset is written back.
    let written = serde_json::to_value(&settings).unwrap();
    assert!(written.get("backend_ip").is_none());
    assert!(written["provider"].get("image").is_none());
    // A size without numbers waits for its flavor; without either it is invalid.
    let mut bare = settings.clone();
    bare.sizes.get_mut("standard").unwrap().vcpus = 0;
    assert!(bare.validate().is_err());
}

#[test]
fn a_backend_network_is_private_canonical_and_at_most_a_slash_16() {
    let mut settings = crate::fake::settings();
    for good in [
        "10.0.30.0/23",
        "192.168.0.0/16",
        "172.16.4.0/24",
        "10.0.0.1/32",
    ] {
        settings.backend_cidr = Some(good.into());
        settings.validate().unwrap();
        assert_eq!(settings.backend_source().unwrap(), good);
    }
    for bad in [
        "10.0.0.0/8",
        "10.0.31.0/23",
        "198.51.100.0/24",
        "192.0.2.0/24",
        "10.0.0.0",
        "10.0.0.0/",
        "10.0.0.0/+24",
        "10.0.0.0/33",
        "fd00::/64",
        "",
    ] {
        settings.backend_cidr = Some(bad.into());
        assert!(settings.validate().is_err(), "{bad}");
    }
    let host_bits = backend_network("10.0.31.180/23").unwrap_err().to_string();
    assert!(host_bits.contains("10.0.30.0/23"), "{host_bits}");
    assert!(contains("10.0.30.0/23", Ipv4Addr::new(10, 0, 31, 180)));
    assert!(!contains("10.0.30.0/23", Ipv4Addr::new(10, 0, 32, 1)));
    // Unset: the backend's own address, and nothing written.
    settings.backend_cidr = None;
    assert_eq!(settings.backend_source().unwrap(), "10.0.0.1/32");
    assert!(
        serde_json::to_value(&settings)
            .unwrap()
            .get("backend_cidr")
            .is_none()
    );
}

#[test]
fn a_last_good_or_chosen_image_is_enough_to_launch_and_a_chosen_one_is_checked() {
    let mut settings: Settings = serde_json::from_value(serde_json::json!({
        "backend_ip": "10.0.0.1", "default_size": "standard",
        "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "flavor": "m1"}},
        "provider": {"driver": "openstack", "auth_url": "https://keystone.example.com/v3",
            "network": Uuid::from_u128(2), "security_group": Uuid::from_u128(3)}
    }))
    .unwrap();
    let missing = settings.launchable().unwrap_err().to_string();
    assert!(missing.contains("guest image"), "{missing}");
    let image = GuestImage {
        image: Uuid::from_u128(4),
        sha512: "a".repeat(128),
        artifact: None,
        revision: Some("0123456789abcdef".into()),
        cloud: None,
    };
    assert_eq!(image.release(), "sha-0123456789ab");
    // The last good image boots while the release's is not there.
    settings.last_good_image = Some(image.clone());
    settings.launchable().unwrap();
    // Pinned needs its image, and only on OpenStack.
    settings.image_mode = ImageMode::Pinned;
    assert!(settings.validate().is_err());
    settings.pinned_image = Some(image.clone());
    settings.launchable().unwrap();
    settings.pinned_image = Some(GuestImage {
        sha512: "short".into(),
        ..image
    });
    assert!(settings.validate().is_err());
    // Following the release is the default and is not written.
    settings.image_mode = ImageMode::FollowRelease;
    settings.pinned_image = None;
    settings.last_good_image = None;
    let written = serde_json::to_value(&settings).unwrap();
    assert!(written.get("image_mode").is_none() && written.get("pinned_image").is_none());
}
