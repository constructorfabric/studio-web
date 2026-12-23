use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use toolkit::Gear;
use toolkit::context::GearCtx;

use crate::assembly_service_driver::{ASSEMBLY_SERVICE_INSTANCE_ID, AssemblyServiceDriver};
use studio_kit_ports::connectors::{ProviderDriver, register_driver};

/// This driver's section: the vendor studio-connector selects drivers by, and
/// its priority among them. Each driver keeps its own, because Gearbox reads a
/// plugin's configuration from the file its gear is declared in.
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

#[toolkit::gear(name = "assembly-service-connector-plugin", deps = [types_registry])]
#[derive(Default)]
pub struct AssemblyServiceConnectorPlugin {}

#[async_trait]
impl Gear for AssemblyServiceConnectorPlugin {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: Config = ctx.config_or_default()?;
        let driver: Arc<dyn ProviderDriver> = Arc::new(AssemblyServiceDriver::new(http_client()?));
        register_driver(
            ctx,
            ASSEMBLY_SERVICE_INSTANCE_ID,
            &cfg.vendor,
            cfg.priority,
            driver,
        )
        .await
    }
}

/// A plain HTTPS client, as studio-connector's own drivers use: a service
/// that cannot be reached fails after ten seconds; no overall timeout.
fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("constructor-studio")
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()?)
}
