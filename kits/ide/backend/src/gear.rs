//! Composition root for the studio-theia bridge gear (ADR-0022).

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientScope;
use toolkit::{Gear, GearCtx, RestApiCapability};
use tracing::{info, warn};

use crate::commands::StudioEventsCommandRelay;
use crate::config::StudioTheiaConfig;
use crate::control_client::TheiaControlLocalClient;
use crate::discovery::{
    ControlTokenResolver, DesktopSessionResolver, StudioSessionResolver, TheiaEndpointResolver,
};
use crate::rest;
use crate::sdk::TheiaControlClientV1;
use crate::service::{DesktopBridge, TheiaService};
#[cfg(not(feature = "theia-event-broker"))]
use crate::sink::StudioEventsSink;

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
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        // An organization's narrowing of the IDE boundary (#1146), read by
        // the core at each session's launch: whether or not the bridge runs.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::ide_boundary::OrganizationBoundary>(Arc::new(
                crate::boundary::KeptBoundary::new(ctx.client_hub()),
            ));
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
        let sink: Arc<dyn crate::sink::TheiaEventSink> =
            Arc::new(crate::sink::EventBrokerEventSink::new(ctx.client_hub()));
        #[cfg(not(feature = "theia-event-broker"))]
        let sink: Arc<dyn crate::sink::TheiaEventSink> =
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
            .register::<dyn studio_kit_ports::ide::IdeBridge>(Arc::new(
                crate::ide_bridge::TheiaIdeBridge(client),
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
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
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
            .get_scoped::<dyn studio_kit_ports::org::OrgAuthority>(&ClientScope::gts_id(
                studio_kit_ports::org::IDENTITY_INSTANCE_ID,
            ))
            .inspect_err(|e| {
                warn!(
                    error = %e,
                    "studio-theia: studio-user is not available — asking the IDE agent is refused"
                );
            })
            .ok();
        let boundary_routes = crate::boundary::BoundaryRoutes {
            hub: ctx.client_hub(),
            authority: authority.clone(),
            audit: studio_kit_ports::audit::Audit::new(ctx.client_hub()),
        };
        let agent_guard = rest::AgentGuard {
            authority,
            audit: Some(studio_kit_ports::audit::Audit::new(ctx.client_hub())),
            hub: ctx.client_hub(),
            answered: Default::default(),
        };
        // The installation's ceiling of reviewed downloads and the clients a
        // pending download's text is shown to (#1305).
        let transfers_cfg = ctx
            .config_or_default::<StudioTheiaConfig>()
            .unwrap_or_else(|e| {
                warn!(error = %e, "studio-theia: unreadable config; transfer limits at their defaults");
                StudioTheiaConfig::default()
            });
        let transfer_routes = crate::transfers::TransferRoutes {
            hub: ctx.client_hub(),
            authority: boundary_routes.authority.clone(),
            audit: studio_kit_ports::audit::Audit::new(ctx.client_hub()),
            service: service.clone(),
            ceiling: transfers_cfg.transfers,
            preview_clients: transfers_cfg.transfer_preview_clients.into(),
        };
        // The build outputs ask the same reviewed requests before a build's
        // output leaves under build protection (#1306).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::transfers::TransferApprovals>(Arc::new(
                crate::transfers::OutputApprovals {
                    routes: transfer_routes.clone(),
                },
            ));
        let router = rest::register_routes(router, openapi, &path, service, client, agent_guard);
        let router = crate::boundary::register_routes(router, openapi, boundary_routes);
        let router =
            crate::transfer_limits::register_routes(router, openapi, transfer_routes.clone());
        let router =
            crate::transfer_previews::register_routes(router, openapi, transfer_routes.clone());
        Ok(studio_kit_ports::gate::gate_api(
            crate::transfers::register_routes(router, openapi, transfer_routes),
        ))
    }
}
