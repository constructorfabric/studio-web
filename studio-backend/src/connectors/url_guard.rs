//! The guard on URLs that arrive as configuration.
//!
//! ## Why a URL needs one
//!
//! A connection stores an address a person typed — the webhook a notification
//! is posted to, the self-hosted GitLab a repository is read from — and the
//! backend then makes a request to it, carrying that connection's credential.
//! That is a request-forgery primitive: the endpoint is authenticated, but any
//! tenant member could point it at `http://169.254.169.254/…` or a service only
//! reachable from inside the cluster, and have the backend go there on their
//! behalf. The reply comes back to them, because a provider that answers
//! nothing like the provider produces an error carrying the first part of the
//! body.
//!
//! So every URL that arrives as configuration passes [`check_url`] before it is
//! used: HTTPS only, no loopback or private-range literal, no obviously
//! internal name, and — where the provider has no self-hosted form — the
//! provider's own host.
//!
//! ## Private hosts an operator allows
//!
//! A self-hosted GitLab on a private network (`gitlab.corp.internal`,
//! `10.20.0.5`) is refused by the rules above, rightly, when a tenant member
//! types it. The deployment's operator may name such hosts in studio-connector's
//! configuration (`private_hosts`); a URL on exactly one of them skips the
//! private-address and internal-name checks, and nothing else does. The list
//! is the operator's, never a tenant's: it is read at boot from the gear's
//! config, so a member can reach only what an administrator already decided
//! the backend may reach. HTTPS is still required, and a provider pinned to
//! its own hosts ([`HostRule::OneOf`]) stays pinned.
//!
//! ## A stand's own registry over plain http
//!
//! A local stand (`scripts/glasshouse/local-cluster.sh`) runs an anonymous
//! registry with no TLS beside a local cluster. Only a registry address
//! ([`HostRule::Registry`]) may name it over `http://`, and only when the
//! stand's environment lists its exact `host:port` in
//! `STUDIO_PLAIN_HTTP_REGISTRIES`. Empty or unset everywhere else, so an
//! installation never takes plain http from a tenant.
//!
//! The same stand runs its own Gitea (the company's Git) over plain http
//! too: a git host's address ([`HostRule::GitHost`]) may name it over
//! `http://` only when the stand lists its exact `host:port` in
//! `STUDIO_PLAIN_HTTP_GIT_HOSTS`. Unset everywhere else.
//!
//! ## What it is not
//!
//! This is a host check, not a network policy. A public name that resolves to a
//! private address still gets through, because the resolution happens later, in
//! reqwest, and re-resolving here to compare would be its own race. Closing
//! that properly is an egress policy on the deployment, not a string check
//! here; what this does close is the whole class of directly-addressed internal
//! targets, which is what a hand-typed field actually carries.

use std::sync::RwLock;

use anyhow::{Context, anyhow};
use reqwest::Url;

/// The private hosts the operator allows ([`allow_private_hosts`]).
static PRIVATE_HOSTS: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// `STUDIO_PLAIN_HTTP_REGISTRIES`: the `host:port` of a local stand's
/// registry, which serves plain http. Read once; unset is none.
fn plain_http_registries() -> &'static [String] {
    static LIST: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        std::env::var("STUDIO_PLAIN_HTTP_REGISTRIES")
            .map(|v| parse_plain_http_registries(&v))
            .unwrap_or_default()
    })
}

/// `STUDIO_PLAIN_HTTP_GIT_HOSTS`: the `host:port` of a local stand's git
/// host (its Gitea), which serves plain http. Read once; unset is none.
fn plain_http_git_hosts() -> &'static [String] {
    static LIST: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        std::env::var("STUDIO_PLAIN_HTTP_GIT_HOSTS")
            .map(|v| parse_plain_http_registries(&v))
            .unwrap_or_default()
    })
}

/// A comma- or space-separated list of `host:port`, compared lower case.
/// An entry without a port is dropped: the allowance is for one listener.
fn parse_plain_http_registries(raw: &str) -> Vec<String> {
    raw.split(|c: char| c == ',' || c.is_whitespace())
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| {
            h.rsplit_once(':')
                .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok())
        })
        .collect()
}

/// A host as the allow-list compares it: lower case, no brackets around an
/// IPv6 literal, no trailing dot.
fn host_key(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// Set the private hosts a configured URL may name: studio-connector's
/// `private_hosts`, read once at boot. Exact host names or IP literals; no
/// wildcards, no ports, so an entry allows exactly one machine.
pub(crate) fn allow_private_hosts(hosts: &[String]) {
    let keys: Vec<String> = hosts
        .iter()
        .map(|h| host_key(h))
        .filter(|h| !h.is_empty())
        .collect();
    if let Ok(mut list) = PRIVATE_HOSTS.write() {
        *list = keys;
    }
}

/// What a URL is allowed to point at.
pub(crate) enum HostRule {
    /// Exactly these hosts, or a subdomain of one. For a provider with no
    /// self-hosted form, anything else is a typo at best.
    OneOf(&'static [&'static str]),
    /// Any public host: the provider can be self-hosted, so the deployment's
    /// own installation is the normal case.
    AnyPublic,
    /// A container registry: [`HostRule::AnyPublic`], and over `http://`
    /// exactly the `host:port` a local stand lists in
    /// `STUDIO_PLAIN_HTTP_REGISTRIES` (its anonymous registry, no TLS).
    Registry,
    /// A self-hostable git host: [`HostRule::AnyPublic`], and over `http://`
    /// exactly the `host:port` a local stand lists in
    /// `STUDIO_PLAIN_HTTP_GIT_HOSTS` (its Gitea, no TLS).
    GitHost,
}

/// Validate a URL that arrived as configuration, and return it parsed.
///
/// `what` names the field in the error, because this message is what the
/// person who typed it reads.
pub(crate) fn check_url(raw: &str, what: &str, rule: HostRule) -> anyhow::Result<Url> {
    let allowed = PRIVATE_HOSTS
        .read()
        .map(|list| list.clone())
        .unwrap_or_default();
    let plain_http = match rule {
        HostRule::Registry => plain_http_registries(),
        HostRule::GitHost => plain_http_git_hosts(),
        _ => &[],
    };
    check_url_with(raw, what, rule, &allowed, plain_http)
}

/// [`check_url`] against an explicit allow-list of private hosts.
fn check_url_with(
    raw: &str,
    what: &str,
    rule: HostRule,
    private_hosts: &[String],
    plain_http: &[String],
) -> anyhow::Result<Url> {
    let raw = raw.trim();
    let url = Url::parse(raw).with_context(|| format!("{what} is not a URL"))?;

    // A stand's own registry or git host: the exact listener the stand
    // named, and nothing else of the guard is skipped for it.
    let stand_registry = matches!(rule, HostRule::Registry | HostRule::GitHost)
        && url.scheme() == "http"
        && url.port().is_some()
        && plain_http.contains(&format!(
            "{}:{}",
            url.host_str().unwrap_or_default().to_ascii_lowercase(),
            url.port().unwrap_or_default()
        ));
    if url.scheme() != "https" && !stand_registry {
        return Err(anyhow!(
            "{what} must be an https:// URL — a token or webhook secret must not \
             travel over {}",
            url.scheme()
        ));
    }

    let host = url
        .host_str()
        .ok_or_else(|| anyhow!("{what} has no host"))?
        .to_ascii_lowercase();

    // Literal addresses first: an IP in the field is either a mistake or the
    // thing this guard exists for, and never a hosted provider.
    //
    // Parsed out of `host_str` rather than matched on `Url::host()`, whose
    // `Host` type belongs to the `url` crate — reqwest re-exports `Url` and
    // nothing else, and one string parse is not worth a direct dependency on
    // its transitive.
    let literal = host.trim_start_matches('[').trim_end_matches(']');
    let operator_allowed = private_hosts.contains(&host_key(&host));
    if let Ok(ip) = literal.parse::<std::net::IpAddr>()
        && !operator_allowed
    {
        let internal = match ip {
            std::net::IpAddr::V4(ip) => {
                ip.is_loopback()
                    || ip.is_private()
                    || ip.is_link_local()
                    || ip.is_unspecified()
                    || ip.is_broadcast()
                    || ip.is_documentation()
            }
            // No `is_unicast_link_local` — still unstable. Loopback,
            // unspecified and the fc00::/7 private range are the ones a person
            // types.
            std::net::IpAddr::V6(ip) => {
                ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local()
            }
        };
        if internal {
            return Err(anyhow!(
                "{what} points at {literal}, which is not reachable from outside this \
                 deployment — a provider you connect to never is"
            ));
        }
    }

    // Names that mean "inside". Not a complete list and not meant to be: it
    // covers what a person actually types when they mean an internal service.
    const INTERNAL: [&str; 6] = [
        "localhost",
        ".localhost",
        ".local",
        ".internal",
        ".cluster.local",
        ".svc",
    ];
    if !operator_allowed
        && INTERNAL
            .iter()
            .any(|bad| host == *bad || host.ends_with(bad))
    {
        return Err(anyhow!(
            "{what} points at the internal name {host}, which is inside this deployment \
             rather than a provider"
        ));
    }

    if let HostRule::OneOf(allowed) = rule
        && !allowed
            .iter()
            .any(|a| host == *a || host.ends_with(&format!(".{a}")))
    {
        return Err(anyhow!(
            "{what} must be on {} — this provider has no self-hosted form, so {host} \
             is not one of its endpoints",
            allowed.join(" or "),
        ));
    }

    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_url_refuses_plaintext_and_internal_targets() {
        for bad in [
            "http://hooks.slack.com/services/A/B/C",
            "https://127.0.0.1/services/A/B/C",
            "https://10.1.2.3/api/v1/external/slack_incoming",
            "https://localhost/api/v1/external/slack_incoming",
            "https://zulip.svc/api/v1/external/slack_incoming",
            "https://[::1]/api/v1/external/slack_incoming",
            "https://169.254.169.254/latest/meta-data",
        ] {
            assert!(
                check_url(bad, "Webhook URL", HostRule::AnyPublic).is_err(),
                "{bad} should have been refused"
            );
        }
    }

    #[test]
    fn check_url_pins_the_host_where_the_provider_has_no_self_hosted_form() {
        let rule = || HostRule::OneOf(&["slack.com"]);
        assert!(check_url("https://hooks.slack.com/services/A/B/C", "URL", rule()).is_ok());
        assert!(check_url("https://slack.com/api", "URL", rule()).is_ok());
        // Not a subdomain of slack.com, however much it looks like one.
        assert!(check_url("https://slack.com.evil.example/api", "URL", rule()).is_err());
        assert!(check_url("https://example.com/api", "URL", rule()).is_err());
    }

    #[test]
    fn check_url_allows_a_self_hosted_installation() {
        assert!(
            check_url(
                "https://zulip.constr.dev/api/v1",
                "URL",
                HostRule::AnyPublic
            )
            .is_ok()
        );
    }

    /// An operator may allow exactly the private hosts their GitLab runs on;
    /// everything else private stays refused, and https stays required.
    #[test]
    fn an_operator_allowed_private_host_passes_and_nothing_else_does() {
        let allowed = vec![host_key("GitLab.Corp.Internal."), host_key("10.20.0.5")];
        for good in [
            "https://gitlab.corp.internal/api/v4",
            "https://10.20.0.5",
            "https://10.20.0.5:8443/gitlab",
        ] {
            assert!(
                check_url_with(good, "Server URL", HostRule::AnyPublic, &allowed, &[]).is_ok(),
                "{good} is on the operator's list"
            );
        }
        for bad in [
            "http://gitlab.corp.internal",
            "https://other.corp.internal",
            "https://sub.gitlab.corp.internal",
            "https://10.20.0.6",
            "https://169.254.169.254/latest/meta-data",
        ] {
            assert!(
                check_url_with(bad, "Server URL", HostRule::AnyPublic, &allowed, &[]).is_err(),
                "{bad} should have been refused"
            );
        }
        // A provider pinned to its own hosts stays pinned.
        assert!(
            check_url_with(
                "https://gitlab.corp.internal",
                "URL",
                HostRule::OneOf(&["slack.com"]),
                &allowed,
                &[]
            )
            .is_err()
        );
    }

    /// The addresses a source-host connection is actually given. Self-hosted
    /// installations are the normal case for these, so the rule is the open
    /// one — what must still not get through is an internal target.
    #[test]
    fn a_source_host_may_be_self_hosted_but_not_internal() {
        for good in [
            "https://api.github.com",
            "https://gitlab.example.org",
            "https://git.internal-name-that-is-public.com/api/v4",
        ] {
            assert!(
                check_url(good, "Server URL", HostRule::AnyPublic).is_ok(),
                "{good} is a public installation and should be allowed"
            );
        }
        for bad in [
            "https://gitlab.svc.cluster.local",
            "https://192.168.1.10/api/v4",
            "http://gitlab.example.org",
        ] {
            assert!(
                check_url(bad, "Server URL", HostRule::AnyPublic).is_err(),
                "{bad} should have been refused"
            );
        }
    }

    /// A stand's registry over plain http: only a registry address, only the
    /// exact `host:port` listed, and the rest of the guard still applies.
    #[test]
    fn a_stand_registry_is_reached_over_plain_http_and_nothing_else_is() {
        let plain = parse_plain_http_registries("Kind-Registry:5000, nope ,:80");
        assert_eq!(plain, vec!["kind-registry:5000".to_owned()]);
        let check = |raw: &str, rule: HostRule| check_url_with(raw, "URL", rule, &[], &plain);
        assert!(check("http://kind-registry:5000", HostRule::Registry).is_ok());
        assert!(check("https://kind-registry:5000", HostRule::Registry).is_ok());
        assert!(check("https://ghcr.io", HostRule::Registry).is_ok());
        for bad in [
            "http://kind-registry:5001",
            "http://kind-registry",
            "http://other-registry:5000",
            "http://ghcr.io",
        ] {
            assert!(check(bad, HostRule::Registry).is_err(), "{bad}");
        }
        // Another kind of connection never takes plain http.
        assert!(check("http://kind-registry:5000", HostRule::AnyPublic).is_err());
        assert!(
            check(
                "http://kind-registry:5000",
                HostRule::OneOf(&["kind-registry"])
            )
            .is_err()
        );
        // Nothing listed: nothing over plain http.
        assert!(
            check_url_with(
                "http://kind-registry:5000",
                "URL",
                HostRule::Registry,
                &[],
                &[]
            )
            .is_err()
        );
    }

    /// A stand's Gitea over plain http: only a git host's address, only the
    /// exact `host:port` the stand listed.
    #[test]
    fn a_stand_gitea_is_reached_over_plain_http_and_nothing_else_is() {
        let plain = parse_plain_http_registries("glasshouse-gitea:3000");
        let check = |raw: &str, rule: HostRule| check_url_with(raw, "URL", rule, &[], &plain);
        assert!(check("http://glasshouse-gitea:3000", HostRule::GitHost).is_ok());
        assert!(check("http://glasshouse-gitea:3000/", HostRule::GitHost).is_ok());
        assert!(check("https://gitea.com", HostRule::GitHost).is_ok());
        for bad in [
            "http://glasshouse-gitea:3001",
            "http://glasshouse-gitea",
            "http://gitea.com",
            "https://127.0.0.1:3000",
        ] {
            assert!(check(bad, HostRule::GitHost).is_err(), "{bad}");
        }
        assert!(check("http://glasshouse-gitea:3000", HostRule::AnyPublic).is_err());
        assert!(
            check_url_with(
                "http://glasshouse-gitea:3000",
                "URL",
                HostRule::GitHost,
                &[],
                &[]
            )
            .is_err()
        );
    }
}
