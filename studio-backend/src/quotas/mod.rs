//! studio-quotas -- the `quotas` kit's gear: an organization runs within
//! limits the platform sets (ADR-0085).
//!
//! It fills the core's admission port ([`crate::admission`]) with
//! [`port::QuotaAdmission`]: Studio's resources as quota metrics, asked of the
//! platform's `quota-resolver` ([`resolver`]). The kit is built-in and opt-in
//! (`"opt_in": true` in its `kit.json`): it counts only for an organization it is installed
//! for, and it requires `org-costs`, the kit that meters what is used.
//!
//! Phase 1 (ADR-0085 §12): the port, the kit, IDE sessions as the first
//! resource. This build has no quota-resolver client yet
//! ([`resolver::NotConnected`]): with `enforce: false` (the default) the port
//! admits and logs what it would have asked; with `enforce: true` it answers
//! `503 ORGANIZATION_LIMITS_UNAVAILABLE` until a client is plugged in, so
//! nothing is created uncounted by mistake.
//!
//! No tables, no routes: limits are set in quota-enforcement itself.

pub mod port;
pub mod resolver;

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use toolkit::client_hub::ClientHub;
use toolkit::{Gear, GearCtx};

pub use port::QUOTAS_KIT;

inventory::submit! {
    crate::composition::KitGear {
        gear: "studio-quotas",
        kit: QUOTAS_KIT,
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
}

fn default_ttl() -> u64 {
    port::Settings::default().lease_ttl_secs
}
fn default_true() -> bool {
    true
}

impl Default for QuotasConfig {
    fn default() -> Self {
        Self {
            enforce: false,
            lease_ttl_secs: default_ttl(),
            admit_without_quota: true,
        }
    }
}

/// The port this configuration makes. The one place a real quota-resolver
/// client is plugged in, in place of [`resolver::NotConnected`].
pub(crate) fn admission(cfg: &QuotasConfig, hub: Arc<ClientHub>) -> port::QuotaAdmission {
    let resolver: Option<Arc<dyn resolver::QuotaResolver>> = cfg
        .enforce
        .then(|| Arc::new(resolver::NotConnected) as Arc<dyn resolver::QuotaResolver>);
    port::QuotaAdmission::new(
        resolver,
        hub,
        port::Settings {
            lease_ttl_secs: cfg.lease_ttl_secs,
            admit_without_quota: cfg.admit_without_quota,
        },
    )
}

#[toolkit::gear(name = "studio-quotas")]
#[derive(Default)]
pub struct StudioQuotasGear;

#[async_trait]
impl Gear for StudioQuotasGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if crate::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: QuotasConfig = ctx.config_or_default()?;
        if cfg.enforce {
            tracing::warn!(
                "studio-quotas: enforce is on and this build has no quota-resolver client: \
                 counted creations answer 503 where the quotas kit is installed"
            );
        }
        ctx.client_hub()
            .register::<dyn crate::admission::AdmissionPort>(Arc::new(admission(
                &cfg,
                ctx.client_hub(),
            )));
        Ok(())
    }
}

#[cfg(test)]
#[path = "gear_tests.rs"]
mod tests;
