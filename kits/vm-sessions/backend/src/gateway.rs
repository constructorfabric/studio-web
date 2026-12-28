//! The default of the settings' `gateway_url` (#1341 B): the address of the
//! chart's session API Service for VMs (`backend.sessionApi.vmService`, a
//! LoadBalancer on the session API port alone, typically an internal one).
//!
//! The chart tells the backend where to look:
//!
//! - `STUDIO_VM_GATEWAY_URL`: a URL the operator fixed (the load balancer's
//!   reserved address), used as it is;
//! - else `STUDIO_VM_GATEWAY_SERVICE` (and `STUDIO_VM_GATEWAY_PORT`, 8091):
//!   the Service in the backend's own namespace whose status the backend
//!   reads, `http://<ingress address>:<port>/cf` once the cloud gave it one.
//!
//! Neither set, or the Service without an address yet: no default, and the
//! settings' own `gateway_url` (or none) applies.
use std::time::Duration;

use serde_json::Value;

const ACCOUNT: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
const API: &str = "https://kubernetes.default.svc";

fn env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// The default gateway URL, read now.
pub async fn default_url() -> Option<String> {
    if let Some(url) = env("STUDIO_VM_GATEWAY_URL") {
        return checked(&url);
    }
    let service = env("STUDIO_VM_GATEWAY_SERVICE")?;
    let port = env("STUDIO_VM_GATEWAY_PORT")
        .and_then(|p| p.parse().ok())
        .unwrap_or(8091);
    from_service(&read_service(&service).await?, port)
}

/// A fixed URL, kept only when it is one a guest could use: http(s), a host,
/// no user, query or fragment.
fn checked(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    (matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some_and(|h| !h.is_empty())
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none())
    .then(|| url.trim_end_matches('/').to_owned())
}

/// The URL a Service's load balancer status gives: its first ingress IPv4
/// address (a host name only where the cloud answers with one).
pub fn from_service(service: &Value, port: u16) -> Option<String> {
    let ingress = service["status"]["loadBalancer"]["ingress"].as_array()?;
    let host = ingress.iter().find_map(|i| {
        i["ip"]
            .as_str()
            .filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())
            .or_else(|| i["hostname"].as_str())
            .filter(|h| !h.is_empty() && !h.contains(['/', '@', ' ', '?', '#']))
    })?;
    checked(&format!("http://{host}:{port}/cf"))
}

async fn read_service(name: &str) -> Option<Value> {
    let namespace = std::fs::read_to_string(format!("{ACCOUNT}/namespace")).ok()?;
    let token = std::fs::read_to_string(format!("{ACCOUNT}/token")).ok()?;
    let ca = std::fs::read(format!("{ACCOUNT}/ca.crt")).ok()?;
    let http = crate::driver::client()
        .timeout(Duration::from_secs(5))
        .add_root_certificate(reqwest::Certificate::from_pem(&ca).ok()?)
        .build()
        .ok()?;
    let url = format!(
        "{API}/api/v1/namespaces/{}/services/{name}",
        namespace.trim()
    );
    crate::driver::response(http.get(url).bearer_auth(token.trim()))
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_load_balancers_address_is_the_default_gateway() {
        let service = |ingress: Value| json!({"status": {"loadBalancer": {"ingress": ingress}}});
        assert_eq!(
            from_service(&service(json!([{"ip": "192.0.2.10"}])), 8091).as_deref(),
            Some("http://192.0.2.10:8091/cf")
        );
        assert_eq!(
            from_service(&service(json!([{"hostname": "lb.example.com"}])), 9000).as_deref(),
            Some("http://lb.example.com:9000/cf")
        );
        // No address yet, or none that makes a URL.
        assert_eq!(from_service(&service(json!([])), 8091), None);
        assert_eq!(from_service(&json!({"status": {}}), 8091), None);
        assert_eq!(
            from_service(&service(json!([{"hostname": "a/b"}])), 8091),
            None
        );
    }

    #[test]
    fn a_fixed_url_is_kept_only_when_a_guest_can_use_it() {
        assert_eq!(
            checked("http://192.0.2.10:8091/cf/").as_deref(),
            Some("http://192.0.2.10:8091/cf")
        );
        for bad in [
            "ftp://192.0.2.10/cf",
            "http://u@192.0.2.10/cf",
            "http://192.0.2.10/cf?x",
            "/cf",
        ] {
            assert_eq!(checked(bad), None, "{bad}");
        }
    }
}
