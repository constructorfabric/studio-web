//! The kit-gears host (ADR-0077 §2, studio-kits §3.23 step 2): whether this
//! backend's directory takes kit gears that run in other pods, and the
//! start-time check that it never does so without platform-plane auth.
//!
//! The directory (service-discovery) is served by grpc-hub. On a Unix socket,
//! as every profile has it, nothing outside the process reaches it. On TCP it
//! is the platform plane of every kit gear, and on a listener without
//! enforced auth it lets every registration through under any name
//! (service-discovery 0.4.5, `DirectoryServiceImpl::authorize_registration`).
//! grpc-hub 0.5.5 refuses a non-loopback TCP listener without enforcement on
//! its own. This check is Studio's stricter one, run before any gear starts.
//! A TCP listener, loopback included (every container of a pod shares it),
//! starts only with:
//!
//! - `internal_auth` of the `kube` provider with `verify` audiences: a shared
//!   secret gives every peer one identity, so the directory could not hold a
//!   gear to its own name (ADR-0077 Amendment 2, decision 10);
//! - enforcement `required`, no `internal_auth_exempt_methods`, and no
//!   `allow_unauthenticated_tcp`;
//! - service-discovery's `platform_namespaces` named (empty would let a
//!   ServiceAccount of any namespace register under a gear's name) and no
//!   `trusted_registrars` (each gear registers under its own name only).
//!
//! The `kit-gears` overlay (`config/overlays/kit-gears.yaml`) is the
//! configuration that passes. `GET /studio-kits/v1/kit-gears` answers what
//! this check found.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value};

/// What the directory offers kit gears in this process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Host {
    /// The directory listens on no network address (a Unix socket, or
    /// none): no kit gear can join.
    Off,
    /// The directory takes kit gears on `listen`, with `kube` platform-plane
    /// auth enforced.
    On {
        listen: SocketAddr,
        /// The namespaces a kit gear may register from.
        platform_namespaces: Vec<String>,
        /// Whether the gateway proxies the gears' routes (`gateway_proxy`).
        gateway_proxy: bool,
    },
}

static HOST: OnceLock<Host> = OnceLock::new();

/// Check the configuration this process starts with and keep what it says.
/// Called before the server starts; an error stops the start.
pub(crate) fn configure(config: &toolkit::bootstrap::AppConfig) -> Result<()> {
    let host = check(&config.gears)?;
    let _ = HOST.set(host);
    Ok(())
}

/// What [`configure`] found; `Off` in a process that never ran it.
pub(crate) fn host() -> Host {
    HOST.get().cloned().unwrap_or(Host::Off)
}

/// A gear's `config` section, `{}` when it has none.
fn section(gears: &HashMap<String, Value>, gear: &str) -> Value {
    gears
        .get(gear)
        .and_then(|g| g.get("config"))
        .filter(|c| !c.is_null())
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()))
}

/// The TCP address grpc-hub binds, or `None` for a Unix socket, a named pipe
/// or `none`.
fn tcp_listener(listen_addr: &str) -> Result<Option<SocketAddr>> {
    let addr = listen_addr.trim();
    if addr.eq_ignore_ascii_case("none")
        || ["uds://", "pipe://", "npipe://"]
            .iter()
            .any(|scheme| addr.starts_with(scheme))
    {
        return Ok(None);
    }
    addr.parse().map(Some).with_context(|| {
        format!(
            "gears.grpc-hub.config.listen_addr {addr:?} is neither a Unix socket (`uds://…`), \
             `none` nor a TCP address"
        )
    })
}

fn strings(section: &Value, key: &str) -> Vec<String> {
    section
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|v| v.as_str().unwrap_or_default().trim().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The start-time check over the gears' configuration (module docs).
pub(crate) fn check(gears: &HashMap<String, Value>) -> Result<Host> {
    let hub: grpc_hub::GrpcHubConfig = serde_json::from_value(section(gears, "grpc-hub"))
        .context("gears.grpc-hub.config does not read")?;
    let Some(listen) = tcp_listener(&hub.listen_addr)? else {
        return Ok(Host::Off);
    };
    let refuse = |why: &str| {
        anyhow!(
            "grpc-hub would listen on TCP {listen}, but {why}. A directory on the network takes \
             kit gears only with platform-plane auth enforced (studio-kits §3.23): start with \
             `--overlay kit-gears`, or keep gears.grpc-hub.config.listen_addr a Unix socket \
             (`uds://…`) or `none`"
        )
    };
    let Some(auth) = &hub.internal_auth else {
        return Err(refuse(
            "`internal_auth` is not set, so any peer could register under any gear's name",
        ));
    };
    if !auth.is_kube() {
        return Err(refuse(
            "`internal_auth` is a shared secret, which gives every peer one identity, so the \
             directory could not hold a gear to its own name (ADR-0077 Amendment 2, decision \
             10); use `provider: kube`",
        ));
    }
    if !auth.kube_audiences().is_some_and(|a| !a.is_empty()) {
        return Err(refuse(
            "`internal_auth` names no `verify.audiences`, so no peer's token is checked",
        ));
    }
    let enforcement = serde_json::to_value(hub.internal_auth_enforcement).unwrap_or_default();
    if enforcement.as_str() != Some("required") {
        return Err(refuse(
            "`internal_auth_enforcement` is not `required`, so a peer without a token gets through",
        ));
    }
    if hub.internal_auth_exempt_methods.is_some() {
        return Err(refuse(
            "`internal_auth_exempt_methods` is set, and an exempt method is a way in without a \
             token; leave the transport's default (health and reflection)",
        ));
    }
    if hub.allow_unauthenticated_tcp {
        return Err(refuse("`allow_unauthenticated_tcp` is on"));
    }
    let directory = section(gears, "service-discovery");
    let platform_namespaces = strings(&directory, "platform_namespaces");
    if platform_namespaces.is_empty() || platform_namespaces.iter().any(String::is_empty) {
        return Err(refuse(
            "service-discovery's `platform_namespaces` is empty, so a ServiceAccount of any \
             namespace could register under a gear's name",
        ));
    }
    if !strings(&directory, "trusted_registrars").is_empty() {
        return Err(refuse(
            "service-discovery names `trusted_registrars`, which may register under any gear's \
             name; a kit gear registers under its own name only",
        ));
    }
    let gateway_proxy = section(gears, "api-gateway")
        .pointer("/gateway_proxy/enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(Host::On {
        listen,
        platform_namespaces,
        gateway_proxy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_overlay;
    use serde_json::json;
    use service_discovery::domain::authz::{
        DenyReason, RegistrationPolicy, registration_authorized,
    };
    use toolkit_security::PlatformIdentity;

    const PROFILES: [(&str, &str); 6] = [
        ("dev.yaml", include_str!("../config/dev.yaml")),
        ("docker.yaml", include_str!("../config/docker.yaml")),
        ("oidc.yaml", include_str!("../config/oidc.yaml")),
        ("postgres.yaml", include_str!("../config/postgres.yaml")),
        ("k8s.yaml", include_str!("../config/k8s.yaml")),
        (
            "stand-product.yaml",
            include_str!("../config/stand-product.yaml"),
        ),
    ];

    const OVERLAY: &str = include_str!("../config/overlays/kit-gears.yaml");

    /// The variables the chart sets for the overlay, with test values.
    const VARS: [(&str, &str); 4] = [
        ("STUDIO_NAMESPACE", "studio"),
        ("STUDIO_KITS_NAMESPACE", "studio-kits"),
        (
            "STUDIO_KIT_GEARS_ADVERTISE",
            "studio-web-backend.studio.svc:50051",
        ),
        ("STUDIO_KIT_GEARS_AUDIENCE", "studio-platform-plane"),
    ];

    /// A profile's gear sections, as the loader gives them.
    fn gears_of(profile: &str) -> HashMap<String, Value> {
        let doc: Value = serde_yaml::from_str(profile).expect("a profile is YAML");
        serde_json::from_value(doc["gears"].clone()).expect("gears is a mapping")
    }

    /// The k8s profile with the `kit-gears` overlay laid over it.
    fn k8s_with_overlay() -> HashMap<String, Value> {
        let mut gears = gears_of(PROFILES[4].1);
        config_overlay::parse(&config_overlay::expand_with(OVERLAY, &VARS))
            .expect("the overlay reads")
            .apply(&mut gears);
        gears
    }

    /// Acceptance of step 2: without the overlay nothing listens on TCP.
    #[test]
    fn without_the_overlay_no_profile_listens_on_tcp() {
        for (name, text) in PROFILES {
            assert_eq!(check(&gears_of(text)).unwrap(), Host::Off, "{name}");
        }
    }

    #[test]
    fn the_overlay_opens_the_directory_with_kube_auth_enforced() {
        let host = check(&k8s_with_overlay()).expect("the overlay passes the check");
        assert_eq!(
            host,
            Host::On {
                listen: "0.0.0.0:50051".parse().unwrap(),
                platform_namespaces: vec!["studio".into(), "studio-kits".into()],
                gateway_proxy: true,
            }
        );
    }

    /// The overlay's sections read as the gears of the pinned versions read
    /// them (their configs deny unknown keys), and the k8s profile's own
    /// gateway settings survive it.
    #[test]
    fn the_overlay_reads_as_the_gears_read_it() {
        let gears = k8s_with_overlay();
        let hub: grpc_hub::GrpcHubConfig =
            serde_json::from_value(gears["grpc-hub"]["config"].clone()).unwrap();
        assert_eq!(
            hub.advertise_addr.as_deref(),
            Some("studio-web-backend.studio.svc:50051")
        );
        let gateway: api_gateway::ApiGatewayConfig =
            serde_json::from_value(gears["api-gateway"]["config"].clone()).unwrap();
        gateway.gateway_proxy.validate().unwrap();
        gateway.validate_proxy_credential().unwrap();
        assert_eq!(
            gateway.gateway_proxy.directory_endpoint.as_deref(),
            Some("http://127.0.0.1:50051")
        );
        let k8s = gears_of(PROFILES[4].1);
        for key in ["bind_addr", "prefix_path", "rate_limit_zones"] {
            assert_eq!(
                gears["api-gateway"]["config"][key], k8s["api-gateway"]["config"][key],
                "{key}"
            );
        }
    }

    /// Acceptance of step 2: with the overlay, a registration under another
    /// gear's name is refused. The policy is service-discovery's own, built
    /// from the overlay's section as its `init` builds it.
    #[test]
    fn with_the_overlay_a_registration_under_another_gears_name_is_refused() {
        let gears = k8s_with_overlay();
        let directory = &gears["service-discovery"]["config"];
        let policy = RegistrationPolicy {
            trusted_registrars: strings(directory, "trusted_registrars")
                .into_iter()
                .collect(),
            platform_namespaces: strings(directory, "platform_namespaces")
                .into_iter()
                .collect(),
            trust_domains: Default::default(),
        };
        let gear = |namespace: &str, name: &str| PlatformIdentity::KubernetesServiceAccount {
            namespace: namespace.into(),
            service_account: name.into(),
            pod: None,
        };
        let pilot = gear("studio-kits", "kit-project-lifecycle-phase");
        assert!(registration_authorized(&pilot, "kit-project-lifecycle-phase", &policy).is_ok());
        assert_eq!(
            registration_authorized(&pilot, "kit-reports", &policy),
            Err(DenyReason::NameMismatch)
        );
        assert_eq!(
            registration_authorized(&pilot, "studio-kits", &policy),
            Err(DenyReason::NameMismatch)
        );
        assert_eq!(
            registration_authorized(
                &gear("elsewhere", "kit-project-lifecycle-phase"),
                "kit-project-lifecycle-phase",
                &policy
            ),
            Err(DenyReason::NamespaceNotAllowed)
        );
    }

    #[test]
    fn a_tcp_listener_without_enforced_auth_is_refused() {
        let kube = json!({ "provider": "kube", "verify": { "audiences": ["a"] } });
        let directory = json!({ "config": { "platform_namespaces": ["studio"] } });
        let refused = |hub: Value, directory: Value| -> String {
            let gears: HashMap<String, Value> = HashMap::from([
                ("grpc-hub".to_owned(), json!({ "config": hub })),
                ("service-discovery".to_owned(), directory),
            ]);
            match check(&gears) {
                Ok(host) => panic!("started: {host:?}"),
                Err(e) => e.to_string(),
            }
        };
        let cases = [
            // grpc-hub's own default is TCP on loopback, without auth.
            (json!({}), directory.clone(), "`internal_auth` is not set"),
            (
                json!({ "listen_addr": "127.0.0.1:50051" }),
                directory.clone(),
                "`internal_auth` is not set",
            ),
            (
                json!({ "listen_addr": "0.0.0.0:50051",
                        "internal_auth": { "provider": "shared_secret", "secret": "s" } }),
                directory.clone(),
                "shared secret",
            ),
            (
                json!({ "listen_addr": "0.0.0.0:50051",
                        "internal_auth": { "provider": "kube",
                                           "present": { "token_path": "/t" } } }),
                directory.clone(),
                "`verify.audiences`",
            ),
            (
                json!({ "listen_addr": "0.0.0.0:50051", "internal_auth": kube,
                        "internal_auth_enforcement": "permissive" }),
                directory.clone(),
                "not `required`",
            ),
            (
                json!({ "listen_addr": "0.0.0.0:50051", "internal_auth": kube,
                        "internal_auth_exempt_methods": [] }),
                directory.clone(),
                "`internal_auth_exempt_methods`",
            ),
            (
                json!({ "listen_addr": "0.0.0.0:50051", "internal_auth": kube,
                        "allow_unauthenticated_tcp": true }),
                directory.clone(),
                "`allow_unauthenticated_tcp`",
            ),
            (
                json!({ "listen_addr": "0.0.0.0:50051", "internal_auth": kube }),
                json!({ "config": {} }),
                "`platform_namespaces` is empty",
            ),
            (
                json!({ "listen_addr": "0.0.0.0:50051", "internal_auth": kube }),
                json!({ "config": { "platform_namespaces": ["studio"],
                                    "trusted_registrars": ["flight-control"] } }),
                "`trusted_registrars`",
            ),
        ];
        for (hub, directory, why) in cases {
            let error = refused(hub.clone(), directory);
            assert!(error.contains(why), "{hub}: {error}");
            assert!(error.contains("--overlay kit-gears"), "{error}");
        }
        // The same listener with all of it starts.
        let gears: HashMap<String, Value> = HashMap::from([
            (
                "grpc-hub".to_owned(),
                json!({ "config": { "listen_addr": "0.0.0.0:50051", "internal_auth": kube } }),
            ),
            ("service-discovery".to_owned(), directory),
        ]);
        assert!(matches!(
            check(&gears),
            Ok(Host::On {
                gateway_proxy: false,
                ..
            })
        ));
    }

    #[test]
    fn a_socket_or_none_keeps_the_host_off() {
        for listen in ["uds:///tmp/hub", "none", "NONE", "pipe://x"] {
            let gears = HashMap::from([(
                "grpc-hub".to_owned(),
                json!({ "config": { "listen_addr": listen } }),
            )]);
            assert_eq!(check(&gears).unwrap(), Host::Off, "{listen}");
        }
        let gears = HashMap::from([(
            "grpc-hub".to_owned(),
            json!({ "config": { "listen_addr": "localhost:50051" } }),
        )]);
        assert!(check(&gears).is_err(), "a host name is not an address");
    }
}
