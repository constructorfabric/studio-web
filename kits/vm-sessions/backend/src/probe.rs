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
//! Its checks, each with a fix: `cloud_api` (sign-in, endpoints, the
//! network), `security_group` (the session group: reconciled where Studio
//! manages it, checked where the settings name one), `probe` (the server
//! itself: flavor, image, quota, boot), `network` (backend → VM on 3003),
//! `backend_ip` (the detected address, offered to save), `gateway`
//! (VM → Studio) and `egress_<n>`, one per allow-list entry. With them comes
//! a plain-English request for the infrastructure team, without secrets.
//!
//! Choices:
//! - **Server**: the smallest enabled flavor with at least 1 GiB of memory
//!   (else at least 512 MiB), booted from a volume of the settings' volume
//!   type, deleted with the server. The image is the guest image the
//!   settings pin when Glance has it active; else the smallest active image
//!   of a cloud-init distribution the project sees (Ubuntu, Debian, Fedora,
//!   CentOS, Rocky, AlmaLinux, openSUSE, RHEL; never Windows or CirrOS).
//!   cloud-init depends on Python 3, so every such image runs the script.
//! - **Its own security group**, `studio-vm-probe-<installation>`, tagged
//!   like the session group: ingress on 3003 from the private ranges (the
//!   backend's NAT'd address is what the probe is there to learn, so it
//!   cannot be the only one admitted; the poll needs a random token), and
//!   the session group's egress, so `gateway` and `egress_<n>` test the same
//!   paths a session gets.
//! - **Always cleaned up**: the server, its port and the group are deleted
//!   when the check ends, after five minutes at most, on error too; a check
//!   first deletes what an interrupted earlier one left (tagged
//!   [`PROBE_TAG`]).
//! - **One at a time per backend replica**, in the background: a cloud boot
//!   outlasts an HTTP call, so `POST` starts it and `GET` reads it.
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow, bail};
use axum::{Extension, Router};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use studio_kit_ports::mcp::{Effect, Run, Tool, ToolSet, object};
use studio_kit_ports::runtime::{GEAR, Refusal};
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::egress::{EgressRule, Protocol};
use crate::openstack::{Catalog, CloudApi, root_volume, uuid};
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
pub const PATH: &str = "/studio-kits/v1/session-settings/network-check";

/// One readiness check's answer: the contract the Readiness screen reads
/// (`readiness::Check` maps one to one).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    pub id: String,
    pub ok: bool,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl CheckResult {
    fn ok(id: &str, detail: impl Into<String>) -> Self {
        CheckResult {
            id: id.into(),
            ok: true,
            detail: detail.into(),
            fix: None,
        }
    }
    fn failed(id: &str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        CheckResult {
            id: id.into(),
            ok: false,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }
}

/// The whole check's answer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub checks: Vec<CheckResult>,
    /// The backend's address as the VM saw it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_backend_ip: Option<Ipv4Addr>,
    /// What to save to the settings to follow the check (`backend_ip`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<Value>,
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
            gateway_url: settings.gateway_url.clone(),
            egress_allow: settings.egress_allow.clone(),
        })
    }
}

/// Timing of one check; tests shorten it and point the poll at a stand-in.
pub struct Options {
    pub deadline: Duration,
    pub poll_every: Duration,
    /// The base URL the poll reaches instead of `http://<fixed ip>:3003`.
    pub reach: Option<String>,
    pub cleanup_wait: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            deadline: Duration::from_secs(300),
            poll_every: Duration::from_secs(5),
            reach: None,
            cleanup_wait: Duration::from_secs(120),
        }
    }
}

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
fn flavor(list: &Value) -> Option<String> {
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
/// distribution, by name or `os_distro`.
fn cloud_image(list: &Value) -> Option<(Uuid, u32)> {
    list["images"]
        .as_array()?
        .iter()
        .filter(|i| i["status"] == "active")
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
            Some((id, volume_gib(i)))
        })
}

/// A probe's root volume: the image's own minimum, never under 10 GiB.
fn volume_gib(image: &Value) -> u32 {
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

/// What the probe saw.
#[derive(Default)]
struct Seen {
    fixed: Option<Ipv4Addr>,
    answer: Option<Value>,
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
    let flavors = api.get("compute", "flavors/detail").await?;
    let flavor = flavor(&flavors)
        .ok_or_else(|| anyhow!("no enabled flavor with at least 512 MiB of memory"))?;
    let guest = match target.image {
        Some(id) => api
            .call("image", Method::GET, &format!("images/{id}"), None)
            .await?
            .filter(|i| i["status"] == "active")
            .map(|_| (id, target.boot_gib)),
        None => None,
    };
    let (image, gib) = match guest {
        Some(found) => found,
        None => cloud_image(&api.get("image", "images?status=active&limit=200").await?)
            .ok_or_else(|| {
                anyhow!(
                    "no image to boot the probe from: neither the Studio guest image nor a \
                     cloud-init image (Ubuntu, Debian, ...) is active in the project"
                )
            })?,
    };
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
        let state = api.get("compute", &format!("servers/{server_id}")).await?;
        if state["server"]["status"] == "ERROR" {
            let fault = state["server"]["fault"]["message"]
                .as_str()
                .unwrap_or("no reason given");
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
        }
        tokio::time::sleep(options.poll_every).await;
    }
}

/// The security group check, alone: what the Readiness screen shows.
pub async fn security_group_check(cloud: &CloudApi, api: &Catalog<'_>) -> CheckResult {
    let id = "security_group";
    match cloud.reconcile_group(api, PORT).await {
        Ok(Some(outcome)) => CheckResult::ok(
            id,
            format!(
                "Studio manages {}{}: {} rule(s) added, {} removed",
                group::session_group_name(&group::installation()),
                if outcome.created {
                    " (created now)"
                } else {
                    ""
                },
                outcome.added,
                outcome.removed
            ),
        ),
        Err(e) => CheckResult::failed(
            id,
            format!("the Studio-managed session group could not be set up: {e}"),
            "Give the application credential the right to manage security groups and their \
             tags in the project (Neutron), and make sure backend_ip, the gateway URL (an IPv4 \
             address where egress is closed) and the egress allow-list are valid",
        ),
        Ok(None) => match cloud.read_session_group(api).await {
            Ok(Some(found)) => {
                match cloud.check_session_rules(&found["security_group_rules"], PORT) {
                    Ok(()) => CheckResult::ok(
                        id,
                        "the security group the settings name admits the backend alone",
                    ),
                    Err(e) => CheckResult::failed(
                        id,
                        format!("the security group the settings name is not usable: {e}"),
                        "Correct its rules (ingress: TCP 3003 from backend_ip/32 only; egress: \
                         the gateway and the egress allow-list), or clear the security group \
                         setting to let Studio manage one",
                    ),
                }
            }
            Ok(None) | Err(_) => CheckResult::failed(
                id,
                "the security group the settings name cannot be read",
                "Check the group id, or clear the setting to let Studio manage the group",
            ),
        },
    }
}

/// Run the whole check.
pub async fn run(cloud: &CloudApi, target: &Target, options: &Options) -> Report {
    let mut checks = vec![];
    let not_run = |id: &str| {
        CheckResult::failed(
            id,
            "not run: an earlier check failed",
            "Fix the failed check above, then run the check again",
        )
    };
    let finish = |checks: Vec<CheckResult>, detected: Option<Ipv4Addr>, subnet: Option<String>| {
        let request = infrastructure_request(target, &checks, detected, subnet.as_deref());
        Report {
            save: detected
                .filter(|d| Some(*d) != target.backend_ip)
                .map(|d| json!({"backend_ip": d})),
            detected_backend_ip: detected,
            checks,
            infrastructure_request: request,
        }
    };
    let later = |checks: &mut Vec<CheckResult>, from: &[&str]| {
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
            checks.push(CheckResult::failed(
                "cloud_api",
                format!("signing in failed: {e}"),
                "Check the identity URL and the application credential: it must belong to the \
                 project, be unexpired, and not be restricted from the compute, network, image \
                 and volume services",
            ));
            later(
                &mut checks,
                &[
                    "security_group",
                    "probe",
                    "network",
                    "backend_ip",
                    "gateway",
                ],
            );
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
        ([], Some(n)) => checks.push(CheckResult::ok(
            "cloud_api",
            format!(
                "signed in to the project; compute, network, image and volume endpoints found; \
                 network {} ({})",
                n["network"]["name"].as_str().unwrap_or("unnamed"),
                subnet.as_deref().unwrap_or("no IPv4 subnet")
            ),
        )),
        ([], None) => {
            checks.push(CheckResult::failed(
                "cloud_api",
                format!("network {} is missing or not readable", target.network),
                "Choose a network of the project the credential belongs to",
            ));
            later(
                &mut checks,
                &[
                    "security_group",
                    "probe",
                    "network",
                    "backend_ip",
                    "gateway",
                ],
            );
            return finish(checks, None, subnet);
        }
        (gone, _) => {
            checks.push(CheckResult::failed(
                "cloud_api",
                format!(
                    "the cloud lists no public endpoint for: {}",
                    gone.join(", ")
                ),
                "Use a cloud (and a credential) whose catalogue has compute, network, image and \
                 volume endpoints",
            ));
            later(
                &mut checks,
                &[
                    "security_group",
                    "probe",
                    "network",
                    "backend_ip",
                    "gateway",
                ],
            );
            return finish(checks, None, subnet);
        }
    }
    checks.push(security_group_check(cloud, &api).await);
    sweep(&api, options.cleanup_wait).await;
    let mut made = Made::default();
    let mut seen = Seen::default();
    let launched = tokio::time::timeout(
        options.deadline,
        launch(&api, target, options, &mut made, &mut seen),
    )
    .await;
    cleanup(&api, made, options.cleanup_wait).await;
    let launched = match launched {
        Ok(result) => result,
        Err(_) if seen.answer.is_some() => Ok(()),
        Err(_) if seen.fixed.is_some() => Err(anyhow!("timeout")),
        Err(_) => Err(anyhow!(
            "the probe server was not created within five minutes"
        )),
    };
    let fixed = seen
        .fixed
        .map_or("its address".to_owned(), |f| f.to_string());
    let subnet_text = subnet
        .clone()
        .unwrap_or_else(|| "the session network".into());
    match (&launched, &seen.answer) {
        (Err(e), None) if e.to_string() != "timeout" => {
            checks.push(CheckResult::failed(
                "probe",
                e.to_string(),
                "Make sure the project has quota for one more small server, port and volume, \
                 an enabled flavor with at least 512 MiB, and the Studio guest image or a \
                 cloud-init image such as Ubuntu or Debian",
            ));
            later(&mut checks, &["network", "backend_ip", "gateway"]);
            return finish(checks, None, subnet);
        }
        _ => checks.push(CheckResult::ok(
            "probe",
            "the probe server was created and deleted",
        )),
    }
    let Some(answer) = seen.answer else {
        checks.push(CheckResult::failed(
            "network",
            format!(
                "the backend could not reach the probe VM at {fixed}:{PORT} within five minutes"
            ),
            format!(
                "Ask the infrastructure team for a route from the Studio backend's cluster to \
                 {subnet_text} on TCP {PORT}, with no firewall on the way dropping it"
            ),
        ));
        later(&mut checks, &["backend_ip", "gateway"]);
        return finish(checks, None, subnet);
    };
    checks.push(CheckResult::ok(
        "network",
        format!("the backend reached the probe VM at {fixed}:{PORT}"),
    ));
    let detected: Option<Ipv4Addr> = answer["source"].as_str().and_then(|s| s.parse().ok());
    checks.push(match (detected, target.backend_ip) {
        (Some(d), _) if !d.is_private() => CheckResult::failed(
            "backend_ip",
            format!("the VM sees the backend connect from {d}, a public address"),
            "Ask the infrastructure team to route the backend's traffic to the session network \
             privately, from one fixed private address",
        ),
        (Some(d), Some(saved)) if d == saved => CheckResult::ok(
            "backend_ip",
            format!("the VM sees the backend connect from {d}, the saved backend_ip"),
        ),
        (Some(d), saved) => CheckResult::failed(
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
        (None, _) => CheckResult::failed(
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
        (None, _) => CheckResult::failed(
            "gateway",
            "no gateway URL: a VM has no address to reach Studio on",
            "Enable backend.sessionApi.vmService in the chart (an internal load balancer on \
             the session API port, 8091), or set gateway_url to an address the session network \
             reaches",
        ),
        (Some(_), Some((true, detail))) => CheckResult::ok("gateway", detail),
        (Some(url), result) => CheckResult::failed(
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
            CheckResult::failed(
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
            CheckResult::ok(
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
            CheckResult::failed(
                &id,
                "the VM did not finish this test",
                "Run the check again",
            )
        } else {
            CheckResult::ok(&id, passed.join("; "))
        });
    }
    finish(checks, detected, subnet)
}

/// A request for the infrastructure team: what Studio needs of the network,
/// with what the check found. Ids of the project and network only, no
/// secret.
pub fn infrastructure_request(
    target: &Target,
    checks: &[CheckResult],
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
    let failed: Vec<String> = checks
        .iter()
        .filter(|c| !c.ok && !c.detail.starts_with("not run"))
        .map(|c| format!("- {}: {}", c.id, c.detail))
        .collect();
    if failed.is_empty() {
        lines.push("Studio's check found every path working.".into());
    } else {
        lines.push("Studio's check found:".into());
        lines.extend(failed);
    }
    lines.join("\n")
}

/// The credential the running driver was built with, by identity URL and
/// project: the check may use it for settings of the same cloud and project,
/// as saving them may retain it. Kept in this kit, never returned.
/// An identity URL, a project, and the credential for them.
type Kept = (String, Uuid, (String, String));
static CREDENTIAL: Mutex<Option<Kept>> = Mutex::new(None);

pub fn remember(auth_url: &str, project: Uuid, credential: (String, String)) {
    if let Ok(mut kept) = CREDENTIAL.lock() {
        *kept = Some((auth_url.to_owned(), project, credential));
    }
}

fn remembered(auth_url: &str, project: Uuid) -> Option<(String, String)> {
    CREDENTIAL
        .lock()
        .ok()?
        .as_ref()
        .filter(|(url, id, _)| url == auth_url && *id == project)
        .map(|(_, _, c)| c.clone())
}

/// The latest check on this replica.
#[derive(Clone, Default, Serialize)]
struct Status {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_epoch_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<Report>,
}

static STATUS: Mutex<Option<Status>> = Mutex::new(None);

fn status() -> Status {
    STATUS
        .lock()
        .ok()
        .and_then(|s| s.clone())
        .unwrap_or(Status {
            state: "none",
            ..Default::default()
        })
}

#[toolkit_macros::api_dto(request)]
struct VmNetworkCheckRequest {
    settings: Option<Value>,
    application_credential_id: Option<String>,
    application_credential_secret: Option<String>,
}

#[toolkit_macros::api_dto(response)]
struct VmNetworkCheckStatus {
    /// `none`, `running` or `done`.
    state: String,
    started_epoch_secs: Option<u64>,
    report: Option<Value>,
}

fn view(status: Status) -> VmNetworkCheckStatus {
    VmNetworkCheckStatus {
        state: status.state.into(),
        started_epoch_secs: status.started_epoch_secs,
        report: status.report.map(|r| json!(r)),
    }
}

async fn get_check(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<crate::admin::Admin>,
) -> ApiResult<JsonBody<VmNetworkCheckStatus>> {
    admin.authorize(&ctx).await?;
    Ok(Json(view(status())))
}

async fn start_check(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<crate::admin::Admin>,
    Json(body): Json<VmNetworkCheckRequest>,
) -> ApiResult<JsonBody<VmNetworkCheckStatus>> {
    let vault = admin.authorize(&ctx).await?;
    let invalid = |m: &str| (admin.refused)(Refusal::Invalid(m.into()));
    let raw = match body.settings {
        Some(raw) => raw,
        None => vault
            .current(&ctx)
            .await
            .map_err(|e| (admin.refused)(e.into()))?
            .map(|r| r.settings)
            .ok_or_else(|| invalid("Save the cloud settings first, or send them with the check"))?,
    };
    let mut settings: Settings =
        serde_json::from_value(raw).map_err(|_| invalid("Invalid settings"))?;
    settings
        .validate()
        .map_err(|e| (admin.refused)(Refusal::Invalid(e.to_string())))?;
    if settings.gateway_url.is_none() {
        settings.gateway_url = crate::gateway::default_url().await;
    }
    let Provider::OpenStack {
        auth_url, project, ..
    } = &settings.provider
    else {
        return Err(invalid("The network check is for OpenStack"));
    };
    let credential = match (
        body.application_credential_id,
        body.application_credential_secret,
    ) {
        (Some(id), Some(secret)) if !id.trim().is_empty() && !secret.trim().is_empty() => {
            (id, secret)
        }
        (None, None) => project.and_then(|p| remembered(auth_url, p)).ok_or_else(|| {
            invalid("Send the application credential with the check, or save the settings with it first")
        })?,
        _ => return Err(invalid("Send both the credential id and its secret")),
    };
    let target = Target::of(&settings).map_err(|e| invalid(&e.to_string()))?;
    let cloud =
        CloudApi::new(settings, credential).map_err(|e| (admin.refused)(Refusal::Internal(e)))?;
    {
        let mut current = STATUS.lock().map_err(|_| invalid("busy"))?;
        if current.as_ref().is_some_and(|s| s.state == "running") {
            return Ok(Json(view(current.clone().unwrap_or_default())));
        }
        *current = Some(Status {
            state: "running",
            started_epoch_secs: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .map(|d| d.as_secs()),
            report: None,
        });
    }
    let cloud = Arc::new(cloud);
    tokio::spawn(async move {
        let report = run(&cloud, &target, &Options::default()).await;
        if let Ok(mut current) = STATUS.lock() {
            let started = current.as_ref().and_then(|s| s.started_epoch_secs);
            *current = Some(Status {
                state: "done",
                started_epoch_secs: started,
                report: Some(report),
            });
        }
    });
    Ok(Json(view(status())))
}

/// The check's routes, on the settings' router: `POST` starts a check (or
/// answers the running one), `GET` reads the latest.
pub fn register(router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    let router = OperationBuilder::get(PATH)
        .operation_id("studio_kits.get_vm_network_check")
        .summary("Read the latest VM network check")
        .description("Platform administrators only. The latest check on this backend replica.")
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<crate::admin::License>([])
        .handler(get_check)
        .json_response_with_schema::<VmNetworkCheckStatus>(openapi, StatusCode::OK, "Check")
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    OperationBuilder::post(PATH)
        .operation_id("studio_kits.start_vm_network_check")
        .summary("Start a VM network check")
        .description(
            "Platform administrators only. Boots a short-lived probe server (deleted afterwards, \
             five minutes at most) to test the cloud API, backend to VM, the backend's address, \
             VM to Studio and each egress entry. Optional unsaved settings and credential.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<crate::admin::License>([])
        .json_request::<VmNetworkCheckRequest>(openapi, "Optional settings and credential")
        .handler(start_check)
        .json_response_with_schema::<VmNetworkCheckStatus>(openapi, StatusCode::OK, "Check")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
}

inventory::submit! {
    ToolSet {
        gear: GEAR,
        order: 153,
        tools: || vec![Tool {
            name: "vm_network_check",
            description: "Check whether VM sessions can work in the cloud: boots a short-lived probe VM \
                (deleted afterwards, at most five minutes) and tests the cloud API, the security group, \
                backend to VM on 3003, the backend's address as the VM sees it (save it as backend_ip \
                with ide_session_settings_set), VM to Studio (gateway) and each egress entry. Each \
                check has a fix; infrastructure_request is a text for the infrastructure team. Waits \
                up to 90 s; if state is still running, call again with result_only. Optional unsaved \
                settings and credential; without them the saved ones.",
            input_schema: || object(json!({
                "settings": {"type": "object"},
                "application_credential_id": {"type": "string"},
                "application_credential_secret": {"type": "string", "writeOnly": true},
                "result_only": {"type": "boolean", "description": "Only wait for and read the latest check; start none."}
            }), &[]),
            effect: Effect::Write,
            experimental: true,
            run: Run::Custom(|api, mut args| Box::pin(async move {
                let result_only = args.remove("result_only").and_then(|v| v.as_bool()).unwrap_or(false);
                let mut answer = if result_only {
                    api.get(PATH, &[]).await?
                } else {
                    api.post(PATH, &[], &Value::Object(args)).await?
                };
                for _ in 0..18 {
                    if answer["state"] != "running" {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    answer = api.get(PATH, &[]).await?;
                }
                Ok(answer)
            })),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_cloud;

    fn target(allow: Option<Value>) -> Target {
        Target {
            project: Some(Uuid::from_u128(1)),
            network: Uuid::from_u128(2),
            image: None,
            boot_gib: 40,
            volume_type: Some("standard".into()),
            backend_ip: Some(Ipv4Addr::new(10, 0, 0, 1)),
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
            deadline: Duration::from_secs(3),
            poll_every: Duration::from_millis(50),
            reach,
            cleanup_wait: Duration::from_millis(200),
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

    fn by_id<'a>(report: &'a Report, id: &str) -> &'a CheckResult {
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
        let report = run(&cloud(&local, &t), &t, &quick(Some(reach))).await;
        for id in [
            "cloud_api",
            "security_group",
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
        assert_eq!(report.save, Some(json!({"backend_ip": "10.0.0.7"})));
        assert!(by_id(&report, "egress_2").detail.contains("not tested"));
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
        assert_cleaned(&state);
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
        assert_eq!(report.save, None);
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
            {"id": Uuid::from_u128(3), "name": "debian", "status": "queued", "size": 1}
        ]});
        assert_eq!(cloud_image(&images), Some((Uuid::from_u128(2), 10)));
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
