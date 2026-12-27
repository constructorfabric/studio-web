//! REST surface for connections.
//!
//! Tokens are write-only: they arrive on create and never come back out. What
//! a client gets is the connection record plus, on create and test, the
//! identity the provider reported for that credential — enough to confirm the
//! right token was pasted without ever echoing it. That holds for a webhook
//! URL too, which is a credential and not a location: it is stored in
//! credstore like any other secret and never appears in a response.
//!
//! Beyond the catalogue, the routes are the capabilities of whatever provider
//! a connection points at: `…/repositories` for a source host, `…/targets` and
//! `…/messages` for a chat platform. A route asked of the wrong kind of
//! connection answers with the driver's own refusal rather than an empty
//! result, so "Slack has no repositories" comes back as a failed-precondition
//! violation with that sentence in it.
//!
//! `…/sources/{source}/…` is a project's repository rather than a connection:
//! the IDE knows a repository by its checkout directory and the project it
//! belongs to, never by a connection id, and it holds no provider token. So
//! those routes find the source in the project's config, read as the caller,
//! and act with the source's own connection.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::{Extension, Router};
use serde::Deserialize;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::driver::{DriverIdentity, NotifyMessage, NotifyTarget, RemoteRepo};
#[cfg(feature = "graph")]
use super::graph_sync::SyncOutcome;
#[cfg(feature = "graph")]
use super::graph_sync_task::{SyncPayload, TASK_TYPE as GRAPH_SYNC_TASK_TYPE};
use super::service::{
    Connection, ConnectionEdit, ConnectorService, FileWrite, NewConnection, NewSignIn,
    PublishOutcome, PullRequestIntent, SourcePullRequest, SourceRefusal, SourceSharing,
};
#[cfg(feature = "graph")]
use graph_storage_sdk::GraphStorageClientV1;
#[cfg(feature = "graph")]
use toolkit::client_hub::{ClientHub, ClientScope};

/// Errors attributable to a connection as a resource.
#[resource_error(gts_id!("cf.studio.connector.connection.v1~"))]
pub struct StudioConnectorError;

/// Service handle. `None` = the gear booted without its dependencies (no
/// driver plugin linked, or account-management unavailable): routes stay
/// mounted and answer 503 with the reason.
#[derive(Clone)]
pub struct Connectors(pub Option<Arc<ConnectorService>>);

impl Connectors {
    fn get(&self) -> ApiResult<&Arc<ConnectorService>> {
        self.0.as_ref().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail(
                    "source connectors are not available in this deployment \
                     (no connector driver plugin is registered)",
                )
                .create()
        })
    }
}

/// Knowledge-graph sink. `None` = the graph-storage gear did not publish its
/// client, so the sync route answers 503 instead of 500 on a missing
/// dependency.
///
/// The identity gear's person resolver, for the personal-connection edit guard.
///
/// `None` when studio-user is inert (no database configured): the guard then
/// falls back to comparing sign-in methods, which is stricter, never looser.
#[derive(Clone)]
pub struct People(pub Option<Arc<dyn crate::user_profile::PersonResolver>>);

/// studio-user's answer to "is this person a platform administrator", for the
/// `platform_auth` guard (#1094). `None` when studio-user is not in this
/// deployment, and then nobody may turn `platform_auth` on or off.
#[derive(Clone)]
pub struct Admins(pub Option<Arc<dyn crate::user_profile::OrganizationReader>>);

/// The reason a caller who is not a platform administrator is refused a
/// `platform_auth` change with (403), for the screen to say so.
pub const PLATFORM_ADMIN_REQUIRED: &str = "PLATFORM_ADMIN_REQUIRED";

/// A refused create or edit: 403 when it was the `platform_auth` guard, 400
/// in the provider's own words for everything else.
fn connection_write_error(e: &anyhow::Error) -> CanonicalError {
    if e.downcast_ref::<super::service::PlatformAuthRefused>()
        .is_some()
    {
        return StudioConnectorError::permission_denied()
            .with_reason(PLATFORM_ADMIN_REQUIRED)
            .create();
    }
    if let Some(refused) = catalogue_refused(e) {
        return refused;
    }
    StudioConnectorError::invalid_argument()
        .with_constraint(format!("{e:#}"))
        .create()
}

/// The reason a catalogue refused to the caller is answered with (403).
pub const CATALOGUE_REFUSED: &str = "CONNECTION_CATALOGUE_REFUSED";

/// A catalogue the caller may not read or write: a tenant they do not reach
/// is not found (404), as account-management answers it, and a refusal is
/// forbidden (403). Neither is the server's fault.
fn catalogue_refused(e: &anyhow::Error) -> Option<CanonicalError> {
    let refusal = super::service::catalogue_refusal(e)?;
    Some(match refusal {
        CanonicalError::NotFound { .. } => {
            StudioConnectorError::not_found("No connection catalogue for this tenant")
                .with_resource("connection-catalogue".to_owned())
                .create()
        }
        _ => StudioConnectorError::permission_denied()
            .with_reason(CATALOGUE_REFUSED)
            .create(),
    })
}

/// A list that failed: a refusal as [`catalogue_refused`] says, anything else
/// the server's.
fn connection_read_error(e: &anyhow::Error) -> CanonicalError {
    catalogue_refused(e).unwrap_or_else(|| CanonicalError::internal(format!("{e:#}")).create())
}

/// The type exists in both builds so `register_routes` keeps one signature;
/// without the `graph` feature it carries nothing and no route reads it.
#[cfg(feature = "graph")]
#[derive(Clone)]
pub struct GraphSink {
    client: Option<Arc<dyn GraphStorageClientV1>>,
    /// Resolves the task queue per request. An import is a run now, and both
    /// the enqueue and the poll endpoint read through here — lazily, so this
    /// gear does not care whether `studio-tasks` initialized first.
    hub: Arc<ClientHub>,
}

#[cfg(not(feature = "graph"))]
#[derive(Clone)]
pub struct GraphSink;

#[cfg(feature = "graph")]
impl GraphSink {
    pub fn new(client: Option<Arc<dyn GraphStorageClientV1>>, hub: Arc<ClientHub>) -> Self {
        Self { client, hub }
    }

    fn get(&self) -> ApiResult<&Arc<dyn GraphStorageClientV1>> {
        self.client.as_ref().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail("the knowledge graph is not available in this deployment")
                .create()
        })
    }

    fn queue(&self) -> ApiResult<Arc<dyn crate::tasks::TaskQueue>> {
        self.hub
            .get_scoped::<dyn crate::tasks::TaskQueue>(&ClientScope::gts_id(
                crate::tasks::TASK_QUEUE_INSTANCE_ID,
            ))
            .map_err(|_| {
                CanonicalError::service_unavailable()
                    .with_detail(
                        "repository imports are not available in this deployment \
                         (studio-tasks has no database configured)",
                    )
                    .create()
            })
    }
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/* ── DTOs ── */

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProviderDto {
    /// Stable key used when creating a connection.
    pub provider: String,
    pub display_name: String,
    /// The provider's mark, one SVG document drawn in `currentColor`, when
    /// its driver brings one (a kit's provider). A client draws it as an
    /// image, never as markup; absent: the client's own glyph.
    #[serde(default)]
    pub icon: Option<String>,
    /// Suggested installation root for the form.
    pub default_base_url: String,
    /// GTS instance id of the driver plugin serving this provider.
    pub instance_id: String,
    /// `source_code` (repositories can be browsed) | `ai` (credential only) |
    /// `notification` (messages can be posted).
    pub category: String,
    /// Label the UI should put above the credential field.
    pub credential_label: String,
    /// Placeholder for the credential field.
    pub credential_hint: String,
    /// `notification` providers only: `true` when the credential itself fixes
    /// the channel — an incoming webhook — so a client should offer no channel
    /// picker and send no `target`.
    pub fixed_target: bool,
    /// `true` when a connection may be stored without a credential: a public
    /// gear repository.
    pub token_optional: bool,
    /// `true` when a connection is made by signing in (`POST /oauth/start`)
    /// rather than with a pasted credential: Constructor Research.
    pub sign_in: bool,
    /// `true` when a connection may be made with a pasted credential
    /// (`POST /connections`). Every provider that does not sign in; one that
    /// does when it also takes its own access key, so a client offers both:
    /// Constructor Research takes an `rk-` key a member made in Research.
    pub pasted_key: bool,
    /// The form a connection of this provider is made with, in the order a
    /// client draws it: the address, the credential and the provider's
    /// options. A client renders it as it is, with no code per provider.
    pub fields: Vec<FormFieldDto>,
    /// Who may hold a connection: `any` (the organization or a person),
    /// `organization` (only the organization: a person's own profile does not
    /// offer it) or `personal` (a person's own account, offered first).
    pub holder: String,
    /// `true` when `holder` is the only one: the form offers no choice and
    /// sends it as the `scope`.
    pub holder_fixed: bool,
    /// Whether a repository's files can be read through a connection of it
    /// (a kit's shelf, a passport): a source host that cannot list or read
    /// files answers `false`.
    pub reads_files: bool,
}

/// One field of the form a connection is made with.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct FormFieldDto {
    /// Where the value goes: `base_url`, `token`, or else the name of one of
    /// the connection's `options`.
    pub name: String,
    /// What the field is called above it.
    pub label: String,
    /// `text` | `secret` (hidden while typed) | `url` | `select` (one of
    /// `choices`).
    pub kind: String,
    /// The connection cannot be saved without it.
    pub required: bool,
    /// A sentence beside the field; empty when there is none.
    pub hint: String,
    /// What the empty field shows.
    pub placeholder: String,
    /// A shape the value comes in that a client may help with: `kubeconfig`
    /// (a file or pasted YAML whose cluster server is the address).
    #[serde(default)]
    pub format: Option<String>,
    /// A regular expression the whole value matches.
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default)]
    pub max_length: Option<u32>,
    /// A `select`'s choices.
    #[serde(default)]
    pub choices: Vec<FieldChoiceDto>,
}

/// One choice of a `select` field.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct FieldChoiceDto {
    pub value: String,
    pub label: String,
}

impl From<super::driver::FormField> for FormFieldDto {
    fn from(f: super::driver::FormField) -> Self {
        Self {
            name: f.name,
            label: f.label,
            kind: f.kind.as_str().to_owned(),
            required: f.required,
            hint: f.hint,
            placeholder: f.placeholder,
            format: f.format.map(str::to_owned),
            pattern: f.pattern.map(str::to_owned),
            max_length: f.max_length,
            choices: f
                .choices
                .into_iter()
                .map(|(value, label)| FieldChoiceDto { value, label })
                .collect(),
        }
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProviderListDto {
    pub items: Vec<ProviderDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CreateConnectionRequest {
    /// Driver key from `GET /providers`.
    pub provider: String,
    /// Human label shown in the UI.
    pub label: String,
    /// Installation root; omitted = the provider's default.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Personal access token. Stored in credstore, never returned. Blank only
    /// for a provider whose `token_optional` is true.
    #[serde(default)]
    pub token: String,
    /// The provider's options (a gear repository's `ref` and `source_id`).
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    /// personal | workspace | organization (default: workspace).
    #[serde(default)]
    pub scope: Option<String>,
    /// Tenant the connection is attached to: an organization (inherited by all
    /// its workspaces) or one workspace. Omitted = the caller's own tenant.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub owner_tenant_id: Option<Uuid>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct StartSignInRequest {
    /// Driver key from `GET /providers`; one whose `sign_in` is true.
    pub provider: String,
    /// Human label of the connection the sign-in will make.
    pub label: String,
    /// Installation root; omitted = the provider's default.
    #[serde(default)]
    pub base_url: Option<String>,
    /// personal | workspace | organization (default: personal).
    #[serde(default)]
    pub scope: Option<String>,
    /// Tenant the connection is attached to. Omitted = the caller's own tenant.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub owner_tenant_id: Option<Uuid>,
    /// The callback page of the portal the person starts from, so the sign-in
    /// comes back there. It must be one the deployment is configured with;
    /// omitted = the configured default.
    #[serde(default)]
    pub redirect_uri: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SignInStartedDto {
    /// Where to send the person: the identity provider's sign-in page. It
    /// comes back to the portal's callback page with `state` and `code`.
    pub authorize_url: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ConfirmSignInRequest {
    /// `state` from the callback address, as the identity provider sent it.
    pub state: String,
    /// `code` from the callback address.
    pub code: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PatchConnectionRequest {
    /// New label. Omitted = unchanged.
    #[serde(default)]
    pub label: Option<String>,
    /// New installation root. Omitted = unchanged; empty string = back to the
    /// provider's default.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Replacement credential. Omitted = keep the stored one (the change is
    /// still verified against it). Never returned.
    #[serde(default)]
    pub token: Option<String>,
    /// Replacement options. Omitted = unchanged.
    #[serde(default)]
    pub options: Option<BTreeMap<String, String>>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProbeConnectionRequest {
    /// Driver key from `GET /providers`.
    pub provider: String,
    /// Installation root; omitted = the provider's default.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Credential to verify. Not stored.
    #[serde(default)]
    pub token: String,
    /// The options the connection would be saved with, so the test runs as
    /// the saved connection will. Omitted = none. Not stored.
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct IdentityDto {
    /// Account the credential belongs to, as reported by the provider.
    pub account: String,
    pub display_name: Option<String>,
    /// The account's picture, when the provider reports one.
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// What else the test looked at: for a cluster, each right the bootstrap
    /// manifest gives (ADR-0043). Reported only; the test passed regardless.
    #[serde(default)]
    pub checks: Vec<ConnectionTestCheckDto>,
}

/// One thing a connection test looked at.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConnectionTestCheckDto {
    /// `create namespaces`.
    pub name: String,
    pub ok: bool,
    /// Why it does not hold, and what to do; empty when it holds.
    pub detail: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConnectionDto {
    #[schema(value_type = String)]
    pub id: Uuid,
    /// Tenant holding this connection. Equal to the tenant being viewed for a
    /// connection of its own; an ancestor's id when it was inherited.
    #[schema(value_type = String)]
    pub owner_tenant_id: Uuid,
    pub provider: String,
    pub label: String,
    /// Account the credential belongs to, captured when it was verified.
    pub account: String,
    pub base_url: String,
    pub scope: String,
    /// credstore reference of the token — hand this to studio-session as
    /// `token_ref` instead of copying the secret around. Empty for a
    /// connection stored without a credential.
    pub secret_ref: String,
    pub created_at_epoch_secs: u64,
    /// The provider's options (a gear repository's `ref` and `source_id`).
    pub options: BTreeMap<String, String>,
    /// Whether the caller created it, under any of their sign-ins: a person's
    /// own connections are listed on their profile, a tenant's shared ones on
    /// the tenant. The creator is not said otherwise.
    pub mine: bool,
    /// Held above the tenant the list was asked for (`owner_tenant_id` names
    /// where): the organization's, or a workspace's, seen from a project.
    /// Such a row is used from here and edited where it is held.
    pub inherited: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConnectionListDto {
    pub items: Vec<ConnectionDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConnectionTestDto {
    pub connection: ConnectionDto,
    /// Account the credential belongs to, as reported by the provider.
    pub account: String,
    pub display_name: Option<String>,
    /// The account's picture, when the provider reports one.
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// See [`IdentityDto::checks`].
    #[serde(default)]
    pub checks: Vec<ConnectionTestCheckDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RemoteRepoDto {
    /// Provider-native id.
    pub id: String,
    /// Short name — the default directory inside a workspace.
    pub name: String,
    /// Namespaced path, e.g. `group/repo`.
    pub full_path: String,
    pub clone_url: String,
    pub default_branch: Option<String>,
    pub description: Option<String>,
    pub visibility: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct OpenPullRequestDto {
    pub title: String,
    pub body: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct WriteFileDto {
    /// Namespaced repository path, e.g. `constructorfabric/studio-web`.
    pub repo: String,
    /// Branch to commit on. Omitted commits to the repository's default
    /// branch. A branch that does not exist yet is cut from `base`.
    pub branch: Option<String>,
    /// Where `branch` is cut from when it is new, and what a pull request
    /// targets. Omitted means the repository's default branch.
    pub base: Option<String>,
    /// Repo-relative destination, e.g. `docs/prd.md`.
    pub path: String,
    /// The file's full new content. This is a whole-file write, not a patch.
    pub content: String,
    /// Commit message.
    pub message: String,
    /// When set, open a pull request from `branch` into `base` after the
    /// commit — or reuse the one already open between them. Requires `branch`.
    pub pull_request: Option<OpenPullRequestDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OpenedPullRequestDto {
    pub number: i64,
    pub url: Option<String>,
    /// False when a pull request for this branch and base was already open and
    /// was reused rather than created.
    pub created: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct WrittenFileDto {
    pub path: String,
    pub branch: Option<String>,
    /// Blob sha after the write.
    pub sha: String,
    /// The commit the write produced, when the provider reports it.
    pub commit: Option<String>,
    /// Browser URL for the file, when the provider gives one.
    pub url: Option<String>,
    /// False when this call created the file.
    pub updated: bool,
    /// True when this call also created the branch it committed on.
    pub branch_created: bool,
    /// The pull request opened or reused, when one was asked for.
    pub pull_request: Option<OpenedPullRequestDto>,
}

impl From<PublishOutcome> for WrittenFileDto {
    fn from(o: PublishOutcome) -> Self {
        Self {
            path: o.file.path,
            branch: o.file.branch,
            sha: o.file.sha,
            commit: o.file.commit,
            url: o.file.url,
            updated: o.file.updated,
            branch_created: o.branch_created,
            pull_request: o.pull_request.map(|p| OpenedPullRequestDto {
                number: p.number,
                url: p.url,
                created: p.created,
            }),
        }
    }
}

/// A pull request named by its number, without saying who opened it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PullRequestRefDto {
    pub number: i64,
    pub url: Option<String>,
}

/// How one of a project's repositories shares a person's edits.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourceSharingDto {
    /// The source's checkout directory — the IDE's repository folder name.
    pub source: String,
    /// `branch`: commit and push to the working branch. `pull_request`: push
    /// to the person's own branch and open a pull request into `base`.
    pub share_mode: String,
    /// The working branch: the source's configured branch, else the
    /// repository default. Absent when neither could be learned.
    pub base: Option<String>,
    /// Whether a pull request can be opened through the source's connection
    /// by the caller: false when it names none, the caller may not use its
    /// token, or the provider cannot open requests.
    pub pull_requests: bool,
    /// In `pull_request` mode, given `?head=`: the request already open from
    /// that branch into `base`.
    pub open_pull_request: Option<PullRequestRefDto>,
}

impl From<SourceSharing> for SourceSharingDto {
    fn from(s: SourceSharing) -> Self {
        Self {
            source: s.source,
            share_mode: s.share_mode.as_str().to_string(),
            base: s.base,
            pull_requests: s.pull_requests,
            open_pull_request: s.open_pull_request.map(|p| PullRequestRefDto {
                number: p.number,
                url: p.url,
            }),
        }
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct OpenSourcePullRequestDto {
    /// The branch the changes were pushed to.
    pub head: String,
    /// What to merge into. Omitted means the source's branch, else the
    /// repository default.
    #[serde(default)]
    pub base: Option<String>,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RemoteRepoListDto {
    pub items: Vec<RemoteRepoDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct NotifyTargetDto {
    /// Provider-native id. Send this back as `target` — it is what the driver
    /// expects, and its shape differs per platform.
    pub id: String,
    /// Channel name without the platform's sigil.
    pub name: String,
    /// The server or workspace the channel belongs to, where the platform
    /// nests them (a Discord guild).
    pub container: Option<String>,
    /// Whether posting needs an invite.
    pub private: bool,
    /// Whether a message to this target must carry a `topic`. True for Zulip.
    pub topic_required: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct NotifyTargetListDto {
    pub items: Vec<NotifyTargetDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SendMessageRequest {
    /// Channel to post to, from `GET …/targets`. Omitted for a provider whose
    /// `fixed_target` is true (an incoming webhook), required otherwise.
    #[serde(default)]
    pub target: Option<String>,
    /// The message body. Markdown-ish; each driver renders it into its own
    /// platform's idiom.
    pub text: String,
    /// A short headline, rendered bold above the body.
    #[serde(default)]
    pub title: Option<String>,
    /// A link to the thing the message is about, appended as its own line.
    #[serde(default)]
    pub link: Option<String>,
    /// Thread/topic within the channel. Required by Zulip — which supplies a
    /// default when it is absent — and ignored by Slack and Discord.
    #[serde(default)]
    pub topic: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SentMessageDto {
    #[schema(value_type = String)]
    pub connection_id: Uuid,
    pub provider: String,
    /// Where it landed, as the platform reported it. Not necessarily what was
    /// asked for: a webhook connection resolves its own channel.
    pub target: String,
    /// Provider-native message id, where the platform returns one.
    pub message_id: Option<String>,
}

/// Which tenant's catalogue the request is about. The portal passes the
/// workspace it is showing; omitted falls back to the caller's own tenant.
#[derive(Debug, Deserialize)]
pub struct ScopeQuery {
    #[serde(default)]
    tenant: Option<Uuid>,
}

/// The list's query: the scope, and whether to reach past the tenant's own.
#[derive(Debug, Deserialize)]
pub struct ListConnectionsQuery {
    #[serde(default)]
    tenant: Option<Uuid>,
    /// The tenant's own connections together with those of every tenant
    /// above it up to its organization, each once and marked `inherited`.
    /// Without it, the nearest tenant that has a catalogue answers alone.
    #[serde(default)]
    with_ancestors: bool,
}

/// A filtered listing through a connection — repositories, or notification
/// channels. One struct: the three parameters mean the same thing for both,
/// and the providers differ only in whether the filtering happens server-side.
#[derive(Debug, Deserialize)]
pub struct ListingQuery {
    /// Narrow the listing; server-side where the provider supports it.
    #[serde(default)]
    search: Option<String>,
    /// Page size, 1..=100.
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    tenant: Option<Uuid>,
}

/// Which project a source belongs to, and the person's share branch.
#[derive(Debug, Deserialize)]
pub struct SourceSharingQuery {
    project_id: Uuid,
    /// The branch the IDE shares to; given, the open pull request from it is
    /// looked up.
    #[serde(default)]
    head: Option<String>,
}

/// Which project a source belongs to.
#[derive(Debug, Deserialize)]
pub struct ProjectQuery {
    project_id: Uuid,
}

/// Just the tenant override, for routes with no listing knobs of their own.
#[derive(Debug, Deserialize)]
pub struct TenantQuery {
    #[serde(default)]
    tenant: Option<Uuid>,
}

/// A connection as `viewed` sees it: `inherited` when it is held above.
fn to_dto(c: Connection, mine: bool, viewed: Option<Uuid>) -> ConnectionDto {
    ConnectionDto {
        mine,
        inherited: viewed.is_some_and(|v| v != c.owner_tenant_id),
        id: c.id,
        owner_tenant_id: c.owner_tenant_id,
        provider: c.provider,
        label: c.label,
        account: c.account,
        base_url: c.base_url,
        scope: c.scope,
        secret_ref: c.secret_ref,
        created_at_epoch_secs: c.created_at_epoch_secs,
        options: c.options,
    }
}

fn check_dto(c: super::driver::DriverCheck) -> ConnectionTestCheckDto {
    ConnectionTestCheckDto {
        name: c.name,
        ok: c.ok,
        detail: c.detail,
    }
}

fn to_test_dto(
    c: Connection,
    id: DriverIdentity,
    mine: bool,
    viewed: Option<Uuid>,
) -> ConnectionTestDto {
    ConnectionTestDto {
        connection: to_dto(c, mine, viewed),
        account: id.account,
        display_name: id.display_name,
        avatar_url: id.avatar_url,
        checks: id.checks.into_iter().map(check_dto).collect(),
    }
}

fn to_target_dto(t: NotifyTarget) -> NotifyTargetDto {
    NotifyTargetDto {
        id: t.id,
        name: t.name,
        container: t.container,
        private: t.private,
        topic_required: t.topic_required,
    }
}

fn to_repo_dto(r: RemoteRepo) -> RemoteRepoDto {
    RemoteRepoDto {
        id: r.id,
        name: r.name,
        full_path: r.full_path,
        clone_url: r.clone_url,
        default_branch: r.default_branch,
        description: r.description,
        visibility: r.visibility,
    }
}

/* ── Handlers ── */

async fn list_providers(
    Extension(connectors): Extension<Connectors>,
) -> ApiResult<JsonBody<ProviderListDto>> {
    let svc = connectors.get()?;
    Ok(Json(ProviderListDto {
        items: svc
            .providers()
            .into_iter()
            .map(|p| ProviderDto {
                provider: p.provider,
                display_name: p.display_name,
                icon: p.icon,
                default_base_url: p.default_base_url,
                instance_id: p.instance_id,
                category: p.category,
                credential_label: p.credential_label,
                credential_hint: p.credential_hint,
                fixed_target: p.fixed_target,
                token_optional: p.token_optional,
                sign_in: p.sign_in,
                pasted_key: p.pasted_key,
                fields: p.fields.into_iter().map(FormFieldDto::from).collect(),
                holder: p.holder.to_owned(),
                holder_fixed: p.holder_fixed,
                reads_files: p.reads_files,
            })
            .collect(),
    }))
}

async fn list_connections(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(people): Extension<People>,
    Query(q): Query<ListConnectionsQuery>,
) -> ApiResult<JsonBody<ConnectionListDto>> {
    let svc = connectors.get()?;
    let tenant = q.tenant.unwrap_or_else(|| ctx.subject_tenant_id());
    let items = if q.with_ancestors {
        svc.list_with_ancestors(&ctx, tenant).await
    } else {
        svc.list(&ctx, tenant).await
    }
    .map_err(|e| connection_read_error(&e))?;
    // Whose each row is: one identity lookup per distinct creator that is not
    // the caller's current sign-in, and the caller resolved once (#1077).
    let created_by: Vec<&str> = items.iter().map(|c| c.created_by.as_str()).collect();
    let mine = super::service::mine_of(&ctx, &created_by, people.0.as_deref()).await;
    Ok(Json(ConnectionListDto {
        items: items
            .into_iter()
            .zip(mine)
            .map(|(c, mine)| to_dto(c, mine, Some(tenant)))
            .collect(),
    }))
}

async fn patch_connection(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(people): Extension<People>,
    Extension(admins): Extension<Admins>,
    Path(id): Path<Uuid>,
    Query(q): Query<ScopeQuery>,
    Json(req): Json<PatchConnectionRequest>,
) -> ApiResult<JsonBody<ConnectionTestDto>> {
    let svc = connectors.get()?;
    let tenant = q.tenant.unwrap_or_else(|| ctx.subject_tenant_id());
    let (connection, identity) = svc
        .update(
            &ctx,
            tenant,
            id,
            people.0.as_deref(),
            admins.0.as_deref(),
            ConnectionEdit {
                label: req.label.as_deref(),
                base_url: req.base_url.as_deref(),
                token: req.token.as_deref(),
                options: req.options,
            },
        )
        .await
        // A rejected credential, an unknown installation or an attempt to edit
        // an inherited row are all the caller's problem, reported in the
        // provider's own words; a `platform_auth` change by somebody other
        // than a platform administrator is a 403.
        .map_err(|e| connection_write_error(&e))?;
    // Whose it is, by the rule the list uses: another sign-in of the same
    // person counts as theirs.
    let mine = super::service::same_person(&ctx, &connection.created_by, people.0.as_deref())
        .await
        .unwrap_or(false);
    Ok(Json(to_test_dto(connection, identity, mine, Some(tenant))))
}

async fn create_connection(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(admins): Extension<Admins>,
    Json(req): Json<CreateConnectionRequest>,
) -> ApiResult<(StatusCode, JsonBody<ConnectionTestDto>)> {
    let svc = connectors.get()?;
    let (connection, identity) = svc
        .create(
            &ctx,
            admins.0.as_deref(),
            NewConnection {
                owner_tenant: req
                    .owner_tenant_id
                    .unwrap_or_else(|| ctx.subject_tenant_id()),
                provider: req.provider.trim(),
                label: &req.label,
                base_url: req.base_url.as_deref(),
                token: &req.token,
                scope: req.scope.as_deref().unwrap_or("workspace"),
                options: req.options,
            },
        )
        .await
        // A rejected credential or an unknown provider is the caller's
        // problem, not ours — 400 with the provider's own words; a
        // `platform_auth` connection made by somebody other than a platform
        // administrator is a 403.
        .map_err(|e| connection_write_error(&e))?;
    Ok((
        StatusCode::CREATED,
        Json(to_test_dto(connection, identity, true, None)),
    ))
}

async fn probe_connection(
    Extension(connectors): Extension<Connectors>,
    Json(req): Json<ProbeConnectionRequest>,
) -> ApiResult<JsonBody<IdentityDto>> {
    let svc = connectors.get()?;
    let identity = svc
        .probe(
            req.provider.trim(),
            req.base_url.as_deref(),
            &req.token,
            &req.options,
        )
        .await
        // The provider rejected the credential, or the provider key is
        // unknown to this deployment — either way the caller sent something
        // we cannot use, so 400 with the provider's own words.
        .map_err(|e| {
            StudioConnectorError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok(Json(IdentityDto {
        account: identity.account,
        display_name: identity.display_name,
        avatar_url: identity.avatar_url,
        checks: identity.checks.into_iter().map(check_dto).collect(),
    }))
}

async fn start_sign_in(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Json(req): Json<StartSignInRequest>,
) -> ApiResult<JsonBody<SignInStartedDto>> {
    let svc = connectors.get()?;
    let authorize_url = svc
        .oauth_start(
            &ctx,
            NewSignIn {
                owner_tenant: req
                    .owner_tenant_id
                    .unwrap_or_else(|| ctx.subject_tenant_id()),
                provider: req.provider.trim(),
                label: &req.label,
                base_url: req.base_url.as_deref(),
                scope: req.scope.as_deref().unwrap_or("personal"),
                redirect_uri: req.redirect_uri.as_deref(),
            },
        )
        .await
        .map_err(|e| {
            StudioConnectorError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok(Json(SignInStartedDto { authorize_url }))
}

async fn confirm_sign_in(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Json(req): Json<ConfirmSignInRequest>,
) -> ApiResult<(StatusCode, JsonBody<ConnectionTestDto>)> {
    let svc = connectors.get()?;
    let (connection, identity) = svc
        .oauth_complete(&ctx, &req.state, &req.code)
        .await
        // An expired or foreign sign-in, a refused code, or a provider that
        // does not know the account: the caller's to start again.
        .map_err(|e| {
            StudioConnectorError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok((
        StatusCode::CREATED,
        Json(to_test_dto(connection, identity, true, None)),
    ))
}

async fn test_connection(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(people): Extension<People>,
    Path(id): Path<Uuid>,
    Query(q): Query<ScopeQuery>,
) -> ApiResult<JsonBody<ConnectionTestDto>> {
    let svc = connectors.get()?;
    let tenant = q.tenant.unwrap_or_else(|| ctx.subject_tenant_id());
    let (connection, identity) = svc.test(&ctx, tenant, id).await.map_err(|e| {
        // The connection exists but is no longer usable: a rotated token, a
        // secret the caller may not read, a provider that is down.
        StudioConnectorError::failed_precondition()
            .with_precondition_violation(
                id.to_string(),
                format!("{e:#}"),
                "CONNECTOR_CREDENTIAL_UNUSABLE",
            )
            .create()
    })?;
    // Whose it is, by the rule the list uses: another sign-in of the same
    // person counts as theirs.
    let mine = super::service::same_person(&ctx, &connection.created_by, people.0.as_deref())
        .await
        .unwrap_or(false);
    Ok(Json(to_test_dto(connection, identity, mine, Some(tenant))))
}

/// Publish one file into a repository through a connection.
///
/// The failure that matters here is a credential that may read but not write,
/// and it is a precondition the caller can act on (use a token with write
/// scope, or a branch they may push to) — not a server fault.
async fn write_file(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Path(id): Path<Uuid>,
    Query(q): Query<TenantQuery>,
    Json(body): Json<WriteFileDto>,
) -> ApiResult<JsonBody<WrittenFileDto>> {
    let svc = connectors.get()?;
    let trimmed = |v: &Option<String>| {
        v.as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let branch = trimmed(&body.branch);
    let base = trimmed(&body.base);
    let pr_body = body.pull_request.as_ref().and_then(|p| trimmed(&p.body));
    let pull_request = body.pull_request.as_ref().map(|p| PullRequestIntent {
        title: p.title.trim(),
        body: pr_body.as_deref(),
    });

    let outcome = svc
        .publish_file(
            &ctx,
            q.tenant.unwrap_or_else(|| ctx.subject_tenant_id()),
            id,
            FileWrite {
                repo: body.repo.trim(),
                branch: branch.as_deref(),
                base: base.as_deref(),
                path: &body.path,
                content: &body.content,
                message: body.message.trim(),
                pull_request,
            },
        )
        .await
        .map_err(|e| {
            StudioConnectorError::failed_precondition()
                .with_precondition_violation(
                    id.to_string(),
                    format!("{e:#}"),
                    "CONNECTOR_WRITE_UNAVAILABLE",
                )
                .create()
        })?;
    Ok(Json(outcome.into()))
}

fn source_refusal(source: &str, refusal: SourceRefusal) -> CanonicalError {
    match refusal {
        SourceRefusal::NotFound(reason) => StudioConnectorError::not_found(reason)
            .with_resource(source.to_string())
            .create(),
        SourceRefusal::Unavailable(error) => StudioConnectorError::failed_precondition()
            .with_precondition_violation(
                source.to_string(),
                format!("{error:#}"),
                "SOURCE_PULL_REQUEST_UNAVAILABLE",
            )
            .create(),
    }
}

/// How a project's source shares edits, for the IDE's "Share with the team".
async fn get_source_sharing(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Path(source): Path<String>,
    Query(q): Query<SourceSharingQuery>,
) -> ApiResult<JsonBody<SourceSharingDto>> {
    let svc = connectors.get()?;
    let sharing = svc
        .source_sharing(&ctx, q.project_id, &source, q.head.as_deref())
        .await
        .map_err(|r| source_refusal(&source, r))?;
    Ok(Json(sharing.into()))
}

/// Open or reuse a pull request for a project's source with its connection.
async fn open_source_pull_request(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Path(source): Path<String>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<OpenSourcePullRequestDto>,
) -> ApiResult<JsonBody<OpenedPullRequestDto>> {
    let svc = connectors.get()?;
    let opened = svc
        .open_source_pull_request(
            &ctx,
            q.project_id,
            &source,
            SourcePullRequest {
                head: &body.head,
                base: body.base.as_deref(),
                title: &body.title,
                body: body.body.as_deref(),
            },
        )
        .await
        .map_err(|r| source_refusal(&source, r))?;
    Ok(Json(OpenedPullRequestDto {
        number: opened.number,
        url: opened.url,
        created: opened.created,
    }))
}

async fn list_repositories(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Path(id): Path<Uuid>,
    Query(q): Query<ListingQuery>,
) -> ApiResult<JsonBody<RemoteRepoListDto>> {
    let svc = connectors.get()?;
    let items = svc
        .repositories(
            &ctx,
            q.tenant.unwrap_or_else(|| ctx.subject_tenant_id()),
            id,
            q.search.as_deref(),
            q.limit.unwrap_or(50),
        )
        .await
        // Covers both an unusable credential and a model-provider connection,
        // which has no repositories by definition.
        .map_err(|e| {
            StudioConnectorError::failed_precondition()
                .with_precondition_violation(
                    id.to_string(),
                    format!("{e:#}"),
                    "CONNECTOR_LISTING_UNAVAILABLE",
                )
                .create()
        })?;
    Ok(Json(RemoteRepoListDto {
        items: items.into_iter().map(to_repo_dto).collect(),
    }))
}

async fn list_targets(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Path(id): Path<Uuid>,
    Query(q): Query<ListingQuery>,
) -> ApiResult<JsonBody<NotifyTargetListDto>> {
    let svc = connectors.get()?;
    let items = svc
        .notification_targets(
            &ctx,
            q.tenant.unwrap_or_else(|| ctx.subject_tenant_id()),
            id,
            q.search.as_deref(),
            q.limit.unwrap_or(100),
        )
        .await
        // Three shapes of the same answer: an unusable credential, a
        // connection to something that is not a chat platform, and a webhook
        // whose channel is fixed in its URL. All three are the connection's
        // state rather than a malformed request, and all three carry a
        // sentence worth showing.
        .map_err(|e| {
            StudioConnectorError::failed_precondition()
                .with_precondition_violation(
                    id.to_string(),
                    format!("{e:#}"),
                    "CONNECTOR_LISTING_UNAVAILABLE",
                )
                .create()
        })?;
    Ok(Json(NotifyTargetListDto {
        items: items.into_iter().map(to_target_dto).collect(),
    }))
}

async fn send_message(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Path(id): Path<Uuid>,
    Query(q): Query<ScopeQuery>,
    Json(req): Json<SendMessageRequest>,
) -> ApiResult<JsonBody<SentMessageDto>> {
    let svc = connectors.get()?;
    // The one thing this layer can judge without asking a provider. Everything
    // else — whether the target is required, whether the channel exists,
    // whether the bot may post in it — is the platform's to answer.
    if req.text.trim().is_empty() && req.title.as_deref().unwrap_or_default().trim().is_empty() {
        return Err(StudioConnectorError::invalid_argument()
            .with_constraint("a message needs a text or a title")
            .create());
    }
    let message = NotifyMessage {
        text: req.text,
        title: req.title,
        link: req.link,
        topic: req.topic,
    };
    let (connection, sent) = svc
        .send_message(
            &ctx,
            q.tenant.unwrap_or_else(|| ctx.subject_tenant_id()),
            id,
            req.target.as_deref(),
            &message,
        )
        .await
        // Delivery failed at the provider, or the connection is not one that
        // can deliver. Reported as a precondition on the connection with the
        // platform's own words: `not_in_channel`, `Missing Access`, a revoked
        // webhook. A message is never retried here — see
        // `ConnectorService::send_message`.
        .map_err(|e| {
            StudioConnectorError::failed_precondition()
                .with_precondition_violation(
                    id.to_string(),
                    format!("{e:#}"),
                    "CONNECTOR_DELIVERY_FAILED",
                )
                .create()
        })?;
    Ok(Json(SentMessageDto {
        connection_id: connection.id,
        provider: connection.provider,
        target: sent.target,
        message_id: sent.id,
    }))
}

async fn delete_connection(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Path(id): Path<Uuid>,
    Query(q): Query<ScopeQuery>,
) -> ApiResult<StatusCode> {
    let svc = connectors.get()?;
    let removed = svc
        .delete(
            &ctx,
            q.tenant.unwrap_or_else(|| ctx.subject_tenant_id()),
            id,
        )
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    if !removed {
        return Err(StudioConnectorError::not_found("Connection not found")
            .with_resource(id.to_string())
            .create());
    }
    Ok(StatusCode::NO_CONTENT)
}

/* ── Registration ── */

pub(super) mod pulls;
pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Option<Arc<ConnectorService>>,
    people: People,
    admins: Admins,
    graph: GraphSink,
) -> Router {
    router = OperationBuilder::get("/studio-connector/v1/providers")
        .operation_id("studio_connector.list_providers")
        .summary("List source providers this deployment can connect to")
        .description(
            "One entry per registered connector driver plugin. A provider absent \
             from this list has no plugin linked into the assembly.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .handler(list_providers)
        .json_response_with_schema::<ProviderListDto>(openapi, StatusCode::OK, "Providers")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-connector/v1/connections")
        .operation_id("studio_connector.list_connections")
        .summary("List connections visible to the caller")
        .description(
            "The caller's own tenant catalogue, or the nearest ancestor's when the \
             tenant has none of its own (organization-scoped connections). With \
             `with_ancestors=true`, the tenant's own connections together with its \
             workspace's and its organization's (never one held above the \
             organization, which it may not use), each once, nearest first, each \
             marked `inherited` when it is held above the tenant asked for. A \
             project's Sources reads it so a repository attached through the \
             project's own connection and one through the organization's both \
             resolve.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "with_ancestors",
            false,
            "`true`: the tenant's own connections and those held above it up to its organization, each marked `inherited`",
        )
        .handler(list_connections)
        .json_response_with_schema::<ConnectionListDto>(openapi, StatusCode::OK, "Connections")
        .error_401(openapi)
        // The catalogue refused to the caller.
        .error_403(openapi)
        // A tenant the caller does not reach.
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/connections")
        .operation_id("studio_connector.create_connection")
        .summary("Add a connection to a source host")
        .description(
            "Verifies the credential against the provider before storing anything. \
             The token goes to credstore under the requested scope; only its \
             reference is kept with the connection.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<CreateConnectionRequest>(openapi, "Connection parameters")
        .handler(create_connection)
        .json_response_with_schema::<ConnectionTestDto>(
            openapi,
            StatusCode::CREATED,
            "Connection created; body carries the account the credential belongs to",
        )
        .error_400(openapi)
        .error_401(openapi)
        // `platform_auth` set by somebody other than a platform administrator,
        // or the catalogue refused to the caller.
        .error_403(openapi)
        // An owner tenant the caller does not reach.
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/probe")
        .operation_id("studio_connector.probe_connection")
        .summary("Verify a credential without storing it")
        .description(
            "Backs the \"Test connection\" affordance: the token is used for one \
             call to the provider and discarded. Nothing is written.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ProbeConnectionRequest>(openapi, "Credential to verify")
        .handler(probe_connection)
        .json_response_with_schema::<IdentityDto>(openapi, StatusCode::OK, "Credential is valid")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/oauth/start")
        .operation_id("studio_connector.start_sign_in")
        .summary("Start a connection made by signing in")
        .description(
            "For a provider whose `sign_in` is true (ADR-0049). Answers the identity \
             provider's address to send the person to. What the second half needs is \
             kept for ten minutes, readable only by the caller.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<StartSignInRequest>(openapi, "The connection the sign-in will make")
        .handler(start_sign_in)
        .json_response_with_schema::<SignInStartedDto>(openapi, StatusCode::OK, "Where to sign in")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/oauth/complete")
        .operation_id("studio_connector.confirm_sign_in")
        .summary("Finish a connection made by signing in")
        .description(
            "Called by the portal's callback page with the `state` and `code` the \
             identity provider sent back. Trades the code for tokens, verifies them \
             against the provider, and stores the connection; the refresh token goes \
             to credstore and is never returned.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ConfirmSignInRequest>(openapi, "What the identity provider sent back")
        .handler(confirm_sign_in)
        .json_response_with_schema::<ConnectionTestDto>(
            openapi,
            StatusCode::CREATED,
            "Connection created; body carries the account the sign-in belongs to",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/connections/{id}/test")
        .operation_id("studio_connector.test_connection")
        .summary("Re-verify a stored credential")
        .description(
            "Calls the provider with the stored credential and reports whether it \
             still works. A token that has been revoked or has expired fails here \
             rather than in the middle of a session launch.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .handler(test_connection)
        .json_response_with_schema::<ConnectionTestDto>(
            openapi,
            StatusCode::OK,
            "Credential is valid",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-connector/v1/connections/{id}/repositories")
        .operation_id("studio_connector.list_repositories")
        .summary("List repositories reachable through a connection")
        .description(
            "Returns the repositories this connection can reach, so a workspace \
             picks one from a list instead of being handed a clone URL and a \
             token reference.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .handler(list_repositories)
        .json_response_with_schema::<RemoteRepoListDto>(openapi, StatusCode::OK, "Repositories")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-connector/v1/connections/{id}/targets")
        .operation_id("studio_connector.list_targets")
        .summary("List channels a notification connection can post to")
        .description(
            "Slack conversations, Zulip channels, Discord text channels. Each entry's \
             `id` is what `POST …/messages` expects as `target`. Refuses a \
             connection whose provider has no channels to browse — including an \
             incoming webhook, whose channel is fixed in the URL it was created from.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .handler(list_targets)
        .json_response_with_schema::<NotifyTargetListDto>(openapi, StatusCode::OK, "Channels")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/connections/{id}/messages")
        .operation_id("studio_connector.send_message")
        .summary("Post a message through a notification connection")
        .description(
            "The caller says what happened; the driver renders it into the platform's \
             own idiom, so no caller has to know which of Slack, Zulip or Discord is \
             behind the connection. Delivered once and not retried: a refusal by the \
             platform comes back as a failed-precondition on the connection, carrying \
             the platform's own reason — which is the thing worth acting on.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .json_request::<SendMessageRequest>(openapi, "The message to deliver")
        .handler(send_message)
        .json_response_with_schema::<SentMessageDto>(
            openapi,
            StatusCode::OK,
            "Delivered; body says where it landed",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/connections/{id}/files")
        .operation_id("studio_connector.write_file")
        .summary("Publish one file into a repository through a connection")
        .description(
            "Creates or replaces the file at `path` on `branch` as a single commit, using \
             the connection's own credential — so what may be published is exactly what \
             that token may push. A whole-file write, not a patch: existing content at \
             the path is replaced. A branch that does not exist yet is cut from `base` \
             (the repository default when unnamed); with `pull_request` set, a request \
             from `branch` into that base is opened afterwards, or the one already open \
             between them is reused. A read-only credential answers 400 with the \
             provider's own reason rather than a server error.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .json_request::<WriteFileDto>(openapi, "What to publish, and how")
        .handler(write_file)
        .json_response_with_schema::<WrittenFileDto>(
            openapi,
            StatusCode::OK,
            "The file as the provider reports it after the write",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-connector/v1/sources/{source}/sharing")
        .operation_id("studio_connector.get_source_sharing")
        .summary("How a project's repository shares a person's edits")
        .description(
            "The IDE asks this before Share with the team. `source` is the repository's \
             checkout directory in the project's IDE. Answers the source's `share_mode` \
             (`branch` or `pull_request`), the branch shared edits land on, whether a pull \
             request can be opened through the source's connection, and — given `head` in \
             `pull_request` mode — the request already open from it. The project config is \
             read as the caller: a project they may not read, or a source it does not have, \
             is 404. A connection the caller may not use is not an error; `pull_requests` is \
             then false.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("source", "The source's checkout directory")
        .query_param("project_id", true, "The project the source belongs to")
        .query_param(
            "head",
            false,
            "The person's share branch, to find its open pull request",
        )
        .handler(get_source_sharing)
        .json_response_with_schema::<SourceSharingDto>(
            openapi,
            StatusCode::OK,
            "The source's share mode and pull request state",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-connector/v1/sources/{source}/pull-requests")
        .operation_id("studio_connector.open_source_pull_request")
        .summary("Open a pull request for a project's repository with its connection")
        .description(
            "Called by the IDE after it pushed `head`: opens a pull request from `head` into \
             `base` (omitted: the source's branch, else the repository default) with the \
             source's connection, or answers the one already open between them with \
             `created: false`. The IDE holds no provider token, so this is the step it cannot \
             take itself. The source's share mode is not checked. A source without a usable \
             connection, or a provider that cannot open pull requests, answers 400 with the \
             reason.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("source", "The source's checkout directory")
        .query_param("project_id", true, "The project the source belongs to")
        .json_request::<OpenSourcePullRequestDto>(openapi, "The pull request to open")
        .handler(open_source_pull_request)
        .json_response_with_schema::<OpenedPullRequestDto>(
            openapi,
            StatusCode::OK,
            "The pull request opened, or the one already open",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::patch("/studio-connector/v1/connections/{id}")
        .operation_id("studio_connector.patch_connection")
        .summary("Relabel a connection, move it, or rotate its credential")
        .description(
            "Every field is optional. The result is verified against the provider before \
             anything is written, whether or not a new token was sent — so relocating an \
             installation cannot leave a connection that has never been proven to work. \
             The connection id and its credstore reference are preserved, which is the \
             point: workspace sources reference a connection by id, so rotating an \
             expired token must not mean deleting and re-adding it. Scope is not \
             editable — it maps onto the secret's sharing mode.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .json_request::<PatchConnectionRequest>(openapi, "Fields to change")
        .handler(patch_connection)
        .json_response_with_schema::<ConnectionTestDto>(
            openapi,
            StatusCode::OK,
            "Connection updated; body carries the account the credential belongs to",
        )
        .error_400(openapi)
        .error_401(openapi)
        // `platform_auth` changed by somebody other than a platform administrator.
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-connector/v1/connections/{id}")
        .operation_id("studio_connector.delete_connection")
        .summary("Remove a connection and its stored token")
        .description(
            "Removes the connection and the token it stored in credstore. \
             Repositories already cloned into a workspace are untouched; what \
             ends is Studio's ability to reach the provider as this connection.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .handler(delete_connection)
        .no_content_response(StatusCode::NO_CONTENT, "Connection removed")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    #[cfg(feature = "graph")]
    let router = OperationBuilder::post("/studio-connector/v1/connections/{id}/graph-sync")
        .operation_id("studio_connector.graph_sync")
        .summary("Import a repository into the knowledge graph (background task)")
        .description(
            "Reads the repository's file tree and contributor list through this \
             connection and upserts them as typed nodes and edges; the graph \
             embeds every node on write. The import runs in the background — \
             this answers 202 at once with the studio-tasks `run_id`: follow \
             `GET /studio-tasks/v1/runs/{run_id}` for the phase and the outcome. Node keys are \
             derived, so re-running converges instead of duplicating. `wait: true` waits for \
             the run and answers 200 with the outcome, which fits the gateway deadline only \
             for small repositories; a run still going at the deadline is a 202 like any \
             other. Send an `Idempotency-Key` header to make a retry of this request safe: a \
             repeat with the same key answers the same run.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("id", "Connection id")
        .param(crate::idempotency::param())
        .json_request::<GraphSyncRequest>(openapi, "What to import")
        .handler(graph_sync)
        .json_response_with_schema::<GraphSyncAcceptedDto>(
            openapi,
            StatusCode::ACCEPTED,
            "The run to follow",
        )
        .json_response_with_schema::<GraphSyncAcceptedDto>(
            openapi,
            StatusCode::OK,
            "With `wait`: the finished outcome",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router
        .layer(Extension(Connectors(service)))
        .layer(Extension(people))
        .layer(Extension(admins))
        .layer(Extension(graph))
}

// ── repository import into the knowledge graph (`graph` feature) ──
#[cfg(feature = "graph")]
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct GraphSyncRequest {
    /// Namespaced repository path, e.g. `constructorfabric/gears-rust`.
    pub repo_full_path: String,
    /// Ref to read the tree at; omitted = the repository's default branch.
    #[serde(default)]
    pub git_ref: Option<String>,
    /// Cap on tree entries turned into nodes. A large repository is truncated
    /// rather than refused, and the outcome says so.
    #[serde(default = "default_max_entries")]
    pub max_entries: usize,
    /// Cap on contributors turned into nodes.
    #[serde(default = "default_max_contributors")]
    pub max_contributors: u32,
    /// Project to attach the repository to, when the caller has one.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub project_id: Option<Uuid>,
    /// Display name of that project.
    #[serde(default)]
    pub project_name: Option<String>,
    /// Tenant context; omitted = the caller's own tenant.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub tenant: Option<Uuid>,
    /// Run inline and answer with the outcome instead of a task id. The import
    /// then has to finish within the gateway's request deadline, which a
    /// repository of a few hundred files does not reliably do.
    #[serde(default)]
    pub wait: bool,
}

#[cfg(feature = "graph")]
const fn default_max_entries() -> usize {
    2_000
}

#[cfg(feature = "graph")]
const fn default_max_contributors() -> u32 {
    50
}

#[cfg(feature = "graph")]
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GraphSyncResultDto {
    /// Ref the tree was actually read at.
    pub git_ref: String,
    /// Node key of the repository — seed a traversal or a neighbourhood with it.
    pub repo_node_key: String,
    pub nodes_upserted: u64,
    pub edges_upserted: u64,
    pub files: usize,
    pub directories: usize,
    pub contributors: usize,
    /// Of those, how many were keyed on a canonical Studio user because the
    /// person had proved control of the account.
    pub resolved_contributors: usize,
    /// Whether the provider or `max_entries` cut the tree short.
    pub truncated: bool,
}

#[cfg(feature = "graph")]
impl From<SyncOutcome> for GraphSyncResultDto {
    fn from(o: SyncOutcome) -> Self {
        Self {
            git_ref: o.git_ref,
            repo_node_key: o.repo_node_key,
            nodes_upserted: o.nodes_upserted,
            edges_upserted: o.edges_upserted,
            files: o.files,
            directories: o.directories,
            contributors: o.contributors,
            resolved_contributors: o.resolved_contributors,
            truncated: o.truncated,
        }
    }
}

/// What the import call answers: a run to follow (`202`), or — with `wait` —
/// the finished outcome under the same shape (`200`, `status: succeeded`).
#[cfg(feature = "graph")]
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GraphSyncAcceptedDto {
    /// The studio-tasks run doing the import: `GET /studio-tasks/v1/runs/{run_id}`.
    pub run_id: String,
    /// `queued` | `running` | `succeeded` | `failed`.
    pub status: String,
    pub repo_full_path: String,
    /// Present with `wait: true`.
    pub outcome: Option<GraphSyncResultDto>,
}

/// Walk a repository and write it into the caller's knowledge graph.
///
/// Enqueues a `connector.graph_sync` run and answers with its id. `wait: true`
/// keeps the documented inline behaviour by polling that run until it finishes
/// or a deadline passes — the work happens in the queue either way, so there is
/// one code path and one record of it.
#[cfg(feature = "graph")]
async fn graph_sync(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(graph): Extension<GraphSink>,
    Path(id): Path<Uuid>,
    headers: axum::http::HeaderMap,
    Json(body): Json<GraphSyncRequest>,
) -> ApiResult<(StatusCode, JsonBody<GraphSyncAcceptedDto>)> {
    let idempotency_key = crate::idempotency::key(&headers)?;
    let svc = Arc::clone(connectors.get()?);
    // Resolved for its 503: an import cannot run where there is no graph, and
    // saying so now beats a run that retries until it dead-letters.
    let _ = graph.get()?;
    let queue = graph.queue()?;

    let tenant = body.tenant.unwrap_or_else(|| ctx.subject_tenant_id());
    let repo_full_path = body.repo_full_path.trim().to_owned();
    if repo_full_path.is_empty() {
        return Err(StudioConnectorError::invalid_argument()
            .with_constraint("repo_full_path must not be empty")
            .create());
    }
    // The connection is resolved up front, with the request's own context, so a
    // wrong id or an unreadable token is answered now rather than found by a
    // poll later.
    svc.driver_and_auth(&ctx, tenant, id).await.map_err(|e| {
        StudioConnectorError::invalid_argument()
            .with_constraint(format!("repository sync failed: {e:#}"))
            .create()
    })?;

    // Filed, and written, in the organization the import is for (its
    // project's, else the tenant's), read as the caller: a platform
    // administrator's home is the root, where nobody in the organization
    // sees the run or the graph. The connection is still looked up from
    // `tenant`. A scope under no organization stays where it was.
    let run_tenant = svc
        .organization_of(&ctx, body.project_id.unwrap_or(tenant))
        .await
        .unwrap_or(tenant);
    let payload = serde_json::to_value(SyncPayload {
        connection_id: id,
        repo_full_path: repo_full_path.clone(),
        git_ref: body.git_ref,
        max_entries: body.max_entries,
        max_contributors: body.max_contributors,
        project_id: body.project_id,
        project_name: body.project_name,
        connection_tenant: Some(tenant),
    })
    .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;

    // The route read the connection and the project as the caller: the core
    // vouches for the tenant the import is filed under.
    let run_reached = crate::tasks::core_reached(&ctx, run_tenant)
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let run_id = queue
        .enqueue(
            &run_reached,
            crate::tasks::sdk::NewRun {
                tenant: run_tenant,
                task_type: GRAPH_SYNC_TASK_TYPE,
                payload,
                // One repository's imports never run concurrently with each
                // other: two walks of the same tree would fight over the same
                // node keys.
                partition_key: Some(&format!("{id}:{repo_full_path}")),
                idempotency_key: idempotency_key.as_deref(),
                coalesce_queued: false,
                notify_workspace_id: None,
            },
        )
        .await
        .map_err(|e| {
            StudioConnectorError::failed_precondition()
                .with_precondition_violation(
                    id.to_string(),
                    format!("{e:#}"),
                    "CONNECTOR_IMPORT_NOT_QUEUED",
                )
                .create()
        })?;

    if body.wait {
        return wait_for_import(&queue, &run_reached, run_id, repo_full_path).await;
    }

    Ok((
        StatusCode::ACCEPTED,
        Json(GraphSyncAcceptedDto {
            run_id: run_id.to_string(),
            status: "queued".to_owned(),
            repo_full_path,
            outcome: None,
        }),
    ))
}

/// Poll one import to completion, for `wait: true`.
///
/// Bounded well inside the gateway's deadline: an import of a few hundred files
/// does not reliably finish in time, which the request field's own
/// documentation has always said. Timing out here cancels nothing — the run
/// carries on and the caller gets its id — with `202`, because the work is
/// still going; `200` is kept for the answer that carries the outcome.
#[cfg(feature = "graph")]
async fn wait_for_import(
    queue: &Arc<dyn crate::tasks::TaskQueue>,
    reached: &studio_kit_ports::reach::Reached,
    run_id: Uuid,
    repo_full_path: String,
) -> ApiResult<(StatusCode, JsonBody<GraphSyncAcceptedDto>)> {
    use crate::tasks::RunState;

    const DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);
    const POLL: std::time::Duration = std::time::Duration::from_millis(500);

    let until = std::time::Instant::now() + DEADLINE;
    while std::time::Instant::now() < until {
        tokio::time::sleep(POLL).await;
        let Some(run) = queue
            .run(reached, run_id)
            .await
            .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        else {
            break;
        };
        match run.state {
            RunState::Succeeded => {
                return Ok((
                    StatusCode::OK,
                    Json(GraphSyncAcceptedDto {
                        run_id: run_id.to_string(),
                        status: run.state.as_str().to_owned(),
                        repo_full_path,
                        outcome: run.result.and_then(sync_outcome_of).map(Into::into),
                    }),
                ));
            }
            RunState::Failed | RunState::Cancelled => {
                return Err(StudioConnectorError::invalid_argument()
                    .with_constraint(format!(
                        "repository sync failed: {}",
                        run.last_error
                            .unwrap_or_else(|| run.state.as_str().to_owned())
                    ))
                    .create());
            }
            RunState::Queued | RunState::Running => {}
        }
    }
    // Still going. The honest answer is the run id — which is what the caller
    // would have got without `wait`.
    Ok((
        StatusCode::ACCEPTED,
        Json(GraphSyncAcceptedDto {
            run_id: run_id.to_string(),
            status: "running".to_owned(),
            repo_full_path,
            outcome: None,
        }),
    ))
}

/// A run's `result` read back as the walk's own outcome.
#[cfg(feature = "graph")]
fn sync_outcome_of(result: serde_json::Value) -> Option<SyncOutcome> {
    serde_json::from_value(result)
        .inspect_err(|e| tracing::warn!("studio-connector: unreadable import result: {e}"))
        .ok()
}

#[cfg(test)]
mod catalogue_refusal_tests {
    //! A catalogue refused to the caller is the caller's answer, not a 500:
    //! Dev answered "permission denied" from the model as an internal error.

    use super::*;
    use crate::connectors::service::catalogue_error;

    const READ: &str = "cannot read the connection catalogue";

    #[test]
    fn a_tenant_the_caller_does_not_reach_is_not_found() {
        let e = catalogue_error(
            StudioConnectorError::not_found("no tenant")
                .with_resource("t".to_owned())
                .create(),
            READ,
        );
        assert!(format!("{e:#}").starts_with(READ), "{e:#}");
        assert!(matches!(
            connection_read_error(&e),
            CanonicalError::NotFound { .. }
        ));
        assert!(matches!(
            connection_write_error(&e),
            CanonicalError::NotFound { .. }
        ));
    }

    #[test]
    fn a_refused_catalogue_is_forbidden() {
        let e = catalogue_error(
            StudioConnectorError::permission_denied()
                .with_reason("TEST")
                .create(),
            READ,
        );
        assert!(matches!(
            connection_read_error(&e),
            CanonicalError::PermissionDenied { .. }
        ));
        assert!(matches!(
            connection_write_error(&e),
            CanonicalError::PermissionDenied { .. }
        ));
    }

    #[test]
    fn anything_else_stays_the_servers() {
        let e = catalogue_error(CanonicalError::internal("store down").create(), READ);
        assert!(matches!(
            connection_read_error(&e),
            CanonicalError::Internal { .. }
        ));
    }
}
