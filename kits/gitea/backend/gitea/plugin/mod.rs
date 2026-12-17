//! The Gitea kit's gear: the Gitea driver under studio-connector's plugin
//! point, and the organizations' Git spaces behind the core's port.

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use toolkit::Gear;
use toolkit::context::GearCtx;

use crate::connectors::gts::GITEA_INSTANCE_ID;
use crate::connectors::sdk::drivers::{ConnectorDriver, http_client, register_driver};

use super::driver::GiteaDriver;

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

#[toolkit::gear(name = "gitea-connector-plugin", deps = [types_registry])]
#[derive(Default)]
pub struct GiteaConnectorPlugin {}

#[async_trait]
impl Gear for GiteaConnectorPlugin {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start,
        // and the core answers that there is no installation Git.
        if crate::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: Config = ctx.config_or_default()?;
        let driver: Arc<dyn ConnectorDriver> = Arc::new(GiteaDriver::new(http_client()?));
        register_driver(ctx, GITEA_INSTANCE_ID, &cfg.vendor, cfg.priority, driver).await?;
        // Git spaces (ADR-0087): the provider the core's routes ask, its
        // provisioning task, and the installation Git from the deployment's
        // Secret, seeded once studio-connector serves its catalogue.
        super::git_space::start(ctx.client_hub())
    }
}
