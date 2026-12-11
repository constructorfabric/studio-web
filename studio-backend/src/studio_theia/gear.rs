//! Composition root for the studio-theia bridge gear (ADR-0022).

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientScope;
use toolkit::{Gear, GearCtx, RestApiCapability};
use tracing::{info, warn};

use crate::studio_theia::commands::StudioEventsCommandRelay;
use crate::studio_theia::config::StudioTheiaConfig;
use crate::studio_theia::control_client::TheiaControlLocalClient;
use crate::studio_theia::discovery::{
    ControlTokenResolver, DesktopSessionResolver, StudioSessionResolver, TheiaEndpointResolver,
};
use crate::studio_theia::rest;
use crate::studio_theia::sdk::TheiaControlClientV1;
use crate::studio_theia::service::{DesktopBridge, TheiaService};
#[cfg(not(feature = "theia-event-broker"))]
use crate::studio_theia::sink::StudioEventsSink;

/// Backend-to-backend bridge to the per-session Theia node backend.
///
/// Publishes [`TheiaControlClientV1`] (studio→Theia control calls) and mounts
/// the Theia→studio event ingress. Endpoint discovery is resolved lazily from
/// `ClientHub` via [`StudioSessionResolver`] (phase 2); the event ingress
/// authenticates the S2S token and republishes onto `studio-events` — the
/// portal's stream — or onto `event-broker` under its feature. Dormant unless
/// `studio-theia.enabled = true`.
#[toolkit::gear(name = "studio-theia", capabilities = [rest])]
pub struct StudioTheiaGear {
    service: OnceLock<Arc<TheiaService>>,
    ingress_path: OnceLock<String>,
}

impl Default for StudioTheiaGear {
    fn default() -> Self {
        Self {
            service: OnceLock::new(),
            ingress_path: OnceLock::new(),
        }
    }
}

#[async_trait]
impl Gear for StudioTheiaGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if crate::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: StudioTheiaConfig = ctx.config_or_default()?;
        // Remember the path even when disabled, so REST still mounts the (503)
        // ingress at the configured location.
        let _ = self.ingress_path.set(cfg.event_ingress_path.clone());

        if !cfg.enabled {
            info!("studio-theia: disabled by config — bridge dormant, ingress answers 503");
            return Ok(());
        }

        info!(
            control_port = cfg.control_port,
            ingress = %cfg.event_ingress_path,
            "studio-theia: initializing (discovery unwired — ADR-0022 phase 2)"
        );

        // Discovery is looked up lazily from ClientHub inside the resolver, so
        // this does not depend on studio-session having initialized first.
        // One backing resolver, two trait views: endpoint discovery (under the
        // caller's ctx) and token reverse-resolve (the ingress's auth primitive).
        let resolver = Arc::new(StudioSessionResolver::new(ctx.client_hub()));
        let endpoint_resolver: Arc<dyn TheiaEndpointResolver> = resolver.clone();
        let token_resolver: Arc<dyn ControlTokenResolver> = resolver.clone();
        let desktop_sessions: Arc<dyn DesktopSessionResolver> = resolver;
        // Feature selects the sink: the broker sink under `theia-event-broker`,
        // otherwise `StudioEventsSink`, which republishes onto studio-events as
        // `theia.<kind>`. Both are `dyn TheiaEventSink`.
        #[cfg(feature = "theia-event-broker")]
        let sink: Arc<dyn crate::studio_theia::sink::TheiaEventSink> = Arc::new(
            crate::studio_theia::sink::EventBrokerEventSink::new(ctx.client_hub()),
        );
        #[cfg(not(feature = "theia-event-broker"))]
        let sink: Arc<dyn crate::studio_theia::sink::TheiaEventSink> =
            Arc::new(StudioEventsSink::new(ctx.client_hub()));
        let service = Arc::new(TheiaService::new(
            cfg,
            endpoint_resolver,
            token_resolver,
            sink,
            DesktopBridge {
                sessions: desktop_sessions,
                // Commands go out on studio-events whichever sink takes the
                // events in: the desktop listens on the portal's channel.
                commands: Arc::new(StudioEventsCommandRelay::new(ctx.client_hub())),
            },
        )?);

        // Publish the in-process client so other gears can drive the IDE
        // without going through HTTP themselves.
        let client: Arc<dyn TheiaControlClientV1> =
            Arc::new(TheiaControlLocalClient::new(service.clone()));
        ctx.client_hub()
            .register::<dyn TheiaControlClientV1>(Arc::clone(&client));
        // The core's IDE port: what studio-notify and studio-kits ask of it.
        ctx.client_hub()
            .register::<dyn crate::ide_bridge::IdeBridge>(Arc::new(
                crate::studio_theia::ide_bridge::TheiaIdeBridge(client),
            ));

        self.service
            .set(service)
            .map_err(|_| anyhow::anyhow!("studio-theia gear already initialized"))?;
        Ok(())
    }
}

impl RestApiCapability for StudioTheiaGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !crate::composition::gear_on(Self::MODULE_NAME) {
            return Ok(crate::studio_session::gate_api(router));
        }
        let path = self
            .ingress_path
            .get()
            .cloned()
            .unwrap_or_else(|| "/studio-theia/v1/events".to_string());
        // None = gear disabled: the endpoints still mount and answer 503.
        let service = self.service.get().cloned();
        let client: Option<Arc<dyn TheiaControlClientV1>> = service
            .clone()
            .map(|s| Arc::new(TheiaControlLocalClient::new(s)) as Arc<dyn TheiaControlClientV1>);
        // Who may ask a session's agent (ADR-0082): studio-user publishes the
        // authority in its `init`, before any gear's REST phase. Absent, asking
        // is refused rather than open to every member.
        let authority = ctx
            .client_hub()
            .get_scoped::<dyn crate::user_profile::OrgAuthority>(&ClientScope::gts_id(
                crate::user_profile::IDENTITY_INSTANCE_ID,
            ))
            .inspect_err(|e| {
                warn!(
                    error = %e,
                    "studio-theia: studio-user is not available — asking the IDE agent is refused"
                );
            })
            .ok();
        let agent_guard = rest::AgentGuard {
            authority,
            audit: Some(crate::audit::Audit::new(ctx.client_hub())),
        };
        Ok(crate::studio_session::gate_api(rest::register_routes(
            router,
            openapi,
            &path,
            service,
            client,
            agent_guard,
        )))
    }
}
