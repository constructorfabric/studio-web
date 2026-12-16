//! The installation's OpenAI-compatible gateways: model endpoints an
//! installation runs or rents for its members (a LiteLLM, a vLLM, a hosted
//! model service), configured as data, any number of them (issue #1145).
//!
//! Each one is a provider of the proxy beside Anthropic and OpenAI, after
//! them, in the order configured ([`super::providers::with_gateways`]):
//!
//! - **its id** is the provider's name -- the path segment
//!   `/studio-llm/v1/providers/<id>/…` and the connector provider of an AI
//!   connection holding a key for it;
//! - **its key** is a member's private profile entry ([`OpenAiGateway::key_entry`],
//!   `<id>-key` unless configured), or an AI connection of provider `<id>`
//!   (personal, workspace, organization, or the platform root's, which
//!   answers for every organization: [`super::keys::platform_providers`]);
//! - **its calls** speak OpenAI's chat completions at the configured address,
//!   on the model a connection names, else the configured one
//!   ([`super::providers::chat_model_for`]);
//! - **its certificate**: `insecureTls` accepts an invalid one at that exact
//!   address, and only for its model list and chat completions
//!   (`ProviderConfig::insecure_tls_enabled`) -- for a gateway still on a
//!   staging certificate.
//!
//! The plugin gear `openai-gateway-connector-plugin` offers each one as an AI
//! connection, pinned to its host ([`super::connector_drivers::OpenAiGatewayDriver`]).
//!
//! Configured by [`ENV`], a JSON list (Helm `backend.llmGateways`):
//!
//! ```json
//! [{ "id": "acme-llm", "displayName": "ACME LLM",
//!    "baseUrl": "https://llm.acme.example/v1", "model": "acme-chat-1",
//!    "keyEntry": "acme-llm-key", "insecureTls": false }]
//! ```
//!
//! Unlike a model gateway of provider `llm-gateway` ([`super::gateway`]),
//! which stands in for Anthropic's or OpenAI's own API at the installation's
//! hosts, a gateway here is a provider of its own, with its own models.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::gateway;
use super::providers::{
    KeyHeader, ProviderConfig, default_chat_path, default_developer_message_settings,
    default_models_path,
};

/// The installation's gateways, a JSON list of [`OpenAiGateway`].
pub const ENV: &str = "STUDIO_LLM_GATEWAYS";

/// One gateway, as the installation configures it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenAiGateway {
    /// The provider id: lower-case letters, digits and `-`.
    pub id: String,
    /// What a person sees: the connection picker, a refusal naming the
    /// providers. Unset: the id in words (`acme-llm` is "Acme Llm").
    #[serde(default, alias = "display_name")]
    pub display_name: Option<String>,
    /// The OpenAI-compatible root: `<baseUrl>/models`,
    /// `<baseUrl>/chat/completions`.
    #[serde(alias = "base_url")]
    pub base_url: String,
    /// The model asked for when a connection names none. Unset: only a
    /// connection that names one makes the gateway answer.
    #[serde(default)]
    pub model: Option<String>,
    /// The private profile entry a member keeps their key under. Unset:
    /// `<id>-key`.
    #[serde(default, alias = "key_entry")]
    pub key_entry: Option<String>,
    /// Accept an invalid certificate at exactly `baseUrl` (a staging one),
    /// for the model list and chat completions only.
    #[serde(default, alias = "insecure_tls")]
    pub insecure_tls: bool,
}

/// Ids a gateway may not take: the providers every installation has, and
/// the model gateway's connector provider.
const RESERVED_IDS: &[&str] = &["anthropic", "openai", gateway::PROVIDER];

impl OpenAiGateway {
    /// What a person reads it as.
    pub fn label(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.id)
    }

    /// The private profile entry its key is kept under.
    pub fn key_entry(&self) -> String {
        self.key_entry
            .clone()
            .unwrap_or_else(|| format!("{}-key", self.id))
    }

    /// The configured model, if any.
    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    /// Its host, which a connection of it is pinned to.
    pub fn host(&self) -> Option<String> {
        gateway::hosts(&[], Some(&self.base_url)).into_iter().next()
    }

    /// The proxy provider it is: OpenAI's protocol at its address, a bearer
    /// key, the model a connection names.
    pub fn provider_config(&self) -> ProviderConfig {
        ProviderConfig {
            name: self.id.clone(),
            base_url: self.base_url.clone(),
            insecure_tls: self.insecure_tls,
            secret_ref: self.key_entry(),
            key_header: KeyHeader::Bearer,
            models_path: default_models_path(),
            request_headers: BTreeMap::new(),
            chat_model: self.model.clone(),
            chat_path: default_chat_path(),
            developer_message_settings: default_developer_message_settings(),
            model_from_connection: true,
            gateway: true,
        }
    }

    /// The entry trimmed and filled in, or why it cannot be offered.
    fn checked(self) -> Result<Self, String> {
        let id = self.id.trim().to_owned();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(format!(
                "the id {id:?} is not lower-case letters, digits and `-`"
            ));
        }
        if RESERVED_IDS.contains(&id.as_str()) {
            return Err(format!("the id {id:?} is a built-in provider's"));
        }
        let base_url = self.base_url.trim().trim_end_matches('/').to_owned();
        if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
            return Err(format!("{id}: baseUrl is not an http(s) address"));
        }
        let trimmed = |v: Option<String>| v.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let checked = Self {
            display_name: Some(trimmed(self.display_name).unwrap_or_else(|| label_of_id(&id))),
            model: trimmed(self.model),
            key_entry: trimmed(self.key_entry),
            insecure_tls: self.insecure_tls,
            base_url,
            id,
        };
        if checked.host().is_none() {
            return Err(format!("{}: baseUrl names no host", checked.id));
        }
        Ok(checked)
    }
}

/// An id in words: `acme-llm` is "Acme Llm".
fn label_of_id(id: &str) -> String {
    id.split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_ascii_uppercase().to_string() + chars.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The gateways `raw` ([`ENV`]'s value) configures, in its order. An entry
/// that cannot be offered is left out and logged, and so is a second entry
/// with an id already taken; a value that is not a JSON list offers none.
pub fn parse(raw: &str) -> Vec<OpenAiGateway> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let entries: Vec<OpenAiGateway> = match serde_json::from_str(raw) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::error!(%error, "studio-llm-proxy: {ENV} is not a JSON list of gateways; none is offered");
            return Vec::new();
        }
    };
    let mut out: Vec<OpenAiGateway> = Vec::new();
    for entry in entries {
        match entry.checked() {
            Ok(g) if out.iter().any(|o| o.id == g.id) => {
                tracing::error!(gateway = %g.id, "studio-llm-proxy: a second gateway with this id is left out");
            }
            Ok(g) => out.push(g),
            Err(why) => {
                tracing::error!(%why, "studio-llm-proxy: a gateway in {ENV} is left out");
            }
        }
    }
    out
}

/// DEPRECATED (issue #1145): the variables one gateway was configured with
/// before [`ENV`] existed. Still read so an installation that sets them keeps
/// its gateway, its connections and its members' profile keys: they make one
/// gateway of id [`LEGACY_ID`] (key entry `<id>-key`), after those [`ENV`]
/// configures. An entry of that id in [`ENV`] wins. Move to [`ENV`].
pub const LEGACY_ID: &str = "token-factory";
const LEGACY_BASE_URL: &str = "STUDIO_TOKEN_FACTORY_BASE_URL";
const LEGACY_MODEL: &str = "STUDIO_TOKEN_FACTORY_MODEL";
const LEGACY_INSECURE_TLS: &str = "STUDIO_TOKEN_FACTORY_STAGING_TLS";

fn legacy_from_env(var: &impl Fn(&str) -> Option<String>) -> Option<OpenAiGateway> {
    let base_url = var(LEGACY_BASE_URL)?;
    if base_url.trim().is_empty() {
        return None;
    }
    let insecure_tls = var(LEGACY_INSECURE_TLS).is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    });
    let entry = OpenAiGateway {
        id: LEGACY_ID.to_owned(),
        display_name: None,
        base_url,
        model: var(LEGACY_MODEL),
        key_entry: None,
        insecure_tls,
    };
    match entry.checked() {
        Ok(g) => Some(g),
        Err(why) => {
            tracing::error!(%why, "studio-llm-proxy: {LEGACY_BASE_URL} is left out");
            None
        }
    }
}

/// Every gateway the environment `var` configures: [`ENV`]'s, then the
/// deprecated variables' one ([`LEGACY_ID`]) unless [`ENV`] has it already.
pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Vec<OpenAiGateway> {
    let mut out = parse(&var(ENV).unwrap_or_default());
    if let Some(legacy) = legacy_from_env(&var) {
        if out.iter().any(|g| g.id == legacy.id) {
            tracing::warn!(
                "studio-llm-proxy: {LEGACY_BASE_URL} is ignored: {ENV} configures {LEGACY_ID} itself"
            );
        } else {
            tracing::warn!(
                "studio-llm-proxy: {LEGACY_BASE_URL} is deprecated; configure the gateway in {ENV}"
            );
            out.push(legacy);
        }
    }
    out
}

/// This process's gateways, read from its environment once.
pub fn configured() -> &'static [OpenAiGateway] {
    static GATEWAYS: OnceLock<Vec<OpenAiGateway>> = OnceLock::new();
    GATEWAYS.get_or_init(|| from_env(|name| std::env::var(name).ok()))
}

// What the model-provider port says a gateway's name as
// (`studio_kit_ports::models::provider_label`).
inventory::submit! { studio_kit_ports::models::ProviderLabels { label_of } }

/// What a person reads the configured gateway `id` as, when it is one.
pub fn label_of(id: &str) -> Option<&'static str> {
    configured()
        .iter()
        .find(|g| g.id == id)
        .map(OpenAiGateway::label)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGING: &str = "https://23.111.239.47/v1";

    /// One entry in full, one at its least: the id names the profile entry
    /// and the label when nothing else does; the order is the configured one.
    #[test]
    fn gateways_are_read_from_their_json() {
        let gateways = parse(&format!(
            r#"[
              {{"id": "token-factory", "displayName": "Token Factory", "baseUrl": "{STAGING}/",
                "model": " deepseek-v4.1-flash-1017 ", "keyEntry": "tf-key", "insecureTls": true}},
              {{"id": "acme-llm", "base_url": "https://llm.acme.example/v1"}}
            ]"#
        ));
        assert_eq!(gateways.len(), 2);
        let tf = &gateways[0];
        assert_eq!(tf.id, "token-factory");
        assert_eq!(tf.label(), "Token Factory");
        assert_eq!(tf.base_url, STAGING);
        assert_eq!(tf.model(), Some("deepseek-v4.1-flash-1017"));
        assert_eq!(tf.key_entry(), "tf-key");
        assert_eq!(tf.host().as_deref(), Some("23.111.239.47"));
        assert!(tf.insecure_tls);

        let acme = &gateways[1];
        assert_eq!(acme.label(), "Acme Llm");
        assert_eq!(acme.key_entry(), "acme-llm-key");
        assert_eq!(acme.model(), None);
        assert!(!acme.insecure_tls);

        let p = tf.provider_config();
        assert_eq!(p.name, "token-factory");
        assert_eq!(p.secret_ref, "tf-key");
        assert_eq!(p.chat_model.as_deref(), Some("deepseek-v4.1-flash-1017"));
        assert_eq!(p.chat_path, "chat/completions");
        assert_eq!(p.key_header, KeyHeader::Bearer);
        assert!(p.model_from_connection && p.gateway && p.insecure_tls_enabled());
    }

    /// What cannot be offered is left out, the rest is kept; a value that is
    /// not a list offers nothing.
    #[test]
    fn a_bad_entry_is_left_out() {
        for raw in ["", "  ", "{}", "not json", r#"[{"id": "x"}]"#] {
            assert!(parse(raw).is_empty(), "{raw}");
        }
        let gateways = parse(
            r#"[
              {"id": "openai", "baseUrl": "https://a.example/v1"},
              {"id": "llm-gateway", "baseUrl": "https://a.example/v1"},
              {"id": "Upper", "baseUrl": "https://a.example/v1"},
              {"id": "no-scheme", "baseUrl": "a.example/v1"},
              {"id": "ok", "baseUrl": "https://a.example/v1"},
              {"id": "ok", "baseUrl": "https://b.example/v1"}
            ]"#,
        );
        assert_eq!(
            gateways
                .iter()
                .map(|g| g.base_url.as_str())
                .collect::<Vec<_>>(),
            ["https://a.example/v1"]
        );
        // A field nobody reads is a typo, not a silent default.
        assert!(
            parse(r#"[{"id": "ok", "baseUrl": "https://a.example", "insecure": true}]"#).is_empty()
        );
    }

    /// The deprecated variables still make their gateway, after the
    /// configured ones -- the same provider id and profile entry as before --
    /// unless the configuration has that id itself.
    #[test]
    fn the_deprecated_variables_make_one_gateway() {
        let legacy = |name: &str| match name {
            "STUDIO_TOKEN_FACTORY_BASE_URL" => Some(STAGING.to_owned()),
            "STUDIO_TOKEN_FACTORY_MODEL" => Some("deepseek-v4.1-flash-1017".to_owned()),
            "STUDIO_TOKEN_FACTORY_STAGING_TLS" => Some("true".to_owned()),
            _ => None,
        };
        let gateways = from_env(legacy);
        assert_eq!(gateways.len(), 1);
        let tf = &gateways[0];
        assert_eq!(tf.id, "token-factory");
        assert_eq!(tf.label(), "Token Factory");
        assert_eq!(tf.key_entry(), "token-factory-key");
        assert_eq!(tf.model(), Some("deepseek-v4.1-flash-1017"));
        assert!(tf.insecure_tls);

        let both = |name: &str| match name {
            ENV => {
                Some(r#"[{"id": "acme-llm", "baseUrl": "https://llm.acme.example/v1"}]"#.to_owned())
            }
            other => legacy(other),
        };
        assert_eq!(
            from_env(both)
                .iter()
                .map(|g| g.id.as_str())
                .collect::<Vec<_>>(),
            ["acme-llm", "token-factory"]
        );

        let configured_too = |name: &str| match name {
            ENV => Some(format!(
                r#"[{{"id": "token-factory", "baseUrl": "{STAGING}", "model": "other"}}]"#
            )),
            other => legacy(other),
        };
        let gateways = from_env(configured_too);
        assert_eq!(gateways.len(), 1);
        assert_eq!(gateways[0].model(), Some("other"));
        assert!(!gateways[0].insecure_tls, "the configured entry wins whole");

        assert!(from_env(|_: &str| None).is_empty());
        let blank = |name: &str| (name == "STUDIO_TOKEN_FACTORY_BASE_URL").then(|| " ".to_owned());
        assert!(from_env(blank).is_empty());
    }
}
