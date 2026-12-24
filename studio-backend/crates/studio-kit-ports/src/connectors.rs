//! The connector-driver port (ADR-0079 §4): what a kit brings to stand
//! behind a kind of connection, and what it reads of connections.
//!
//! The core's studio-connector stores connections and their secrets, does
//! the sign-in and the test, and draws the form. A kit says how one provider
//! is reached and what its form asks for: it implements [`ProviderDriver`]
//! and registers it in its plugin gear's `init` with [`register_drivers`],
//! naming its instance id once with
//! `inventory::submit! { studio_kit_ports::connectors::DriverSlot { instance_id, source_host } }`
//! so studio-connector looks for it without the core naming the kit.
//!
//! [`ProviderDriver`] is the part of a driver a provider that is not a source
//! host needs: its name, its hosts, its form and its test, and, for one that
//! is signed in to (Constructor Research, ADR-0049 §1), the sign-in through
//! [`crate::oauth`] and the credential a call is made with. The core reads
//! it as one of its own drivers.
//!
//! A model provider's key is read through [`ModelKeys`], which the core's
//! studio-connector publishes on the ClientHub.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use toolkit::context::GearCtx;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/* ── What a driver is told and answers ── */

/// Everything a driver needs to reach an installation. Assembled per call by
/// the service from the stored connection plus the credstore secret; drivers
/// never see the catalogue and never cache credentials.
#[derive(Debug, Clone)]
pub struct ConnectionAuth {
    /// Installation root, e.g. `https://gitlab.example.com` or
    /// `https://api.github.com`. Trailing slashes are tolerated.
    pub base_url: String,
    /// Personal access token.
    pub token: String,
}

impl ConnectionAuth {
    /// `base_url` without trailing slashes, for safe path concatenation.
    pub fn root(&self) -> &str {
        self.base_url.trim_end_matches('/')
    }
}

/// What a provider is for. Decides which affordances the UI offers: only a
/// source host can be browsed for repositories, only a notification target
/// can be posted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorCategory {
    /// Git hosting — repositories can be listed and attached to a workspace.
    SourceCode,
    /// Model provider — the credential is handed to agents, nothing to browse.
    Ai,
    /// Chat platform — Studio posts messages into it. Nothing is read back:
    /// the credential is an egress, not a source.
    Notification,
    /// A Kubernetes cluster products are deployed into (ADR-0043). Nothing to
    /// browse: an organization's environments name it, and only the server
    /// uses its credential.
    Cluster,
    /// A repository of gears a tier's corpus is read from (ADR-0046). The
    /// connection is the repository itself; the server clones it for the
    /// Gearbox engine.
    Gears,
    /// An OCI registry a product's images and chart are pushed to and its
    /// clusters pull from (ADR-0048). Nothing to browse: an environment names
    /// it, and only the server uses its credential.
    Registry,
    /// A platform that builds and runs products on hardware it allocates
    /// (Constructor Research, ADR-0049). Signed in to, or its own key pasted.
    Compute,
    /// A service an assembly strategy runs on (ADR-0074, amendment): an
    /// organization's kit names the strategy, the connection holds the
    /// service's address and secret. Nothing to browse; only the server uses
    /// it.
    Service,
    /// A security information and event management system an organization's
    /// audit is sent to (ADR-0092 D13): its receiver's address and token.
    /// Nothing is read back; only the server uses it.
    Siem,
}

impl ConnectorCategory {
    /// What a connection's credential is called in its form: source hosts
    /// say "Personal Access Token", model providers say "API Key".
    pub fn credential_label(self) -> &'static str {
        match self {
            Self::SourceCode => "Personal Access Token (PAT)",
            Self::Ai => "API Key",
            Self::Notification => "Bot Token",
            Self::Cluster => "Service-account token",
            Self::Registry => "username:token",
            Self::Gears => "Read token",
            Self::Compute => "Signed in",
            Self::Service => "Shared secret",
            Self::Siem => "Token",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceCode => "source_code",
            Self::Ai => "ai",
            Self::Notification => "notification",
            Self::Cluster => "cluster",
            Self::Registry => "registry",
            Self::Gears => "gears",
            Self::Compute => "compute",
            Self::Service => "service",
            Self::Siem => "siem",
        }
    }
}

/// What a credential resolves to, shown after a successful test so a human can
/// confirm they pasted the one they meant to.
///
/// Source hosts answer with a username. Model providers have no account
/// endpoint at all, so their drivers put a short capability summary here
/// instead (e.g. how many models the key can see) — the honest maximum the
/// provider is willing to tell us.
#[derive(Debug, Clone)]
pub struct DriverIdentity {
    pub account: String,
    pub display_name: Option<String>,
    /// The account's picture, when the provider serves one with the
    /// identity (GitLab's `/user` does). Shown beside the account so a
    /// person recognises it; never fetched by Studio itself.
    pub avatar_url: Option<String>,
    /// What else the test looked at, beside the credential working: a
    /// cluster's rights the bootstrap manifest gives (ADR-0043). Reported,
    /// never a failed test. Empty for most providers.
    pub checks: Vec<DriverCheck>,
}

/// One thing a connection test looked at, and what it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverCheck {
    /// What was asked, in a sentence's words: `create namespaces`.
    pub name: String,
    /// Whether it holds.
    pub ok: bool,
    /// Why it does not, or what to do; empty when it holds.
    pub detail: String,
}

/// What a URL is allowed to point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRule {
    /// Exactly these hosts, or a subdomain of one. For a provider with no
    /// self-hosted form, anything else is a typo at best.
    OneOf(&'static [&'static str]),
    /// Any public host: the provider can be self-hosted, so the deployment's
    /// own installation is the normal case.
    AnyPublic,
    /// A container registry: [`HostRule::AnyPublic`], and over `http://`
    /// exactly the `host:port` a local stand lists in
    /// `STUDIO_PLAIN_HTTP_REGISTRIES` (its anonymous registry, no TLS).
    Registry,
    /// A self-hostable git host: [`HostRule::AnyPublic`], and over `http://`
    /// exactly the `host:port` a local stand lists in
    /// `STUDIO_PLAIN_HTTP_GIT_HOSTS` (its Gitea, no TLS).
    GitHost,
}

/// What kind of input a form field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// One line of text.
    Text,
    /// A credential: hidden while typed, never shown back.
    Secret,
    /// An address.
    Url,
    /// One of [`FormField::choices`] (a model gateway's API flavour).
    Select,
}

impl FieldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Secret => "secret",
            Self::Url => "url",
            Self::Select => "select",
        }
    }
}

/// One field of the form a connection is made with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    /// Where the value goes: [`FormField::BASE_URL`], [`FormField::TOKEN`],
    /// or else the name of one of the connection's options.
    pub name: String,
    /// What the field is called above it.
    pub label: String,
    pub kind: FieldKind,
    /// Whether the connection cannot be saved without it.
    pub required: bool,
    /// A sentence beside the field; empty when there is none.
    pub hint: String,
    /// What the empty field shows.
    pub placeholder: String,
    /// A shape the value comes in that a client may help with: `kubeconfig`
    /// (a file or pasted YAML whose cluster server is the address).
    pub format: Option<&'static str>,
    /// A regular expression the whole value matches.
    pub pattern: Option<&'static str>,
    pub max_length: Option<u32>,
    /// A [`FieldKind::Select`]'s choices: value, then label.
    pub choices: Vec<(String, String)>,
}

impl FormField {
    /// The field whose value is the connection's address.
    pub const BASE_URL: &'static str = "base_url";
    /// The field whose value is the connection's credential.
    pub const TOKEN: &'static str = "token";

    fn new(name: &str, label: &str, kind: FieldKind) -> Self {
        Self {
            name: name.to_owned(),
            label: label.to_owned(),
            kind,
            required: false,
            hint: String::new(),
            placeholder: String::new(),
            format: None,
            pattern: None,
            max_length: None,
            choices: Vec::new(),
        }
    }

    /// The address, offered with the provider's default: required when it
    /// has none.
    pub fn base_url(default_base_url: &str) -> Self {
        Self {
            required: default_base_url.is_empty(),
            placeholder: default_base_url.to_owned(),
            ..Self::new(Self::BASE_URL, "Instance URL", FieldKind::Url)
        }
    }

    /// The credential.
    pub fn token(label: &str, placeholder: &str, required: bool) -> Self {
        Self {
            required,
            placeholder: placeholder.to_owned(),
            ..Self::new(Self::TOKEN, label, FieldKind::Secret)
        }
    }

    /// One of the connection's options.
    pub fn option(name: &str, label: &str, kind: FieldKind) -> Self {
        Self::new(name, label, kind)
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn hint(mut self, hint: &str) -> Self {
        self.hint = hint.to_owned();
        self
    }

    pub fn placeholder(mut self, placeholder: &str) -> Self {
        self.placeholder = placeholder.to_owned();
        self
    }

    /// A [`FieldKind::Select`]'s choices: value, then label.
    pub fn choices(mut self, choices: &[(&str, &str)]) -> Self {
        self.choices = choices
            .iter()
            .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
            .collect();
        self
    }

    pub fn format(mut self, format: &'static str) -> Self {
        self.format = Some(format);
        self
    }

    pub fn pattern(mut self, pattern: &'static str) -> Self {
        self.pattern = Some(pattern);
        self
    }

    pub fn max_length(mut self, max_length: u32) -> Self {
        self.max_length = Some(max_length);
        self
    }
}

/// Who may hold a connection of a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// The organization or a person: the form offers both.
    Any,
    /// Only the organization uses it (a cluster, a registry, a service): a
    /// person's own profile does not offer it, and the form starts there.
    Organization,
    /// A person's own account (one signed in to): the form starts there.
    Personal,
}

impl Holder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Organization => "organization",
            Self::Personal => "personal",
        }
    }
}

/// Who may hold a connection of a provider unless its driver says otherwise:
/// a signed-in account is a person's own, and what only the server uses (a
/// cluster, a registry, a service) is the organization's. The core's drivers
/// and a kit's ([`ProviderDriver::holder`]) default to it alike.
pub fn default_holder(category: ConnectorCategory, signs_in: bool) -> Holder {
    if signs_in {
        return Holder::Personal;
    }
    match category {
        ConnectorCategory::Cluster
        | ConnectorCategory::Registry
        | ConnectorCategory::Service
        | ConnectorCategory::Siem => Holder::Organization,
        _ => Holder::Any,
    }
}

/* ── Signing in (ADR-0049 §1) ── */

/// The credential one call is made with ([`ProviderDriver::access_token`]).
pub struct AccessToken {
    pub token: String,
    /// A replacement for the stored credential, when the provider rotated it.
    pub rotated: Option<String>,
}

/// What a finished sign-in is kept as ([`ProviderDriver::signed_in`]).
pub struct SignedIn {
    /// The credential stored for the connection.
    pub stored: String,
    /// The credential the connection is tested with right away.
    pub token: String,
}

/// What a provider that is not signed in to answers a sign-in with: its
/// credential is pasted.
pub fn not_signed_in(display_name: &str) -> anyhow::Error {
    anyhow::anyhow!("{display_name} is not signed in to -- its credential is pasted")
}

/// What a connection keeps from a sign-in's tokens unless its driver says
/// otherwise: the refresh token, traded for an access token on every use. A
/// sign-in that gave none is refused, in `display_name`'s words.
pub fn keep_refresh_token(
    display_name: &str,
    tokens: crate::oauth::Tokens,
) -> anyhow::Result<SignedIn> {
    let Some(refresh) = tokens.refresh_token.filter(|t| !t.is_empty()) else {
        return Err(anyhow::anyhow!(
            "{display_name} gave no lasting sign-in (no refresh token); its client needs \
             the offline_access scope"
        ));
    };
    Ok(SignedIn {
        stored: refresh,
        token: tokens.access_token,
    })
}

/* ── The connections, as a kit reads and checks them ── */

/// The provider key of a Constructor Research connection (ADR-0049).
pub const RESEARCH_PROVIDER: &str = "research";

/// How long an access key Studio makes for a Research connection lasts: a
/// sign-in runs out after it (ADR-0049 §1).
pub const RESEARCH_KEY_LIFETIME_DAYS: i64 = 90;

/// A connection as the catalogue keeps it, never its credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub id: Uuid,
    /// The driver key: `kubernetes`, `registry`, `research`, `github`, …
    pub provider: String,
    pub label: String,
    /// `personal` | `workspace` | `organization`.
    pub scope: String,
    pub base_url: String,
    pub created_at_epoch_secs: u64,
    /// The tenant whose catalogue it was found in.
    pub located: Uuid,
    /// The tenant that holds it: its owner, else where it was found.
    pub holder: Uuid,
}

/// The connections of every tenant, as a kit's gear reads and checks them
/// (#1201): published on the ClientHub by the core's studio-connector, which
/// keeps them and their secrets. A kit gets a connection's address and
/// credential only through [`Self::open`], read as a caller; a clone through
/// one goes through [`crate::git::GitConnections`].
#[async_trait]
pub trait ConnectionCatalog: Send + Sync + 'static {
    /// Connection `id`, looked for from `from` up its tenant tree, as `ctx`
    /// reads the catalogue; `None` when it is not there for that caller.
    async fn find(&self, ctx: &SecurityContext, from: Uuid, id: Uuid) -> Option<ConnectionInfo>;

    /// The caller's own newest `provider` connection, looked for from each
    /// of `from` in turn (nearest tenant first).
    async fn own(
        &self,
        ctx: &SecurityContext,
        from: &[Uuid],
        provider: &str,
    ) -> Option<ConnectionInfo>;

    /// Whether a connection found in `tenant` and held by `holder` may be used
    /// for `scope`: only one held by `scope`'s organization, one of its
    /// workspaces or one of its projects. `Err` says why not, in words.
    async fn check_owned(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
        tenant: Uuid,
        holder: Option<Uuid>,
    ) -> Result<(), String>;

    /// Connection `id`, looked up from `tenant` and read with `ctx`, with its
    /// address and credential: or why it cannot be used (not there, not the
    /// caller's, its token unreadable).
    async fn open(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
    ) -> anyhow::Result<(ConnectionInfo, ConnectionAuth)>;

    /// The connections the catalogue lists from `tenant` (its own, else the
    /// nearest tenant above it that keeps one), read as `ctx`, each with its
    /// options: what a gear picks one connection of a kind by (an
    /// `assembly-service` connection's `strategy`,
    /// [`crate::assembly::SERVICE_STRATEGY_OPTION`]). Provided as none, so a
    /// catalogue written before it still builds.
    async fn list(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Vec<(ConnectionInfo, BTreeMap<String, String>)>> {
        let _ = (ctx, tenant);
        Ok(Vec::new())
    }
}

/* ── A provider's driver ── */

/// A kit's driver of one provider whose credential is a pasted key or a
/// sign-in: what studio-connector asks of it. Each method's default is the
/// one the core gives its own drivers.
#[async_trait]
pub trait ProviderDriver: Send + Sync + 'static {
    /// Stable provider key used in the API and the UI (`anthropic`).
    fn provider(&self) -> &'static str;

    /// Human label for the provider picker.
    fn display_name(&self) -> &'static str;

    /// The provider's mark beside its name, as one SVG document
    /// (`<svg xmlns=… viewBox=…>…</svg>`, drawn in `currentColor`): the kit
    /// keeps its provider's brand art (ADR-0079), the core draws it as an
    /// image, never as markup. `None`: a client's own glyph, or its generic
    /// one.
    fn icon(&self) -> Option<&'static str> {
        None
    }

    /// Default installation root, offered as a placeholder in the UI. Empty
    /// when there is none: a connection then has to name its address.
    fn default_base_url(&self) -> &'static str;

    /// What a configured address for this provider may point at: a provider
    /// with exactly one set of endpoints pins them ([`HostRule::OneOf`]).
    fn base_url_rule(&self) -> HostRule {
        HostRule::AnyPublic
    }

    /// What this provider is for.
    fn category(&self) -> ConnectorCategory;

    /// Label for the credential field.
    fn credential_label(&self) -> &'static str {
        self.category().credential_label()
    }

    /// Placeholder hinting at the credential's shape (`sk-ant-…`).
    fn credential_hint(&self) -> &'static str {
        ""
    }

    /// Whether a connection may be stored and tested without a credential:
    /// a receiver the driver reaches by its address alone (a syslog receiver
    /// over TLS). Every other kind needs one. A driver that answers `true`
    /// leaves the credential out of its [`form_fields`](Self::form_fields)
    /// or marks it not required.
    fn token_optional(&self) -> bool {
        false
    }

    /// The connection's options as they are stored, from what was given,
    /// or why they are refused. A driver that takes none refuses any.
    fn check_options(
        &self,
        _base_url: &str,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        match options.keys().next() {
            Some(k) => Err(anyhow::anyhow!(
                "a {} connection takes no options (`{k}` was given)",
                self.display_name()
            )),
            None => Ok(Default::default()),
        }
    }

    /// The form a connection of this provider is made with, in the order a
    /// client draws it: by default the address and the credential.
    fn form_fields(&self) -> Vec<FormField> {
        vec![
            FormField::base_url(self.default_base_url()),
            FormField::token(self.credential_label(), self.credential_hint(), true),
        ]
    }

    /// Who may hold a connection of this provider ([`default_holder`]).
    fn holder(&self) -> Holder {
        default_holder(self.category(), self.signs_in())
    }

    /// Whether the [holder](Self::holder) is the only one: the form then
    /// offers no choice.
    fn holder_fixed(&self) -> bool {
        false
    }

    /* ── Signing in (ADR-0049 §1) ──
     *
     * A provider whose credential is obtained by sending the person to its
     * identity provider ([`crate::oauth`]), rather than pasted. The core keeps
     * the state between the two halves and stores what comes back; the driver
     * knows the provider's client and its endpoints. Defaulted to "pasted",
     * so a driver that is not signed in to implements none of it.
     */

    /// Whether a connection is made by signing in rather than by pasting a
    /// credential.
    fn signs_in(&self) -> bool {
        false
    }

    /// Whether a connection may be made with a pasted credential: every
    /// provider that does not sign in, and one that signs in whose own access
    /// key is a credential a call is made with as it is.
    fn takes_pasted_key(&self) -> bool {
        !self.signs_in()
    }

    /// Refuse a pasted credential that cannot be this provider's, in a
    /// sentence a person can act on, before it is tested.
    fn check_pasted_key(&self, token: &str) -> anyhow::Result<()> {
        let _ = token;
        Ok(())
    }

    /// Where to send the person to sign in, bound to `state` and the PKCE
    /// challenge, and the callback they come back to: `redirect_uri` when the
    /// portal named one this driver allows, its default when it named none.
    fn sign_in_url(
        &self,
        state: &str,
        pkce: &crate::oauth::Pkce,
        redirect_uri: Option<&str>,
    ) -> anyhow::Result<(String, String)> {
        let _ = (state, pkce, redirect_uri);
        Err(not_signed_in(self.display_name()))
    }

    /// The code the identity provider sent back, for tokens. `redirect_uri` is
    /// the callback [`Self::sign_in_url`] chose.
    async fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> anyhow::Result<crate::oauth::Tokens> {
        let _ = (code, verifier, redirect_uri);
        Err(not_signed_in(self.display_name()))
    }

    /// What the connection keeps from a sign-in's tokens
    /// ([`keep_refresh_token`]). `base_url` is the connection's address.
    async fn signed_in(
        &self,
        base_url: &str,
        tokens: crate::oauth::Tokens,
    ) -> anyhow::Result<SignedIn> {
        let _ = base_url;
        keep_refresh_token(self.display_name(), tokens)
    }

    /// The credential a call is made with, from the one stored: a pasted
    /// credential is both.
    async fn access_token(&self, stored: &str) -> anyhow::Result<AccessToken> {
        Ok(AccessToken {
            token: stored.to_owned(),
            rotated: None,
        })
    }

    /// Whether the credential works, and what it reaches.
    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity>;

    /// [`Self::test`] with the connection's options, for a provider whose
    /// options change what a test asks.
    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        _options: &BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        self.test(auth).await
    }
}

/// A driver instance id a kit's plugin gear registers its drivers under.
/// studio-connector resolves every submitted slot beside its own drivers';
/// one whose plugin is not linked yields no driver.
pub struct DriverSlot {
    /// Derived from the connector plugin contract
    /// (`cf.studio.connector.plugin.v1~`).
    pub instance_id: &'static str,
    /// The driver is a source host's: a Git host with repositories, issues
    /// and pull requests, which the core's repository reads look up beside
    /// its own (GitHub, GitLab, Bitbucket). A model provider's or a
    /// cluster's is not.
    pub source_host: bool,
}

inventory::collect!(DriverSlot);

/// The submitted slots' instance ids, sorted.
pub fn slots() -> Vec<&'static str> {
    sorted(inventory::iter::<DriverSlot>.into_iter())
}

/// The instance ids of the slots marked [`DriverSlot::source_host`], sorted.
pub fn source_host_slots() -> Vec<&'static str> {
    sorted(
        inventory::iter::<DriverSlot>
            .into_iter()
            .filter(|s| s.source_host),
    )
}

fn sorted<'a>(slots: impl Iterator<Item = &'a DriverSlot>) -> Vec<&'static str> {
    let mut ids: Vec<&'static str> = slots.map(|s| s.instance_id).collect();
    ids.sort_unstable();
    ids
}

/// What registering drivers returns.
pub type Registering<'a> = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'a>>;

/// How the core registers a kit's drivers, submitted once, by the core:
/// `inventory::submit! { DriverRegistrar { register } }`.
#[allow(clippy::type_complexity)] // the signature is the port: one place, read once
pub struct DriverRegistrar {
    /// Publish the plugin's instance document and its drivers under
    /// `instance_id`, for the `vendor` studio-connector selects drivers by.
    pub register: for<'a> fn(
        &'a GearCtx,
        &'a str,
        &'a str,
        i16,
        Vec<Arc<dyn ProviderDriver>>,
    ) -> Registering<'a>,
}

inventory::collect!(DriverRegistrar);

/// Register a plugin's drivers under its one instance id, each of its own
/// provider; the first is what the id resolves to alone. None: nothing is
/// registered. A build that links no core registers nothing.
pub async fn register_drivers(
    ctx: &GearCtx,
    instance_id: &str,
    vendor: &str,
    priority: i16,
    drivers: Vec<Arc<dyn ProviderDriver>>,
) -> anyhow::Result<()> {
    match inventory::iter::<DriverRegistrar>.into_iter().next() {
        Some(core) => (core.register)(ctx, instance_id, vendor, priority, drivers).await,
        None => {
            tracing::warn!(
                instance_id,
                "no connector core in this build: drivers not registered"
            );
            Ok(())
        }
    }
}

/// [`register_drivers`] for one driver.
pub async fn register_driver(
    ctx: &GearCtx,
    instance_id: &str,
    vendor: &str,
    priority: i16,
    driver: Arc<dyn ProviderDriver>,
) -> anyhow::Result<()> {
    register_drivers(ctx, instance_id, vendor, priority, vec![driver]).await
}

/* ── A model provider's key ── */

/// Whether an AI connection answers for a model key: its provider, then its
/// options.
pub type ModelKeyAccepts<'a> = dyn Fn(&str, &BTreeMap<String, String>) -> bool + Send + Sync + 'a;

/// Which AI connections a model key may come from ([`ModelKeys`]).
pub struct ModelKeyQuery<'a> {
    pub accepts: &'a ModelKeyAccepts<'a>,
    /// Providers whose organization connection held by the platform's root
    /// answers for every organization when nothing nearer does.
    pub platform_providers: &'a [&'a str],
}

/// A model-provider key read from an AI connection, that connection's scope
/// (`personal` | `workspace` | `organization`, or `platform` for the
/// platform's own), which connection it is (`connection_id`, `label` --
/// never the secret), and where it points: its provider, address and
/// options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelKey {
    pub token: String,
    pub scope: String,
    pub connection_id: Uuid,
    pub label: String,
    pub provider: String,
    pub base_url: String,
    pub options: BTreeMap<String, String>,
}

/// The model-provider keys a caller reaches through AI connections,
/// published on the ClientHub by the core's studio-connector.
#[async_trait]
pub trait ModelKeys: Send + Sync {
    /// The nearest AI connection's key `ctx` reaches from `workspace` (else
    /// its home) that `wanted` accepts: personal, then workspace, then
    /// organization, then the platform's for `wanted.platform_providers`.
    async fn model_key_for(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        wanted: &ModelKeyQuery<'_>,
    ) -> Option<ModelKey>;

    /// Every such key, in the same order.
    async fn model_keys_for(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        wanted: &ModelKeyQuery<'_>,
    ) -> Vec<ModelKey>;
}

/* ── Whose connection a tenant may use ── */

/// The platform's (root) tenant -- the same id studio-user and the
/// organizations gear name the root by.
pub const PLATFORM_ROOT_TENANT: Uuid = Uuid::from_u128(1);

/// The machine-readable reason a use of a connection the organization does
/// not own is refused with (400, `failed_precondition`).
pub const CONNECTION_NOT_OWNED: &str = "CONNECTION_NOT_OWNED";

/// What a person can do about a repository refused for its connection.
pub const NOT_OWNED_HINT: &str = "The project's connection belongs to the platform or another tenant, not to this organization; connect the repository with an organization-scope connection of your own.";

/// Who holds a refused connection, as a message says it.
pub fn whose(holder: Uuid) -> String {
    if holder == PLATFORM_ROOT_TENANT {
        "the platform's root".to_owned()
    } else {
        format!("tenant {holder}")
    }
}

/// A use of a connection held outside the organization, refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotOwned {
    /// The tenant holding the connection.
    pub holder: Uuid,
    /// The organization the use was for.
    pub organization: Uuid,
}

impl std::fmt::Display for NotOwned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the connection is held by {}, outside organization {}: an organization writes and reads only through a connection held by itself, one of its workspaces or one of its projects. Connect the repository with an organization-scope connection of your own.",
            whose(self.holder),
            self.organization
        )
    }
}

impl std::error::Error for NotOwned {}

/// The tenant tree as the caller reads it.
#[async_trait]
pub trait Tree: Send + Sync {
    /// `tenant`'s parent: `Some(None)` for a tenant with none, `None` when it
    /// cannot be read.
    async fn parent_of(&self, tenant: Uuid) -> Option<Option<Uuid>>;
}

/// Whether `tenant` is `org` or below it. Fails closed: a tenant whose
/// ancestry cannot be read, the platform's root (unless it is `org`) and
/// anything above `org` are not within it.
pub async fn within(org: Uuid, tenant: Uuid, tree: &dyn Tree) -> bool {
    if tenant == org {
        return true;
    }
    if tenant == PLATFORM_ROOT_TENANT {
        return false;
    }
    // Project -> workspace -> organization: nothing Studio keeps is deeper.
    let mut current = tenant;
    for _ in 0..4 {
        match tree.parent_of(current).await {
            Some(Some(p)) if p == org => return true,
            Some(Some(p)) if p == PLATFORM_ROOT_TENANT => return false,
            Some(Some(p)) => current = p,
            _ => return false,
        }
    }
    false
}
