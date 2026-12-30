//! The VM network readiness check (#1341 B): one short-lived probe server
//! that tells a platform administrator whether VM sessions can work in this
//! cloud, and what to ask the infrastructure team for when they cannot.
//!
//! The probe boots, from the config drive alone (no metadata service), a
//! Python script ([`SCRIPT`]) that
//!
//! 1. listens on the session port (3003) and answers the backend's poll with
//!    the source address the backend's connection arrives from: the address
//!    the session security group must admit, after any NAT on the way
//!    (`backend_ip`);
//! 2. tries Studio's gateway URL and each `egress_allow` entry from the VM.
//!
//! Two readiness checks ([`crate::readiness`]) live here:
//!
//! - `security_group` (order 200): Studio's own session group,
//!   `studio-vm-sessions-<installation>`, created or reconciled and recorded
//!   in `provider.security_group`; a group the settings name otherwise is
//!   only checked, never changed.
//! - the network paths (order 500), answered as `backend_path` (the cloud
//!   API, the probe server, backend → VM on 3003, and the backend's address
//!   as the VM sees it, recorded in `backend_ip`: the detected address is
//!   what Studio's group admits), `gateway_path` (VM → Studio) and
//!   `egress_<n>`, one per allow-list entry, each with a fix, plus a
//!   plain-English request for the infrastructure team, without secrets
//!   ([`crate::readiness::Report::request`]).
//!
//! Choices:
//! - **Server**: the smallest enabled flavor with at least 1 GiB of memory
//!   (else at least 512 MiB), booted from a volume of the settings' volume
//!   type, deleted with the server. The image is the smallest active image
//!   of a cloud-init distribution the project sees (Ubuntu, Debian, Fedora,
//!   CentOS, Rocky, AlmaLinux, openSUSE, RHEL; never Windows or CirrOS):
//!   the script needs only cloud-init and Python 3 (cloud-init depends on
//!   it), and a small image boots in well under a minute. Only when the
//!   project has no such image does the probe boot from the guest image the
//!   settings pin (when Glance has it active); Cinder copies that image whole
//!   onto the boot volume.
//! - **A wait that fits the image**: five minutes plus a minute per 2 GiB of
//!   the image, at most 30 ([`crate::boot::Timing`]). While it waits the
//!   check says where the probe is (the boot volume being made from the
//!   image, the VM booting, the poll on 3003: [`Options::progress`]). A
//!   probe still building when the wait ends -- Cinder still copying the
//!   image, Nova still in BUILD -- is a slow cloud, not a broken network:
//!   `backend_path` is then a warning ([`Check::warn`]) that never blocks the
//!   runtime choice and asks the infrastructure team for nothing. Only a VM
//!   that is ACTIVE and still does not answer on 3003 is a network failure.
//! - **Its own security group**, `studio-vm-probe-<installation>`, tagged
//!   like the session group: ingress on 3003 from the private ranges (the
//!   backend's NAT'd address is what the probe is there to learn, so it
//!   cannot be the only one admitted; the poll needs a random token), and
//!   the session group's egress, so `gateway_path` and `egress_<n>` test the
//!   same paths a session gets.
//! - **Always cleaned up**: the server, its port and the group are deleted
//!   when the check ends, after its wait at most, on error too; a check
//!   first deletes what an interrupted earlier one left (tagged
//!   [`PROBE_TAG`]).
//! - **In the background**: a cloud boot outlasts an HTTP call, so the
//!   readiness `POST` starts the run and its `GET` reads it (one at a time
//!   per backend replica).
use std::net::Ipv4Addr;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::boot::{self, Timing};
use crate::egress::{EgressRule, Protocol};
use crate::openstack::{Catalog, CloudApi, root_volume, uuid};
use crate::readiness::{Check, Context, Probe, Progress, Registration};
use crate::security_group::{self as group, PROBE_TAG, Rule};
use crate::settings::{Provider, Settings};

/// The probe's script, written to the config drive.
pub const SCRIPT: &str = include_str!("probe.py");
/// The session port the probe listens on, as a session's IDE does.
pub const PORT: u16 = 3003;
/// Where the backend's NAT'd address may come from: the private ranges.
const PRIVATE: [&str; 4] = [
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "100.64.0.0/10",
];

/// The whole check's answer, before [`fold`] maps it onto the readiness
/// report's ids.
#[derive(Clone, Debug)]
pub struct Report {
    pub checks: Vec<Check>,
    /// The backend's address as the VM saw it.
    pub detected_backend_ip: Option<Ipv4Addr>,
    /// A request for the infrastructure team, plain English, no secrets.
    pub infrastructure_request: String,
}

/// What the probe needs of the settings: the one place they are read.
#[derive(Clone, Debug)]
pub struct Target {
    pub project: Option<Uuid>,
    pub network: Uuid,
    pub image: Option<Uuid>,
    pub boot_gib: u32,
    pub volume_type: Option<String>,
    pub backend_ip: Option<Ipv4Addr>,
    /// The network the session group admits instead of `backend_ip/32`.
    pub backend_cidr: Option<String>,
    pub gateway_url: Option<String>,
    pub egress_allow: Option<Vec<EgressRule>>,
}

impl Target {
    pub fn of(settings: &Settings) -> Result<Self> {
        let Provider::OpenStack {
            project,
            network,
            image,
            boot_gib,
            volume_type,
            ..
        } = &settings.provider
        else {
            bail!("the network check is for OpenStack")
        };
        Ok(Target {
            project: *project,
            network: network.ok_or_else(|| {
                anyhow!("no network is chosen: pick the session network under Advanced")
            })?,
            image: *image,
            boot_gib: *boot_gib,
            volume_type: volume_type.clone(),
            backend_ip: settings.backend_ip,
            backend_cidr: settings.backend_cidr.clone(),
            gateway_url: settings.gateway_url.clone(),
            egress_allow: settings.egress_allow.clone(),
        })
    }
}

/// Timing of one check; tests shorten it and point the poll at a stand-in.
pub struct Options {
    /// How long the probe may take to answer, from the image it boots.
    pub timing: Timing,
    pub poll_every: Duration,
    /// The base URL the poll reaches instead of `http://<fixed ip>:3003`.
    pub reach: Option<String>,
    pub cleanup_wait: Duration,
    /// Where the probe is, for the screen.
    pub progress: Progress,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            timing: Timing::REAL,
            poll_every: Duration::from_secs(5),
            reach: None,
            cleanup_wait: Duration::from_secs(120),
            progress: Progress::default(),
        }
    }
}

/// Marks the probe's own wait running out (as opposed to a cloud error).
const TIMEOUT: &str = "timeout";

/// One outbound test the script runs, and the check it belongs to.
#[derive(Debug, Serialize)]
struct Outbound {
    id: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
}

/// The outbound tests: the gateway URL, then each allow-list entry on each
/// port, `egress_<n>/<port>` (n from 1). An entry wider than one address is
/// not dialled (which address would answer is the operator's to say), and a
/// UDP entry only where it is DNS (port 53).
fn outbound(target: &Target) -> (Vec<Outbound>, Vec<(usize, String)>) {
    let mut tests = vec![];
    let mut skipped = vec![];
    if let Some(url) = &target.gateway_url {
        tests.push(Outbound {
            id: "gateway".into(),
            kind: "http",
            url: Some(url.clone()),
            host: None,
            port: None,
        });
    }
    for (n, entry) in target.egress_allow.iter().flatten().enumerate() {
        let n = n + 1;
        let Some(host) = entry.cidr.strip_suffix("/32") else {
            skipped.push((
                n,
                format!(
                    "{} is a network: not dialled, name one address to test it",
                    entry.cidr
                ),
            ));
            continue;
        };
        for port in &entry.ports {
            let kind = match (entry.protocol, port) {
                (Protocol::Tcp, _) => "tcp",
                (Protocol::Udp, 53) => "dns",
                (Protocol::Udp, _) => {
                    skipped.push((
                        n,
                        format!("udp {host}:{port} cannot be tested without a reply"),
                    ));
                    continue;
                }
            };
            tests.push(Outbound {
                id: format!("egress_{n}/{port}"),
                kind,
                url: None,
                host: Some(host.into()),
                port: Some(*port),
            });
        }
    }
    (tests, skipped)
}

/// The probe's config drive: the script, its config, and a command that
/// starts it as a transient unit (stopping the guest image's session agent,
/// which has nothing to start here).
fn user_data(token: &str, tests: &[Outbound]) -> String {
    let config = json!({"token": token, "port": PORT, "checks": tests});
    let file = |path: &str, mode: &str, content: &str| {
        json!({"path": path, "permissions": mode, "encoding": "b64",
            "content": STANDARD.encode(content)})
    };
    let start = "systemctl stop studio.service >/dev/null 2>&1; \
        systemd-run --unit=studio-probe /usr/bin/env python3 /run/studio-probe/probe.py \
        || (nohup python3 /run/studio-probe/probe.py >/dev/null 2>&1 &)";
    format!(
        "#cloud-config\n{}",
        json!({
            "write_files": [
                file("/run/studio-probe/probe.py", "0700", SCRIPT),
                file("/run/studio-probe/config.json", "0600", &config.to_string()),
            ],
            "runcmd": [["sh", "-c", start]],
        })
    )
}

fn token() -> Result<String> {
    let mut bytes = [0u8; 24];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .map_err(|_| anyhow!("no randomness"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The smallest enabled flavor that boots a cloud image.
pub(crate) fn flavor(list: &Value) -> Option<String> {
    let enabled: Vec<&Value> = list["flavors"]
        .as_array()?
        .iter()
        .filter(|f| f["OS-FLV-DISABLED:disabled"] != true && f["vcpus"].as_u64() >= Some(1))
        .collect();
    let smallest = |min_ram: u64| {
        enabled
            .iter()
            .filter(|f| f["ram"].as_u64().is_some_and(|r| r >= min_ram))
            .min_by_key(|f| (f["ram"].as_u64(), f["vcpus"].as_u64(), f["disk"].as_u64()))
            .and_then(|f| f["id"].as_str().map(str::to_owned))
    };
    smallest(1024).or_else(|| smallest(512))
}

const DISTRIBUTIONS: [&str; 8] = [
    "ubuntu", "debian", "fedora", "centos", "rocky", "alma", "opensuse", "rhel",
];

/// A cloud-init image the project sees: the smallest active one of a known
/// distribution, by name or `os_distro`. Studio's own images (the guest
/// image, whose hints name its distribution, and the upload probe: any image
/// with a `cf_studio_*` property) are not candidates. With its root volume's
/// size and what Cinder copies for it ([`boot::image_gib`]).
fn cloud_image(list: &Value) -> Option<(Uuid, u32, u64)> {
    list["images"]
        .as_array()?
        .iter()
        .filter(|i| i["status"] == "active")
        .filter(|i| {
            i.as_object()
                .is_some_and(|o| !o.keys().any(|k| k.starts_with("cf_studio_")))
        })
        .filter(|i| {
            let words = format!(
                "{} {}",
                i["name"].as_str().unwrap_or_default(),
                i["os_distro"].as_str().unwrap_or_default()
            )
            .to_ascii_lowercase();
            DISTRIBUTIONS.iter().any(|d| words.contains(d))
                && !words.contains("windows")
                && !words.contains("cirros")
        })
        .min_by_key(|i| i["size"].as_u64().unwrap_or(u64::MAX))
        .and_then(|i| {
            let id = i["id"].as_str()?.parse().ok()?;
            Some((id, volume_gib(i), boot::image_gib(i)))
        })
}

/// A probe's root volume: the image's own minimum, never under 10 GiB.
pub(crate) fn volume_gib(image: &Value) -> u32 {
    let gib = |bytes: Option<u64>| bytes.map_or(0, |b| b.div_ceil(1 << 30));
    let need = gib(image["virtual_size"].as_u64())
        .max(gib(image["size"].as_u64()))
        .max(image["min_disk"].as_u64().unwrap_or(0));
    u32::try_from(need).unwrap_or(u32::MAX).max(10)
}

/// What the probe made, kept outside the timed part so cleanup always runs.
#[derive(Default)]
struct Made {
    server: Option<String>,
    port: Option<Uuid>,
    group: Option<Uuid>,
}

/// How far the probe server came, as Nova last showed it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// Not created yet, or created and not read yet.
    #[default]
    Preparing,
    /// BUILD, Cinder making the boot volume from the image
    /// (`block_device_mapping`).
    Volume,
    /// BUILD otherwise: scheduled, spawning.
    Building,
    /// ACTIVE: the guest boots, the poll on 3003 waits for the script.
    Active,
}

impl Stage {
    /// Still on its way up: a wait running out here is the cloud's pace.
    fn booting(self) -> bool {
        self != Stage::Active
    }
}

/// What the probe saw.
#[derive(Default)]
struct Seen {
    fixed: Option<Ipv4Addr>,
    answer: Option<Value>,
    /// The probe booted from the guest image: no cloud-init image was found.
    from_guest: bool,
    stage: Stage,
    /// What Cinder copies for the image it boots, GiB.
    image_gib: u64,
    /// The wait it got for that image ([`Timing::within`]).
    wait: Option<Duration>,
}

fn probe_tags() -> Vec<String> {
    vec![
        PROBE_TAG.to_owned(),
        group::installation_tag(&group::installation()),
    ]
}

fn probe_name() -> String {
    format!("studio-vm-probe-{}", group::installation())
}

/// Delete what an interrupted earlier check left: servers tagged
/// [`PROBE_TAG`] with this installation's name, then the probe group.
async fn sweep(api: &Catalog<'_>, wait: Duration) {
    let name = probe_name();
    if let Ok(list) = api
        .get("compute", &format!("servers/detail?tags={PROBE_TAG}"))
        .await
    {
        for server in list["servers"].as_array().into_iter().flatten() {
            if server["name"] != name.as_str() {
                continue;
            }
            let left = Made {
                server: server["id"].as_str().map(str::to_owned),
                port: server["metadata"]["cf.studio.port_id"]
                    .as_str()
                    .and_then(|p| p.parse().ok()),
                group: None,
            };
            cleanup(api, left, wait).await;
        }
    }
    if let Ok(Some(old)) = group::find(api, &name, &probe_tags()).await
        && let Ok(id) = uuid(&old["id"])
    {
        let _ = group::remove(api, id, &probe_tags()).await;
    }
}

/// Delete the probe's server, then its port, then its group.
async fn cleanup(api: &Catalog<'_>, made: Made, wait: Duration) {
    if let Some(server) = &made.server {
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
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    if let Some(port) = made.port {
        let _ = api
            .call("network", Method::DELETE, &format!("ports/{port}"), None)
            .await;
    }
    if let Some(id) = made.group {
        let _ = group::remove(api, id, &probe_tags()).await;
    }
}

/// Boot the probe and poll it until it is done or the deadline passes.
async fn launch(
    api: &Catalog<'_>,
    target: &Target,
    options: &Options,
    made: &mut Made,
    seen: &mut Seen,
) -> Result<()> {
    let started = tokio::time::Instant::now();
    options.progress.set("starting the probe VM");
    let flavors = api.get("compute", "flavors/detail").await?;
    let flavor = flavor(&flavors)
        .ok_or_else(|| anyhow!("no enabled flavor with at least 512 MiB of memory"))?;
    // The probe only needs cloud-init and Python 3: a small distribution
    // image boots in seconds, while the guest image (16 GiB) is copied whole
    // onto every boot volume. The guest image is the fallback.
    let small = cloud_image(&api.get("image", "images?status=active&limit=200").await?);
    let (image, gib, image_gib) = match small {
        Some(found) => found,
        None => {
            let guest = match target.image {
                Some(id) => api
                    .call("image", Method::GET, &format!("images/{id}"), None)
                    .await?
                    .filter(|i| i["status"] == "active")
                    .map(|i| (id, target.boot_gib, boot::image_gib(&i))),
                None => None,
            };
            seen.from_guest = guest.is_some();
            guest.ok_or_else(|| {
                anyhow!(
                    "no image to boot the probe from: neither a cloud-init image (Ubuntu, \
                     Debian, ...) nor the Studio guest image is active in the project"
                )
            })?
        }
    };
    // The wait fits what Cinder copies onto the boot volume.
    let wait = options.timing.within(image_gib);
    seen.image_gib = image_gib;
    seen.wait = Some(wait);
    let until = started + wait;
    let minutes = boot::minutes(wait);
    // The probe's group: ingress from the private ranges, the session egress.
    let gateway = target
        .gateway_url
        .as_deref()
        .filter(|_| target.egress_allow.is_some())
        .and_then(|u| group::gateway_target(u).ok());
    let mut rules: Vec<Rule> = group::egress_rules(gateway, target.egress_allow.as_deref())?;
    for cidr in PRIVATE {
        rules.push(Rule {
            ingress: true,
            protocol: Some(Protocol::Tcp),
            min: PORT,
            max: PORT,
            cidr: cidr.into(),
        });
    }
    let name = probe_name();
    let made_group = group::ensure(api, &name, &probe_tags(), &rules).await?;
    made.group = Some(made_group.id);
    let port = api
        .post(
            "network",
            "ports",
            json!({"port": {"name": name, "network_id": target.network,
                "security_groups": [made_group.id], "port_security_enabled": true}}),
        )
        .await?;
    let port_id = uuid(&port["port"]["id"])?;
    made.port = Some(port_id);
    let fixed: Ipv4Addr =
        serde_json::from_value(port["port"]["fixed_ips"][0]["ip_address"].clone())?;
    seen.fixed = Some(fixed);
    let token = token()?;
    let (tests, _) = outbound(target);
    let server = api
        .post(
            "compute",
            "servers",
            json!({"server": {
                "name": name, "flavorRef": flavor, "networks": [{"port": port_id}],
                "config_drive": true, "user_data": STANDARD.encode(user_data(&token, &tests)),
                "tags": [PROBE_TAG], "metadata": {"cf.studio.port_id": port_id},
                "block_device_mapping_v2": [root_volume(image, gib, target.volume_type.as_deref())]
            }}),
        )
        .await?;
    let server_id = uuid(&server["server"]["id"])?.to_string();
    made.server = Some(server_id.clone());
    let base = options
        .reach
        .clone()
        .unwrap_or_else(|| format!("http://{fixed}:{PORT}"));
    let http = crate::driver::client()
        .timeout(Duration::from_secs(5))
        .build()?;
    loop {
        if tokio::time::Instant::now() >= until {
            bail!(TIMEOUT);
        }
        let state = api.get("compute", &format!("servers/{server_id}")).await?;
        let status = state["server"]["status"].as_str().unwrap_or_default();
        let stage = match status {
            "ACTIVE" => Stage::Active,
            "BUILD" if state["server"]["OS-EXT-STS:task_state"] == "block_device_mapping" => {
                Stage::Volume
            }
            "BUILD" => Stage::Building,
            _ => seen.stage,
        };
        if stage != seen.stage || seen.stage == Stage::Preparing {
            seen.stage = stage;
            options.progress.set(match stage {
                Stage::Volume => format!(
                    "creating the probe VM's boot volume from a {image_gib} GiB image (waiting up \
                     to {minutes} min)"
                ),
                Stage::Building | Stage::Preparing => {
                    format!("the probe VM is booting (waiting up to {minutes} min)")
                }
                Stage::Active => {
                    format!("the probe VM is up; waiting for the probe on TCP {PORT} at {fixed}")
                }
            });
        }
        if status == "ERROR" {
            let fault = state["server"]["fault"]["message"]
                .as_str()
                .unwrap_or("no reason given");
            if let Some(quota) = volume_quota(fault, gib, target.volume_type.as_deref()) {
                bail!(quota);
            }
            bail!(
                "the probe server failed to start: {}",
                fault.chars().take(200).collect::<String>()
            );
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
            let done = answer["done"] == true;
            seen.answer = Some(answer);
            if done {
                return Ok(());
            }
            options
                .progress
                .set("the probe answered; it is testing the VM's outbound paths");
        }
        tokio::time::sleep(options.poll_every).await;
    }
}

/// A Nova fault that is Cinder refusing the root volume for quota, said
/// plainly: the volume type and what to do, not the raw exception.
fn volume_quota(fault: &str, gib: u32, volume_type: Option<&str>) -> Option<String> {
    let lower = fault.to_ascii_lowercase();
    if !(lower.contains("volumesizeexceedsavailablequota")
        || lower.contains("volumelimitexceeded")
        || (lower.contains("quota") && lower.contains("volume")))
    {
        return None;
    }
    Some(match volume_type {
        Some(kind) => format!(
            "volume type {kind} has no quota for the probe's {gib} GiB root volume: choose a \
             volume type the project has quota for (volume_type under Advanced), or ask for \
             more of its quota (gigabytes_{kind})"
        ),
        None => format!(
            "the cloud's default volume type has no quota for the probe's {gib} GiB root \
             volume: choose a volume type the project has quota for (volume_type under \
             Advanced; connecting again picks one)"
        ),
    })
}

/// The `security_group` check: Studio's own group created or reconciled now
/// (its id is what the settings record), or the group the settings name
/// checked as it stands.
pub async fn security_group_check(cloud: &CloudApi, api: &Catalog<'_>) -> (Check, Option<Uuid>) {
    let id = "security_group";
    match cloud.reconcile_group(api, PORT).await {
        Ok(Some(outcome)) => (
            Check::pass(
                id,
                format!(
                    "Studio manages {}{}: {} rule(s) added, {} removed{}",
                    group::session_group_name(&group::installation()),
                    if outcome.created {
                        " (created now)"
                    } else {
                        ""
                    },
                    outcome.added,
                    outcome.removed,
                    if cloud.settings().backend_ip.is_none() {
                        "; the backend's ingress follows once backend_path detects its address"
                    } else {
                        ""
                    }
                ),
            ),
            Some(outcome.id),
        ),
        Err(e) => (
            Check::fail(
                id,
                format!("the Studio-managed session group could not be set up: {e}"),
                "Give the application credential the right to manage security groups and \
                 their tags in the project (Neutron), and make sure the gateway URL (an IPv4 \
                 address where egress is closed) and the egress allow-list are valid",
            ),
            None,
        ),
        Ok(None) => (
            match cloud.read_session_group(api).await {
                Ok(Some(found)) => {
                    match cloud.check_session_rules(&found["security_group_rules"], PORT) {
                        Ok(()) => Check::pass(
                            id,
                            "the security group the settings name admits the backend alone",
                        ),
                        Err(e) => Check::fail(
                            id,
                            format!("the security group the settings name is not usable: {e:#}"),
                            "Correct its rules (ingress: TCP 3003 from backend_ip/32, or backend_cidr, only; \
                             egress: the gateway and the egress allow-list); with no backend \
                             address yet, check again once backend_path has detected it",
                        ),
                    }
                }
                Ok(None) | Err(_) => Check::fail(
                    id,
                    "the security group the settings name cannot be read",
                    "Check the group id under Advanced",
                ),
            },
            None,
        ),
    }
}

/// Run the whole check.
pub async fn run(cloud: &CloudApi, target: &Target, options: &Options) -> Report {
    let mut checks = vec![];
    let not_run = |id: &str| {
        Check::fail(
            id,
            "not run: an earlier check failed",
            "Fix the failed check above, then run the check again",
        )
    };
    let finish = |checks: Vec<Check>, detected: Option<Ipv4Addr>, subnet: Option<String>| {
        let request = infrastructure_request(target, &checks, detected, subnet.as_deref());
        Report {
            detected_backend_ip: detected,
            checks,
            infrastructure_request: request,
        }
    };
    let later = |checks: &mut Vec<Check>, from: &[&str]| {
        for id in from {
            checks.push(not_run(id));
        }
        for n in 1..=target.egress_allow.as_ref().map_or(0, Vec::len) {
            checks.push(not_run(&format!("egress_{n}")));
        }
    };
    let api = match cloud.auth().await {
        Ok(api) => api,
        Err(e) => {
            checks.push(Check::fail(
                "cloud_api",
                format!("signing in failed: {e}"),
                "Check the identity URL and the application credential: it must belong to the \
                 project, be unexpired, and not be restricted from the compute, network, image \
                 and volume services",
            ));
            later(&mut checks, &["probe", "network", "backend_ip", "gateway"]);
            return finish(checks, None, None);
        }
    };
    let missing: Vec<&str> = ["compute", "network", "image", "volumev3"]
        .into_iter()
        .filter(|k| !api.has(k))
        .collect();
    let network = if missing.is_empty() {
        api.get("network", &format!("networks/{}", target.network))
            .await
            .ok()
    } else {
        None
    };
    let subnet = match network
        .as_ref()
        .and_then(|n| n["network"]["subnets"][0].as_str())
    {
        Some(id) => api
            .get("network", &format!("subnets/{id}"))
            .await
            .ok()
            .and_then(|s| s["subnet"]["cidr"].as_str().map(str::to_owned)),
        None => None,
    };
    match (&missing[..], &network) {
        ([], Some(n)) => checks.push(Check::pass(
            "cloud_api",
            format!(
                "signed in to the project; compute, network, image and volume endpoints found; \
                 network {} ({})",
                n["network"]["name"].as_str().unwrap_or("unnamed"),
                subnet.as_deref().unwrap_or("no IPv4 subnet")
            ),
        )),
        ([], None) => {
            checks.push(Check::fail(
                "cloud_api",
                format!("network {} is missing or not readable", target.network),
                "Choose a network of the project the credential belongs to",
            ));
            later(&mut checks, &["probe", "network", "backend_ip", "gateway"]);
            return finish(checks, None, subnet);
        }
        (gone, _) => {
            checks.push(Check::fail(
                "cloud_api",
                format!(
                    "the cloud lists no public endpoint for: {}",
                    gone.join(", ")
                ),
                "Use a cloud (and a credential) whose catalogue has compute, network, image and \
                 volume endpoints",
            ));
            later(&mut checks, &["probe", "network", "backend_ip", "gateway"]);
            return finish(checks, None, subnet);
        }
    }
    sweep(&api, options.cleanup_wait).await;
    let mut made = Made::default();
    let mut seen = Seen::default();
    // The wait itself is launch's, fitted to the image; this only bounds a
    // cloud API that stops answering.
    let launched = tokio::time::timeout(
        options.timing.cap.saturating_add(Duration::from_secs(60)),
        launch(&api, target, options, &mut made, &mut seen),
    )
    .await;
    options.progress.set("deleting the probe VM");
    cleanup(&api, made, options.cleanup_wait).await;
    let wait_min = boot::minutes(seen.wait.unwrap_or(options.timing.base));
    let launched = match launched.unwrap_or_else(|_| Err(anyhow!(TIMEOUT))) {
        Err(e) if e.to_string() == TIMEOUT && seen.answer.is_some() => Ok(()),
        Err(e) if e.to_string() == TIMEOUT && seen.fixed.is_none() => Err(anyhow!(
            "the probe server was not created within {wait_min} min"
        )),
        other => other,
    };
    let fixed = seen
        .fixed
        .map_or("its address".to_owned(), |f| f.to_string());
    let subnet_text = subnet
        .clone()
        .unwrap_or_else(|| "the session network".into());
    match (&launched, &seen.answer) {
        (Err(e), None) if e.to_string() != TIMEOUT => {
            checks.push(Check::fail(
                "probe",
                e.to_string(),
                "Make sure the project has quota for one more small server, port and volume, \
                 an enabled flavor with at least 512 MiB, and the Studio guest image or a \
                 cloud-init image such as Ubuntu or Debian",
            ));
            later(&mut checks, &["network", "backend_ip", "gateway"]);
            return finish(checks, None, subnet);
        }
        _ => checks.push(Check::pass(
            "probe",
            "the probe server was created and deleted",
        )),
    }
    if seen.answer.is_none() && seen.stage.booting() {
        // Still building when the wait ran out: the cloud's pace (Cinder
        // copying the image, Nova in BUILD), not the network. A warning, and
        // nothing for the infrastructure team.
        checks.push(Check::warn(
            "network",
            format!(
                "the probe VM did not finish booting within {wait_min} min (boot volume from a \
                 {} GiB image{}); the network paths were not tested",
                seen.image_gib,
                if seen.stage == Stage::Volume {
                    ", still being created"
                } else {
                    ""
                }
            ),
            "Nothing to ask the infrastructure team for: the cloud is slow to boot from this \
             image, not unreachable. VM sessions can still be chosen; they may take longer to \
             start. Run the check again later to test the network paths; the cloud's operators \
             can make boot volumes fast clones with Cinder's image-volume cache",
        ));
        checks.push(not_tested("backend_ip"));
        checks.push(not_tested("gateway"));
        for n in 1..=target.egress_allow.as_ref().map_or(0, Vec::len) {
            checks.push(not_tested(&format!("egress_{n}")));
        }
        return finish(checks, None, subnet);
    }
    let Some(answer) = seen.answer else {
        checks.push(Check::fail(
            "network",
            format!(
                "the backend could not reach the probe VM at {fixed}:{PORT} within {wait_min} min{}",
                if seen.from_guest {
                    " (no cloud-init image such as Ubuntu or Debian is active, so the probe \
                     booted from the Studio guest image; booting from the 16 GiB guest image \
                     may take longer than the check allows)"
                } else {
                    ""
                }
            ),
            format!(
                "Ask the infrastructure team for a route from the Studio backend's cluster to \
                 {subnet_text} on TCP {PORT}, with no firewall on the way dropping it"
            ),
        ));
        later(&mut checks, &["backend_ip", "gateway"]);
        return finish(checks, None, subnet);
    };
    checks.push(Check::pass(
        "network",
        format!("the backend reached the probe VM at {fixed}:{PORT}"),
    ));
    let detected: Option<Ipv4Addr> = answer["source"].as_str().and_then(|s| s.parse().ok());
    checks.push(match (detected, target.backend_ip) {
        (Some(d), _) if !d.is_private() => Check::fail(
            "backend_ip",
            format!("the VM sees the backend connect from {d}, a public address"),
            "Ask the infrastructure team to route the backend's traffic to the session network \
             privately, from one fixed private address",
        ),
        (Some(d), Some(saved)) if d == saved => Check::pass(
            "backend_ip",
            format!("the VM sees the backend connect from {d}, the saved backend_ip"),
        ),
        (Some(d), saved) => Check::fail(
            "backend_ip",
            format!(
                "the VM sees the backend connect from {d}; saved: {}",
                saved.map_or("none".into(), |s| s.to_string())
            ),
            format!(
                "Save {d} as backend_ip (the check offers it). If the address changes between \
                 runs, ask the infrastructure team for one fixed source address (SNAT or an \
                 egress gateway) for the backend's traffic to the session network"
            ),
        ),
        (None, _) => Check::fail(
            "backend_ip",
            "the probe did not report the backend's address",
            "Run the check again",
        ),
    });
    let results = &answer["results"];
    let done = answer["done"] == true;
    let outcome = |id: &str| -> Option<(bool, String)> {
        let r = &results[id];
        Some((r["ok"].as_bool()?, r["detail"].as_str()?.to_owned()))
    };
    checks.push(match (&target.gateway_url, outcome("gateway")) {
        (None, _) => Check::fail(
            "gateway",
            "no gateway URL: a VM has no address to reach Studio on",
            "Enable backend.sessionApi.vmService in the chart (an internal load balancer on \
             the session API port, 8091), or set gateway_url to an address the session network \
             reaches",
        ),
        (Some(_), Some((true, detail))) => Check::pass("gateway", detail),
        (Some(url), result) => Check::fail(
            "gateway",
            match result {
                Some((_, detail)) => format!("the VM could not reach {url}: {detail}"),
                None if done => format!("the VM did not test {url}"),
                None => format!("the VM had not finished testing {url}"),
            },
            format!(
                "Ask the infrastructure team to let {subnet_text} open TCP connections to \
                 {url}; where egress is closed the gateway must be an IPv4 address the \
                 allow-list or backend_ip covers"
            ),
        ),
    });
    let (_, skipped) = outbound(target);
    for (n, entry) in target.egress_allow.iter().flatten().enumerate() {
        let n = n + 1;
        let id = format!("egress_{n}");
        let mut failures = vec![];
        let mut passed = vec![];
        for port in &entry.ports {
            match outcome(&format!("{id}/{port}")) {
                Some((true, detail)) => passed.push(detail),
                Some((false, detail)) => failures.push(format!("{port}: {detail}")),
                None => {}
            }
        }
        let skips: Vec<&String> = skipped
            .iter()
            .filter(|(k, _)| *k == n)
            .map(|(_, s)| s)
            .collect();
        checks.push(if !failures.is_empty() {
            Check::fail(
                &id,
                format!(
                    "the VM could not reach {}: {}",
                    entry.cidr,
                    failures.join("; ")
                ),
                format!(
                    "Ask the infrastructure team to let {subnet_text} reach {} on {} {:?}",
                    entry.cidr,
                    if entry.protocol == Protocol::Udp {
                        "UDP"
                    } else {
                        "TCP"
                    },
                    entry.ports
                ),
            )
        } else if passed.is_empty() && !skips.is_empty() {
            Check::pass(
                &id,
                format!(
                    "not tested: {}",
                    skips
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            )
        } else if passed.is_empty() {
            Check::fail(
                &id,
                "the VM did not finish this test",
                "Run the check again",
            )
        } else {
            Check::pass(&id, passed.join("; "))
        });
    }
    finish(checks, detected, subnet)
}

/// A request for the infrastructure team: what Studio needs of the network,
/// with what the check found. Ids of the project and network only, no
/// secret.
pub fn infrastructure_request(
    target: &Target,
    checks: &[Check],
    detected: Option<Ipv4Addr>,
    subnet: Option<&str>,
) -> String {
    let net = subnet.map_or_else(
        || format!("network {}", target.network),
        |s| format!("{s} (network {})", target.network),
    );
    let backend = detected
        .or(target.backend_ip)
        .map_or("the backend's fixed source address".into(), |b| {
            b.to_string()
        });
    let mut lines = vec![
        format!(
            "Constructor Studio runs IDE sessions as virtual machines in OpenStack project {} on {net}. Please make sure that:",
            target.project.map_or_else(
                || "(the credential's project)".to_owned(),
                |p| p.to_string()
            )
        ),
        format!(
            "1. The Studio backend can open TCP connections to port {PORT} of addresses in {net}, and these connections leave the cluster from one fixed private address (seen now as {backend})."
        ),
    ];
    let mut n = 2;
    match &target.gateway_url {
        Some(url) => lines.push(format!(
            "{n}. Virtual machines in {net} can open TCP connections to Studio's session API at {url}."
        )),
        None => lines.push(format!(
            "{n}. Virtual machines in {net} can reach Studio's session API on an internal load balancer address (port 8091) that we will share once it is assigned."
        )),
    }
    for entry in target.egress_allow.iter().flatten() {
        n += 1;
        lines.push(format!(
            "{n}. Virtual machines in {net} can reach {} on {} port(s) {}.",
            entry.cidr,
            if entry.protocol == Protocol::Udp {
                "UDP"
            } else {
                "TCP"
            },
            entry
                .ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    lines.push(
        "Optional, for faster session starts: enable Cinder's image-volume cache (image_volume_cache_enabled on the volume backend), so that every boot volume after the first of the same image is a fast clone instead of a full copy from Glance.".into(),
    );
    let failed: Vec<String> = checks
        .iter()
        .filter(|c| c.blocks() && !c.detail.starts_with("not run"))
        .map(|c| format!("- {}: {}", c.id, c.detail))
        .collect();
    if failed.is_empty() && checks.iter().any(|c| c.warning) {
        // A slow boot is not the network's fault: nothing to ask for.
        lines.push(
            "Studio's check could not test these paths yet: its probe VM did not finish booting \
             in time. That is the cloud's pace, not a network fault, and needs no change."
                .into(),
        );
    } else if failed.is_empty() {
        lines.push("Studio's check found every path working.".into());
    } else {
        lines.push("Studio's check found:".into());
        lines.extend(failed);
    }
    lines.join("\n")
}

/// The settings as a check sees them: the gateway URL defaults to the
/// chart's session API Service for VMs, as for the driver, without being
/// saved (the chart may move it).
pub(crate) async fn effective(settings: &Settings) -> Settings {
    let mut settings = settings.clone();
    if settings.gateway_url.is_none() {
        settings.gateway_url = crate::gateway::default_url().await;
    }
    settings
}

fn openstack(settings: &Settings) -> bool {
    matches!(settings.provider, Provider::OpenStack { .. })
}

/// `security_group` (order 200): Studio's own session group, created or
/// reconciled and recorded in `provider.security_group`; a group the
/// settings name is only checked.
struct SecurityGroupProbe;

#[async_trait]
impl Probe for SecurityGroupProbe {
    fn id(&self) -> &'static str {
        "security_group"
    }
    fn applies(&self, settings: &Settings) -> bool {
        openstack(settings)
    }
    async fn run(&self, ctx: &mut Context) -> Check {
        let id = self.id();
        let cloud = match ctx.cloud_api(effective(&ctx.settings).await) {
            Ok(cloud) => cloud,
            Err(e) => {
                return Check::fail(
                    id,
                    format!("{e:#}"),
                    "Connect the cloud with an application credential (Cloud, or vm_connect)",
                );
            }
        };
        let api = match cloud.auth().await {
            Ok(api) => api,
            Err(e) => {
                return Check::fail(
                    id,
                    format!("{e:#}"),
                    "Check the identity URL and the application credential (Cloud, or vm_connect)",
                );
            }
        };
        let (check, managed) = security_group_check(&cloud, &api).await;
        if let (Some(group), Provider::OpenStack { security_group, .. }) =
            (managed, &mut ctx.settings.provider)
        {
            *security_group = Some(group);
        }
        check
    }
}

/// The network paths (order 500): a short-lived probe server ([`run`]),
/// answered as `backend_path` (returned: backend → VM on 3003, and the
/// backend's address as the VM sees it, recorded in `backend_ip`; that
/// detected address is what Studio's group admits), then `gateway_path`
/// (VM → Studio) and `egress_<n>`, with the request for the infrastructure
/// team.
struct NetworkProbe;

#[async_trait]
impl Probe for NetworkProbe {
    fn id(&self) -> &'static str {
        "backend_path"
    }
    fn applies(&self, settings: &Settings) -> bool {
        openstack(settings)
    }
    async fn run(&self, ctx: &mut Context) -> Check {
        let settings = effective(&ctx.settings).await;
        let started = Target::of(&settings).and_then(|t| Ok((ctx.cloud_api(settings)?, t)));
        let (cloud, target) = match started {
            Ok(started) => started,
            Err(e) => {
                ctx.more.push(not_run("gateway_path"));
                return Check::fail(
                    "backend_path",
                    format!("{e:#}"),
                    "Fix the checks above (the cloud, the network under Advanced), then check \
                     again",
                );
            }
        };
        let options = Options {
            progress: ctx.progress.clone(),
            ..Options::default()
        };
        let report = run(&cloud, &target, &options).await;
        let node = match report.detected_backend_ip {
            Some(d) if moved(&target, d) => match cloud.auth().await {
                Ok(api) => node_network(&api, d).await,
                Err(_) => None,
            },
            _ => None,
        };
        let (main, more, detected) = fold(&report, &target, node.as_deref());
        ctx.more = more;
        // A slow boot asks the infrastructure team for nothing.
        ctx.request = (!main.warning).then_some(report.infrastructure_request);
        let Some(detected) = detected.filter(|_| main.ok) else {
            return main;
        };
        ctx.settings.backend_ip = Some(detected);
        // Studio's group follows the detected address now rather than at the
        // next launch.
        let mut main = main;
        if let Ok(cloud) = ctx.cloud_api(effective(&ctx.settings).await) {
            let followed = match cloud.auth().await {
                Ok(api) => cloud.reconcile_group(&api, PORT).await.map(|_| ()),
                Err(e) => Err(e),
            };
            if let Err(e) = followed {
                main.detail.push_str(&format!(
                    "; the session group takes the address at the next launch ({e:#})"
                ));
            }
        }
        main
    }
}

fn not_run(id: &str) -> Check {
    Check::fail(
        id,
        "not run: an earlier check failed",
        "Fix the failed check above, then run the check again",
    )
}

/// A path the probe could not test because it was still booting: a warning,
/// like the slow boot itself.
fn not_tested(id: &str) -> Check {
    Check::warn(
        id,
        "not tested: the probe VM did not finish booting in time",
        "Run the check again later; nothing to ask the infrastructure team for yet",
    )
}

/// Whether the detected address is not the one the settings record, with no
/// backend network set to hold both: the source moved between runs.
fn moved(target: &Target, detected: Ipv4Addr) -> bool {
    target.backend_cidr.is_none() && target.backend_ip.is_some_and(|saved| saved != detected)
}

/// The network Neutron shows the backend's (node's) address in, when the
/// address is a port of the project and its subnet would make a valid
/// `backend_cidr`.
async fn node_network(api: &Catalog<'_>, address: Ipv4Addr) -> Option<String> {
    let ports = api
        .get(
            "network",
            &format!("ports?fixed_ips=ip_address%3D{address}"),
        )
        .await
        .ok()?;
    let subnet = ports["ports"]
        .as_array()?
        .iter()
        .flat_map(|p| p["fixed_ips"].as_array().into_iter().flatten())
        .find(|ip| ip["ip_address"] == address.to_string().as_str())?["subnet_id"]
        .as_str()?
        .to_owned();
    let subnet = api
        .get("network", &format!("subnets/{subnet}"))
        .await
        .ok()?;
    let cidr = subnet["subnet"]["cidr"].as_str()?;
    let (net, prefix) = crate::settings::backend_network(cidr).ok()?;
    crate::settings::contains(cidr, address).then(|| format!("{net}/{prefix}"))
}

/// The /23 around an address: the suggestion when Neutron does not know it.
fn around(address: Ipv4Addr) -> String {
    format!("{}/23", Ipv4Addr::from(u32::from(address) & 0xffff_fe00))
}

/// What `backend_path` adds about where the detected address stands: inside
/// `backend_cidr` (said), outside it (the check fails), or moved since the
/// last run with no network set (said, with a `backend_cidr` to set: the
/// subnet Neutron shows the address in, else its /23). Never set here.
fn source_note(
    target: &Target,
    detected: Ipv4Addr,
    node: Option<&str>,
) -> Result<Option<(String, Option<String>)>, Check> {
    if let Some(cidr) = &target.backend_cidr {
        return if crate::settings::contains(cidr, detected) {
            Ok(Some((
                format!(", inside backend_cidr {cidr}, which the session group admits"),
                None,
            )))
        } else {
            Err(Check::fail(
                "backend_path",
                format!(
                    "the VM sees the backend connect from {detected}, outside backend_cidr \
                     {cidr}: the session group would not admit it"
                ),
                format!(
                    "Set backend_cidr to the network the backend's traffic leaves from (it \
                     holds {detected}; at most a /16), or ask the infrastructure team for one \
                     fixed source address for the backend's traffic to the session network"
                ),
            ))
        };
    }
    let Some(saved) = target.backend_ip.filter(|saved| *saved != detected) else {
        return Ok(None);
    };
    let (suggested, why) = match node {
        Some(net) => (
            net.to_owned(),
            "the subnet Neutron shows that address in".to_owned(),
        ),
        None => (
            around(detected),
            "the /23 around it; widen it to the nodes' network if the address moves farther"
                .to_owned(),
        ),
    };
    let fix = format!(
        "Set backend_cidr to {suggested} ({why}) so the session group admits the network the \
         backend's traffic leaves from, or ask the infrastructure team for one fixed source \
         address (SNAT or an egress gateway) for it"
    );
    Ok(Some((
        format!(
            "; the address changed from {saved}: on Kubernetes the backend's traffic leaves from \
             its node's address, which changes when the backend Pod moves, and the session \
             group admits one address. {fix}"
        ),
        Some(fix),
    )))
}

/// The probe's answers on the readiness report's ids: `backend_path` from
/// the cloud API, the probe server, backend → VM and the backend's address
/// (with where it stands against what the settings record, [`source_note`]);
/// `gateway_path` from the gateway; `egress_<n>` as they are. With the
/// address to record when `backend_path` passes.
fn fold(
    report: &Report,
    target: &Target,
    node: Option<&str>,
) -> (Check, Vec<Check>, Option<Ipv4Addr>) {
    let by = |id: &str| report.checks.iter().find(|c| c.id == id);
    let renamed = |c: &Check, id: &str| Check {
        id: id.into(),
        ..c.clone()
    };
    let failed = ["cloud_api", "probe", "network", "backend_ip"]
        .into_iter()
        .filter_map(by)
        .find(|c| !c.ok && !c.detail.starts_with("not run"));
    let detected = report.detected_backend_ip.filter(Ipv4Addr::is_private);
    let main = match (failed, detected) {
        (Some(c), _) if c.id != "backend_ip" => renamed(c, "backend_path"),
        (_, Some(d)) => match source_note(target, d, node) {
            Err(outside) => outside,
            Ok(note) => {
                let (note, fix) = note.unwrap_or_default();
                let mut check = Check::pass(
                    "backend_path",
                    format!(
                        "{}; the VM sees the backend connect from {d}{}{note}",
                        by("network")
                            .map_or("the backend reached the probe VM", |c| c.detail.as_str()),
                        match target.backend_ip {
                            Some(saved) if saved == d => String::new(),
                            Some(saved) => format!(", recorded as backend_ip (was {saved})"),
                            None => ", recorded as backend_ip".into(),
                        }
                    ),
                );
                // Passing, with what to do before the address moves again.
                check.fix = fix;
                check
            }
        },
        (Some(c), None) => renamed(c, "backend_path"),
        (None, None) => Check::fail(
            "backend_path",
            "the probe did not report the backend's address",
            "Run the check again",
        ),
    };
    let mut more =
        vec![by("gateway").map_or_else(|| not_run("gateway_path"), |c| renamed(c, "gateway_path"))];
    more.extend(
        report
            .checks
            .iter()
            .filter(|c| c.id.starts_with("egress_"))
            .cloned(),
    );
    (main, more, detected)
}

inventory::submit! { Registration { order: 200, probe: &SecurityGroupProbe } }
inventory::submit! { Registration { order: 500, probe: &NetworkProbe } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_cloud;
    use axum::{Json, Router};

    fn target(allow: Option<Value>) -> Target {
        Target {
            project: Some(Uuid::from_u128(1)),
            network: Uuid::from_u128(2),
            image: None,
            boot_gib: 40,
            volume_type: Some("standard".into()),
            backend_ip: Some(Ipv4Addr::new(10, 0, 0, 1)),
            backend_cidr: None,
            gateway_url: Some("http://192.0.2.10:8091/cf".into()),
            egress_allow: allow.map(|a| serde_json::from_value(a).unwrap()),
        }
    }

    fn cloud(local: &str, t: &Target) -> CloudApi {
        let mut settings = crate::fake::settings();
        settings.backend_ip = t.backend_ip;
        settings.gateway_url = t.gateway_url.clone();
        settings.egress_allow = t.egress_allow.clone();
        settings.provider = Provider::OpenStack {
            auth_url: "https://keystone.example.com".into(),
            project: t.project,
            network: Some(t.network),
            // Unset: Studio manages the session group.
            security_group: None,
            image: Some(Uuid::from_u128(4)),
            sha512: Some("a".repeat(128)),
            boot_gib: 40,
            volume_type: None,
        };
        CloudApi::local(settings, local.into())
    }

    fn quick(reach: Option<String>) -> Options {
        Options {
            timing: Timing {
                base: Duration::from_secs(3),
                per_2_gib: Duration::ZERO,
                cap: Duration::from_secs(3),
            },
            poll_every: Duration::from_millis(50),
            reach,
            cleanup_wait: Duration::from_millis(200),
            progress: Progress::default(),
        }
    }

    /// A stand-in for the probe's listener: answers as the script would.
    async fn listener(answer: Value) -> String {
        let router = Router::new().fallback(move |headers: axum::http::HeaderMap| {
            let answer = answer.clone();
            async move {
                if headers.get("X-Studio-Probe").is_none() {
                    return (axum::http::StatusCode::FORBIDDEN, Json(Value::Null));
                }
                (axum::http::StatusCode::OK, Json(answer))
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
        format!("http://{addr}")
    }

    fn by_id<'a>(report: &'a Report, id: &str) -> &'a Check {
        report.checks.iter().find(|c| c.id == id).unwrap()
    }

    fn assert_cleaned(state: &fake_cloud::Shared) {
        let s = state.lock().unwrap();
        assert!(s.servers.is_empty(), "the probe server is deleted");
        assert!(s.ports.is_empty(), "the probe port is deleted");
        assert!(
            s.groups
                .values()
                .all(|g| g["name"] != probe_name().as_str()),
            "the probe group is deleted"
        );
    }

    fn with_cloud_image(state: &fake_cloud::Shared) {
        state.lock().unwrap().images = vec![
            json!({"id": Uuid::from_u128(20), "name": "cirros", "status": "active", "size": 1}),
            json!({"id": Uuid::from_u128(21), "name": "Ubuntu 24.04", "status": "active", "size": 600u64 << 20, "virtual_size": 3758096384u64}),
            json!({"id": Uuid::from_u128(22), "name": "Debian 12", "status": "active", "size": 400u64 << 20, "min_disk": 12}),
            json!({"id": Uuid::from_u128(23), "name": "Windows", "status": "active", "size": 10}),
        ];
    }

    #[tokio::test]
    async fn a_working_network_detects_the_backend_and_cleans_up() {
        let (local, state) = fake_cloud::start().await;
        with_cloud_image(&state);
        let t = target(Some(json!([
            {"cidr": "198.51.100.53/32", "protocol": "udp", "ports": [53]},
            {"cidr": "192.0.2.0/24", "ports": [443]},
            {"cidr": "192.0.2.10/32", "ports": [8091]}
        ])));
        let reach = listener(json!({"source": "10.0.0.7", "done": true, "results": {
            "gateway": {"ok": true, "detail": "HTTP 404 from http://192.0.2.10:8091/cf"},
            "egress_1/53": {"ok": true, "detail": "a DNS answer from 198.51.100.53:53"},
            "egress_3/8091": {"ok": true, "detail": "connected to 192.0.2.10:8091"}
        }}))
        .await;
        let cloud = cloud(&local, &t);
        let api = cloud.auth().await.unwrap();
        let (group_check, managed) = security_group_check(&cloud, &api).await;
        assert!(group_check.ok, "{group_check:?}");
        let report = run(&cloud, &t, &quick(Some(reach))).await;
        for id in [
            "cloud_api",
            "probe",
            "network",
            "gateway",
            "egress_1",
            "egress_2",
            "egress_3",
        ] {
            assert!(by_id(&report, id).ok, "{id}: {:?}", by_id(&report, id));
        }
        // The backend's address differs from the saved one: offered to save.
        let ip = by_id(&report, "backend_ip");
        assert!(!ip.ok && ip.fix.as_deref().unwrap().contains("10.0.0.7"));
        assert_eq!(report.detected_backend_ip, Some(Ipv4Addr::new(10, 0, 0, 7)));
        assert!(by_id(&report, "egress_2").detail.contains("not tested"));
        // On the readiness report: backend_path passes and records the
        // detected address; the paths follow it.
        let (main, more, detected) = fold(&report, &t, None);
        assert!(main.ok && main.id == "backend_path", "{main:?}");
        assert!(
            main.detail
                .contains("recorded as backend_ip (was 10.0.0.1)")
        );
        assert_eq!(detected, Some(Ipv4Addr::new(10, 0, 0, 7)));
        assert_eq!(
            more.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["gateway_path", "egress_1", "egress_2", "egress_3"]
        );
        assert!(more.iter().all(|c| c.ok), "{more:?}");
        assert_cleaned(&state);
        let s = state.lock().unwrap();
        // The smallest flavor with 1 GiB, the smallest cloud-init image, its
        // own minimum disk, the settings' volume type, the config drive.
        let created = &s
            .log
            .iter()
            .find(|r| r.0 == Method::POST && r.1 == "/v2.1/servers")
            .unwrap()
            .2["server"];
        assert_eq!(created["flavorRef"], "f-small");
        assert_eq!(created["config_drive"], true);
        assert_eq!(created["tags"], json!([PROBE_TAG]));
        let root = &created["block_device_mapping_v2"][0];
        assert_eq!(root["uuid"], json!(Uuid::from_u128(22)));
        assert_eq!(
            (root["volume_size"].as_u64(), root["volume_type"].as_str()),
            (Some(12), Some("standard"))
        );
        assert_eq!(root["delete_on_termination"], true);
        let data = String::from_utf8(
            STANDARD
                .decode(created["user_data"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert!(data.starts_with("#cloud-config\n") && data.contains("probe.py"));
        // The managed session group exists and is closed; the request text
        // carries no token.
        let session = s
            .groups
            .values()
            .find(|g| g["name"] == group::session_group_name(&group::installation()).as_str())
            .unwrap();
        assert_eq!(managed, Some(uuid(&session["id"]).unwrap()));
        assert!(crate::egress::group_closes(
            &session["security_group_rules"],
            Ipv4Addr::new(10, 0, 0, 1),
            t.egress_allow.as_deref().unwrap()
        ));
        assert!(
            report
                .infrastructure_request
                .contains("TCP connections to port 3003")
        );
        assert!(
            report
                .infrastructure_request
                .contains("192.0.2.0/24 (network")
        );
        assert!(!report.infrastructure_request.contains("token"));
        assert!(
            report
                .infrastructure_request
                .contains("image_volume_cache_enabled")
        );
    }

    #[tokio::test]
    async fn the_group_check_records_studios_group_and_leaves_another_alone() {
        let (local, state) = fake_cloud::start().await;
        let t = target(None);
        let mut ctx = Context {
            settings: cloud(&local, &t).settings().clone(),
            credential: None,
            http: reqwest::Client::new(),
            done: vec![],
            more: vec![],
            request: None,
            progress: Progress::default(),
            local: Some(local.clone()),
        };
        let check = SecurityGroupProbe.run(&mut ctx).await;
        assert!(check.ok, "{check:?}");
        let Provider::OpenStack {
            security_group: Some(recorded),
            ..
        } = ctx.settings.provider
        else {
            panic!("the group is not recorded")
        };
        // Recorded, it is still Studio's: reconciled again, not just checked.
        let cloud = ctx.cloud_api(ctx.settings.clone()).unwrap();
        let api = cloud.auth().await.unwrap();
        assert_eq!(cloud.named_group(&api).await, None);
        let again = SecurityGroupProbe.run(&mut ctx).await;
        assert!(
            again.ok && again.detail.starts_with("Studio manages"),
            "{again:?}"
        );
        // Another group the settings name is only checked, never changed.
        let theirs: Uuid = state
            .lock()
            .unwrap()
            .group("theirs", &[], vec![])
            .parse()
            .unwrap();
        assert_ne!(theirs, recorded);
        if let Provider::OpenStack { security_group, .. } = &mut ctx.settings.provider {
            *security_group = Some(theirs);
        }
        let cloud = ctx.cloud_api(ctx.settings.clone()).unwrap();
        assert_eq!(cloud.named_group(&api).await, Some(theirs));
        let named = SecurityGroupProbe.run(&mut ctx).await;
        assert!(
            !named.ok && named.detail.contains("the settings name"),
            "{named:?}"
        );
    }

    #[tokio::test]
    async fn an_unreachable_vm_fails_the_network_and_still_cleans_up() {
        let (local, state) = fake_cloud::start().await;
        with_cloud_image(&state);
        let t = target(Some(json!([])));
        let report = run(
            &cloud(&local, &t),
            &t,
            &quick(Some("http://127.0.0.1:9".into())),
        )
        .await;
        let network = by_id(&report, "network");
        assert!(!network.ok);
        assert!(network.fix.as_deref().unwrap().contains("TCP 3003"));
        assert!(by_id(&report, "gateway").detail.starts_with("not run"));
        assert!(report.infrastructure_request.contains("- network:"));
        // backend_path carries the network's answer; nothing is recorded.
        let (main, more, detected) = fold(&report, &t, None);
        assert!(!main.ok && main.fix.as_deref().unwrap().contains("TCP 3003"));
        assert_eq!(detected, None);
        assert_eq!(more[0].id, "gateway_path");
        assert!(!more[0].ok);
        assert_cleaned(&state);
    }

    /// The pinned guest image as image sync leaves it: large, with its hints.
    fn guest_image() -> Value {
        json!({"id": Uuid::from_u128(4), "name": "studio-vm-guest-r1", "status": "active",
            "os_distro": "ubuntu", "cf_studio_artifact": "registry.example/guest@sha256:1",
            "size": 16u64 << 30, "virtual_size": 16u64 << 30, "min_disk": 16})
    }

    fn probe_root(state: &fake_cloud::Shared) -> Value {
        let s = state.lock().unwrap();
        s.log
            .iter()
            .find(|r| r.0 == Method::POST && r.1 == "/v2.1/servers")
            .unwrap()
            .2["server"]["block_device_mapping_v2"][0]
            .clone()
    }

    #[tokio::test]
    async fn the_probe_boots_from_a_small_cloud_init_image_over_the_guest_image() {
        let (local, state) = fake_cloud::start().await;
        with_cloud_image(&state);
        state.lock().unwrap().images.push(guest_image());
        let mut t = target(Some(json!([])));
        t.image = Some(Uuid::from_u128(4));
        let report = run(
            &cloud(&local, &t),
            &t,
            &quick(Some("http://127.0.0.1:9".into())),
        )
        .await;
        assert_eq!(probe_root(&state)["uuid"], json!(Uuid::from_u128(22)));
        let network = by_id(&report, "network");
        assert!(
            !network.ok && !network.detail.contains("guest image"),
            "{network:?}"
        );
        assert_cleaned(&state);
    }

    #[tokio::test]
    async fn without_a_cloud_init_image_the_probe_boots_from_the_guest_image_and_says_so() {
        let (local, state) = fake_cloud::start().await;
        state.lock().unwrap().images = vec![
            guest_image(),
            json!({"id": Uuid::from_u128(23), "name": "Windows", "status": "active", "size": 10}),
        ];
        let mut t = target(Some(json!([])));
        t.image = Some(Uuid::from_u128(4));
        let report = run(
            &cloud(&local, &t),
            &t,
            &quick(Some("http://127.0.0.1:9".into())),
        )
        .await;
        let root = probe_root(&state);
        assert_eq!(root["uuid"], json!(Uuid::from_u128(4)));
        assert_eq!(root["volume_size"], 40);
        assert!(by_id(&report, "probe").ok);
        let network = by_id(&report, "network");
        assert!(
            !network.ok
                && network.detail.contains(
                    "booting from the 16 GiB guest image may take longer than the check allows"
                ),
            "{network:?}"
        );
        assert_cleaned(&state);
    }

    #[tokio::test]
    async fn a_moved_backend_address_is_said_with_a_backend_cidr_to_set() {
        let detected = Ipv4Addr::new(10, 0, 31, 180);
        let report = Report {
            checks: vec![Check::pass("network", "the backend reached the probe VM")],
            detected_backend_ip: Some(detected),
            infrastructure_request: String::new(),
        };
        // Recorded 10.0.0.1 before: still green (the new address is
        // recorded), with the /23 to set as backend_cidr, never set.
        let mut t = target(None);
        assert!(moved(&t, detected));
        let (main, _, recorded) = fold(&report, &t, None);
        assert!(main.ok, "{main:?}");
        assert_eq!(recorded, Some(detected));
        assert!(main.detail.contains("changed from 10.0.0.1"), "{main:?}");
        let fix = main.fix.clone().unwrap();
        assert!(fix.contains("backend_cidr to 10.0.30.0/23"), "{fix}");
        // Neutron shows the address in a subnet: that network is suggested.
        let (main, _, _) = fold(&report, &t, Some("10.0.16.0/20"));
        assert!(main.fix.unwrap().contains("backend_cidr to 10.0.16.0/20"));
        // Unchanged: nothing to say.
        t.backend_ip = Some(detected);
        assert!(!moved(&t, detected));
        let (main, _, _) = fold(&report, &t, None);
        assert!(main.ok && main.fix.is_none() && !main.detail.contains("changed"));
        // A backend network holding the address: said, nothing to do.
        t.backend_ip = Some(Ipv4Addr::new(10, 0, 30, 207));
        t.backend_cidr = Some("10.0.30.0/23".into());
        assert!(!moved(&t, detected));
        let (main, more, _) = fold(&report, &t, None);
        assert!(main.ok && main.fix.is_none(), "{main:?}");
        assert!(main.detail.contains("inside backend_cidr 10.0.30.0/23"));
        assert_eq!(more[0].id, "gateway_path");
        // One that does not hold it: the check fails, the fix says so.
        t.backend_cidr = Some("10.0.40.0/24".into());
        let (main, _, _) = fold(&report, &t, None);
        assert!(!main.ok, "{main:?}");
        assert!(main.detail.contains("outside backend_cidr 10.0.40.0/24"));
    }

    #[tokio::test]
    async fn the_backend_nodes_subnet_is_found_through_its_neutron_port() {
        let (local, state) = fake_cloud::start().await;
        {
            let mut s = state.lock().unwrap();
            s.ports.insert(
                "node".into(),
                json!({"id": "node", "fixed_ips": [
                    {"ip_address": "10.0.31.180", "subnet_id": "nodes"}]}),
            );
            s.subnets.insert(
                "nodes".into(),
                json!({"id": "nodes", "cidr": "10.0.16.0/20", "ip_version": 4}),
            );
            s.ports.insert(
                "wide".into(),
                json!({"id": "wide", "fixed_ips": [
                    {"ip_address": "10.1.0.5", "subnet_id": "wide"}]}),
            );
            s.subnets.insert(
                "wide".into(),
                json!({"id": "wide", "cidr": "10.0.0.0/8", "ip_version": 4}),
            );
        }
        let http = crate::driver::client().build().unwrap();
        let api = fake_cloud::catalog(&http, &local);
        assert_eq!(
            node_network(&api, Ipv4Addr::new(10, 0, 31, 180))
                .await
                .as_deref(),
            Some("10.0.16.0/20")
        );
        // Too wide for backend_cidr, or no port: the /23 is suggested instead.
        assert_eq!(node_network(&api, Ipv4Addr::new(10, 1, 0, 5)).await, None);
        assert_eq!(node_network(&api, Ipv4Addr::new(10, 0, 9, 9)).await, None);
        assert_eq!(around(Ipv4Addr::new(10, 0, 31, 180)), "10.0.30.0/23");
    }

    #[tokio::test]
    async fn a_probe_still_building_is_a_slow_boot_warning_not_a_network_failure() {
        for task in [Some("block_device_mapping"), None] {
            let (local, state) = fake_cloud::start().await;
            with_cloud_image(&state);
            {
                let mut s = state.lock().unwrap();
                s.server_status = Some("BUILD".into());
                s.server_task = task.map(str::to_owned);
            }
            let t = target(Some(json!([{"cidr": "192.0.2.10/32", "ports": [443]}])));
            let options = quick(Some("http://127.0.0.1:9".into()));
            let report = run(&cloud(&local, &t), &t, &options).await;
            assert!(by_id(&report, "probe").ok);
            let network = by_id(&report, "network");
            assert!(!network.ok && network.warning, "{network:?}");
            // Debian 12, 400 MiB: the smallest cloud-init image.
            assert!(
                network.detail.starts_with(
                    "the probe VM did not finish booting within 1 min (boot volume from a 1 GiB image"
                ),
                "{network:?}"
            );
            assert_eq!(
                network.detail.contains("still being created"),
                task.is_some(),
                "{network:?}"
            );
            let fix = network.fix.as_deref().unwrap();
            assert!(
                !fix.contains("TCP 3003") && fix.contains("Nothing to ask"),
                "{fix}"
            );
            // The paths after it are untested warnings, not failures.
            for id in ["backend_ip", "gateway", "egress_1"] {
                let c = by_id(&report, id);
                assert!(c.warning && c.detail.starts_with("not tested"), "{c:?}");
            }
            // Nothing for the infrastructure team.
            assert!(!report.infrastructure_request.contains("- network:"));
            assert!(report.infrastructure_request.contains("cloud's pace"));
            // On the readiness report: warnings only, so nothing blocks.
            let (main, more, detected) = fold(&report, &t, None);
            assert!(main.id == "backend_path" && main.warning, "{main:?}");
            assert!(
                !main.blocks() && more.iter().all(|c| !c.blocks()),
                "{more:?}"
            );
            assert_eq!(detected, None);
            assert_eq!(
                options.progress.get().as_deref(),
                Some("deleting the probe VM")
            );
            assert_cleaned(&state);
        }
    }

    #[tokio::test]
    async fn the_probe_says_where_it_is_while_it_waits() {
        let (local, state) = fake_cloud::start().await;
        with_cloud_image(&state);
        {
            let mut s = state.lock().unwrap();
            s.server_status = Some("BUILD".into());
            s.server_task = Some("block_device_mapping".into());
        }
        let t = target(None);
        let mut options = quick(None);
        options.timing.base = Duration::from_secs(60);
        options.timing.cap = Duration::from_secs(60);
        let progress = options.progress.clone();
        let cloud = cloud(&local, &t);
        let running = tokio::spawn(async move { run(&cloud, &t, &options).await });
        let mut said = None;
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            said = progress.get();
            if said.as_deref().is_some_and(|s| s.contains("boot volume")) {
                break;
            }
        }
        running.abort();
        assert_eq!(
            said.as_deref(),
            Some("creating the probe VM's boot volume from a 1 GiB image (waiting up to 1 min)")
        );
    }

    #[test]
    fn a_volume_quota_fault_names_the_volume_type() {
        let fault = "Build of instance x aborted: VolumeSizeExceedsAvailableQuota: Requested \
                     volume or snapshot exceeds allowed gigabytes_default quota. Requested 40G, \
                     quota is 0G and 0G has been consumed.";
        let said = volume_quota(fault, 40, Some("standard")).unwrap();
        assert!(
            said.starts_with("volume type standard has no quota"),
            "{said}"
        );
        let said = volume_quota(fault, 40, None).unwrap();
        assert!(said.contains("default volume type has no quota"), "{said}");
        assert_eq!(volume_quota("No valid host was found.", 40, None), None);
    }

    #[tokio::test]
    async fn a_failed_boot_or_no_image_is_the_probes_fault() {
        let (local, state) = fake_cloud::start().await;
        let t = target(None);
        // No image at all.
        let report = run(&cloud(&local, &t), &t, &quick(None)).await;
        let probe = by_id(&report, "probe");
        assert!(!probe.ok && probe.detail.contains("no image"), "{probe:?}");
        assert_cleaned(&state);
        // The server goes to ERROR.
        with_cloud_image(&state);
        state.lock().unwrap().server_status = Some("ERROR".into());
        let report = run(&cloud(&local, &t), &t, &quick(None)).await;
        let probe = by_id(&report, "probe");
        assert!(
            !probe.ok && probe.detail.contains("No valid host"),
            "{probe:?}"
        );
        assert_cleaned(&state);
    }

    #[tokio::test]
    async fn a_cloud_that_does_not_answer_fails_the_cloud_api_only() {
        let t = target(None);
        let report = run(&cloud("http://127.0.0.1:9", &t), &t, &quick(None)).await;
        let api = by_id(&report, "cloud_api");
        assert!(!api.ok, "{api:?}");
        assert!(
            report
                .checks
                .iter()
                .skip(1)
                .all(|c| c.detail.starts_with("not run"))
        );
    }

    #[tokio::test]
    async fn leftovers_of_an_interrupted_check_are_swept() {
        let (local, state) = fake_cloud::start().await;
        with_cloud_image(&state);
        {
            let mut s = state.lock().unwrap();
            s.servers.insert("left".into(), json!({"id": "left", "name": probe_name(), "status": "ACTIVE", "tags": [PROBE_TAG], "metadata": {}}));
            s.servers.insert("other".into(), json!({"id": "other", "name": "studio-vm-probe-ffffffff", "status": "ACTIVE", "tags": [PROBE_TAG], "metadata": {}}));
        }
        let t = target(None);
        let reach = listener(json!({"source": "10.0.0.1", "done": true, "results": {
            "gateway": {"ok": true, "detail": "HTTP 200"}}}))
        .await;
        let report = run(&cloud(&local, &t), &t, &quick(Some(reach))).await;
        assert!(by_id(&report, "backend_ip").ok);
        let s = state.lock().unwrap();
        assert!(!s.servers.contains_key("left"));
        // Another installation's probe is not this one's to delete.
        assert!(s.servers.contains_key("other"));
    }

    #[test]
    fn the_smallest_fitting_flavor_and_a_cloud_init_image_are_chosen() {
        let flavors = json!({"flavors": [
            {"id": "a", "vcpus": 1, "ram": 512, "disk": 0},
            {"id": "b", "vcpus": 2, "ram": 2048, "disk": 0},
            {"id": "c", "vcpus": 1, "ram": 1024, "disk": 0, "OS-FLV-DISABLED:disabled": true}
        ]});
        assert_eq!(flavor(&flavors).as_deref(), Some("b"));
        assert_eq!(
            flavor(&json!({"flavors": [{"id": "a", "vcpus": 1, "ram": 512}]})).as_deref(),
            Some("a")
        );
        assert_eq!(flavor(&json!({"flavors": []})), None);
        let images = json!({"images": [
            {"id": Uuid::from_u128(1), "name": "cirros-0.6", "status": "active", "size": 1},
            {"id": Uuid::from_u128(2), "name": "img", "os_distro": "ubuntu", "status": "active", "size": 5},
            {"id": Uuid::from_u128(3), "name": "debian", "status": "queued", "size": 1},
            {"id": Uuid::from_u128(4), "name": "studio-vm-guest", "os_distro": "ubuntu", "status": "active", "size": 2, "cf_studio_artifact": "a"},
            {"id": Uuid::from_u128(5), "name": "probe ubuntu", "status": "active", "size": 1, "cf_studio_upload_probe": "yes"}
        ]});
        assert_eq!(cloud_image(&images), Some((Uuid::from_u128(2), 10, 1)));
    }

    #[test]
    fn the_script_gets_one_test_per_port_and_only_what_it_can_test() {
        let t = target(Some(json!([
            {"cidr": "192.0.2.5/32", "ports": [443, 22]},
            {"cidr": "198.51.100.53/32", "protocol": "udp", "ports": [53, 123]},
            {"cidr": "203.0.113.0/24", "ports": [443]}
        ])));
        let (tests, skipped) = outbound(&t);
        let ids: Vec<&str> = tests.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["gateway", "egress_1/443", "egress_1/22", "egress_2/53"]
        );
        assert_eq!(skipped.iter().map(|s| s.0).collect::<Vec<_>>(), [2, 3]);
        let data = user_data("t0ken", &tests);
        let config: Value = serde_json::from_str(&data["#cloud-config\n".len()..]).unwrap();
        let files = config["write_files"].as_array().unwrap();
        assert_eq!(files[0]["permissions"], "0700");
        let written: Value = serde_json::from_slice(
            &STANDARD
                .decode(files[1]["content"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(written["port"], 3003);
        assert_eq!(written["checks"][3]["kind"], "dns");
    }
}
