//! studio-user — the canonical user, its sign-in methods, memberships and the
//! identity mapper.
//!
//! Keycloak authenticates; this gear owns *who the person is*: a Studio-owned
//! `user` record (the profile, role-free) to which sign-in methods (`login`),
//! organization memberships (`membership`, role per org) and non-login
//! identifiers (`alias`) bind, and the mapper that turns a token subject into a
//! stable user id. Storage is the gear's own relational database (SeaORM) — the
//! records are looked up and constrained, not traversed; a graph projection for
//! visualization/path-finding is a later, derived concern (ADR-0023).
//!
//! No database configured → the gear stands down (routes answer 503) rather
//! than failing a boot, mirroring studio-credstore-pg.

mod alias_policy;
mod capacity;
mod entity;
mod gitlab_avatar;
#[cfg(test)]
mod grants_tests;
mod inbox;
mod invitations;
mod kit_parts; // what a core screen asks the kits for besides: screen previews, people's figures, a re-read of sources
mod kit_ports; // what Search and People find through the kits: the search and work-signals ports
mod leaving;
mod mcp;
mod migrations;
mod org_requests;
mod people_access; // #1311: the audit of who joins and what they reach, sessions ended on a revoke, the access view
mod people_mcp; // #1311: an organization's people as MCP tools
mod platform_access; // ADR-0081: platform roles, grants to an organization, accepted terms
mod platform_admins; // ADR-0018 Amendment 1: platform administrators granted and revoked inside Studio
mod platform_admins_rest;
mod platform_rest;
/// The Inbox port (ADR-0079 §4): the sources kits' gears register.
pub mod port;
mod rest;
mod service;
mod store;

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientScope;
use toolkit::contracts::{DatabaseCapability, RestApiCapability};
use toolkit::{Gear, GearCtx};
use toolkit_db::DBProvider;
use toolkit_security::SecurityContext;
use tracing::{info, warn};

use serde::Deserialize;

use service::IdentityService;

/// What the installation states about itself.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StudioUserConfig {
    /// The sign-in subjects that are platform administrators here.
    ///
    /// ADR-0011 §4: the first administrator is a deliberately provisioned
    /// identity, not the first person to open the portal. Each one named here
    /// gets a membership of the platform root at every start, which is what
    /// being a platform administrator *is* after ADR-0018 §3.
    #[serde(default)]
    pub platform_admins: Vec<String>,

    /// What a person gets the first time they are seen, if anything.
    ///
    /// Absent in the cloud: people arrive with no organization and create one.
    /// Set in an installation inside one company, where the deployment is
    /// stating *the users of this identity provider are the members of this
    /// organization* (ADR-0018 §4).
    ///
    /// That statement is recorded as a membership row, which is not the same as
    /// deriving access from authentication: a row can be revoked — suspending
    /// somebody in Studio without removing them from the corporate directory —
    /// and it records how it came about. Access that followed the token could do
    /// neither.
    #[serde(default)]
    pub on_first_login: Option<FirstLoginJoin>,

    /// Studio's own service identity (ADR-0030): what a shared IDE session
    /// acts as when it acts on nobody's behalf. Seeded at every start as a
    /// person with no membership, so the directory can name it and it can do
    /// nothing.
    #[serde(default)]
    pub service_account: ServiceAccount,

    /// The GitLab the realm brokers sign-ins from, when it has a GitLab
    /// identity provider (alias `gitlab`) that is not gitlab.com: where a
    /// GitLab sign-in's photo is looked up. Unset means `https://gitlab.com`.
    #[serde(default)]
    pub gitlab_url: Option<String>,
}

/// The subject of Studio's service identity: the fixed id of the
/// `service-account-studio-service` user in both realm files, so the backend
/// knows it without asking Keycloak.
pub const STUDIO_SERVICE_SUBJECT: &str = "00000000-0000-4000-8000-00000000057d";

/// A configured service subject, where blank means the fixed one.
///
/// The config's `${STUDIO_SERVICE_SUBJECT:-…}` does not cover it: expansion
/// treats a variable that is set but empty as a value (see `load_config`), and
/// the Helm chart sets it empty by default. On studio-dev (2026-09-28) that
/// handed every shared session `STUDIO_ACTOR_ID=`, and Theia refused to start
/// (the IDE answered "Cannot GET /").
pub fn service_subject_or_default<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    let value = value.trim();
    Ok(if value.is_empty() {
        STUDIO_SERVICE_SUBJECT.to_owned()
    } else {
        value.to_owned()
    })
}

/// Who Studio's service identity is, as the directory shows it.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ServiceAccount {
    #[serde(deserialize_with = "service_subject_or_default")]
    pub subject: String,
    pub display_name: String,
    /// The neutral git author's address too — one name for both.
    pub email: String,
}

impl Default for ServiceAccount {
    fn default() -> Self {
        Self {
            subject: STUDIO_SERVICE_SUBJECT.to_owned(),
            display_name: "Constructor Studio (service)".to_owned(),
            email: "studio@constructor.tech".to_owned(),
        }
    }
}

/// The organization a new person joins, and as what.
#[derive(Debug, Clone, Deserialize)]
pub struct FirstLoginJoin {
    #[serde(with = "uuid_text")]
    pub organization: uuid::Uuid,
    /// `member` unless the installation says otherwise. Never `owner`:
    /// ownership is not something a deployment hands to everybody who signs in.
    #[serde(default = "default_join_role")]
    pub role: String,
}

fn default_join_role() -> String {
    "member".to_owned()
}

/// A uuid written as a string in YAML.
mod uuid_text {
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<uuid::Uuid, D::Error> {
        let raw = String::deserialize(d)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

// This gear's MCP tools, collected by studio-mcp (ADR-0079).
// What waits on the person: the Inbox; and what Search and People find
// through the kits.
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-user",
        order: 60,
        tools: mcp::tools,
    }
}
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-user",
        order: 61,
        tools: people_mcp::tools,
    }
}
/// Fold an alias key into its stored form. Re-exported because the
/// knowledge-graph sync must normalize a login the same way a write did,
/// or the lookup misses the row.
pub use service::normalize_key;

/// Whether bytes are an image of the kind they claim (PNG, JPEG, WebP, GIF).
/// Exported for an organization's logo, which is checked as a photo is.
pub use service::check_avatar;

/// What emptying an organization took with it ([`MembershipEvictor`]).
/// Exported because the interface hands it out: a consumer names it from here,
/// never from this gear's `service` module.
pub use service::Eviction;

/// ClientHub key under which the alias resolver is published for other gears.
///
/// Not a plugin: nothing selects between implementations, so unlike
/// `studio-credstore-pg` this is not published to the types-registry — the id is
/// the hub's scope key and nothing more.
pub use studio_kit_ports::org::IDENTITY_INSTANCE_ID;

/// Read-only alias resolution for the core's gears: who a confirmed external
/// identity (a GitHub login) belongs to, anywhere in the installation (the
/// repository mirror keys a contributor by it). A kit asks the organization
/// port's instead (`studio_kit_ports::org::AliasResolver`), bounded by the
/// core's proof to one organization's people (ADR-0079 Amendment 3).
///
/// Deliberately narrow: a consumer may ask who a confirmed external identity
/// belongs to and nothing else. Claims and suggestions are never returned
/// (ADR-0012).
#[async_trait]
pub trait AliasResolver: Send + Sync + 'static {
    /// Confirmed owners of `external_ids` for one `kind`, keyed by identifier.
    async fn confirmed_owners(
        &self,
        kind: &str,
        external_ids: &[String],
    ) -> anyhow::Result<BTreeMap<String, String>>;

    /// The confirmed identities of one `kind` each of `people` holds, keyed
    /// by person. A person holding none is absent.
    async fn confirmed_identities(
        &self,
        kind: &str,
        people: &[String],
    ) -> anyhow::Result<BTreeMap<String, Vec<String>>>;
}

impl IdentityService {
    /// The active members of organization `org`, by person id: what the
    /// kits' bounded reads of people answer within.
    async fn active_member_ids(
        &self,
        org: uuid::Uuid,
    ) -> anyhow::Result<std::collections::BTreeSet<String>> {
        Ok(self
            .members_of(&org.to_string())
            .await?
            .into_iter()
            .filter(|m| m.status == leaving::STATUS_ACTIVE)
            .map(|m| m.user_id)
            .collect())
    }
}

/// The organization port's alias resolution (`studio_kit_ports::org`), for a
/// kit: the people of the organization the proof reached, and nobody else.
#[async_trait]
impl studio_kit_ports::org::AliasResolver for IdentityService {
    async fn confirmed_owners(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        kind: &str,
        external_ids: &[String],
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let members = self.active_member_ids(reached.tenant()).await?;
        Ok(AliasResolver::confirmed_owners(self, kind, external_ids)
            .await?
            .into_iter()
            .filter(|(_, person)| members.contains(person))
            .collect())
    }

    async fn confirmed_identities(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        kind: &str,
        people: &[String],
    ) -> anyhow::Result<BTreeMap<String, Vec<String>>> {
        let members = self.active_member_ids(reached.tenant()).await?;
        let ours: Vec<String> = people
            .iter()
            .filter(|p| members.contains(*p))
            .cloned()
            .collect();
        AliasResolver::confirmed_identities(self, kind, &ours).await
    }
}

#[async_trait]
impl AliasResolver for IdentityService {
    async fn confirmed_owners(
        &self,
        kind: &str,
        external_ids: &[String],
    ) -> anyhow::Result<BTreeMap<String, String>> {
        self.confirmed_alias_owners(kind, external_ids).await
    }

    async fn confirmed_identities(
        &self,
        kind: &str,
        people: &[String],
    ) -> anyhow::Result<BTreeMap<String, Vec<String>>> {
        let mut out = BTreeMap::new();
        for person in people {
            let held: Vec<String> = self
                .list_aliases(person)
                .await?
                .into_iter()
                .filter(|a| {
                    a.kind.eq_ignore_ascii_case(kind)
                        && alias_policy::Confidence::parse(&a.confidence)
                            .is_some_and(alias_policy::Confidence::attributes)
                })
                .map(|a| a.external_id)
                .collect();
            if !held.is_empty() {
                out.insert(person.clone(), held);
            }
        }
        Ok(out)
    }
}

/// Turn the caller of a request into the canonical person behind them.
///
/// The one interface a Studio gear uses to answer "whose is this?" (ADR-0025).
/// Before it existed, every gear that needed to record an actor reached for
/// `ctx.subject_id()` — the *sign-in method*, not the person — so a human with
/// two logins was two actors, and anything keyed that way (a personal
/// connection's `created_by`, a document's author) stopped being theirs the
/// moment they signed in the other way.
///
/// Takes a `SecurityContext` rather than a subject string on purpose: a gear can
/// resolve **its own caller** and nobody else, so this cannot become a way to
/// look up arbitrary people. Reading somebody else's records is a platform
/// action and lives on the REST surface, behind its own authority gate.
pub use studio_kit_ports::org::PersonResolver;

#[async_trait]
impl PersonResolver for IdentityService {
    async fn resolve_caller(&self, ctx: &SecurityContext) -> anyhow::Result<String> {
        IdentityService::resolve_caller(self, ctx).await
    }

    async fn resolve_caller_named(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<(String, Option<String>)> {
        let person = IdentityService::resolve_caller(self, ctx).await?;
        let name = self
            .get_profile(&person)
            .await?
            .and_then(|p| p.display_name)
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty());
        Ok((person, name))
    }

    async fn resolve_recorded_subject(&self, subject: &str) -> anyhow::Result<Option<String>> {
        self.resolve_subject(service::PROVIDER_KEYCLOAK, subject)
            .await
    }
}

/// Record that an IdP identity belongs to an organization.
///
/// The seam ADR-0023 follow-up 1 left open: the act of assigning somebody to an
/// organization happens in the IdP directory, but the membership record — the
/// thing ADR-0011 §2 makes the authority for organization access — belongs to
/// this gear. Rather than have the directory learn about person ids, it hands
/// over the subject it already has and this resolves it.
///
/// Narrow on purpose: record an assignment, and nothing else. Removing a
/// membership, changing a role and reading anybody's memberships all stay on the
/// REST surface behind their own authority gates.
#[async_trait]
pub trait AssignmentRecorder: Send + Sync + 'static {
    /// Record `subject`'s membership of `org_id` with `role`, provisioning the
    /// person if this login has not been seen before. `display_name` and
    /// `email` are the IdP's: they name a new person and fill a profile's
    /// blanks, never overwrite it.
    ///
    /// Writes the organization's owner grant too — given to an `owner`, taken
    /// from anyone else — because the grant is a projection of the membership
    /// and this gear is its only writer (ADR-0040 §2). `ctx` is the caller's:
    /// the grant is an account-management write the PDP decides as them.
    async fn record_assignment(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        org_id: uuid::Uuid,
        role: &str,
        display_name: Option<&str>,
        email: Option<&str>,
    ) -> anyhow::Result<()>;

    /// Record that `subject` created `org_id` and owns it — the membership and
    /// the owner grant, in that order.
    ///
    /// The role is not a parameter: creating an organization makes you its
    /// owner and nothing else, so letting a caller pass a role here would only
    /// create a way to get it wrong.
    async fn record_creation(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<()>;

    /// Finish the creation of `org_id` that `subject` started and that
    /// stopped after its membership: the owner grant, for the creator alone.
    /// Writes no membership. `Ok(false)` when `subject` is not the person the
    /// creation recorded as an active owner, so there is nothing of theirs to
    /// finish. Provided as `false`, so a recorder written before it finishes
    /// nobody's.
    async fn resume_creation(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<bool> {
        let _ = (ctx, subject, org_id);
        Ok(false)
    }

    /// Invite `email` as the first owner of `org_id`, which the caller has
    /// just created for somebody else (#1311): a platform administrator
    /// (`vendor` `None`), or a holder of `organization.onboard` in the vendor
    /// organization `vendor`. An invitation like any other, accepted only by
    /// a verified address, whose acceptance makes its holder the owner.
    /// Provided as refused, so a recorder written before it invites nobody.
    async fn invite_first_owner(
        &self,
        ctx: &SecurityContext,
        org_id: uuid::Uuid,
        email: &str,
        vendor: Option<uuid::Uuid>,
    ) -> anyhow::Result<FirstOwnerInvitation> {
        let _ = (ctx, org_id, email, vendor);
        anyhow::bail!("this assembly's membership service does not invite a first owner")
    }

    /// A person's access in `org_id` was taken away or narrowed (#1311):
    /// end their sessions in `projects`, every project of the organization
    /// when `None`. Provided as ending nothing.
    async fn access_narrowed(
        &self,
        ctx: &SecurityContext,
        person: &str,
        org_id: uuid::Uuid,
        projects: Option<Vec<uuid::Uuid>>,
    ) -> anyhow::Result<crate::studio_session::sdk::SessionsEnded> {
        let _ = (ctx, person, org_id, projects);
        Ok(crate::studio_session::sdk::SessionsEnded::default())
    }
}

pub use people_access::FirstOwnerInvitation;

#[async_trait]
impl AssignmentRecorder for IdentityService {
    async fn record_assignment(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        org_id: uuid::Uuid,
        role: &str,
        display_name: Option<&str>,
        email: Option<&str>,
    ) -> anyhow::Result<()> {
        IdentityService::record_assignment(self, ctx, subject, org_id, role, display_name, email)
            .await
    }

    async fn record_creation(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<()> {
        IdentityService::record_creation(self, ctx, subject, org_id).await
    }

    async fn resume_creation(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<bool> {
        IdentityService::resume_creation(self, ctx, subject, org_id).await
    }

    async fn invite_first_owner(
        &self,
        ctx: &SecurityContext,
        org_id: uuid::Uuid,
        email: &str,
        vendor: Option<uuid::Uuid>,
    ) -> anyhow::Result<FirstOwnerInvitation> {
        IdentityService::invite_first_owner(self, ctx, org_id, email, vendor).await
    }

    async fn access_narrowed(
        &self,
        ctx: &SecurityContext,
        person: &str,
        org_id: uuid::Uuid,
        projects: Option<Vec<uuid::Uuid>>,
    ) -> anyhow::Result<crate::studio_session::sdk::SessionsEnded> {
        IdentityService::end_sessions_after(self, ctx, person, org_id, projects).await
    }
}

pub use org_requests::{
    OrganizationRequest, RequestRefusal, STATUS_APPROVED as REQUEST_APPROVED,
    STATUS_PENDING as REQUEST_PENDING, clean_note as clean_request_note,
    clean_reason as clean_request_reason,
};

/// The statuses an organization request can be in, for a gear validating a
/// filter before it asks.
pub const ORGANIZATION_REQUEST_STATUSES: [&str; 4] = org_requests::STATUSES;

/// Organization requests (ADR-0051), for the gear that decides them.
///
/// studio-user keeps the record — a request is a person asking to own an
/// organization, a fact about a person and a membership to be (ADR-0040 §1).
/// studio-organizations owns the routes, because it knows whether this
/// installation takes requests and it is what creates an organization on
/// approval. Who may call what (the requester, a platform administrator) is
/// decided there; every method here acts as `ctx`'s person.
#[async_trait]
pub trait OrganizationRequests: Send + Sync + 'static {
    /// File the caller's request. Refused while they have a pending one.
    async fn file_request(
        &self,
        ctx: &SecurityContext,
        name: &str,
        note: &str,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>>;

    /// The caller's own requests, newest first.
    async fn requests_of_caller(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<Vec<OrganizationRequest>>;

    /// Every request, or those in `status`, oldest first.
    async fn requests(&self, status: Option<&str>) -> anyhow::Result<Vec<OrganizationRequest>>;

    async fn find_request(&self, id: uuid::Uuid) -> anyhow::Result<Option<OrganizationRequest>>;

    /// The caller withdraws their own pending request.
    async fn withdraw_request(
        &self,
        ctx: &SecurityContext,
        id: uuid::Uuid,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>>;

    /// The caller rejects a pending request.
    async fn reject_request(
        &self,
        ctx: &SecurityContext,
        id: uuid::Uuid,
        reason: Option<&str>,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>>;

    /// The organization `org_id` exists: make the requester its owner — the
    /// membership with source `request` and the owner grant — and mark the
    /// request approved. Repeatable until it succeeds.
    async fn settle_approval(
        &self,
        ctx: &SecurityContext,
        id: uuid::Uuid,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>>;

    /// How many organizations the caller owns by creating one or by an
    /// approved request, for the installation's `max_owned`.
    async fn self_made_ownerships(&self, ctx: &SecurityContext) -> anyhow::Result<usize>;
}

#[async_trait]
impl OrganizationRequests for IdentityService {
    async fn file_request(
        &self,
        ctx: &SecurityContext,
        name: &str,
        note: &str,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>> {
        self.file_org_request(ctx, name, note).await
    }

    async fn requests_of_caller(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<Vec<OrganizationRequest>> {
        self.org_requests_of_caller(ctx).await
    }

    async fn requests(&self, status: Option<&str>) -> anyhow::Result<Vec<OrganizationRequest>> {
        self.org_requests(status).await
    }

    async fn find_request(&self, id: uuid::Uuid) -> anyhow::Result<Option<OrganizationRequest>> {
        self.find_org_request(id).await
    }

    async fn withdraw_request(
        &self,
        ctx: &SecurityContext,
        id: uuid::Uuid,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>> {
        self.withdraw_org_request(ctx, id).await
    }

    async fn reject_request(
        &self,
        ctx: &SecurityContext,
        id: uuid::Uuid,
        reason: Option<&str>,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>> {
        self.reject_org_request(ctx, id, reason).await
    }

    async fn settle_approval(
        &self,
        ctx: &SecurityContext,
        id: uuid::Uuid,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<Result<OrganizationRequest, RequestRefusal>> {
        self.settle_org_approval(ctx, id, org_id).await
    }

    async fn self_made_ownerships(&self, ctx: &SecurityContext) -> anyhow::Result<usize> {
        IdentityService::self_made_ownerships(self, ctx).await
    }
}

/// Emptying an organization that is being deleted.
///
/// Separate from [`AssignmentRecorder`] because it is the opposite act with the
/// opposite risk: recording an assignment can be wrong and corrected, while this
/// removes every membership of an organization at once and takes credentials
/// with it. A gear asks for this one deliberately.
///
/// It does not check the last-owner rule, and that is the point: the rule keeps
/// an organization administrable, and an organization being deleted has nothing
/// left to administer. The authority to delete is checked where deletion is
/// decided — this is the consequence, not the decision.
#[async_trait]
pub trait MembershipEvictor: Send + Sync + 'static {
    /// End every membership of `org_id`, removing each person's personal
    /// connections in it as they go.
    async fn evict_everybody(
        &self,
        ctx: &SecurityContext,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<Eviction>;
}

#[async_trait]
impl MembershipEvictor for IdentityService {
    async fn evict_everybody(
        &self,
        ctx: &SecurityContext,
        org_id: uuid::Uuid,
    ) -> anyhow::Result<Eviction> {
        IdentityService::evict_everybody(self, ctx, org_id).await
    }
}

/// The organizations a sign-in method's person belongs to.
///
/// Published for the Studio PDP, which has a token subject and needs to know
/// what that person may reach. Deliberately not `PersonResolver`: that one
/// provisions, and an authorization decision must not create a person as a side
/// effect of somebody knocking.
///
/// Read-only and one subject at a time, like every other interface this gear
/// publishes.
#[async_trait]
pub trait OrganizationReader: Send + Sync + 'static {
    /// The organizations the person behind `subject` is a member of. A subject
    /// no login knows has none.
    async fn organizations_of(&self, subject: &str) -> anyhow::Result<Vec<uuid::Uuid>>;

    /// Every key a grant may name this subject's person by: the person id,
    /// then every sign-in subject of theirs, `subject` itself always included.
    ///
    /// A grant names the person (ADR-0040 §5). One written before that names
    /// the subject of whichever login was in front of whoever wrote it, and
    /// matching the caller's subject alone would answer a question about a
    /// *login* — a person with two sign-in methods holding a privilege through
    /// one and not the other. Matching against this whole set answers about
    /// the person, for grants old and new, without rewriting any of them first.
    ///
    /// A subject no login knows answers with just itself, so a caller can
    /// always match against this set alone.
    async fn grant_keys_of(&self, subject: &str) -> anyhow::Result<Vec<String>>;

    /// Does this subject's person hold a membership of the platform root?
    ///
    /// One spelling of the rule, so a gear deciding whether somebody is a
    /// platform administrator cannot drift from the gear that records it.
    async fn is_platform_admin(&self, subject: &str) -> anyhow::Result<bool>;

    /// Every membership the person behind `subject` holds, suspended ones
    /// included, for a screen that shows where somebody belongs. Unlike
    /// [`Self::organizations_of`] this decides nothing — so it answers with the
    /// standing rather than leaving the suspended out. A subject no login knows
    /// has none.
    async fn memberships_of_subject(&self, subject: &str)
    -> anyhow::Result<Vec<SubjectMembership>>;

    /// Changes whenever any membership is written anywhere.
    ///
    /// A caller that caches an answer from `organizations_of` keeps this beside
    /// it and throws the answer away when it moves. Without it a cache outlives
    /// the write that invalidates it — which is how a person briefly could not
    /// finish creating their own organization.
    fn membership_generation(&self) -> u64;
}

/// May the caller administer an organization: is one privilege theirs to use?
/// The organization port's (`studio_kit_ports::org`), so a kit's gear asks the
/// same question the same way; published under [`IDENTITY_INSTANCE_ID`].
pub use studio_kit_ports::org::OrgAuthority;

#[async_trait]
impl OrgAuthority for IdentityService {
    async fn may_administer(
        &self,
        ctx: &SecurityContext,
        org_id: uuid::Uuid,
        privilege: &str,
    ) -> bool {
        IdentityService::is_platform_admin(self, &ctx.subject_id().to_string())
            .await
            .unwrap_or(false)
            || IdentityService::may_administer(self, ctx, org_id, privilege).await
    }

    async fn may_use(&self, ctx: &SecurityContext, org_id: uuid::Uuid, privilege: &str) -> bool {
        IdentityService::is_platform_admin(self, &ctx.subject_id().to_string())
            .await
            .unwrap_or(false)
            || IdentityService::may_use(self, ctx, org_id, privilege).await
    }

    async fn may_use_in_project(
        &self,
        ctx: &SecurityContext,
        org_id: uuid::Uuid,
        project_id: uuid::Uuid,
        privilege: &str,
    ) -> bool {
        IdentityService::is_platform_admin(self, &ctx.subject_id().to_string())
            .await
            .unwrap_or(false)
            || IdentityService::may_use_in_project(self, ctx, org_id, project_id, privilege).await
    }

    async fn may_dispose(&self, ctx: &SecurityContext, org_id: uuid::Uuid) -> bool {
        IdentityService::may_dispose(self, ctx, org_id).await
    }

    async fn may_administer_platform(&self, ctx: &SecurityContext) -> bool {
        IdentityService::is_platform_admin(self, &ctx.subject_id().to_string())
            .await
            .unwrap_or(false)
    }
}

#[async_trait]
impl OrganizationReader for IdentityService {
    async fn organizations_of(&self, subject: &str) -> anyhow::Result<Vec<uuid::Uuid>> {
        IdentityService::organizations_of(self, subject).await
    }

    async fn grant_keys_of(&self, subject: &str) -> anyhow::Result<Vec<String>> {
        IdentityService::grant_keys_of(self, subject).await
    }

    async fn is_platform_admin(&self, subject: &str) -> anyhow::Result<bool> {
        IdentityService::is_platform_admin(self, subject).await
    }

    async fn memberships_of_subject(
        &self,
        subject: &str,
    ) -> anyhow::Result<Vec<SubjectMembership>> {
        IdentityService::memberships_of_subject(self, subject).await
    }

    fn membership_generation(&self) -> u64 {
        service::membership_generation()
    }
}

/// One of a person's memberships, as [`OrganizationReader::memberships_of_subject`]
/// reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubjectMembership {
    pub org_id: uuid::Uuid,
    /// `owner`, `admin` or `member`.
    pub role: String,
    /// `active` or `suspended`.
    pub status: String,
}

/// One active member of an organization (the Overview port's,
/// `studio_kit_ports::overview`).
pub use studio_kit_ports::overview::RosterMember;

/// Who is in an organization, for the core's gears that have to count them,
/// once they have shown their caller reaches it (the rollups, the Overview).
/// A kit asks the organization port's instead
/// (`studio_kit_ports::org::OrganizationRoster`), whose organization is the
/// core's proof's (ADR-0079 Amendment 3).
///
/// Active members only: a suspended membership grants nothing while it
/// stands (ADR-0011 §2).
#[async_trait]
pub trait OrganizationRoster: Send + Sync + 'static {
    /// The active members of `org_id`; an organization nobody belongs to
    /// answers an empty list, a failed read an error.
    async fn active_members(&self, org_id: uuid::Uuid) -> anyhow::Result<Vec<RosterMember>>;

    /// The names the profiles of `people` carry; a person whose profile has
    /// none is absent.
    async fn display_names(&self, _people: &[String]) -> anyhow::Result<BTreeMap<String, String>> {
        Ok(BTreeMap::new())
    }
}

/// The organization port's roster (`studio_kit_ports::org`), for a kit: the
/// organization the proof reached, and its members' names only.
#[async_trait]
impl studio_kit_ports::org::OrganizationRoster for IdentityService {
    async fn active_members(
        &self,
        reached: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<Vec<RosterMember>> {
        OrganizationRoster::active_members(self, reached.tenant()).await
    }

    async fn display_names(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        people: &[String],
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let members = self.active_member_ids(reached.tenant()).await?;
        let ours: Vec<String> = people
            .iter()
            .filter(|p| members.contains(*p))
            .cloned()
            .collect();
        OrganizationRoster::display_names(self, &ours).await
    }
}

#[async_trait]
impl OrganizationRoster for IdentityService {
    async fn display_names(&self, people: &[String]) -> anyhow::Result<BTreeMap<String, String>> {
        let mut out = BTreeMap::new();
        for person in people {
            if let Some(name) = self
                .get_profile(person)
                .await?
                .and_then(|p| p.display_name)
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
            {
                out.insert(person.clone(), name);
            }
        }
        Ok(out)
    }

    async fn active_members(&self, org_id: uuid::Uuid) -> anyhow::Result<Vec<RosterMember>> {
        let mut out = Vec::new();
        for membership in self.members_of(&org_id.to_string()).await? {
            if membership.status != leaving::STATUS_ACTIVE {
                continue;
            }
            let subjects = self
                .list_logins(&membership.user_id)
                .await?
                .into_iter()
                .map(|login| login.subject)
                .collect();
            out.push(RosterMember {
                person: membership.user_id,
                subjects,
            });
        }
        Ok(out)
    }
}

/// Which accounts on a provider are people of an organization, and a member
/// so named: the organization port's (`studio_kit_ports::org`), which the
/// Project Git kit's crate reads (#1201).
pub use studio_kit_ports::org::{AttributedMember, MemberAliases};

#[async_trait]
impl MemberAliases for IdentityService {
    async fn members_by_alias(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        kind: &str,
        external_ids: &[String],
    ) -> anyhow::Result<BTreeMap<String, AttributedMember>> {
        let owners = self.confirmed_alias_owners(kind, external_ids).await?;
        // The organization the proof reached, and nobody else's people.
        let org = reached.tenant().to_string();
        // One membership and one profile read per PERSON, not per account: a
        // person with three logins on the provider is asked about once.
        let mut people: BTreeMap<String, Option<AttributedMember>> = BTreeMap::new();
        let mut out = BTreeMap::new();
        for (external_id, person) in owners {
            if !people.contains_key(&person) {
                let member = self
                    .list_memberships(&person)
                    .await?
                    .iter()
                    .any(|m| m.org_id == org && m.status == leaving::STATUS_ACTIVE);
                let found = if member {
                    Some(AttributedMember {
                        person: person.clone(),
                        display_name: self
                            .get_profile(&person)
                            .await?
                            .and_then(|p| p.display_name)
                            .filter(|n| !n.trim().is_empty()),
                    })
                } else {
                    None
                };
                people.insert(person.clone(), found);
            }
            if let Some(Some(member)) = people.get(&person) {
                out.insert(normalize_key(&external_id), member.clone());
            }
        }
        Ok(out)
    }
}

#[toolkit::gear(
    name = "studio-user",
    deps = [account_management],
    capabilities = [rest, db]
)]
#[derive(Default)]
pub struct StudioUserGear {
    service: OnceLock<Option<Arc<IdentityService>>>,
    /// ADR-0081's records, over the same database.
    platform: OnceLock<Option<Arc<platform_access::PlatformAccess>>>,
    /// Who granted each platform administrator made one inside Studio, over
    /// the same database (ADR-0018 Amendment 1).
    admin_grants: OnceLock<Option<Arc<dyn platform_admins::AdminGrantStore>>>,
}

#[async_trait]
impl Gear for StudioUserGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        let service = match ctx.db_required() {
            Ok(db_raw) => {
                let db = Arc::new(DBProvider::<anyhow::Error>::new(db_raw.db()));
                let store = Arc::new(store::PgStore::new(db));
                let am = ctx.client_hub().get::<dyn AccountManagementClient>()?;
                info!("studio-user: relational identity store configured");
                let platform = platform_access::PlatformAccess::new(store.clone())
                    .with_audit(crate::audit::Audit::new(ctx.client_hub()));
                let grants: Arc<dyn platform_admins::AdminGrantStore> = store.clone();
                let _ = self.admin_grants.set(Some(grants));
                Some((
                    Arc::new(IdentityService::new(store, am)),
                    Arc::new(platform),
                ))
            }
            Err(e) => {
                warn!(
                    "studio-user: no database configured — gear stands down (identity API \
                     answers 503 until a `database:` section is added): {e}"
                );
                None
            }
        };
        // Published in `init`, not in the REST phase: every gear's `init` runs
        // before any gear's `register_rest`, so a consumer resolving this in its
        // own REST phase cannot lose a race with us. Resolution needs only the
        // store, which is why it can be published this early — the confirmation
        // ceremony needs the connector catalogue and is attached later (see
        // `register_rest`).
        let (service, platform) = match service {
            Some((svc, platform)) => (Some(svc), Some(platform)),
            None => (None, None),
        };
        if let (Some(svc), Some(platform)) = (service.clone(), platform.clone()) {
            // What other gears ask about platform roles, grants and pending
            // terms (ADR-0081 §4).
            let port: Arc<dyn platform_access::PlatformAccessPort> =
                Arc::new(platform_access::HubPlatformAccess {
                    access: platform,
                    identity: svc,
                });
            ctx.client_hub()
                .register_scoped::<dyn platform_access::PlatformAccessPort>(
                    ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                    port,
                );
        }
        self.platform
            .set(platform)
            .map_err(|_| anyhow::anyhow!("studio-user already initialized"))?;
        if let Some(svc) = service.clone() {
            let resolver: Arc<dyn AliasResolver> = svc.clone();
            ctx.client_hub().register_scoped::<dyn AliasResolver>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                resolver,
            );
            // The kits' bounded reads of people, under the same scope key
            // (ADR-0079 Amendment 3): the core's above are its own gears'.
            let kit_aliases: Arc<dyn studio_kit_ports::org::AliasResolver> = svc.clone();
            ctx.client_hub()
                .register_scoped::<dyn studio_kit_ports::org::AliasResolver>(
                    ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                    kit_aliases,
                );
            let kit_roster: Arc<dyn studio_kit_ports::org::OrganizationRoster> = svc.clone();
            ctx.client_hub()
                .register_scoped::<dyn studio_kit_ports::org::OrganizationRoster>(
                    ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                    kit_roster,
                );
            // Published under the same scope key: the hub keys an entry by
            // (interface, scope), so the two interfaces coexist and a consumer
            // asks for the narrow one it actually needs.
            let people: Arc<dyn PersonResolver> = svc.clone();
            ctx.client_hub().register_scoped::<dyn PersonResolver>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                people,
            );
            let assignments: Arc<dyn AssignmentRecorder> = svc.clone();
            ctx.client_hub().register_scoped::<dyn AssignmentRecorder>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                assignments,
            );
            let evictor: Arc<dyn MembershipEvictor> = svc.clone();
            ctx.client_hub().register_scoped::<dyn MembershipEvictor>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                evictor,
            );
            let requests: Arc<dyn OrganizationRequests> = svc.clone();
            ctx.client_hub()
                .register_scoped::<dyn OrganizationRequests>(
                    ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                    requests,
                );
            let organizations: Arc<dyn OrganizationReader> = svc.clone();
            ctx.client_hub().register_scoped::<dyn OrganizationReader>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                organizations,
            );
            let authority: Arc<dyn OrgAuthority> = svc.clone();
            ctx.client_hub().register_scoped::<dyn OrgAuthority>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                authority,
            );
            let roster: Arc<dyn OrganizationRoster> = svc.clone();
            ctx.client_hub().register_scoped::<dyn OrganizationRoster>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                roster,
            );
            let aliases: Arc<dyn MemberAliases> = svc;
            ctx.client_hub().register_scoped::<dyn MemberAliases>(
                ClientScope::gts_id(IDENTITY_INSTANCE_ID),
                aliases,
            );
        }

        self.service
            .set(service)
            .map_err(|_| anyhow::anyhow!("studio-user already initialized"))?;
        Ok(())
    }
}

impl DatabaseCapability for StudioUserGear {
    fn migrations(&self) -> Vec<Box<dyn toolkit_db::sea_orm_migration::MigrationTrait>> {
        use toolkit_db::sea_orm_migration::MigratorTrait;
        migrations::Migrator::migrations()
    }
}

#[async_trait]
impl RestApiCapability for StudioUserGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        let service = self.service.get().cloned().flatten();
        let mut admin_rules: Option<Arc<platform_admins::PlatformAdmins>> = None;

        // Attached here rather than in `init`: the connector driver plugins are
        // separate gears, and the REST phase is the first point where every one
        // of them is guaranteed to have registered. Without them there is no
        // credential to confirm an identity against, and /me/aliases/confirm
        // answers 400 while claims and reads keep working.
        if let Some(svc) = service.as_ref() {
            // The one connector service, resolved when an identity is
            // confirmed: without it the credential proof channel is closed.
            svc.attach_connectors(crate::connectors::sdk::Connectors::new(ctx.client_hub()));
            // The domain model, for the roadmap plan's people and power (#785).
            svc.attach_hub(ctx.client_hub());

            // The IdP proof channel. Same phase and the same reason: the
            // directory is a separate gear. Absent when Keycloak admin is
            // unconfigured — the ceremony then runs on credentials alone, and
            // answers 400 only if neither channel is there.
            let federated = ctx
                .client_hub()
                .get_scoped::<dyn crate::identity_directory::IdpDirectoryReader>(
                    &ClientScope::gts_id(crate::identity_directory::IDP_DIRECTORY_INSTANCE_ID),
                )
                .ok();
            if federated.is_none() {
                warn!(
                    "studio-user: IdP directory not configured — brokered logins cannot confirm \
                     an identity"
                );
            }
            svc.attach_federated(federated);
            // Published by the same gear under the same key; absent with it.
            svc.attach_home(
                ctx.client_hub()
                    .get_scoped::<dyn crate::identity_directory::IdpHomeTenant>(
                        &ClientScope::gts_id(crate::identity_directory::IDP_DIRECTORY_INSTANCE_ID),
                    )
                    .ok(),
            );

            // Seeded here rather than in `init` because it writes through the
            // same path everything else does and wants the gear fully built.
            // Failing to seed is logged, not fatal: an installation that cannot
            // reach its database has a larger problem than an unseeded
            // administrator, and refusing to boot would hide it.
            let cfg = ctx
                .config_or_default::<StudioUserConfig>()
                .unwrap_or_default();
            svc.set_gitlab_url(cfg.gitlab_url.clone());
            if let Some(join) = cfg.on_first_login.as_ref() {
                if join.role == crate::access_config::ROLE_OWNER {
                    warn!(
                        "studio-user: on_first_login.role is `owner` — refusing it. Everybody who \
                         signs in would own the organization; set `member` or `admin`."
                    );
                } else {
                    info!(
                        organization = %join.organization,
                        role = %join.role,
                        "studio-user: a new person joins this organization on first sight"
                    );
                    svc.set_first_login_join(Some((join.organization, join.role.clone())));
                }
            }
            // One entry per administrator, and an entry may carry several
            // separated by commas.
            //
            // EMPTIES ARE DROPPED BEFORE THE CHECK BELOW, and that is what
            // makes the deployment's shape work. A subject id differs between
            // installations while the config file is shared by all of them, so
            // the value arrives through an environment variable and the file
            // reads `["${STUDIO_PLATFORM_ADMINS:-}"]`. Unset, that is a list of
            // one empty string — which is nobody, and has to warn like nobody
            // rather than quietly seeding zero administrators and saying
            // nothing.
            let admins: Vec<String> = cfg
                .platform_admins
                .iter()
                .flat_map(|entry| entry.split(','))
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect();
            if admins.is_empty() {
                warn!(
                    "studio-user: no platform_admins configured. Being a platform administrator \
                     is a membership of the platform root now, and nothing seeds one here \
                     (ADR-0018 §3) — conflict resolution and the directory's administrative \
                     routes have nobody to answer to until such a membership exists."
                );
            }
            {
                let svc = svc.clone();
                let account = cfg.service_account.clone();
                tokio::spawn(async move {
                    match svc.seed_service_account(&account).await {
                        Ok(id) => {
                            info!(person = %id, subject = %account.subject, "studio-user: Studio's service identity seeded")
                        }
                        Err(e) => {
                            warn!("studio-user: cannot seed Studio's service identity: {e:#}")
                        }
                    }
                });
            }
            // The rules for administrators granted inside Studio, which tell
            // the installation's from the granted by this same list.
            if let Some(Some(grants)) = self.admin_grants.get() {
                admin_rules = Some(Arc::new(
                    platform_admins::PlatformAdmins::new(svc.clone(), grants.clone(), &admins)
                        .with_audit(crate::audit::Audit::new(ctx.client_hub())),
                ));
            }
            if !admins.is_empty() {
                let svc = svc.clone();
                tokio::spawn(async move {
                    match svc.seed_platform_admins(&admins).await {
                        Ok(n) => info!("studio-user: {n} platform administrator(s) seeded"),
                        Err(e) => warn!("studio-user: cannot seed platform administrators: {e:#}"),
                    }
                });
            }
        }

        let platform = self.platform.get().cloned().flatten();
        let router =
            platform_admins_rest::register_routes(router, openapi, service.clone(), admin_rules);
        let router = rest::register_routes(router, openapi, service.clone());
        let router = kit_ports::register_routes(router, openapi, service.clone());
        let router = kit_parts::register_routes(router, openapi, service.clone());
        Ok(studio_kit_ports::gate::gate_api(
            platform_rest::register_routes(router, openapi, service, platform),
        ))
    }
}
