//! studio-quotas -- the Limits kit's gear (`quotas`): an organization runs
//! within limits the platform sets (ADR-0085).
//!
//! It fills the core's admission port (`studio_kit_ports::admission`) with
//! [`port::QuotaAdmission`]: Studio's resources as quota metrics, asked of the
//! platform's `quota-resolver` ([`resolver`]). The kit is built-in and opt-in
//! (Studio's edition lists it as optional): it counts only for an
//! organization it is installed for, and it requires `org-costs`, the kit
//! that meters what is used.
//!
//! Phase 1 (ADR-0085 §12): the port, the kit, IDE sessions as the first
//! resource. With `enforce: false` (the default) the port admits and logs
//! what it would have asked. With `enforce: true` it asks the platform's
//! quota-resolver at `resolver_url` through its SDK's REST client
//! ([`remote::Remote`]), presenting the deployment's platform-plane
//! credential; with no `resolver_url` it answers `503
//! ORGANIZATION_LIMITS_UNAVAILABLE`, so nothing is created uncounted by
//! mistake.
//!
//! No tables. One route, `GET /studio-quotas/v1/limits` ([`rest`]), and its
//! MCP tool `organization_limits`: the limits are read from
//! quota-enforcement and set there.
//!
//! The Limits kit's crate (`kits/quotas/backend`): it names the core only
//! through `studio_kit_ports`.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// Its gears' sections in the deployment profiles Studio ships, which name no
// kit (`kits/<slug>/config/<profile>.yaml`), laid under the profile when the
// backend loads it (`studio_kit_ports::composition::KitConfig`).
inventory::submit! {
    studio_kit_ports::composition::KitConfig {
        kit: "quotas",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
            ("stand-product", include_str!("../../config/stand-product.yaml")),
        ],
    }
}

#[cfg(all(test, feature = "test-support"))]
pub(crate) mod fake_resolver;
mod mcp;
pub mod port;
pub mod remote;
pub mod resolver;
mod rest;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use serde::Deserialize;
use studio_kit_ports::admission::AdmissionPort;
use studio_kit_ports::{composition, gate, mcp as mcp_port};
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientHub;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};

pub use port::QUOTAS_KIT;

/// This gear's name.
pub const GEAR: &str = "studio-quotas";

/// This test binary's voucher, for the core's proofs its tests make: taken
/// once, here only (`studio_kit_ports::reach::Voucher`).
#[cfg(test)]
pub(crate) fn test_voucher() -> &'static studio_kit_ports::reach::Voucher {
    static V: std::sync::OnceLock<&'static studio_kit_ports::reach::Voucher> =
        std::sync::OnceLock::new();
    V.get_or_init(|| {
        studio_kit_ports::reach::Voucher::take().expect("nothing else in this binary takes it")
    })
}

// The kit this gear belongs to, and the API domain it serves,
// `/studio-quotas/v1/...` (ADR-0079 §4, §5).
inventory::submit! {
    composition::KitGear {
        gear: GEAR,
        kit: QUOTAS_KIT,
    }
}
inventory::submit! { composition::ApiDomain(GEAR) }

// The kit's MCP tool, collected by studio-mcp (ADR-0079).
inventory::submit! {
    mcp_port::ToolSet {
        gear: GEAR,
        order: 146,
        tools: mcp::tools,
    }
}

/// `gears.studio-quotas.config`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuotasConfig {
    /// Ask quota-resolver for every counted creation. Off: admit and log.
    #[serde(default)]
    pub enforce: bool,
    #[serde(default = "default_ttl")]
    pub lease_ttl_secs: u64,
    /// An organization no quota applies to is unlimited (ADR-0085 §10).
    #[serde(default = "default_true")]
    pub admit_without_quota: bool,
    /// The base URL the platform serves quota-resolver's platform plane at
    /// (`{resolver_url}/quota-resolver/v1/platform/...`). Empty while
    /// enforcing: counted creations answer 503.
    #[serde(default)]
    pub resolver_url: String,
    /// The platform-plane credential as a projected ServiceAccount token
    /// file, re-read as it rotates. Wins over `resolver_token_env`.
    #[serde(default)]
    pub resolver_token_path: String,
    /// The platform-plane credential as a shared secret: the name of the
    /// environment variable that holds it, never the secret itself.
    #[serde(default)]
    pub resolver_token_env: String,
    /// Per attempt of a call to the resolver; a failed attempt is tried
    /// twice more.
    #[serde(default = "default_timeout")]
    pub resolver_timeout_secs: u64,
    /// How often a give-back quota-enforcement did not take is retried.
    #[serde(default = "default_retry")]
    pub give_back_retry_secs: u64,
    /// For how long, before it is left to the sweep (ADR-0085 §8).
    #[serde(default = "default_retry_for")]
    pub give_back_for_secs: u64,
}

fn default_ttl() -> u64 {
    port::Settings::default().lease_ttl_secs
}
fn default_true() -> bool {
    true
}
fn default_timeout() -> u64 {
    5
}
fn default_retry() -> u64 {
    port::Settings::default().give_back_retry_secs
}
fn default_retry_for() -> u64 {
    port::Settings::default().give_back_for_secs
}

impl Default for QuotasConfig {
    fn default() -> Self {
        Self {
            enforce: false,
            lease_ttl_secs: default_ttl(),
            admit_without_quota: true,
            resolver_url: String::new(),
            resolver_token_path: String::new(),
            resolver_token_env: String::new(),
            resolver_timeout_secs: default_timeout(),
            give_back_retry_secs: default_retry(),
            give_back_for_secs: default_retry_for(),
        }
    }
}

impl QuotasConfig {
    /// The credential this configuration names. A token file wins; a
    /// variable that is named and empty is an error, since an enforcing
    /// kit that silently sent no credential would be refused on every call.
    fn credential(&self) -> anyhow::Result<remote::Credential> {
        let path = self.resolver_token_path.trim();
        if !path.is_empty() {
            return Ok(remote::Credential::TokenFile(path.into()));
        }
        let var = self.resolver_token_env.trim();
        if var.is_empty() {
            return Ok(remote::Credential::None);
        }
        match std::env::var(var) {
            Ok(secret) if !secret.trim().is_empty() => {
                Ok(remote::Credential::Secret(secret.trim().to_owned().into()))
            }
            _ => anyhow::bail!(
                "gears.studio-quotas.config.resolver_token_env names {var}, which is not set"
            ),
        }
    }

    fn settings(&self) -> port::Settings {
        port::Settings {
            lease_ttl_secs: self.lease_ttl_secs,
            admit_without_quota: self.admit_without_quota,
            give_back_retry_secs: self.give_back_retry_secs,
            give_back_for_secs: self.give_back_for_secs,
        }
    }
}

/// The resolver this configuration asks: none when not enforcing (admit
/// and log), [`resolver::NotConnected`] when enforcing without a URL (503),
/// else the platform's quota-resolver through its SDK client.
pub(crate) async fn resolver(
    cfg: &QuotasConfig,
    cancel: &tokio_util::sync::CancellationToken,
) -> anyhow::Result<Option<Arc<dyn resolver::QuotaResolver>>> {
    if !cfg.enforce {
        return Ok(None);
    }
    let url = cfg.resolver_url.trim();
    if url.is_empty() {
        return Ok(Some(Arc::new(resolver::NotConnected)));
    }
    let settings = remote::RemoteSettings {
        url: url.to_owned(),
        credential: cfg.credential()?,
        timeout: Duration::from_secs(cfg.resolver_timeout_secs.max(1)),
    };
    Ok(Some(Arc::new(
        remote::Remote::connect(&settings, cancel).await?,
    )))
}

/// The port this configuration makes, over `resolver`.
pub(crate) fn admission(
    cfg: &QuotasConfig,
    resolver: Option<Arc<dyn resolver::QuotaResolver>>,
    hub: Arc<ClientHub>,
) -> port::QuotaAdmission {
    port::QuotaAdmission::new(resolver, hub, cfg.settings())
}

#[toolkit::gear(name = "studio-quotas", capabilities = [rest])]
#[derive(Default)]
pub struct StudioQuotasGear {
    /// What the route reads with; unset while the kit is switched off.
    limits: OnceLock<Arc<rest::Limits>>,
}

#[async_trait]
impl Gear for StudioQuotasGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: QuotasConfig = ctx.config_or_default()?;
        // A resolver configured wrong is a deployment error: the boot says
        // so, rather than every session answering 503.
        let resolver = resolver(&cfg, ctx.cancellation_token()).await?;
        match (cfg.enforce, cfg.resolver_url.trim().is_empty()) {
            (false, _) => tracing::info!(
                "studio-quotas: enforce is off: counted creations are admitted and logged"
            ),
            (true, true) => tracing::warn!(
                "studio-quotas: enforce is on and no resolver_url is set: counted creations \
                 answer 503 where the quotas kit is installed"
            ),
            _ => tracing::info!(
                resolver_url = %cfg.resolver_url.trim(),
                "studio-quotas: counting with the platform's quota-resolver"
            ),
        }
        let admission = Arc::new(admission(&cfg, resolver, ctx.client_hub()));
        ctx.client_hub()
            .register::<dyn AdmissionPort>(admission.clone());
        let _ = self.limits.set(Arc::new(rest::Limits {
            admission,
            hub: ctx.client_hub(),
        }));
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioQuotasGear {
    fn register_rest(
        &self,
        _ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        // Its kit is switched off: no route, and the MCP tool answers 404.
        let Some(limits) = self.limits.get() else {
            return Ok(router);
        };
        Ok(gate::gate_api(rest::register_routes(
            router,
            openapi,
            Arc::clone(limits),
        )))
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "session_paths_tests.rs"]
mod session_paths_tests;
#[cfg(test)]
#[path = "gear_tests.rs"]
mod tests;

/// The kit gears this crate registers (ADR-0079 §7): the gears the core's
/// composition switch starts and stops with the kit, held here, beside their
/// registrations, rather than in a list of every kit's in the core.
#[cfg(test)]
mod kit_gears_tests {
    #[test]
    fn the_crate_registers_its_kit_gears() {
        let mut registered: Vec<(&str, &str)> =
            inventory::iter::<studio_kit_ports::composition::KitGear>
                .into_iter()
                .map(|g| (g.gear, g.kit))
                .collect();
        registered.sort_unstable();
        assert_eq!(registered, [(super::GEAR, super::QUOTAS_KIT)]);
    }
}
