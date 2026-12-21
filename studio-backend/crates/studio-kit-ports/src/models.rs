//! The model-provider port (ADR-0039, ADR-0079 §4): what another gear may
//! ask of a model provider, Studio's one way out to them.
//!
//! `studio-llm-proxy`, the assistant kit's gear, is the only Studio code that sends a request to a model
//! provider. A gear that needs one — today the connector gear's "test this
//! key", tomorrow anything that wants a completion — takes this client from
//! the ClientHub instead of carrying an HTTP client and a provider's URL
//! conventions of its own. Which providers exist, where they live and how
//! each wants its key are that gear's configuration, so they are stated
//! once. It publishes [`ModelProviders`] on the ClientHub; absent, a gear
//! that asks says there is no model provider.
//!
//! Narrow on purpose: one method per thing a caller actually needs. A
//! streamed completion on a member's key is the routes' job
//! (`/studio-llm/v1/providers/…`); a gear that needs one answer in-process —
//! the catalogue's registry suggesting a component's description (ADR-0041
//! P4) — asks [`ModelProviders::complete`], on the caller's key, chosen
//! exactly as the IDE's chat chooses it.

use async_trait::async_trait;
use toolkit_security::SecurityContext;

/// How a provider takes its key on a request.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyHeader {
    /// `Authorization: Bearer <key>` — OpenAI.
    Bearer,
    /// `x-api-key: <key>` — Anthropic.
    XApiKey,
}

/// The display names of the model providers a kit configures as data (an
/// installation's gateways), for [`provider_label`]: registered with
/// `inventory::submit! { ProviderLabels { label_of } }` in the kit's crate.
pub struct ProviderLabels {
    /// What a person reads provider `name` as, when it is one of the kit's.
    pub label_of: fn(&str) -> Option<&'static str>,
}

inventory::collect!(ProviderLabels);

/// The model names a session's agents ask for when their calls go out on a
/// model gateway with an allow-list: `ANTHROPIC_MODEL=…`,
/// `STUDIO_CODEX_MODEL=…`. Contributed on the ClientHub by the kit that
/// proxies model calls; absent, a session sets none. Only names, never a key.
#[async_trait]
pub trait SessionModelNames: Send + Sync {
    async fn model_env(&self, ctx: &SecurityContext, workspace_id: uuid::Uuid) -> Vec<String>;
}

/// Where a session's agents reach their models, as the session's container
/// environment says it: the kit that proxies model calls names its route on
/// the session's workspace and how a window's token goes with a call
/// (`ANTHROPIC_BASE_URL=…`, `STUDIO_LLM_AUTH=bearer`). Contributed on the
/// ClientHub by that kit; absent, a session's agents are told of no model
/// route. Only addresses and how to authenticate, never a key: the
/// container is shared, and each window hands its agents its own person's
/// token.
pub trait SessionEnv: Send + Sync {
    /// The entries for a session on `workspace_id`, `gateway` being Studio's
    /// API gateway as the container reaches it (no trailing `/`).
    fn session_env(&self, gateway: &str, workspace_id: uuid::Uuid) -> Vec<String>;
}

/// One question to a model, answered whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionRequest {
    /// The system prompt.
    pub system: String,
    /// The user's message.
    pub prompt: String,
    pub max_tokens: u32,
}

/// A model's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// The provider that answered (`anthropic`, `openai`).
    pub provider: String,
    pub model: String,
    pub text: String,
}

/// One key a caller may have a model call go out on -- never its secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyOption {
    /// What a caller names it by when choosing it: the AI connection's id,
    /// or `profile:<provider>` for the caller's profile key.
    pub id: String,
    /// The provider whose API the call speaks (`anthropic`, `openai`).
    pub provider: String,
    /// `profile` | `personal` | `workspace` | `organization` | `platform`.
    pub scope: String,
    /// The connection's label; for a profile key, where it is kept.
    pub label: String,
    /// The AI connection it is read from; `None` for a profile key.
    pub connection_id: Option<uuid::Uuid>,
    /// The model a completion on it asks for.
    pub model: Option<String>,
}

/// The id a caller names their profile key for `provider` by.
pub fn profile_key_id(provider: &str) -> String {
    format!("{PROFILE_KEY_PREFIX}{provider}")
}

/// What a profile key's id starts with.
pub const PROFILE_KEY_PREFIX: &str = "profile:";

/// Why there is no answer.
#[derive(Debug)]
pub enum CompletionError {
    /// The caller has no key for any provider with a chat model: the words
    /// to show them.
    ///
    /// Also a chosen key that is not one of the caller's
    /// ([`ModelProviders::complete_on`]): there is no key to answer on.
    NoKey(String),
    /// The provider was asked and failed, or answered nothing readable.
    Failed(anyhow::Error),
}

impl std::fmt::Display for CompletionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKey(message) => f.write_str(message),
            Self::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

/// One model a key can reach, as the provider names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    /// Anthropic's human name (`Claude Sonnet 4`); OpenAI has none.
    pub display_name: Option<String>,
}

#[async_trait]
pub trait ModelProviders: Send + Sync {
    /// The models `key` reaches at `provider` — the proof a key is accepted.
    ///
    /// `provider` is a configured provider's name (`anthropic`, `openai`).
    /// `base_url`, when given, replaces the configured one for this call and
    /// takes the same form: the root the provider's API paths hang off
    /// (`https://api.anthropic.com`, `https://api.openai.com/v1`). The caller
    /// has already decided it may send the key there.
    async fn list_models(
        &self,
        provider: &str,
        base_url: Option<&str>,
        key: &str,
    ) -> anyhow::Result<Vec<ModelInfo>>;

    /// [`Self::list_models`] with the key carried as `key_header` says rather
    /// than as the provider takes it: a model gateway speaking the provider's
    /// API may want it otherwise. `None` is the
    /// provider's own way.
    async fn list_models_at(
        &self,
        provider: &str,
        base_url: Option<&str>,
        key: &str,
        key_header: Option<&KeyHeader>,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        let _ = key_header;
        self.list_models(provider, base_url, key).await
    }

    /// One completion on `ctx`'s key: the first configured provider with a
    /// chat model the caller has a key for, at its OpenAI-compatible chat
    /// endpoint, not streamed. Never on a key Studio holds.
    async fn complete(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
    ) -> Result<Completion, CompletionError> {
        let _ = (ctx, request);
        Err(CompletionError::Failed(anyhow::anyhow!(
            "this model client answers no completions"
        )))
    }

    /// The keys `ctx` may have a completion go out on, in the order
    /// [`Self::complete`] tries them: per provider with a chat model, in
    /// configuration order, the profile key, then the personal, workspace and
    /// organization AI connections, then the platform's model gateway. The
    /// first is the one used when none is chosen.
    async fn available_keys(&self, ctx: &SecurityContext) -> Vec<KeyOption> {
        let _ = ctx;
        Vec::new()
    }

    /// [`Self::complete`] on the key `key` names ([`KeyOption::id`]), which
    /// must be one of [`Self::available_keys`] -- else
    /// [`CompletionError::NoKey`]. `None` is [`Self::complete`].
    async fn complete_on(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
        key: Option<&str>,
    ) -> Result<Completion, CompletionError> {
        match key {
            None => self.complete(ctx, request).await,
            Some(key) => Err(CompletionError::NoKey(not_offered(key))),
        }
    }
}

/// The option an AI connection names its model with (an installation's
/// gateway's): what the chat and Studio's own
/// completions ask for on its key, instead of the provider's chat model.
pub const OPTION_MODEL: &str = "model";

/// What a caller without a key is told: where to put one. `provider` is one
/// provider's name, or several as `a, b or c`.
pub fn no_key_message(provider: &str) -> String {
    format!(
        "No {provider} key for you: add one to your Studio profile, or connect one \
         (for yourself or this workspace) under Connections."
    )
}

/// A model provider's name as a person reads it: a configured gateway's
/// display name ([`ProviderLabels`]), else the name itself.
pub fn provider_label(name: &str) -> &str {
    match name {
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        other => inventory::iter::<ProviderLabels>
            .into_iter()
            .find_map(|l| (l.label_of)(other))
            .unwrap_or(other),
    }
}

/// The providers a [`no_key_message`] names, as a person reads them
/// ([`provider_label`]), when `message` is one -- for a caller that is not a
/// person (the organization's background pipeline) to say it in its own
/// terms. The clients recognise the message by its words (`isNoKeyRefusal`),
/// so it is read back here rather than changed.
pub fn no_key_providers(message: &str) -> Option<Vec<String>> {
    // Found wherever it is, so a stop that says which document it was
    // reading before the refusal is read too.
    let head = message
        .split_once(" key for you: add one to your Studio profile")?
        .0;
    let names = &head[head.rfind("No ")? + "No ".len()..];
    let (init, last) = match names.rsplit_once(" or ") {
        Some((init, last)) => (init, Some(last)),
        None => (names, None),
    };
    let labels: Vec<String> = init
        .split(", ")
        .chain(last)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| provider_label(n).to_owned())
        .collect();
    (!labels.is_empty()).then_some(labels)
}

/// `a, b or c`.
pub fn either_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} or {last}", init.join(", ")),
    }
}

/// What a caller choosing a key that is not theirs is told.
pub fn not_offered(key: &str) -> String {
    format!(
        "The key {key:?} is not one you can use for model calls; pick one of the keys \
         listed under GET /studio-llm/v1/keys."
    )
}

/// A model client that sends every completion on one chosen key: what a
/// build the person chose a key for hands its readers, which only ask
/// [`ModelProviders::complete`].
pub struct OnKey {
    pub inner: std::sync::Arc<dyn ModelProviders>,
    pub key: String,
}

#[async_trait]
impl ModelProviders for OnKey {
    async fn list_models(
        &self,
        provider: &str,
        base_url: Option<&str>,
        key: &str,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        self.inner.list_models(provider, base_url, key).await
    }

    async fn list_models_at(
        &self,
        provider: &str,
        base_url: Option<&str>,
        key: &str,
        key_header: Option<&KeyHeader>,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        self.inner
            .list_models_at(provider, base_url, key, key_header)
            .await
    }

    async fn complete(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
    ) -> Result<Completion, CompletionError> {
        self.inner.complete_on(ctx, request, Some(&self.key)).await
    }

    async fn available_keys(&self, ctx: &SecurityContext) -> Vec<KeyOption> {
        self.inner.available_keys(ctx).await
    }

    async fn complete_on(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
        key: Option<&str>,
    ) -> Result<Completion, CompletionError> {
        self.inner
            .complete_on(ctx, request, Some(key.unwrap_or(&self.key)))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal is read back into the providers it names, as a person reads
    /// them; any other message is not one.
    #[test]
    fn a_no_key_refusal_names_its_providers() {
        // A provider this process has no gateway of reads as its name.
        assert_eq!(
            no_key_providers(&no_key_message("anthropic, openai or acme-llm")),
            Some(vec![
                "Anthropic".to_owned(),
                "OpenAI".to_owned(),
                "acme-llm".to_owned()
            ])
        );
        assert_eq!(
            no_key_providers(&no_key_message("openai")),
            Some(vec!["OpenAI".to_owned()])
        );
        assert_eq!(
            no_key_providers(&format!("docs/prd.md: {}", no_key_message("acme-llm"))),
            Some(vec!["acme-llm".to_owned()])
        );
        assert_eq!(no_key_providers("openai 401 Unauthorized"), None);
        assert_eq!(no_key_providers(&not_offered("profile:openai")), None);
        assert_eq!(
            either_of(&["A".to_owned(), "B".to_owned(), "C".to_owned()]),
            "A, B or C"
        );
    }
}
