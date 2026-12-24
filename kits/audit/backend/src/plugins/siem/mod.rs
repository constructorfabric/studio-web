//! `siem-connector-plugin`: the audit kit's SIEM drivers, the webhook and
//! syslog over TLS (ADR-0092 D13), registered under studio-connector's
//! connector plugin point, so an organization makes its SIEM connection with
//! the core's connection form.

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use studio_kit_ports::connectors::{ProviderDriver, register_drivers};
use toolkit::Gear;
use toolkit::context::GearCtx;

use crate::siem_drivers::{SIEM_INSTANCE_ID, SiemDriver};

/// This plugin's section: the vendor studio-connector selects drivers by, and
/// its priority among them.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default = "default_vendor")]
    pub vendor: String,
    #[serde(default = "default_priority")]
    pub priority: i16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            vendor: default_vendor(),
            priority: default_priority(),
        }
    }
}

fn default_vendor() -> String {
    "constructorfabric".into()
}
fn default_priority() -> i16 {
    100
}

#[toolkit::gear(name = "siem-connector-plugin", deps = [types_registry])]
#[derive(Default)]
pub struct SiemConnectorPlugin {}

#[async_trait]
impl Gear for SiemConnectorPlugin {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: Config = ctx.config_or_default()?;
        let http = crate::http_client()?;
        let drivers: Vec<Arc<dyn ProviderDriver>> = vec![
            Arc::new(SiemDriver::webhook(http.clone())),
            Arc::new(SiemDriver::syslog(http)),
        ];
        register_drivers(ctx, SIEM_INSTANCE_ID, &cfg.vendor, cfg.priority, drivers).await
    }
}
