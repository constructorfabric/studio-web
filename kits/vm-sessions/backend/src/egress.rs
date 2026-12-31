//! A session's closed egress on a virtual machine (#1224): the allow-list the
//! installation names, the checks that tell whether a runtime confines a
//! session to it, and the lines the guest's firewall reads.
//!
//! Two layers hold it. The runtime's own rules are the authority: on OpenStack
//! the session security group, on KubeVirt the namespace's NetworkPolicy. The
//! guest's nftables, loaded by the boot agent from the same list, are the
//! second layer; the driver never says egress is closed on their account.
use std::net::Ipv4Addr;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The most entries a list may hold, and ports an entry may name.
const MAX_RULES: usize = 64;
const MAX_PORTS: usize = 16;

/// The link-local range cloud metadata answers on: never allowed.
const LINK_LOCAL: (u32, u8) = (0xa9fe_0000, 16);

/// One destination a session may reach: an IPv4 network, a protocol and the
/// ports on it. A host name has no place here: neither a security group nor a
/// NetworkPolicy matches one, so a Git host or a model proxy outside the
/// network is named by its addresses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressRule {
    pub cidr: String,
    #[serde(default)]
    pub protocol: Protocol,
    pub ports: Vec<u16>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Tcp,
    Udp,
}

impl Protocol {
    fn word(self) -> &'static str {
        match self {
            Protocol::Tcp => "tcp",
            Protocol::Udp => "udp",
        }
    }
    /// Neutron's protocol: a name or its IANA number.
    fn of_neutron(v: &Value) -> Option<Self> {
        match v.as_str()? {
            "tcp" | "6" => Some(Protocol::Tcp),
            "udp" | "17" => Some(Protocol::Udp),
            _ => None,
        }
    }
}

/// An IPv4 network as its masked address and prefix; `None` unless it is one.
fn network(cidr: &str) -> Option<(u32, u8)> {
    let (ip, bits) = cidr.split_once('/')?;
    let prefix: u8 = bits.parse().ok()?;
    if prefix > 32 || bits.starts_with('+') {
        return None;
    }
    let addr = u32::from(ip.parse::<Ipv4Addr>().ok()?);
    Some((addr & mask(prefix), prefix))
}

fn mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    }
}

/// Whether `inner` lies wholly within `outer`.
fn within(inner: (u32, u8), outer: (u32, u8)) -> bool {
    inner.1 >= outer.1 && inner.0 & mask(outer.1) == outer.0
}

/// Whether two networks share an address.
fn overlaps(a: (u32, u8), b: (u32, u8)) -> bool {
    within(a, b) || within(b, a)
}

/// The rules the chart refuses for its own closed policy refused here too: no
/// network wider than a /1 (so never `0.0.0.0/0`), none reaching the metadata
/// range, every entry with ports.
pub fn validate(allow: &[EgressRule]) -> Result<()> {
    ensure!(allow.len() <= MAX_RULES, "too many egress entries");
    for rule in allow {
        let net = network(&rule.cidr).ok_or_else(|| anyhow::anyhow!("invalid egress network"))?;
        ensure!(net.1 >= 1, "egress may not be opened to every address");
        ensure!(
            !overlaps(net, LINK_LOCAL),
            "egress may not reach the metadata range"
        );
        ensure!(
            !rule.ports.is_empty() && rule.ports.len() <= MAX_PORTS,
            "each egress entry needs one to sixteen ports"
        );
        ensure!(rule.ports.iter().all(|p| *p > 0), "invalid egress port");
    }
    Ok(())
}

/// The guest's copy of the list, one entry a line: `tcp 192.0.2.0/24 443,8443`.
/// The boot agent checks each line before it writes a rule from it.
pub fn guest_lines(allow: &[EgressRule]) -> String {
    allow
        .iter()
        .map(|r| {
            let ports: Vec<String> = r.ports.iter().map(u16::to_string).collect();
            format!("{} {} {}", r.protocol.word(), r.cidr, ports.join(","))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the list lets a guest open a TCP connection to `addr:port`: the
/// backend's own address (any port, as the guest's firewall and
/// [`rule_allowed`] both let it), or an entry's network with that port. What
/// a guest's way to Studio (the settings' `gateway_url`) must pass where
/// egress is closed. A backend address not known yet reaches nothing.
pub fn reaches(addr: Ipv4Addr, port: u16, backend: Option<Ipv4Addr>, allow: &[EgressRule]) -> bool {
    let host = (u32::from(addr), 32);
    backend.is_some_and(|backend| within(host, (u32::from(backend), 32)))
        || allow.iter().any(|entry| {
            entry.protocol == Protocol::Tcp
                && entry.ports.contains(&port)
                && network(&entry.cidr).is_some_and(|outer| within(host, outer))
        })
}

/// Whether one egress rule of a security group stays inside the list: an IPv4
/// network within the backend's address, or within an entry, with that entry's
/// protocol and only its ports. A rule with no network, a remote group, another
/// protocol or an open port range lets more out, so it is not.
fn rule_allowed(rule: &Value, backend: Ipv4Addr, allow: &[EgressRule]) -> bool {
    if rule["ethertype"].as_str().is_some_and(|e| e != "IPv4") || !rule["remote_group_id"].is_null()
    {
        return false;
    }
    let Some(net) = rule["remote_ip_prefix"].as_str().and_then(network) else {
        return false;
    };
    if within(net, (u32::from(backend), 32)) {
        return true;
    }
    let (Some(protocol), Some(min), Some(max)) = (
        Protocol::of_neutron(&rule["protocol"]),
        rule["port_range_min"].as_u64(),
        rule["port_range_max"].as_u64(),
    ) else {
        return false;
    };
    if min == 0 || min > max || max > u64::from(u16::MAX) {
        return false;
    }
    allow.iter().any(|entry| {
        entry.protocol == protocol
            && network(&entry.cidr).is_some_and(|outer| within(net, outer))
            && (min..=max).all(|p| entry.ports.iter().any(|q| u64::from(*q) == p))
    })
}

/// Whether a session security group's rules close egress to the list. Its
/// ingress must already be the backend's alone (the driver's launch check);
/// every egress rule must stay inside the list. Neutron gives a new group
/// "any" egress rules for IPv4 and IPv6: a group that keeps them is open. A
/// group with no egress rule at all lets nothing out, which is closed.
pub fn group_closes(rules: &Value, backend: Ipv4Addr, allow: &[EgressRule]) -> bool {
    open_rules(rules, backend, allow).is_some_and(|open| open.is_empty())
}

/// The egress rules of a session security group that let out more than the
/// list ([`group_closes`] holds when there are none); `None` when the rules
/// are not a list at all. What the readiness check `closed_egress` names.
pub fn open_rules<'a>(
    rules: &'a Value,
    backend: Ipv4Addr,
    allow: &[EgressRule],
) -> Option<Vec<&'a Value>> {
    Some(
        rules
            .as_array()?
            .iter()
            .filter(|r| r["direction"] != "ingress")
            .filter(|r| !rule_allowed(r, backend, allow))
            .collect(),
    )
}

/// What the closed session policy says of itself, as the chart writes it.
const POLICY_ANNOTATION: &str = "cf.studio/session-egress";

/// Whether a NetworkPolicy closes the launcher Pods' egress: it says so
/// (`cf.studio/session-egress: closed`), selects the session VMs' Pods, limits
/// both their egress and their ingress, and has no egress rule that lets them
/// reach anywhere (an empty `to`, or `0.0.0.0/0` / `::/0`). The Kubernetes
/// driver's own check, on the labels KubeVirt copies from the VM's template to
/// its launcher Pod: every session carries `cf.studio.session: "1"`, so the
/// chart's closed policy in the same namespace selects it; a policy for VMs
/// alone selects `cf.studio.vm: "1"`.
pub fn policy_closes(policy: &Value) -> bool {
    let says_closed = policy["metadata"]["annotations"][POLICY_ANNOTATION] == "closed";
    let spec = &policy["spec"];
    let labels = &spec["podSelector"]["matchLabels"];
    let selects_vms = labels["cf.studio.session"] == "1" || labels["cf.studio.vm"] == "1";
    let types: Vec<&str> = spec["policyTypes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let limits_both = ["Egress", "Ingress"].iter().all(|t| types.contains(t));
    let opens_anywhere = spec["egress"].as_array().into_iter().flatten().any(|rule| {
        let to = rule["to"].as_array().map(Vec::as_slice).unwrap_or_default();
        to.is_empty()
            || to
                .iter()
                .any(|peer| matches!(peer["ipBlock"]["cidr"].as_str(), Some("0.0.0.0/0" | "::/0")))
    });
    says_closed && selects_vms && limits_both && !opens_anywhere
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn allow() -> Vec<EgressRule> {
        serde_json::from_value(json!([
            {"cidr": "192.0.2.0/24", "ports": [443]},
            {"cidr": "198.51.100.53/32", "protocol": "udp", "ports": [53]}
        ]))
        .unwrap()
    }
    const BACKEND: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 1);
    fn ingress() -> Value {
        json!({"direction":"ingress","protocol":"tcp","port_range_min":3003,"port_range_max":3003,"remote_ip_prefix":"10.0.0.1/32"})
    }

    #[test]
    fn the_list_refuses_what_the_chart_refuses() {
        validate(&allow()).unwrap();
        for bad in [
            json!([{"cidr": "0.0.0.0/0", "ports": [443]}]),
            json!([{"cidr": "192.0.2.0/24", "ports": []}]),
            json!([{"cidr": "192.0.2.0/24", "ports": [0]}]),
            json!([{"cidr": "169.254.169.254/32", "ports": [80]}]),
            json!([{"cidr": "169.0.0.0/8", "ports": [80]}]),
            json!([{"cidr": "example.com/32", "ports": [443]}]),
            json!([{"cidr": "192.0.2.0/33", "ports": [443]}]),
            json!([{"cidr": "2001:db8::/32", "ports": [443]}]),
        ] {
            let rules: Vec<EgressRule> = serde_json::from_value(bad.clone()).unwrap();
            assert!(validate(&rules).is_err(), "{bad}");
        }
        assert!(
            serde_json::from_value::<Vec<EgressRule>>(
                json!([{"cidr":"192.0.2.0/24","protocol":"icmp","ports":[1]}])
            )
            .is_err()
        );
    }

    #[test]
    fn the_guest_gateway_reaches_the_backend_or_an_entry_with_its_port() {
        let ip = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        // The backend's address on any port.
        assert!(reaches(BACKEND, 8091, Some(BACKEND), &[]));
        // Inside a TCP entry, on its port only.
        assert!(reaches(ip("192.0.2.10"), 443, Some(BACKEND), &allow()));
        assert!(!reaches(ip("192.0.2.10"), 8091, Some(BACKEND), &allow()));
        // A UDP entry does not carry an HTTP connection.
        assert!(!reaches(ip("198.51.100.53"), 53, Some(BACKEND), &allow()));
        // Outside every entry.
        assert!(!reaches(ip("203.0.113.5"), 443, Some(BACKEND), &allow()));
    }

    #[test]
    fn the_guest_reads_one_entry_a_line() {
        assert_eq!(
            guest_lines(&allow()),
            "tcp 192.0.2.0/24 443\nudp 198.51.100.53/32 53"
        );
        assert_eq!(guest_lines(&[]), "");
    }

    #[test]
    fn a_group_inside_the_list_closes_egress() {
        let rules = json!([
            ingress(),
            {"direction":"egress","ethertype":"IPv4","protocol":"tcp","port_range_min":443,"port_range_max":443,"remote_ip_prefix":"192.0.2.10/32"},
            {"direction":"egress","ethertype":"IPv4","protocol":"17","port_range_min":53,"port_range_max":53,"remote_ip_prefix":"198.51.100.53/32"},
            {"direction":"egress","ethertype":"IPv4","protocol":null,"remote_ip_prefix":"10.0.0.1/32"}
        ]);
        assert!(group_closes(&rules, BACKEND, &allow()));
        // Only the backend's ingress and no egress rule: nothing gets out.
        assert!(group_closes(&json!([ingress()]), BACKEND, &[]));
    }

    #[test]
    fn neutrons_default_rules_or_a_wider_rule_leave_egress_open() {
        let open = |extra: Value| {
            let rules = json!([ingress(), extra]);
            !group_closes(&rules, BACKEND, &allow())
        };
        // Neutron's defaults on a new group.
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv4","protocol":null,"remote_ip_prefix":null})
        ));
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv6","protocol":null,"remote_ip_prefix":null})
        ));
        // Wider than the list, every port, another protocol, a remote group.
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv4","protocol":"tcp","port_range_min":443,"port_range_max":443,"remote_ip_prefix":"192.0.0.0/16"})
        ));
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv4","protocol":"tcp","port_range_min":1,"port_range_max":65535,"remote_ip_prefix":"192.0.2.10/32"})
        ));
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv4","protocol":"tcp","remote_ip_prefix":"192.0.2.10/32"})
        ));
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv4","protocol":"udp","port_range_min":443,"port_range_max":443,"remote_ip_prefix":"192.0.2.10/32"})
        ));
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv4","protocol":"tcp","port_range_min":443,"port_range_max":443,"remote_ip_prefix":"192.0.2.10/32","remote_group_id":"x"})
        ));
        assert!(open(
            json!({"direction":"egress","ethertype":"IPv4","protocol":"tcp","port_range_min":443,"port_range_max":443,"remote_ip_prefix":"0.0.0.0/0"})
        ));
        assert!(!group_closes(&json!("not a list"), BACKEND, &allow()));
    }

    fn policy() -> Value {
        json!({
            "metadata": {"name": "studio-session-egress", "annotations": {"cf.studio/session-egress": "closed"}},
            "spec": {
                "podSelector": {"matchLabels": {"cf.studio.vm": "1"}},
                "policyTypes": ["Ingress", "Egress"],
                "egress": [{"to": [{"namespaceSelector": {}, "podSelector": {"matchLabels": {"k8s-app": "kube-dns"}}}],
                            "ports": [{"protocol": "UDP", "port": 53}]}]
            }
        })
    }

    #[test]
    fn the_namespace_policy_closes_the_launchers_egress() {
        assert!(policy_closes(&policy()));
        let mut unsigned = policy();
        unsigned["metadata"]["annotations"] = json!({});
        assert!(!policy_closes(&unsigned));
        // The chart's own closed policy selects every session, VMs included.
        let mut chart = policy();
        chart["spec"]["podSelector"] = json!({"matchLabels": {"cf.studio.session": "1"}});
        assert!(policy_closes(&chart));
        let mut other_pods = policy();
        other_pods["spec"]["podSelector"] = json!({"matchLabels": {"app": "studio-backend"}});
        assert!(!policy_closes(&other_pods));
        let mut every_pod = policy();
        every_pod["spec"]["podSelector"] = json!({});
        assert!(!policy_closes(&every_pod));
        let mut egress_only = policy();
        egress_only["spec"]["policyTypes"] = json!(["Egress"]);
        assert!(!policy_closes(&egress_only));
        let mut anywhere = policy();
        anywhere["spec"]["egress"] = json!([{"to": [{"ipBlock": {"cidr": "0.0.0.0/0"}}]}]);
        assert!(!policy_closes(&anywhere));
        let mut empty_to = policy();
        empty_to["spec"]["egress"] = json!([{"ports": [{"port": 443}]}]);
        assert!(!policy_closes(&empty_to));
    }
}
