//! studio-insight — the integration seam to Constructor Insight
//! (`github.com/constructorfabric/insight`, a decision-intelligence platform
//! whose REST API is rooted at `/api`).
//!
//! This gear wraps that external service so the rest of the assembly has one
//! place of contact for it. The seam is exposed two ways:
//!   * a REST surface (`/studio-insight/v1/{query,components/metrics,
//!     components/pull-requests,people/figures,pull,push,health}`) for the
//!     portal and out-of-process callers, each deciding who may
//!     ([`access`]), and
//!   * an in-process [`InsightClient`] published to the ClientHub, so another
//!     gear can reach Insight without a network hop through our own gateway.
//!
//! The operation Insight exposes today is a read-only SQL endpoint over its
//! ClickHouse warehouse (`POST /api/sql/query`), typed here as
//! [`InsightClient::query`]; `pull`/`push` remain the generic resource + JSON
//! escape hatch for whatever Insight publishes next. See [`client`] for the
//! wire contract and the shape of the warehouse, and [`components`] for the one
//! question Insight's own dimensions cannot answer: delivery per *component*
//! (a gear), which lives below the repository its metrics are keyed by.
//!
//! The Constructor Insight kit's crate (`kits/insight/`, #1201): it names the core only
//! through `studio_kit_ports` -- its kit and API domain, whether it starts,
//! the installation's API gate, the component delivery port it answers
//! ([`port::ComponentDelivery`]) and the metrics board's repository half
//! (`metrics_board`).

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
        kit: "insight",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
        ],
    }
}

mod access; // who may use what this gear forwards to Insight
mod activity;
mod client;
mod components;
mod config;
mod delivery;
mod metrics_board; // its half of the metrics board (ADR-0079)
mod people; // the People page's figures, asked for an organization's members
mod people_port; // the same figures, through the core's work-signals port
pub mod port;
mod rest;
#[cfg(test)]
mod test_env;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use studio_kit_ports::{composition, gate};
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientScope;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};

use client::HttpInsightClient;
pub use client::InsightClient;
use config::InsightConfig;

/// ClientHub scope key under which the Insight client is published for other
/// gears. Resolve it with `get_scoped::<dyn InsightClient>(&ClientScope::gts_id(INSIGHT_INSTANCE_ID))`.
pub const INSIGHT_INSTANCE_ID: &str = "cf.studio._.insight.v1~";

#[toolkit::gear(name = "studio-insight", capabilities = [rest])]
#[derive(Default)]
pub struct StudioInsightGear {
    client: OnceLock<Arc<HttpInsightClient>>,
    /// The resources `pull`/`push` forward to (`passthrough_resources`).
    passthrough: OnceLock<Vec<String>>,
}

#[async_trait]
impl Gear for StudioInsightGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: InsightConfig = ctx.config_or_default()?;
        let base_url = cfg.resolve_base_url();
        let api_key = cfg.resolve_api_key();
        let api_path = cfg.resolve_api_path();
        let sql_resource = cfg.resolve_sql_resource();
        let _ = self.passthrough.set(cfg.resolve_passthrough_resources());

        if base_url.is_empty() || api_key.is_none() {
            warn!(
                base_url_set = !base_url.is_empty(),
                key_set = api_key.is_some(),
                "studio-insight: upstream not (fully) configured — every call answers 503 \
                 and /studio-insight/v1/health reports configured=false. Set \
                 STUDIO_INSIGHT_BASE_URL / STUDIO_INSIGHT_API_KEY (or the YAML equivalents)"
            );
        } else {
            info!(
                base_url = %base_url,
                sql_endpoint = %format!("{base_url}{api_path}/{sql_resource}"),
                "studio-insight: configured"
            );
        }

        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()?;
        let client = Arc::new(HttpInsightClient::new(
            http,
            base_url,
            api_path,
            sql_resource,
            api_key,
        ));

        // Publish the seam for other gears (in `init`, before any REST phase, so
        // a consumer resolving it in its own REST phase cannot lose a race).
        let published: Arc<dyn InsightClient> = client.clone();
        ctx.client_hub().register_scoped::<dyn InsightClient>(
            ClientScope::gts_id(INSIGHT_INSTANCE_ID),
            published.clone(),
        );

        // The typed seam over the same client: "delivery for these components
        // of this repository", with no SQL on the calling side. Registered
        // here for the same reason, and unscoped because there is one Insight.
        let delivery: Arc<dyn port::ComponentDelivery> =
            Arc::new(delivery::InsightDelivery::new(published.clone()));
        ctx.client_hub()
            .register::<dyn port::ComponentDelivery>(delivery);

        // Repository-level figures for a dashboard: what moved in the
        // repositories an organization's (or a project's) work lives in.
        let activity: Arc<dyn port::RepositoryAnalytics> =
            Arc::new(activity::InsightActivity::new(published));
        ctx.client_hub()
            .register::<dyn port::RepositoryAnalytics>(activity);

        self.client
            .set(client)
            .map_err(|_| anyhow::anyhow!("studio-insight already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioInsightGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate::gate_api(router));
        }
        let client = self
            .client
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-insight not initialized"))?
            .clone();
        let access = access::Access::new(
            ctx.client_hub(),
            self.passthrough.get().cloned().unwrap_or_default(),
        );
        Ok(gate::gate_api(rest::register_routes(
            router, openapi, client, access,
        )))
    }
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (ADR-0079 §5), and
// the core lists no kit's domain.
inventory::submit! {
    composition::KitGear {
        gear: "studio-insight",
        kit: "insight",
    }
}
inventory::submit! { composition::ApiDomain("studio-insight") }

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
        assert_eq!(registered, [("studio-insight", "insight")]);
    }
}
