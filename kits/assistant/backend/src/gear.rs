use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientHub;
use toolkit::{Gear, GearCtx};
use toolkit_security::SecurityContext;
use tracing::{info, warn};
use uuid::Uuid;

use super::config::LlmProxyConfig;
use super::gateways;
use super::keys::{
    ConnectorKeys, Connectors, CredstoreProfile, PeopleKeys, ProfileKeys, platform_providers,
};
use super::port::ModelProviders;
use super::providers::WorkspaceAccess;
use super::providers::{ProviderConfig, Providers, with_gateways};
use super::rest;
use studio_kit_ports::composition;
use studio_kit_ports::gate::gate_api;
use studio_kit_ports::metering::Usage;

/// Workspace membership, asked of account-management when a request names a
/// workspace. Resolved per use: Studio gears share one crate, so `deps` cannot
/// order this gear after account-management's client is published. No client
/// is no answer, and no answer is a refusal.
struct HubMembership(Arc<ClientHub>);

#[async_trait]
impl WorkspaceAccess for HubMembership {
    async fn reach(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Option<SecurityContext> {
        // The core's check: the workspace read as the caller (account
        // management answers only for a tenant the caller reaches), and its
        // proof carries the caller acting there.
        match studio_kit_ports::reach::reach(&self.0, ctx, workspace_id).await {
            Ok(reached) => Some(reached.acting().clone()),
            Err(e) => {
                tracing::debug!(
                    workspace_id = %workspace_id,
                    "studio-llm-proxy: workspace not reachable by this caller ({e})"
                );
                None
            }
        }
    }
}

/// Studio's one way out to a model provider (ADR-0039), and the IDE's way to
/// its agents' and chat's providers, each call on a person's key.
///
/// See the module docs (`super`) for the why; the how is deliberately dumb:
/// authenticated passthrough with the caller's key ([`super::keys`]). No model
/// policy beyond "the chat uses the provider's chat model" — that stays the
/// mini-chat/oagw chain's job.
///
/// Linked into every build, not only with the `llm` feature: it is the one way
/// out to a provider for the rest of Studio (ADR-0039), and needs nothing the
/// `llm` chain brings.
#[toolkit::gear(name = "studio-llm-proxy", deps = [credstore], capabilities = [rest])]
pub struct LlmProxyGear {
    providers: OnceLock<Arc<Providers>>,
}

impl Default for LlmProxyGear {
    fn default() -> Self {
        Self {
            providers: OnceLock::new(),
        }
    }
}

#[async_trait]
impl Gear for LlmProxyGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: LlmProxyConfig = ctx.config_or_default()?;
        // The configured providers, then the installation's gateways
        // (`STUDIO_LLM_GATEWAYS`), in their order.
        let gateways = gateways::configured();
        let list = with_gateways(cfg.providers, gateways);

        // Long timeout: chat completions stream for minutes. connect_timeout
        // still keeps dead upstreams from hanging the handler.
        let client_builder = || {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(600))
        };
        let client = client_builder().build()?;
        // Used only for the calls a provider's certificate exception covers
        // (`ProviderConfig::insecure_tls`).
        let insecure_client = list
            .iter()
            .any(ProviderConfig::insecure_tls_enabled)
            .then(|| {
                client_builder()
                    .danger_accept_invalid_certs(true)
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
            })
            .transpose()?;

        // A person's profile key lives in credstore; without one, only their
        // AI connections can answer (and those need credstore too).
        let profile: Option<Arc<dyn ProfileKeys>> = match ctx
            .client_hub()
            .get::<dyn credstore_sdk::CredStoreClientV1>(
        ) {
            Ok(credstore) => Some(Arc::new(CredstoreProfile(credstore))),
            Err(e) => {
                warn!("studio-llm-proxy: credstore unavailable ({e}); nobody has a profile key");
                None
            }
        };
        let keys = Arc::new(PeopleKeys {
            profile,
            connections: Arc::new(ConnectorKeys {
                connectors: Connectors::new(ctx.client_hub()),
                platform_providers: platform_providers(gateways),
            }),
        });
        let chat: Vec<String> = list
            .iter()
            .filter_map(|p| p.chat_model.as_ref().map(|m| format!("{}:{m}", p.name)))
            .collect();
        info!(chat = ?chat, "studio-llm-proxy: providers configured; every call goes out on the caller's key");

        // The model names an IDE session's agents ask for (a gateway's
        // allow-list, an installation's gateway): studio-session asks
        // through its port.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::models::SessionModelNames>(Arc::new(
                super::session_models::ProxySessionModels {
                    keys: keys.clone(),
                    providers: list.clone(),
                },
            ));
        // And where they reach this proxy, on the session's workspace.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::models::SessionEnv>(Arc::new(
                super::session_models::ProxySessionEnv,
            ));
        let providers = Arc::new(Providers {
            client,
            insecure_client,
            list,
            keys,
            access: Arc::new(HubMembership(ctx.client_hub())),
            // What every call cost goes to studio-usage, resolved per call:
            // an assembly without it simply records nothing.
            usage: Usage::new(ctx.client_hub()),
            // The model request hook (#1223): the guard a kit registers,
            // asked per request; none where the edition does not require one.
            guard: crate::guard::Guard::new(ctx.client_hub()),
        });
        // Studio's one way out to a provider (ADR-0039): other gears reach one
        // through this client, with a key they hand it.
        ctx.client_hub()
            .register::<dyn ModelProviders>(providers.clone());
        self.providers
            .set(providers)
            .map_err(|_| anyhow::anyhow!("studio-llm-proxy gear already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl toolkit::contracts::RestApiCapability for LlmProxyGear {
    fn register_rest(
        &self,
        _ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !composition::gear_on(Self::MODULE_NAME) {
            return Ok(gate_api(router));
        }
        let providers = self
            .providers
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-llm-proxy not initialized"))?
            .clone();
        Ok(gate_api(rest::register_routes(router, openapi, providers)))
    }
}
