//! The kit owns the runner API. The connector plugin supplies its service.
use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::{claims::RouteClaims, composition, gate, mcp::ToolSet};
use toolkit::{Gear, GearCtx, api::OpenApiRegistry, contracts::RestApiCapability};

inventory::submit! {
    composition::KitGear { gear: "studio-gitea", kit: crate::KIT }
}
inventory::submit! { composition::ApiDomain("studio-gitea") }
inventory::submit! {
    ToolSet {
        gear: "studio-gitea",
        order: 91,
        tools: crate::runner_mcp::tools,
    }
}

#[toolkit::gear(name = "studio-gitea", capabilities = [rest])]
#[derive(Default)]
pub struct RunnerApi {}

#[async_trait]
impl Gear for RunnerApi {
    async fn init(&self, _ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not
        // start, and says so (the core boot proof reads it). Switched on, it
        // has nothing to set up here: its routes come in `register_rest`.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        Ok(())
    }
}
#[async_trait]
impl RestApiCapability for RunnerApi {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let hub = ctx.client_hub();
        let claims = hub.get::<dyn RouteClaims>()?;
        let router = crate::runner_rest::register_routes(router, openapi, hub);
        Ok(gate::gate_api(
            claims.with_claimed_routes(router, Self::MODULE_NAME),
        ))
    }
}
