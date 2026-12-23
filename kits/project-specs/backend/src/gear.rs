use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};

use super::config::SpecQualityConfig;
use super::rest::{self, ProxyState};

/// Authenticated wrapper over the external spec-quality service.
///
/// See the module docs (`super`) for the why. The submit is still a
/// passthrough with a server-held upstream key; what the gear adds is the
/// wait — a `spec_quality.analyze` run watches each submitted analysis to its
/// verdict, so the caller follows it on `studio-events` instead of polling.
#[toolkit::gear(name = "studio-spec-quality", capabilities = [rest])]
pub struct SpecQualityGear {
    state: OnceLock<Arc<ProxyState>>,
}

impl Default for SpecQualityGear {
    fn default() -> Self {
        Self {
            state: OnceLock::new(),
        }
    }
}

#[async_trait]
impl Gear for SpecQualityGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: SpecQualityConfig = ctx.config_or_default()?;
        let base_url = cfg.resolve_base_url();
        let api_key = cfg.resolve_api_key();
        // Off is a valid state, never a failed start: no address (the
        // configs' default) or no key leaves the detectors off, and says so.
        if base_url.is_empty() {
            warn!(
                key_set = api_key.is_some(),
                "studio-spec-quality: off, no upstream address. Set {} (and {}) and restart \
                 to turn the detectors on; until then nothing is analysed on a sync and an \
                 analysis call answers 500",
                cfg.base_url_env,
                cfg.api_key_env
            );
        } else if api_key.is_none() {
            warn!(
                base_url = %base_url,
                "studio-spec-quality: off, no upstream key. Set {} and restart to turn the \
                 detectors on; until then nothing is analysed on a sync and an analysis call \
                 answers 500",
                cfg.api_key_env
            );
        } else {
            info!(base_url = %base_url, "studio-spec-quality: configured");
            studio_kit_ports::spec_quality::set_configured(true);
        }

        // Submit/poll calls are short JSON round-trips (the upstream is async:
        // POST returns 202 immediately, results come from separate GET polls).
        // connect_timeout keeps a dead upstream from hanging the handler.
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()?;

        let state = Arc::new(ProxyState {
            client,
            base_url,
            api_key,
            hub: ctx.client_hub(),
        });

        // The wait for a verdict is a run, so the gear owns a task type. It is
        // registered even when the upstream is unconfigured: a deployment that
        // gains its key on the next restart should not also need its queue
        // rebuilt, and a handler with nothing to watch is never dispatched.
        studio_kit_ports::tasks::register(Arc::new(super::analyze_task::AnalyzeTask::new(
            Arc::clone(&state),
        )))?;
        // A sweep over a document set is one run too — see `super::batch_task`
        // for what it replaced in the browser.
        studio_kit_ports::tasks::register(Arc::new(super::batch_task::AnalyzeBatchTask::new(
            Arc::clone(&state),
        )))?;

        self.state
            .set(state)
            .map_err(|_| anyhow::anyhow!("studio-spec-quality gear already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl toolkit::contracts::RestApiCapability for SpecQualityGear {
    fn register_rest(
        &self,
        _ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
        }
        let state = self
            .state
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-spec-quality not initialized"))?
            .clone();
        Ok(studio_kit_ports::gate::gate_api(rest::register_routes(
            router, openapi, state,
        )))
    }
}
