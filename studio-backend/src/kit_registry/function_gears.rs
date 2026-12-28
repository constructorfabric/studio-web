//! A linked kit's function served by its gear beside Studio (ADR-0077
//! Amendment 6): the deployment chooses, kit by kit, and in process stays the
//! default.
//!
//! `STUDIO_KIT_FUNCTION_GEARS` names the kits whose routes a gear of their own
//! answers, `kit=gear` pairs separated by commas (the chart's
//! `backend.kitGears.functions`). Unset or blank, every linked kit's function
//! answers in process, as before. For a kit it names:
//!
//! - studio-kits still mounts the function's routes, so the API contract, the
//!   claimed-route gate (`KIT_NOT_INSTALLED`) and every client stay as they
//!   are. Their handlers do not run: each request is forwarded as it came, the
//!   caller's token with it, to the gateway's route of the gear,
//!   `{gateway}/<gear>/v1/<the rest of the path>` ([`gear_url`]), which the
//!   gateway proxies to a ready instance the directory holds.
//! - the kit's MCP tools call those same routes over Studio's API, so they
//!   reach the gear too, with nothing of their own changed.
//! - the function is still started in process for the ClientHub ports it
//!   fills: a gear out of process cannot fill one (Amendment 2, decision 11).
//!
//! At start [`FunctionGears::check`] refuses a pair whose kit links no
//! function, whose gear is not one of the kit's names (`kit-<slug>` or
//! `kit-<slug>-<name>`, Amendment 2, decision 1), or any pair while the
//! `kit-gears` host profile is off or its gateway does not proxy: nothing
//! would answer the routes. A gear that is not running answers 503 through
//! the gateway, as the proxy says it.
//!
//! The core names no kit here: the pairs are the deployment's.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use toolkit_canonical_errors::CanonicalError;

use super::manifest::run_gear_id_problem;
use super::runtime::GEAR;
use crate::kit_gears_host::Host;

/// The variable naming the kits whose function a gear answers.
pub const FUNCTION_GEARS_ENV: &str = "STUDIO_KIT_FUNCTION_GEARS";
/// The variable naming the gateway the requests are forwarded through.
pub const GATEWAY_URL_ENV: &str = "STUDIO_KIT_GEARS_GATEWAY_URL";
/// The gateway as every profile binds it (port 8090, prefix `/cf`), over
/// loopback: the forwarded request enters Studio's own gateway again.
pub const DEFAULT_GATEWAY_URL: &str = "http://127.0.0.1:8090/cf";

/// The longest body forwarded: a kit function's request is a small JSON
/// document.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// The gateway bounds every proxied call by the same.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The request headers forwarded: the caller's credential and what describes
/// the body and the trace. Nothing else, a platform-plane header least of all.
const FORWARDED_REQUEST: [HeaderName; 6] = [
    header::AUTHORIZATION,
    header::CONTENT_TYPE,
    header::ACCEPT,
    header::ACCEPT_LANGUAGE,
    HeaderName::from_static("traceparent"),
    HeaderName::from_static("x-request-id"),
];

/// The response headers passed back.
const FORWARDED_RESPONSE: [HeaderName; 3] = [
    header::CONTENT_TYPE,
    header::RETRY_AFTER,
    header::CACHE_CONTROL,
];

/// The deployment's choice: which kits a gear answers, and through which
/// gateway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionGears {
    /// By kit: the gear that answers it.
    gears: BTreeMap<String, String>,
    gateway_url: String,
}

impl Default for FunctionGears {
    fn default() -> Self {
        Self {
            gears: BTreeMap::new(),
            gateway_url: DEFAULT_GATEWAY_URL.to_owned(),
        }
    }
}

/// `kit=gear` pairs separated by commas, each kit once. Blank is none.
pub fn parse(value: &str) -> Result<BTreeMap<String, String>, String> {
    let mut gears = BTreeMap::new();
    for pair in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let Some((kit, gear)) = pair.split_once('=') else {
            return Err(format!("`{pair}` is not `kit=gear`"));
        };
        let (kit, gear) = (kit.trim(), gear.trim());
        if kit.is_empty() || gear.is_empty() {
            return Err(format!("`{pair}` is not `kit=gear`"));
        }
        if gears.insert(kit.to_owned(), gear.to_owned()).is_some() {
            return Err(format!("the kit `{kit}` is named twice"));
        }
    }
    Ok(gears)
}

impl FunctionGears {
    pub fn new(gears: BTreeMap<String, String>, gateway_url: &str) -> Self {
        Self {
            gears,
            gateway_url: gateway_url.trim().trim_end_matches('/').to_owned(),
        }
    }

    /// [`FUNCTION_GEARS_ENV`] and [`GATEWAY_URL_ENV`], read once at start. A
    /// value that does not read is refused.
    pub fn from_env() -> anyhow::Result<Self> {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let gears = match var(FUNCTION_GEARS_ENV) {
            Some(value) => parse(&value)
                .map_err(anyhow::Error::msg)
                .context(FUNCTION_GEARS_ENV)?,
            None => BTreeMap::new(),
        };
        let gateway = var(GATEWAY_URL_ENV).unwrap_or_else(|| DEFAULT_GATEWAY_URL.to_owned());
        Ok(Self::new(gears, &gateway))
    }

    /// The gear that answers `kit`, `None` when its function answers in
    /// process.
    pub fn gear_of(&self, kit: &str) -> Option<&str> {
        self.gears.get(kit).map(String::as_str)
    }

    /// Every `(kit, gear)` pair, by kit.
    pub fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.gears.iter().map(|(k, g)| (k.as_str(), g.as_str()))
    }

    pub fn gateway_url(&self) -> &str {
        &self.gateway_url
    }

    /// Whether the pairs can be served: each kit links a function this
    /// deployment runs (`functions`), each gear is one of its kit's names,
    /// and the `kit-gears` host is on with its gateway proxying.
    pub fn check(&self, functions: &[&str], host: &Host) -> anyhow::Result<()> {
        if self.gears.is_empty() {
            return Ok(());
        }
        for (kit, gear) in &self.gears {
            if !functions.contains(&kit.as_str()) {
                anyhow::bail!(
                    "{FUNCTION_GEARS_ENV} names the kit `{kit}`, which links no function this \
                     deployment runs: only a linked kit's function can be answered by its gear"
                );
            }
            if let Some(why) = run_gear_id_problem(gear, kit, false) {
                anyhow::bail!("{FUNCTION_GEARS_ENV}: the kit `{kit}`'s gear: {why}");
            }
        }
        match host {
            Host::On {
                gateway_proxy: true,
                ..
            } => {}
            Host::On { .. } => anyhow::bail!(
                "{FUNCTION_GEARS_ENV} names kits answered by their gears, but the gateway does \
                 not proxy kit gears (`gateway_proxy` of the `kit-gears` host profile)"
            ),
            Host::Off => anyhow::bail!(
                "{FUNCTION_GEARS_ENV} names kits answered by their gears, but the `kit-gears` \
                 host profile is off: no kit gear can join this Studio (the chart's \
                 backend.kitGears.enabled)"
            ),
        }
        // Parsed here, not at the first forwarded request: a broken address
        // would otherwise start and answer every request with 503.
        let url = reqwest::Url::parse(&self.gateway_url)
            .with_context(|| format!("{GATEWAY_URL_ENV} `{}` is not a URL", self.gateway_url))?;
        if !matches!(url.scheme(), "http" | "https") {
            anyhow::bail!(
                "{GATEWAY_URL_ENV} `{}` is not an http(s) URL",
                self.gateway_url
            );
        }
        if url.host_str().is_none_or(str::is_empty) {
            anyhow::bail!("{GATEWAY_URL_ENV} `{}` names no host", self.gateway_url);
        }
        Ok(())
    }
}

/// Where a request to studio-kits' `path` (with `query`) goes for `gear`:
/// the part after `/studio-kits/v1/` under the gear's own `/<gear>/v1/`, at
/// the gateway. `None` for a path that is not studio-kits'.
pub fn gear_url(gateway_url: &str, gear: &str, path: &str, query: Option<&str>) -> Option<String> {
    let own = format!("/{GEAR}/v1/");
    let at = path.find(own.as_str())?;
    let rest = &path[at + own.len()..];
    if rest.is_empty() {
        return None;
    }
    let mut url = format!("{gateway_url}/{gear}/v1/{rest}");
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        url.push('?');
        url.push_str(q);
    }
    Some(url)
}

/// Where one kit's requests go.
struct Target {
    gear: String,
    gateway_url: String,
    client: reqwest::Client,
}

/// `router`, a kit function's routes alone, with each request forwarded to
/// `gear` instead of answered here. The routes stay registered as they are.
pub fn forward_to(router: Router, gear: &str, gateway_url: &str) -> anyhow::Result<Router> {
    // axum refuses a route layer on a router without routes, which has
    // nothing to forward anyway.
    if !router.has_routes() {
        return Ok(router);
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("the kit gears' HTTP client")?;
    let target = Arc::new(Target {
        gear: gear.to_owned(),
        gateway_url: gateway_url.to_owned(),
        client,
    });
    Ok(router.route_layer(from_fn_with_state(target, forward)))
}

fn unavailable(gear: &str, why: impl std::fmt::Display) -> Response {
    CanonicalError::service_unavailable()
        .with_detail(format!("the kit gear `{gear}` did not answer: {why}"))
        .create()
        .into_response()
}

/// The request, sent on to the gear and its answer passed back. The route's
/// own handler never runs.
async fn forward(State(target): State<Arc<Target>>, request: Request, _next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let Some(url) = gear_url(
        &target.gateway_url,
        &target.gear,
        parts.uri.path(),
        parts.uri.query(),
    ) else {
        return CanonicalError::internal(format!(
            "{} is not a route of {GEAR}, so it cannot go to the kit gear `{}`",
            parts.uri.path(),
            target.gear
        ))
        .create()
        .into_response();
    };
    let body = match axum::body::to_bytes(body, MAX_BODY).await {
        Ok(body) => body,
        Err(e) => {
            return CanonicalError::internal(format!(
                "the request body was not read (at most {MAX_BODY} bytes are forwarded): {e}"
            ))
            .create()
            .into_response();
        }
    };
    let mut sent = target.client.request(parts.method.clone(), url);
    for name in &FORWARDED_REQUEST {
        for value in parts.headers.get_all(name) {
            sent = sent.header(name, value);
        }
    }
    if !body.is_empty() {
        sent = sent.body(body);
    }
    let answer = match sent.send().await {
        Ok(answer) => answer,
        Err(e) => return unavailable(&target.gear, e),
    };
    let status = answer.status();
    let headers: Vec<(HeaderName, HeaderValue)> = FORWARDED_RESPONSE
        .iter()
        .filter_map(|name| {
            answer
                .headers()
                .get(name)
                .map(|v| (name.clone(), v.clone()))
        })
        .collect();
    let bytes = match answer.bytes().await {
        Ok(bytes) => bytes,
        Err(e) => return unavailable(&target.gear, e),
    };
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = status;
    response.headers_mut().extend(headers);
    response
}

#[cfg(test)]
#[path = "function_gears_tests.rs"]
mod tests;
