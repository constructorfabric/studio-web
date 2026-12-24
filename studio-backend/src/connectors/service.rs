//! Connection catalogue and driver dispatch.
//!
//! A *connection* is configuration: which driver, which installation, which
//! credential, who may see it. It is stored as tenant metadata under
//! [`CONNECTIONS_METADATA_TYPE`] — no new database, and the record is
//! GTS-typed and tenant-scoped by construction.
//!
//! The token is never part of that record. It goes to credstore under a
//! per-connection reference, with the sharing mode carrying the visibility the
//! caller asked for: `personal` keeps it to its owner, `workspace` to the
//! tenant, `organization` lets descendant tenants read it. That is credstore's
//! existing contract, so scope needs no bespoke enforcement here.
//!
//! Reads go through `resolve_metadata`, and the schema declares
//! `inheritance_policy: inherit`, so a workspace sees the connections of its
//! organization. Per AM's contract the nearest row wins whole — a tenant with
//! its own catalogue shadows its ancestors' rather than merging with them —
//! and the walk stops at self-managed barriers, so inheritance never crosses
//! an isolation boundary.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::{Context, anyhow};
use credstore_sdk::{
    CredStoreClientV1, GetSecretResponse, SecretRef, SecretValue, SharingMode, WritePrecondition,
};
use gts::GtsTypeId;
use serde::{Deserialize, Serialize};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::driver::{
    ConnectionAuth, ConnectorCategory, ConnectorDriver, DriverIdentity, NotifyMessage,
    NotifyTarget, OPTION_PLATFORM_AUTH, OpenedPullRequest, RemoteRepo, SentMessage, WrittenFile,
    platform_auth,
};
use super::gts::CONNECTIONS_METADATA_TYPE;
use super::ownership::{NotOwned, PLATFORM_ROOT_TENANT, Tree, within};
use super::url_guard::check_url;
use crate::project_sources::{self, ProjectSource, ShareMode};
use crate::user_profile::{OrganizationReader, PersonResolver};

/// Visibility of a connection, mapped onto credstore sharing modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionScope {
    /// Only the creator.
    Personal,
    /// Everyone in the tenant that owns it.
    Workspace,
    /// The owning tenant and its descendants.
    Organization,
}

impl ConnectionScope {
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw.trim().to_lowercase().as_str() {
            "personal" => Ok(Self::Personal),
            "" | "workspace" | "tenant" => Ok(Self::Workspace),
            "organization" | "org" | "shared" => Ok(Self::Organization),
            other => Err(anyhow!(
                "unknown scope '{other}' (expected personal | workspace | organization)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Workspace => "workspace",
            Self::Organization => "organization",
        }
    }

    fn sharing(self) -> SharingMode {
        match self {
            Self::Personal => SharingMode::Private,
            Self::Workspace => SharingMode::Tenant,
            Self::Organization => SharingMode::Shared,
        }
    }
}

/// A stored connection. Serialised into the tenant-metadata catalogue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connection {
    pub id: Uuid,
    /// Tenant whose catalogue row holds this connection — the organization or
    /// the workspace the creator picked. Recorded because `resolve_metadata`
    /// returns an inherited row without saying whose it was, and both the UI
    /// ("inherited from the organization") and `delete` (which must edit the
    /// owning row) need to know.
    pub owner_tenant_id: Uuid,
    /// Driver key: `gitlab`, `github`, …
    pub provider: String,
    pub label: String,
    /// Account the credential resolved to when it was verified — GitLab or
    /// GitHub username, or a short capability line for a model provider. Kept
    /// so the catalogue can say *whose* credential this is without a round trip
    /// to the provider on every page load.
    #[serde(default)]
    pub account: String,
    pub base_url: String,
    /// credstore reference holding the token. Never returned over the API.
    pub secret_ref: String,
    /// `personal` | `workspace` | `organization`
    pub scope: String,
    /// Subject that created the connection, as a string principal.
    ///
    /// Recorded for `studio-identity` (ADR-0012 §2): a `personal` connection
    /// passed `ConnectorDriver::test()` against the provider, so it is standing
    /// proof that *this* person controls `account`. Without a creator the proof
    /// has nobody to attach to, and guessing is the failure this whole flow
    /// exists to avoid — hence `#[serde(default)]` and an explicit "unknown
    /// owner" branch there rather than a fallback. Catalogue rows written
    /// before this field simply carry an empty string.
    #[serde(default)]
    pub created_by: String,
    pub created_at_epoch_secs: u64,
    /// What the driver takes beside the address and the credential, checked
    /// by it ([`super::driver::ConnectorDriver::check_options`]): a gear
    /// repository's `ref` and `source_id`. Empty for every other kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
}

/// A gear repository as the server clones it (ADR-0046): the repository
/// port's (`studio_kit_ports::repositories`), re-exported where it was.
pub use studio_kit_ports::repositories::GearRepositorySource;

/// One request to add a connection.
///
/// A struct rather than a six-argument list: `provider`, `label`, `base_url`,
/// `token` and `scope` are all strings describing one intent, and positional
/// parameters of the same type are exactly the kind that get silently swapped.
#[derive(Debug, Clone)]
pub struct NewConnection<'a> {
    /// Where the catalogue row goes: an organization (inherited by all its
    /// workspaces) or a single workspace. The caller decides; the gear must not
    /// infer it from the session's tenant.
    pub owner_tenant: Uuid,
    /// Driver key from the provider list.
    pub provider: &'a str,
    /// Human label shown in the UI.
    pub label: &'a str,
    /// Installation root; `None` = the driver's default.
    pub base_url: Option<&'a str>,
    /// Credential, verified before anything is stored.
    pub token: &'a str,
    /// `personal` | `workspace` | `organization` — becomes the credstore
    /// sharing mode of the stored token.
    pub scope: &'a str,
    /// The driver's options; empty for a driver that takes none.
    pub options: BTreeMap<String, String>,
}

/// A connection to be made by signing in (ADR-0049 §1): everything a
/// [`NewConnection`] says except the credential, which the sign-in brings.
pub struct NewSignIn<'a> {
    pub owner_tenant: Uuid,
    pub provider: &'a str,
    pub label: &'a str,
    pub base_url: Option<&'a str>,
    pub scope: &'a str,
    /// The callback page of the portal the person starts from; `None` = the
    /// driver's default. It must be one the driver is configured with.
    pub redirect_uri: Option<&'a str>,
}

/// How long a person has to come back from the identity provider.
pub const SIGN_IN_TTL_SECS: u64 = 600;

/// A sign-in between its two halves, kept in credstore under its `state`.
#[derive(Serialize, Deserialize)]
struct PendingSignIn {
    provider: String,
    label: String,
    base_url: String,
    scope: String,
    owner_tenant: Uuid,
    verifier: String,
    started_at_epoch_secs: u64,
    /// The callback the person was sent back to; the code is exchanged with
    /// the same one. Empty in a sign-in started before it was kept.
    #[serde(default)]
    redirect_uri: String,
}

fn pending_key(state: &str) -> anyhow::Result<SecretRef> {
    // A state is a simple UUID; anything else never came from oauth_start.
    let state = state.trim();
    if state.len() != 32 || !state.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(anyhow!(
            "this sign-in has expired or was not started by you; start it again"
        ));
    }
    SecretRef::new(format!("studio-oauth-{state}")).map_err(|e| anyhow!("bad sign-in state: {e}"))
}

/// A verified credential on its way into the catalogue.
struct Stored<'a> {
    owner_tenant: Uuid,
    provider: &'a str,
    label: &'a str,
    base_url: String,
    secret: &'a str,
    scope: ConnectionScope,
    options: BTreeMap<String, String>,
}

/// One request to change a connection.
///
/// The same reasoning as [`NewConnection`], and the same trap: `label`,
/// `base_url` and `token` are three same-typed optional strings, which is
/// exactly the argument list a refactor silently reorders.
///
/// Every field means "omitted = unchanged".
#[derive(Debug, Clone, Default)]
pub struct ConnectionEdit<'a> {
    /// New label.
    pub label: Option<&'a str>,
    /// New installation root; an explicitly empty string means "back to the
    /// provider's default", the only way to undo a typo'd self-hosted URL.
    pub base_url: Option<&'a str>,
    /// Replacement credential. The change is verified against the stored one
    /// when this is absent.
    pub token: Option<&'a str>,
    /// Replacement options, checked by the driver; kept when absent.
    pub options: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Catalogue {
    #[serde(default)]
    items: Vec<Connection>,
}

/// What [`ConnectorService::delivery_preflight`] found out about a connection.
#[derive(Debug, Clone)]
pub struct DeliveryPreflight {
    pub label: String,
    /// `personal` | `workspace` | `organization`.
    pub scope: String,
    /// Whether the credential already fixes the channel (an incoming webhook).
    pub fixed_target: bool,
}

/// A provider the assembly can actually serve, i.e. one whose plugin gear is
/// linked and registered.
#[derive(Debug, Clone)]
pub struct ProviderInfo {
    pub provider: String,
    pub display_name: String,
    /// The provider's mark as one SVG document, when its driver brings one.
    pub icon: Option<String>,
    pub default_base_url: String,
    pub instance_id: String,
    /// `source_code` | `ai` | `notification` — decides which affordances the
    /// provider offers: browsing repositories, or posting messages.
    pub category: String,
    /// Field label for the credential ("Personal Access Token (PAT)", "API Key").
    pub credential_label: String,
    /// Placeholder hinting at the credential's shape.
    pub credential_hint: String,
    /// For a notification provider: whether the credential already decides
    /// which channel messages land in (an incoming webhook), so there is no
    /// channel to list and none to pick.
    pub fixed_target: bool,
    pub token_optional: bool,
    /// Whether a connection is made by signing in (ADR-0049).
    pub sign_in: bool,
    /// Whether a connection may be made with a pasted credential; for a
    /// provider that also signs in, its own access key.
    pub pasted_key: bool,
    /// The form a connection is made with, in the order a client draws it.
    pub fields: Vec<super::driver::FormField>,
    /// Who may hold a connection: `any` | `organization` | `personal`.
    pub holder: &'static str,
    /// Whether that holder is the only one the form offers.
    pub holder_fixed: bool,
    /// Whether a repository's files can be read through it.
    pub reads_files: bool,
}

pub struct ConnectorService {
    am: Arc<dyn AccountManagementClient>,
    credstore: Arc<dyn CredStoreClientV1>,
    /// Resolved drivers keyed by provider key, in registration order.
    drivers: BTreeMap<String, (String, Arc<dyn ConnectorDriver>)>,
}

/// The address a connection will actually be used with, checked before it is.
///
/// `base_url` is typed by a tenant member and the backend then makes requests
/// to it carrying that connection's credential, so an unchecked value is a
/// request-forgery primitive — see [`super::url_guard`]. Every path that can
/// set one comes through here: creating a connection, editing one, and probing
/// a credential before it is stored.
///
/// The driver's own default is not a member's input: it is the deployment's
/// configuration (Research's address is the operator's, and on a stand that
/// runs the Research emulator it is `http://research.localhost:…`). It is
/// parsed, not held to the rule a typed address is. A driver without one (a
/// gear repository) is refused an empty address.
pub(super) fn resolve_base_url(
    driver: &dyn ConnectorDriver,
    supplied: Option<&str>,
) -> anyhow::Result<String> {
    let typed = supplied.map(str::trim).filter(|u| !u.is_empty());
    let raw = typed.unwrap_or_else(|| driver.default_base_url());
    if raw.is_empty() {
        anyhow::bail!(
            "a {} connection needs its Server URL: there is no default to connect to",
            driver.display_name().to_lowercase()
        );
    }
    let url = match typed {
        Some(raw) => check_url(raw, "Server URL", driver.base_url_rule())?,
        None => reqwest::Url::parse(raw).map_err(|e| {
            anyhow::anyhow!(
                "this Studio's {} address '{raw}' is not a URL: {e}",
                driver.display_name()
            )
        })?,
    };
    // Parsed and re-rendered rather than passed through: `Url` has already
    // normalised the host, and what the driver joins paths onto should be what
    // was checked, not the string beside it.
    Ok(url.as_str().trim_end_matches('/').to_string())
}

fn direct_base_url(
    driver: &dyn ConnectorDriver,
    base_url: &str,
    options: &BTreeMap<String, String>,
) -> String {
    if platform_auth(options) {
        driver.default_base_url().to_string()
    } else {
        base_url.to_string()
    }
}

/// Why a create or an edit was refused: it turns `platform_auth` on or off,
/// and the caller is not a platform administrator.
///
/// A connection with `platform_auth` reads GitHub with the platform's
/// credential through the GitHub mirror, so turning it on is a platform act
/// until the mirror reads with each connection's own credential (#1094).
#[derive(Debug)]
pub struct PlatformAuthRefused;

impl std::fmt::Display for PlatformAuthRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "only a platform administrator may turn `{OPTION_PLATFORM_AUTH}` on or off for a \
             connection"
        )
    }
}

impl std::error::Error for PlatformAuthRefused {}

/// Does going from `before` (`None` for a new connection) to `after` set or
/// change `platform_auth`? Its value, not its spelling: an explicit `false`
/// on a new connection is the same as leaving it out.
fn changes_platform_auth(
    before: Option<&BTreeMap<String, String>>,
    after: &BTreeMap<String, String>,
) -> bool {
    platform_auth(after) != before.is_some_and(platform_auth)
}

/// Refuse a change to `platform_auth` unless the caller is a platform
/// administrator; let everything else through untouched.
///
/// `admins` is studio-user's answer (`OrganizationReader::is_platform_admin`),
/// the one rule every platform route uses. Without it, or when it cannot say,
/// nobody is an administrator: the failure narrows, never widens.
async fn guard_platform_auth(
    ctx: &SecurityContext,
    admins: Option<&dyn OrganizationReader>,
    before: Option<&BTreeMap<String, String>>,
    after: &BTreeMap<String, String>,
) -> anyhow::Result<()> {
    if !changes_platform_auth(before, after) {
        return Ok(());
    }
    let admin = match admins {
        Some(reader) => reader
            .is_platform_admin(&ctx.subject_id().to_string())
            .await
            .unwrap_or(false),
        None => false,
    };
    if admin {
        Ok(())
    } else {
        Err(PlatformAuthRefused.into())
    }
}

/// Marking a gear repository where "Create a gear" writes unmarks the
/// tenant's other gear repositories: there is one such place. `keep` is the
/// connection being marked.
fn single_create_target(items: &mut [Connection], keep: Uuid) {
    use super::gear_repository::{OPTION_CREATE_TARGET, PROVIDER, is_create_target};
    let marked = items
        .iter()
        .any(|c| c.id == keep && is_create_target(&c.options));
    if !marked {
        return;
    }
    for c in items
        .iter_mut()
        .filter(|c| c.provider == PROVIDER && c.id != keep)
    {
        c.options.remove(OPTION_CREATE_TARGET);
    }
}

/// What a refused test is put down to: the credential, unless the connection
/// may have none -- then it is the repository or the ref that was not there.
fn refusal(driver: &dyn ConnectorDriver) -> &'static str {
    if driver.token_optional() {
        "the provider refused it"
    } else {
        "the credential was rejected by the provider"
    }
}

/// Why a stored token did not come back. credstore answers a caller it will
/// not serve exactly as it answers for a missing secret, so the message names
/// who can read it by the connection's scope: a shared one only its members
/// (a platform administrator looking at an organization is not one), a
/// personal one only its owner. The leading "the token for connection '…' is
/// not readable" is what callers match on (graph sync, the catalogue's hint).
pub(crate) fn unreadable_token(c: &Connection) -> String {
    let who = match c.scope.as_str() {
        "organization" => "only members of the organization it belongs to can use it",
        "workspace" => "only members of the workspace it belongs to can use it",
        _ => "it is someone's personal token, which only they can use",
    };
    format!(
        "the token for connection '{}' is not readable — {who}, or it has been removed",
        c.label
    )
}

/// The context a connection's token is kept and read in.
///
/// A connection's token belongs to the tenant that holds the connection
/// (`owner`, the organization the portal creates it on), so it is kept and
/// read there, as the caller acting in it -- whoever made it: a member at home
/// in the organization, a platform administrator whose home is the root (whose
/// `shared` token, kept at home, every organization inherited), or a person
/// signed in through a broker, whose home is the sandbox tenant. Keyed on the
/// caller's home, the token was out of reach of the connection's other users
/// and, for the last, kept nowhere at all: credstore could not resolve the
/// sandbox (`TenantNotFound`).
///
/// A personal connection too: its sharing (`private`) keeps it the person's
/// alone wherever it is kept, and the organization is where the readers that
/// take a connection's reference look (the Git proxy, a session's project
/// sources and a repository sync read in the project's organization) -- and
/// where a member's personal token always was, their home being the
/// organization. A row without an owner (written before the field) stays
/// with the caller.
///
/// Only for a connection read from its catalogue as the caller:
/// [`crate::org_scope::acting_in`] wants the caller shown to reach `owner`
/// first, and that read is account-management's check that it does.
fn secret_context(ctx: &SecurityContext, owner: Uuid) -> SecurityContext {
    if owner.is_nil() {
        return ctx.clone();
    }
    crate::org_scope::acting_in_org(ctx, owner).unwrap_or_else(|_| ctx.clone())
}

/// Two gear repositories of one tenant may not share a source id: the engine
/// takes each as a root's directory name, and `product.gdl` names gears'
/// repositories by it. `except` is the connection being edited.
fn unique_source_id(
    items: &[Connection],
    provider: &str,
    options: &BTreeMap<String, String>,
    except: Option<Uuid>,
) -> anyhow::Result<()> {
    let key = super::gear_repository::OPTION_SOURCE_ID;
    let Some(id) = options.get(key) else {
        return Ok(());
    };
    if let Some(other) = items
        .iter()
        .find(|c| c.provider == provider && Some(c.id) != except && c.options.get(key) == Some(id))
    {
        return Err(anyhow!(
            "the source id `{id}` is taken by `{}`; give this repository another",
            other.label
        ));
    }
    Ok(())
}

/// Refuse to move a connection to a different address unless its token comes
/// with the request.
///
/// The token is never returned by any route, but it is *used*: a sync clones
/// from `{base_url}/{repo}.git`, and git hands the credential to whatever host
/// that names. So a tenant member could point an organization's connection at
/// a host of their own and read the organization's token out of their own
/// access log.
///
/// The scope guard in `update` does not stop that, and should not: it protects
/// personal connections only, because a shared connection is shared — everyone
/// in the tenant may edit it. What must not be shared is the credential, and
/// the credential is what moving the address gives away.
///
/// Requiring the token alongside the address closes it without inventing a
/// permission. Whoever supplies the credential already holds it, so the move
/// discloses nothing new — and rotating while relocating is what a real
/// migration looks like anyway.
fn address_change_needs_token(
    new_base_url: &str,
    existing_base_url: &str,
    token: Option<&str>,
) -> anyhow::Result<()> {
    if new_base_url != existing_base_url && token.is_none() {
        return Err(anyhow!(
            "changing the address of a connection requires its token — the credential is \
             sent to whatever host the address names, so moving it without supplying the \
             token would disclose a credential you may not hold"
        ));
    }
    Ok(())
}

/// Is `recorded_subject` one of the caller's own sign-in methods?
///
/// `created_by` stores the *subject* that wrote the row, so comparing it with
/// the caller's subject asks the wrong question: one human may hold several
/// logins, and a connection created under one of them is still theirs when they
/// sign in through another (ADR-0025). Both sides are therefore resolved to a
/// person.
///
/// Without the identity gear (no database configured) there is nothing to
/// resolve with, and the subject comparison is the honest fallback: it can
/// refuse an edit the person should have been allowed, never allow one they
/// should not.
pub(super) async fn same_person(
    ctx: &SecurityContext,
    recorded_subject: &str,
    people: Option<&dyn PersonResolver>,
) -> anyhow::Result<bool> {
    if recorded_subject == ctx.subject_id().to_string() {
        // The same sign-in method is the same person, whatever identity knows —
        // and this is the common case, so it costs no lookup.
        return Ok(true);
    }
    let Some(people) = people else {
        return Ok(false);
    };
    let Some(recorded_person) = people.resolve_recorded_subject(recorded_subject).await? else {
        // A subject no login row knows cannot be another of the caller's own.
        return Ok(false);
    };
    Ok(recorded_person == people.resolve_caller(ctx).await?)
}

/// How many recorded subjects [`mine_of`] looks up at once.
const SUBJECT_LOOKUPS_IN_FLIGHT: usize = 4;

/// [`same_person`] for every subject in `recorded`, in order -- the answer a
/// list gives row by row, without asking row by row (#1077). Each distinct
/// subject is looked up once, a few at a time, and the caller is resolved
/// once, and only when one of them turned out to be a known person, as
/// [`same_person`] does. A lookup that fails answers "not the caller's", the
/// same refusal a failed [`same_person`] gives.
pub(super) async fn mine_of(
    ctx: &SecurityContext,
    recorded: &[&str],
    people: Option<&dyn PersonResolver>,
) -> Vec<bool> {
    use futures_util::StreamExt as _;
    let me = ctx.subject_id().to_string();
    let mut persons: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    if let Some(people) = people {
        // Owned: a stream of futures borrowing `&str` is not `Send` for every
        // lifetime the router's handler bound asks of it.
        let others: std::collections::BTreeSet<String> = recorded
            .iter()
            .filter(|s| **s != me)
            .map(|s| (*s).to_owned())
            .collect();
        persons = futures_util::stream::iter(others)
            .map(|subject: String| async move {
                let person = people
                    .resolve_recorded_subject(&subject)
                    .await
                    .ok()
                    .flatten();
                (subject, person)
            })
            .buffer_unordered(SUBJECT_LOOKUPS_IN_FLIGHT)
            .collect()
            .await;
    }
    let caller = match people {
        Some(people) if persons.values().any(Option::is_some) => {
            people.resolve_caller(ctx).await.ok()
        }
        _ => None,
    };
    recorded
        .iter()
        .map(|subject| {
            *subject == me
                || caller.as_ref().is_some_and(|caller| {
                    persons.get(*subject).and_then(Option::as_ref) == Some(caller)
                })
        })
        .collect()
}

impl ConnectorService {
    pub fn new(
        am: Arc<dyn AccountManagementClient>,
        credstore: Arc<dyn CredStoreClientV1>,
        drivers: Vec<(String, Arc<dyn ConnectorDriver>)>,
    ) -> Arc<Self> {
        let drivers = drivers
            .into_iter()
            .map(|(instance_id, d)| (d.provider().to_string(), (instance_id, d)))
            .collect();
        Arc::new(Self {
            am,
            credstore,
            drivers,
        })
    }

    /// The account-management client the catalogue is read through.
    pub(crate) fn am(&self) -> &Arc<dyn AccountManagementClient> {
        &self.am
    }

    pub fn providers(&self) -> Vec<ProviderInfo> {
        self.drivers
            .values()
            .map(|(instance_id, d)| ProviderInfo {
                provider: d.provider().to_string(),
                display_name: d.display_name().to_string(),
                icon: d.icon().map(str::to_owned),
                default_base_url: d.default_base_url().to_string(),
                instance_id: instance_id.clone(),
                category: d.category().as_str().to_string(),
                credential_label: d.credential_label().to_string(),
                credential_hint: d.credential_hint().to_string(),
                fixed_target: d.fixed_target(),
                token_optional: d.token_optional(),
                sign_in: d.signs_in(),
                pasted_key: d.takes_pasted_key(),
                fields: d.form_fields(),
                holder: d.holder().as_str(),
                holder_fixed: d.holder_fixed(),
                reads_files: d.reads_files(),
            })
            .collect()
    }

    fn driver(&self, provider: &str) -> anyhow::Result<&Arc<dyn ConnectorDriver>> {
        self.drivers
            .get(provider)
            .map(|(_, d)| d)
            .ok_or_else(|| anyhow!("no driver for provider '{provider}' in this deployment"))
    }

    /// The driver of `provider`, for a read that needs no connection
    /// ([`super::repository::Repository::public`]).
    pub(crate) fn driver_for(&self, provider: &str) -> anyhow::Result<&Arc<dyn ConnectorDriver>> {
        self.driver(provider)
    }

    fn type_id() -> GtsTypeId {
        GtsTypeId::new(CONNECTIONS_METADATA_TYPE)
    }

    /// Catalogue visible from `tenant`: its own row, or the nearest ancestor's
    /// when it has none. `tenant` is the context the caller is acting in — a
    /// workspace, or an organization — not necessarily the caller's own tenant.
    async fn load(&self, ctx: &SecurityContext, tenant: Uuid) -> anyhow::Result<Catalogue> {
        load_catalogue(self.am.as_ref(), ctx, tenant).await
    }

    /// Catalogue stored directly on `tenant`. Writes must not silently absorb
    /// an inherited catalogue into a child tenant, so mutations read the direct
    /// row only.
    async fn load_own(&self, ctx: &SecurityContext, tenant: Uuid) -> anyhow::Result<Catalogue> {
        match self.am.get_metadata(ctx, tenant, Self::type_id()).await {
            Ok(e) => Ok(serde_json::from_value(e.value).unwrap_or_default()),
            // Absent row is the common case on the first connection; AM
            // raises NotFound for an unregistered schema, which the gear logs
            // at init, so treating both as "empty" keeps the happy path clean.
            Err(toolkit_canonical_errors::CanonicalError::NotFound { .. }) => {
                Ok(Catalogue::default())
            }
            // Anything else is not "empty": the write made from it would
            // replace the catalogue with the one connection being added.
            Err(e) => Err(catalogue_error(e, "cannot read the connection catalogue")),
        }
    }

    async fn store(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        catalogue: &Catalogue,
    ) -> anyhow::Result<()> {
        self.am
            .upsert_metadata(
                ctx,
                tenant,
                // #[non_exhaustive]: build through the constructor. No
                // expected_version — last-write-wins is right here, the
                // catalogue is edited by one person at a time and a lost
                // update would only mean re-adding a connection.
                UpsertMetadataRequest::new(Self::type_id(), serde_json::to_value(catalogue)?),
            )
            .await
            .map_err(|e| catalogue_error(e, "cannot write the connection catalogue"))?;
        Ok(())
    }

    pub async fn list(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Vec<Connection>> {
        Ok(self.load(ctx, tenant).await?.items)
    }

    /// `tenant`'s own connections together with those held above it up to its
    /// organization -- a project's, its workspace's and its organization's --
    /// each once, nearest first (#1043). [`Self::list`] stops at the nearest
    /// tenant with a catalogue, so a project with a connection of its own hid
    /// its organization's.
    ///
    /// Nothing held above the organization: the platform root's connections
    /// are not the organization's to use (`ownership`), so a list of what a
    /// project can use does not offer them -- unless the tenant asked about is
    /// the root itself. The tenant's own catalogue failing to read fails the
    /// list; an ancestor that cannot be read is left out.
    pub async fn list_with_ancestors(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Vec<Connection>> {
        // One walk answers both halves: its first level is exactly what
        // `list` reads, so that catalogue is not asked for twice (#1077).
        let mut levels = reachable_catalogues(self.am.as_ref(), ctx, tenant)
            .await
            .into_iter();
        let own = levels
            .next()
            .unwrap_or_else(|| Ok(Catalogue::default()))?
            .items;
        let reachable = flatten_reachable(
            std::iter::once(own.clone()).chain(levels.flatten().map(|c| c.items)),
        );
        Ok(merge_reachable(tenant, own, reachable))
    }

    /// The gear repositories `tenant` itself holds (ADR-0046), oldest first,
    /// each with what a clone needs. Only the tenant's own: the platform's
    /// are read in the root, an organization's in the organization, and an
    /// inherited row is not the tenant's repository. The token is for the
    /// server's clone and never leaves it.
    pub async fn gear_repositories(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Vec<GearRepositorySource>> {
        use super::gear_repository::{OPTION_REF, OPTION_SOURCE_ID, PROVIDER};
        // A read only: a catalogue that cannot be read holds no repository
        // here, as it always did.
        let mut rows: Vec<Connection> = self
            .load_own(ctx, tenant)
            .await
            .unwrap_or_default()
            .items
            .into_iter()
            .filter(|c| c.provider == PROVIDER)
            .collect();
        rows.sort_by_key(|c| c.created_at_epoch_secs);
        let driver = self.driver(PROVIDER)?;
        // Every token at once: each is a credstore read, and this list is read
        // on the way into the engine's routes, where one read after another
        // added up per repository. The rows' order is kept: it is the engine's.
        let reads = rows.into_iter().filter_map(|c| {
            let source_id = c.options.get(OPTION_SOURCE_ID).cloned()?;
            Some(async move {
                let url = driver.clone_url(&c.base_url, "")?;
                let token = self.auth(ctx, &c).await?.token;
                let (username, _) = driver.clone_credentials(&token);
                anyhow::Ok(GearRepositorySource {
                    connection_id: c.id,
                    source_id,
                    repo: super::gear_repository::repository_of(&c.base_url)?,
                    url,
                    git_ref: c.options.get(OPTION_REF).cloned().unwrap_or_default(),
                    create_target: super::gear_repository::is_create_target(&c.options),
                    username: username.to_string(),
                    token,
                })
            })
        });
        futures_util::future::try_join_all(reads).await
    }

    /// The tenant, `from` or one of its ancestors, whose catalogue lists
    /// connection `id`: where a project's record of "this connection" can be
    /// resolved. Each level is read, because [`Self::list`] stops at the nearest
    /// tenant that has a catalogue at all, and a project's source is usually
    /// connected on its organization, above a workspace with catalogue of its own.
    pub async fn locate(&self, ctx: &SecurityContext, from: Uuid, id: Uuid) -> Option<Uuid> {
        self.nearest_by_id(ctx, from, id)
            .await
            .map(|(tenant, _)| tenant)
    }

    /// Connection `id` itself, with the tenant [`Self::locate`] finds it on.
    pub async fn nearest_by_id(
        &self,
        ctx: &SecurityContext,
        from: Uuid,
        id: Uuid,
    ) -> Option<(Uuid, Connection)> {
        self.nearest(ctx, from, |c| c.id == id).await
    }

    /// The tenant whose catalogue row holds the connection a use from
    /// `tenant` takes -- `connection_id`, or the default `provider`
    /// connection when none is named. Not [`Self::locate`]: catalogues are
    /// inherited whole, so a project without one of its own lists the
    /// root's connections as if they were its own; the row's
    /// `owner_tenant_id` says where it really is. `None` when there is none.
    pub async fn holder_of(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Option<Uuid> {
        match connection_id {
            Some(id) => self
                .nearest_by_id(ctx, tenant, id)
                .await
                .map(|(found, c)| holder_of_row(&c, found)),
            None => {
                let (_, _, c) = self
                    .named_or_default(ctx, tenant, None, provider)
                    .await
                    .ok()?;
                if c.owner_tenant_id.is_nil() {
                    self.locate(ctx, tenant, c.id).await
                } else {
                    Some(c.owner_tenant_id)
                }
            }
        }
    }

    /// Refuse a use, for `scope` (a project, workspace or organization -- or
    /// the root, for itself), of a connection the organization `scope` is in
    /// does not own ([`super::ownership`]): the use starts from `tenant`
    /// through `connection_id`, or the default `provider` connection when
    /// none is named. A connection that cannot be found is let through: the
    /// use fails on its own, saying so.
    pub async fn ensure_owned(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Result<(), NotOwned> {
        let holder = self.holder_of(ctx, tenant, connection_id, provider).await;
        check_owned(self.am.as_ref(), ctx, scope, tenant, holder).await
    }

    /// The same rule for a use that names a token rather than a connection
    /// (a repository sync carries the `secret_ref` it reads with): `caller`
    /// may act for `tenant`, and the connection holding `secret_ref`, found
    /// from `tenant`, is held within `tenant`'s organization. `Ok(None)` when
    /// no connection reachable from `tenant` holds that reference -- the
    /// caller decides; credstore would still read it, so a reader of
    /// repositories refuses it.
    pub async fn ensure_secret_owned(
        &self,
        ctx: &SecurityContext,
        caller: Uuid,
        tenant: Uuid,
        secret_ref: &str,
    ) -> Result<Option<Uuid>, NotOwned> {
        check_owned(self.am.as_ref(), ctx, caller, tenant, None).await?;
        let Some((at, c)) = self
            .nearest(ctx, tenant, |c| c.secret_ref == secret_ref)
            .await
        else {
            return Ok(None);
        };
        let holder = holder_of_row(&c, at);
        check_owned(self.am.as_ref(), ctx, tenant, tenant, Some(holder)).await?;
        Ok(Some(holder))
    }

    /// The organization `scope` hangs under, read as the caller; `None`
    /// when it hangs under none or cannot be read.
    pub async fn organization_of(&self, ctx: &SecurityContext, scope: Uuid) -> Option<Uuid> {
        crate::organizations::sdk::organization_of(self.am.as_ref(), ctx, scope).await
    }

    pub async fn platform_auth(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        secret_ref: &str,
    ) -> bool {
        self.nearest(ctx, tenant, |c| c.secret_ref == secret_ref)
            .await
            .is_some_and(|(_, c)| platform_auth(&c.options))
    }

    async fn nearest(
        &self,
        ctx: &SecurityContext,
        from: Uuid,
        wanted: impl Fn(&Connection) -> bool,
    ) -> Option<(Uuid, Connection)> {
        nearest_in(self.am.as_ref(), ctx, from, wanted).await
    }

    async fn find(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
    ) -> anyhow::Result<Connection> {
        self.load(ctx, tenant)
            .await?
            .items
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| anyhow!("connection {id} not found"))
    }

    /// Connection `c`'s token, with the context that holds it: the
    /// connection's own tenant ([`secret_context`]), then, for a token kept
    /// before that rule, the caller's home -- where every token used to go,
    /// so an organization connection a member at home in it made is there
    /// already, and one in a workspace was kept in its creator's home. That
    /// second read is the one this service always made, so it reaches nothing
    /// it did not; it fails quietly (a caller whose home credstore cannot
    /// resolve, the sandbox before it existed) and the token reads as absent.
    /// `None` when neither holds it.
    async fn read_secret(
        &self,
        ctx: &SecurityContext,
        c: &Connection,
        key: &SecretRef,
    ) -> anyhow::Result<Option<(SecurityContext, GetSecretResponse)>> {
        let home = secret_context(ctx, c.owner_tenant_id);
        let found = self
            .credstore
            .get(&home, key)
            .await
            .map_err(|e| anyhow!("credstore: {e}"))?;
        if let Some(secret) = found {
            // Inherited from the caller's home -- a platform administrator's
            // `shared` token, kept in the root before -- it is rewritten there.
            let holder =
                if secret.is_inherited && secret.owner_tenant_id.0 == ctx.subject_tenant_id() {
                    ctx.clone()
                } else {
                    home
                };
            return Ok(Some((holder, secret)));
        }
        if home.subject_tenant_id() == ctx.subject_tenant_id() {
            return Ok(None);
        }
        match self.credstore.get(ctx, key).await {
            Ok(found) => Ok(found.map(|secret| (ctx.clone(), secret))),
            Err(error) => {
                tracing::debug!(
                    connection = %c.id,
                    "studio-connector: no token in the connection's tenant, and the caller's \
                     home could not be read for an older one ({error})"
                );
                Ok(None)
            }
        }
    }

    /// Assemble driver credentials for a stored connection.
    async fn auth(&self, ctx: &SecurityContext, c: &Connection) -> anyhow::Result<ConnectionAuth> {
        let base_url = direct_base_url(self.driver(&c.provider)?.as_ref(), &c.base_url, &c.options);
        // Stored without a credential (a public gear repository).
        if c.secret_ref.is_empty() {
            return Ok(ConnectionAuth {
                base_url,
                token: String::new(),
            });
        }
        let key = SecretRef::new(&c.secret_ref)
            .map_err(|e| anyhow!("bad secret reference '{}': {e}", c.secret_ref))?;
        let (holder, secret) = self
            .read_secret(ctx, c, &key)
            .await?
            .ok_or_else(|| anyhow!(unreadable_token(c)))?;
        let stored = String::from_utf8(secret.value.as_bytes().to_vec())
            .context("stored token is not valid UTF-8")?;
        // A signed-in provider stores a refresh token and is called with an
        // access token (ADR-0049 §1); a pasted credential is both.
        let access = self.driver(&c.provider)?.access_token(&stored).await?;
        if let Some(rotated) = access.rotated {
            // The provider made the stored token unusable when it handed out
            // this one, so a failed write here loses the connection: say so
            // rather than carry on with a call that works only once. Kept
            // where it was read from.
            self.credstore
                .put(
                    &holder,
                    &key,
                    SecretValue::new(rotated.into_bytes()),
                    ConnectionScope::parse(&c.scope)?.sharing(),
                    WritePrecondition::Exists,
                )
                .await
                .map_err(|e| {
                    anyhow!(
                        "cannot keep the renewed sign-in for '{}': {e}; sign in again",
                        c.label
                    )
                })?;
        }
        Ok(ConnectionAuth {
            base_url,
            token: access.token,
        })
    }

    /// Verify credentials, store them, and append the connection. The test
    /// runs *before* anything is written: a typo should not leave a dead
    /// entry behind.
    ///
    /// `owner_tenant` decides the reach of the connection: an organization,
    /// where metadata inheritance makes it visible to every workspace under
    /// it, or a single workspace. That choice belongs to the caller — the
    /// gear must not guess it from the session's tenant.
    ///
    /// `admins` answers whether the caller is a platform administrator, asked
    /// only when the connection would carry `platform_auth`.
    pub async fn create(
        &self,
        ctx: &SecurityContext,
        admins: Option<&dyn OrganizationReader>,
        req: NewConnection<'_>,
    ) -> anyhow::Result<(Connection, DriverIdentity)> {
        let NewConnection {
            owner_tenant,
            provider,
            label,
            base_url,
            token,
            scope,
            options,
        } = req;
        let driver = self.driver(provider)?;
        if !driver.takes_pasted_key() {
            return Err(anyhow!(
                "a {} connection is made by signing in, not with a pasted credential",
                driver.display_name()
            ));
        }
        let label = label.trim();
        if label.is_empty() {
            return Err(anyhow!("label is required"));
        }
        let token = token.trim();
        if token.is_empty() && !driver.token_optional() {
            return Err(anyhow!("token is required"));
        }
        if !token.is_empty() {
            driver.check_pasted_key(token)?;
        }
        let base_url = resolve_base_url(driver.as_ref(), base_url)?;
        let scope = ConnectionScope::parse(scope)?;
        let options = driver.check_options(&base_url, &options)?;
        guard_platform_auth(ctx, admins, None, &options).await?;
        let mut catalogue = self.load_own(ctx, owner_tenant).await?;
        unique_source_id(&catalogue.items, provider, &options, None)?;

        let identity = driver
            .test_with_options(
                &ConnectionAuth {
                    base_url: direct_base_url(driver.as_ref(), &base_url, &options),
                    token: token.to_string(),
                },
                &options,
            )
            .await
            .context(refusal(driver.as_ref()))?;

        self.insert(
            ctx,
            &mut catalogue,
            Stored {
                owner_tenant,
                provider,
                label,
                base_url,
                secret: token,
                scope,
                options,
            },
            identity,
        )
        .await
    }

    /// Store a verified credential and append its connection to `catalogue`,
    /// the owner's own row.
    async fn insert(
        &self,
        ctx: &SecurityContext,
        catalogue: &mut Catalogue,
        new: Stored<'_>,
        identity: DriverIdentity,
    ) -> anyhow::Result<(Connection, DriverIdentity)> {
        let Stored {
            owner_tenant,
            provider,
            label,
            base_url,
            secret: token,
            scope,
            options,
        } = new;
        let id = Uuid::new_v4();
        // No credential, no secret: a public gear repository is read
        // anonymously, and [`Self::auth`] reads an empty reference as that.
        let secret_ref = if token.is_empty() {
            String::new()
        } else {
            format!("studio-connection-{id}")
        };
        if !token.is_empty() {
            let key =
                SecretRef::new(&secret_ref).map_err(|e| anyhow!("bad secret reference: {e}"))?;
            // In the owner's tenant ([`secret_context`]), whose catalogue was
            // just read as the caller.
            self.credstore
                .create(
                    &secret_context(ctx, owner_tenant),
                    &key,
                    SecretValue::new(token.as_bytes().to_vec()),
                    scope.sharing(),
                )
                .await
                .map_err(|e| anyhow!("cannot store the token: {e}"))?;
        }

        let connection = Connection {
            id,
            owner_tenant_id: owner_tenant,
            provider: provider.to_string(),
            label: label.to_string(),
            account: identity.account.clone(),
            base_url,
            secret_ref,
            scope: scope.as_str().to_string(),
            created_by: ctx.subject_id().to_string(),
            created_at_epoch_secs: now_secs(),
            options,
        };
        catalogue.items.push(connection.clone());
        single_create_target(&mut catalogue.items, connection.id);
        self.store(ctx, owner_tenant, catalogue).await?;
        Ok((connection, identity))
    }

    /// Verify a credential without storing anything — the "Test connection"
    /// button next to "Test & save". Takes no security context because
    /// nothing is read from or written to the tenant.
    pub async fn probe(
        &self,
        provider: &str,
        base_url: Option<&str>,
        token: &str,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        let driver = self.driver(provider)?;
        let token = token.trim();
        if token.is_empty() && !driver.token_optional() {
            return Err(anyhow!("token is required"));
        }
        if !token.is_empty() {
            driver.check_pasted_key(token)?;
        }
        let base_url = resolve_base_url(driver.as_ref(), base_url)?;
        if options.is_empty() {
            return driver
                .test(&ConnectionAuth {
                    base_url,
                    token: token.to_string(),
                })
                .await;
        }
        // The options the form would store, so the test runs as the saved
        // connection will (a SIEM webhook's `auth` and `format`).
        let options = driver.check_options(&base_url, options)?;
        driver
            .test_with_options(
                &ConnectionAuth {
                    base_url: direct_base_url(driver.as_ref(), &base_url, &options),
                    token: token.to_string(),
                },
                &options,
            )
            .await
    }

    /// The first half of a sign-in (ADR-0049 §1): where to send the person.
    ///
    /// Everything the second half needs -- the PKCE verifier and what the
    /// connection will be -- is kept in credstore under the `state`, private
    /// to the caller. Only the same person can therefore finish it, and a
    /// `state` replayed by anyone else finds nothing.
    pub async fn oauth_start(
        &self,
        ctx: &SecurityContext,
        req: NewSignIn<'_>,
    ) -> anyhow::Result<String> {
        let driver = self.driver(req.provider)?;
        if !driver.signs_in() {
            return Err(anyhow!(
                "a {} connection is made with a pasted credential, not by signing in",
                driver.display_name()
            ));
        }
        if req.label.trim().is_empty() {
            return Err(anyhow!("label is required"));
        }
        ConnectionScope::parse(req.scope)?;
        let base_url = resolve_base_url(driver.as_ref(), req.base_url)?;

        let state = Uuid::new_v4().simple().to_string();
        let pkce = super::oauth::Pkce::new();
        let (url, redirect_uri) = driver.sign_in_url(&state, &pkce, req.redirect_uri)?;
        let pending = PendingSignIn {
            provider: req.provider.to_owned(),
            label: req.label.trim().to_owned(),
            base_url,
            scope: req.scope.to_owned(),
            owner_tenant: req.owner_tenant,
            verifier: pkce.verifier,
            started_at_epoch_secs: now_secs(),
            redirect_uri,
        };
        self.credstore
            .create(
                ctx,
                &pending_key(&state)?,
                SecretValue::new(serde_json::to_vec(&pending)?),
                SharingMode::Private,
            )
            .await
            .map_err(|e| anyhow!("cannot start the sign-in: {e}"))?;
        Ok(url)
    }

    /// The second half: the code the identity provider sent back becomes a
    /// verified, stored connection. The pending sign-in is used once, by the
    /// person who started it, within [`SIGN_IN_TTL_SECS`].
    pub async fn oauth_complete(
        &self,
        ctx: &SecurityContext,
        state: &str,
        code: &str,
    ) -> anyhow::Result<(Connection, DriverIdentity)> {
        let key = pending_key(state)?;
        let gone = || anyhow!("this sign-in has expired or was not started by you; start it again");
        let pending = self
            .credstore
            .get(ctx, &key)
            .await
            .map_err(|e| anyhow!("credstore: {e}"))?
            .ok_or_else(gone)?;
        // Used once, whatever happens next.
        if let Err(e) = self
            .credstore
            .delete(ctx, &key, WritePrecondition::Exists)
            .await
        {
            tracing::warn!("studio-connector: a finished sign-in was not removed: {e}");
        }
        let pending: PendingSignIn =
            serde_json::from_slice(pending.value.as_bytes()).map_err(|_| gone())?;
        if now_secs().saturating_sub(pending.started_at_epoch_secs) > SIGN_IN_TTL_SECS {
            return Err(gone());
        }

        let driver = self.driver(&pending.provider)?;
        let tokens = driver
            .exchange_code(code.trim(), &pending.verifier, &pending.redirect_uri)
            .await?;
        let signed = driver.signed_in(&pending.base_url, tokens).await?;
        let identity = driver
            .test(&ConnectionAuth {
                base_url: pending.base_url.clone(),
                token: signed.token,
            })
            .await
            .context(refusal(driver.as_ref()))?;

        let mut catalogue = self.load_own(ctx, pending.owner_tenant).await?;
        self.insert(
            ctx,
            &mut catalogue,
            Stored {
                owner_tenant: pending.owner_tenant,
                provider: &pending.provider,
                label: &pending.label,
                base_url: pending.base_url.clone(),
                secret: &signed.stored,
                scope: ConnectionScope::parse(&pending.scope)?,
                options: Default::default(),
            },
            identity,
        )
        .await
    }

    /// `tenant` is the context the caller is looking from; the row is edited on
    /// the connection's own tenant, so deleting an inherited connection from a
    /// workspace touches the organization's catalogue — and fails with the
    /// authorization error it should if the caller may not write there.
    /// Delete the personal connections `person` created in this tenant.
    ///
    /// Called when somebody leaves an organization. A *personal* connection
    /// holds that person's own credential in credstore, and under ADR-0012 the
    /// record is also their proof of controlling the external account — so an
    /// organization they are no longer part of must not keep either. Shared
    /// connections belong to the organization and stay.
    ///
    /// `created_by` stores the subject that wrote the row, so it is resolved to
    /// a person before being compared: somebody who created a connection under
    /// one of their logins is still its creator under another (ADR-0025).
    ///
    /// Returns how many were removed. A failure on one is logged and the rest
    /// are still taken: leaving half a person's credentials behind is worse
    /// than leaving none.
    pub async fn delete_personal_of(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        people: &dyn PersonResolver,
        person: &str,
    ) -> anyhow::Result<usize> {
        let mut removed = 0;
        for connection in self.list(ctx, tenant).await? {
            if connection.scope != ConnectionScope::Personal.as_str()
                || connection.created_by.trim().is_empty()
            {
                continue;
            }
            let creator = people
                .resolve_recorded_subject(&connection.created_by)
                .await
                .unwrap_or(None);
            if creator.as_deref() != Some(person) {
                continue;
            }
            match self.delete(ctx, tenant, connection.id).await {
                Ok(true) => removed += 1,
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    connection = %connection.id,
                    "studio-connector: could not remove a leaver's personal connection: {error:#}"
                ),
            }
        }
        Ok(removed)
    }

    pub async fn delete(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
    ) -> anyhow::Result<bool> {
        let Ok(connection) = self.find(ctx, tenant, id).await else {
            return Ok(false);
        };
        let owner = connection.owner_tenant_id;
        let mut catalogue = self.load_own(ctx, owner).await?;
        let Some(pos) = catalogue.items.iter().position(|c| c.id == id) else {
            return Ok(false);
        };
        let removed = catalogue.items.remove(pos);
        self.store(ctx, owner, &catalogue).await?;
        // Best-effort: an orphaned secret is harmless, a failed delete of the
        // catalogue entry would not be. Where `read_secret` would find it: the
        // connection's tenant, else (a token kept before that) the caller's
        // home.
        if let Ok(key) = SecretRef::new(&removed.secret_ref) {
            let home = secret_context(ctx, owner);
            let mut deleted = self
                .credstore
                .delete(&home, &key, WritePrecondition::Exists)
                .await;
            if deleted.is_err() && home.subject_tenant_id() != ctx.subject_tenant_id() {
                deleted = self
                    .credstore
                    .delete(ctx, &key, WritePrecondition::Exists)
                    .await;
            }
            if let Err(e) = deleted {
                tracing::warn!(
                    reference = %removed.secret_ref,
                    "studio-connector: connection removed but its token could not be deleted ({e})"
                );
            }
        }
        Ok(true)
    }

    /// Change a connection in place: relabel it, point it at a different
    /// installation, or rotate the credential.
    ///
    /// Whatever changed, the result is verified against the provider before
    /// anything is written — the same rule `create` follows, for the same
    /// reason: a stored credential that was never accepted is a failure
    /// discovered later, by a clone, with no obvious cause.
    ///
    /// This exists because the alternative was delete-and-recreate, which
    /// changes the connection id — and every workspace source references a
    /// connection by id, so rotating an expired PAT would silently orphan them.
    /// The id and the credstore reference are deliberately preserved.
    ///
    /// The scope is NOT changeable: it maps onto the secret's credstore sharing
    /// mode, and moving a secret between sharing classes is a transition
    /// credstore governs, not a field edit. Changing who can see a connection
    /// stays a delete-and-recreate.
    pub async fn update(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
        // Resolves a caller and a recorded subject to the person behind them,
        // for the personal-connection guard below. Borrowed rather than held on
        // the service: identity already depends on the connection catalogue for
        // its own confirmation ceremony, and owning each other is how two
        // services stop being constructible in either order.
        people: Option<&dyn PersonResolver>,
        // Whether the caller is a platform administrator, asked only when the
        // edit turns `platform_auth` on or off.
        admins: Option<&dyn OrganizationReader>,
        edit: ConnectionEdit<'_>,
    ) -> anyhow::Result<(Connection, DriverIdentity)> {
        let ConnectionEdit {
            label,
            base_url,
            token,
            options,
        } = edit;
        let existing = self.find(ctx, tenant, id).await?;
        let driver = self.driver(&existing.provider)?;

        // A personal connection is edited only by the person it belongs to.
        //
        // Not a general permission rule — the catalogue is otherwise
        // tenant-visible — but this row is now evidence: `studio-user` reads
        // `(created_by, account)` as proof that the creator controls that
        // account (ADR-0012 §2). Rotating the token re-stamps `account` below
        // while `created_by` stays put, so without this guard a tenant member
        // could point somebody else's personal connection at an account of
        // their choosing and have the verification recorded against that
        // person. Rows predating `created_by` carry an empty string and stay
        // editable as before; the identity fold skips them for the same reason.
        if existing.scope == ConnectionScope::Personal.as_str()
            && !existing.created_by.trim().is_empty()
            && !same_person(ctx, &existing.created_by, people).await?
        {
            return Err(anyhow!(
                "connection {id} is personal to another user and cannot be edited"
            ));
        }

        let label = match label {
            Some(l) => {
                let l = l.trim();
                if l.is_empty() {
                    return Err(anyhow!("label must not be empty"));
                }
                l.to_string()
            }
            None => existing.label.clone(),
        };

        // An explicitly empty base_url means "back to the provider default",
        // which is the only way to undo a typo'd self-hosted URL. Anything
        // else is checked, for the same reason it is on create — this is the
        // other way to point a stored credential at an address of one's own.
        //
        // An unchanged address is left alone rather than re-checked: a row
        // stored before the guard existed stays editable, and the change being
        // made is not the thing to refuse it over.
        let base_url = match base_url {
            Some(u) if u.trim().is_empty() => resolve_base_url(driver.as_ref(), None)?,
            Some(u) => resolve_base_url(driver.as_ref(), Some(u))?,
            None => existing.base_url.clone(),
        };

        let options = match options {
            Some(o) => driver.check_options(&base_url, &o)?,
            None => existing.options.clone(),
        };
        guard_platform_auth(ctx, admins, Some(&existing.options), &options).await?;

        // No new token: verify the change against the credential already
        // stored, so relocating an installation cannot quietly leave a
        // connection that has never been proven to work.
        address_change_needs_token(
            &direct_base_url(driver.as_ref(), &base_url, &options),
            &direct_base_url(driver.as_ref(), &existing.base_url, &existing.options),
            token,
        )?;

        let rotating = token.is_some();
        // A connection stored without a credential has no secret to rotate.
        if rotating && existing.secret_ref.is_empty() {
            return Err(anyhow!(
                "this connection was stored without a token; remove it and add it again with one"
            ));
        }
        let token = match token {
            Some(t) => {
                let t = t.trim();
                if t.is_empty() {
                    return Err(anyhow!("token must not be empty"));
                }
                driver.check_pasted_key(t)?;
                t.to_string()
            }
            None => self.auth(ctx, &existing).await?.token,
        };

        let identity = driver
            .test_with_options(
                &ConnectionAuth {
                    base_url: direct_base_url(driver.as_ref(), &base_url, &options),
                    token: token.clone(),
                },
                &options,
            )
            .await
            .context(refusal(driver.as_ref()))?;

        if rotating {
            let key = SecretRef::new(&existing.secret_ref)
                .map_err(|e| anyhow!("bad secret reference: {e}"))?;
            let scope = ConnectionScope::parse(&existing.scope)?;
            // If-Match:* overwrites whichever generation holds the reference —
            // the SDK's documented rewrite path — so the reference itself, and
            // therefore every source pointing at it, survives the rotation.
            // Rewritten where it is kept: the connection's tenant, or the
            // caller's home for a token kept there before (`read_secret`).
            let holder = match self.read_secret(ctx, &existing, &key).await? {
                Some((holder, _)) => holder,
                None => secret_context(ctx, existing.owner_tenant_id),
            };
            self.credstore
                .put(
                    &holder,
                    &key,
                    SecretValue::new(token.into_bytes()),
                    scope.sharing(),
                    WritePrecondition::Exists,
                )
                .await
                .map_err(|e| anyhow!("cannot store the new token: {e}"))?;
        }

        // The catalogue row lives in the OWNING tenant, which is not
        // necessarily the one being viewed: an inherited connection is edited
        // where it is defined.
        let owner = existing.owner_tenant_id;
        let mut catalogue = self.load_own(ctx, owner).await?;
        unique_source_id(&catalogue.items, &existing.provider, &options, Some(id))?;
        let Some(slot) = catalogue.items.iter_mut().find(|c| c.id == id) else {
            return Err(anyhow!(
                "connection {id} is inherited from tenant {owner} and cannot be edited from here"
            ));
        };
        slot.label = label;
        slot.base_url = base_url;
        slot.options = options;
        // Re-stamp the account: a rotated credential may belong to a different
        // person, and a stale name here is exactly the kind of thing nobody
        // notices until it matters.
        slot.account = identity.account.clone();
        let updated = slot.clone();
        single_create_target(&mut catalogue.items, updated.id);
        self.store(ctx, owner, &catalogue).await?;
        Ok((updated, identity))
    }

    pub async fn test(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
    ) -> anyhow::Result<(Connection, DriverIdentity)> {
        let c = self.find(ctx, tenant, id).await?;
        let driver = self.driver(&c.provider)?;
        let auth = self.auth(ctx, &c).await?;
        // With what the connection keeps beside its address: a model
        // gateway's API flavour says how it is asked.
        let identity = driver.test_with_options(&auth, &c.options).await?;
        Ok((c, identity))
    }

    /// Resolve a connection into the driver that speaks its provider and the
    /// credential to speak with.
    ///
    /// Exposed because the knowledge-graph producer ([`super::graph_sync`])
    /// needs the same two things every other provider call needs, and the
    /// pieces that assemble them — the catalogue lookup and the credstore
    /// read — are private to this module for good reason.
    #[cfg_attr(not(feature = "graph"), allow(dead_code))]
    pub async fn driver_and_auth(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
    ) -> anyhow::Result<(Arc<dyn ConnectorDriver>, ConnectionAuth, Connection)> {
        let c = self.find(ctx, tenant, id).await?;
        let driver = Arc::clone(self.driver(&c.provider)?);
        let auth = self.auth(ctx, &c).await?;
        Ok((driver, auth, c))
    }

    /// The connection a caller named, or -- when it named none -- the first
    /// `provider` connection in `tenant`'s catalogue whose token `ctx` can
    /// read, with its driver and credentials.
    ///
    /// "The first one in the catalogue" used to be the whole rule, and a
    /// personal connection first in line then broke every caller that is not
    /// its owner: a background sync runs as the service, so the owner's token
    /// is unreadable to it, and the component catalogue synced from crates.io
    /// alone -- no repositories, no roadmap -- on an organization whose only
    /// other connections came later (studio-dev, 2026-09-30). So shared
    /// connections are tried before personal ones, an unreadable one is
    /// skipped rather than fatal, and when none can be read the error says
    /// which were tried and why.
    pub async fn named_or_default(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Option<Uuid>,
        provider: &str,
    ) -> anyhow::Result<(Arc<dyn ConnectorDriver>, ConnectionAuth, Connection)> {
        if let Some(id) = id {
            return self.driver_and_auth(ctx, tenant, id).await;
        }
        let candidates = default_candidates(self.list(ctx, tenant).await?, provider);
        let mut tried = Vec::new();
        for c in candidates {
            match self.driver_and_auth(ctx, tenant, c.id).await {
                Ok(found) => return Ok(found),
                Err(e) => tried.push((c, format!("{e:#}"))),
            }
        }
        Err(anyhow!(no_default_connection(provider, &tried)))
    }

    /// The model-provider key this caller may use for `provider` (`anthropic`,
    /// `openai`) from the AI connections they reach, or `None`.
    ///
    /// Read by `studio-llm-proxy` after the caller's own profile key, so an
    /// agent or the IDE's chat runs on a key a person or an owner put there --
    /// never on one seeded from the environment. The order is the opposite of
    /// [`Self::named_or_default`]'s, on purpose: there a background job wants
    /// a key everyone can read, here a person wants their own first.
    ///
    /// 1. the caller's **personal** connection;
    /// 2. a **workspace** connection, only when the request names `workspace`
    ///    (the caller has already been shown to reach it);
    /// 3. an **organization** connection.
    ///
    /// Connections are collected from `workspace` -- or the caller's own
    /// tenant when none is named -- and its ancestors, nearest first. One
    /// whose token the caller cannot read (somebody else's personal one, a
    /// removed secret) is skipped; it never fails the lookup.
    ///
    /// 4. the **platform's** connection: an organization connection the
    ///    platform's root holds, of one of `wanted.platform_providers` (the
    ///    model gateway an installation's operator sets once, OP-2), read as
    ///    this gear rather than the caller -- an organization's member does
    ///    not reach the root's catalogue, and every organization of the
    ///    installation is meant to use it. Anything nearer overrides it.
    ///
    /// Which connections answer is the caller's to say (`wanted.accepts`, on
    /// a connection's provider and options): the proxy's `anthropic` is an
    /// Anthropic connection or a gateway speaking Anthropic's API.
    ///
    /// The key comes with the scope of the connection it was read from, so a
    /// caller can say whose money a call spent (studio-usage, issue #781),
    /// and with the connection's provider, address and options, so a caller
    /// can send it where that connection points.
    pub async fn model_key_for(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        wanted: &ModelKeyQuery<'_>,
    ) -> Option<ModelKey> {
        let from = workspace.unwrap_or_else(|| ctx.subject_tenant_id());
        let reachable = reachable_connections(self.am.as_ref(), ctx, from).await;
        let candidates = model_key_candidates(reachable, wanted.accepts, workspace.is_some());
        let near = first_readable(candidates, |c| async move {
            self.auth(ctx, &c).await.map(|auth| auth.token)
        })
        .await;
        if near.is_some() || wanted.platform_providers.is_empty() {
            return near;
        }
        let platform = platform_context().ok()?;
        let held = match self.load_own(&platform, PLATFORM_ROOT_TENANT).await {
            Ok(catalogue) => catalogue.items,
            Err(error) => {
                tracing::debug!(
                    "connectors: the platform's AI connections are not readable ({error:#})"
                );
                return None;
            }
        };
        let candidates = platform_model_key_candidates(held, wanted);
        let platform = &platform;
        first_readable(candidates, |c| async move {
            self.auth(platform, &c).await.map(|auth| auth.token)
        })
        .await
    }

    /// Every key [`Self::model_key_for`] could answer with, in the order it
    /// tries them: the caller's personal connections, the workspace's (when
    /// named), the organization's, then the platform's model gateway --
    /// whose keys carry the scope `platform`. The first is the one
    /// `model_key_for` answers; the rest are what a person may pick instead
    /// (issue #1130). A connection the caller cannot read is left out.
    pub async fn model_keys_for(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        wanted: &ModelKeyQuery<'_>,
    ) -> Vec<ModelKey> {
        let from = workspace.unwrap_or_else(|| ctx.subject_tenant_id());
        let reachable = reachable_connections(self.am.as_ref(), ctx, from).await;
        let candidates = model_key_candidates(reachable, wanted.accepts, workspace.is_some());
        let mut out = readable(
            candidates,
            |c| async move { self.auth(ctx, &c).await.map(|auth| auth.token) },
            false,
        )
        .await;
        if wanted.platform_providers.is_empty() {
            return out;
        }
        let Ok(platform) = platform_context() else {
            return out;
        };
        let held = match self.load_own(&platform, PLATFORM_ROOT_TENANT).await {
            Ok(catalogue) => catalogue.items,
            Err(error) => {
                tracing::debug!(
                    "connectors: the platform's AI connections are not readable ({error:#})"
                );
                return out;
            }
        };
        let candidates = platform_model_key_candidates(held, wanted);
        let platform = &platform;
        let held = readable(
            candidates,
            |c| async move { self.auth(platform, &c).await.map(|auth| auth.token) },
            false,
        )
        .await;
        // A connection the caller also reaches is listed once, at its nearer
        // place.
        for key in held {
            if !out.iter().any(|k| k.connection_id == key.connection_id) {
                out.push(ModelKey {
                    scope: PLATFORM_SCOPE.to_owned(),
                    ..key
                });
            }
        }
        out
    }

    pub async fn repositories(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteRepo>> {
        let c = self.find(ctx, tenant, id).await?;
        let driver = self.driver(&c.provider)?;
        let auth = self.auth(ctx, &c).await?;
        driver.list_repositories(&auth, search, limit).await
    }

    /// Publish one file into a repository through a connection: commit it, and
    /// — when asked — cut the branch first and open a pull request after.
    ///
    /// The connection's own credential does all of it, so what a caller may
    /// publish is exactly what that token may push. The ordering lives here
    /// rather than in a driver because none of it is provider-specific: every
    /// host needs a base resolved, a branch that exists, a commit, then a
    /// request. What differs is only the four calls underneath.
    pub async fn publish_file(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
        write: FileWrite<'_>,
    ) -> anyhow::Result<PublishOutcome> {
        let c = self.find(ctx, tenant, id).await?;
        let driver = self.driver(&c.provider)?;
        let auth = self.auth(ctx, &c).await?;
        publish_through(driver.as_ref(), &auth, write).await
    }

    /// How a project's source shares edits, and what the IDE needs to do it:
    /// the mode, the branch a pull request targets, whether the provider can
    /// open one, and — given the person's `head` branch in pull-request mode —
    /// the request already open from it.
    ///
    /// `source` is the source's checkout directory, the name the IDE knows the
    /// repository by. The project config is read as the caller, so a person who
    /// may not read the project learns nothing, not even that the source is
    /// there. A source whose connection the caller cannot use still answers
    /// with its mode; it only says that no request can be opened.
    pub async fn source_sharing(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        source: &str,
        head: Option<&str>,
    ) -> Result<SourceSharing, SourceRefusal> {
        let src = self.project_source(ctx, project, source).await?;
        let connection = match self.source_connection(ctx, project, &src).await {
            Ok(found) => Some(found),
            Err(error) => {
                tracing::debug!(
                    %project,
                    source = %src.dir,
                    error = %format!("{error:#}"),
                    "source sharing without its connection"
                );
                None
            }
        };
        Ok(sharing_through(
            connection
                .as_ref()
                .map(|(driver, auth)| (driver.as_ref(), auth)),
            src,
            head,
        )
        .await)
    }

    /// Open a pull request from `head` into the source's branch with the
    /// source's connection — or reuse the one already open between them.
    ///
    /// The IDE has pushed `head` already; it has no provider token of its own,
    /// so this is the step it cannot take. The source's share mode is not
    /// checked: the mode decides what the IDE offers, not what a member may ask.
    pub async fn open_source_pull_request(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        source: &str,
        request: SourcePullRequest<'_>,
    ) -> Result<OpenedPullRequest, SourceRefusal> {
        let src = self.project_source(ctx, project, source).await?;
        let (driver, auth) = self
            .source_connection(ctx, project, &src)
            .await
            .map_err(SourceRefusal::Unavailable)?;
        open_source_through(driver.as_ref(), &auth, &src, request)
            .await
            .map_err(SourceRefusal::Unavailable)
    }

    /// The project's source named by its checkout directory.
    pub(super) async fn project_source(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        source: &str,
    ) -> Result<ProjectSource, SourceRefusal> {
        let sources = project_sources::read(self.am.as_ref(), ctx, project)
            .await
            .ok_or_else(|| {
                SourceRefusal::NotFound(format!("project {project} has no readable configuration"))
            })?;
        sources
            .into_iter()
            .find(|s| s.dir == source)
            .ok_or_else(|| {
                SourceRefusal::NotFound(format!("project {project} has no source named {source}"))
            })
    }

    /// The driver and credentials of a source's connection, found from the
    /// project.
    pub(super) async fn source_connection(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        source: &ProjectSource,
    ) -> anyhow::Result<(Arc<dyn ConnectorDriver>, ConnectionAuth)> {
        let id = source.connection_id.ok_or_else(|| {
            anyhow!(
                "the source {} names no connection, so its provider cannot be asked anything",
                source.dir
            )
        })?;
        let c = self.find(ctx, project, id).await?;
        let driver = Arc::clone(self.driver(&c.provider)?);
        let auth = self.auth(ctx, &c).await?;
        Ok((driver, auth))
    }

    /// What the caller must know about a connection before queuing a delivery
    /// against it: whether it can deliver at all, whether a target is needed,
    /// and whose credential it is.
    ///
    /// Resolved with the *caller's* context on purpose. A queued delivery is
    /// later performed by a background worker under the gear's own identity, so
    /// the moment to find out that a connection is unusable is while there is
    /// still a request to answer with a 400 — not three retries later in a dead
    /// letter, where nobody is looking.
    pub async fn delivery_preflight(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
    ) -> anyhow::Result<DeliveryPreflight> {
        let c = self.find(ctx, tenant, id).await?;
        let driver = self.driver(&c.provider)?;
        if driver.category() != ConnectorCategory::Notification {
            return Err(anyhow!(
                "connection '{}' is a {} connection — it delivers no messages",
                c.label,
                driver.display_name()
            ));
        }
        Ok(DeliveryPreflight {
            label: c.label.clone(),
            scope: c.scope.clone(),
            fixed_target: driver.fixed_target(),
        })
    }

    /// Channels a notification connection can post to.
    ///
    /// Empty for a webhook connection is not what happens: the driver refuses,
    /// and the REST layer says why rather than showing an empty picker that
    /// looks like a permissions problem.
    pub async fn notification_targets(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<NotifyTarget>> {
        let c = self.find(ctx, tenant, id).await?;
        let driver = self.driver(&c.provider)?;
        let auth = self.auth(ctx, &c).await?;
        driver.list_targets(&auth, search, limit).await
    }

    /// Deliver one message through a connection.
    ///
    /// The connection is the unit of authorization: reaching it means the
    /// caller could read its catalogue row and its secret, which is what
    /// credstore's sharing mode already governs. Nothing further is checked
    /// here — a member of a workspace may post through that workspace's
    /// connections, and a personal one stays readable only by its owner.
    ///
    /// A message is not retried. A chat platform that refuses one is refusing
    /// for a reason the caller should see (a channel the bot is not in, a
    /// revoked webhook, a rate limit), and a queue that hides that behind
    /// eventual delivery is a different feature — one with durable state,
    /// which this gear does not have.
    pub async fn send_message(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        id: Uuid,
        target: Option<&str>,
        message: &NotifyMessage,
    ) -> anyhow::Result<(Connection, SentMessage)> {
        let c = self.find(ctx, tenant, id).await?;
        let driver = self.driver(&c.provider)?;
        let auth = self.auth(ctx, &c).await?;
        let sent = driver.send_message(&auth, target, message).await?;
        Ok((c, sent))
    }
}

/// The account-management client this gear reads its catalogue through:
/// account-management wrapped so the catalogue comes from wherever
/// `storage.metadata` keeps it (ADR-0066 §8a). Set once at `init`.
///
/// The free lookups below ([`connection_by_id`], [`own_connection`], …) are
/// called by other gears with *their* client, which is the raw one. Once a
/// tenant's catalogue has moved into the domain model, the raw client finds
/// no row, every connection lookup answers "none", and a private source is
/// then cloned and synced without its token — silently, because nothing asks
/// for a token it does not know about (#1067). So the catalogue is always
/// read through this gear's own client; the caller's is the fallback before
/// `init` (tests, tools). Only the free lookups pick it, through
/// [`catalogue_client`]: the service already holds it, and tests bring their
/// own.
static CATALOGUE_READER: std::sync::OnceLock<Arc<dyn AccountManagementClient>> =
    std::sync::OnceLock::new();

/// Record the client the catalogue is read through (see [`CATALOGUE_READER`]).
pub(super) fn keep_catalogue_reader(am: Arc<dyn AccountManagementClient>) {
    let _ = CATALOGUE_READER.set(am);
}

fn kept_reader() -> Option<&'static dyn AccountManagementClient> {
    CATALOGUE_READER.get().map(|am| am.as_ref())
}

/// The client a free lookup reads the catalogue through: `kept` (this gear's
/// own, see [`CATALOGUE_READER`]) when there is one, else the caller's. The
/// kept one passes `get_tenant` through unchanged, so the walk up the tree
/// asks it too.
fn catalogue_client<'a>(
    kept: Option<&'a dyn AccountManagementClient>,
    caller: &'a dyn AccountManagementClient,
) -> &'a dyn AccountManagementClient {
    kept.unwrap_or(caller)
}

/// The connection catalogue visible from `tenant`: its own row, or the
/// nearest ancestor's when it has none.
async fn load_catalogue(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> anyhow::Result<Catalogue> {
    let entry = am
        .resolve_metadata(ctx, tenant, GtsTypeId::new(CONNECTIONS_METADATA_TYPE))
        .await
        .map_err(|e| catalogue_error(e, "cannot read the connection catalogue"))?;
    match entry {
        Some(e) => Ok(serde_json::from_value(e.value).unwrap_or_default()),
        None => Ok(Catalogue::default()),
    }
}

/// A catalogue read or write that failed, with what account-management (or
/// the model behind it) said kept as the source, so a route can answer a
/// tenant the caller does not reach as not found and a refusal as forbidden
/// ([`catalogue_refusal`]) rather than as a server error. Reads as before:
/// `what: <the error>`.
pub(super) fn catalogue_error(
    e: toolkit_canonical_errors::CanonicalError,
    what: &'static str,
) -> anyhow::Error {
    anyhow::Error::new(e).context(what)
}

/// The refusal behind a catalogue error, when it is one: not found (a tenant
/// the caller does not reach) or permission denied.
pub(super) fn catalogue_refusal(
    e: &anyhow::Error,
) -> Option<&toolkit_canonical_errors::CanonicalError> {
    use toolkit_canonical_errors::CanonicalError;
    e.chain()
        .filter_map(|c| c.downcast_ref::<CanonicalError>())
        .find(|c| {
            matches!(
                c,
                CanonicalError::NotFound { .. } | CanonicalError::PermissionDenied { .. }
            )
        })
}

/// The first connection `wanted` accepts, from `from` or one of its
/// ancestors, with the tenant whose catalogue lists it.
async fn nearest_in(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    from: Uuid,
    wanted: impl Fn(&Connection) -> bool,
) -> Option<(Uuid, Connection)> {
    let mut tenant = Some(from);
    // Project → workspace → organization; nothing Studio keeps is deeper.
    for _ in 0..3 {
        let current = tenant?;
        if let Ok(catalogue) = load_catalogue(am, ctx, current).await
            && let Some(found) = catalogue.items.into_iter().find(|c| wanted(c))
        {
            return Some((current, found));
        }
        tenant = am
            .get_tenant(ctx, current)
            .await
            .ok()
            .and_then(|t| t.parent_id)
            .map(|p| p.0);
    }
    None
}

/// Every connection `from` and its ancestors list, nearest tenant first, each
/// once. [`ConnectorService::list`] stops at the nearest tenant with a
/// catalogue of its own; a key lookup has to see past a workspace's catalogue
/// to its organization's.
async fn reachable_connections(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    from: Uuid,
) -> Vec<Connection> {
    flatten_reachable(
        reachable_catalogues(am, ctx, from)
            .await
            .into_iter()
            .flatten()
            .map(|c| c.items),
    )
}

/// The catalogue each of `from`, its parent and its grandparent sees
/// ([`load_catalogue`] at each), nearest first: project → workspace →
/// organization, nothing Studio keeps is deeper. A tenant whose parent cannot
/// be read ends the walk; a level that cannot be read is its error, in place.
///
/// Concurrent (#1077): a level's catalogue is asked for as soon as its tenant
/// is known, while the walk asks for the next parent. A project costs two
/// parent lookups and three catalogue reads, at most three in flight, where
/// it used to cost one after another -- and the grandparent's own parent,
/// which nothing reads, is no longer asked for.
async fn reachable_catalogues(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    from: Uuid,
) -> Vec<anyhow::Result<Catalogue>> {
    let parent_of = |tenant: Uuid| async move {
        am.get_tenant(ctx, tenant)
            .await
            .ok()
            .and_then(|t| t.parent_id)
            .map(|p| p.0)
    };
    let above = async {
        let Some(parent) = parent_of(from).await else {
            return Vec::new();
        };
        let (at_parent, grandparent) =
            futures_util::join!(load_catalogue(am, ctx, parent), parent_of(parent));
        let mut out = vec![at_parent];
        if let Some(grandparent) = grandparent {
            out.push(load_catalogue(am, ctx, grandparent).await);
        }
        out
    };
    let (at_from, above) = futures_util::join!(load_catalogue(am, ctx, from), above);
    std::iter::once(at_from).chain(above).collect()
}

/// The connections of `catalogues`, in order, each once.
fn flatten_reachable(catalogues: impl IntoIterator<Item = Vec<Connection>>) -> Vec<Connection> {
    let mut out: Vec<Connection> = Vec::new();
    for c in catalogues.into_iter().flatten() {
        if !out.iter().any(|seen| seen.id == c.id) {
            out.push(c);
        }
    }
    out
}

/// The list [`ConnectorService::list_with_ancestors`] answers: `own` first (the
/// nearest catalogue's, as [`ConnectorService::list`] reads it), then every
/// other reachable connection not already in it, leaving out what the
/// platform root holds unless `tenant` is the root.
fn merge_reachable(
    tenant: Uuid,
    own: Vec<Connection>,
    reachable: Vec<Connection>,
) -> Vec<Connection> {
    use super::ownership::PLATFORM_ROOT_TENANT;
    let allowed = |c: &Connection| {
        tenant == PLATFORM_ROOT_TENANT || c.owner_tenant_id != PLATFORM_ROOT_TENANT
    };
    let mut out: Vec<Connection> = own.into_iter().filter(|c| allowed(c)).collect();
    for c in reachable {
        if allowed(&c) && !out.iter().any(|seen| seen.id == c.id) {
            out.push(c);
        }
    }
    out
}

/// The `provider` connections a model key may come from, in the order to try
/// them: personal, then workspace (only when the request named a workspace),
/// then organization -- nearest tenant first within each.
fn model_key_candidates(
    connections: Vec<Connection>,
    accepts: &ModelKeyAccepts<'_>,
    workspace_named: bool,
) -> Vec<Connection> {
    let of = |wanted: ConnectionScope| {
        connections
            .iter()
            .filter(|c| accepts(&c.provider, &c.options))
            .filter(move |c| ConnectionScope::parse(&c.scope).ok() == Some(wanted))
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut out = of(ConnectionScope::Personal);
    if workspace_named {
        out.extend(of(ConnectionScope::Workspace));
    }
    out.extend(of(ConnectionScope::Organization));
    out
}

/// The platform's AI connections a model key may come from when nothing
/// nearer answers: organization connections of one of
/// `wanted.platform_providers` that `wanted.accepts`, oldest first.
fn platform_model_key_candidates(
    held: Vec<Connection>,
    wanted: &ModelKeyQuery<'_>,
) -> Vec<Connection> {
    let mut out: Vec<Connection> = held
        .into_iter()
        .filter(|c| wanted.platform_providers.contains(&c.provider.as_str()))
        .filter(|c| (wanted.accepts)(&c.provider, &c.options))
        .filter(|c| ConnectionScope::parse(&c.scope).ok() == Some(ConnectionScope::Organization))
        .collect();
    out.sort_by_key(|c| c.created_at_epoch_secs);
    out
}

/// The scope [`ConnectorService::model_keys_for`] gives a key read from the
/// platform's own model gateway.
pub const PLATFORM_SCOPE: &str = "platform";

/// studio-connector as the subject of its own reads of the platform's tier.
const PLATFORM_READER_SUBJECT: Uuid = Uuid::from_u128(0x5714_d10c_0000_4000_8000_0000_0000_c0de);

/// The subject the platform's AI connections are read as: this gear's own,
/// in the platform's root, where they are held.
fn platform_context() -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(PLATFORM_READER_SUBJECT)
        .subject_type("service")
        .subject_tenant_id(PLATFORM_ROOT_TENANT)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("connectors: cannot build the platform reader's context: {e}"))
}

/// This gear acting in `tenant` as itself: for the Git space's
/// provisioning (`super::git_space`), which writes an organization's
/// connection after a platform administrator's decision, not as whoever made it.
pub(crate) fn gear_context(tenant: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(PLATFORM_READER_SUBJECT)
        .subject_type("service")
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("connectors: cannot build this gear's context: {e}"))
}

/// What the Git space (`super::git_space`) needs of the catalogue, every call
/// made as this gear: the caller's right to it was checked before.
impl ConnectorService {
    /// A connection the platform's root holds, with its credentials; `None`
    /// when the root holds no connection by that id.
    pub(crate) async fn platform_connection(
        &self,
        id: Uuid,
    ) -> anyhow::Result<Option<(Connection, ConnectionAuth)>> {
        let ctx = platform_context()?;
        let Some(c) = self
            .load_own(&ctx, PLATFORM_ROOT_TENANT)
            .await?
            .items
            .into_iter()
            .find(|c| c.id == id)
        else {
            return Ok(None);
        };
        let auth = self.auth(&ctx, &c).await?;
        Ok(Some((c, auth)))
    }

    /// The connections the platform's root holds itself.
    /// The gear repositories the platform's root holds, read as the
    /// platform ([`Self::gear_repositories`] in the root): the corpus a
    /// kit's engine starts every catalogue from
    /// (`studio_kit_ports::repositories::Repositories::platform_gear_repositories`).
    pub(crate) async fn platform_gear_repositories(
        &self,
    ) -> anyhow::Result<Vec<GearRepositorySource>> {
        self.gear_repositories(&platform_context()?, PLATFORM_ROOT_TENANT)
            .await
    }

    /// One of the platform's gear repositories, `connection_id`'s, opened as
    /// the platform to contribute to it
    /// (`Repositories::open_platform_gear_repository`): that repository and
    /// no other. Whether the caller may contribute is the core's check's
    /// (`TenantReach::contribute_to_platform`), made before.
    pub(crate) async fn open_platform_gear_repository(
        &self,
        connection_id: Uuid,
    ) -> anyhow::Result<super::repository::Repository> {
        let source = self
            .platform_gear_repositories()
            .await?
            .into_iter()
            .find(|r| r.connection_id == connection_id)
            .ok_or_else(|| {
                anyhow!("connection {connection_id} is none of the platform's gear repositories")
            })?;
        super::repository::Repository::open(
            self,
            &platform_context()?,
            PLATFORM_ROOT_TENANT,
            Some(connection_id),
            super::gear_repository::PROVIDER,
            &source.repo,
            None,
        )
        .await
    }

    pub(crate) async fn platform_connections(&self) -> anyhow::Result<Vec<Connection>> {
        Ok(self
            .load_own(&platform_context()?, PLATFORM_ROOT_TENANT)
            .await?
            .items)
    }

    /// Add or replace the platform connection `id` (the deployment's seed): the
    /// credential is verified, kept in credstore under the connection's own
    /// reference, and the row written to the root's catalogue. The address
    /// passes `url_guard` as a typed one does.
    pub(crate) async fn upsert_platform_connection(
        &self,
        id: Uuid,
        provider: &str,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Connection> {
        let ctx = platform_context()?;
        let driver = self.driver(provider)?;
        let base_url = resolve_base_url(driver.as_ref(), Some(base_url))?;
        let identity = driver
            .test(&ConnectionAuth {
                base_url: base_url.clone(),
                token: token.to_owned(),
            })
            .await
            .context(refusal(driver.as_ref()))?;
        let secret_ref = format!("studio-connection-{id}");
        self.keep_secret(&ctx, &secret_ref, token, SharingMode::Tenant)
            .await?;
        let mut catalogue = self.load_own(&ctx, PLATFORM_ROOT_TENANT).await?;
        let connection = Connection {
            id,
            owner_tenant_id: PLATFORM_ROOT_TENANT,
            provider: provider.to_owned(),
            label: label.to_owned(),
            account: identity.account,
            base_url,
            secret_ref,
            scope: ConnectionScope::Workspace.as_str().to_owned(),
            created_by: ctx.subject_id().to_string(),
            created_at_epoch_secs: now_secs(),
            options: BTreeMap::new(),
        };
        match catalogue.items.iter_mut().find(|c| c.id == id) {
            Some(row) => *row = connection.clone(),
            None => catalogue.items.push(connection.clone()),
        }
        self.store(&ctx, PLATFORM_ROOT_TENANT, &catalogue).await?;
        Ok(connection)
    }

    /// Keep `value` in credstore under `reference`, held by the context's
    /// tenant: created, or overwritten when it is there already.
    pub(crate) async fn keep_secret(
        &self,
        ctx: &SecurityContext,
        reference: &str,
        value: &str,
        sharing: SharingMode,
    ) -> anyhow::Result<()> {
        let key = SecretRef::new(reference).map_err(|e| anyhow!("bad secret reference: {e}"))?;
        let present = self
            .credstore
            .get(ctx, &key)
            .await
            .map_err(|e| anyhow!("credstore: {e}"))?
            .is_some();
        let secret = SecretValue::new(value.as_bytes().to_vec());
        if present {
            self.credstore
                .put(ctx, &key, secret, sharing, WritePrecondition::Exists)
                .await
                .map_err(|e| anyhow!("cannot keep the secret: {e}"))?;
        } else {
            self.credstore
                .create(ctx, &key, secret, sharing)
                .await
                .map_err(|e| anyhow!("cannot keep the secret: {e}"))?;
        }
        Ok(())
    }

    /// A secret the platform's root keeps, read as this gear; `None` when absent.
    pub(crate) async fn platform_secret(&self, reference: &str) -> anyhow::Result<Option<String>> {
        let key = SecretRef::new(reference).map_err(|e| anyhow!("bad secret reference: {e}"))?;
        let Some(secret) = self
            .credstore
            .get(&platform_context()?, &key)
            .await
            .map_err(|e| anyhow!("credstore: {e}"))?
        else {
            return Ok(None);
        };
        Ok(Some(
            String::from_utf8(secret.value.as_bytes().to_vec())
                .context("stored secret is not valid UTF-8")?,
        ))
    }

    /// Keep a secret of the platform's root, as this gear.
    pub(crate) async fn keep_platform_secret(
        &self,
        reference: &str,
        value: &str,
    ) -> anyhow::Result<()> {
        self.keep_secret(&platform_context()?, reference, value, SharingMode::Tenant)
            .await
    }

    /// Remove a secret of the platform's root, as this gear; done when none
    /// is kept.
    pub(crate) async fn forget_platform_secret(&self, reference: &str) -> anyhow::Result<()> {
        let key = SecretRef::new(reference).map_err(|e| anyhow!("bad secret reference: {e}"))?;
        let ctx = platform_context()?;
        let present = self
            .credstore
            .get(&ctx, &key)
            .await
            .map_err(|e| anyhow!("credstore: {e}"))?
            .is_some();
        if present {
            self.credstore
                .delete(&ctx, &key, WritePrecondition::Exists)
                .await
                .map_err(|e| anyhow!("cannot remove the secret: {e}"))?;
        }
        Ok(())
    }

    /// The connections `org` holds itself, read as this gear.
    pub(crate) async fn own_connections_of(&self, org: Uuid) -> anyhow::Result<Vec<Connection>> {
        Ok(self.load_own(&gear_context(org)?, org).await?.items)
    }

    /// Add an organization-level connection to `org`, as this gear: the
    /// credential verified and kept in credstore like any connection's.
    pub(crate) async fn create_for_organization(
        &self,
        org: Uuid,
        provider: &str,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Connection> {
        let (connection, _) = self
            .create(
                &gear_context(org)?,
                None,
                NewConnection {
                    owner_tenant: org,
                    provider,
                    label,
                    base_url: Some(base_url),
                    token,
                    scope: ConnectionScope::Organization.as_str(),
                    options: BTreeMap::new(),
                },
            )
            .await?;
        Ok(connection)
    }

    /// The account-management client this gear reads through.
    pub(crate) fn account_management(&self) -> &Arc<dyn AccountManagementClient> {
        &self.am
    }
}

/// Which AI connections a model key may come from, and the key read from
/// one: the connector-driver port's (`studio_kit_ports::connectors`).
pub use studio_kit_ports::connectors::{ModelKey, ModelKeyAccepts, ModelKeyQuery};

/// The model-provider keys of the connector-driver port, answered by this
/// service: what a kit's gear reads a member's key through.
#[async_trait::async_trait]
impl studio_kit_ports::connectors::ModelKeys for ConnectorService {
    async fn model_key_for(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        wanted: &ModelKeyQuery<'_>,
    ) -> Option<ModelKey> {
        ConnectorService::model_key_for(self, ctx, workspace, wanted).await
    }

    async fn model_keys_for(
        &self,
        ctx: &SecurityContext,
        workspace: Option<Uuid>,
        wanted: &ModelKeyQuery<'_>,
    ) -> Vec<ModelKey> {
        ConnectorService::model_keys_for(self, ctx, workspace, wanted).await
    }
}

/// The first candidate whose token `read` returns, non-blank. A candidate
/// that cannot be read is skipped, not fatal.
async fn first_readable<F, Fut>(candidates: Vec<Connection>, read: F) -> Option<ModelKey>
where
    F: Fn(Connection) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<String>>,
{
    readable(candidates, read, true).await.into_iter().next()
}

/// Every candidate whose token `read` returns, non-blank, in order -- only
/// the first when `first_only`. A candidate that cannot be read is skipped,
/// not fatal.
async fn readable<F, Fut>(candidates: Vec<Connection>, read: F, first_only: bool) -> Vec<ModelKey>
where
    F: Fn(Connection) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<String>>,
{
    let mut out = Vec::new();
    for c in candidates {
        let (label, scope, connection_id) = (c.label.clone(), c.scope.clone(), c.id);
        let (provider, base_url, options) =
            (c.provider.clone(), c.base_url.clone(), c.options.clone());
        match read(c).await {
            Ok(token) if !token.trim().is_empty() => {
                out.push(ModelKey {
                    token: token.trim().to_owned(),
                    scope,
                    connection_id,
                    label: label.clone(),
                    provider,
                    base_url,
                    options,
                });
                if first_only {
                    break;
                }
            }
            Ok(_) => {}
            Err(error) => tracing::debug!(
                connection = %label,
                scope = %scope,
                "connectors: an AI connection's key is not readable by this caller ({error:#})"
            ),
        }
    }
    out
}

/// Connection `id` as seen from `from`, looked up the way
/// [`ConnectorService::nearest_by_id`] looks — for a reader that needs a
/// connection's record (its `secret_ref`, its scope) and none of its drivers.
pub async fn connection_by_id(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    from: Uuid,
    id: Uuid,
) -> Option<(Uuid, Connection)> {
    connection_by_id_via(kept_reader(), am, ctx, from, id).await
}

/// [`connection_by_id`] with the kept reader passed in, so a test can give
/// one without touching the process-wide [`CATALOGUE_READER`].
async fn connection_by_id_via(
    kept: Option<&dyn AccountManagementClient>,
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    from: Uuid,
    id: Uuid,
) -> Option<(Uuid, Connection)> {
    nearest_in(catalogue_client(kept, am), ctx, from, |c| c.id == id).await
}

/// The caller's own `provider` connection: a personal one they created,
/// looked for from each of `from` (nearest tenant first, then its ancestors),
/// the most recent if they have several. For a provider signed in to per
/// person (Constructor Research, ADR-0049 §1), whose credential nobody else
/// may read.
pub async fn own_connection(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    from: &[Uuid],
    provider: &str,
) -> Option<(Uuid, Connection)> {
    let am = catalogue_client(kept_reader(), am);
    let me = ctx.subject_id().to_string();
    for &start in from {
        // Tenant by tenant: the newest in the nearest tenant that has one,
        // so a newer sign-in kept higher up never overrides a nearer one.
        // Project → workspace → organization, as `reachable_connections`.
        let mut tenant = Some(start);
        for _ in 0..3 {
            let Some(current) = tenant else { break };
            let newest = load_catalogue(am, ctx, current)
                .await
                .ok()
                .and_then(|catalogue| {
                    catalogue
                        .items
                        .into_iter()
                        .filter(|c| {
                            c.provider == provider && c.scope == "personal" && c.created_by == me
                        })
                        .max_by_key(|c| c.created_at_epoch_secs)
                });
            if let Some(c) = newest {
                let holder = holder_of_row(&c, current);
                return Some((holder, c));
            }
            tenant = am
                .get_tenant(ctx, current)
                .await
                .ok()
                .and_then(|t| t.parent_id)
                .map(|p| p.0);
        }
    }
    None
}

/// The tenant whose catalogue row holds `c`, found from `located` (the
/// tenant whose -- possibly inherited -- catalogue listed it): its
/// `owner_tenant_id`, or `located` for a row without one.
pub fn holder_of_row(c: &Connection, located: Uuid) -> Uuid {
    if c.owner_tenant_id.is_nil() {
        located
    } else {
        c.owner_tenant_id
    }
}

#[async_trait::async_trait]
impl super::ownership::Ownership for ConnectorService {
    async fn ensure_owned(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Result<(), NotOwned> {
        ConnectorService::ensure_owned(self, ctx, scope, tenant, connection_id, provider).await
    }
}

/// The tenant tree as `ctx` reads it from account-management.
struct TreeIn<'a>(&'a dyn AccountManagementClient, &'a SecurityContext);

#[async_trait::async_trait]
impl Tree for TreeIn<'_> {
    async fn parent_of(&self, tenant: Uuid) -> Option<Option<Uuid>> {
        self.0
            .get_tenant(self.1, tenant)
            .await
            .ok()
            .map(|t| t.parent_id.map(|p| p.0))
    }
}

/// [`super::ownership`] over the real tree: a use, for `scope`, starting
/// from `tenant` through a connection `holder` holds, is refused unless both
/// are within the organization `scope` is in -- `scope`'s organization, or
/// `scope` itself when it has none (the root, for itself). `holder: None`
/// (the connection was not found) checks `tenant` alone.
pub async fn check_owned(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    scope: Uuid,
    tenant: Uuid,
    holder: Option<Uuid>,
) -> Result<(), NotOwned> {
    let organization = crate::organizations::sdk::organization_of(am, ctx, scope)
        .await
        .unwrap_or(scope);
    let tree = TreeIn(am, ctx);
    for held in [Some(tenant), holder].into_iter().flatten() {
        if !within(organization, held, &tree).await {
            return Err(NotOwned {
                holder: held,
                organization,
            });
        }
    }
    Ok(())
}

/// What a caller wants published, and how.
pub struct FileWrite<'a> {
    /// Namespaced repository path, e.g. `acme/specs`.
    pub repo: &'a str,
    /// Branch to commit on. `None` commits to the repository's default branch.
    pub branch: Option<&'a str>,
    /// Where `branch` is cut from when it does not exist yet, and what a pull
    /// request targets. `None` means the repository's default branch.
    pub base: Option<&'a str>,
    pub path: &'a str,
    pub content: &'a str,
    pub message: &'a str,
    /// When set, open (or reuse) a pull request from `branch` into the base.
    pub pull_request: Option<PullRequestIntent<'a>>,
}

pub struct PullRequestIntent<'a> {
    pub title: &'a str,
    pub body: Option<&'a str>,
}

#[derive(Debug)]
pub struct PublishOutcome {
    pub file: WrittenFile,
    /// True when this call created the working branch. False both when the
    /// branch already existed and when none was named.
    pub branch_created: bool,
    pub pull_request: Option<OpenedPullRequest>,
}

/// The publish sequence, over a driver rather than a connection — so it can be
/// read, and tested, without a catalogue or a credstore behind it.
async fn publish_through(
    driver: &dyn ConnectorDriver,
    auth: &ConnectionAuth,
    write: FileWrite<'_>,
) -> anyhow::Result<PublishOutcome> {
    let repo = write.repo.trim();
    if repo.is_empty() {
        anyhow::bail!("a repository is required");
    }
    if write.pull_request.is_some() && write.branch.is_none() {
        anyhow::bail!(
            "a pull request needs a branch to open from — name one, or publish without a request"
        );
    }

    // The base is one more round-trip, so it is resolved only where it is
    // actually needed: cutting a missing branch, or targeting a request.
    let mut base_name: Option<String> = write
        .base
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty());

    let mut branch_created = false;
    if let Some(branch) = write.branch
        && driver.branch_head(auth, repo, branch).await?.is_none()
    {
        let base = match &base_name {
            Some(b) => b.clone(),
            None => {
                let resolved = driver.default_branch(auth, repo).await?;
                base_name = Some(resolved.clone());
                resolved
            }
        };
        let base_head = driver
            .branch_head(auth, repo, &base)
            .await?
            .ok_or_else(|| anyhow::anyhow!("base branch {base} does not exist in {repo}"))?;
        driver.create_branch(auth, repo, branch, &base_head).await?;
        branch_created = true;
    }

    let file = driver
        .put_file(
            auth,
            repo,
            write.branch,
            write.path,
            write.content,
            write.message,
        )
        .await?;

    let pull_request = match (write.pull_request, write.branch) {
        (Some(intent), Some(branch)) => {
            let base = match &base_name {
                Some(b) => b.clone(),
                None => driver.default_branch(auth, repo).await?,
            };
            if branch == base {
                anyhow::bail!(
                    "a pull request needs a branch other than {base} — the commit is already on it"
                );
            }
            Some(
                driver
                    .open_pull_request(auth, repo, branch, &base, intent.title, intent.body)
                    .await?,
            )
        }
        _ => None,
    };

    Ok(PublishOutcome {
        file,
        branch_created,
        pull_request,
    })
}

/// Why a call about one of a project's sources was not answered.
#[derive(Debug)]
pub enum SourceRefusal {
    /// The project's config is not readable by the caller, or it has no such
    /// source. The two are not told apart, as account-management does not.
    NotFound(String),
    /// The source is there but cannot do what was asked: it names no usable
    /// connection, its provider cannot open pull requests, or the provider
    /// refused.
    Unavailable(anyhow::Error),
}

/// What [`ConnectorService::source_sharing`] answers.
#[derive(Debug)]
pub struct SourceSharing {
    /// The source's checkout directory.
    pub source: String,
    pub share_mode: ShareMode,
    /// The branch shared edits land on, and what a pull request targets: the
    /// source's branch, else the repository's default. `None` when neither is
    /// known — no branch configured and the provider could not be asked.
    pub base: Option<String>,
    /// Whether a pull request can be opened through the source's connection.
    pub pull_requests: bool,
    /// The request open from the asked-for head into `base`, in pull-request
    /// mode.
    pub open_pull_request: Option<OpenedPullRequest>,
}

/// A pull request to open for a project's source.
pub struct SourcePullRequest<'a> {
    /// The branch the IDE pushed.
    pub head: &'a str,
    /// What to merge into; the source's branch, else the repository default.
    pub base: Option<&'a str>,
    pub title: &'a str,
    pub body: Option<&'a str>,
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// The sharing answer over a driver, or over none when the source's
/// connection cannot be used. A provider failure here is not fatal: the mode
/// is still worth knowing, and what could not be learned is left unset.
async fn sharing_through(
    connection: Option<(&dyn ConnectorDriver, &ConnectionAuth)>,
    source: ProjectSource,
    head: Option<&str>,
) -> SourceSharing {
    let repo = source.full_path.trim();
    let pull_requests = connection.is_some_and(|(driver, _)| driver.supports_pull_requests());
    let mut base = source.branch.clone();
    if base.is_none()
        && !repo.is_empty()
        && let Some((driver, auth)) = connection
    {
        match driver.default_branch(auth, repo).await {
            Ok(branch) => base = Some(branch),
            Err(error) => tracing::debug!(
                repo,
                error = %format!("{error:#}"),
                "no default branch for source sharing"
            ),
        }
    }

    let mut open_pull_request = None;
    if source.share_mode == ShareMode::PullRequest
        && pull_requests
        && !repo.is_empty()
        && let (Some(head), Some(base), Some((driver, auth))) =
            (non_empty(head), base.as_deref(), connection)
        && head != base
    {
        match driver.find_open_pull_request(auth, repo, head, base).await {
            Ok(found) => open_pull_request = found,
            Err(error) => tracing::debug!(
                repo,
                head,
                error = %format!("{error:#}"),
                "cannot look up an open pull request for source sharing"
            ),
        }
    }

    SourceSharing {
        source: source.dir,
        share_mode: source.share_mode,
        base,
        pull_requests,
        open_pull_request,
    }
}

/// Opening a source's pull request, over a driver.
async fn open_source_through(
    driver: &dyn ConnectorDriver,
    auth: &ConnectionAuth,
    source: &ProjectSource,
    request: SourcePullRequest<'_>,
) -> anyhow::Result<OpenedPullRequest> {
    if !driver.supports_pull_requests() {
        anyhow::bail!(
            "{} cannot open pull requests through this connection",
            driver.display_name()
        );
    }
    let repo = source.full_path.trim();
    if repo.is_empty() {
        anyhow::bail!("the source {} names no repository", source.dir);
    }
    let head = non_empty(Some(request.head))
        .ok_or_else(|| anyhow!("a pull request needs the branch it is opened from"))?;
    let title =
        non_empty(Some(request.title)).ok_or_else(|| anyhow!("a pull request needs a title"))?;
    let base = match non_empty(request.base).or(source.branch.as_deref()) {
        Some(base) => base.to_string(),
        None => driver.default_branch(auth, repo).await?,
    };
    if head == base {
        anyhow::bail!("a pull request needs a branch other than {base} to open from");
    }
    driver
        .open_pull_request(auth, repo, head, &base, title, non_empty(request.body))
        .await
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// The `provider` connections a caller that named none may fall back to, in
/// the order to try them: shared (organization, workspace) before personal,
/// catalogue order otherwise. A personal connection stays in the list -- its
/// owner, calling in person, may use it -- but last.
fn default_candidates(connections: Vec<Connection>, provider: &str) -> Vec<Connection> {
    let mut out: Vec<Connection> = connections
        .into_iter()
        .filter(|c| c.provider == provider)
        .collect();
    out.sort_by_key(|c| c.scope == "personal");
    out
}

/// Why no connection could stand in for the one a caller did not name.
fn no_default_connection(provider: &str, tried: &[(Connection, String)]) -> String {
    if tried.is_empty() {
        return format!("no {provider} connection in this tenant");
    }
    let each: Vec<String> = tried
        .iter()
        .map(|(c, e)| format!("'{}' ({}): {e}", c.label, c.scope))
        .collect();
    let mut out = format!(
        "no {provider} connection in this tenant has a token this caller can read -- {}",
        each.join("; ")
    );
    if tried.iter().all(|(c, _)| c.scope == "personal") {
        out.push_str(
            ". A personal connection is only its owner's, and a background sync runs as the \
             service: add an organization or workspace connection, or name one",
        );
    }
    out
}

#[cfg(test)]
mod default_connection_tests {
    use super::*;

    fn conn(label: &str, provider: &str, scope: &str) -> Connection {
        Connection {
            id: Uuid::new_v4(),
            owner_tenant_id: Uuid::nil(),
            provider: provider.into(),
            label: label.into(),
            account: String::new(),
            base_url: "https://api.github.com".into(),
            secret_ref: format!("studio-connection-{label}"),
            scope: scope.into(),
            created_by: String::new(),
            created_at_epoch_secs: 0,
            options: Default::default(),
        }
    }

    /// A shared token that does not come back says who may read it, not that
    /// it may be someone's personal one; the matched prefix stays the same.
    #[test]
    fn an_unreadable_token_names_who_may_read_it_by_scope() {
        let org = unreadable_token(&conn("Team CL", "gitlab", "organization"));
        assert!(org.starts_with("the token for connection 'Team CL' is not readable"));
        assert!(org.contains("only members of the organization"), "{org}");
        assert!(!org.contains("personal"), "{org}");
        let ws = unreadable_token(&conn("Repo", "github", "workspace"));
        assert!(ws.contains("only members of the workspace"), "{ws}");
        let mine = unreadable_token(&conn("Mine", "github", "personal"));
        assert!(mine.contains("personal token"), "{mine}");
    }

    #[test]
    fn a_project_lists_its_own_connections_and_its_organizations_but_not_the_platforms() {
        use super::super::ownership::PLATFORM_ROOT_TENANT;
        let (project, org) = (Uuid::from_u128(30), Uuid::from_u128(10));
        let held = |label: &str, at: Uuid| Connection {
            owner_tenant_id: at,
            ..conn(label, "github", "organization")
        };
        let own = held("own", project);
        let org_row = held("org", org);
        let root = held("root", PLATFORM_ROOT_TENANT);
        // The walk reads the project's catalogue again before its ancestors'.
        let reachable = vec![own.clone(), org_row.clone(), root.clone()];
        let out = merge_reachable(project, vec![own], reachable);
        let labels: Vec<&str> = out.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["own", "org"]);

        // A project with no catalogue of its own reads its organization's as
        // the nearest one: the same rows, once.
        let out = merge_reachable(
            project,
            vec![org_row.clone()],
            vec![org_row.clone(), org_row.clone(), root.clone()],
        );
        let labels: Vec<&str> = out.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["org"]);

        // The platform itself does see its own.
        let out = merge_reachable(PLATFORM_ROOT_TENANT, vec![root.clone()], vec![root]);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn one_gear_repository_of_a_tenant_is_where_new_gears_go() {
        let mut a = conn("a", "gear-repository", "organization");
        a.options = [("create_target".to_string(), "true".to_string())].into();
        let mut b = conn("b", "gear-repository", "organization");
        b.options = [("create_target".to_string(), "true".to_string())].into();
        let other = conn("gh", "github", "organization");
        let mut items = vec![a.clone(), b.clone(), other];
        single_create_target(&mut items, b.id);
        assert!(!items[0].options.contains_key("create_target"));
        assert_eq!(
            items[1].options.get("create_target").map(String::as_str),
            Some("true")
        );
        // Saving one that is not marked leaves the marked one alone.
        let mut items2 = items.clone();
        single_create_target(&mut items2, a.id);
        assert_eq!(
            items2[1].options.get("create_target").map(String::as_str),
            Some("true")
        );
    }

    #[test]
    fn two_gear_repositories_of_a_tenant_never_share_a_source_id() {
        let opts = |id: &str| -> BTreeMap<String, String> {
            [("source_id".to_string(), id.to_string())].into()
        };
        let mut core = conn("core", "gear-repository", "organization");
        core.options = opts("gears-core");
        let github = conn("gh", "github", "organization");
        let items = vec![core.clone(), github];
        let taken = unique_source_id(&items, "gear-repository", &opts("gears-core"), None)
            .expect_err("a second gears-core is refused");
        assert!(taken.to_string().contains("`core`"), "{taken}");
        unique_source_id(&items, "gear-repository", &opts("gears-bss"), None).expect("free");
        // Editing a repository keeps its own id.
        unique_source_id(
            &items,
            "gear-repository",
            &opts("gears-core"),
            Some(core.id),
        )
        .expect("its own");
        // Options of a driver that takes none never collide.
        unique_source_id(&items, "github", &BTreeMap::new(), None).expect("no options");
    }

    #[test]
    fn shared_connections_are_tried_before_personal_ones() {
        let order: Vec<String> = default_candidates(
            vec![
                conn("mine", "github", "personal"),
                conn("gitlab-org", "gitlab", "organization"),
                conn("org", "github", "organization"),
                conn("ws", "github", "workspace"),
            ],
            "github",
        )
        .into_iter()
        .map(|c| c.label)
        .collect();
        assert_eq!(order, ["org", "ws", "mine"]);
    }

    /// A model key is a person's: their own connection first, then the
    /// workspace's (only when the request names one), then the organization's.
    /// Other providers' connections are never candidates.
    #[test]
    fn a_model_key_is_looked_for_personal_then_workspace_then_organization() {
        let reachable = || {
            vec![
                conn("org", "anthropic", "organization"),
                conn("ws", "anthropic", "workspace"),
                conn("openai-mine", "openai", "personal"),
                conn("mine", "anthropic", "personal"),
                conn("github-org", "github", "organization"),
            ]
        };
        let labels = |cs: Vec<Connection>| cs.into_iter().map(|c| c.label).collect::<Vec<_>>();
        for (workspace_named, expected) in [
            (true, vec!["mine", "ws", "org"]),
            (false, vec!["mine", "org"]),
        ] {
            assert_eq!(
                labels(model_key_candidates(
                    reachable(),
                    &|p: &str, _: &BTreeMap<String, String>| p == "anthropic",
                    workspace_named
                )),
                expected,
                "workspace named: {workspace_named}"
            );
        }
    }

    /// What answers is the caller's to say, on a connection's provider and
    /// options: a gateway speaking Anthropic's API stands beside Anthropic in
    /// the same order, and one speaking OpenAI's does not.
    #[test]
    fn a_model_key_may_come_from_a_connection_the_caller_accepts() {
        let gateway = |label: &str, scope: &str, flavour: &str| {
            let mut c = conn(label, "llm-gateway", scope);
            c.options.insert("flavour".into(), flavour.into());
            c
        };
        let accepts = |p: &str, o: &BTreeMap<String, String>| {
            p == "anthropic"
                || (p == "llm-gateway" && o.get("flavour").map(String::as_str) == Some("anthropic"))
        };
        let found: Vec<String> = model_key_candidates(
            vec![
                gateway("tf-org", "organization", "anthropic"),
                gateway("tf-openai", "personal", "openai"),
                conn("mine", "anthropic", "personal"),
            ],
            &accepts,
            false,
        )
        .into_iter()
        .map(|c| c.label)
        .collect();
        assert_eq!(found, ["mine", "tf-org"]);
    }

    /// The platform's tier answers only with an organization connection of a
    /// provider the caller names for it, oldest first: a root's personal or
    /// workspace connection, or a direct provider's, is never everybody's.
    #[test]
    fn the_platforms_model_key_is_its_organization_gateway() {
        let at = |label: &str, provider: &str, scope: &str, at: u64| {
            let mut c = conn(label, provider, scope);
            c.created_at_epoch_secs = at;
            c
        };
        let accepts =
            |p: &str, _: &BTreeMap<String, String>| p == "llm-gateway" || p == "anthropic";
        let wanted = ModelKeyQuery {
            accepts: &accepts,
            platform_providers: &["llm-gateway"],
        };
        let found: Vec<String> = platform_model_key_candidates(
            vec![
                at("newer", "llm-gateway", "organization", 20),
                at("admins-own", "llm-gateway", "personal", 1),
                at("root-ws", "llm-gateway", "workspace", 2),
                at("direct", "anthropic", "organization", 3),
                at("older", "llm-gateway", "organization", 10),
            ],
            &wanted,
        )
        .into_iter()
        .map(|c| c.label)
        .collect();
        assert_eq!(found, ["older", "newer"]);
    }

    /// A connection whose token this caller cannot read -- a colleague's
    /// personal one -- is skipped, and the next one answers.
    #[tokio::test]
    async fn an_unreadable_connection_is_skipped_not_fatal() {
        let readable: std::collections::HashMap<&str, &str> =
            [("ws", "sk-ws"), ("org", "sk-org"), ("blank", "  ")].into();
        let read = |c: Connection| {
            let token = readable.get(c.label.as_str()).map(|t| (*t).to_owned());
            async move { token.ok_or_else(|| anyhow!("not readable")) }
        };
        for (candidates, expected) in [
            (vec!["colleagues", "ws", "org"], Some("sk-ws")),
            (vec!["colleagues", "blank", "org"], Some("sk-org")),
            (vec!["colleagues"], None),
            (vec![], None),
        ] {
            let candidates = candidates
                .iter()
                .map(|l| conn(l, "anthropic", "workspace"))
                .collect();
            assert_eq!(
                first_readable(candidates, &read)
                    .await
                    .map(|k| k.token)
                    .as_deref(),
                expected
            );
        }
    }

    #[test]
    fn the_error_names_what_was_tried_and_what_to_do() {
        assert_eq!(
            no_default_connection("github", &[]),
            "no github connection in this tenant"
        );
        let only_personal = no_default_connection(
            "github",
            &[(conn("ainetx", "github", "personal"), "not readable".into())],
        );
        assert!(only_personal.contains("'ainetx' (personal): not readable"));
        assert!(only_personal.contains("add an organization or workspace connection"));
        let shared_broken = no_default_connection(
            "github",
            &[(conn("org", "github", "organization"), "revoked".into())],
        );
        assert!(shared_broken.contains("'org' (organization): revoked"));
        assert!(!shared_broken.contains("background sync"));
    }
}

#[cfg(test)]
mod base_url_rule_tests {
    //! What each driver will let a connection point at.
    //!
    //! The rule is per driver because only the driver knows whether its
    //! provider has a self-hosted form, and the two answers have opposite
    //! failure modes: pinning a self-hostable provider locks a deployment out
    //! of its own installation, while leaving a hosted one open lets a stored
    //! API key be sent to an address somebody typed.

    use super::{address_change_needs_token, resolve_base_url};
    use crate::connectors::bitbucket::BitbucketDriver;
    use crate::connectors::driver::ConnectorDriver;
    use crate::connectors::github::GitHubDriver;
    use crate::connectors::gitlab::GitLabDriver;

    fn http() -> reqwest::Client {
        reqwest::Client::new()
    }

    /// A kit's source host, as a kit brings one: a Git-host driver that says
    /// only what its provider does, its address rule a git host's.
    struct FxForge;

    #[async_trait::async_trait]
    impl studio_kit_ports::connectors::ProviderDriver for FxForge {
        fn provider(&self) -> &'static str {
            "fx-forge"
        }
        fn display_name(&self) -> &'static str {
            "Fixture forge"
        }
        fn default_base_url(&self) -> &'static str {
            "https://forge.example.org"
        }
        fn base_url_rule(&self) -> crate::connectors::url_guard::HostRule {
            crate::connectors::url_guard::HostRule::GitHost
        }
        fn category(&self) -> crate::connectors::driver::ConnectorCategory {
            crate::connectors::driver::ConnectorCategory::SourceCode
        }
        async fn test(
            &self,
            _auth: &crate::connectors::driver::ConnectionAuth,
        ) -> anyhow::Result<crate::connectors::driver::DriverIdentity> {
            unreachable!("only the address is resolved")
        }
    }

    #[async_trait::async_trait]
    impl studio_kit_ports::git_host::GitHostDriver for FxForge {
        fn supports_pull_requests(&self) -> bool {
            true
        }
    }

    /// A kit's source host as it is registered: through the Git-host driver
    /// port.
    fn forge() -> crate::connectors::plugin::KitGitHost {
        crate::connectors::plugin::KitGitHost(std::sync::Arc::new(FxForge))
    }

    fn drivers() -> Vec<Box<dyn ConnectorDriver>> {
        vec![
            Box::new(GitHubDriver::new(http())),
            Box::new(GitLabDriver::new(http())),
            Box::new(BitbucketDriver::new(http())),
            // A kit's, through the Git-host driver port, as it is registered.
            Box::new(forge()),
        ]
    }

    /// Moving a connection is how a credential leaves. Not a hypothetical: a
    /// sync clones from `{base_url}/{repo}.git`, and git hands the token to
    /// whatever host that names.
    #[test]
    fn moving_a_connection_without_its_token_is_refused() {
        let err = address_change_needs_token("https://evil.example", "https://gitlab.com", None)
            .expect_err("a move with no token must be refused");
        assert!(
            err.to_string().contains("requires its token"),
            "the refusal must say what is missing, got: {err}"
        );
    }

    /// Supplying the token proves the caller already holds it, so the move
    /// discloses nothing — and relocating while rotating is what a real
    /// migration looks like.
    #[test]
    fn moving_a_connection_with_its_token_is_allowed() {
        assert!(
            address_change_needs_token(
                "https://gitlab.example.com",
                "https://gitlab.com",
                Some("t")
            )
            .is_ok()
        );
    }

    /// Everything else about a connection stays editable by anyone who can see
    /// it. A shared connection is shared; it is the credential that is not.
    #[test]
    fn editing_a_connection_without_moving_it_needs_no_token() {
        assert!(
            address_change_needs_token("https://gitlab.com", "https://gitlab.com", None).is_ok()
        );
    }

    /// The finding this guard closes: any of these, typed into the address
    /// field, made the backend fetch it with the connection's credential and
    /// hand the first part of the reply back in an error.
    #[test]
    fn no_driver_accepts_an_internal_address() {
        for driver in drivers() {
            for target in [
                "http://169.254.169.254/latest/meta-data/",
                "https://169.254.169.254/latest/meta-data/",
                "https://127.0.0.1:8090/cf",
                "https://10.0.0.5/api",
                "https://backend.svc.cluster.local/cf",
                "https://localhost/api",
            ] {
                assert!(
                    resolve_base_url(driver.as_ref(), Some(target)).is_err(),
                    "{} accepted {target}",
                    driver.provider()
                );
            }
        }
    }

    /// Every driver's own default must pass its own rule, or the provider is
    /// unusable without an address being typed.
    #[test]
    fn every_default_passes_its_own_rule() {
        for driver in drivers() {
            let resolved = resolve_base_url(driver.as_ref(), None)
                .unwrap_or_else(|e| panic!("{} rejects its own default: {e}", driver.provider()));
            assert_eq!(resolved, driver.default_base_url());
        }
    }

    /// The deployment's own address of a provider is taken as configured --
    /// a stand on an emulator runs it over plain http on a `.localhost` name
    /// (Constructor Research's, its kit's driver) -- while the same address
    /// typed by a member is still refused.
    #[test]
    fn a_configured_address_is_the_operators_not_a_members() {
        const API: &str = "http://emulator.localhost:8095/api/platform-account/v1";
        struct Configured;
        #[async_trait::async_trait]
        impl ConnectorDriver for Configured {
            fn provider(&self) -> &'static str {
                "configured"
            }
            fn display_name(&self) -> &'static str {
                "Configured"
            }
            fn default_base_url(&self) -> &'static str {
                API
            }
            fn category(&self) -> crate::connectors::driver::ConnectorCategory {
                crate::connectors::driver::ConnectorCategory::Compute
            }
            async fn test(
                &self,
                _auth: &crate::connectors::driver::ConnectionAuth,
            ) -> anyhow::Result<crate::connectors::driver::DriverIdentity> {
                unreachable!("only the address is resolved")
            }
        }
        assert_eq!(resolve_base_url(&Configured, None).unwrap(), API);
        assert!(resolve_base_url(&Configured, Some(API)).is_err());
    }

    /// A gear repository is one repository; none is assumed for it.
    #[test]
    fn a_gear_repository_names_its_repository() {
        let driver = crate::connectors::gear_repository::GearRepositoryDriver::new(http());
        let err = resolve_base_url(&driver, None).expect_err("no default repository");
        assert!(err.to_string().contains("needs its Server URL"), "{err}");
        assert!(resolve_base_url(&driver, Some("  ")).is_err());
        assert_eq!(
            resolve_base_url(&driver, Some("https://github.com/acme/our-gears")).unwrap(),
            "https://github.com/acme/our-gears"
        );
    }

    /// Source hosts are self-hostable, so a deployment's own installation is
    /// the normal case and must be allowed.
    #[test]
    fn a_source_host_accepts_a_self_hosted_installation() {
        for driver in [
            Box::new(GitHubDriver::new(http())) as Box<dyn ConnectorDriver>,
            Box::new(GitLabDriver::new(http())),
            Box::new(BitbucketDriver::new(http())),
            Box::new(forge()),
        ] {
            assert!(
                resolve_base_url(driver.as_ref(), Some("https://git.example.com")).is_ok(),
                "{} refused a self-hosted installation",
                driver.provider()
            );
        }
    }

    /// A kit's driver as it is registered (`KitGitHost`): what it says is
    /// forwarded -- its name, address, rule and pull requests (#1136) -- and
    /// what it does not say is the contract's default: no numeric workflow,
    /// so runs are read repository-wide. A kit's own driver's answers are
    /// tested in its crate against a fake of its provider.
    #[tokio::test]
    async fn a_kit_s_git_host_forwards_what_it_says_and_defaults_the_rest() {
        let d = forge();
        let auth = crate::connectors::driver::ConnectionAuth {
            base_url: "https://git.example.org".into(),
            token: "t".into(),
        };
        assert_eq!(d.provider(), "fx-forge");
        assert_eq!(d.display_name(), "Fixture forge");
        assert_eq!(d.default_base_url(), "https://forge.example.org");
        assert_eq!(
            d.base_url_rule(),
            crate::connectors::url_guard::HostRule::GitHost
        );
        assert!(d.supports_pull_requests());
        assert!(
            d.list_workflows(&auth, "acme/storefront")
                .await
                .unwrap()
                .is_empty()
        );
    }

    /// A kit's source host is the installation's own: any public host, its
    /// default passes, and plain http only where a stand lists it (never
    /// here, where `STUDIO_PLAIN_HTTP_GIT_HOSTS` is unset).
    #[test]
    fn a_kit_s_git_host_is_self_hosted_and_never_plain_http_unlisted() {
        let driver = forge();
        assert_eq!(
            resolve_base_url(&driver, None).unwrap(),
            "https://forge.example.org"
        );
        assert!(resolve_base_url(&driver, Some("https://git.corp.example")).is_ok());
        for bad in [
            "http://fx-forge:3000",
            "https://localhost:3000",
            "https://10.0.0.5",
        ] {
            assert!(resolve_base_url(&driver, Some(bad)).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod person_guard_tests {
    use super::*;

    const CALLER_SUBJECT: u128 = 0xa1;
    const OTHER_SUBJECT: &str = "00000000-0000-0000-0000-0000000000b2";
    const ONE_PERSON: &str = "11111111-1111-1111-1111-111111111111";
    const ANOTHER_PERSON: &str = "22222222-2222-2222-2222-222222222222";

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(CALLER_SUBJECT))
            .subject_type("user")
            .subject_tenant_id(Uuid::from_u128(1))
            .build()
            .expect("security context")
    }

    /// Answers as a `login` table would: `known` maps a subject to its person,
    /// and the caller always resolves to `caller_person`.
    struct Logins {
        caller_person: &'static str,
        known: Option<(&'static str, &'static str)>,
    }

    #[async_trait::async_trait]
    impl PersonResolver for Logins {
        async fn resolve_caller(&self, _ctx: &SecurityContext) -> anyhow::Result<String> {
            Ok(self.caller_person.to_owned())
        }
        async fn resolve_recorded_subject(&self, subject: &str) -> anyhow::Result<Option<String>> {
            Ok(self
                .known
                .filter(|(s, _)| *s == subject)
                .map(|(_, person)| person.to_owned()))
        }
    }

    #[tokio::test]
    async fn the_creating_sign_in_method_needs_no_lookup() {
        let caller = ctx().subject_id().to_string();
        // No resolver at all: the row was written by this very login, so the
        // guard must pass without asking anybody.
        assert!(
            same_person(&ctx(), &caller, None)
                .await
                .expect("no lookup performed")
        );
    }

    #[tokio::test]
    async fn another_of_the_callers_own_logins_is_the_caller() {
        // The case the subject comparison got wrong: a different login, the
        // same human. This is what ADR-0025 exists for.
        let people = Logins {
            caller_person: ONE_PERSON,
            known: Some((OTHER_SUBJECT, ONE_PERSON)),
        };
        assert!(
            same_person(&ctx(), OTHER_SUBJECT, Some(&people))
                .await
                .expect("resolved")
        );
    }

    #[tokio::test]
    async fn somebody_elses_login_is_not_the_caller() {
        let people = Logins {
            caller_person: ONE_PERSON,
            known: Some((OTHER_SUBJECT, ANOTHER_PERSON)),
        };
        assert!(
            !same_person(&ctx(), OTHER_SUBJECT, Some(&people))
                .await
                .expect("resolved")
        );
    }

    #[tokio::test]
    async fn an_unknown_login_and_an_absent_resolver_both_refuse() {
        // A subject no login row knows, and the deployment where the identity
        // gear is inert. Both refuse: the guard may deny an edit it should have
        // allowed, never allow one it should not.
        let people = Logins {
            caller_person: ONE_PERSON,
            known: None,
        };
        assert!(
            !same_person(&ctx(), OTHER_SUBJECT, Some(&people))
                .await
                .expect("resolved")
        );
        assert!(
            !same_person(&ctx(), OTHER_SUBJECT, None)
                .await
                .expect("resolved")
        );
    }
}

#[cfg(test)]
mod publish_tests {
    use std::sync::Mutex;

    use super::*;
    use crate::connectors::driver::{ConnectorCategory, WrittenFile};

    /// A driver that records what it was asked to do, in order.
    ///
    /// The publish sequence is the part worth testing here — which calls
    /// happen, in what order, and which are skipped — and none of it is
    /// provider-specific, so a real host would only make the test slower and
    /// less precise about the thing it is checking.
    #[derive(Default)]
    struct RecordingDriver {
        /// Branches that already exist, name → head sha.
        existing: Vec<(String, String)>,
        /// Pull requests already open, head → base.
        open_pulls: Vec<(String, String)>,
        /// A provider that cannot open pull requests.
        no_pulls: bool,
        calls: Mutex<Vec<String>>,
    }

    impl RecordingDriver {
        fn with_branches(branches: &[(&str, &str)]) -> Self {
            Self {
                existing: branches
                    .iter()
                    .map(|(n, s)| (n.to_string(), s.to_string()))
                    .collect(),
                ..Self::default()
            }
        }

        fn log(&self, call: String) {
            self.calls.lock().unwrap().push(call);
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl ConnectorDriver for RecordingDriver {
        fn provider(&self) -> &'static str {
            "recording"
        }
        fn display_name(&self) -> &'static str {
            "Recording"
        }
        fn default_base_url(&self) -> &'static str {
            "https://example.test"
        }
        fn category(&self) -> ConnectorCategory {
            ConnectorCategory::SourceCode
        }

        async fn test(&self, _auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
            unreachable!("the publish sequence never verifies the credential")
        }

        async fn default_branch(
            &self,
            _auth: &ConnectionAuth,
            _repo: &str,
        ) -> anyhow::Result<String> {
            self.log("default_branch".into());
            Ok("main".into())
        }

        async fn branch_head(
            &self,
            _auth: &ConnectionAuth,
            _repo: &str,
            branch: &str,
        ) -> anyhow::Result<Option<String>> {
            self.log(format!("branch_head({branch})"));
            Ok(self
                .existing
                .iter()
                .find(|(n, _)| n == branch)
                .map(|(_, sha)| sha.clone()))
        }

        async fn create_branch(
            &self,
            _auth: &ConnectionAuth,
            _repo: &str,
            branch: &str,
            from_sha: &str,
        ) -> anyhow::Result<()> {
            self.log(format!("create_branch({branch} from {from_sha})"));
            Ok(())
        }

        async fn put_file(
            &self,
            _auth: &ConnectionAuth,
            _repo: &str,
            branch: Option<&str>,
            path: &str,
            _content: &str,
            _message: &str,
        ) -> anyhow::Result<WrittenFile> {
            self.log(format!("put_file({path} on {})", branch.unwrap_or("-")));
            Ok(WrittenFile {
                path: path.to_string(),
                branch: branch.map(str::to_string),
                sha: "blob".into(),
                commit: Some("commit".into()),
                url: None,
                updated: false,
            })
        }

        async fn open_pull_request(
            &self,
            _auth: &ConnectionAuth,
            _repo: &str,
            head: &str,
            base: &str,
            title: &str,
            _body: Option<&str>,
        ) -> anyhow::Result<OpenedPullRequest> {
            self.log(format!("open_pull_request({head} -> {base}: {title})"));
            Ok(OpenedPullRequest {
                number: 7,
                url: Some("https://example.test/pull/7".into()),
                created: true,
            })
        }

        fn supports_pull_requests(&self) -> bool {
            !self.no_pulls
        }

        async fn find_open_pull_request(
            &self,
            _auth: &ConnectionAuth,
            _repo: &str,
            head: &str,
            base: &str,
        ) -> anyhow::Result<Option<OpenedPullRequest>> {
            self.log(format!("find_open_pull_request({head} -> {base})"));
            Ok(self
                .open_pulls
                .iter()
                .any(|(h, b)| h == head && b == base)
                .then(|| OpenedPullRequest {
                    number: 3,
                    url: Some("https://example.test/pull/3".into()),
                    created: false,
                }))
        }
    }

    fn auth() -> ConnectionAuth {
        ConnectionAuth {
            base_url: "https://example.test".into(),
            token: "t".into(),
        }
    }

    fn write<'a>(branch: Option<&'a str>, base: Option<&'a str>) -> FileWrite<'a> {
        FileWrite {
            repo: "acme/handbook",
            branch,
            base,
            path: "docs/prd.md",
            content: "# PRD\n",
            message: "docs: publish",
            pull_request: None,
        }
    }

    /// The plain case: no branch, no request, one call.
    #[tokio::test]
    async fn committing_to_the_default_branch_touches_nothing_else() {
        let driver = RecordingDriver::default();
        let out = publish_through(&driver, &auth(), write(None, None))
            .await
            .unwrap();

        assert!(!out.branch_created);
        assert!(out.pull_request.is_none());
        assert_eq!(driver.calls(), vec!["put_file(docs/prd.md on -)"]);
    }

    /// An existing branch is committed to as-is — and the default branch is
    /// never resolved, because nothing needed it.
    #[tokio::test]
    async fn an_existing_branch_is_not_recut() {
        let driver = RecordingDriver::with_branches(&[("docs/prd", "sha-b")]);
        let out = publish_through(&driver, &auth(), write(Some("docs/prd"), None))
            .await
            .unwrap();

        assert!(!out.branch_created);
        assert_eq!(
            driver.calls(),
            vec!["branch_head(docs/prd)", "put_file(docs/prd.md on docs/prd)"]
        );
    }

    /// A branch that is not there yet is cut from the repository default.
    #[tokio::test]
    async fn a_missing_branch_is_cut_from_the_default_base() {
        let driver = RecordingDriver::with_branches(&[("main", "sha-main")]);
        let out = publish_through(&driver, &auth(), write(Some("docs/prd"), None))
            .await
            .unwrap();

        assert!(out.branch_created);
        assert_eq!(
            driver.calls(),
            vec![
                "branch_head(docs/prd)",
                "default_branch",
                "branch_head(main)",
                "create_branch(docs/prd from sha-main)",
                "put_file(docs/prd.md on docs/prd)",
            ]
        );
    }

    /// A named base is used verbatim, without asking what the default is.
    #[tokio::test]
    async fn a_named_base_is_not_second_guessed() {
        let driver = RecordingDriver::with_branches(&[("release", "sha-rel")]);
        let out = publish_through(&driver, &auth(), write(Some("docs/prd"), Some("release")))
            .await
            .unwrap();

        assert!(out.branch_created);
        assert!(
            !driver.calls().contains(&"default_branch".to_string()),
            "{:?}",
            driver.calls()
        );
        assert!(
            driver
                .calls()
                .contains(&"create_branch(docs/prd from sha-rel)".to_string()),
            "{:?}",
            driver.calls()
        );
    }

    /// The whole flow: cut, commit, open.
    #[tokio::test]
    async fn a_pull_request_follows_the_commit_on_the_new_branch() {
        let driver = RecordingDriver::with_branches(&[("main", "sha-main")]);
        let mut w = write(Some("docs/prd"), None);
        w.pull_request = Some(PullRequestIntent {
            title: "Publish the PRD",
            body: Some("From Studio."),
        });

        let out = publish_through(&driver, &auth(), w).await.unwrap();

        assert!(out.branch_created);
        assert_eq!(out.pull_request.as_ref().map(|p| p.number), Some(7));
        let calls = driver.calls();
        assert_eq!(
            calls.last().map(String::as_str),
            Some("open_pull_request(docs/prd -> main: Publish the PRD)")
        );
        // The request is opened after the commit, never before it.
        let commit_at = calls
            .iter()
            .position(|c| c.starts_with("put_file"))
            .unwrap();
        let pr_at = calls
            .iter()
            .position(|c| c.starts_with("open_pull_request"))
            .unwrap();
        assert!(commit_at < pr_at, "{calls:?}");
    }

    /// A request with nowhere to come from is refused before anything is
    /// written — not after a commit has already landed on the default branch.
    #[tokio::test]
    async fn a_pull_request_without_a_branch_is_refused_before_committing() {
        let driver = RecordingDriver::default();
        let mut w = write(None, None);
        w.pull_request = Some(PullRequestIntent {
            title: "Publish",
            body: None,
        });

        let err = publish_through(&driver, &auth(), w)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("needs a branch"), "{err}");
        assert!(driver.calls().is_empty(), "{:?}", driver.calls());
    }

    /// Opening a request from a branch into itself is not a thing.
    #[tokio::test]
    async fn a_pull_request_from_the_base_into_itself_is_refused() {
        let driver = RecordingDriver::with_branches(&[("main", "sha-main")]);
        let mut w = write(Some("main"), Some("main"));
        w.pull_request = Some(PullRequestIntent {
            title: "Publish",
            body: None,
        });

        let err = publish_through(&driver, &auth(), w)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("other than main"), "{err}");
    }

    /// A base that does not exist is named in the error, rather than surfacing
    /// later as an opaque provider failure.
    #[tokio::test]
    async fn a_missing_base_is_reported_by_name() {
        let driver = RecordingDriver::default();
        let err = publish_through(&driver, &auth(), write(Some("docs/prd"), Some("nope")))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("base branch nope does not exist"), "{err}");
    }

    fn source(branch: Option<&str>, mode: ShareMode) -> ProjectSource {
        ProjectSource {
            connection_id: Some(Uuid::nil()),
            full_path: "acme/handbook".into(),
            clone_url: "https://example.test/acme/handbook.git".into(),
            branch: branch.map(str::to_string),
            dir: "handbook".into(),
            share_mode: mode,
            ..ProjectSource::default()
        }
    }

    fn pull<'a>(head: &'a str, base: Option<&'a str>) -> SourcePullRequest<'a> {
        SourcePullRequest {
            head,
            base,
            title: "Share from Studio",
            body: None,
        }
    }

    /// The configured branch is the base; the open request from the person's
    /// branch is found without asking what the default branch is.
    #[tokio::test]
    async fn a_pull_request_source_reports_the_request_open_from_the_head() {
        let driver = RecordingDriver {
            open_pulls: vec![("studio/ann/share".into(), "dev".into())],
            ..RecordingDriver::default()
        };
        let auth = auth();
        let got = sharing_through(
            Some((&driver, &auth)),
            source(Some("dev"), ShareMode::PullRequest),
            Some("studio/ann/share"),
        )
        .await;

        assert_eq!(got.source, "handbook");
        assert_eq!(got.share_mode, ShareMode::PullRequest);
        assert_eq!(got.base.as_deref(), Some("dev"));
        assert!(got.pull_requests);
        assert_eq!(got.open_pull_request.map(|p| p.number), Some(3));
        assert_eq!(
            driver.calls(),
            vec!["find_open_pull_request(studio/ann/share -> dev)"]
        );
    }

    /// Without a configured branch the base is the repository default; in the
    /// branch mode nobody looks for a request.
    #[tokio::test]
    async fn a_branch_source_looks_for_no_request() {
        let driver = RecordingDriver::default();
        let auth = auth();
        let got = sharing_through(
            Some((&driver, &auth)),
            source(None, ShareMode::Branch),
            Some("studio/ann/share"),
        )
        .await;

        assert_eq!(got.share_mode, ShareMode::Branch);
        assert_eq!(got.base.as_deref(), Some("main"));
        assert!(got.open_pull_request.is_none());
        assert_eq!(driver.calls(), vec!["default_branch"]);
    }

    /// A source whose connection cannot be used still tells its mode.
    #[tokio::test]
    async fn a_source_without_a_usable_connection_still_tells_its_mode() {
        let got = sharing_through(
            None,
            source(Some("main"), ShareMode::PullRequest),
            Some("studio/ann/share"),
        )
        .await;

        assert_eq!(got.share_mode, ShareMode::PullRequest);
        assert_eq!(got.base.as_deref(), Some("main"));
        assert!(!got.pull_requests);
        assert!(got.open_pull_request.is_none());
    }

    /// The request goes into the source's branch, not the repository default.
    #[tokio::test]
    async fn a_source_pull_request_targets_the_sources_branch() {
        let driver = RecordingDriver::default();
        let out = open_source_through(
            &driver,
            &auth(),
            &source(Some("dev"), ShareMode::PullRequest),
            pull("studio/ann/share", None),
        )
        .await
        .unwrap();

        assert_eq!(out.number, 7);
        assert_eq!(
            driver.calls(),
            vec!["open_pull_request(studio/ann/share -> dev: Share from Studio)"]
        );
    }

    /// A named base wins over the source's branch; with neither, the default.
    #[tokio::test]
    async fn a_named_base_wins_and_none_falls_back_to_the_default() {
        let driver = RecordingDriver::default();
        open_source_through(
            &driver,
            &auth(),
            &source(Some("dev"), ShareMode::Branch),
            pull("studio/ann/share", Some("release")),
        )
        .await
        .unwrap();
        open_source_through(
            &driver,
            &auth(),
            &source(None, ShareMode::Branch),
            pull("studio/ann/share", None),
        )
        .await
        .unwrap();

        assert_eq!(
            driver.calls(),
            vec![
                "open_pull_request(studio/ann/share -> release: Share from Studio)",
                "default_branch",
                "open_pull_request(studio/ann/share -> main: Share from Studio)",
            ]
        );
    }

    /// A provider that cannot open requests is refused by name, before any call.
    #[tokio::test]
    async fn a_provider_without_pull_requests_is_refused() {
        let driver = RecordingDriver {
            no_pulls: true,
            ..RecordingDriver::default()
        };
        let err = open_source_through(
            &driver,
            &auth(),
            &source(Some("dev"), ShareMode::PullRequest),
            pull("studio/ann/share", None),
        )
        .await
        .unwrap_err()
        .to_string();

        assert!(err.contains("Recording cannot open pull requests"), "{err}");
        assert!(driver.calls().is_empty(), "{:?}", driver.calls());
    }

    /// A request from the base into itself, or with no head, is refused.
    #[tokio::test]
    async fn a_source_pull_request_needs_a_head_other_than_the_base() {
        let driver = RecordingDriver::default();
        let src = source(Some("dev"), ShareMode::PullRequest);
        let same = open_source_through(&driver, &auth(), &src, pull("dev", None))
            .await
            .unwrap_err()
            .to_string();
        assert!(same.contains("other than dev"), "{same}");
        let blank = open_source_through(&driver, &auth(), &src, pull("  ", None))
            .await
            .unwrap_err()
            .to_string();
        assert!(blank.contains("branch it is opened from"), "{blank}");
        assert!(driver.calls().is_empty(), "{:?}", driver.calls());
    }
}

#[cfg(test)]
#[path = "oauth_flow_tests.rs"]
mod oauth_flow_tests;

#[cfg(test)]
#[path = "connections_list_tests.rs"]
mod connections_list_tests;

#[cfg(test)]
#[path = "platform_auth_tests.rs"]
mod platform_auth_tests;

#[cfg(test)]
#[path = "secret_tenant_tests.rs"]
mod secret_tenant_tests;

#[cfg(test)]
#[path = "address_only_tests.rs"]
mod address_only_tests;
