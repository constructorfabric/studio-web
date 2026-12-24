//! studio-audit: the audit kit's gear (ADR-0092 D7, D8, D17).
//!
//! It keeps what every gear writes through the audit port
//! (`studio_kit_ports::audit`): its recorder, registered on the ClientHub in
//! `init` before any route is served, resolves each event's organization and
//! person and keeps it in the gear's own PostgreSQL database, in that
//! organization's hash chain. A gated action's attempt is kept at once; a
//! noted event goes through a bounded buffer ([`buffer`]).
//!
//! The core guarantees the audit where the edition says so (ADR-0092 D2): it
//! refuses to start without a recorder, and refuses a gated action whose
//! event is not kept. Without a database this gear registers no recorder and
//! says why; under the guarantee the start then stops, naming it.
//!
//! It also reads the trail out (D13, #1310): an organization's exports to its
//! SIEM ([`export`], through the SIEM connections its plugin gear
//! `siem-connector-plugin` brings, [`siem`]), the pull a SIEM that polls
//! reads, and the rules that watch the trail and alert the organization's
//! reviewers ([`alerts`]).
//!
//! The audit kit's crate (`kits/audit/backend`): it names the core only
//! through `studio_kit_ports`.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// Its gears' sections in the deployment profiles Studio ships, which name no
// kit (`kits/<slug>/config/<profile>.yaml`), laid under the profile when the
// backend loads it (`studio_kit_ports::composition::KitConfig`).
inventory::submit! {
    studio_kit_ports::composition::KitConfig {
        kit: "audit",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
            ("stand-product", include_str!("../../config/stand-product.yaml")),
        ],
    }
}

pub mod alerts;
pub mod buffer;
pub mod chain;
pub mod entity;
pub mod export;
mod inbox;
mod mcp;
pub mod migrations;
pub mod recorder;
mod rest;
pub mod siem;
/// The SIEM drivers' plugin gear (ADR-0092 D13).
#[path = "plugins/siem/mod.rs"]
mod siem_connector_plugin;
pub mod siem_drivers;
pub mod store;
#[cfg(all(test, feature = "test-support"))]
mod test_pg;
mod trail_rest; // a throwaway PostgreSQL for the store tests

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use serde::Deserialize;
use studio_kit_ports::audit::AuditRecorder;
use studio_kit_ports::{composition, gate, mcp as mcp_port};
use tokio_util::sync::CancellationToken;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::{DatabaseCapability, RestApiCapability, RunnableCapability};
use toolkit::{Gear, GearCtx};

/// This gear's name.
pub const GEAR: &str = "studio-audit";

/// The gear's configuration (`gears.studio-audit.config`); its database is
/// the gear's `database` section (`dbname: studio_audit`).
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuditConfig {
    /// Noted events the buffer holds at most.
    pub buffer: usize,
    /// Events per batch the buffer writes.
    pub batch: usize,
    /// How long a noted event is retried before it is dropped, in seconds.
    pub retry_secs: u64,
}

impl Default for AuditConfig {
    fn default() -> Self {
        let b = buffer::Bounds::default();
        Self {
            buffer: b.capacity,
            batch: b.batch,
            retry_secs: b.retry_for.as_secs(),
        }
    }
}

/// A plain HTTPS client for the SIEM webhook: a receiver that cannot be
/// reached fails after ten seconds; each delivery sets its own timeout.
pub(crate) fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("constructor-studio-audit")
        .connect_timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

#[toolkit::gear(name = "studio-audit", capabilities = [db, rest, stateful])]
#[derive(Default)]
pub struct StudioAuditGear {
    /// `None`: no database, or the kit is switched off.
    store: OnceLock<Option<Arc<store::Store>>>,
    buffer: OnceLock<Option<Arc<buffer::Buffer>>>,
    exports: OnceLock<Option<Arc<export::Exports>>>,
    alerts: OnceLock<Option<Arc<alerts::Alerts>>>,
    shutdown: OnceLock<CancellationToken>,
}

#[async_trait]
impl Gear for StudioAuditGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: no recorder.
        if composition::stands_down(Self::MODULE_NAME) {
            let _ = self.store.set(None);
            let _ = self.buffer.set(None);
            let _ = self.exports.set(None);
            let _ = self.alerts.set(None);
            return Ok(());
        }
        let cfg: AuditConfig = ctx.config_or_default()?;
        let db = match ctx.db_required() {
            Ok(db) => db.db(),
            Err(e) => {
                tracing::warn!(
                    "studio-audit: no database configured -- no recorder, nothing is kept \
                     (add a `database:` section with server and dbname `studio_audit`): {e}"
                );
                let _ = self.store.set(None);
                let _ = self.buffer.set(None);
                let _ = self.exports.set(None);
                let _ = self.alerts.set(None);
                return Ok(());
            }
        };
        let store = Arc::new(store::Store::new(db.clone()));
        let exports = Arc::new(export::Exports::new(db.clone()));
        let alerts = Arc::new(alerts::Alerts::new(db));
        let bounds = buffer::Bounds {
            capacity: cfg.buffer.max(1),
            batch: cfg.batch.max(1),
            retry_for: std::time::Duration::from_secs(cfg.retry_secs),
            ..buffer::Bounds::default()
        };
        let buffer = Arc::new(buffer::Buffer::new(bounds));
        let resolver = Arc::new(recorder::Resolver::new(Arc::new(recorder::HubResolve(
            ctx.client_hub(),
        ))));
        let recorder: Arc<dyn AuditRecorder> = Arc::new(recorder::Recorder::new(
            Arc::clone(&resolver),
            Arc::clone(&store) as Arc<dyn store::Keep>,
            Arc::clone(&buffer),
        ));
        ctx.client_hub().register::<dyn AuditRecorder>(recorder);

        let shutdown = CancellationToken::new();
        tokio::spawn(Arc::clone(&buffer).run(
            resolver,
            Arc::clone(&store) as Arc<dyn store::Keep>,
            shutdown.child_token(),
        ));
        // The exports to SIEMs (D13): a core task on each organization's
        // schedule, acting on the run's proof (ADR-0079 Amendment 3).
        let deliverer = Arc::new(export::Deliverer {
            hub: ctx.client_hub(),
            store: Arc::clone(&store),
            exports: Arc::clone(&exports),
            http: http_client()?,
        });
        if let Err(e) = studio_kit_ports::tasks::register(Arc::new(export::ExportTask(deliverer))) {
            tracing::warn!("studio-audit: the export task is already registered: {e:#}");
        }
        // The rules over the trail (#1310).
        let watcher = Arc::new(alerts::Watcher {
            store: Arc::clone(&store),
            alerts: Arc::clone(&alerts),
        });
        tokio::spawn(watcher.run(shutdown.child_token()));
        let _ = self.shutdown.set(shutdown);
        let _ = self.store.set(Some(store));
        let _ = self.buffer.set(Some(buffer));
        let _ = self.exports.set(Some(exports));
        let _ = self.alerts.set(Some(alerts));
        tracing::info!(
            buffer = bounds.capacity,
            retry_secs = bounds.retry_for.as_secs(),
            "studio-audit: recorder ready"
        );
        Ok(())
    }
}

impl DatabaseCapability for StudioAuditGear {
    fn migrations(&self) -> Vec<Box<dyn toolkit_db::sea_orm_migration::MigrationTrait>> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Vec::new();
        }
        use toolkit_db::sea_orm_migration::MigratorTrait;
        migrations::Migrator::migrations()
    }
}

#[async_trait]
impl RunnableCapability for StudioAuditGear {
    async fn start(&self, _cancel: CancellationToken) -> anyhow::Result<()> {
        Ok(())
    }

    /// Stop the flusher: it tries what is left once, for up to five seconds.
    async fn stop(&self, _deadline: CancellationToken) -> anyhow::Result<()> {
        if let Some(shutdown) = self.shutdown.get() {
            shutdown.cancel();
        }
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioAuditGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let store = self.store.get().cloned().flatten();
        let status = Arc::new(rest::Status {
            hub: ctx.client_hub(),
            store: store.clone(),
            buffer: self.buffer.get().cloned().flatten(),
        });
        let router = rest::register_routes(router, openapi, status);
        // The trail's readers need its database; without one their routes are
        // not served (404), as the status route says (`store: none`).
        let router = match (
            store,
            self.exports.get().cloned().flatten(),
            self.alerts.get().cloned().flatten(),
        ) {
            (Some(store), Some(exports), Some(alerts)) => trail_rest::register_routes(
                router,
                openapi,
                Arc::new(trail_rest::Trail {
                    hub: ctx.client_hub(),
                    store,
                    exports,
                    alerts,
                    audit: studio_kit_ports::audit::Audit::new(ctx.client_hub()),
                }),
            ),
            _ => router,
        };
        Ok(gate::gate_api(router))
    }
}

// The kit this gear belongs to, and the API domain it serves (ADR-0079 §5).
inventory::submit! {
    composition::KitGear {
        gear: GEAR,
        kit: "audit",
    }
}
inventory::submit! {
    composition::KitGear {
        gear: "siem-connector-plugin",
        kit: "audit",
    }
}
inventory::submit! { composition::ApiDomain(GEAR) }

// The audit's tools, after the kits' (`tools/list` order).
inventory::submit! {
    mcp_port::ToolSet {
        gear: GEAR,
        order: 145,
        tools: mcp::tools,
    }
}

/// The kit gears this crate registers (ADR-0079 §7): the gears the core's
/// composition switch starts and stops with the kit, held here, beside their
/// registrations, rather than in a list of every kit's in the core.
#[cfg(test)]
mod kit_gears_tests {
    #[test]
    fn the_crate_registers_its_kit_gears() {
        let mut registered: Vec<(&str, &str)> =
            inventory::iter::<studio_kit_ports::composition::KitGear>
                .into_iter()
                .map(|g| (g.gear, g.kit))
                .collect();
        registered.sort_unstable();
        assert_eq!(
            registered,
            [("siem-connector-plugin", "audit"), (super::GEAR, "audit")]
        );
    }
}
