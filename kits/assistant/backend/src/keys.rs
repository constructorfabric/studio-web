//! Whose key a call to a model provider goes out on.
//!
//! A person's, always: Studio holds no key of its own for the agents or the
//! IDE's chat. For provider `P` and a caller, in this order:
//!
//! 1. the caller's **profile key** -- the credstore secret under `P`'s
//!    reference (`anthropic-key`, `openai-key`), accepted only when it is
//!    *private*, i.e. the caller's own. Credstore answers a secret shared with
//!    the tenant when the caller keeps none, and such a value (the key once
//!    seeded from the environment is one) is ignored;
//! 2. the caller's **personal** AI connection of `P`;
//! 3. a **workspace** AI connection of `P`, when the request names a workspace
//!    -- and only after the caller has been shown to reach it;
//! 4. an **organization** AI connection of `P`;
//! 5. the **platform's** model gateway speaking `P`'s API: an organization
//!    connection of [`gateway::PROVIDER`] the platform's root holds, set once
//!    by the installation's operator for every organization (Glasshouse OP-2);
//!    for one of the installation's gateways ([`super::gateways`]), the
//!    platform's connection of that gateway likewise.
//!
//! For an installation's gateway (provider `<id>`, [`super::gateways`])
//! steps 2-4 are AI connections of provider `<id>`: their key goes to the
//! configured gateway, with its certificate rule, exactly as a profile key
//! does, and the model they name (option `model`) is what the chat and
//! Studio's own completions ask for. An OpenAI connection's model is
//! for those completions alone, not the chat.
//!
//! At steps 2-4 a model gateway speaking `P`'s API counts as a connection of
//! `P`; a call on its key goes to the gateway ([`gateway::Route`]) instead of
//! `P`'s own address.
//!
//! Steps 2-5 are the connector gear's ([`ConnectorService::model_key_for`]):
//! it owns the catalogue and reads each token as the caller, so a connection
//! the caller may not read is skipped.
//!
//! [`ConnectorService::model_key_for`]: studio_kit_ports::connectors::ModelKeys::model_key_for

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use credstore_sdk::{CredStoreClientV1, SecretRef, SharingMode};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::gateway;
use super::gateways::OpenAiGateway;
use super::port::profile_key_id;
use super::providers::{
    KeySource, OPTION_MODEL, OfferedKey, ProviderConfig, ProviderKey, scope_of_payer,
};
use studio_kit_ports::connectors::{ModelKey, ModelKeyQuery, ModelKeys};
use studio_kit_ports::metering::Payer;

/// The connector providers whose organization connection the platform's root
/// holds answers for every organization that keeps none of its own (step 5):
/// a model gateway, and each of the installation's `gateways`, in their
/// order. Each still answers only for the proxy provider it holds a key for
/// ([`gateway::accepts`]).
pub fn platform_providers(gateways: &[OpenAiGateway]) -> Vec<String> {
    std::iter::once(gateway::PROVIDER.to_owned())
        .chain(gateways.iter().map(|g| g.id.clone()))
        .collect()
}

/// The caller's own key, from their profile.
#[async_trait]
pub trait ProfileKeys: Send + Sync {
    async fn own_key(
        &self,
        ctx: &SecurityContext,
        secret_ref: &str,
    ) -> anyhow::Result<Option<String>>;
}

/// A key from an AI connection the caller reaches.
#[async_trait]
pub trait ConnectionKeys: Send + Sync {
    /// `provider` is the proxy's provider name (`anthropic`, `openai`): a
    /// connection of that connector provider, or a model gateway speaking its
    /// API ([`super::gateway`]). The key comes with who pays for it -- the
    /// scope of the connection it was read from -- and, from a gateway, the
    /// route a call on it takes.
    async fn connection_key(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        provider: &str,
    ) -> Option<ProviderKey>;

    /// Every key [`Self::connection_key`] could answer with, in its order:
    /// its answer first. A source that knows one key offers just that one.
    async fn connection_keys(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        provider: &str,
    ) -> Vec<OfferedKey> {
        self.connection_key(ctx, workspace, provider)
            .await
            .map(|key| {
                let scope = scope_of_payer(key.payer);
                OfferedKey {
                    id: format!("{scope}:{provider}"),
                    scope: scope.to_owned(),
                    label: provider.to_owned(),
                    connection_id: None,
                    key,
                }
            })
            .into_iter()
            .collect()
    }
}

/// A profile secret's value, when it is the caller's own.
///
/// Private is the only sharing mode a profile writes. A tenant or shared
/// value under the same reference is somebody else's key -- the one a
/// deployment used to seed from its environment, still sitting in an existing
/// database -- and never stands in for the caller's.
pub fn own_value(sharing: SharingMode, value: &[u8]) -> Option<String> {
    if sharing != SharingMode::Private {
        return None;
    }
    let value = std::str::from_utf8(value).ok()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Credstore, asked as the caller.
pub struct CredstoreProfile(pub Arc<dyn CredStoreClientV1>);

#[async_trait]
impl ProfileKeys for CredstoreProfile {
    async fn own_key(
        &self,
        ctx: &SecurityContext,
        secret_ref: &str,
    ) -> anyhow::Result<Option<String>> {
        let key =
            SecretRef::new(secret_ref).map_err(|e| anyhow::anyhow!("bad secret reference: {e}"))?;
        let secret = self
            .0
            .get(ctx, &key)
            .await
            .map_err(|e| anyhow::anyhow!("credstore: {e}"))?;
        Ok(secret.and_then(|s| own_value(s.sharing, s.value.as_bytes())))
    }
}

/// The core's AI connections, through the connector-driver port's
/// [`ModelKeys`], resolved from the ClientHub when used: an assembly without
/// studio-connector simply has no connection keys.
#[derive(Clone)]
pub struct Connectors(Arc<toolkit::client_hub::ClientHub>);

impl Connectors {
    pub fn new(hub: Arc<toolkit::client_hub::ClientHub>) -> Self {
        Self(hub)
    }

    /// The keys studio-connector published, or `None` before it has.
    pub fn get(&self) -> Option<Arc<dyn ModelKeys>> {
        self.0.get::<dyn ModelKeys>().ok()
    }
}

/// The connector gear, resolved from the ClientHub when used: an assembly
/// without it simply has no connection keys.
pub struct ConnectorKeys {
    pub connectors: Connectors,
    /// [`platform_providers`] of this installation.
    pub platform_providers: Vec<String>,
}

impl ConnectorKeys {
    fn platform_providers(&self) -> Vec<&str> {
        self.platform_providers.iter().map(String::as_str).collect()
    }
}

#[async_trait]
impl ConnectionKeys for ConnectorKeys {
    async fn connection_key(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        provider: &str,
    ) -> Option<ProviderKey> {
        let accepts = |connection: &str, options: &BTreeMap<String, String>| {
            gateway::accepts(provider, connection, options)
        };
        let platform = self.platform_providers();
        let wanted = ModelKeyQuery {
            accepts: &accepts,
            platform_providers: &platform,
        };
        let key = self
            .connectors
            .get()?
            .model_key_for(ctx, workspace, &wanted)
            .await?;
        Some(key_of(key))
    }

    async fn connection_keys(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        provider: &str,
    ) -> Vec<OfferedKey> {
        let accepts = |connection: &str, options: &BTreeMap<String, String>| {
            gateway::accepts(provider, connection, options)
        };
        let platform = self.platform_providers();
        let wanted = ModelKeyQuery {
            accepts: &accepts,
            platform_providers: &platform,
        };
        let Some(connectors) = self.connectors.get() else {
            return Vec::new();
        };
        connectors
            .model_keys_for(ctx, workspace, &wanted)
            .await
            .into_iter()
            .map(offered_of)
            .collect()
    }
}

/// A connection's key as a person picks it: named by its connection's id,
/// with that connection's scope and label.
pub fn offered_of(key: ModelKey) -> OfferedKey {
    let (id, scope, label) = (key.connection_id, key.scope.clone(), key.label.clone());
    OfferedKey {
        id: id.to_string(),
        scope,
        label,
        connection_id: Some(id),
        key: key_of(key),
    }
}

/// The scope and label a profile key is shown with.
pub const PROFILE_SCOPE: &str = "profile";

/// A connection's key as a call goes out on it: to the provider's own
/// address, or, from a model gateway, along the gateway's route; with the
/// model the connection names, if it names one (a gateway connection's
/// [`OPTION_MODEL`]).
pub fn key_of(key: ModelKey) -> ProviderKey {
    let route = (key.provider == gateway::PROVIDER)
        .then(|| gateway::route(&key.base_url, &key.options))
        .flatten();
    let model = key
        .options
        .get(OPTION_MODEL)
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty());
    ProviderKey {
        value: key.token,
        payer: payer_of_scope(&key.scope),
        route,
        model,
    }
}

/// Who pays for a key read from a connection of `scope`. A scope this gear
/// does not know is somebody's shared connection, not a person's own: it is
/// counted as the organization's rather than left out of its total.
pub fn payer_of_scope(scope: &str) -> Payer {
    match scope {
        "personal" => Payer::Personal,
        "workspace" => Payer::Workspace,
        _ => Payer::Organization,
    }
}

/// The resolution order above, behind [`KeySource`].
pub struct PeopleKeys {
    /// `None` without a credstore: no profile to read.
    pub profile: Option<Arc<dyn ProfileKeys>>,
    pub connections: Arc<dyn ConnectionKeys>,
}

#[async_trait]
impl KeySource for PeopleKeys {
    async fn key_for(
        &self,
        ctx: &SecurityContext,
        provider: &ProviderConfig,
        workspace: Option<Uuid>,
    ) -> anyhow::Result<Option<ProviderKey>> {
        if let Some(profile) = &self.profile {
            match profile.own_key(ctx, &provider.secret_ref).await {
                Ok(Some(key)) => {
                    return Ok(Some(ProviderKey::direct(key, Payer::Personal)));
                }
                Ok(None) => {}
                // A profile that cannot be read is no reason to refuse a key
                // a connection can give.
                Err(error) => tracing::warn!(
                    provider = %provider.name,
                    %error,
                    "studio-llm-proxy: the caller's profile key could not be read"
                ),
            }
        }
        Ok(self
            .connections
            .connection_key(ctx, workspace, &provider.name)
            .await)
    }

    async fn keys_for(
        &self,
        ctx: &SecurityContext,
        provider: &ProviderConfig,
        workspace: Option<Uuid>,
    ) -> anyhow::Result<Vec<OfferedKey>> {
        let mut out = Vec::new();
        if let Some(profile) = &self.profile {
            match profile.own_key(ctx, &provider.secret_ref).await {
                Ok(Some(key)) => out.push(OfferedKey {
                    id: profile_key_id(&provider.name),
                    scope: PROFILE_SCOPE.to_owned(),
                    // Where it is kept: the profile secret's reference.
                    label: provider.secret_ref.clone(),
                    connection_id: None,
                    key: ProviderKey::direct(key, Payer::Personal),
                }),
                Ok(None) => {}
                Err(error) => tracing::warn!(
                    provider = %provider.name,
                    %error,
                    "studio-llm-proxy: the caller's profile key could not be read"
                ),
            }
        }
        out.extend(
            self.connections
                .connection_keys(ctx, workspace, &provider.name)
                .await,
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::providers::default_providers;

    fn person() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0x7A5))
            .subject_type("user")
            .subject_tenant_id(Uuid::from_u128(1))
            .build()
            .expect("security context")
    }

    /// Only the caller's own (private) value is a profile key.
    #[test]
    fn a_shared_credstore_value_is_not_a_profile_key() {
        for (sharing, value, expected) in [
            (SharingMode::Private, "sk-mine", Some("sk-mine")),
            (SharingMode::Private, "  sk-mine \n", Some("sk-mine")),
            (SharingMode::Private, "   ", None),
            (SharingMode::Tenant, "gsk-seeded-from-env", None),
            (SharingMode::Shared, "gsk-seeded-from-env", None),
        ] {
            assert_eq!(
                own_value(sharing, value.as_bytes()).as_deref(),
                expected,
                "{sharing:?} {value:?}"
            );
        }
        assert_eq!(own_value(SharingMode::Private, &[0xff, 0xfe]), None);
    }

    enum Profile {
        Key(&'static str),
        None,
        Broken,
    }

    #[async_trait]
    impl ProfileKeys for Profile {
        async fn own_key(&self, _: &SecurityContext, _: &str) -> anyhow::Result<Option<String>> {
            match self {
                Profile::Key(k) => Ok(Some((*k).to_owned())),
                Profile::None => Ok(None),
                Profile::Broken => anyhow::bail!("credstore is down"),
            }
        }
    }

    /// Connection keys by (workspace named, provider).
    struct Connections(HashMap<(Option<Uuid>, &'static str), &'static str>);

    #[async_trait]
    impl ConnectionKeys for Connections {
        async fn connection_key(
            &self,
            _: &SecurityContext,
            workspace: Option<Uuid>,
            provider: &str,
        ) -> Option<ProviderKey> {
            self.0
                .iter()
                .find(|((w, p), _)| *w == workspace && *p == provider)
                .map(|(_, k)| ProviderKey::direct((*k).to_owned(), Payer::Workspace))
        }
    }

    fn model_key(provider: &str, scope: &str, options: &[(&str, &str)]) -> ModelKey {
        ModelKey {
            token: "sk-tf".into(),
            scope: scope.into(),
            connection_id: Uuid::from_u128(0xC0),
            label: "tf".into(),
            provider: provider.into(),
            base_url: "https://tf.example.com/v1".into(),
            options: options
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    /// A gateway connection's key carries the gateway's route; a provider's
    /// own connection's goes to the provider. Whose money is the scope's.
    #[test]
    fn a_gateway_key_carries_its_route() {
        let direct = key_of(model_key("anthropic", "personal", &[]));
        assert_eq!(direct, ProviderKey::direct("sk-tf".into(), Payer::Personal));

        let tf = key_of(model_key(
            gateway::PROVIDER,
            "organization",
            &[
                (gateway::OPTION_FLAVOUR, "anthropic"),
                (gateway::OPTION_MODELS, "claude-a"),
            ],
        ));
        assert_eq!(tf.payer, Payer::Organization);
        let route = tf.route.expect("a gateway's route");
        assert_eq!(route.base_url, "https://tf.example.com");
        assert_eq!(route.models, ["claude-a"]);
    }

    /// A connection of an installation's gateway goes to the proxy's
    /// provider of that id as a profile key does -- no route of its own --
    /// and carries the model the connection names, trimmed; a blank one is
    /// none.
    #[test]
    fn a_gateway_connections_key_carries_its_model() {
        let named = key_of(model_key(
            "token-factory",
            "organization",
            &[(OPTION_MODEL, " deepseek-v4.1-flash-1017 ")],
        ));
        assert_eq!(named.route, None);
        assert_eq!(named.payer, Payer::Organization);
        assert_eq!(named.model.as_deref(), Some("deepseek-v4.1-flash-1017"));

        let blank = key_of(model_key(
            "token-factory",
            "personal",
            &[(OPTION_MODEL, " ")],
        ));
        assert_eq!(blank, ProviderKey::direct("sk-tf".into(), Payer::Personal));
    }

    /// A gateway's connection answers for the proxy's provider of its id
    /// only, and the platform's one answers for every organization -- each
    /// configured gateway's, in configuration order, after a model gateway's.
    #[test]
    fn a_gateway_connection_answers_for_its_own_provider() {
        let none = BTreeMap::new();
        assert!(gateway::accepts("token-factory", "token-factory", &none));
        assert!(!gateway::accepts("openai", "token-factory", &none));
        assert!(!gateway::accepts("anthropic", "token-factory", &none));
        let gateways = crate::gateways::parse(
            r#"[{"id": "token-factory", "baseUrl": "https://tf.example.com/v1"},
                {"id": "acme-llm", "baseUrl": "https://llm.acme.example/v1"}]"#,
        );
        assert_eq!(
            platform_providers(&gateways),
            [gateway::PROVIDER, "token-factory", "acme-llm"]
        );
        assert_eq!(platform_providers(&[]), [gateway::PROVIDER]);
    }

    /// Every key is offered in resolution order: the profile key first, then
    /// the connections in theirs. A connection is named by its id, with its
    /// scope and label; the platform's gateway keeps the `platform` scope.
    #[tokio::test]
    async fn the_keys_offered_are_in_resolution_order() {
        struct Several;
        #[async_trait]
        impl ConnectionKeys for Several {
            async fn connection_key(
                &self,
                _: &SecurityContext,
                _: Option<Uuid>,
                _: &str,
            ) -> Option<ProviderKey> {
                None
            }
            async fn connection_keys(
                &self,
                _: &SecurityContext,
                _: Option<Uuid>,
                _: &str,
            ) -> Vec<OfferedKey> {
                ["personal", "organization", "platform"]
                    .iter()
                    .enumerate()
                    .map(|(i, scope)| {
                        offered_of(ModelKey {
                            connection_id: Uuid::from_u128(i as u128 + 1),
                            label: format!("{scope} key"),
                            ..model_key("anthropic", scope, &[])
                        })
                    })
                    .collect()
            }
        }
        let anthropic = &default_providers()[0];
        let keys = PeopleKeys {
            profile: Some(Arc::new(Profile::Key("sk-own"))),
            connections: Arc::new(Several),
        };
        let offered = keys.keys_for(&person(), anthropic, None).await.unwrap();
        let seen: Vec<(&str, &str, &str)> = offered
            .iter()
            .map(|k| (k.id.as_str(), k.scope.as_str(), k.label.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("profile:anthropic", "profile", "anthropic-key"),
                (
                    "00000000-0000-0000-0000-000000000001",
                    "personal",
                    "personal key"
                ),
                (
                    "00000000-0000-0000-0000-000000000002",
                    "organization",
                    "organization key"
                ),
                (
                    "00000000-0000-0000-0000-000000000003",
                    "platform",
                    "platform key"
                ),
            ]
        );
        assert_eq!(offered[0].key.value, "sk-own");
        assert_eq!(offered[0].connection_id, None);
        assert_eq!(offered[1].connection_id, Some(Uuid::from_u128(1)));
        assert_eq!(offered[1].key.payer, Payer::Personal);
        assert_eq!(offered[3].key.payer, Payer::Organization);
    }

    /// The profile key wins; a connection answers only when there is none (or
    /// it cannot be read); with neither there is no key.
    #[tokio::test]
    async fn the_profile_key_wins_then_the_connections_answer() {
        let ws = Uuid::from_u128(0xD2);
        let anthropic = &default_providers()[0];
        assert_eq!(anthropic.name, "anthropic");
        let connected = || Connections(HashMap::from([((Some(ws), "anthropic"), "sk-conn")]));
        for (profile, connections, workspace, expected) in [
            (
                Profile::Key("sk-own"),
                connected(),
                Some(ws),
                Some("sk-own"),
            ),
            (Profile::None, connected(), Some(ws), Some("sk-conn")),
            (Profile::Broken, connected(), Some(ws), Some("sk-conn")),
            (Profile::None, connected(), None, None),
            (Profile::None, Connections(HashMap::new()), Some(ws), None),
        ] {
            let keys = PeopleKeys {
                profile: Some(Arc::new(profile)),
                connections: Arc::new(connections),
            };
            assert_eq!(
                keys.key_for(&person(), anthropic, workspace)
                    .await
                    .unwrap()
                    .map(|k| k.value)
                    .as_deref(),
                expected
            );
        }
        // No credstore at all: the connections are still asked.
        let keys = PeopleKeys {
            profile: None,
            connections: Arc::new(connected()),
        };
        assert_eq!(
            keys.key_for(&person(), anthropic, Some(ws))
                .await
                .unwrap()
                .map(|k| k.value)
                .as_deref(),
            Some("sk-conn")
        );
    }
}
