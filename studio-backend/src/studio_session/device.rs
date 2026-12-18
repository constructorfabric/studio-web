//! Which browser may open an IDE: the Construct Browser check.
//!
//! Glasshouse (docs/glasshouse-plan.md) lets a partner's people work in a
//! vendor's code, and the vendor wants that code opened only on a device it
//! handed out: Construct Browser (github.com/constructorfabric/construct),
//! whose Glasshouse panel appends `Construct/<version>` to its User-Agent.
//! With [`StudioSessionConfig::require_construct_browser`] on, a launch
//! (`POST /studio-session/v1/sessions`) and every request through the IDE
//! proxy (`/studio-session/v1/ide/{id}/…`) without that token is refused with
//! 403 `DEVICE_NOT_TRUSTED`, so a session link copied into Chrome does not
//! open the IDE. The one exception is the script of Theia's webview service
//! worker, which Android WebView fetches without the app's User-Agent (see
//! `proxy.rs`).
//!
//! **This is a demo-grade device check, not a security boundary.** A
//! User-Agent is whatever the client says it is: any browser extension, curl
//! or devtools "network conditions" panel can send `Construct/1.0`. It keeps
//! an honest person in the right browser and shows the product's shape; a
//! real device check needs something the device proves (a client certificate,
//! a platform attestation, a key held by the browser), which this is not.
//!
//! Two more limits, both by construction:
//! - A Docker (Loopback) session is opened by the browser directly on its
//!   published port and never passes the backend, so only the launch is
//!   checked there. The Kubernetes driver, which every deployed stand runs,
//!   proxies every request through here and is checked throughout.
//! - The setting is not tied to the Glasshouse edition. A Glasshouse
//!   deployment that wants the check turns it on (`STUDIO_IDE_REQUIRES_CONSTRUCT`
//!   / Helm `backend.sessions.requireConstructBrowser`); coupling it to the
//!   edition would lock every person testing a Glasshouse stand in plain
//!   Chrome out of the IDE, for a check that protects nothing a spoofed
//!   header cannot get past.
//!
//!
//! ## The whole installation: `STUDIO_REQUIRES_CONSTRUCT`
//!
//! A broader switch (Helm `backend.requireConstructBrowser`, env
//! [`REQUIRES_CONSTRUCT_ENV`]) keeps the whole Studio in Construct Browser,
//! not only the IDE, and implies the IDE check. The frontend's nginx answers
//! the portal's page with "Open Studio in Construct Browser"; here every API
//! request from a *browser* (`Mozilla/` in the User-Agent) without the token
//! answers 403 `DEVICE_NOT_TRUSTED` ([`api_allowed`]). What is not a browser
//! passes: curl, MCP clients, Git, Theia's node backend, build Jobs, webhooks
//! and the platform's service-to-service calls name no `Mozilla/`. Health,
//! readiness and metrics pass whoever asks, and the IDE proxy keeps its own
//! check. Just as spoofable as the IDE check.
//!
//! The platform's api-gateway (vendored) has no hook for a layer over every
//! route, so the gate is [`gate_api`], the layer each Studio gear puts on its
//! router as the last thing its `register_rest` does. A layer wraps every
//! route registered before it, and gears register in an order that changes
//! from start to start, so the Studio gears together cover their own routes
//! and every platform route registered ahead of the last of them; a platform
//! route registered after every Studio gear is not covered. With the switch
//! off the device check adds no layer.
//!
//! The same layer sets the request's facts the audit reads (ADR-0092 D6,
//! [`studio_kit_ports::gate::request_facts`]): the channel and tool it says,
//! its correlation id, the client's address and the route. That one is on
//! whatever the switch says.
//!
//! [`StudioSessionConfig::require_construct_browser`]: super::config::StudioSessionConfig::require_construct_browser

use std::sync::OnceLock;

use axum::extract::Request;
use axum::http::{HeaderMap, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// The product token Construct Browser adds to its User-Agent, before its
/// version.
pub const CONSTRUCT_PRODUCT: &str = "Construct";

/// The refusal's machine-readable reason (`context.reason` of the 403), what
/// the portal branches on to tell the person which browser to use.
pub const DEVICE_NOT_TRUSTED: &str = "DEVICE_NOT_TRUSTED";

/// Whether `user_agent` carries the `Construct/<version>` product token.
///
/// A token, not a substring: it starts the header or follows whitespace, and
/// a version follows the slash, so `NotConstruct/1` or a bare `Construct/`
/// is not it. Spoofable all the same — see the module's documentation.
pub fn is_construct_browser(user_agent: Option<&str>) -> bool {
    let Some(ua) = user_agent else {
        return false;
    };
    ua.split_whitespace().any(|token| {
        token
            .strip_prefix(CONSTRUCT_PRODUCT)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|version| !version.is_empty())
    })
}

/// Whether a request with these headers may open an IDE: always when the
/// check is off, and only from Construct Browser when it is on.
pub fn device_allowed(required: bool, headers: &HeaderMap) -> bool {
    !required
        || is_construct_browser(
            headers
                .get(header::USER_AGENT)
                .and_then(|v| v.to_str().ok()),
        )
}

/// The environment variable of the installation-wide switch: the portal and
/// every API request from a browser only in Construct Browser.
pub const REQUIRES_CONSTRUCT_ENV: &str = "STUDIO_REQUIRES_CONSTRUCT";

/// Whether this installation keeps the whole Studio in Construct Browser
/// ([`REQUIRES_CONSTRUCT_ENV`] is `true`, `1`, `yes` or `on`). Read once.
pub fn requires_construct_everywhere() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switch_on(std::env::var(REQUIRES_CONSTRUCT_ENV).ok().as_deref()))
}

fn switch_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        )
    })
}

/// Whether `user_agent` is a web browser's: every browser's User-Agent,
/// Construct Browser's included, carries `Mozilla/`; curl, Git, Node, Go,
/// Python and the MCP clients do not.
pub fn is_browser(user_agent: Option<&str>) -> bool {
    user_agent.is_some_and(|ua| ua.contains("Mozilla/"))
}

/// The paths the installation-wide check leaves alone: health, readiness and
/// metrics (asked by probes and scrapers, whoever they claim to be) and the
/// IDE proxy, which runs its own check ([`device_allowed`]). `path` as the
/// router sees it, with or without the gateway's `/cf` prefix.
pub fn is_exempt_path(path: &str) -> bool {
    let path = match path.strip_prefix("/cf") {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => rest,
        _ => path,
    };
    let first = path.trim_start_matches('/').split('/').next().unwrap_or("");
    matches!(first, "health" | "healthz" | "readyz" | "livez" | "metrics")
        || path.starts_with("/studio-session/v1/ide/")
}

/// Whether an API request may be served under the installation-wide check:
/// always when it is off; when on, unless a browser without the
/// `Construct/<version>` token asks for a path that is not exempt.
pub fn api_allowed(required: bool, path: &str, headers: &HeaderMap) -> bool {
    if !required || is_exempt_path(path) {
        return true;
    }
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    !is_browser(ua) || is_construct_browser(ua)
}

// The same check for a kit's own crate (`studio_kit_ports::gate`).
inventory::submit! { studio_kit_ports::gate::ApiGate { gate: gate_api } }

/// `router` behind the installation-wide check when this installation has
/// it on ([`requires_construct_everywhere`]), and with the request's facts
/// set for the audit. Put on a gear's router as the last thing its
/// `register_rest` does.
pub fn gate_api(router: axum::Router) -> axum::Router {
    gate_api_when(router, requires_construct_everywhere())
}

/// [`gate_api`] with the switch given.
pub fn gate_api_when(router: axum::Router, required: bool) -> axum::Router {
    let router = if required {
        router.layer(axum::middleware::from_fn(api_gate))
    } else {
        router
    };
    // Outside the device check, so a refused call is one with facts too.
    router.layer(axum::middleware::from_fn(
        studio_kit_ports::gate::request_facts,
    ))
}

async fn api_gate(request: Request, next: Next) -> Response {
    if api_allowed(true, request.uri().path(), request.headers()) {
        next.run(request).await
    } else {
        super::rest::device_not_trusted().into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                          (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    #[test]
    fn construct_browser_is_known_by_its_product_token() {
        assert!(is_construct_browser(Some(&format!(
            "{CHROME} Construct/0.4.2"
        ))));
        assert!(is_construct_browser(Some("Construct/1")));
        assert!(is_construct_browser(Some(&format!(
            "{CHROME} Construct/0.4.2 Electron/33.0.0"
        ))));
    }

    #[test]
    fn anything_else_is_not_construct_browser() {
        assert!(!is_construct_browser(None));
        assert!(!is_construct_browser(Some("")));
        assert!(!is_construct_browser(Some(CHROME)));
        // The token needs a version and must be a token of its own.
        assert!(!is_construct_browser(Some(&format!("{CHROME} Construct/"))));
        assert!(!is_construct_browser(Some(&format!("{CHROME} Construct"))));
        assert!(!is_construct_browser(Some(&format!(
            "{CHROME} NotConstruct/1.0"
        ))));
        assert!(!is_construct_browser(Some("construct/1.0")));
    }

    #[test]
    fn the_check_off_lets_every_browser_in() {
        assert!(device_allowed(false, &HeaderMap::new()));
        let mut chrome = HeaderMap::new();
        chrome.insert(header::USER_AGENT, HeaderValue::from_static(CHROME));
        assert!(device_allowed(false, &chrome));
    }

    #[test]
    fn the_check_on_lets_only_construct_browser_in() {
        assert!(!device_allowed(true, &HeaderMap::new()));
        let mut chrome = HeaderMap::new();
        chrome.insert(header::USER_AGENT, HeaderValue::from_static(CHROME));
        assert!(!device_allowed(true, &chrome));
        let mut construct = HeaderMap::new();
        construct.insert(
            header::USER_AGENT,
            HeaderValue::from_static("Mozilla/5.0 Chrome/131.0.0.0 Construct/0.4.2"),
        );
        assert!(device_allowed(true, &construct));
    }

    fn ua(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, HeaderValue::from_static(value));
        headers
    }

    const CONSTRUCT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                             (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Construct/0.4.2";
    const API: &str = "/cf/studio-organizations/v1/organizations";

    #[test]
    fn the_switch_reads_the_usual_spellings_of_on() {
        for on in ["true", "TRUE", "1", "yes", "on", " true "] {
            assert!(switch_on(Some(on)), "{on}");
        }
        for off in ["", "false", "0", "no", "off", "maybe"] {
            assert!(!switch_on(Some(off)), "{off}");
        }
        assert!(!switch_on(None));
    }

    #[test]
    fn everywhere_a_browser_without_the_token_is_refused() {
        assert!(!api_allowed(true, API, &ua(CHROME)));
        assert!(!api_allowed(
            true,
            "/studio-organizations/v1/organizations",
            &ua(CHROME)
        ));
        assert!(!api_allowed(
            true,
            API,
            &ua("Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0")
        ));
    }

    #[test]
    fn everywhere_construct_browser_passes() {
        assert!(api_allowed(true, API, &ua(CONSTRUCT)));
    }

    #[test]
    fn everywhere_what_is_not_a_browser_passes() {
        for agent in [
            "curl/8.5.0",
            "git/2.43.0",
            "node",
            "Go-http-client/1.1",
            "python-httpx/0.27.0",
            "GitHub-Hookshot/abc123",
            "Wget",
        ] {
            assert!(api_allowed(true, API, &ua(agent)), "{agent}");
        }
        // No User-Agent at all: a service-to-service call.
        assert!(api_allowed(true, API, &HeaderMap::new()));
    }

    #[test]
    fn everywhere_health_metrics_and_the_ide_proxy_are_exempt() {
        for path in [
            "/health",
            "/healthz",
            "/readyz",
            "/livez",
            "/metrics",
            "/cf/health",
            "/cf/readyz",
            "/cf/metrics",
            "/cf/studio-session/v1/ide/0b2c/index.html",
            "/studio-session/v1/ide/0b2c/",
        ] {
            assert!(api_allowed(true, path, &ua(CHROME)), "{path}");
        }
        // Only those: a path that merely starts like one is not exempt.
        assert!(!api_allowed(true, "/cf/healthcheck-report", &ua(CHROME)));
        assert!(!api_allowed(
            true,
            "/cf/studio-session/v1/sessions",
            &ua(CHROME)
        ));
        assert!(!api_allowed(true, "/cfx/health", &ua(CHROME)));
    }

    #[test]
    fn the_switch_off_lets_every_browser_in() {
        assert!(api_allowed(false, API, &ua(CHROME)));
    }

    /// The status a request gets through a router behind the gate, served on
    /// a loopback port and asked in plain HTTP/1.1.
    async fn status_through_gate(required: bool, path: &str, agent: Option<&'static str>) -> u16 {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let router = gate_api_when(
            axum::Router::new()
                .route("/studio-x/v1/things", axum::routing::get(|| async { "ok" }))
                .route("/healthz", axum::routing::get(|| async { "ok" })),
            required,
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let agent = agent
            .map(|a| format!("User-Agent: {a}\r\n"))
            .unwrap_or_default();
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{agent}Connection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        server.abort();
        response
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn the_gate_layer_refuses_with_403_and_passes_the_rest() {
        let things = "/studio-x/v1/things";
        assert_eq!(status_through_gate(true, things, Some(CHROME)).await, 403);
        assert_eq!(
            status_through_gate(true, things, Some(CONSTRUCT)).await,
            200
        );
        assert_eq!(
            status_through_gate(true, things, Some("curl/8.5.0")).await,
            200
        );
        assert_eq!(status_through_gate(true, things, None).await, 200);
        assert_eq!(
            status_through_gate(true, "/healthz", Some(CHROME)).await,
            200
        );
        assert_eq!(status_through_gate(false, things, Some(CHROME)).await, 200);
    }

    #[tokio::test]
    async fn the_layer_sets_the_requests_facts_with_the_check_on_or_off() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        for required in [false, true] {
            let router = gate_api_when(
                axum::Router::new().route(
                    "/studio-x/v1/things/{id}",
                    axum::routing::post(|| async {
                        let f = studio_kit_ports::audit::RequestFacts::current().unwrap();
                        format!(
                            "said:{}|{}",
                            f.channel.as_str(),
                            f.route.unwrap_or_default()
                        )
                    }),
                ),
                required,
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move { axum::serve(listener, router).await });
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let request = "POST /studio-x/v1/things/1 HTTP/1.1\r\nHost: localhost\r\n\
                           x-studio-channel: ui\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            server.abort();
            assert!(
                response.contains("said:ui|POST /studio-x/v1/things/{id}"),
                "{response}"
            );
        }
    }
}
