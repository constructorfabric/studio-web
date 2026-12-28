use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use tokio_util::sync::CancellationToken;
use toolkit::api::OpenApiRegistry;
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};

use super::access::{TenantMembership, WorkspaceAccess};
use super::config::StudioSessionConfig;
use super::desktop::DesktopLeases;
use super::desktop_rest;
use super::docker::DockerDriver;
use super::driver::SessionDriver;
use super::k8s::KubernetesDriver;
use super::reap_task;
use super::rest;
use super::service::SessionService;

/// Studio's first own gear: launches per-workspace Theia IDE containers.
///
/// MVP scope (ADR-0003): docker-compose/local Docker via bollard, loopback
/// port publishing, tenant-scoped in-memory session registry, age-based
/// reaper. The k8s successor replaces the Docker driver with per-session
/// Pods (theia-cloud model) behind the same REST contract.
#[toolkit::gear(
    name = "studio-session",
    deps = [account_management, credstore],
    capabilities = [rest, stateful]
)]
pub struct StudioSessionGear {
    service: OnceLock<Arc<SessionService>>,
    /// Desktop leases need no driver, so they live beside the service rather
    /// than in it, and answer when container sessions are disabled.
    desktops: Arc<DesktopLeases>,
    desktop_access: OnceLock<Arc<dyn WorkspaceAccess>>,
    /// The session API listener (#1330) and where it binds, when configured.
    session_api: OnceLock<(String, Arc<super::session_api::SessionApi>)>,
}

impl Default for StudioSessionGear {
    fn default() -> Self {
        Self {
            service: OnceLock::new(),
            desktops: Arc::default(),
            desktop_access: OnceLock::new(),
            session_api: OnceLock::new(),
        }
    }
}

#[async_trait]
impl Gear for StudioSessionGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        let mut cfg: StudioSessionConfig = ctx.config_or_default()?;
        // The bridge finds a desktop session through this (ADR-0027 phases 4
        // and 5); like the leases themselves it needs no driver.
        ctx.client_hub()
            .register::<dyn crate::studio_session::sdk::DesktopSessionsClientV1>(Arc::new(
                crate::studio_session::sdk::DesktopSessionsLocalClient::new(Arc::clone(
                    &self.desktops,
                )),
            ));
        // A desktop session is a lease, not a container: it is authorized the
        // same way and needs nothing else, so it is set up before anything
        // that can turn container sessions off.
        if let Ok(client) = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
        {
            let _ = self
                .desktop_access
                .set(Arc::new(TenantMembership::new(client)));
        }
        if !cfg.enabled {
            info!("studio-session: disabled by config — session APIs will answer 503");
            return Ok(()); // service stays unset; REST mounts the disabled stub
        }
        // The IDE the next launch runs, and its image (ADR-0080 §6). The
        // drivers keep the image warm, so it is settled before they start.
        let runtime = match crate::ide_runtime::resolve(cfg.ide.as_deref()) {
            Ok(runtime) => runtime,
            Err(e) => {
                warn!("studio-session: {e:#} — sessions disabled for this run");
                return Ok(());
            }
        };
        cfg.image = cfg.image_for(runtime);
        info!(
            ide = runtime.id,
            image = %cfg.image,
            ports = format!("{}-{}", cfg.port_range_start, cfg.port_range_end),
            "studio-session: initializing"
        );
        // The cluster driver is always built; a kit's VM driver sits beside
        // it and the routing layer picks per launch (ADR-0096 amendment). A
        // driver that cannot reach its runtime (no Docker socket, no cluster)
        // must NOT fail the whole backend — its launches are refused instead.
        let cluster: Result<(String, Arc<dyn SessionDriver>), String> = match cfg.driver.as_str() {
            "kubernetes" | "k8s" => match KubernetesDriver::connect(cfg.clone()).await {
                Ok(d) => Ok(("kubernetes".into(), Arc::new(d))),
                Err(e) => Err(format!("Kubernetes is unavailable ({e:#})")),
            },
            "docker" => match DockerDriver::connect(cfg.clone()) {
                Ok(d) => Ok(("docker".into(), Arc::new(d))),
                Err(e) => Err(format!("Docker is unavailable ({e:#})")),
            },
            other => Err(format!("unknown session driver '{other}'")),
        };
        if let Err(fault) = &cluster {
            warn!("studio-session: {fault} — Pod sessions disabled for this run");
        }
        let mut sources = inventory::iter::<super::driver::DriverRegistration>
            .into_iter()
            .filter(|factory| studio_kit_ports::composition::kit_on(factory.1));
        let source = sources.next().map(|factory| {
            Box::new(KitVms {
                factory: factory.0,
                storage: Arc::new(crate::kit_storage::Store::new(ctx.client_hub(), factory.1)),
                runtime,
            }) as Box<dyn super::routing::VmSource>
        });
        if sources.next().is_some() {
            warn!(
                "studio-session: more than one kit offers a session driver — only the first is used"
            );
        }
        if cluster.is_err() && source.is_none() {
            return Ok(());
        }
        let pod_size = super::driver::SessionSize {
            id: super::routing::POD_SIZE.into(),
            vcpus: super::metering::millicores(&cfg.k8s_session_cpu_request)
                .map_or(1, |m| u16::try_from(m.div_ceil(1000)).unwrap_or(u16::MAX)),
            memory_gib: super::metering::mebibytes(&cfg.k8s_session_memory_request)
                .map_or(1, |m| m.div_ceil(1024)),
            gpus: 0,
            default: true,
            held: vec![],
            runtime: None,
        };
        let routing = super::routing::Routing::new(cluster, pod_size, source);
        cfg.driver = routing.cluster_name();
        // Read the platform's choice and the VM settings before adoption, so
        // VM sessions that outlived the last run are found.
        routing.reload().await;
        let driver: Arc<dyn SessionDriver> = Arc::new(routing);
        let session_api_bind = cfg.session_api_bind.trim().to_owned();
        let session_api_upstream = cfg.session_api_upstream.trim().to_owned();
        let service = SessionService::new(cfg, driver);
        if !session_api_bind.is_empty() {
            let _ = self.session_api.set((
                session_api_bind,
                super::session_api::SessionApi::new(
                    session_api_upstream,
                    ctx.client_hub(),
                    service.clone(),
                ),
            ));
        }
        // The platform-access port (ADR-0081) is studio-user's, published in
        // its own `init`; it is resolved per launch, so the order the gears
        // start in does not matter.
        service.set_client_hub(ctx.client_hub()).await;

        // credstore client: resolves repo PATs for private clones (optional —
        // sessions without tokens work regardless).
        match ctx
            .client_hub()
            .get::<dyn credstore_sdk::CredStoreClientV1>()
        {
            Ok(client) => service.set_credstore(client).await,
            Err(e) => warn!(
                "studio-session: credstore client unavailable ({e}); private repo tokens disabled"
            ),
        }

        // account-management client, doing two jobs. It reads the caller's IdP
        // record so a session's commits carry the person's name rather than the
        // product's, and it answers whether the caller reaches the workspace at
        // all.
        //
        // The first job was optional and the second is not: a session without
        // attribution starts and pushes just the same, but an authorization
        // question nobody can answer is not a yes. Without this client the
        // service refuses every session and says so per call — see
        // `SessionService::may_reach`.
        match ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
        {
            Ok(client) => {
                // Two jobs from one client, and the second is the one with teeth:
                // it decides who reaches a workspace at all (see `access.rs`).
                service
                    .set_workspace_access(Arc::new(TenantMembership::new(Arc::clone(&client))))
                    .await;
                service.set_account_management(client).await;
            }
            Err(e) => {
                warn!(
                    "studio-session: account-management unavailable ({e}); \
                     commits unattributed AND no session can be authorized"
                )
            }
        }

        // Re-attach sessions that survived a backend restart.
        match service.adopt_existing().await {
            Ok(n) if n > 0 => info!("studio-session: adopted {n} existing session container(s)"),
            Ok(_) => {}
            Err(e) => warn!("studio-session: could not list existing containers: {e:#}"),
        }

        // Publish the in-process discovery client for the IDE bridge gear
        // (ADR-0022). Registering unconditionally is harmless: when
        // `ide_control_enabled` is off, resolution returns None.
        ctx.client_hub()
            .register::<dyn crate::studio_session::sdk::StudioSessionDiscoveryClientV1>(Arc::new(
                crate::studio_session::sdk::StudioSessionDiscoveryLocalClient::new(service.clone()),
            ));

        // The installation's IDE boundary policy (#1146), the ceiling the IDE
        // kit shows an organization's administrator and lets them narrow.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::ide_boundary::BoundaryCeiling>(Arc::new(
                BoundaryCeilingOf(service.clone()),
            ));

        // Deleting a project ends its sessions first (studio-organizations).
        ctx.client_hub()
            .register::<dyn crate::studio_session::sdk::ProjectSessionsClientV1>(Arc::new(
                crate::studio_session::sdk::ProjectSessionsLocalClient::new(service.clone()),
            ));

        // Reaping expired sessions is a `session.reap` run, fired by a
        // schedule — see `super::reap_task` for what that replaced. Registered
        // here because the service it needs is built here.
        crate::tasks::sdk::register(Arc::new(reap_task::SessionReapTask::new(
            service.clone(),
            crate::metering::Usage::new(ctx.client_hub()),
        )))?;

        // Waiting for a session to answer is also a run — see
        // `super::ready_task` for why the browser could not keep doing it.
        crate::tasks::sdk::register(Arc::new(super::ready_task::SessionReadyTask::new(
            service.clone(),
        )))?;

        self.service
            .set(service)
            .map_err(|_| anyhow::anyhow!("studio-session gear already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl toolkit::contracts::RestApiCapability for StudioSessionGear {
    fn register_rest(
        &self,
        _ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        // None = sessions disabled (config flag or no Docker): the routes
        // still mount and answer 503 with a clear message.
        let service = self.service.get().cloned();
        let router = rest::register_routes(router, openapi, service, _ctx.client_hub());
        Ok(crate::studio_session::device::gate_api(
            desktop_rest::register_routes(
                router,
                openapi,
                desktop_rest::Desktops {
                    leases: Arc::clone(&self.desktops),
                    access: self.desktop_access.get().cloned(),
                },
            ),
        ))
    }
}

#[async_trait]
impl toolkit::contracts::RunnableCapability for StudioSessionGear {
    /// Keeps the session image warm. Reaping used to live here too, as a
    /// 60-second timer in every replica; it is a `session.reap` schedule now
    /// (see [`super::reap_task`]).
    ///
    /// NB: `start()` must RETURN — the runtime awaits it before starting the
    /// next gear in topo order. The keeper therefore runs in a spawned task.
    async fn start(&self, _cancel: CancellationToken) -> anyhow::Result<()> {
        let Some(service) = self.service.get().cloned() else {
            return Ok(()); // sessions disabled — nothing to keep warm
        };
        // Background image keeper: boot pull + notify-driven refreshes, so
        // launch requests never pull inline (30s gateway deadline).
        tokio::spawn(SessionService::image_keeper(service));
        // What a session's /studio-api bridge reaches (#1330). Not starting
        // it fails the backend: where it is configured, sessions have no
        // other way to Studio.
        if let Some((bind, api)) = self.session_api.get() {
            super::session_api::serve(bind, Arc::clone(api)).await?;
        }
        Ok(())
    }

    async fn stop(&self, _deadline_token: CancellationToken) -> anyhow::Result<()> {
        // Sessions intentionally outlive the backend: adopt_existing()
        // re-attaches them on the next start.
        Ok(())
    }
}

/// A kit's VM driver, built from its stored settings when they change.
struct KitVms {
    factory: &'static dyn super::driver::DriverFactory,
    storage: Arc<crate::kit_storage::Store>,
    runtime: &'static crate::ide_runtime::IdeRuntime,
}

#[async_trait]
impl super::routing::VmSource for KitVms {
    async fn config(&self) -> anyhow::Result<Option<super::driver::DriverConfig>> {
        self.storage.driver_config().await
    }

    async fn build(
        &self,
        config: super::driver::DriverConfig,
    ) -> anyhow::Result<Option<(&'static str, Arc<dyn SessionDriver>)>> {
        self.factory
            .configured(self.storage.clone(), Some(config), self.runtime)
            .await
    }
}

/// The installation's IDE boundary policy, as studio-session reads it.
struct BoundaryCeilingOf(Arc<super::service::SessionService>);

impl studio_kit_ports::ide_boundary::BoundaryCeiling for BoundaryCeilingOf {
    fn ceiling(&self) -> Option<serde_json::Value> {
        self.0.boundary_ceiling()
    }
}
