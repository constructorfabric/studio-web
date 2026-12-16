use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use toolkit::Gear;
use toolkit::context::GearCtx;
use tracing::info;

use super::connector_drivers::{LLM_GATEWAY_INSTANCE_ID, LlmGatewayDriver, hub_link};
use super::gateway;
use studio_kit_ports::connectors::{ProviderDriver, register_driver};

/// This driver's section: the vendor studio-connector selects drivers by, its
/// priority among them, and the installation's gateway.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default = "default_vendor")]
    pub vendor: String,
    #[serde(default = "default_priority")]
    pub priority: i16,
    /// The hosts a gateway connection may point at. `STUDIO_LLM_GATEWAY_HOSTS`
    /// (comma separated) replaces them when set. None: no gateway is offered.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// What the connection picker calls the gateway.
    #[serde(default = "default_label")]
    pub label: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            vendor: default_vendor(),
            priority: default_priority(),
            hosts: Vec::new(),
            label: default_label(),
        }
    }
}

fn default_vendor() -> String {
    "constructorfabric".into()
}
fn default_priority() -> i16 {
    100
}
fn default_label() -> String {
    "Model gateway".into()
}

#[toolkit::gear(name = "llm-gateway-connector-plugin", deps = [types_registry])]
#[derive(Default)]
pub struct LlmGatewayConnectorPlugin {}

#[async_trait]
impl Gear for LlmGatewayConnectorPlugin {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: Config = ctx.config_or_default()?;
        let hosts = gateway::hosts(
            &cfg.hosts,
            std::env::var(gateway::HOSTS_ENV).ok().as_deref(),
        );
        let Some(driver) =
            LlmGatewayDriver::new(hub_link(ctx.client_hub()), hosts.clone(), &cfg.label)
        else {
            info!(
                "llm-gateway-connector-plugin: no gateway host configured; no model gateway is offered"
            );
            return Ok(());
        };
        info!(hosts = ?hosts, label = %cfg.label, "llm-gateway-connector-plugin: model gateway offered");
        let driver: Arc<dyn ProviderDriver> = Arc::new(driver);
        register_driver(
            ctx,
            LLM_GATEWAY_INSTANCE_ID,
            &cfg.vendor,
            cfg.priority,
            driver,
        )
        .await
    }
}
