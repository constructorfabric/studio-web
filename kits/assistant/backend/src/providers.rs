//! Provider passthrough: the agents' own APIs and the IDE's chat, each call on
//! a person's key.
//!
//! Claude Code speaks Anthropic's Messages API and Codex speaks OpenAI's. Both
//! can be pointed at another base URL and handed a bearer token
//! (`ANTHROPIC_BASE_URL` + `ANTHROPIC_AUTH_TOKEN`, `OPENAI_BASE_URL` +
//! `OPENAI_API_KEY`). Pointed here, with the member's Studio token as that
//! bearer, a request arrives authenticated as the member. It leaves with the
//! key [`KeySource`] finds **for that member** (see [`super::keys`]): their
//! own from their profile, else an AI connection they reach -- their personal
//! one, the workspace's, the organization's. Never a key Studio holds.
//!
//! The IDE's built-in chat (Theia AI) is served the same way: it speaks
//! OpenAI's chat completions, and [`Providers::chat`] sends that to the first
//! provider with a chat model the caller has a key for, at the provider's own
//! OpenAI-compatible endpoint.
//!
//! So several people can run agents in one IDE container, each on their own
//! key, and no key ever enters the container (ADR-0030).
//!
//! The same table of providers serves Studio's own calls: [`Providers`]
//! implements [`super::port::ModelProviders`], so a gear that needs to reach a
//! provider (the connector gear testing a key) goes out through here too — the
//! one way out (ADR-0039).
//!
//! Every answer that comes back successful is metered on its way through
//! ([`super::usage_tap`]): the tokens the provider reports, the model that
//! answered, the caller, the tenant the request was made in and whose key paid
//! are recorded with studio-usage (issue #781). Metering never holds up or
//! changes an answer; a call it cannot record is logged and still served.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request};
use axum::http::{HeaderMap, HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use time::OffsetDateTime;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::gateway::Route;
use super::port::{
    Completion, CompletionError, CompletionRequest, KeyOption, ModelInfo, ModelProviders,
    not_offered,
};
use super::usage_tap::{Reported, Tapped, UsageScan};
use studio_kit_ports::metering::Usage;
use studio_kit_ports::metering::{Payer, Runtime, Source, TokenCounts, UsageRecord};
use studio_kit_ports::model_guard::{ModelRequest, ModelRoute};

/// Whether the caller reaches a workspace, asked before a request that names
/// one is served: the caller acting in it, as the core's proof carries it
/// (`studio_kit_ports::reach`). `None` is a refusal on purpose: "not yours"
/// and "not there" are one answer.
#[async_trait::async_trait]
pub trait WorkspaceAccess: Send + Sync + 'static {
    async fn reach(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Option<SecurityContext>;
}

/// How a provider wants its key: the model-provider port's.
pub use studio_kit_ports::models::KeyHeader;

/// One upstream a member's agents and chat may reach.
#[derive(Debug, Clone, Deserialize)]
pub struct ProviderConfig {
    /// The path segment: `/studio-llm/v1/providers/<name>/…`. Also the
    /// connector provider id an AI connection of this provider carries.
    pub name: String,
    pub base_url: String,
    /// Accept an invalid certificate at `base_url` -- for a gateway still on
    /// a staging certificate ([`super::gateways`]). Only that exact address,
    /// and only its model list and chat completions
    /// ([`Self::insecure_tls_enabled`]). `allow_invalid_staging_certificate`
    /// is the old name.
    #[serde(default, alias = "allow_invalid_staging_certificate")]
    pub insecure_tls: bool,
    /// The credstore reference of a member's profile key, read as the caller.
    pub secret_ref: String,
    pub key_header: KeyHeader,
    /// Where the model list is, under `base_url`: what Studio's own key test
    /// reads ([`super::port::ModelProviders::list_models`]).
    #[serde(default = "default_models_path")]
    pub models_path: String,
    /// Headers Studio's own calls carry. An agent brings its own; a key test
    /// has nobody to bring them (Anthropic refuses a call without
    /// `anthropic-version`).
    #[serde(default)]
    pub request_headers: BTreeMap<String, String>,
    /// The model the IDE's chat uses on this provider. `None`: the chat never
    /// picks this provider.
    #[serde(default)]
    pub chat_model: Option<String>,
    /// The provider's OpenAI-compatible chat completions, under `base_url`.
    /// Always called with the key as a bearer: that is the OpenAI protocol,
    /// and what Anthropic's compatibility endpoint takes from the OpenAI SDK.
    #[serde(default = "default_chat_path")]
    pub chat_path: String,
    /// How an OpenAI client should send system prompts to this provider (Theia
    /// ai-openai `developerMessageSettings`): `user | system | developer |
    /// mergeWithFollowingUserMessage | skip`.
    #[serde(default = "default_developer_message_settings")]
    pub developer_message_settings: String,
    /// Whether an AI connection of this provider may name the chat model
    /// itself ([`OPTION_MODEL`]): the chat and Studio's own completions then
    /// go out on this provider even without a `chat_model`, on the model the
    /// caller's connection names. An installation's gateway's
    /// ([`super::gateways`]). OpenAI's connections name one for Studio's own
    /// completions alone ([`completion_model_for`]).
    #[serde(default)]
    pub model_from_connection: bool,
    /// Whether this is one of the installation's OpenAI-compatible gateways
    /// ([`super::gateways`]): what an IDE session's OpenCode (and Codex,
    /// without an OpenAI key) is pointed at ([`super::session_models`]).
    #[serde(default)]
    pub gateway: bool,
}

pub use super::port::{OPTION_MODEL, no_key_message};

impl ProviderConfig {
    /// Whether the chat may go out on this provider: it has a chat model, or
    /// its connections name one.
    pub fn may_chat(&self) -> bool {
        self.model_from_connection || self.chat_model.as_deref().is_some_and(|m| !m.is_empty())
    }

    /// The configured address, as a call's URL starts with it.
    fn configured_base(&self) -> &str {
        self.base_url.trim().trim_end_matches('/')
    }

    /// Whether this provider takes an invalid certificate anywhere: it says
    /// so, and has an address to say it for.
    pub fn insecure_tls_enabled(&self) -> bool {
        self.insecure_tls && !self.configured_base().is_empty()
    }

    /// Whether a call to `url` is one the certificate exception covers: this
    /// provider's own configured address and no other, and only its model
    /// list and chat completions.
    fn uses_insecure_tls(&self, url: &str) -> bool {
        self.insecure_tls_enabled()
            && url
                .strip_prefix(self.configured_base())
                .is_some_and(|rest| {
                    matches!(
                        rest.split('?').next(),
                        Some("/models" | "/chat/completions")
                    )
                })
    }
}

pub(super) fn default_models_path() -> String {
    "models".into()
}

pub(super) fn default_chat_path() -> String {
    "chat/completions".into()
}

pub(super) fn default_developer_message_settings() -> String {
    "system".into()
}

/// The Messages API version Studio's own Anthropic calls declare.
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// The providers every installation has: Anthropic, then OpenAI. An
/// installation's own gateways come after them, from its configuration
/// ([`with_gateways`]).
pub fn default_providers() -> Vec<ProviderConfig> {
    vec![
        ProviderConfig {
            name: "anthropic".into(),
            base_url: "https://api.anthropic.com".into(),
            insecure_tls: false,
            secret_ref: "anthropic-key".into(),
            key_header: KeyHeader::XApiKey,
            models_path: "v1/models".into(),
            request_headers: BTreeMap::from([(
                "anthropic-version".to_owned(),
                ANTHROPIC_VERSION.to_owned(),
            )]),
            chat_model: Some("claude-sonnet-5-5".into()),
            chat_path: "v1/chat/completions".into(),
            developer_message_settings: default_developer_message_settings(),
            model_from_connection: false,
            gateway: false,
        },
        ProviderConfig {
            name: "openai".into(),
            base_url: "https://api.openai.com/v1".into(),
            insecure_tls: false,
            secret_ref: "openai-key".into(),
            key_header: KeyHeader::Bearer,
            models_path: default_models_path(),
            request_headers: BTreeMap::new(),
            chat_model: Some("gpt-4.1-mini".into()),
            chat_path: default_chat_path(),
            developer_message_settings: default_developer_message_settings(),
            model_from_connection: false,
            gateway: false,
        },
    ]
}

/// `providers` and then the installation's gateways ([`super::gateways`]),
/// in their configured order. A gateway named like a provider already in the
/// list is left out: a deployment's own `providers` entry for it wins.
pub fn with_gateways(
    mut providers: Vec<ProviderConfig>,
    gateways: &[super::gateways::OpenAiGateway],
) -> Vec<ProviderConfig> {
    for gateway in gateways {
        if providers.iter().any(|p| p.name == gateway.id) {
            tracing::warn!(
                gateway = %gateway.id,
                "studio-llm-proxy: a provider of this name is configured already; the gateway is left out"
            );
            continue;
        }
        providers.push(gateway.provider_config());
    }
    providers
}

/// Where a key comes from: a person's profile and connections in production
/// ([`super::keys::PeopleKeys`]); a table in tests.
#[async_trait]
pub trait KeySource: Send + Sync {
    /// The key this caller may use for `provider`, or `None`. `workspace` is
    /// the workspace the request names, already shown to be the caller's.
    async fn key_for(
        &self,
        ctx: &SecurityContext,
        provider: &ProviderConfig,
        workspace: Option<Uuid>,
    ) -> anyhow::Result<Option<ProviderKey>>;

    /// Every key this caller may use for `provider`, in the order
    /// [`Self::key_for`] tries them: its answer is the first. What a person
    /// picks another key from (issue #1130). A source that keeps one key per
    /// provider offers just that one.
    async fn keys_for(
        &self,
        ctx: &SecurityContext,
        provider: &ProviderConfig,
        workspace: Option<Uuid>,
    ) -> anyhow::Result<Vec<OfferedKey>> {
        Ok(self
            .key_for(ctx, provider, workspace)
            .await?
            .map(|key| {
                let scope = scope_of_payer(key.payer);
                OfferedKey {
                    id: format!("{scope}:{}", provider.name),
                    scope: scope.to_owned(),
                    label: provider.name.clone(),
                    connection_id: None,
                    key,
                }
            })
            .into_iter()
            .collect())
    }
}

/// A key a caller may pick, and what they see of it -- never its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferedKey {
    /// What the caller names it by: the AI connection's id, or
    /// `profile:<provider>` ([`super::port::profile_key_id`]).
    pub id: String,
    /// `profile` | `personal` | `workspace` | `organization` | `platform`.
    pub scope: String,
    pub label: String,
    pub connection_id: Option<Uuid>,
    pub key: ProviderKey,
}

/// The scope a key paid for by `payer` is from, in words.
pub fn scope_of_payer(payer: Payer) -> &'static str {
    match payer {
        Payer::Personal => "personal",
        Payer::Workspace => "workspace",
        Payer::Organization => "organization",
    }
}

/// A key a call goes out on, and whose money that is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderKey {
    pub value: String,
    pub payer: Payer,
    /// Where a key read from a model gateway's connection goes instead of the
    /// provider's own address ([`super::gateway`]); `None` for every other key.
    pub route: Option<Route>,
    /// The model the key's connection names ([`OPTION_MODEL`]). A gateway
    /// connection's is what the chat and Studio's own completions ask for on
    /// it ([`ProviderConfig::model_from_connection`]), an OpenAI one's the
    /// completions alone ([`completion_model_for`]). `None` for a profile key
    /// and for a connection that names none.
    pub model: Option<String>,
}

impl ProviderKey {
    /// A key for the provider's own address.
    pub fn direct(value: String, payer: Payer) -> Self {
        Self {
            value,
            payer,
            route: None,
            model: None,
        }
    }

    /// The base a call on this key goes to.
    pub fn base_url<'a>(&'a self, provider: &'a ProviderConfig) -> &'a str {
        self.route
            .as_ref()
            .map_or(provider.base_url.as_str(), |r| r.base_url.as_str())
    }

    /// How a call on this key carries it, when it speaks `provider`'s API.
    pub fn key_header<'a>(&'a self, provider: &'a ProviderConfig) -> &'a KeyHeader {
        self.route
            .as_ref()
            .map_or(&provider.key_header, |r| &r.key_header)
    }

    /// How a call on this key carries it on the OpenAI-compatible chat: a
    /// bearer, as the OpenAI protocol has it, unless a gateway says otherwise.
    pub fn chat_key_header(&self) -> &KeyHeader {
        self.route
            .as_ref()
            .map_or(&KeyHeader::Bearer, |r| &r.key_header)
    }

    /// The models a call on this key may ask for; empty is any.
    pub fn models(&self) -> &[String] {
        self.route
            .as_ref()
            .map(|r| r.models.as_slice())
            .unwrap_or_default()
    }

    /// Whether a call on this key may ask for `model`.
    pub fn allows(&self, model: &str) -> bool {
        self.route.as_ref().is_none_or(|r| r.allows(model))
    }
}

pub struct Providers {
    pub client: reqwest::Client,
    /// The client for the calls a provider's certificate exception covers
    /// ([`ProviderConfig::insecure_tls`]); `None` when no provider has one.
    pub insecure_client: Option<reqwest::Client>,
    pub list: Vec<ProviderConfig>,
    pub keys: Arc<dyn KeySource>,
    /// Whether a caller reaches the workspace a request names.
    pub access: Arc<dyn WorkspaceAccess>,
    /// Where what a call cost is recorded.
    pub usage: Usage,
    /// What every request is checked by before it leaves (#1223).
    pub guard: crate::guard::Guard,
}

/// One call to a provider, as it is recorded once its answer has gone by.
pub struct Call {
    pub usage: Usage,
    /// Who records it: the caller, acting in the workspace the request named
    /// (already shown to be theirs) — the collector asks the PDP whether the
    /// recorder reaches the record's tenant, and a person's home tenant is not
    /// always the organization the workspace is in.
    pub ctx: SecurityContext,
    pub person: Uuid,
    /// The workspace the request named, else the caller's home tenant.
    pub tenant: Uuid,
    pub payer: Payer,
    pub provider: String,
    /// The model the request asked for, kept for an answer that names none.
    pub model: Option<String>,
}

impl Call {
    /// A call `ctx` makes, recorded by `recorder`: the caller acting in the
    /// workspace the request named, as the core's proof of it carries it
    /// ([`Providers::reach_named`]), or the caller at home. The record goes to
    /// `recorder`'s tenant: the one proven, never a tenant the request named.
    fn new(
        ctx: &SecurityContext,
        recorder: &SecurityContext,
        provider: &str,
        key: &ProviderKey,
        usage: &Usage,
    ) -> Self {
        let tenant = recorder.subject_tenant_id();
        Self {
            usage: usage.clone(),
            ctx: recorder.clone(),
            person: ctx.subject_id(),
            tenant,
            payer: key.payer,
            provider: provider.to_owned(),
            model: None,
        }
    }

    /// The record of this call, when its answer reported any usage.
    pub fn record_of(
        &self,
        request_id: Option<String>,
        reported: Option<Reported>,
        now: OffsetDateTime,
    ) -> Option<UsageRecord> {
        let reported = reported?;
        let t = reported.tokens;
        Some(UsageRecord {
            // The provider's id for the answer, else one of our own: every
            // call is recorded once, from here.
            key: format!(
                "llm:{}:{}",
                self.provider,
                request_id.unwrap_or_else(|| Uuid::new_v4().to_string())
            ),
            tenant_id: self.tenant,
            person_id: Some(self.person),
            source: Source::Llm,
            payer: self.payer,
            item: reported
                .model
                .or_else(|| self.model.clone())
                .unwrap_or_else(|| "unknown".to_owned()),
            provider: self.provider.clone(),
            occurred_at: now,
            tokens: TokenCounts {
                input: t.input,
                output: t.output,
                cache_read: t.cache_read,
                cache_write: t.cache_write,
            },
            runtime: Runtime::default(),
        })
    }

    /// Record this call in the background: the answer is already the
    /// caller's, and a record that fails is a log line, not their error.
    fn record(self, request_id: Option<String>, reported: Option<Reported>) {
        let Some(record) = self.record_of(request_id, reported, OffsetDateTime::now_utc()) else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        runtime.spawn(async move {
            if let Err(error) = self.usage.record(&self.ctx, vec![record]).await {
                tracing::warn!(error = %format!("{error:#}"), "studio-llm-proxy: a call's usage could not be recorded");
            }
        });
    }
}

/// The provider's id for one answer, when it sends one.
fn request_id(headers: &reqwest::header::HeaderMap) -> Option<String> {
    ["request-id", "x-request-id"]
        .iter()
        .find_map(|name| headers.get(*name)?.to_str().ok())
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// The chat model a caller gets, and the key it goes out on.
pub struct ChatChoice<'a> {
    pub provider: &'a ProviderConfig,
    pub model: String,
    pub key: ProviderKey,
}

/// The model a chat on `key` asks for: the provider's chat `model`, unless a
/// gateway that does not offer it says otherwise -- then the first model it
/// does offer.
fn chat_model_on(key: &ProviderKey, model: &str) -> String {
    if key.allows(model) {
        model.to_owned()
    } else {
        key.models()[0].clone()
    }
}

/// The model a chat on `key` at `provider` asks for, or
/// `None` when there is none to ask for: the model the key's connection
/// names, when the provider takes one from a connection
/// ([`ProviderConfig::model_from_connection`]); else the provider's
/// `chat_model`. Then held to a gateway's allow-list ([`chat_model_on`]).
///
/// So the organization's connection to an installation's gateway runs the
/// background pipeline on the gateway's model, never on an Anthropic or
/// OpenAI name, and an Anthropic or OpenAI key keeps its provider's chat
/// model.
pub fn chat_model_for(provider: &ProviderConfig, key: &ProviderKey) -> Option<String> {
    let named = key
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| provider.model_from_connection && !m.is_empty());
    let model = named.or(provider
        .chat_model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty()))?;
    Some(chat_model_on(key, model))
}

/// The model one of Studio's own completions on `key` asks for: the one an
/// OpenAI connection names, else the chat's ([`chat_model_for`]).
///
/// The chat does not take an OpenAI connection's model. Its clients write
/// their own requests, with tools, and OpenAI's newer models refuse function
/// tools in chat completions, some of them (`gpt-6.1-sol`) whatever the
/// `reasoning_effort`: such a name would break the chat on that key.
pub fn completion_model_for(provider: &ProviderConfig, key: &ProviderKey) -> Option<String> {
    let named = key.model.as_deref().map(str::trim);
    match named.filter(|m| provider.name == "openai" && !m.is_empty()) {
        Some(model) => Some(chat_model_on(key, model)),
        None => chat_model_for(provider, key),
    }
}

/// A provider a member may keep a profile key for: a private credstore
/// secret, owned by the member, named by `secret_ref`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileKeySlot {
    pub name: String,
    pub secret_ref: String,
    pub chat_model: Option<String>,
}

/// What [`Providers::client_config`] tells an IDE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSettings {
    /// `None` when the caller has no key for any provider with a chat model.
    pub provider: Option<String>,
    pub model: Option<String>,
    pub developer_message_settings: String,
    /// Why there is no model, in words to show the person.
    pub reason: Option<String>,
}

/// Request headers an agent's call needs upstream. The caller's own
/// credentials (`authorization`, `x-api-key`) are Studio's, not the provider's,
/// and are never forwarded.
///
/// Nor is `accept-encoding`: an answer has to arrive uncompressed for its
/// usage to be read on the way through (issue #781). A model's answer is text
/// streamed a few tokens at a time, so compression saved next to nothing.
const FORWARD_REQUEST: [&str; 7] = [
    "content-type",
    "accept",
    "user-agent",
    "anthropic-version",
    "anthropic-beta",
    "openai-beta",
    "x-stainless-helper-method",
];

/// Response headers passed back: the body's shape, and the provider's request
/// id and rate-limit state, which the CLIs read.
fn forwards_response(name: &str) -> bool {
    matches!(
        name,
        "content-type"
            | "content-encoding"
            | "cache-control"
            | "request-id"
            | "x-request-id"
            | "retry-after"
    ) || name.starts_with("anthropic-ratelimit-")
        || name.starts_with("x-ratelimit-")
        || name.starts_with("openai-")
}

/// `base` + `/` + `rest`, keeping the query the client sent.
pub fn upstream_url(base: &str, rest: &str, query: Option<&str>) -> String {
    let mut url = format!(
        "{}/{}",
        base.trim_end_matches('/'),
        rest.trim_start_matches('/')
    );
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        url.push('?');
        url.push_str(q);
    }
    url
}

/// The request headers to send upstream, the key among them.
pub fn upstream_headers(
    incoming: &HeaderMap,
    key_header: &KeyHeader,
    key: &str,
) -> Vec<(HeaderName, String)> {
    let mut out: Vec<(HeaderName, String)> = FORWARD_REQUEST
        .iter()
        .filter_map(|name| {
            let value = incoming.get(*name)?.to_str().ok()?;
            Some((HeaderName::from_static(name), value.to_owned()))
        })
        .collect();
    match key_header {
        KeyHeader::Bearer => out.push((header::AUTHORIZATION, format!("Bearer {key}"))),
        KeyHeader::XApiKey => out.push((HeaderName::from_static("x-api-key"), key.to_owned())),
    }
    out
}

/// The most of a request body read to check its model against an allow-list:
/// a conversation with its attachments, well past any prompt a model takes.
const MAX_CHECKED_BODY: usize = 64 << 20;

/// The `model` a JSON request body asks for, when it names one.
pub fn requested_model(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    Some(value.get("model")?.as_str()?.to_owned())
}

/// What a caller asking for a model outside the allow-list is told.
pub fn model_refused(model: &str, offered: &[String]) -> String {
    format!(
        "The model {model:?} is not offered here; ask for one of: {}.",
        offered.join(", ")
    )
}

/// A guard's refusal, as the caller reads it: an OpenAI-shaped error with
/// its stable `code`.
fn refused_by_guard(refusal: crate::guard::Refusal) -> Response {
    let status = StatusCode::from_u16(refusal.status).unwrap_or(StatusCode::FORBIDDEN);
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({ "error": { "message": refusal.message, "code": refusal.code } })
            .to_string(),
    )
        .into_response()
}

/// A call refused because its `model.called` attempt was not kept where the
/// edition guarantees the audit (ADR-0092 D11).
fn refused_unaudited(unavailable: &studio_kit_ports::audit::AuditUnavailable) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({ "error": {
            "message": unavailable.detail(),
            "code": studio_kit_ports::audit::AUDIT_UNAVAILABLE,
        } })
        .to_string(),
    )
        .into_response()
}

/// An OpenAI-shaped error, which every client of these routes reads.
fn refuse(status: StatusCode, message: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({ "error": { "message": message } }).to_string(),
    )
        .into_response()
}

/// `body` with its `model` set to `model`: the chat goes to the provider the
/// caller's keys decide, so the model is that provider's, whatever the IDE was
/// configured with before the caller's keys changed. `None` when the body is
/// not a JSON object.
///
/// A streamed request is also made to ask for its usage
/// (`stream_options.include_usage`): an OpenAI-compatible stream reports its
/// tokens only when asked, and an answer that does not report them cannot be
/// metered (issue #781). The client sees one more chunk at the end, with an
/// empty `choices` — which the OpenAI clients expect when they ask themselves.
pub fn with_model(body: &[u8], model: &str) -> Option<Vec<u8>> {
    let mut value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let object = value.as_object_mut()?;
    object.insert("model".into(), serde_json::Value::String(model.into()));
    if object.get("stream") == Some(&serde_json::Value::Bool(true)) {
        let options = object
            .entry("stream_options")
            .or_insert_with(|| serde_json::json!({}));
        if let Some(options) = options.as_object_mut() {
            options.insert("include_usage".into(), serde_json::Value::Bool(true));
        }
    }
    serde_json::to_vec(&value).ok()
}

/// The upstream's answer, streamed back with the headers a client reads.
/// A successful answer to a `call` is metered on its way through.
fn stream_back(provider: &str, answer: reqwest::Response, call: Option<Call>) -> Response {
    let mut response = Response::builder().status(answer.status().as_u16());
    for (name, value) in answer.headers() {
        if forwards_response(name.as_str()) {
            response = response.header(name.as_str(), value.as_bytes());
        }
    }
    // Streamed, not buffered: an answer is often a server-sent event stream.
    let body = match call.filter(|_| answer.status().is_success()) {
        Some(call) => {
            let id = request_id(answer.headers());
            let scan = UsageScan::new(
                answer
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok()),
            );
            Body::from_stream(Tapped::new(answer.bytes_stream(), scan, move |reported| {
                call.record(id, reported);
            }))
        }
        None => Body::from_stream(answer.bytes_stream()),
    };
    response.body(body).unwrap_or_else(|_| {
        refuse(
            StatusCode::BAD_GATEWAY,
            format!("{provider} sent an unreadable answer."),
        )
    })
}

impl Providers {
    fn client_for(&self, config: &ProviderConfig, url: &str) -> &reqwest::Client {
        if config.uses_insecure_tls(url) {
            self.insecure_client.as_ref().unwrap_or(&self.client)
        } else {
            &self.client
        }
    }

    /// The caller acting in the workspace the request names (itself when it
    /// names none); a refusal when the caller does not reach it. "Not yours"
    /// and "not there" are one answer (404), and no key is looked for at all.
    async fn reach_named(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
    ) -> Result<SecurityContext, Response> {
        let Some(workspace) = workspace else {
            return Ok(ctx.clone());
        };
        self.access.reach(ctx, workspace).await.ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                format!("No workspace {workspace} here for you."),
            )
        })
    }

    pub async fn forward(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        provider: &str,
        rest: &str,
        request: Request,
    ) -> Response {
        let recorder = match self.reach_named(ctx, workspace).await {
            Ok(recorder) => recorder,
            Err(refusal) => return refusal,
        };
        let Some(config) = self.list.iter().find(|p| p.name == provider) else {
            return refuse(
                StatusCode::NOT_FOUND,
                format!("Studio has no model provider named {provider:?}."),
            );
        };
        let key: ProviderKey = match self.keys.key_for(ctx, config, workspace).await {
            Ok(Some(key)) => key,
            Ok(None) => return refuse(StatusCode::FORBIDDEN, no_key_message(provider)),
            Err(error) => {
                tracing::warn!(provider, %error, "studio-llm-proxy: the caller's key could not be read");
                return refuse(
                    StatusCode::BAD_GATEWAY,
                    format!("Your {provider} key could not be read."),
                );
            }
        };

        let (parts, body) = request.into_parts();
        let posted = parts.method == axum::http::Method::POST;
        // What the audit's `model.called` says of a call whose body was read.
        let mut read_model: Option<String> = None;
        let mut read_bytes: Option<usize> = None;
        // A key with a model allow-list (a gateway's) is held to it, and the
        // guard sees every request that carries a body: the body is read
        // first, and a call it refuses never leaves.
        let body = if parts.method == axum::http::Method::GET
            || parts.method == axum::http::Method::HEAD
        {
            None
        } else if (posted && !key.models().is_empty()) || self.guard.reads_body() {
            let Ok(bytes) = axum::body::to_bytes(body, MAX_CHECKED_BODY).await else {
                return refuse(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "The request is too large to be checked against the models offered here."
                        .to_owned(),
                );
            };
            let model = requested_model(&bytes);
            if let Some(model) = model
                .as_deref()
                .filter(|m| !key.models().is_empty() && !key.allows(m))
            {
                return refuse(StatusCode::FORBIDDEN, model_refused(model, key.models()));
            }
            let asked = ModelRequest::new(
                ModelRoute::Agent,
                provider,
                model.as_deref(),
                workspace,
                &bytes,
            );
            if let Err(refusal) = self.guard.check(ctx, &asked).await {
                return refused_by_guard(refusal);
            }
            read_bytes = Some(bytes.len());
            read_model = model;
            Some(reqwest::Body::from(bytes))
        } else {
            Some(reqwest::Body::wrap_stream(body.into_data_stream()))
        };
        let url = upstream_url(key.base_url(config), rest, parts.uri.query());
        let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())
            .unwrap_or(reqwest::Method::POST);
        let mut upstream = self.client_for(config, &url).request(method, url);
        // A read (a model list, a batch's state) costs nothing to meter, and
        // calls no model: only a POST is a model call in the audit.
        let audited = if posted {
            match crate::model_audit::ModelCall::begin(
                self.guard.audit(),
                ctx,
                workspace,
                "agent",
                provider,
                read_model.as_deref(),
                read_bytes,
            )
            .await
            {
                Ok(audited) => Some(audited),
                Err(unavailable) => return refused_unaudited(&unavailable),
            }
        } else {
            None
        };
        let call = posted.then(|| Call::new(ctx, &recorder, provider, &key, &self.usage));
        for (name, value) in upstream_headers(&parts.headers, key.key_header(config), &key.value) {
            upstream = upstream.header(name.as_str(), value);
        }
        if let Some(body) = body {
            upstream = upstream.body(body);
        }
        match upstream.send().await {
            Ok(answer) => {
                if let Some(audited) = audited {
                    audited.answered(answer.status().as_u16()).await;
                }
                stream_back(provider, answer, call)
            }
            Err(error) => {
                if let Some(audited) = audited {
                    audited.unreachable().await;
                }
                tracing::warn!(provider, error = %error.without_url(), "studio-llm-proxy: the provider is unreachable");
                refuse(
                    StatusCode::BAD_GATEWAY,
                    format!("{provider} could not be reached."),
                )
            }
        }
    }

    /// The providers the chat may pick, in words: `anthropic or openai`.
    fn chat_provider_names(&self) -> String {
        let names: Vec<&str> = self
            .list
            .iter()
            .filter(|p| p.may_chat())
            .map(|p| p.name.as_str())
            .collect();
        match names.as_slice() {
            [] => "model provider".to_owned(),
            [one] => (*one).to_owned(),
            [init @ .., last] => format!("{} or {last}", init.join(", ")),
        }
    }

    /// The first provider, in configuration order, that has a chat model and
    /// for which the caller has a key.
    pub async fn chat_choice(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
    ) -> Option<ChatChoice<'_>> {
        for provider in &self.list {
            if !provider.may_chat() {
                continue;
            }
            match self.keys.key_for(ctx, provider, workspace).await {
                Ok(Some(key)) => {
                    // A connection naming no model on a provider without one
                    // of its own: nothing to ask for here, so the next one.
                    let Some(model) = chat_model_for(provider, &key) else {
                        continue;
                    };
                    return Some(ChatChoice {
                        provider,
                        model,
                        key,
                    });
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(
                    provider = %provider.name,
                    %error,
                    "studio-llm-proxy: the caller's key could not be read; trying the next provider"
                ),
            }
        }
        None
    }

    /// Every key one of Studio's own completions may go out on for this
    /// caller, each with the model it asks for there, in the order
    /// [`Self::chat_choice`] tries them -- providers in configuration order,
    /// each provider's keys in [`KeySource::keys_for`]'s -- with what a
    /// person sees of each. The first is `chat_choice`'s.
    pub async fn chat_options(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
    ) -> Vec<(KeyOption, ChatChoice<'_>)> {
        let mut out = Vec::new();
        for provider in &self.list {
            if !provider.may_chat() {
                continue;
            }
            match self.keys.keys_for(ctx, provider, workspace).await {
                Ok(keys) => {
                    for offered in keys {
                        let Some(model) = completion_model_for(provider, &offered.key) else {
                            continue;
                        };
                        out.push((
                            KeyOption {
                                id: offered.id,
                                provider: provider.name.clone(),
                                scope: offered.scope,
                                label: offered.label,
                                connection_id: offered.connection_id,
                                model: Some(model.clone()),
                            },
                            ChatChoice {
                                provider,
                                model,
                                key: offered.key,
                            },
                        ));
                    }
                }
                Err(error) => tracing::warn!(
                    provider = %provider.name,
                    %error,
                    "studio-llm-proxy: the caller's keys could not be read; trying the next provider"
                ),
            }
        }
        out
    }

    /// The providers a member may keep a profile key for, in configuration
    /// order: each one's name, the credstore reference its profile key is
    /// saved under, and its chat model. Nothing secret, nothing per caller.
    pub fn profile_key_slots(&self) -> Vec<ProfileKeySlot> {
        self.list
            .iter()
            .map(|p| ProfileKeySlot {
                name: p.name.clone(),
                secret_ref: p.secret_ref.clone(),
                chat_model: p.chat_model.clone().filter(|m| !m.trim().is_empty()),
            })
            .collect()
    }

    /// What the IDE configures its chat with, for this caller.
    pub async fn client_config(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
    ) -> ChatSettings {
        match self.chat_choice(ctx, workspace).await {
            Some(choice) => ChatSettings {
                provider: Some(choice.provider.name.clone()),
                model: Some(choice.model),
                developer_message_settings: choice.provider.developer_message_settings.clone(),
                reason: None,
            },
            None => ChatSettings {
                provider: None,
                model: None,
                developer_message_settings: default_developer_message_settings(),
                reason: Some(no_key_message(&self.chat_provider_names())),
            },
        }
    }

    /// `client_config`, refused when the named workspace is not the caller's.
    pub async fn client_config_in(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
    ) -> Result<ChatSettings, Response> {
        self.reach_named(ctx, workspace).await?;
        Ok(self.client_config(ctx, workspace).await)
    }

    /// The model list an OpenAI client probes: the one chat model this caller
    /// gets, or none.
    pub async fn models(&self, ctx: &SecurityContext, workspace: Option<Uuid>) -> Response {
        if let Err(refusal) = self.reach_named(ctx, workspace).await {
            return refusal;
        }
        let data: Vec<serde_json::Value> = self
            .chat_choice(ctx, workspace)
            .await
            .map(|c| serde_json::json!({ "id": c.model, "object": "model", "owned_by": c.provider.name }))
            .into_iter()
            .collect();
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({ "object": "list", "data": data }).to_string(),
        )
            .into_response()
    }

    /// An OpenAI chat-completions request from the IDE, sent to the provider
    /// [`Self::chat_choice`] picks, on the caller's key, and streamed back.
    pub async fn chat(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        incoming: &HeaderMap,
        body: Bytes,
    ) -> Response {
        let recorder = match self.reach_named(ctx, workspace).await {
            Ok(recorder) => recorder,
            Err(refusal) => return refusal,
        };
        let Some(choice) = self.chat_choice(ctx, workspace).await else {
            return refuse(
                StatusCode::FORBIDDEN,
                no_key_message(&self.chat_provider_names()),
            );
        };
        let Some(body) = with_model(&body, &choice.model) else {
            return refuse(
                StatusCode::BAD_REQUEST,
                "A chat completion is a JSON object.".to_owned(),
            );
        };
        let provider = choice.provider.name.as_str();
        let asked = ModelRequest::new(
            ModelRoute::Chat,
            provider,
            Some(choice.model.as_str()),
            workspace,
            &body,
        );
        if let Err(refusal) = self.guard.check(ctx, &asked).await {
            return refused_by_guard(refusal);
        }
        let audited = match crate::model_audit::ModelCall::begin(
            self.guard.audit(),
            ctx,
            workspace,
            "chat",
            provider,
            Some(choice.model.as_str()),
            Some(body.len()),
        )
        .await
        {
            Ok(audited) => audited,
            Err(unavailable) => return refused_unaudited(&unavailable),
        };
        let mut call = Call::new(ctx, &recorder, provider, &choice.key, &self.usage);
        call.model = Some(choice.model.clone());
        let url = upstream_url(
            choice.key.base_url(choice.provider),
            &choice.provider.chat_path,
            None,
        );
        let mut upstream = self.client_for(choice.provider, &url).post(url);
        for (name, value) in
            upstream_headers(incoming, choice.key.chat_key_header(), &choice.key.value)
        {
            // The body is ours now (its model rewritten), so its type is too.
            if name != header::CONTENT_TYPE {
                upstream = upstream.header(name.as_str(), value);
            }
        }
        let upstream = upstream
            .header(header::CONTENT_TYPE.as_str(), "application/json")
            .body(body);
        match upstream.send().await {
            Ok(answer) => {
                audited.answered(answer.status().as_u16()).await;
                stream_back(provider, answer, Some(call))
            }
            Err(error) => {
                audited.unreachable().await;
                tracing::warn!(provider, error = %error.without_url(), "studio-llm-proxy: the provider is unreachable");
                refuse(
                    StatusCode::BAD_GATEWAY,
                    format!("{provider} could not be reached."),
                )
            }
        }
    }
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
}

/// Both providers answer `{ "data": [ { "id", … } ] }`.
#[derive(Deserialize)]
struct ModelList {
    #[serde(default)]
    data: Vec<ModelEntry>,
}

#[async_trait]
impl ModelProviders for Providers {
    async fn list_models(
        &self,
        provider: &str,
        base_url: Option<&str>,
        key: &str,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        self.list_models_at(provider, base_url, key, None).await
    }

    async fn list_models_at(
        &self,
        provider: &str,
        base_url: Option<&str>,
        key: &str,
        key_header: Option<&KeyHeader>,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        let config = self
            .list
            .iter()
            .find(|p| p.name == provider)
            .ok_or_else(|| anyhow::anyhow!("Studio has no model provider named {provider:?}"))?;
        let url = upstream_url(
            base_url.unwrap_or(&config.base_url),
            &config.models_path,
            None,
        );
        let mut request = self.client_for(config, &url).get(url);
        for (name, value) in &config.request_headers {
            request = request.header(name.as_str(), value.as_str());
        }
        let key_header = key_header.unwrap_or(&config.key_header);
        for (name, value) in upstream_headers(&HeaderMap::new(), key_header, key) {
            request = request.header(name.as_str(), value);
        }
        let answer = request
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("{provider} could not be reached: {}", e.without_url()))?;
        let status = answer.status();
        if !status.is_success() {
            let body = answer.text().await.unwrap_or_default();
            anyhow::bail!(
                "{provider} {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let list: ModelList = answer.json().await?;
        Ok(list
            .data
            .into_iter()
            .map(|m| ModelInfo {
                id: m.id,
                display_name: m.display_name,
            })
            .collect())
    }

    async fn complete(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
    ) -> Result<Completion, CompletionError> {
        self.complete_on(ctx, request, None).await
    }

    async fn available_keys(&self, ctx: &SecurityContext) -> Vec<KeyOption> {
        self.chat_options(ctx, None)
            .await
            .into_iter()
            .map(|(option, _)| option)
            .collect()
    }

    async fn complete_on(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
        key: Option<&str>,
    ) -> Result<Completion, CompletionError> {
        let choice = match key {
            None => {
                let mut choice = self.chat_choice(ctx, None).await.ok_or_else(|| {
                    CompletionError::NoKey(no_key_message(&self.chat_provider_names()))
                })?;
                if let Some(model) = completion_model_for(choice.provider, &choice.key) {
                    choice.model = model;
                }
                choice
            }
            // Only a key the caller may use: one of the very list they were
            // shown, resolved again as them now.
            Some(id) => self
                .chat_options(ctx, None)
                .await
                .into_iter()
                .find(|(option, _)| option.id == id)
                .map(|(_, choice)| choice)
                .ok_or_else(|| CompletionError::NoKey(not_offered(id)))?,
        };
        self.complete_with(ctx, request, choice).await
    }
}

impl Providers {
    /// One completion on `choice`'s key and model.
    async fn complete_with(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
        choice: ChatChoice<'_>,
    ) -> Result<Completion, CompletionError> {
        let provider = choice.provider.name.clone();
        let mut call = Call::new(ctx, ctx, &provider, &choice.key, &self.usage);
        call.model = Some(choice.model.clone());
        let url = upstream_url(
            choice.key.base_url(choice.provider),
            &choice.provider.chat_path,
            None,
        );
        let body = completion_body(&choice.model, request).to_string();
        let asked = ModelRequest::new(
            ModelRoute::Studio,
            &provider,
            Some(choice.model.as_str()),
            None,
            body.as_bytes(),
        );
        if let Err(refusal) = self.guard.check(ctx, &asked).await {
            return Err(CompletionError::Failed(anyhow::anyhow!(
                "{}: {}",
                refusal.code,
                refusal.message
            )));
        }
        let audited = crate::model_audit::ModelCall::begin(
            self.guard.audit(),
            ctx,
            None,
            "studio",
            &provider,
            Some(choice.model.as_str()),
            Some(body.len()),
        )
        .await
        .map_err(|unavailable| {
            CompletionError::Failed(anyhow::anyhow!("{}", unavailable.detail()))
        })?;
        let mut upstream = self.client_for(choice.provider, &url).post(url);
        for (name, value) in upstream_headers(
            &HeaderMap::new(),
            choice.key.chat_key_header(),
            &choice.key.value,
        ) {
            upstream = upstream.header(name.as_str(), value);
        }
        let answer = match upstream
            .header(header::CONTENT_TYPE.as_str(), "application/json")
            .body(body)
            .send()
            .await
        {
            Ok(answer) => answer,
            Err(e) => {
                audited.unreachable().await;
                return Err(CompletionError::Failed(anyhow::anyhow!(
                    "{provider} could not be reached: {}",
                    e.without_url()
                )));
            }
        };
        let status = answer.status();
        audited.answered(status.as_u16()).await;
        let id = request_id(answer.headers());
        let text = answer
            .text()
            .await
            .map_err(|e| CompletionError::Failed(anyhow::anyhow!("{provider}: {e}")))?;
        if !status.is_success() {
            return Err(CompletionError::Failed(anyhow::anyhow!(
                "{provider} {status}: {}",
                text.chars().take(200).collect::<String>()
            )));
        }
        // Studio's own question, on the caller's key: theirs to see in the
        // costs like any other call.
        let mut scan = UsageScan::new(Some("application/json"));
        scan.feed(text.as_bytes());
        call.record(id, scan.finish());
        let content = completion_text(&text).ok_or_else(|| {
            CompletionError::Failed(anyhow::anyhow!("{provider} answered no message content"))
        })?;
        Ok(Completion {
            provider,
            model: choice.model,
            text: content,
        })
    }
}

/// Whether `model` is one of OpenAI's reasoning models: `o3`, `gpt-5` and
/// later, also as a gateway lists them (`openai/gpt-6-luna`). The deprecated
/// `o1-mini` and `o1-preview` are among them and refuse a `system` message
/// too, which [`completion_body`] sends: they do not work here.
fn is_openai_reasoning(model: &str) -> bool {
    let name = model.rsplit('/').next().unwrap_or(model);
    let number = |rest: &str| -> Option<u32> {
        let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
        digits.parse().ok()
    };
    match (name.strip_prefix("gpt-"), name.strip_prefix('o')) {
        (Some(rest), _) => number(rest).is_some_and(|major| major >= 5),
        (None, Some(rest)) => number(rest).is_some(),
        (None, None) => false,
    }
}

/// An OpenAI chat-completions body for one question, not streamed. OpenAI's
/// reasoning models refuse `max_tokens` and any `temperature` but their own;
/// what they do take, `max_completion_tokens`, other OpenAI-compatible servers
/// may not know.
pub fn completion_body(model: &str, request: &CompletionRequest) -> serde_json::Value {
    let mut body = serde_json::json!({
        "model": model,
        "stream": false,
        "messages": [
            { "role": "system", "content": request.system },
            { "role": "user", "content": request.prompt },
        ],
    });
    if is_openai_reasoning(model) {
        body["max_completion_tokens"] = request.max_tokens.into();
    } else {
        body["max_tokens"] = request.max_tokens.into();
        body["temperature"] = 0.into();
    }
    body
}

/// The first choice's message content of an OpenAI chat-completions answer.
pub fn completion_text(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let content = value
        .get("choices")?
        .as_array()?
        .first()?
        .get("message")?
        .get("content")?;
    match content {
        serde_json::Value::String(s) => Some(s.clone()),
        // Some providers answer content as parts.
        serde_json::Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(serde_json::Value::as_str))
                .collect::<Vec<_>>()
                .join(""),
        ),
        _ => None,
    }
}

/// `GET|POST /studio-llm/v1/providers/{provider}/{*rest}`.
pub async fn stream_provider(
    axum::Extension(ctx): axum::Extension<SecurityContext>,
    axum::Extension(providers): axum::Extension<Arc<Providers>>,
    Path((provider, rest)): Path<(String, String)>,
    request: Request,
) -> Response {
    providers
        .forward(&ctx, None, &provider, &rest, request)
        .await
}

/// `GET|POST /studio-llm/v1/workspaces/{workspace_id}/providers/{provider}/{*rest}`.
pub async fn stream_workspace_provider(
    axum::Extension(ctx): axum::Extension<SecurityContext>,
    axum::Extension(providers): axum::Extension<Arc<Providers>>,
    Path((workspace_id, provider, rest)): Path<(Uuid, String, String)>,
    request: Request,
) -> Response {
    providers
        .forward(&ctx, Some(workspace_id), &provider, &rest, request)
        .await
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use axum::http::HeaderValue;

    use super::*;

    fn person(id: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(id))
            .subject_type("user")
            .subject_tenant_id(Uuid::from_u128(1))
            .build()
            .expect("security context")
    }

    /// Keys by (subject, provider, workspace named), as the resolution answers
    /// per caller.
    struct Keys {
        keys: HashMap<(Uuid, String, Option<Uuid>), String>,
        asked: Mutex<Vec<Uuid>>,
    }

    impl Keys {
        fn of(keys: &[(u128, &str, Option<Uuid>, &str)]) -> Arc<Self> {
            Arc::new(Self {
                keys: keys
                    .iter()
                    .map(|(who, provider, ws, key)| {
                        (
                            (Uuid::from_u128(*who), (*provider).to_owned(), *ws),
                            (*key).to_owned(),
                        )
                    })
                    .collect(),
                asked: Mutex::new(vec![]),
            })
        }
    }

    #[async_trait]
    impl KeySource for Keys {
        async fn key_for(
            &self,
            ctx: &SecurityContext,
            provider: &ProviderConfig,
            workspace: Option<Uuid>,
        ) -> anyhow::Result<Option<ProviderKey>> {
            self.asked.lock().unwrap().push(ctx.subject_id());
            Ok(self
                .keys
                .get(&(ctx.subject_id(), provider.name.clone(), workspace))
                .map(|value| ProviderKey::direct(value.clone(), Payer::Personal)))
        }
    }

    /// Who reaches the workspace a request names.
    struct Reach(bool);

    #[async_trait]
    impl WorkspaceAccess for Reach {
        async fn reach(&self, ctx: &SecurityContext, workspace: Uuid) -> Option<SecurityContext> {
            self.0.then(|| crate::test_acting(ctx, workspace))
        }
    }

    fn providers_with(list: Vec<ProviderConfig>, keys: Arc<Keys>, reach: bool) -> Providers {
        Providers {
            client: reqwest::Client::new(),
            insecure_client: None,
            list,
            keys,
            access: Arc::new(Reach(reach)),
            usage: Usage::none(),
            guard: crate::guard::Guard::none(),
        }
    }

    #[test]
    fn the_rest_of_the_path_and_the_query_reach_the_provider() {
        assert_eq!(
            upstream_url(
                "https://api.anthropic.com/",
                "v1/messages",
                Some("beta=true")
            ),
            "https://api.anthropic.com/v1/messages?beta=true"
        );
        assert_eq!(
            upstream_url("https://api.openai.com/v1", "/responses", None),
            "https://api.openai.com/v1/responses"
        );
    }

    /// The installation's gateways come after Anthropic and OpenAI, in
    /// their configured order, each a provider of its id with its profile
    /// entry; a provider configured by name already keeps its entry.
    #[test]
    fn gateways_join_the_defaults_in_their_order() {
        assert_eq!(with_gateways(default_providers(), &[]).len(), 2);
        let gateways = super::super::gateways::parse(
            r#"[{"id": "token-factory", "baseUrl": "https://203.0.113.47/v1",
                 "model": "deepseek-v4.1-flash-1017", "insecureTls": true},
                {"id": "acme-llm", "baseUrl": "https://llm.acme.example/v1"}]"#,
        );
        let list = with_gateways(default_providers(), &gateways);
        assert_eq!(
            list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["anthropic", "openai", "token-factory", "acme-llm"]
        );
        let p = &list[2];
        assert_eq!(p.secret_ref, "token-factory-key");
        assert_eq!(p.chat_model.as_deref(), Some("deepseek-v4.1-flash-1017"));
        assert!(p.gateway && p.model_from_connection);
        assert!(p.insecure_tls_enabled());
        assert!(!list[3].insecure_tls_enabled());

        let mut own = default_providers();
        own.push(ProviderConfig {
            name: "acme-llm".into(),
            secret_ref: "own-key".into(),
            ..default_providers()[1].clone()
        });
        let list = with_gateways(own, &gateways);
        assert_eq!(list.len(), 4);
        assert_eq!(
            list[2].secret_ref, "own-key",
            "the configured provider wins"
        );
        assert_eq!(list[3].name, "token-factory");
    }

    /// The certificate exception is opt-in, and covers the provider's own
    /// configured address only, for its model list and chat completions.
    #[test]
    fn the_tls_exception_is_opt_in_and_limited_to_the_configured_address() {
        let mut provider = default_providers()[1].clone();
        provider.name = "token-factory".into();
        provider.base_url = "https://203.0.113.47/v1/".into();
        let staging = "https://203.0.113.47/v1/chat/completions";
        assert!(!provider.uses_insecure_tls(staging));

        provider.insecure_tls = true;
        assert!(provider.uses_insecure_tls(staging));
        assert!(provider.uses_insecure_tls("https://203.0.113.47/v1/models"));
        assert!(provider.uses_insecure_tls("https://203.0.113.47/v1/models?x=1"));
        assert!(!provider.uses_insecure_tls("https://203.0.113.47/v1/other"));
        assert!(!provider.uses_insecure_tls("https://203.0.113.47/v2/models"));
        assert!(!provider.uses_insecure_tls("https://203.0.113.48/v1/models"));
        assert!(!provider.uses_insecure_tls("https://203.0.113.47/v1x/models"));

        // Another provider's address is not covered by this one's flag.
        provider.base_url = "https://llm.acme.example/v1".into();
        assert!(!provider.uses_insecure_tls(staging));

        // The old name of the flag still reads.
        let old: ProviderConfig = serde_json::from_value(serde_json::json!({
            "name": "token-factory",
            "base_url": "https://203.0.113.47/v1",
            "secret_ref": "token-factory-key",
            "key_header": "bearer",
            "allow_invalid_staging_certificate": true
        }))
        .expect("config loads");
        assert!(old.insecure_tls_enabled());
    }

    /// Keys by provider, as a caller's connections give them.
    struct ConnectionKeysOf(Vec<(&'static str, ProviderKey)>);

    #[async_trait]
    impl KeySource for ConnectionKeysOf {
        async fn key_for(
            &self,
            _: &SecurityContext,
            provider: &ProviderConfig,
            _: Option<Uuid>,
        ) -> anyhow::Result<Option<ProviderKey>> {
            Ok(self
                .0
                .iter()
                .find(|(p, _)| *p == provider.name)
                .map(|(_, k)| k.clone()))
        }
    }

    /// A gateway of id `token-factory`, its model `model`.
    fn token_factory(model: Option<&str>) -> ProviderConfig {
        let entry = serde_json::json!([{
            "id": "token-factory",
            "baseUrl": "https://203.0.113.47/v1",
            "model": model,
        }]);
        super::super::gateways::parse(&entry.to_string())
            .pop()
            .expect("configured")
            .provider_config()
    }

    fn org_key(model: Option<&str>) -> ProviderKey {
        ProviderKey {
            model: model.map(str::to_owned),
            ..ProviderKey::direct("tf-org".into(), Payer::Organization)
        }
    }

    /// The model a call asks for: the connection's on a gateway, else the
    /// gateway's configured one; Anthropic and OpenAI keep their own,
    /// whatever a key carries.
    #[test]
    fn the_model_is_the_connections_on_a_gateway_only() {
        let configured = token_factory(Some("deepseek-v4.1-flash-1017"));
        assert!(configured.model_from_connection);
        assert_eq!(
            chat_model_for(&configured, &org_key(None)).as_deref(),
            Some("deepseek-v4.1-flash-1017")
        );
        assert_eq!(
            chat_model_for(&configured, &org_key(Some("tf-other"))).as_deref(),
            Some("tf-other")
        );
        let unconfigured = token_factory(None);
        assert_eq!(unconfigured.chat_model, None);
        assert!(unconfigured.may_chat());
        assert_eq!(chat_model_for(&unconfigured, &org_key(None)), None);
        assert_eq!(
            chat_model_for(&unconfigured, &org_key(Some("tf-own"))).as_deref(),
            Some("tf-own")
        );
        let anthropic = &default_providers()[0];
        assert_eq!(
            chat_model_for(anthropic, &org_key(Some("tf-own"))).as_deref(),
            Some("claude-sonnet-5-5")
        );
    }

    /// Studio's own completions ask for the model an OpenAI connection names;
    /// the chat on that key does not. So it is for an `openai` entry a
    /// deployment wrote itself too.
    #[test]
    fn an_openai_connections_model_is_for_completions_alone() {
        let named = org_key(Some(" gpt-6.1-terra "));
        let mut openai = default_providers()[1].clone();
        for own in ["gpt-4.1-mini", "gpt-4.1"] {
            openai.chat_model = Some(own.into());
            assert_eq!(
                completion_model_for(&openai, &named).as_deref(),
                Some("gpt-6.1-terra")
            );
            assert_eq!(chat_model_for(&openai, &named).as_deref(), Some(own));
            for unnamed in [org_key(None), org_key(Some(" "))] {
                assert_eq!(
                    completion_model_for(&openai, &unnamed).as_deref(),
                    Some(own)
                );
            }
        }
        let anthropic = &default_providers()[0];
        assert_eq!(
            completion_model_for(anthropic, &named).as_deref(),
            Some("claude-sonnet-5-5")
        );
        let gateway = token_factory(Some("tf-default"));
        assert_eq!(
            completion_model_for(&gateway, &org_key(Some("tf-other"))).as_deref(),
            Some("tf-other")
        );
    }

    /// OpenAI's reasoning models answer 400 to `max_tokens` and to
    /// `temperature: 0`; every other model is asked as before.
    #[test]
    fn a_reasoning_model_is_asked_in_the_parameters_it_takes() {
        let request = CompletionRequest {
            system: "s".into(),
            prompt: "p".into(),
            max_tokens: 1500,
        };
        for model in [
            "gpt-5-mini",
            "gpt-6-luna",
            "gpt-6.1-terra",
            "gpt-10",
            "o3",
            "o4-mini",
            "openai/gpt-6.1-sol",
        ] {
            let body = completion_body(model, &request);
            assert_eq!(body["max_completion_tokens"], 1500, "{model}");
            assert!(body.get("max_tokens").is_none(), "{model}");
            assert!(body.get("temperature").is_none(), "{model}");
        }
        for model in [
            "gpt-4.1-mini",
            "gpt-4o",
            "gpt-oss-120b",
            "claude-sonnet-5-5",
            "olmo-3",
            "deepseek-v4.1-flash-1017",
            "",
        ] {
            let body = completion_body(model, &request);
            assert_eq!(body["max_tokens"], 1500, "{model}");
            assert_eq!(body["temperature"], 0, "{model}");
            assert!(body.get("max_completion_tokens").is_none(), "{model}");
        }
    }

    /// The organization's background pipeline (Studio's own completion, no
    /// person's key): with only a gateway connection it goes to the gateway,
    /// on the gateway's model and OpenAI's chat completions; with
    /// an Anthropic connection too, Anthropic answers as before.
    #[tokio::test]
    async fn the_organizations_gateway_answers_studios_own_calls() {
        let mut list = default_providers();
        list.push(token_factory(Some("deepseek-v4.1-flash-1017")));
        let providers = |keys: Vec<(&'static str, ProviderKey)>| Providers {
            client: reqwest::Client::new(),
            insecure_client: None,
            list: list.clone(),
            keys: Arc::new(ConnectionKeysOf(keys)),
            access: Arc::new(Reach(true)),
            usage: Usage::none(),
            guard: crate::guard::Guard::none(),
        };

        let only_tf = providers(vec![("token-factory", org_key(None))]);
        let choice = only_tf
            .chat_choice(&person(0x7A5), None)
            .await
            .expect("a key");
        assert_eq!(choice.provider.name, "token-factory");
        assert_eq!(choice.model, "deepseek-v4.1-flash-1017");
        assert_eq!(choice.provider.chat_path, "chat/completions");
        assert_eq!(
            choice.key.base_url(choice.provider),
            "https://203.0.113.47/v1"
        );
        assert_eq!(choice.key.chat_key_header(), &KeyHeader::Bearer);

        let named = providers(vec![("token-factory", org_key(Some("tf-own")))]);
        let choice = named
            .chat_choice(&person(0x7A5), None)
            .await
            .expect("a key");
        assert_eq!(choice.model, "tf-own");

        let both = providers(vec![
            ("token-factory", org_key(None)),
            (
                "anthropic",
                ProviderKey::direct("sk-ant".into(), Payer::Organization),
            ),
        ]);
        let choice = both.chat_choice(&person(0x7A5), None).await.expect("a key");
        assert_eq!(choice.provider.name, "anthropic");
        assert_eq!(choice.model, "claude-sonnet-5-5");

        // Nothing at all: the refusal names the gateway among the providers.
        let none = providers(vec![]);
        let settings = none.client_config(&person(0x7A5), None).await;
        assert_eq!(
            settings.reason.as_deref(),
            Some(no_key_message("anthropic, openai or token-factory").as_str())
        );

        // A gateway without a model anywhere is not asked.
        let mut bare = list.clone();
        bare.pop();
        bare.push(token_factory(None));
        let unnamed = Providers {
            list: bare,
            ..providers(vec![("token-factory", org_key(None))])
        };
        assert!(unnamed.chat_choice(&person(0x7A5), None).await.is_none());
    }

    #[test]
    fn the_callers_studio_token_never_reaches_the_provider() {
        let mut incoming = HeaderMap::new();
        incoming.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer studio-token-of-the-member"),
        );
        incoming.insert(
            "x-api-key",
            HeaderValue::from_static("whatever-the-cli-had"),
        );
        incoming.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        incoming.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );

        let sent = upstream_headers(&incoming, &KeyHeader::XApiKey, "sk-ant-member");
        let get = |n: &str| {
            sent.iter()
                .filter(|(k, _)| k.as_str() == n)
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(get("x-api-key"), ["sk-ant-member"]);
        assert!(
            get("authorization").is_empty(),
            "the Studio token went upstream"
        );
        assert_eq!(get("anthropic-version"), ["2023-06-01"]);
        assert_eq!(get("content-type"), ["application/json"]);
    }

    #[test]
    fn openai_takes_its_key_as_a_bearer() {
        let sent = upstream_headers(&HeaderMap::new(), &KeyHeader::Bearer, "sk-member");
        assert_eq!(
            sent,
            vec![(header::AUTHORIZATION, "Bearer sk-member".to_owned())]
        );
    }

    /// THE POINT OF THIS MODULE: two people, one container, each on their own
    /// key. The key is looked up as the caller, so Vasil's never answers for a
    /// colleague — and with no key of their own the colleague is told where
    /// to put one.
    #[tokio::test]
    async fn each_caller_is_asked_for_their_own_key() {
        let colleague = Uuid::from_u128(0xC011);
        let keys = Keys::of(&[(0x7A5, "anthropic", None, "sk-vasil")]);
        let providers = providers_with(default_providers(), keys.clone(), true);
        let answer = providers
            .forward(
                &person(0xC011),
                None,
                "anthropic",
                "v1/messages",
                Request::new(Body::empty()),
            )
            .await;
        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        assert_eq!(keys.asked.lock().unwrap().as_slice(), [colleague]);
        let body = axum::body::to_bytes(answer.into_body(), 1 << 16)
            .await
            .unwrap();
        assert!(
            String::from_utf8_lossy(&body).contains(&no_key_message("anthropic")),
            "{body:?}"
        );
    }

    /// A caller naming a workspace they do not reach gets 404 and no key is
    /// even looked for — a workspace's key never answers a stranger.
    #[tokio::test]
    async fn a_non_member_naming_a_workspace_gets_no_key() {
        let ws = Uuid::from_u128(0xD2);
        let keys = Keys::of(&[(0xC011, "anthropic", Some(ws), "sk-workspace")]);
        let providers = providers_with(default_providers(), keys.clone(), false);
        let answer = providers
            .forward(
                &person(0xC011),
                Some(ws),
                "anthropic",
                "v1/messages",
                Request::new(Body::empty()),
            )
            .await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND);
        let chat = providers
            .chat(
                &person(0xC011),
                Some(ws),
                &HeaderMap::new(),
                Bytes::from_static(b"{}"),
            )
            .await;
        assert_eq!(chat.status(), StatusCode::NOT_FOUND);
        assert!(
            providers
                .client_config_in(&person(0xC011), Some(ws))
                .await
                .is_err()
        );
        assert!(
            keys.asked.lock().unwrap().is_empty(),
            "a key was looked for"
        );
    }

    /// What the stand-in provider saw of one call: `x-api-key`,
    /// `authorization`, and the body.
    type Seen = Arc<Mutex<Vec<(Option<String>, Option<String>, String)>>>;

    fn stand_in(seen: Seen, path: &'static str, answer: &'static str) -> axum::Router {
        axum::Router::new().route(
            path,
            axum::routing::post(move |headers: HeaderMap, body: String| {
                let record = seen.clone();
                async move {
                    let h = |n: &str| {
                        headers
                            .get(n)
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned)
                    };
                    record
                        .lock()
                        .unwrap()
                        .push((h("x-api-key"), h("authorization"), body));
                    ([(header::CONTENT_TYPE, "text/event-stream")], answer)
                }
            }),
        )
    }

    async fn serve(router: axum::Router) -> std::net::SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        address
    }

    fn stand_in_provider(name: &str, address: std::net::SocketAddr) -> ProviderConfig {
        let mut config = default_providers()
            .into_iter()
            .find(|p| p.name == name)
            .expect("a default provider");
        config.base_url = format!("http://{address}");
        config.request_headers = BTreeMap::new();
        config
    }

    /// End to end against a stand-in provider: the colleague's call arrives
    /// upstream with the colleague's key, Vasil's call with Vasil's, and the
    /// answer streams back unchanged.
    #[tokio::test]
    async fn the_provider_sees_the_callers_key_and_nothing_of_studio() {
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let address = serve(stand_in(
            seen.clone(),
            "/v1/messages",
            "event: message_stop\ndata: {}\n\n",
        ))
        .await;
        let ws = Uuid::from_u128(0xD2);
        let providers = providers_with(
            vec![stand_in_provider("anthropic", address)],
            Keys::of(&[
                (0x7A5, "anthropic", Some(ws), "sk-vasil"),
                (0xC011, "anthropic", Some(ws), "sk-colleague"),
            ]),
            true,
        );
        for who in [0xC011, 0x7A5] {
            let request = Request::builder()
                .method("POST")
                .uri("/studio-llm/v1/workspaces/x/providers/anthropic/v1/messages")
                .header(header::AUTHORIZATION, "Bearer the-members-studio-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"model":"claude"}"#))
                .unwrap();
            let answer = providers
                .forward(&person(who), Some(ws), "anthropic", "v1/messages", request)
                .await;
            assert_eq!(answer.status(), StatusCode::OK);
            assert_eq!(answer.headers()[header::CONTENT_TYPE], "text/event-stream");
            let body = axum::body::to_bytes(answer.into_body(), 1 << 20)
                .await
                .unwrap();
            assert!(String::from_utf8_lossy(&body).contains("message_stop"));
        }
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen[0].0.as_deref(), Some("sk-colleague"));
        assert_eq!(seen[1].0.as_deref(), Some("sk-vasil"));
        assert!(
            seen.iter()
                .all(|(_, authorization, _)| authorization.is_none()),
            "a Studio token reached the provider"
        );
        assert!(
            seen.iter()
                .all(|(_, _, body)| body == r#"{"model":"claude"}"#)
        );
    }

    #[tokio::test]
    async fn an_unknown_provider_is_not_found() {
        let providers = providers_with(default_providers(), Keys::of(&[]), true);
        let answer = providers
            .forward(
                &person(1),
                None,
                "gemini",
                "v1/x",
                Request::new(Body::empty()),
            )
            .await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    }

    /// The chat goes to the first provider, in configuration order, that has a
    /// chat model and a key for this caller; client-config says which.
    #[tokio::test]
    async fn the_chat_picks_the_first_provider_the_caller_has_a_key_for() {
        let ws = Uuid::from_u128(0xD2);
        let no_chat = |name: &str| ProviderConfig {
            name: name.into(),
            chat_model: None,
            ..default_providers()[1].clone()
        };
        let mut list = vec![no_chat("silent")];
        list.extend(default_providers());
        for (keys, expected) in [
            (
                vec![
                    (0x7A5, "silent", Some(ws), "sk-silent"),
                    (0x7A5, "openai", Some(ws), "sk-openai"),
                ],
                Some(("openai", "gpt-4.1-mini")),
            ),
            (
                vec![
                    (0x7A5, "openai", Some(ws), "sk-openai"),
                    (0x7A5, "anthropic", Some(ws), "sk-ant"),
                ],
                Some(("anthropic", "claude-sonnet-5-5")),
            ),
            (vec![(0x7A5, "silent", Some(ws), "sk-silent")], None),
        ] {
            let providers = providers_with(list.clone(), Keys::of(&keys), true);
            let Ok(settings) = providers.client_config_in(&person(0x7A5), Some(ws)).await else {
                panic!("a member reaches the workspace");
            };
            assert_eq!(
                settings.provider.as_deref().zip(settings.model.as_deref()),
                expected,
                "{keys:?}"
            );
        }
    }

    /// Every configured provider is one a member may keep a profile key for,
    /// in configuration order, under its own secret reference.
    #[test]
    fn profile_key_slots_follow_the_configuration() {
        let mut list = default_providers();
        list.push(ProviderConfig {
            name: "silent".into(),
            secret_ref: "silent-key".into(),
            chat_model: Some(" ".into()),
            ..default_providers()[1].clone()
        });
        let providers = providers_with(list.clone(), Keys::of(&[]), true);
        let slots = providers.profile_key_slots();
        assert_eq!(
            slots.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()
        );
        let anthropic = &slots[0];
        assert_eq!(anthropic.secret_ref, "anthropic-key");
        assert_eq!(anthropic.chat_model.as_deref(), Some("claude-sonnet-5-5"));
        let silent = slots.last().expect("the added provider");
        assert_eq!(silent.secret_ref, "silent-key");
        assert_eq!(silent.chat_model, None, "a blank model is none");
    }

    /// No key for any chat provider: no model, and a reason that says where
    /// to put a key.
    #[tokio::test]
    async fn client_config_without_a_key_has_no_model() {
        let providers = providers_with(default_providers(), Keys::of(&[]), true);
        let settings = providers.client_config(&person(0x7A5), None).await;
        assert_eq!(settings.model, None);
        assert_eq!(settings.provider, None);
        assert_eq!(
            settings.reason.as_deref(),
            Some(no_key_message("anthropic or openai").as_str())
        );
        let chat = providers
            .chat(
                &person(0x7A5),
                None,
                &HeaderMap::new(),
                Bytes::from_static(b"{}"),
            )
            .await;
        assert_eq!(chat.status(), StatusCode::FORBIDDEN);
    }

    /// End to end: the IDE's chat reaches the chosen provider's
    /// OpenAI-compatible endpoint with the caller's key as a bearer, the
    /// provider's chat model in the body, and nothing of Studio's token.
    #[tokio::test]
    async fn the_chat_reaches_the_provider_on_the_callers_key() {
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let address = serve(stand_in(
            seen.clone(),
            "/v1/chat/completions",
            "data: [DONE]\n\n",
        ))
        .await;
        let providers = providers_with(
            vec![stand_in_provider("anthropic", address)],
            Keys::of(&[(0x7A5, "anthropic", None, "sk-ant-vasil")]),
            true,
        );
        let mut incoming = HeaderMap::new();
        incoming.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer studio-token"),
        );
        let answer = providers
            .chat(
                &person(0x7A5),
                None,
                &incoming,
                Bytes::from_static(br#"{"model":"studio-llm","stream":true}"#),
            )
            .await;
        assert_eq!(answer.status(), StatusCode::OK);
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].1.as_deref(), Some("Bearer sk-ant-vasil"));
        let body: serde_json::Value = serde_json::from_str(&seen[0].2).unwrap();
        assert_eq!(body["model"], "claude-sonnet-5-5");
        assert_eq!(body["stream"], true);
        // A stream reports its tokens only when asked (issue #781).
        assert_eq!(body["stream_options"]["include_usage"], true);
    }

    /// What every recorded call was: kept by a recorder a test can read.
    #[derive(Default)]
    struct Recorded(Mutex<Vec<(Uuid, UsageRecord)>>);

    #[async_trait]
    impl studio_kit_ports::metering::UsageRecorder for Recorded {
        async fn record(
            &self,
            ctx: &SecurityContext,
            records: Vec<UsageRecord>,
        ) -> anyhow::Result<()> {
            let mut kept = self.0.lock().unwrap();
            kept.extend(records.into_iter().map(|r| (ctx.subject_tenant_id(), r)));
            Ok(())
        }
    }

    /// End to end: an agent's streamed call through a workspace is recorded
    /// once its answer has gone by — the tokens the provider reported, the
    /// model that answered, the caller, the workspace, and that the key was
    /// the caller's own. The answer reaches the caller unchanged.
    #[tokio::test]
    async fn a_call_through_a_workspace_is_recorded_with_what_it_used() {
        const ANSWER: &str = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-sonnet-5-5\",\"usage\":{\"input_tokens\":12,\"cache_read_input_tokens\":40,\"output_tokens\":1}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":7}}\n\n";
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let address = serve(stand_in(seen.clone(), "/v1/messages", ANSWER)).await;
        let ws = Uuid::from_u128(0xD2);
        let recorded = Arc::new(Recorded::default());
        let mut providers = providers_with(
            vec![stand_in_provider("anthropic", address)],
            Keys::of(&[(0x7A5, "anthropic", Some(ws), "sk-ant-vasil")]),
            true,
        );
        providers.usage = Usage::fixed(recorded.clone());

        let request = Request::builder()
            .method("POST")
            .uri("/v1/messages")
            .body(Body::from(r#"{"model":"claude-sonnet-5-5","stream":true}"#))
            .unwrap();
        let answer = providers
            .forward(
                &person(0x7A5),
                Some(ws),
                "anthropic",
                "v1/messages",
                request,
            )
            .await;
        assert_eq!(answer.status(), StatusCode::OK);
        let body = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, ANSWER.as_bytes());

        // Recorded in the background once the stream ended.
        for _ in 0..50 {
            if !recorded.0.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let kept = recorded.0.lock().unwrap();
        assert_eq!(kept.len(), 1);
        let (recorder_tenant, record) = &kept[0];
        // Recorded as the caller acting in the workspace, which the PDP
        // admits; their home tenant may not be the workspace's organization.
        assert_eq!(*recorder_tenant, ws);
        assert_eq!(record.tenant_id, ws);
        assert_eq!(record.person_id, Some(Uuid::from_u128(0x7A5)));
        assert_eq!(record.payer, Payer::Personal);
        assert_eq!(record.item, "claude-sonnet-5-5");
        assert_eq!(
            record.tokens,
            TokenCounts {
                input: 12,
                output: 7,
                cache_read: 40,
                cache_write: 0
            }
        );
    }

    /// A read through the passthrough is not a model call and costs nothing.
    #[tokio::test]
    async fn a_read_is_not_recorded() {
        let address = serve(axum::Router::new().route(
            "/v1/models",
            axum::routing::get(|| async { r#"{"data":[],"usage":{"input_tokens":9}}"# }),
        ))
        .await;
        let recorded = Arc::new(Recorded::default());
        let mut providers = providers_with(
            vec![stand_in_provider("anthropic", address)],
            Keys::of(&[(0x7A5, "anthropic", None, "sk-ant-vasil")]),
            true,
        );
        providers.usage = Usage::fixed(recorded.clone());
        let request = Request::builder()
            .method("GET")
            .uri("/v1/models")
            .body(Body::empty())
            .unwrap();
        let answer = providers
            .forward(&person(0x7A5), None, "anthropic", "v1/models", request)
            .await;
        let _ = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(recorded.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_chat_body_that_is_not_an_object_is_refused() {
        assert_eq!(with_model(b"[1]", "m"), None);
        assert_eq!(with_model(b"nope", "m"), None);
        assert!(with_model(br#"{"model":"x"}"#, "m").is_some());
    }

    /// What the stand-in provider saw of a key test: `x-api-key`,
    /// `anthropic-version`, `authorization`.
    type SeenProbe = Arc<Mutex<Vec<(Option<String>, Option<String>, Option<String>)>>>;

    /// A stand-in provider whose `/v1/models` accepts only `sk-good`.
    async fn models_stub(seen: SeenProbe) -> String {
        let upstream = axum::Router::new().route(
            "/v1/models",
            axum::routing::get(move |headers: HeaderMap| {
                let seen = seen.clone();
                async move {
                    let h = |n: &str| {
                        headers
                            .get(n)
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned)
                    };
                    let key = h("x-api-key");
                    seen.lock().unwrap().push((
                        key.clone(),
                        h("anthropic-version"),
                        h("authorization"),
                    ));
                    if key.as_deref() == Some("sk-good") {
                        (
                            StatusCode::OK,
                            r#"{"data":[{"id":"claude-x","display_name":"Claude X"},{"id":"claude-y"}]}"#,
                        )
                    } else {
                        (StatusCode::UNAUTHORIZED, r#"{"error":"invalid x-api-key"}"#)
                    }
                }
            }),
        );
        format!("http://{}", serve(upstream).await)
    }

    /// The connector gear's "test connection" goes out here: the key it is
    /// testing, sent the way the provider wants it, with the headers Studio's
    /// own calls carry — and the answer read as a model list.
    #[tokio::test]
    async fn a_key_test_reaches_the_provider_through_the_one_way_out() {
        let seen: SeenProbe = Arc::new(Mutex::new(vec![]));
        let base = models_stub(seen.clone()).await;
        let providers = providers_with(default_providers(), Keys::of(&[]), true);

        let models = providers
            .list_models("anthropic", Some(&base), "sk-good")
            .await
            .expect("an accepted key lists models");
        assert_eq!(
            models,
            [
                ModelInfo {
                    id: "claude-x".into(),
                    display_name: Some("Claude X".into())
                },
                ModelInfo {
                    id: "claude-y".into(),
                    display_name: None
                },
            ]
        );

        let refused = providers
            .list_models("anthropic", Some(&base), "sk-bad")
            .await
            .expect_err("a refused key is an error");
        assert!(refused.to_string().contains("401"), "{refused}");

        let seen = seen.lock().unwrap().clone();
        assert_eq!(
            seen[0],
            (Some("sk-good".into()), Some(ANTHROPIC_VERSION.into()), None)
        );
        assert_eq!(seen[1].0.as_deref(), Some("sk-bad"));
    }

    #[tokio::test]
    async fn a_key_test_for_an_unknown_provider_goes_nowhere() {
        let providers = providers_with(default_providers(), Keys::of(&[]), true);
        let error = providers
            .list_models("gemini", Some("http://127.0.0.1:9"), "sk")
            .await
            .expect_err("no such provider");
        assert!(error.to_string().contains("gemini"), "{error}");
    }

    /// A gear's in-process completion goes out on the caller's key, as the
    /// chat does, and answers the first choice's text.
    #[tokio::test]
    async fn a_completion_goes_out_on_the_callers_key() {
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let address = serve(stand_in(
            seen.clone(),
            "/v1/chat/completions",
            r#"{"choices":[{"message":{"role":"assistant","content":"{\"description\":\"d\"}"}}]}"#,
        ))
        .await;
        let providers = providers_with(
            vec![stand_in_provider("anthropic", address)],
            Keys::of(&[(0x7A5, "anthropic", None, "sk-ant-vasil")]),
            true,
        );
        let request = CompletionRequest {
            system: "answer JSON".into(),
            prompt: "describe it".into(),
            max_tokens: 100,
        };
        let done = providers
            .complete(&person(0x7A5), &request)
            .await
            .expect("an answer");
        assert_eq!(done.text, r#"{"description":"d"}"#);
        assert_eq!(done.provider, "anthropic");
        assert_eq!(done.model, "claude-sonnet-5-5");
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen[0].1.as_deref(), Some("Bearer sk-ant-vasil"));
        let body: serde_json::Value = serde_json::from_str(&seen[0].2).unwrap();
        assert_eq!(body["stream"], false);
        assert_eq!(body["messages"][1]["content"], "describe it");

        // Nobody else's key stands in for a caller without one.
        match providers.complete(&person(0xC011), &request).await {
            Err(CompletionError::NoKey(message)) => assert!(message.contains("anthropic")),
            other => panic!("expected no key, got {other:?}"),
        }
    }

    /// The keys a caller is offered come in the order a completion tries
    /// them; a chosen one is used, and a key not among them is refused
    /// before anything leaves (issue #1130).
    #[tokio::test]
    async fn a_completion_goes_out_on_the_key_the_caller_chose() {
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let answer = r#"{"choices":[{"message":{"role":"assistant","content":"ok"}}]}"#;
        let address = serve(
            stand_in(seen.clone(), "/v1/chat/completions", answer).merge(stand_in(
                seen.clone(),
                "/chat/completions",
                answer,
            )),
        )
        .await;
        let providers = providers_with(
            vec![
                stand_in_provider("anthropic", address),
                stand_in_provider("openai", address),
            ],
            Keys::of(&[
                (0x7A5, "anthropic", None, "sk-ant-stale"),
                (0x7A5, "openai", None, "sk-oai-fresh"),
            ]),
            true,
        );
        let vasil = person(0x7A5);
        let offered = providers.available_keys(&vasil).await;
        let ids: Vec<&str> = offered.iter().map(|k| k.id.as_str()).collect();
        assert_eq!(ids, ["personal:anthropic", "personal:openai"]);
        assert_eq!(offered[1].provider, "openai");
        assert_eq!(offered[1].model.as_deref(), Some("gpt-4.1-mini"));

        let request = CompletionRequest {
            system: "s".into(),
            prompt: "p".into(),
            max_tokens: 10,
        };
        // No choice: the first offered.
        let done = providers.complete(&vasil, &request).await.expect("answer");
        assert_eq!(done.provider, "anthropic");
        // The chosen one.
        let done = providers
            .complete_on(&vasil, &request, Some("personal:openai"))
            .await
            .expect("answer");
        assert_eq!(
            (done.provider.as_str(), done.model.as_str()),
            ("openai", "gpt-4.1-mini")
        );
        assert_eq!(
            seen.lock().unwrap().last().unwrap().1.as_deref(),
            Some("Bearer sk-oai-fresh")
        );
        // A key that is not theirs never goes out.
        let before = seen.lock().unwrap().len();
        for foreign in ["profile:anthropic", "00000000-0000-0000-0000-000000000bad"] {
            match providers.complete_on(&vasil, &request, Some(foreign)).await {
                Err(CompletionError::NoKey(message)) => assert!(message.contains(foreign)),
                other => panic!("expected a refusal, got {other:?}"),
            }
        }
        // Nor does somebody else's offered key stand in for a caller.
        assert!(
            providers
                .complete_on(&person(0xC011), &request, Some("personal:openai"))
                .await
                .is_err()
        );
        assert_eq!(seen.lock().unwrap().len(), before);
    }

    #[test]
    fn a_completions_text_is_its_first_choices_content() {
        assert_eq!(
            completion_text(r#"{"choices":[{"message":{"content":"hi"}}]}"#).as_deref(),
            Some("hi")
        );
        assert_eq!(
            completion_text(
                r#"{"choices":[{"message":{"content":[{"type":"text","text":"a"},{"text":"b"}]}}]}"#
            )
            .as_deref(),
            Some("ab")
        );
        assert_eq!(completion_text(r#"{"choices":[]}"#), None);
        assert_eq!(completion_text("nope"), None);
    }

    /// A guard that refuses every model but `allowed` (a stand-in for the
    /// rules a kit registers, #1223 / #1307).
    struct OnlyModel(&'static str);

    #[async_trait]
    impl studio_kit_ports::model_guard::ModelRequestGuard for OnlyModel {
        async fn check(
            &self,
            _ctx: &SecurityContext,
            request: &ModelRequest<'_>,
        ) -> anyhow::Result<studio_kit_ports::model_guard::GuardDecision> {
            Ok(if request.model == Some(self.0) {
                studio_kit_ports::model_guard::GuardDecision::Allow
            } else {
                studio_kit_ports::model_guard::GuardDecision::refuse(
                    studio_kit_ports::model_guard::MODEL_NOT_APPROVED,
                    "not approved",
                )
            })
        }
    }

    async fn error_code(answer: Response) -> (StatusCode, Option<String>) {
        let status = answer.status();
        let body = axum::body::to_bytes(answer.into_body(), 1 << 20)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        (status, v["error"]["code"].as_str().map(str::to_owned))
    }

    /// The model request hook on every route (#1223): a refused request
    /// never reaches the provider, on the agents' passthrough and on the
    /// chat; an allowed one does.
    #[tokio::test]
    async fn a_request_the_guard_refuses_never_leaves() {
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let router = stand_in(
            seen.clone(),
            "/v1/messages",
            "event: message_stop\ndata: {}\n\n",
        )
        .merge(stand_in(
            seen.clone(),
            "/v1/chat/completions",
            "data: [DONE]\n\n",
        ));
        let address = serve(router).await;
        let mut providers = providers_with(
            vec![stand_in_provider("anthropic", address)],
            Keys::of(&[(0x7A5, "anthropic", None, "sk-ant-vasil")]),
            true,
        );
        providers.guard = crate::guard::Guard::fixed(Some(Arc::new(OnlyModel("claude"))), true);
        let post = |model: &str| {
            Request::builder()
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(r#"{{"model":"{model}"}}"#)))
                .unwrap()
        };
        let refused = providers
            .forward(
                &person(0x7A5),
                None,
                "anthropic",
                "v1/messages",
                post("gpt-x"),
            )
            .await;
        assert_eq!(
            error_code(refused).await,
            (StatusCode::FORBIDDEN, Some("MODEL_NOT_APPROVED".to_owned()))
        );
        assert!(seen.lock().unwrap().is_empty(), "a refused request left");
        let allowed = providers
            .forward(
                &person(0x7A5),
                None,
                "anthropic",
                "v1/messages",
                post("claude"),
            )
            .await;
        assert_eq!(allowed.status(), StatusCode::OK);
        assert_eq!(seen.lock().unwrap().len(), 1);
        // The chat's model is the provider's chat model, which this guard
        // does not approve: refused before it leaves.
        let chat = providers
            .chat(
                &person(0x7A5),
                None,
                &HeaderMap::new(),
                Bytes::from_static(b"{}"),
            )
            .await;
        assert_eq!(
            error_code(chat).await,
            (StatusCode::FORBIDDEN, Some("MODEL_NOT_APPROVED".to_owned()))
        );
        assert_eq!(seen.lock().unwrap().len(), 1, "the refused chat left");
    }

    /// Where the edition guarantees the hook and no guard is there, nothing
    /// leaves: the agents' passthrough, the chat and Studio's own
    /// completions are refused (#1223).
    #[tokio::test]
    async fn with_the_hook_required_and_no_guard_nothing_leaves() {
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let router = stand_in(
            seen.clone(),
            "/v1/messages",
            "event: message_stop\ndata: {}\n\n",
        )
        .merge(stand_in(
            seen.clone(),
            "/v1/chat/completions",
            "data: [DONE]\n\n",
        ));
        let address = serve(router).await;
        let mut providers = providers_with(
            vec![stand_in_provider("anthropic", address)],
            Keys::of(&[(0x7A5, "anthropic", None, "sk-ant-vasil")]),
            true,
        );
        providers.guard = crate::guard::Guard::fixed(None, true);
        let request = Request::builder()
            .method("POST")
            .body(Body::from(r#"{"model":"claude"}"#))
            .unwrap();
        let agent = providers
            .forward(&person(0x7A5), None, "anthropic", "v1/messages", request)
            .await;
        assert_eq!(
            error_code(agent).await,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Some("MODEL_GUARD_MISSING".to_owned())
            )
        );
        let chat = providers
            .chat(
                &person(0x7A5),
                None,
                &HeaderMap::new(),
                Bytes::from_static(b"{}"),
            )
            .await;
        assert_eq!(chat.status(), StatusCode::SERVICE_UNAVAILABLE);
        let studio = providers
            .complete(
                &person(0x7A5),
                &CompletionRequest {
                    system: String::new(),
                    prompt: "hello".to_owned(),
                    max_tokens: 16,
                },
            )
            .await;
        assert!(
            matches!(&studio, Err(CompletionError::Failed(e)) if e.to_string().starts_with("MODEL_GUARD_MISSING")),
            "{:?}",
            studio.err().map(|e| e.to_string())
        );
        assert!(seen.lock().unwrap().is_empty(), "a request left");
    }
}
