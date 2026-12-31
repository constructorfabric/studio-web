//! What an OpenStack project offers, read with the application credential
//! alone: the project, its networks, flavors, volume types and quotas
//! (ADR-0096 amendment 2026-12-29). The Virtual machines screen and
//! `vm_discover` offer these by name; [`derive`] fills the network where the
//! project has one, the volume type ([`pick_volume_type`]) and sizes from
//! flavors. The `volume_type` readiness check ([`VolumeTypeCheck`]) holds a
//! launch to a type with quota left.

use std::collections::BTreeMap;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use crate::openstack::Catalog;
use crate::readiness::{Check, Context, Probe, Registration};
use crate::settings::{Provider, Settings, Size};

#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmCloudProject {
    pub id: String,
    pub name: String,
}

#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmCloudSubnet {
    pub id: String,
    pub name: String,
    pub cidr: String,
    pub ip_version: u8,
}

#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmCloudNetwork {
    pub id: String,
    pub name: String,
    /// Shared with other projects by the cloud.
    pub shared: bool,
    pub subnets: Vec<VmCloudSubnet>,
}

#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmCloudFlavor {
    pub id: String,
    pub name: String,
    pub vcpus: u16,
    pub memory_gib: u32,
    pub disk_gib: u32,
    /// No local disk: the server must boot from a volume, which is how
    /// Studio always starts one (the root volume), so the flavor is fine.
    pub boot_from_volume: bool,
}

#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmCloudVolumeType {
    pub id: String,
    pub name: String,
    /// GiB the project may still allocate of this type; absent: unlimited,
    /// or the cloud does not tell the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gib_left: Option<i64>,
    /// The cloud's default type: what a volume gets when none is named.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

/// What is left of the project's quotas; absent: unlimited or not told.
#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VmCloudQuotas {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cores_left: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_gib_left: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instances_left: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_gib_left: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volumes_left: Option<i64>,
}

/// The project as the credential sees it.
#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmCloudDiscovery {
    pub project: VmCloudProject,
    pub networks: Vec<VmCloudNetwork>,
    /// Smallest first.
    pub flavors: Vec<VmCloudFlavor>,
    /// By name; a type with no quota left is not offered.
    pub volume_types: Vec<VmCloudVolumeType>,
    pub quotas: VmCloudQuotas,
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// `limit - used`, or `None` for an unlimited (`-1`) or absent limit.
fn left(limit: &Value, used: &Value) -> Option<i64> {
    let limit = limit.as_i64().filter(|l| *l >= 0)?;
    Some(limit - used.as_i64().unwrap_or(0))
}

/// Read what the project offers. Networks and flavors must answer; volume
/// types and quotas are what the cloud tells a project member, often less.
pub async fn discover(cloud: &Catalog<'_>) -> Result<VmCloudDiscovery> {
    let (project_id, project_name) = cloud.project.clone();
    let subnets = cloud.get("network", "subnets").await?;
    let mut by_network: BTreeMap<String, Vec<VmCloudSubnet>> = BTreeMap::new();
    for s in subnets["subnets"].as_array().into_iter().flatten() {
        by_network
            .entry(text(&s["network_id"]))
            .or_default()
            .push(VmCloudSubnet {
                id: text(&s["id"]),
                name: text(&s["name"]),
                cidr: text(&s["cidr"]),
                ip_version: s["ip_version"].as_u64().unwrap_or(4) as u8,
            });
    }
    let networks = cloud.get("network", "networks").await?;
    let networks = networks["networks"]
        .as_array()
        .into_iter()
        .flatten()
        // An external (provider) network is where floating addresses come
        // from, never a place for a session's port.
        .filter(|n| n["router:external"] != true)
        .map(|n| {
            let id = text(&n["id"]);
            VmCloudNetwork {
                name: text(&n["name"]),
                shared: n["shared"] == true,
                subnets: by_network.remove(&id).unwrap_or_default(),
                id,
            }
        })
        .collect();
    let flavors = cloud.get("compute", "flavors/detail").await?;
    let mut flavors: Vec<VmCloudFlavor> = flavors["flavors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["OS-FLV-DISABLED:disabled"] != true)
        .map(|f| {
            let disk = f["disk"].as_u64().unwrap_or(0) as u32;
            VmCloudFlavor {
                id: text(&f["id"]),
                name: text(&f["name"]),
                vcpus: f["vcpus"].as_u64().unwrap_or(0).min(u16::MAX.into()) as u16,
                memory_gib: (f["ram"].as_u64().unwrap_or(0) / 1024) as u32,
                disk_gib: disk,
                boot_from_volume: disk == 0,
            }
        })
        .collect();
    flavors.sort_by(|a, b| (a.vcpus, a.memory_gib, &a.name).cmp(&(b.vcpus, b.memory_gib, &b.name)));
    let volume_types = offered(volume_types(cloud).await);
    let compute = cloud.get("compute", "limits").await.unwrap_or_default();
    let compute = &compute["limits"]["absolute"];
    let volume = cloud.get("volumev3", "limits").await.unwrap_or_default();
    let volume = &volume["limits"]["absolute"];
    let quotas = VmCloudQuotas {
        cores_left: left(&compute["maxTotalCores"], &compute["totalCoresUsed"]),
        memory_gib_left: left(&compute["maxTotalRAMSize"], &compute["totalRAMUsed"])
            .map(|mib| mib / 1024),
        instances_left: left(
            &compute["maxTotalInstances"],
            &compute["totalInstancesUsed"],
        ),
        volume_gib_left: left(
            &volume["maxTotalVolumeGigabytes"],
            &volume["totalGigabytesUsed"],
        ),
        volumes_left: left(&volume["maxTotalVolumes"], &volume["totalVolumesUsed"]),
    };
    Ok(VmCloudDiscovery {
        project: VmCloudProject {
            id: project_id.to_string(),
            name: project_name,
        },
        networks,
        flavors,
        volume_types,
        quotas,
    })
}

/// Every volume type the project sees, by name, with what is left of its
/// quota and which one is the cloud's default.
pub async fn volume_types(cloud: &Catalog<'_>) -> Vec<VmCloudVolumeType> {
    let project_id = cloud.project.0;
    let quota = cloud
        .get(
            "volumev3",
            &format!("os-quota-sets/{project_id}?usage=true"),
        )
        .await
        .unwrap_or_default();
    let types = cloud.get("volumev3", "types").await.unwrap_or_default();
    let default = cloud
        .get("volumev3", "types/default")
        .await
        .unwrap_or_default();
    read_volume_types(&types, &quota, &default)
}

/// [`volume_types`] from Cinder's answers: the type list, the quota set with
/// usage, and the default type.
fn read_volume_types(types: &Value, quota: &Value, default: &Value) -> Vec<VmCloudVolumeType> {
    let quota_set = &quota["quota_set"];
    let default = &default["volume_type"];
    let mut types: Vec<VmCloudVolumeType> = types["volume_types"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let name = text(&t["name"]);
            let quota = &quota_set[format!("gigabytes_{name}")];
            let id = text(&t["id"]);
            VmCloudVolumeType {
                default: (!id.is_empty() && text(&default["id"]) == id)
                    || (!name.is_empty() && text(&default["name"]) == name),
                gib_left: left(&quota["limit"], &quota["in_use"]),
                id,
                name,
            }
        })
        .collect();
    types.sort_by(|a, b| a.name.cmp(&b.name));
    types
}

/// The types a volume can still be made of: none with no quota left.
pub fn offered(types: Vec<VmCloudVolumeType>) -> Vec<VmCloudVolumeType> {
    types
        .into_iter()
        .filter(|t| t.gib_left.is_none_or(|left| left > 0))
        .collect()
}

/// The volume type Studio picks among `offered` ones: the only one; else the
/// cloud's default; else one named like `standard`; else the first by name.
pub fn pick_volume_type(offered: &[VmCloudVolumeType]) -> Option<&VmCloudVolumeType> {
    if let [only] = offered {
        return Some(only);
    }
    let mut by_name: Vec<&VmCloudVolumeType> = offered.iter().collect();
    by_name.sort_by(|a, b| a.name.cmp(&b.name));
    by_name
        .iter()
        .find(|t| t.default)
        .or_else(|| {
            by_name
                .iter()
                .find(|t| t.name.to_ascii_lowercase().contains("standard"))
        })
        .or_else(|| by_name.first())
        .copied()
}

impl VmCloudDiscovery {
    /// The flavor a size names, by id or by name.
    pub fn flavor(&self, reference: &str) -> Option<&VmCloudFlavor> {
        self.flavors
            .iter()
            .find(|f| f.id == reference)
            .or_else(|| self.flavors.iter().find(|f| f.name == reference))
    }

    /// Sizes to start with: `standard`, the smallest flavor with 4 vCPUs and
    /// 8 GiB (else the largest), and `large`, the smallest with 8 vCPUs and
    /// 16 GiB when the cloud has a different one.
    pub fn proposed_sizes(&self) -> BTreeMap<String, Size> {
        let fits = |cpus: u16, mem: u32| {
            self.flavors
                .iter()
                .find(|f| f.vcpus >= cpus && f.memory_gib >= mem)
        };
        let size = |f: &VmCloudFlavor| Size {
            vcpus: f.vcpus,
            memory_gib: f.memory_gib,
            gpus: 0,
            warm: 0,
            flavor: Some(f.id.clone()),
            windows_image: None,
            windows_sha512: None,
            gpu_resource: None,
        };
        let usable = |f: &&VmCloudFlavor| f.vcpus > 0 && f.memory_gib > 0;
        let mut sizes = BTreeMap::new();
        let Some(standard) = fits(4, 8).or_else(|| self.flavors.iter().rev().find(usable)) else {
            return sizes;
        };
        sizes.insert("standard".to_owned(), size(standard));
        if let Some(large) = fits(8, 16).filter(|f| f.id != standard.id) {
            sizes.insert("large".to_owned(), size(large));
        }
        sizes
    }

    /// Sizes naming a flavor without vCPUs or memory take them from it.
    pub fn fill_sizes(&self, sizes: &mut BTreeMap<String, Size>) {
        for size in sizes.values_mut() {
            if size.vcpus > 0 && size.memory_gib > 0 {
                continue;
            }
            if let Some(f) = size.flavor.as_deref().and_then(|r| self.flavor(r)) {
                if size.vcpus == 0 {
                    size.vcpus = f.vcpus;
                }
                if size.memory_gib == 0 {
                    size.memory_gib = f.memory_gib;
                }
            }
        }
    }
}

/// Fill what discovery answers alone: the project (the credential's), the
/// network where the project has exactly one, a volume type with quota left
/// ([`pick_volume_type`]), and sizes from flavors. A value already set stays.
pub fn derive(
    provider: &mut Provider,
    sizes: &mut BTreeMap<String, Size>,
    found: &VmCloudDiscovery,
) {
    if let Provider::OpenStack {
        project,
        network,
        volume_type,
        ..
    } = provider
    {
        *project = found.project.id.parse::<Uuid>().ok();
        if network.is_none()
            && let [only] = found.networks.as_slice()
        {
            *network = only.id.parse().ok();
        }
        if volume_type.is_none() {
            *volume_type = pick_volume_type(&found.volume_types).map(|t| t.name.clone());
        }
    }
    if sizes.is_empty() {
        *sizes = found.proposed_sizes();
    }
    found.fill_sizes(sizes);
}

/// What the `volume_type` check finds of the settings' type among every
/// type the project sees: the type to record (picked when none is set), and
/// the check's answer.
fn volume_type_check(
    configured: Option<&str>,
    all: &[VmCloudVolumeType],
    boot_gib: u32,
) -> (Check, Option<String>) {
    const ID: &str = "volume_type";
    let left = |t: &VmCloudVolumeType| {
        t.gib_left.map_or("no quota limit told".to_owned(), |l| {
            format!("{l} GiB left")
        })
    };
    let usable = offered(all.to_vec());
    let choices = || {
        if usable.is_empty() {
            "none has quota left; ask the cloud's administrators for volume quota (gigabytes_<type>)"
                .to_owned()
        } else {
            format!(
                "one with quota left: {}",
                usable
                    .iter()
                    .map(|t| format!("{} ({})", t.name, left(t)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    };
    let Some(name) = configured else {
        if all.is_empty() {
            return (
                Check::pass(
                    ID,
                    "the cloud lists no volume types to the project: volumes take its default",
                ),
                None,
            );
        }
        return match pick_volume_type(&usable) {
            Some(t) => (
                Check::pass(ID, format!("volume type {} picked ({})", t.name, left(t))),
                Some(t.name.clone()),
            ),
            None => (
                Check::fail(
                    ID,
                    "no volume type has quota left in the project",
                    "Ask the cloud's administrators for volume quota (gigabytes_<type>) on a \
                     volume type, then check again",
                ),
                None,
            ),
        };
    };
    match all.iter().find(|t| t.name == name) {
        None if all.is_empty() => (
            Check::pass(
                ID,
                format!("volume type {name} (the cloud does not list its types to the project)"),
            ),
            None,
        ),
        None => (
            Check::fail(
                ID,
                format!("volume type {name} is not offered to the project"),
                format!("Choose {} (volume_type under Advanced)", choices()),
            ),
            None,
        ),
        Some(t) if t.gib_left.is_some_and(|l| l <= 0) => (
            Check::fail(
                ID,
                format!("volume type {name} has no quota"),
                format!(
                    "Choose {} (volume_type under Advanced), or ask for more of its quota \
                     (gigabytes_{name})",
                    choices()
                ),
            ),
            None,
        ),
        Some(t) if t.gib_left.is_some_and(|l| l < i64::from(boot_gib)) => (
            Check::fail(
                ID,
                format!(
                    "volume type {name} has {} GiB left, less than one {boot_gib} GiB root volume",
                    t.gib_left.unwrap_or_default()
                ),
                format!(
                    "Choose {} (volume_type under Advanced), lower boot_gib, or ask for more of \
                     its quota (gigabytes_{name})",
                    choices()
                ),
            ),
            None,
        ),
        Some(t) => (
            Check::pass(ID, format!("volume type {name} ({})", left(t))),
            None,
        ),
    }
}

/// `volume_type` (order 50): the root and workspace volumes' type has quota
/// left in the project; with none set, Studio picks one
/// ([`pick_volume_type`]) and records it, so the probe and launches always
/// name a type rather than take a cloud default the project may have no
/// quota for.
pub(crate) struct VolumeTypeCheck;

#[async_trait]
impl Probe for VolumeTypeCheck {
    fn id(&self) -> &'static str {
        "volume_type"
    }
    fn applies(&self, settings: &Settings) -> bool {
        matches!(settings.provider, Provider::OpenStack { .. })
    }
    async fn run(&self, ctx: &mut Context) -> Check {
        let all = match ctx.cloud().await {
            Ok(cloud) => volume_types(&cloud).await,
            Err(e) => {
                return Check::fail(
                    "volume_type",
                    format!("{e:#}"),
                    "Check the identity URL and the application credential (Cloud, or vm_connect)",
                );
            }
        };
        let Provider::OpenStack {
            volume_type,
            boot_gib,
            ..
        } = &mut ctx.settings.provider
        else {
            unreachable!("applies to OpenStack settings only")
        };
        let (check, picked) = volume_type_check(volume_type.as_deref(), &all, *boot_gib);
        if let Some(picked) = picked {
            *volume_type = Some(picked);
        }
        check
    }
}

inventory::submit! { Registration { order: 50, probe: &VolumeTypeCheck } }

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_fake_cloud_is_discovered_by_name_with_what_is_left() {
        let (local, _) = crate::fake::server().await;
        let http = crate::driver::client().build().unwrap();
        let cloud = crate::openstack::sign_in(
            &http,
            &format!("{local}/v3"),
            &("id".into(), "secret".into()),
        )
        .await
        .unwrap();
        let found = discover(&cloud).await.unwrap();
        assert_eq!(
            found.project,
            VmCloudProject {
                id: crate::fake::PROJECT.to_string(),
                name: "studio".into()
            }
        );
        // The external network is left out; the subnet joins its network.
        assert_eq!(found.networks.len(), 1);
        assert_eq!(found.networks[0].name, "sessions");
        assert_eq!(found.networks[0].subnets[0].cidr, "192.0.2.0/24");
        // Smallest first, disabled left out, zero-disk marked.
        assert_eq!(
            found
                .flavors
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["m1.small", "m1.standard", "m1.large"]
        );
        assert!(found.flavors[1].boot_from_volume);
        assert!(!found.flavors[0].boot_from_volume);
        assert_eq!(found.flavors[2].memory_gib, 16);
        assert_eq!(found.volume_types.len(), 1);
        assert_eq!(found.volume_types[0].name, "ssd");
        assert_eq!(found.volume_types[0].gib_left, Some(300));
        assert_eq!(found.quotas.cores_left, Some(16));
        assert_eq!(found.quotas.memory_gib_left, Some(32));
        assert_eq!(found.quotas.instances_left, None);
        assert_eq!(found.quotas.volume_gib_left, Some(400));
    }

    fn flavor(id: &str, vcpus: u16, memory_gib: u32) -> VmCloudFlavor {
        VmCloudFlavor {
            id: id.into(),
            name: format!("{id}-name"),
            vcpus,
            memory_gib,
            disk_gib: 0,
            boot_from_volume: true,
        }
    }

    fn found(flavors: Vec<VmCloudFlavor>, networks: usize, types: usize) -> VmCloudDiscovery {
        VmCloudDiscovery {
            project: VmCloudProject {
                id: Uuid::from_u128(1).to_string(),
                name: "p".into(),
            },
            networks: (0..networks)
                .map(|n| VmCloudNetwork {
                    id: Uuid::from_u128(10 + n as u128).to_string(),
                    name: format!("n{n}"),
                    shared: false,
                    subnets: vec![],
                })
                .collect(),
            flavors,
            volume_types: (0..types)
                .map(|n| VmCloudVolumeType {
                    id: n.to_string(),
                    name: format!("t{n}"),
                    gib_left: None,
                    default: false,
                })
                .collect(),
            quotas: VmCloudQuotas::default(),
        }
    }

    fn cloud() -> Provider {
        serde_json::from_value(
            serde_json::json!({"driver":"openstack","auth_url":"https://keystone.example.com/v3"}),
        )
        .unwrap()
    }

    #[test]
    fn a_single_network_and_volume_type_are_picked_and_sizes_proposed() {
        let mut provider = cloud();
        let mut sizes = BTreeMap::new();
        let d = found(
            vec![flavor("a", 2, 4), flavor("b", 4, 8), flavor("c", 8, 32)],
            1,
            1,
        );
        derive(&mut provider, &mut sizes, &d);
        let Provider::OpenStack {
            project,
            network,
            volume_type,
            ..
        } = &provider
        else {
            unreachable!()
        };
        assert_eq!(*project, Some(Uuid::from_u128(1)));
        assert_eq!(*network, Some(Uuid::from_u128(10)));
        assert_eq!(volume_type.as_deref(), Some("t0"));
        assert_eq!(sizes["standard"].flavor.as_deref(), Some("b"));
        assert_eq!((sizes["large"].vcpus, sizes["large"].memory_gib), (8, 32));
    }

    #[test]
    fn several_networks_are_left_to_the_administrator_and_set_values_stay() {
        let mut provider = cloud();
        let mut sizes = BTreeMap::new();
        derive(
            &mut provider,
            &mut sizes,
            &found(vec![flavor("a", 2, 4)], 2, 2),
        );
        let Provider::OpenStack {
            network,
            volume_type,
            ..
        } = &provider
        else {
            unreachable!()
        };
        // Two networks wait for the administrator; of two volume types with
        // quota the first by name is picked.
        assert_eq!((*network, volume_type.as_deref()), (None, Some("t0")));
        // Only a small flavor: it is the standard size, and no large one.
        assert_eq!(sizes.keys().collect::<Vec<_>>(), ["standard"]);
        // A size with a flavor and no numbers takes them; numbers set stay.
        sizes.insert(
            "custom".into(),
            serde_json::from_value(serde_json::json!({"flavor":"a-name"})).unwrap(),
        );
        sizes.insert(
            "fixed".into(),
            serde_json::from_value(serde_json::json!({"flavor":"a","vcpus":1,"memory_gib":2}))
                .unwrap(),
        );
        found(vec![flavor("a", 2, 4)], 1, 1).fill_sizes(&mut sizes);
        assert_eq!((sizes["custom"].vcpus, sizes["custom"].memory_gib), (2, 4));
        assert_eq!((sizes["fixed"].vcpus, sizes["fixed"].memory_gib), (1, 2));
    }

    fn kind(name: &str, gib_left: Option<i64>, default: bool) -> VmCloudVolumeType {
        VmCloudVolumeType {
            id: format!("id-{name}"),
            name: name.into(),
            gib_left,
            default,
        }
    }

    #[test]
    fn cinder_answers_are_read_with_quota_and_the_default_type() {
        // The first installation's project: `default` with no quota, two
        // types with 5000 GB each.
        let types = serde_json::json!({"volume_types": [
            {"id": "a", "name": "standard"}, {"id": "b", "name": "default"},
            {"id": "c", "name": "lowlatency16k"}]});
        let quota = serde_json::json!({"quota_set": {
            "gigabytes_default": {"limit": 0, "in_use": 0},
            "gigabytes_standard": {"limit": 5000, "in_use": 40},
            "gigabytes_lowlatency16k": {"limit": 5000, "in_use": 0}}});
        let default = serde_json::json!({"volume_type": {"id": "b", "name": "default"}});
        let all = read_volume_types(&types, &quota, &default);
        assert_eq!(
            all.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["default", "lowlatency16k", "standard"]
        );
        assert!(all[0].default && all[0].gib_left == Some(0));
        assert_eq!(all[2].gib_left, Some(4960));
        // The default has no quota: not offered; `standard` is picked.
        let usable = offered(all.clone());
        assert_eq!(
            usable.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["lowlatency16k", "standard"]
        );
        assert_eq!(pick_volume_type(&usable).unwrap().name, "standard");
        let mut provider = cloud();
        let mut sizes = BTreeMap::new();
        let mut d = found(vec![flavor("a", 4, 8)], 1, 0);
        d.volume_types = usable;
        derive(&mut provider, &mut sizes, &d);
        let Provider::OpenStack { volume_type, .. } = &provider else {
            unreachable!()
        };
        assert_eq!(volume_type.as_deref(), Some("standard"));
        // No default answer, no quota answer: every type offered, unlimited.
        let open = read_volume_types(&types, &Value::Null, &Value::Null);
        assert!(open.iter().all(|t| !t.default && t.gib_left.is_none()));
    }

    #[test]
    fn a_volume_type_is_picked_by_quota_default_then_name() {
        let pick = |types: Vec<VmCloudVolumeType>| {
            pick_volume_type(&offered(types)).map(|t| t.name.clone())
        };
        // One left with quota.
        assert_eq!(
            pick(vec![
                kind("default", Some(0), true),
                kind("fast", Some(10), false)
            ])
            .as_deref(),
            Some("fast")
        );
        // The cloud's default, when it has quota.
        assert_eq!(
            pick(vec![
                kind("a", None, false),
                kind("standard", None, false),
                kind("zeta", Some(5), true)
            ])
            .as_deref(),
            Some("zeta")
        );
        // Else one named like standard, else the first by name.
        assert_eq!(
            pick(vec![
                kind("b", None, false),
                kind("Standard-SSD", None, false)
            ])
            .as_deref(),
            Some("Standard-SSD")
        );
        assert_eq!(
            pick(vec![kind("c", None, false), kind("b", Some(1), false)]).as_deref(),
            Some("b")
        );
        assert_eq!(pick(vec![kind("default", Some(0), true)]), None);
        assert_eq!(pick(vec![]), None);
    }

    #[test]
    fn the_readiness_check_holds_launches_to_a_type_with_quota() {
        let all = vec![
            kind("default", Some(0), true),
            kind("lowlatency16k", Some(5000), false),
            kind("small", Some(10), false),
            kind("standard", Some(5000), false),
        ];
        // Unset: picked and recorded.
        let (check, picked) = volume_type_check(None, &all, 40);
        assert!(check.ok, "{check:?}");
        assert_eq!(picked.as_deref(), Some("standard"));
        // Set to one with no quota: said plainly, with the ones to choose.
        let (check, picked) = volume_type_check(Some("default"), &all, 40);
        assert!(!check.ok && picked.is_none());
        assert_eq!(check.detail, "volume type default has no quota");
        let fix = check.fix.unwrap();
        assert!(fix.contains("standard (5000 GiB left)"), "{fix}");
        // Less than one root volume left, or not in the project.
        let (check, _) = volume_type_check(Some("small"), &all, 40);
        assert!(
            !check.ok && check.detail.contains("10 GiB left"),
            "{check:?}"
        );
        let (check, _) = volume_type_check(Some("gone"), &all, 40);
        assert!(!check.ok && check.detail.contains("not offered"));
        // A good one passes and stays.
        let (check, picked) = volume_type_check(Some("lowlatency16k"), &all, 40);
        assert!(check.ok && picked.is_none(), "{check:?}");
        // Nothing has quota: nothing to pick.
        let (check, picked) = volume_type_check(None, &all[..1], 40);
        assert!(!check.ok && picked.is_none());
        // A cloud that lists no types: the cloud's default, as before.
        let (check, picked) = volume_type_check(None, &[], 40);
        assert!(check.ok && picked.is_none());
    }

    #[tokio::test]
    async fn the_check_signs_in_and_records_the_picked_type() {
        let (local, _) = crate::fake::server().await;
        let mut settings: Settings = serde_json::from_value(serde_json::json!({
            "default_size": "standard",
            "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "flavor": "m1"}},
            "provider": {"driver": "openstack", "auth_url": format!("{local}/v3")}
        }))
        .unwrap();
        let only = Registration {
            order: 50,
            probe: &VolumeTypeCheck,
        };
        let http = crate::driver::client().build().unwrap();
        settings = crate::readiness::run_with(
            &[&only],
            settings,
            Some(("id".into(), "secret".into())),
            http,
        )
        .await;
        let report = settings.readiness.clone().unwrap();
        assert!(report.checks[0].ok, "{report:?}");
        let Provider::OpenStack { volume_type, .. } = &settings.provider else {
            unreachable!()
        };
        assert_eq!(volume_type.as_deref(), Some("ssd"));
    }
}
