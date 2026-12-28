//! What an OpenStack project offers, read with the application credential
//! alone: the project, its networks, flavors, volume types and quotas
//! (ADR-0096 amendment 2026-12-29). The Virtual machines screen and
//! `vm_discover` offer these by name; [`derive`] fills what has a single
//! answer (the network, the volume type) and sizes from flavors.

use std::collections::BTreeMap;

use anyhow::Result;
use serde_json::Value;
use uuid::Uuid;

use crate::openstack::Catalog;
use crate::settings::{Provider, Size};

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
    let volume_quota = cloud
        .get(
            "volumev3",
            &format!("os-quota-sets/{project_id}?usage=true"),
        )
        .await
        .unwrap_or_default();
    let quota_set = &volume_quota["quota_set"];
    let volume_types = cloud.get("volumev3", "types").await.unwrap_or_default()["volume_types"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let name = text(&t["name"]);
            let quota = &quota_set[format!("gigabytes_{name}")];
            VmCloudVolumeType {
                id: text(&t["id"]),
                gib_left: left(&quota["limit"], &quota["in_use"]),
                name,
            }
        })
        .collect();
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
/// network and the volume type where the project has exactly one, and
/// sizes from flavors. A value already set stays.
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
        if volume_type.is_none()
            && let [only] = found.volume_types.as_slice()
        {
            *volume_type = Some(only.name.clone());
        }
    }
    if sizes.is_empty() {
        *sizes = found.proposed_sizes();
    }
    found.fill_sizes(sizes);
}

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
    fn several_choices_are_left_to_the_administrator_and_set_values_stay() {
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
        assert_eq!((*network, volume_type.as_deref()), (None, None));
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
}
