//! Model-provider drivers: Anthropic, OpenAI, a model gateway and the
//! installation's own OpenAI-compatible gateways, the assistant kit's
//! contribution to studio-connector's connector-driver port (ADR-0079): the
//! core stores the connections and their keys and does the test; these say
//! what such a key is and how it is tested.
//!
//! These connections are what the IDE agents authenticate with — an Anthropic
//! key is what makes `@theia/ai-claude-code` work inside a session, an OpenAI
//! key does the same for `@theia/ai-codex`. A connection is where such a key
//! is stored (in credstore, under the connection's reference) with
//! provenance, a label and a scope attached, which is the shape a workspace
//! owner can actually manage.
//!
//! These drivers do not call the provider themselves. `studio-llm-proxy` is
//! Studio's one way out to a model provider (ADR-0039); a driver asks it,
//! through its port, with the key being tested. What stays here is what a
//! connection knows: the provider's name, the hosts a key may be sent to, and
//! how its stored address maps onto the proxy's.
//!
//! Neither provider exposes an account endpoint, so `test()` lists models
//! instead: it proves the key is accepted and says what it can reach, which is
//! the useful half of "whose key is this?".

use std::sync::Arc;

use async_trait::async_trait;

use std::collections::BTreeMap;

use super::gateway::{self, Flavour, proxy_base};
use super::gateways::OpenAiGateway;
use super::port::{ModelInfo, ModelProviders};
use super::providers::OPTION_MODEL;
use studio_kit_ports::connectors::{
    ConnectionAuth, ConnectorCategory, DriverCheck, DriverIdentity, DriverSlot, FieldKind,
    FormField, HostRule, ProviderDriver,
};

/// The drivers' instance ids under studio-connector's plugin contract.
pub const ANTHROPIC_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.anthropic_connector.v1";
pub const OPENAI_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.openai_connector.v1";
pub const LLM_GATEWAY_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.llm_gateway_connector.v1";
/// Every one of the installation's gateways ([`OpenAiGatewayDriver`]), one
/// driver each, under one instance.
pub const OPENAI_GATEWAY_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.openai_gateway_connector.v1";

inventory::submit! { DriverSlot { instance_id: ANTHROPIC_INSTANCE_ID, source_host: false } }
inventory::submit! { DriverSlot { instance_id: OPENAI_INSTANCE_ID, source_host: false } }
inventory::submit! { DriverSlot { instance_id: LLM_GATEWAY_INSTANCE_ID, source_host: false } }
inventory::submit! { DriverSlot { instance_id: OPENAI_GATEWAY_INSTANCE_ID, source_host: false } }

/// How a driver reaches the provider layer: resolved on use, so a plugin does
/// not depend on the order gears start in, and a deployment without the proxy
/// says so when a key is tested rather than failing its boot.
pub type ProviderLink = Arc<dyn Fn() -> anyhow::Result<Arc<dyn ModelProviders>> + Send + Sync>;

/// The link through a gear's ClientHub.
pub fn hub_link(hub: Arc<toolkit::client_hub::ClientHub>) -> ProviderLink {
    Arc::new(move || {
        hub.get::<dyn ModelProviders>().map_err(|_| {
            anyhow::anyhow!("studio-llm-proxy is not running: model provider keys cannot be tested")
        })
    })
}

/// Turn a model listing into an identity line: how many models the key can
/// see, and one concrete name so it is obvious which tier the key is on.
fn identity_from_models(list: Vec<ModelInfo>, provider: &str) -> DriverIdentity {
    let n = list.len();
    let first = list
        .into_iter()
        .next()
        .map(|m| m.display_name.unwrap_or(m.id));
    DriverIdentity {
        avatar_url: None,
        checks: Vec::new(),
        account: format!("{provider} key accepted"),
        display_name: match first {
            Some(name) => Some(format!("{n} models · e.g. {name}")),
            None => Some(format!("{n} models")),
        },
    }
}

async fn test_key(
    link: &ProviderLink,
    provider: &str,
    display: &str,
    base_url: String,
    key: &str,
) -> anyhow::Result<DriverIdentity> {
    // The provider layer's error already names the provider and its status.
    let models = link()?.list_models(provider, Some(&base_url), key).await?;
    Ok(identity_from_models(models, display))
}

/* ── Anthropic ── */

pub struct AnthropicDriver {
    providers: ProviderLink,
}

impl AnthropicDriver {
    pub fn new(providers: ProviderLink) -> Self {
        Self { providers }
    }
}

#[async_trait]
impl ProviderDriver for AnthropicDriver {
    fn provider(&self) -> &'static str {
        "anthropic"
    }

    fn display_name(&self) -> &'static str {
        "Anthropic"
    }

    fn default_base_url(&self) -> &'static str {
        "https://api.anthropic.com"
    }

    /// Anthropic has no self-hosted form, so an address anywhere else is a
    /// typo — or somebody pointing a stored API key at a host of their own.
    fn base_url_rule(&self) -> HostRule {
        HostRule::OneOf(&["anthropic.com"])
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Ai
    }

    fn credential_hint(&self) -> &'static str {
        "sk-ant-…"
    }

    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        test_key(
            &self.providers,
            self.provider(),
            self.display_name(),
            proxy_base(auth.root(), false),
            &auth.token,
        )
        .await
    }
}

/* ── OpenAI ── */

/// The model asked for on a connection that names none.
fn default_openai_model() -> String {
    super::providers::default_providers()
        .into_iter()
        .find(|p| p.name == "openai")
        .and_then(|p| p.chat_model)
        .unwrap_or_default()
}

pub struct OpenAiDriver {
    providers: ProviderLink,
}

impl OpenAiDriver {
    pub fn new(providers: ProviderLink) -> Self {
        Self { providers }
    }
}

#[async_trait]
impl ProviderDriver for OpenAiDriver {
    fn provider(&self) -> &'static str {
        "openai"
    }

    fn display_name(&self) -> &'static str {
        "OpenAI"
    }

    fn default_base_url(&self) -> &'static str {
        "https://api.openai.com"
    }

    /// As for Anthropic: one set of endpoints, and a key must not be sent
    /// anywhere else.
    fn base_url_rule(&self) -> HostRule {
        HostRule::OneOf(&["openai.com"])
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Ai
    }

    fn credential_hint(&self) -> &'static str {
        "sk-…"
    }

    fn check_options(
        &self,
        _base_url: &str,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        model_options(self.display_name(), options)
    }

    /// The address and the key, then the model it runs on.
    fn form_fields(&self) -> Vec<FormField> {
        vec![
            FormField::base_url(self.default_base_url()),
            FormField::token(self.credential_label(), self.credential_hint(), true),
            FormField::option(OPTION_MODEL, "Model", FieldKind::Text)
                .placeholder(&default_openai_model())
                .hint(
                    "The model the assistant and Studio's own questions ask for on this key; \
                     empty is the installation's.",
                ),
        ]
    }

    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        self.test_with_options(auth, &BTreeMap::new()).await
    }

    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        let options = model_options(self.display_name(), options)?;
        let base_url = proxy_base(auth.root(), true);
        let listed = (self.providers)()?
            .list_models(self.provider(), Some(&base_url), &auth.token)
            .await?;
        Ok(listed_identity(
            self.display_name(),
            listed,
            options.get(OPTION_MODEL).map(String::as_str),
        ))
    }
}

/* ── A model gateway ── */

/// An installation's model gateway ([`super::gateway`]): one driver for both
/// API flavours, chosen on the connection, rather than a pair -- the operator
/// connects one gateway once, and what it speaks is a property of it, not a
/// second provider in the picker.
///
/// Its addresses are the installation's ([`gateway::HOSTS_ENV`]), never a
/// member's: a gateway is pinned to them as Anthropic's driver is pinned to
/// `anthropic.com`, so a stored key is never sent to a host of somebody's
/// choosing. Without any host the plugin registers no driver.
pub struct LlmGatewayDriver {
    providers: ProviderLink,
    hosts: &'static [&'static str],
    default_base_url: &'static str,
    display_name: &'static str,
}

impl LlmGatewayDriver {
    /// The driver for `hosts` (bare host names, [`gateway::hosts`]), shown as
    /// `label`; `None` when there is no host. The strings live as long as the
    /// process: a driver is made once, at boot.
    pub fn new(providers: ProviderLink, hosts: Vec<String>, label: &str) -> Option<Self> {
        let first = hosts.first()?.clone();
        let hosts: Vec<&'static str> = hosts
            .into_iter()
            .map(|h| &*Box::leak(h.into_boxed_str()))
            .collect();
        Some(Self {
            providers,
            hosts: Box::leak(hosts.into_boxed_slice()),
            default_base_url: Box::leak(format!("https://{first}").into_boxed_str()),
            display_name: Box::leak(label.to_owned().into_boxed_str()),
        })
    }

    /// The models the gateway lists for `key` in `flavour`, as a key test
    /// reports them.
    async fn listed(
        &self,
        auth: &ConnectionAuth,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<(Flavour, Vec<ModelInfo>)> {
        let flavour = gateway::flavour_of(options).ok_or_else(|| {
            anyhow::anyhow!(
                "say which API the gateway speaks: `{}` is anthropic or openai",
                gateway::OPTION_FLAVOUR
            )
        })?;
        let route = gateway::route(auth.root(), options)
            .ok_or_else(|| anyhow::anyhow!("the gateway's flavour cannot be read"))?;
        let models = (self.providers)()?
            .list_models_at(
                flavour.provider(),
                Some(&route.base_url),
                &auth.token,
                Some(&route.key_header),
            )
            .await
            .map_err(|e| anyhow::anyhow!("{}: {e:#}", self.display_name))?;
        Ok((flavour, models))
    }
}

/// What a gateway key test says: the models the allow-list lets through out
/// of what the gateway lists, and every allowed model it does not list.
fn gateway_identity(
    display: &str,
    flavour: Flavour,
    listed: Vec<ModelInfo>,
    allowed: &[String],
) -> anyhow::Result<DriverIdentity> {
    let offered: Vec<ModelInfo> = listed
        .iter()
        .filter(|m| allowed.is_empty() || allowed.contains(&m.id))
        .cloned()
        .collect();
    if offered.is_empty() && !allowed.is_empty() {
        anyhow::bail!(
            "{display} lists none of the allowed models ({}); it lists {}",
            allowed.join(", "),
            listed
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let mut identity = identity_from_models(offered, display);
    identity.account = format!("{display} key accepted ({} API)", flavour.provider());
    identity.checks = allowed
        .iter()
        .map(|model| {
            let ok = listed.iter().any(|m| &m.id == model);
            DriverCheck {
                name: model.clone(),
                ok,
                detail: if ok {
                    "listed by the gateway".to_owned()
                } else {
                    "allowed, but the gateway does not list it".to_owned()
                },
            }
        })
        .collect();
    Ok(identity)
}

#[async_trait]
impl ProviderDriver for LlmGatewayDriver {
    fn provider(&self) -> &'static str {
        gateway::PROVIDER
    }

    fn display_name(&self) -> &'static str {
        self.display_name
    }

    fn default_base_url(&self) -> &'static str {
        self.default_base_url
    }

    /// The installation's gateway hosts and nothing else.
    fn base_url_rule(&self) -> HostRule {
        HostRule::OneOf(self.hosts)
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Ai
    }

    fn check_options(
        &self,
        _base_url: &str,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        gateway::check_options(options)
    }

    /// The address and the key, then what the gateway speaks, how it takes
    /// its key and which models it may be asked for.
    fn form_fields(&self) -> Vec<FormField> {
        vec![
            FormField::base_url(self.default_base_url),
            FormField::token(self.credential_label(), self.credential_hint(), true),
            FormField::option(gateway::OPTION_FLAVOUR, "API", FieldKind::Select)
                .required()
                .choices(&[
                    ("anthropic", "Anthropic Messages (Claude Code)"),
                    ("openai", "OpenAI (Codex, the IDE chat)"),
                ])
                .hint("Which API the gateway speaks at this address."),
            FormField::option(gateway::OPTION_MODELS, "Allowed models", FieldKind::Text)
                .placeholder("all the gateway lists")
                .hint("Comma-separated model names; a call for any other is refused."),
            FormField::option(gateway::OPTION_AUTH_HEADER, "Key header", FieldKind::Select)
                .choices(&[
                    ("", "The API's own"),
                    ("bearer", "Authorization: Bearer"),
                    ("x-api-key", "x-api-key"),
                ]),
        ]
    }

    /// A test without options (the form's "Test connection" before saving)
    /// does not know the flavour: Anthropic's API is asked first, then
    /// OpenAI's, and the first that answers says which.
    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        let mut first_error = None;
        for flavour in ["anthropic", "openai"] {
            let options =
                BTreeMap::from([(gateway::OPTION_FLAVOUR.to_owned(), flavour.to_owned())]);
            match self.test_with_options(auth, &options).await {
                Ok(identity) => return Ok(identity),
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        Err(first_error.unwrap_or_else(|| anyhow::anyhow!("the gateway was not asked")))
    }

    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        let (flavour, listed) = self.listed(auth, options).await?;
        gateway_identity(
            self.display_name,
            flavour,
            listed,
            &gateway::models_of(options),
        )
    }
}

/* ── An installation's OpenAI-compatible gateway ── */

/// One of the installation's gateways ([`super::gateways`]) as an AI
/// connection: provider `<id>`, the same as the proxy's provider for it, so
/// a key stored here is used exactly as a member's profile key for it is --
/// same upstream, same certificate rule, OpenAI's chat completions on the
/// configured model, or the one the connection names ([`OPTION_MODEL`]).
///
/// Unlike [`LlmGatewayDriver`] it says nothing about flavour, key header or
/// allow-list: those are the installation's, set once with the address.
/// Pinned to the configured address's host, as Anthropic's driver is to
/// `anthropic.com`, so a stored key is never sent to a host of somebody's
/// choosing. One driver per configured gateway, all registered by the one
/// plugin gear (`openai-gateway-connector-plugin`).
pub struct OpenAiGatewayDriver {
    providers: ProviderLink,
    provider: &'static str,
    display_name: &'static str,
    hosts: &'static [&'static str],
    default_base_url: &'static str,
    /// The gateway's configured model, shown as what an empty model field
    /// means.
    default_model: Option<&'static str>,
}

impl OpenAiGatewayDriver {
    /// The driver for `gateway`, or `None` when its address names no host.
    /// Made once, at boot: the strings live as long as the process.
    pub fn new(providers: ProviderLink, gateway: &OpenAiGateway) -> Option<Self> {
        let host = gateway.host()?;
        let leak = |s: &str| -> &'static str { Box::leak(s.to_owned().into_boxed_str()) };
        let host = leak(&host);
        Some(Self {
            providers,
            provider: leak(&gateway.id),
            display_name: leak(gateway.label()),
            hosts: Box::leak(vec![host].into_boxed_slice()),
            default_base_url: leak(gateway.base_url.trim().trim_end_matches('/')),
            default_model: gateway.model().map(leak),
        })
    }

    /// The models the gateway lists for `key`, asked through the proxy's own
    /// provider of this id: its configured address, and its certificate
    /// exception when the installation turns that on -- where every call on
    /// this connection's key goes, whatever address it was saved with (its
    /// host is the configured one anyway).
    async fn listed(&self, key: &str) -> anyhow::Result<Vec<ModelInfo>> {
        (self.providers)()?
            .list_models(self.provider, None, key)
            .await
            .map_err(|e| anyhow::anyhow!("{}: {e:#}", self.display_name))
    }
}

/// An OpenAI or a gateway connection's options as they are stored: at most a model,
/// trimmed; an empty one is no option at all.
pub fn model_options(
    display: &str,
    options: &BTreeMap<String, String>,
) -> anyhow::Result<BTreeMap<String, String>> {
    if let Some(other) = options.keys().find(|k| k.as_str() != OPTION_MODEL) {
        anyhow::bail!("a {display} connection takes no option `{other}`");
    }
    Ok(options
        .get(OPTION_MODEL)
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
        .map(|m| BTreeMap::from([(OPTION_MODEL.to_owned(), m.to_owned())]))
        .unwrap_or_default())
}

/// What such a connection's key test says: the models listed, and whether the
/// model the connection names is among them.
fn listed_identity(display: &str, listed: Vec<ModelInfo>, model: Option<&str>) -> DriverIdentity {
    let checks: Vec<DriverCheck> = model
        .map(|model| {
            let ok = listed.iter().any(|m| m.id == model);
            DriverCheck {
                name: model.to_owned(),
                ok,
                detail: if ok {
                    format!("listed by {display}")
                } else {
                    format!("named on the connection, but {display} does not list it")
                },
            }
        })
        .into_iter()
        .collect();
    let mut identity = identity_from_models(listed, display);
    identity.checks = checks;
    identity
}

#[async_trait]
impl ProviderDriver for OpenAiGatewayDriver {
    fn provider(&self) -> &'static str {
        self.provider
    }

    fn display_name(&self) -> &'static str {
        self.display_name
    }

    fn default_base_url(&self) -> &'static str {
        self.default_base_url
    }

    /// The configured gateway's host and nothing else.
    fn base_url_rule(&self) -> HostRule {
        HostRule::OneOf(self.hosts)
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Ai
    }

    fn check_options(
        &self,
        _base_url: &str,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        model_options(self.display_name, options)
    }

    /// The address and the key, then the model it runs on.
    fn form_fields(&self) -> Vec<FormField> {
        vec![
            FormField::base_url(self.default_base_url),
            FormField::token(self.credential_label(), self.credential_hint(), true),
            FormField::option(OPTION_MODEL, "Model", FieldKind::Text)
                .placeholder(self.default_model.unwrap_or("the installation's model"))
                .hint(
                    "The model the assistant and the organization's pipeline ask for on this \
                     key; empty is the installation's.",
                ),
        ]
    }

    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        Ok(listed_identity(
            self.display_name,
            self.listed(&auth.token).await?,
            None,
        ))
    }

    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        let options = model_options(self.display_name, options)?;
        Ok(listed_identity(
            self.display_name,
            self.listed(&auth.token).await?,
            options.get(OPTION_MODEL).map(String::as_str),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// The provider layer as a driver sees it: records what it was asked.
    #[derive(Default)]
    struct Recorded(Mutex<Vec<(String, Option<String>, String)>>);

    #[async_trait]
    impl ModelProviders for Recorded {
        async fn list_models(
            &self,
            provider: &str,
            base_url: Option<&str>,
            key: &str,
        ) -> anyhow::Result<Vec<ModelInfo>> {
            self.0.lock().unwrap().push((
                provider.to_owned(),
                base_url.map(str::to_owned),
                key.to_owned(),
            ));
            if key == "sk-bad" {
                anyhow::bail!("{provider} 401 Unauthorized: invalid key");
            }
            Ok(vec![ModelInfo {
                id: "m-1".into(),
                display_name: Some("Model One".into()),
            }])
        }
    }

    fn link(to: Arc<Recorded>) -> ProviderLink {
        Arc::new(move || Ok(to.clone() as Arc<dyn ModelProviders>))
    }

    fn auth(base_url: &str, token: &str) -> ConnectionAuth {
        ConnectionAuth {
            base_url: base_url.into(),
            token: token.into(),
        }
    }

    /// A key test goes out through the proxy's provider layer, with the
    /// connection's own key, at the connection's address in the proxy's form.
    #[tokio::test]
    async fn a_key_is_tested_through_the_one_way_out() {
        let seen = Arc::new(Recorded::default());
        let anthropic = AnthropicDriver::new(link(seen.clone()));
        let openai = OpenAiDriver::new(link(seen.clone()));

        let who = anthropic
            .test(&auth("https://api.anthropic.com/v1/", "sk-ant"))
            .await
            .unwrap();
        assert_eq!(who.account, "Anthropic key accepted");
        assert_eq!(
            who.display_name.as_deref(),
            Some("1 models · e.g. Model One")
        );
        openai
            .test(&auth("https://api.openai.com", "sk-oai"))
            .await
            .unwrap();

        let error = openai
            .test(&auth("https://api.openai.com/v1", "sk-bad"))
            .await
            .expect_err("a refused key fails the test");
        assert!(error.to_string().starts_with("openai 401"), "{error}");

        assert_eq!(
            seen.0.lock().unwrap().as_slice(),
            [
                (
                    "anthropic".to_owned(),
                    Some("https://api.anthropic.com".to_owned()),
                    "sk-ant".to_owned()
                ),
                (
                    "openai".to_owned(),
                    Some("https://api.openai.com/v1".to_owned()),
                    "sk-oai".to_owned()
                ),
                (
                    "openai".to_owned(),
                    Some("https://api.openai.com/v1".to_owned()),
                    "sk-bad".to_owned()
                ),
            ]
        );
    }

    /// Model providers have one set of endpoints. An address anywhere else is
    /// a stored API key pointed somewhere it was not issued for: each driver
    /// pins its own hosts (studio-connector's guard holds an address to the
    /// rule), and its own default is one of them.
    #[test]
    fn a_model_provider_is_pinned_to_its_own_hosts() {
        let none: ProviderLink = Arc::new(|| anyhow::bail!("not in this test"));
        let anthropic = AnthropicDriver::new(none.clone());
        let openai = OpenAiDriver::new(none);
        assert_eq!(
            anthropic.base_url_rule(),
            HostRule::OneOf(&["anthropic.com"])
        );
        assert!(anthropic.default_base_url().ends_with("anthropic.com"));
        let HostRule::OneOf(hosts) = openai.base_url_rule() else {
            panic!("OpenAI is not pinned to its hosts");
        };
        assert!(
            hosts.iter().any(|h| openai.default_base_url().contains(h)),
            "{hosts:?}"
        );
    }

    /// The form a key is pasted into: the address, then the key, as every
    /// pasted provider's; anyone may hold one.
    #[test]
    fn a_key_form_is_the_default_one() {
        let none: ProviderLink = Arc::new(|| anyhow::bail!("not in this test"));
        let driver = AnthropicDriver::new(none);
        let fields = driver.form_fields();
        assert_eq!(
            fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            [FormField::BASE_URL, FormField::TOKEN]
        );
        assert_eq!(fields[0].placeholder, "https://api.anthropic.com");
        assert!(!fields[0].required);
        assert_eq!(fields[1].kind, FieldKind::Secret);
        assert_eq!(fields[1].label, "API Key");
        assert_eq!(fields[1].placeholder, "sk-ant-…");
        assert!(fields[1].required);
    }

    /// The core looks for these drivers only because their slots say so.
    #[test]
    fn both_drivers_are_in_the_port() {
        let slots = studio_kit_ports::connectors::slots();
        assert!(slots.contains(&ANTHROPIC_INSTANCE_ID), "{slots:?}");
        assert!(slots.contains(&OPENAI_INSTANCE_ID), "{slots:?}");
    }

    const TF_STAGING: &str = "https://203.0.113.47/v1";

    /// A gateway as an installation configures it: the staging Token Factory
    /// Glasshouse's test stand runs on.
    fn gateway() -> OpenAiGateway {
        super::super::gateways::parse(&format!(
            r#"[{{"id": "token-factory", "displayName": "Token Factory",
                 "baseUrl": "{TF_STAGING}", "model": "deepseek-v4.1-flash-1017"}}]"#
        ))
        .pop()
        .expect("a valid gateway")
    }

    fn gateway_driver(link: ProviderLink) -> OpenAiGatewayDriver {
        OpenAiGatewayDriver::new(link, &gateway()).expect("an address with a host")
    }

    /// A gateway is an AI provider of the proxy's provider's name -- its id
    /// -- shown by its configured name, its address the configured one, and
    /// its slot is in the port.
    #[test]
    fn a_gateway_is_an_ai_driver_of_the_proxys_provider() {
        let none: ProviderLink = Arc::new(|| anyhow::bail!("not in this test"));
        let driver = gateway_driver(none.clone());
        assert_eq!(driver.provider(), "token-factory");
        assert_eq!(driver.display_name(), "Token Factory");
        assert_eq!(driver.category(), ConnectorCategory::Ai);
        assert_eq!(driver.default_base_url(), TF_STAGING);
        let slots = studio_kit_ports::connectors::slots();
        assert!(slots.contains(&OPENAI_GATEWAY_INSTANCE_ID), "{slots:?}");
    }

    /// A gateway connection points at the configured host and nowhere else: a
    /// stored key is never sent to a host of somebody's choosing.
    #[test]
    fn a_gateway_is_pinned_to_the_configured_host() {
        let none: ProviderLink = Arc::new(|| anyhow::bail!("not in this test"));
        let driver = gateway_driver(none);
        assert_eq!(driver.default_base_url(), TF_STAGING);
        assert_eq!(driver.base_url_rule(), HostRule::OneOf(&["203.0.113.47"]));
    }

    /// The form: the address, the key, then the model it runs on, whose
    /// empty value means the configured model.
    #[test]
    fn a_gateway_asks_for_a_model() {
        let none: ProviderLink = Arc::new(|| anyhow::bail!("not in this test"));
        let fields = gateway_driver(none).form_fields();
        assert_eq!(
            fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            [FormField::BASE_URL, FormField::TOKEN, OPTION_MODEL]
        );
        assert_eq!(fields[2].kind, FieldKind::Text);
        assert!(!fields[2].required);
        assert_eq!(fields[2].placeholder, "deepseek-v4.1-flash-1017");
    }

    #[test]
    fn gateway_options_are_a_model_at_most() {
        let opts = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        assert_eq!(
            model_options("G", &opts(&[(OPTION_MODEL, " m-1 ")])).unwrap(),
            opts(&[(OPTION_MODEL, "m-1")])
        );
        assert!(
            model_options("G", &opts(&[(OPTION_MODEL, "  ")]))
                .unwrap()
                .is_empty()
        );
        let refused = model_options("G", &opts(&[("flavour", "openai")])).unwrap_err();
        assert!(refused.to_string().contains("a G connection"), "{refused}");
    }

    /// A key test asks the proxy's own provider of the gateway's id -- its
    /// configured address and certificate rule, no address of the
    /// connection's -- and checks the model the connection names.
    #[tokio::test]
    async fn a_gateway_key_is_tested_through_the_proxys_provider() {
        let seen = Arc::new(Recorded::default());
        let driver = gateway_driver(link(seen.clone()));
        let who = driver.test(&auth(TF_STAGING, "tf-key")).await.unwrap();
        assert_eq!(who.account, "Token Factory key accepted");
        assert!(who.checks.is_empty());

        let named = BTreeMap::from([(OPTION_MODEL.to_owned(), "m-1".to_owned())]);
        let who = driver
            .test_with_options(&auth(TF_STAGING, "tf-key"), &named)
            .await
            .unwrap();
        assert_eq!(who.checks.len(), 1);
        assert!(who.checks[0].ok, "{:?}", who.checks);
        let unlisted = BTreeMap::from([(OPTION_MODEL.to_owned(), "m-9".to_owned())]);
        let who = driver
            .test_with_options(&auth(TF_STAGING, "tf-key"), &unlisted)
            .await
            .unwrap();
        assert!(!who.checks[0].ok);

        let error = driver
            .test(&auth(TF_STAGING, "sk-bad"))
            .await
            .expect_err("a refused key fails the test");
        assert!(error.to_string().starts_with("Token Factory:"), "{error}");

        let asked = seen.0.lock().unwrap();
        assert!(
            asked
                .iter()
                .all(|(provider, base, _)| provider == "token-factory" && base.is_none()),
            "{asked:?}"
        );
    }

    /// An OpenAI connection may name its model, and the key test says whether
    /// OpenAI lists it.
    #[tokio::test]
    async fn an_openai_connection_may_name_its_model() {
        let driver = OpenAiDriver::new(link(Arc::new(Recorded::default())));
        let base = driver.default_base_url();
        let named = |m: &str| BTreeMap::from([(OPTION_MODEL.to_owned(), m.to_owned())]);
        assert_eq!(
            driver.check_options(base, &named(" m-1 ")).unwrap(),
            named("m-1")
        );
        assert!(driver.check_options(base, &named(" ")).unwrap().is_empty());
        let other = BTreeMap::from([("flavour".to_owned(), "openai".to_owned())]);
        assert!(driver.check_options(base, &other).is_err());

        let field = &driver.form_fields()[2];
        assert!(!field.required);
        assert_eq!(field.placeholder, "gpt-4.1-mini");

        for (model, listed) in [("m-1", true), ("m-9", false)] {
            let who = driver
                .test_with_options(&auth(base, "sk-oai"), &named(model))
                .await
                .unwrap();
            assert_eq!(who.account, "OpenAI key accepted");
            assert_eq!(who.checks.len(), 1);
            assert_eq!(who.checks[0].ok, listed, "{model}");
        }
    }

    #[tokio::test]
    async fn without_the_proxy_a_test_says_so() {
        let missing: ProviderLink =
            Arc::new(|| Err(anyhow::anyhow!("studio-llm-proxy is not running")));
        let error = AnthropicDriver::new(missing)
            .test(&auth("https://api.anthropic.com", "sk"))
            .await
            .expect_err("no provider layer, no test");
        assert!(error.to_string().contains("studio-llm-proxy"), "{error}");
    }
}
