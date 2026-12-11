//! The model names an IDE session's agents ask for, answered for
//! studio-session through its port ([`SessionModelNames`]): the core names no
//! kit's gear (ADR-0079), so the proxy contributes what only it knows -- whose
//! key a call goes out on, whether that key is a model gateway's with an
//! allow-list, and which of the installation's gateways the member has a key
//! for ([`super::gateways`]).

use std::sync::Arc;

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::gateway;
use super::providers::{KeySource, ProviderConfig, chat_model_for};
use crate::studio_session::sdk::SessionModelNames;

/// The proxy's answer: each provider's key resolved in the proxy's own order
/// (profile key, personal, workspace, organization, the platform's gateway).
pub struct ProxySessionModels {
    pub keys: Arc<dyn KeySource>,
    pub providers: Vec<ProviderConfig>,
}

#[async_trait]
impl SessionModelNames for ProxySessionModels {
    async fn model_env(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Vec<String> {
        let mut out = Vec::new();
        // Whether Codex has OpenAI to go to: the member's own key, an AI
        // connection, or a gateway standing in for OpenAI.
        let mut openai_reached = false;
        for provider in self.providers.iter().filter(|p| p.name == "openai") {
            if let Ok(Some(_)) = self.keys.key_for(ctx, provider, Some(workspace_id)).await {
                openai_reached = true;
            }
        }
        // One gateway sets the agents' provider: the first configured.
        let mut gateway_set = false;
        for provider in &self.providers {
            // OpenCode (OpenChamber in the IDE) on the installation's own
            // gateway, the first in configuration order the member keeps a
            // key for. Codex too, when nothing takes its calls to OpenAI: it
            // speaks chat completions to the gateway on this proxy's route
            // for it (`STUDIO_CODEX_PROVIDER`, which the session's entrypoint
            // writes into Codex's config as a model provider).
            // The model is the key's connection's when it names one, else the
            // gateway's configured one (`chat_model_for`).
            if provider.gateway {
                if gateway_set {
                    continue;
                }
                if let Ok(Some(key)) = self.keys.key_for(ctx, provider, Some(workspace_id)).await
                    && let Some(model) = chat_model_for(provider, &key)
                {
                    gateway_set = true;
                    out.push(format!("STUDIO_OPENCODE_PROVIDER={}", provider.name));
                    out.push(format!("STUDIO_OPENCODE_MODEL={model}"));
                    if !openai_reached {
                        out.push(format!("STUDIO_CODEX_PROVIDER={}", provider.name));
                        out.push(format!("STUDIO_CODEX_MODEL={model}"));
                    }
                }
                continue;
            }
            let Some(flavour) = gateway::Flavour::parse(&provider.name) else {
                continue;
            };
            match self.keys.key_for(ctx, provider, Some(workspace_id)).await {
                Ok(Some(key)) => {
                    if let Some(route) = key.route {
                        out.extend(gateway::session_model_env(flavour, &route.models));
                    }
                }
                Ok(None) => {}
                Err(error) => tracing::debug!(
                    provider = %provider.name,
                    "studio-llm-proxy: no model names for the session ({error:#})"
                ),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm_proxy::providers::{ProviderKey, default_providers};

    /// Keys as the proxy would resolve them: Anthropic's from a gateway with
    /// an allow-list, OpenAI's straight from OpenAI.
    struct GatewayKeys;

    #[async_trait]
    impl KeySource for GatewayKeys {
        async fn key_for(
            &self,
            _ctx: &SecurityContext,
            provider: &ProviderConfig,
            workspace: Option<Uuid>,
        ) -> anyhow::Result<Option<ProviderKey>> {
            assert_eq!(workspace, Some(Uuid::from_u128(0xD2)), "the session's");
            let payer = crate::usage::port::Payer::Organization;
            Ok(Some(match provider.name.as_str() {
                "anthropic" => ProviderKey {
                    route: gateway::route(
                        "https://tf.example.com/anthropic",
                        &std::collections::BTreeMap::from([
                            ("flavour".to_owned(), "anthropic".to_owned()),
                            ("models".to_owned(), "tf-sonnet,tf-haiku".to_owned()),
                        ]),
                    ),
                    ..ProviderKey::direct("k".into(), payer)
                },
                _ => ProviderKey::direct("k".into(), payer),
            }))
        }
    }

    /// A GATEWAY'S NAMES. When the session's model calls go out on a
    /// gateway with an allow-list, the agents ask for the gateway's names,
    /// not their own defaults; a provider reached directly sets nothing, and
    /// no key is among them.
    #[tokio::test]
    async fn a_gateway_key_names_its_allowed_models() {
        let models = ProxySessionModels {
            keys: Arc::new(GatewayKeys),
            providers: default_providers(),
        };
        let ctx = SecurityContext::builder()
            .subject_id(Uuid::from_u128(0x7A5))
            .subject_type("user")
            .subject_tenant_id(Uuid::from_u128(1))
            .build()
            .expect("security context");
        let env = models.model_env(&ctx, Uuid::from_u128(0xD2)).await;
        for wanted in [
            "ANTHROPIC_MODEL=tf-sonnet",
            "ANTHROPIC_SMALL_FAST_MODEL=tf-haiku",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL=tf-haiku",
        ] {
            assert!(env.iter().any(|v| v == wanted), "missing {wanted}");
        }
        assert!(
            !env.iter().any(|v| v.starts_with("STUDIO_CODEX_MODEL=")),
            "OpenAI is reached directly: Codex keeps its own model"
        );
        assert!(!env.iter().any(|v| v.ends_with("=k")), "no key");
    }

    /// Keys for the providers named, none for the rest.
    struct KeysFor(&'static [&'static str]);

    #[async_trait]
    impl KeySource for KeysFor {
        async fn key_for(
            &self,
            _ctx: &SecurityContext,
            provider: &ProviderConfig,
            _workspace: Option<Uuid>,
        ) -> anyhow::Result<Option<ProviderKey>> {
            Ok(self
                .0
                .contains(&provider.name.as_str())
                .then(|| ProviderKey::direct("k".into(), crate::usage::port::Payer::Organization)))
        }
    }

    /// The defaults, then two of the installation's gateways.
    fn with_gateways() -> Vec<ProviderConfig> {
        let gateways = crate::llm_proxy::gateways::parse(
            r#"[{"id": "token-factory", "baseUrl": "https://tf.example.com/v1", "model": "tf-chat"},
                {"id": "acme-llm", "baseUrl": "https://llm.acme.example/v1", "model": "acme-chat"}]"#,
        );
        crate::llm_proxy::providers::with_gateways(default_providers(), &gateways)
    }

    async fn env_with(keys: &'static [&'static str]) -> Vec<String> {
        let models = ProxySessionModels {
            keys: Arc::new(KeysFor(keys)),
            providers: with_gateways(),
        };
        let ctx = SecurityContext::builder()
            .subject_id(Uuid::from_u128(0x7A5))
            .subject_type("user")
            .subject_tenant_id(Uuid::from_u128(1))
            .build()
            .expect("security context");
        models.model_env(&ctx, Uuid::from_u128(0xD2)).await
    }

    /// CODEX ON A GATEWAY. A member with a key for an installation's gateway
    /// and nothing for OpenAI gets Codex on that gateway (its provider and
    /// model), so Codex does not call an OpenAI route that has no key behind
    /// it.
    #[tokio::test]
    async fn codex_goes_to_a_gateway_when_openai_has_no_key() {
        let env = env_with(&["token-factory"]).await;
        for wanted in [
            "STUDIO_CODEX_PROVIDER=token-factory",
            "STUDIO_CODEX_MODEL=tf-chat",
            "STUDIO_OPENCODE_PROVIDER=token-factory",
        ] {
            assert!(env.iter().any(|v| v == wanted), "missing {wanted}: {env:?}");
        }
        assert!(!env.iter().any(|v| v.ends_with("=k")), "no key");

        // The second gateway answers when the member has a key only for it.
        let env = env_with(&["acme-llm"]).await;
        for wanted in [
            "STUDIO_OPENCODE_PROVIDER=acme-llm",
            "STUDIO_OPENCODE_MODEL=acme-chat",
            "STUDIO_CODEX_PROVIDER=acme-llm",
        ] {
            assert!(env.iter().any(|v| v == wanted), "missing {wanted}: {env:?}");
        }
    }

    /// With keys for both gateways, the first configured sets the agents'
    /// provider, once.
    #[tokio::test]
    async fn the_first_configured_gateway_wins() {
        let env = env_with(&["acme-llm", "token-factory"]).await;
        let providers: Vec<&String> = env
            .iter()
            .filter(|v| v.starts_with("STUDIO_OPENCODE_PROVIDER="))
            .collect();
        assert_eq!(providers, ["STUDIO_OPENCODE_PROVIDER=token-factory"]);
    }

    /// A member who keeps an OpenAI key keeps Codex on OpenAI; Claude Code's
    /// variables are not touched either way.
    #[tokio::test]
    async fn an_openai_key_keeps_codex_on_openai() {
        let env = env_with(&["token-factory", "openai"]).await;
        assert!(
            !env.iter().any(|v| v.starts_with("STUDIO_CODEX_")),
            "{env:?}"
        );
        assert!(
            env.iter()
                .any(|v| v == "STUDIO_OPENCODE_PROVIDER=token-factory")
        );
        assert!(!env.iter().any(|v| v.starts_with("ANTHROPIC_")), "{env:?}");

        let none = env_with(&["openai"]).await;
        assert!(
            !none.iter().any(|v| v.starts_with("STUDIO_CODEX_")),
            "{none:?}"
        );
    }
}
