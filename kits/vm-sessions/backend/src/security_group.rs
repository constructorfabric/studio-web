//! The session security group Studio manages (#1341 B), where the settings
//! name none: `studio-vm-sessions-<installation>` in the cloud project,
//! tagged by Studio, holding exactly
//!
//! - ingress: TCP on the IDE runtime's port (3003) from `backend_ip/32`, or
//!   from `backend_cidr` where the settings name that network;
//! - egress: TCP to the gateway URL's address and port, and each entry of
//!   `egress_allow` (protocol, network, each port), DNS among them where the
//!   list names it;
//!
//! and nothing else: Neutron's default "any" egress rules (IPv4 and IPv6) are
//! removed. Where the settings leave `egress_allow` unset the installation
//! has not closed session egress (the guest's own firewall stays open too),
//! so the group keeps one IPv4 "any" egress rule instead of the list; IPv6 is
//! removed either way. [`ensure`] creates or reconciles it, adding missing rules before
//! removing extra ones so a running session keeps its paths while the group
//! changes. It is idempotent, and it never touches a group that does not
//! carry both of Studio's tags, whatever the cloud's filter answered.
use std::net::Ipv4Addr;

use anyhow::{Result, anyhow, bail, ensure};
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::egress::{EgressRule, Protocol};
use crate::openstack::{Catalog, uuid};

/// The tag every group Studio manages for sessions carries.
pub const TAG: &str = "cf-studio-vm-sessions";
/// The tag of the readiness probe's temporary group and server.
pub const PROBE_TAG: &str = "cf-studio-vm-probe";

/// The installation's short id: eight hex digits of SHA-256 over
/// `STUDIO_INSTALLATION_ID` (the chart writes `<namespace>/<release>`), so two
/// installations sharing a cloud project keep apart groups.
pub fn installation() -> String {
    short_id(&std::env::var("STUDIO_INSTALLATION_ID").unwrap_or_else(|_| "studio".into()))
}

pub fn short_id(installation: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, installation.as_bytes());
    digest.as_ref()[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The tag naming the installation a managed group belongs to.
pub fn installation_tag(installation: &str) -> String {
    format!("cf-studio-installation-{installation}")
}

pub fn session_group_name(installation: &str) -> String {
    format!("studio-vm-sessions-{installation}")
}

/// One rule as Studio writes it: IPv4, no remote group, one port range.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rule {
    pub ingress: bool,
    /// `None`: any protocol on any port (the open egress rule alone).
    pub protocol: Option<Protocol>,
    pub min: u16,
    pub max: u16,
    pub cidr: String,
}

impl Rule {
    fn tcp(ingress: bool, cidr: String, port: u16) -> Self {
        Rule {
            ingress,
            protocol: Some(Protocol::Tcp),
            min: port,
            max: port,
            cidr,
        }
    }

    /// IPv4 egress anywhere: where the installation has not closed egress.
    pub fn open_egress() -> Self {
        Rule {
            ingress: false,
            protocol: None,
            min: 0,
            max: 0,
            cidr: "0.0.0.0/0".into(),
        }
    }

    /// A Neutron rule as one of Studio's, `None` for anything Studio never
    /// writes (IPv6, no network, a remote group, another protocol, no ports).
    fn of_neutron(rule: &Value) -> Option<Self> {
        if rule["ethertype"].as_str().is_some_and(|e| e != "IPv4")
            || !rule["remote_group_id"].is_null()
        {
            return None;
        }
        let prefix = rule["remote_ip_prefix"].as_str();
        if rule["direction"] == "egress"
            && rule["protocol"].is_null()
            && rule["port_range_min"].is_null()
            && prefix.is_none_or(|p| p == "0.0.0.0/0")
        {
            return Some(Rule::open_egress());
        }
        let protocol = match rule["protocol"].as_str()? {
            "tcp" | "6" => Protocol::Tcp,
            "udp" | "17" => Protocol::Udp,
            _ => return None,
        };
        let (ip, bits) = prefix?.split_once('/')?;
        let ip: Ipv4Addr = ip.parse().ok()?;
        let bits: u8 = bits.parse().ok().filter(|b| *b <= 32)?;
        Some(Rule {
            ingress: rule["direction"] == "ingress",
            protocol: Some(protocol),
            min: u16::try_from(rule["port_range_min"].as_u64()?).ok()?,
            max: u16::try_from(rule["port_range_max"].as_u64()?).ok()?,
            cidr: format!("{}/{bits}", masked(ip, bits)),
        })
    }

    fn neutron(&self, group: Uuid) -> Value {
        let mut rule = json!({
            "security_group_id": group,
            "direction": if self.ingress { "ingress" } else { "egress" },
            "ethertype": "IPv4",
            "remote_ip_prefix": self.cidr,
        });
        if let Some(protocol) = self.protocol {
            rule["protocol"] = json!(match protocol {
                Protocol::Tcp => "tcp",
                Protocol::Udp => "udp",
            });
            rule["port_range_min"] = json!(self.min);
            rule["port_range_max"] = json!(self.max);
        }
        json!({"security_group_rule": rule})
    }
}

fn masked(ip: Ipv4Addr, bits: u8) -> Ipv4Addr {
    let mask = if bits == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(bits))
    };
    Ipv4Addr::from(u32::from(ip) & mask)
}

/// The gateway URL's address and port, as a group rule needs it: an IPv4
/// address (a group matches no host name).
pub fn gateway_target(url: &str) -> Result<(Ipv4Addr, u16)> {
    let parsed = reqwest::Url::parse(url).map_err(|_| anyhow!("invalid gateway URL"))?;
    let host = parsed
        .host_str()
        .and_then(|h| h.parse::<Ipv4Addr>().ok())
        .ok_or_else(|| {
            anyhow!(
                "a Studio-managed security group needs the gateway URL to name an IPv4 address, \
                 not a host name"
            )
        })?;
    Ok((host, parsed.port_or_known_default().unwrap_or(80)))
}

/// The egress rules a session (or the probe) needs: the gateway, then each
/// entry of the allow-list, one rule per port; without a list (egress not
/// closed), IPv4 anywhere.
pub fn egress_rules(
    gateway: Option<(Ipv4Addr, u16)>,
    allow: Option<&[EgressRule]>,
) -> Result<Vec<Rule>> {
    let Some(allow) = allow else {
        return Ok(vec![Rule::open_egress()]);
    };
    crate::egress::validate(allow)?;
    let mut rules = vec![];
    if let Some((host, port)) = gateway {
        rules.push(Rule::tcp(false, format!("{host}/32"), port));
    }
    for entry in allow {
        let (ip, bits) = entry
            .cidr
            .split_once('/')
            .ok_or_else(|| anyhow!("invalid egress network"))?;
        let ip: Ipv4Addr = ip.parse()?;
        let bits: u8 = bits.parse()?;
        for port in &entry.ports {
            rules.push(Rule {
                ingress: false,
                protocol: Some(entry.protocol),
                min: *port,
                max: *port,
                cidr: format!("{}/{bits}", masked(ip, bits)),
            });
        }
    }
    rules.sort();
    rules.dedup();
    Ok(rules)
}

/// The session group's rules: the backend's ingress on `port` from `source`
/// (`backend_ip/32`, or `backend_cidr`: [`crate::settings::Settings::backend_source`]),
/// and [`egress_rules`].
pub fn session_rules(
    source: &str,
    port: u16,
    gateway: Option<(Ipv4Addr, u16)>,
    allow: Option<&[EgressRule]>,
) -> Result<Vec<Rule>> {
    let (network, prefix) = crate::settings::backend_network(source)
        .map_err(|_| anyhow!("a private backend IPv4 address or network is required"))?;
    let mut rules = egress_rules(gateway, allow)?;
    rules.push(Rule::tcp(true, format!("{network}/{prefix}"), port));
    rules.sort();
    Ok(rules)
}

/// What [`ensure`] did.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub id: Uuid,
    pub created: bool,
    pub added: usize,
    pub removed: usize,
}

fn tagged(group: &Value, tags: &[String]) -> bool {
    let has = group["tags"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    tags.iter().all(|t| has.iter().any(|h| h == t.as_str()))
}

/// The one group named `name` carrying every tag of `tags`, if there is one.
/// Two such groups are an error: Studio cannot tell which one sessions use.
pub async fn find(api: &Catalog<'_>, name: &str, tags: &[String]) -> Result<Option<Value>> {
    let listed = api
        .get(
            "network",
            &format!("security-groups?tags={}&name={name}", tags.join(",")),
        )
        .await?;
    let mine: Vec<&Value> = listed["security_groups"]
        .as_array()
        .ok_or_else(|| anyhow!("invalid security group list"))?
        .iter()
        .filter(|g| g["name"] == name && tagged(g, tags))
        .collect();
    match mine.as_slice() {
        [] => Ok(None),
        [group] => Ok(Some((*group).clone())),
        _ => bail!("more than one security group named {name} is tagged by Studio"),
    }
}

/// Create or reconcile the group `name` with `tags` so it holds exactly
/// `wanted`.
pub async fn ensure(
    api: &Catalog<'_>,
    name: &str,
    tags: &[String],
    wanted: &[Rule],
) -> Result<Outcome> {
    let (group, created) = match find(api, name, tags).await? {
        Some(group) => (group, false),
        None => {
            let made = api
                .post(
                    "network",
                    "security-groups",
                    json!({"security_group": {"name": name,
                        "description": "Managed by Constructor Studio: VM session network rules. Changes are reverted."}}),
                )
                .await?;
            let id = uuid(&made["security_group"]["id"])?;
            let tagged = api
                .call(
                    "network",
                    Method::PUT,
                    &format!("security-groups/{id}/tags"),
                    Some(json!({"tags": tags})),
                )
                .await;
            if tagged.is_err() {
                // An untagged group is one Studio would never touch again.
                let _ = api
                    .call(
                        "network",
                        Method::DELETE,
                        &format!("security-groups/{id}"),
                        None,
                    )
                    .await;
                bail!("the cloud refused to tag Studio's security group");
            }
            let group = api.get("network", &format!("security-groups/{id}")).await?;
            (group["security_group"].clone(), true)
        }
    };
    let id = uuid(&group["id"])?;
    let mut present: Vec<Rule> = vec![];
    let mut extra: Vec<String> = vec![];
    for rule in group["security_group_rules"]
        .as_array()
        .ok_or_else(|| anyhow!("invalid security group"))?
    {
        match Rule::of_neutron(rule) {
            Some(r) if wanted.contains(&r) && !present.contains(&r) => present.push(r),
            _ => extra.push(
                rule["id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("invalid security group rule"))?
                    .to_owned(),
            ),
        }
    }
    let mut added = 0;
    for rule in wanted.iter().filter(|r| !present.contains(r)) {
        api.post("network", "security-group-rules", rule.neutron(id))
            .await?;
        added += 1;
    }
    for rule in &extra {
        api.call(
            "network",
            Method::DELETE,
            &format!("security-group-rules/{rule}"),
            None,
        )
        .await?;
    }
    Ok(Outcome {
        id,
        created,
        added,
        removed: extra.len(),
    })
}

/// Delete a group Studio made, only if it carries `tags`.
pub async fn remove(api: &Catalog<'_>, id: Uuid, tags: &[String]) -> Result<()> {
    let Some(group) = api
        .call(
            "network",
            Method::GET,
            &format!("security-groups/{id}"),
            None,
        )
        .await?
    else {
        return Ok(());
    };
    ensure!(
        tagged(&group["security_group"], tags),
        "refusing to delete a security group Studio did not tag"
    );
    api.call(
        "network",
        Method::DELETE,
        &format!("security-groups/{id}"),
        None,
    )
    .await?;
    Ok(())
}

/// The session group's tags for this installation.
pub fn session_tags(installation: &str) -> Vec<String> {
    vec![TAG.to_owned(), installation_tag(installation)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_cloud;

    const BACKEND: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 1);

    // Where egress is closed the gateway lies inside the list (the
    // settings refuse it otherwise): its rule is the entry's.
    fn allow() -> Vec<EgressRule> {
        serde_json::from_value(json!([
            {"cidr": "192.0.2.10/32", "ports": [8091]},
            {"cidr": "192.0.2.0/24", "ports": [443, 22]},
            {"cidr": "198.51.100.53/32", "protocol": "udp", "ports": [53]}
        ]))
        .unwrap()
    }

    fn wanted() -> Vec<Rule> {
        session_rules(
            "10.0.0.1/32",
            3003,
            Some((Ipv4Addr::new(192, 0, 2, 10), 8091)),
            Some(&allow()),
        )
        .unwrap()
    }

    #[test]
    fn the_installation_id_is_short_and_stable() {
        assert_eq!(short_id("studio/web").len(), 8);
        assert_eq!(short_id("studio/web"), short_id("studio/web"));
        assert_ne!(short_id("studio/web"), short_id("other/web"));
        assert_eq!(
            session_group_name("0a1b2c3d"),
            "studio-vm-sessions-0a1b2c3d"
        );
    }

    #[test]
    fn the_group_holds_the_backend_ingress_the_gateway_and_the_list() {
        let rules = wanted();
        assert_eq!(rules.len(), 5);
        assert!(rules.contains(&Rule::tcp(true, "10.0.0.1/32".into(), 3003)));
        assert!(rules.contains(&Rule::tcp(false, "192.0.2.10/32".into(), 8091)));
        assert!(rules.contains(&Rule::tcp(false, "192.0.2.0/24".into(), 22)));
        assert!(
            rules
                .iter()
                .any(|r| r.protocol == Some(Protocol::Udp) && r.min == 53)
        );
        // A host name cannot be matched by a group.
        assert!(gateway_target("http://studio.example.com:8091/cf").is_err());
        assert_eq!(
            gateway_target("https://192.0.2.10/cf").unwrap(),
            (Ipv4Addr::new(192, 0, 2, 10), 443)
        );
        // A public backend address or an open list is refused.
        assert!(session_rules("203.0.113.1/32", 3003, None, Some(&[])).is_err());
        let open: Vec<EgressRule> =
            serde_json::from_value(json!([{"cidr": "0.0.0.0/0", "ports": [443]}])).unwrap();
        assert!(session_rules("10.0.0.1/32", 3003, None, Some(&open)).is_err());
        // No list: egress is not closed, and the group says so with one rule.
        assert_eq!(
            session_rules("10.0.0.1/32", 3003, None, None).unwrap(),
            vec![
                Rule::open_egress(),
                Rule::tcp(true, "10.0.0.1/32".into(), 3003)
            ]
        );
        // A backend network: the ingress admits it whole; a wide or public
        // one is refused.
        assert_eq!(
            session_rules("10.0.30.0/23", 3003, None, None).unwrap(),
            vec![
                Rule::open_egress(),
                Rule::tcp(true, "10.0.30.0/23".into(), 3003)
            ]
        );
        assert!(session_rules("10.0.0.0/8", 3003, None, None).is_err());
        assert!(session_rules("198.51.100.0/24", 3003, None, None).is_err());
    }

    #[tokio::test]
    async fn a_new_group_is_created_tagged_and_closed() {
        let (local, state) = fake_cloud::start().await;
        let http = crate::driver::client().build().unwrap();
        let api = fake_cloud::catalog(&http, &local);
        let tags = session_tags("0a1b2c3d");
        let name = session_group_name("0a1b2c3d");
        let outcome = ensure(&api, &name, &tags, &wanted()).await.unwrap();
        assert!(outcome.created);
        assert_eq!((outcome.added, outcome.removed), (5, 2));
        let s = state.lock().unwrap();
        let group = &s.groups[&outcome.id.to_string()];
        assert_eq!(group["tags"], json!(tags));
        let rules = &group["security_group_rules"];
        // Neutron's default egress is gone; the group closes egress to the list
        // and admits the backend alone.
        assert!(crate::egress::group_closes(rules, BACKEND, &allow()));
        crate::openstack::check_group(rules, "10.0.0.1/32", 3003).unwrap();
        assert_eq!(rules.as_array().unwrap().len(), 5);
    }

    #[tokio::test]
    async fn a_second_run_changes_nothing_and_a_change_is_reconciled() {
        let (local, state) = fake_cloud::start().await;
        let http = crate::driver::client().build().unwrap();
        let api = fake_cloud::catalog(&http, &local);
        let tags = session_tags("0a1b2c3d");
        let name = session_group_name("0a1b2c3d");
        let first = ensure(&api, &name, &tags, &wanted()).await.unwrap();
        let again = ensure(&api, &name, &tags, &wanted()).await.unwrap();
        assert_eq!(
            again,
            Outcome {
                id: first.id,
                created: false,
                added: 0,
                removed: 0
            }
        );
        // Somebody opens the group by hand; a new backend address is saved.
        {
            let mut s = state.lock().unwrap();
            let group = s.groups.get_mut(&first.id.to_string()).unwrap();
            group["security_group_rules"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                "id": "manual", "direction": "egress", "ethertype": "IPv4", "protocol": null,
                "remote_ip_prefix": "0.0.0.0/0", "remote_group_id": null,
                "port_range_min": null, "port_range_max": null}));
        }
        let moved = session_rules(
            "10.0.0.2/32",
            3003,
            Some((Ipv4Addr::new(192, 0, 2, 10), 8091)),
            Some(&allow()),
        )
        .unwrap();
        let outcome = ensure(&api, &name, &tags, &moved).await.unwrap();
        assert_eq!(
            (outcome.created, outcome.added, outcome.removed),
            (false, 1, 2)
        );
        let s = state.lock().unwrap();
        let rules = &s.groups[&first.id.to_string()]["security_group_rules"];
        crate::openstack::check_group(rules, "10.0.0.2/32", 3003).unwrap();
        assert!(crate::egress::group_closes(
            rules,
            Ipv4Addr::new(10, 0, 0, 2),
            &allow()
        ));
        // Added before removed: the new ingress exists before the old one goes.
        // The first run made 5 and removed 2; the idempotent one nothing.
        let order: Vec<Method> = s
            .log
            .iter()
            .filter(|r| r.1.contains("security-group-rules"))
            .map(|r| r.0.clone())
            .collect();
        assert_eq!(order[7..], [Method::POST, Method::DELETE, Method::DELETE]);
    }

    #[tokio::test]
    async fn groups_without_studios_tags_are_never_touched() {
        let (local, state) = fake_cloud::start().await;
        let name = session_group_name("0a1b2c3d");
        let foreign = {
            let mut s = state.lock().unwrap();
            // Same name, no tags; and the other installation's group.
            let open = json!([{"id": "r1", "direction": "egress", "ethertype": "IPv4",
                "protocol": null, "remote_ip_prefix": null, "remote_group_id": null}]);
            let a = s.group(&name, &[], open.as_array().unwrap().clone());
            let b = s.group(&name, &[TAG, "cf-studio-installation-ffffffff"], vec![]);
            (a, b)
        };
        let http = crate::driver::client().build().unwrap();
        let api = fake_cloud::catalog(&http, &local);
        let tags = session_tags("0a1b2c3d");
        let outcome = ensure(&api, &name, &tags, &wanted()).await.unwrap();
        assert!(outcome.created);
        {
            let s = state.lock().unwrap();
            assert_eq!(
                s.groups[&foreign.0]["security_group_rules"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            assert!(
                s.groups[&foreign.1]["security_group_rules"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            let touched: Vec<&String> = s
                .log
                .iter()
                .filter(|r| r.0 != Method::GET)
                .map(|r| &r.1)
                .collect();
            assert!(
                touched
                    .iter()
                    .all(|p| !p.contains(&foreign.0) && !p.contains(&foreign.1))
            );
        }
        // Removing refuses an untagged group.
        let untagged: Uuid = foreign.0.parse().unwrap();
        assert!(remove(&api, untagged, &tags).await.is_err());
        assert!(state.lock().unwrap().groups.contains_key(&foreign.0));
    }

    #[tokio::test]
    async fn two_tagged_groups_are_ambiguous() {
        let (local, state) = fake_cloud::start().await;
        let name = session_group_name("0a1b2c3d");
        let tags = session_tags("0a1b2c3d");
        {
            let mut s = state.lock().unwrap();
            let t: Vec<&str> = tags.iter().map(String::as_str).collect();
            s.group(&name, &t, vec![]);
            s.group(&name, &t, vec![]);
        }
        let http = crate::driver::client().build().unwrap();
        let api = fake_cloud::catalog(&http, &local);
        assert!(ensure(&api, &name, &tags, &wanted()).await.is_err());
    }

    #[tokio::test]
    async fn without_a_list_the_group_keeps_ipv4_egress_only() {
        let (local, state) = fake_cloud::start().await;
        let http = crate::driver::client().build().unwrap();
        let api = fake_cloud::catalog(&http, &local);
        let tags = session_tags("0a1b2c3d");
        let rules = session_rules("10.0.0.1/32", 3003, None, None).unwrap();
        let outcome = ensure(&api, &session_group_name("0a1b2c3d"), &tags, &rules)
            .await
            .unwrap();
        // Neutron's IPv4 default is kept as the open rule; IPv6 goes.
        assert_eq!((outcome.added, outcome.removed), (1, 1));
        let s = state.lock().unwrap();
        let kept = &s.groups[&outcome.id.to_string()]["security_group_rules"];
        assert!(
            kept.as_array()
                .unwrap()
                .iter()
                .all(|r| r["ethertype"] != "IPv6")
        );
    }
}
