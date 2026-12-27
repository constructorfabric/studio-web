//! Non-secret administrator input. Credentials are deliberately outside this schema.
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub backend_ip: Ipv4Addr,
    pub default_size: String,
    pub sizes: BTreeMap<String, Size>,
    pub gpu_organizations: BTreeSet<Uuid>,
    pub workspace_gib: u32,
    pub provider: Provider,
    /// Where a session may open connections, beside the backend (#1224). Unset,
    /// the guest's egress stays open and the driver does not say it is closed;
    /// set, even empty, the guest drops everything else and the driver says
    /// egress is closed only when the runtime's own rules confine it to this
    /// list ([`crate::egress`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress_allow: Option<Vec<crate::egress::EgressRule>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub vcpus: u16,
    pub memory_gib: u32,
    pub gpus: u16,
    pub warm: u16,
    pub flavor: Option<String>,
    pub windows_image: Option<String>,
    pub windows_sha512: Option<String>,
    pub gpu_resource: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "driver", rename_all = "lowercase", deny_unknown_fields)]
pub enum Provider {
    OpenStack {
        auth_url: String,
        project: Uuid,
        network: Uuid,
        security_group: Uuid,
        image: Uuid,
        sha512: String,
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

impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.backend_ip.is_private(),
            "a private backend IPv4 address is required"
        );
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
                ensure!(
                    url.scheme() == "https"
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
                        .all(|id| !id.is_nil()),
                    "missing cloud identifier"
                );
                ensure!(digest(sha512, 128), "Glance requires a SHA-512 checksum");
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
        if let Some(allow) = &self.egress_allow {
            crate::egress::validate(allow)?;
        }
        for (id, size) in &self.sizes {
            ensure!(
                dns(id) && size.vcpus > 0 && size.memory_gib > 0,
                "invalid size or resource quantity"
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
