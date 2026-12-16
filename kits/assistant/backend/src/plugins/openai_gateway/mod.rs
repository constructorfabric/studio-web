use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use toolkit::Gear;
use toolkit::context::GearCtx;
use tracing::info;

use super::connector_drivers::{
    OPENAI_GATEWAY_INSTANCE_ID, OpenAiGatewayDriver, ProviderLink, hub_link,
};
use super::gateways::{self, OpenAiGateway};
use studio_kit_ports::connectors::{ProviderDriver, register_drivers};

/// This driver's section: the vendor studio-connector selects drivers by, and
/// its priority among them. The gateways themselves are the installation's
/// (`STUDIO_LLM_GATEWAYS`, [`gateways`]), the same configuration the proxy's
/// providers of their ids are made from.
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

/// One driver per gateway with a host, in the configured order.
pub fn drivers_for(link: &ProviderLink, gateways: &[OpenAiGateway]) -> Vec<OpenAiGatewayDriver> {
    gateways
        .iter()
        .filter_map(|g| OpenAiGatewayDriver::new(link.clone(), g))
        .collect()
}

#[toolkit::gear(name = "openai-gateway-connector-plugin", deps = [types_registry])]
#[derive(Default)]
pub struct OpenAiGatewayConnectorPlugin {}

#[async_trait]
impl Gear for OpenAiGatewayConnectorPlugin {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: Config = ctx.config_or_default()?;
        let drivers = drivers_for(&hub_link(ctx.client_hub()), gateways::configured());
        if drivers.is_empty() {
            info!(
                "openai-gateway-connector-plugin: {} configures no gateway; none is offered",
                gateways::ENV
            );
            return Ok(());
        }
        let providers: Vec<&str> = drivers.iter().map(|d| d.provider()).collect();
        info!(gateways = ?providers, "openai-gateway-connector-plugin: gateways offered");
        let drivers: Vec<Arc<dyn ProviderDriver>> = drivers
            .into_iter()
            .map(|d| Arc::new(d) as Arc<dyn ProviderDriver>)
            .collect();
        register_drivers(
            ctx,
            OPENAI_GATEWAY_INSTANCE_ID,
            &cfg.vendor,
            cfg.priority,
            drivers,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> ProviderLink {
        Arc::new(|| anyhow::bail!("not in this test"))
    }

    /// No gateway, no driver: an installation without one offers none in
    /// the connection picker. Each configured one is a driver of its own id,
    /// in the configured order.
    #[test]
    fn a_driver_per_configured_gateway() {
        assert!(drivers_for(&link(), &[]).is_empty());

        let gateways = gateways::parse(
            r#"[{"id": "token-factory", "displayName": "Token Factory",
                 "baseUrl": "https://23.111.239.47/v1/", "model": "deepseek-v4.1-flash-1017"},
                {"id": "acme-llm", "baseUrl": "https://llm.acme.example/v1"}]"#,
        );
        let drivers = drivers_for(&link(), &gateways);
        assert_eq!(
            drivers.iter().map(|d| d.provider()).collect::<Vec<_>>(),
            ["token-factory", "acme-llm"]
        );
        assert_eq!(drivers[0].default_base_url(), "https://23.111.239.47/v1");
        assert_eq!(drivers[1].display_name(), "Acme Llm");
    }
}
