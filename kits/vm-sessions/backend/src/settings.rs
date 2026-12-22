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
    },
    KubeVirt {
        namespace: String,
        storage_class: String,
        image: String,
    },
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
            }
            Provider::KubeVirt {
                namespace,
                storage_class,
                image,
            } => {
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
