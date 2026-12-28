//! What a kit's gear may ask of an organization: whether it is a vendor, its
//! directory, its projects ([`ProjectsOf`]), who may administer it
//! ([`OrgAuthority`]), who is in it ([`OrganizationRoster`],
//! [`AliasResolver`]), the organization a tenant belongs to
//! ([`OrganizationOf`]) and the person behind a caller ([`PersonResolver`]).
//!
//! A caller acts in an organization other than its home only through the
//! core's proof that it reaches it ([`crate::reach::Reached`]); what a port
//! here answers across organizations is bounded by that proof.

use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::Reached;

/// Whether an organization is a vendor (ADR-0073 Amendment 4): it shares its
/// projects' code with companies. A platform administrator sets it; the
/// core's studio-organizations publishes this on the ClientHub.
#[async_trait::async_trait]
pub trait OrganizationVendors: Send + Sync {
    /// The organization `tenant` is, or hangs under (a workspace's, a
    /// project's), read as the caller, and whether it is a vendor. `None`
    /// when the caller does not reach one.
    async fn vendor_of(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Option<(Uuid, bool)>>;
}

/// What a kit's gear may know of an organization, read as Studio rather than
/// as the caller (a vendor shares a project with a company it does not
/// reach, ADR-0086), and whether the caller owns one. Filled by the core's
/// studio-organizations.
///
/// A name is answered only where the proof's subject may see it: a tenant
/// the proof reached, or one under it; an organization that is a vendor (a
/// company reads its vendor's name on a share's invitation); and, to a
/// subject who reaches a vendor organization, any organization (a vendor
/// picks the company it shares with by name, ADR-0086 §Access). Anything
/// else answers `None`, as a tenant that is not there does.
#[async_trait::async_trait]
pub trait OrganizationDirectory: Send + Sync {
    /// Organization `org`'s name, as `reached`'s subject may see it; `None`
    /// when `org` is no organization of this installation (a workspace, a
    /// project, nothing) or not one the subject may see.
    async fn organization(&self, reached: &Reached, org: Uuid) -> anyhow::Result<Option<String>>;

    /// Tenant `tenant`'s name (an organization, a workspace, a project), as
    /// `reached`'s subject may see it; `None` when there is none, or not one
    /// the subject may see.
    async fn name_of(&self, reached: &Reached, tenant: Uuid) -> anyhow::Result<Option<String>>;

    /// Whether the caller is an owner of organization `org` (or a platform
    /// administrator).
    async fn is_owner(&self, ctx: &SecurityContext, org: Uuid) -> bool;
}

/// The organization a tenant belongs to, read as Studio, not as a caller:
/// what the audit's recorder files an event under (ADR-0092 D3), resolved
/// when the event is kept, so a deleted project's events still belong to
/// their company. Filled by the core's studio-organizations.
#[async_trait::async_trait]
pub trait OrganizationOf: Send + Sync {
    /// The organization `tenant` is, or hangs under (a workspace's, a
    /// project's); the platform's root tenant answers as itself. `None` when
    /// `tenant` is under no organization (it is gone, or never was one).
    async fn organization_of(&self, tenant: Uuid) -> anyhow::Result<Option<Uuid>>;
}

/// An organization's CI (ADR-0090 §3, §4) as a kit's gear starts a build
/// configuration from it. Filled by the core's studio-organizations.
#[async_trait::async_trait]
pub trait OrganizationCi: Send + Sync {
    /// The ADR-0089 `build_on` kind a project's build configuration starts
    /// from where `tenant` is (an organization, or a workspace or project
    /// under one), read as the caller: `environment` for Studio's own CI,
    /// `ci` (the repository's CI) for Gitea Actions. The organization's
    /// choice in force: one whose kit no longer applies reads as Studio's.
    /// `None` when the caller does not reach an organization there.
    async fn build_on_default(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Option<String>>;
}

/// A CI an organization may choose besides Studio's own (ADR-0090 §3),
/// contributed by the kit that brings it, from the kit's own module:
/// `inventory::submit! { CiKit { ci: "acme-ci", kit: "acme", build_on: "ci",
/// label: "Acme CI" } }`. The core names only its own CI (`studio`): the
/// other values, which kit must apply to the organization for each, where a
/// project's build then starts and what a person reads are the kits' words,
/// so the core names no kit.
pub struct CiKit {
    /// The value, as the organization's `ci` setting spells it.
    pub ci: &'static str,
    /// The slug of the kit that must apply to the organization.
    pub kit: &'static str,
    /// The ADR-0089 `build_on` kind a project's build configuration starts
    /// from while this CI is in force (`ci`: the repository's own CI).
    pub build_on: &'static str,
    /// What a person reads for it (`Acme CI`): a product's name, which the
    /// screens show as it is.
    pub label: &'static str,
}

inventory::collect!(CiKit);

/// Every CI the linked kits bring, sorted by value.
pub fn ci_kits() -> Vec<&'static CiKit> {
    let mut out: Vec<&'static CiKit> = inventory::iter::<CiKit>.into_iter().collect();
    out.sort_by_key(|c| c.ci);
    out
}

/// The kit CI `ci` needs, as the kit that brings it said; `None` when no
/// linked kit brings it.
pub fn ci_kit(ci: &str) -> Option<&'static str> {
    inventory::iter::<CiKit>
        .into_iter()
        .find(|c| c.ci == ci)
        .map(|c| c.kit)
}

/// The privilege that lets a role of an organization choose its CI
/// (ADR-0090 §3), registered by the kit that administers the organization's
/// builds and environments, from its own module:
/// `inventory::submit! { CiPrivilege { privilege: "widget.manage", kit: "acme" } }`.
/// The organization's owner and a platform administrator may choose without
/// it; while no kit that registers one is switched on, only they may.
pub struct CiPrivilege {
    /// The privilege, as the kit declares it ([`crate::access::Privilege`]).
    pub privilege: &'static str,
    /// The kit that registers it, by slug: it counts while that kit is on.
    pub kit: &'static str,
}

inventory::collect!(CiPrivilege);

/// Every [`CiPrivilege`] the linked kits register, switched on or off,
/// sorted by privilege.
pub fn ci_privileges() -> Vec<&'static CiPrivilege> {
    let mut out: Vec<&'static CiPrivilege> = inventory::iter::<CiPrivilege>.into_iter().collect();
    out.sort_by_key(|c| c.privilege);
    out
}

/// One project of an organization, with the workspace it sits in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgProject {
    pub id: Uuid,
    pub name: String,
    pub workspace_id: Uuid,
    pub workspace_name: String,
}

/// An organization's projects (ADR-0041 §1), walked by the core's
/// studio-organizations and nowhere else, published on the ClientHub
/// (`hub.get::<dyn ProjectsOf>()`).
#[async_trait::async_trait]
pub trait ProjectsOf: Send + Sync {
    /// Every project tenant of the organization `org`, with its workspace, in
    /// tree order. An error when the tree could not be listed: "none" is an
    /// answer, "could not tell" is not one.
    async fn projects_of(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> anyhow::Result<Vec<OrgProject>>;
}

/// The ClientHub scope [`OrgAuthority`] is published under
/// (`hub.get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))`).
pub const IDENTITY_INSTANCE_ID: &str = "cf.studio._.user_identity.v1~";

/// May the caller administer an organization: is one privilege theirs to use?
///
/// The administrative half of ADR-0019 §3, published by the core's
/// studio-user so a gear other than that one asks the same question the same
/// way, rather than re-deriving it from the access config and drifting from
/// it: the platform administrator, the organization's owner on any model, and
/// a holder of the privilege on the roles model.
///
/// Never the PDP's to answer. On the `tenant` model its clamp admits every
/// member, which is the widening this exists to prevent.
#[async_trait::async_trait]
pub trait OrgAuthority: Send + Sync + 'static {
    async fn may_administer(&self, ctx: &SecurityContext, org_id: Uuid, privilege: &str) -> bool;

    /// May the caller dispose of an organization -- delete it, or hand it
    /// over? Its owner, or a platform administrator; never a privilege
    /// (ADR-0019 §2).
    async fn may_dispose(&self, ctx: &SecurityContext, org_id: Uuid) -> bool;

    /// May the caller use what one member privilege names (`session.open`,
    /// `document.edit`) in an organization? On the roles model the privilege
    /// is needed, as for [`Self::may_administer`]; on the `tenant` model,
    /// which has no roles to hold it by, every active member may (ADR-0082).
    async fn may_use(&self, ctx: &SecurityContext, org_id: Uuid, privilege: &str) -> bool {
        self.may_administer(ctx, org_id, privilege).await
    }

    /// May the caller use a member privilege in one project of an
    /// organization? As [`Self::may_use`], and on the roles model a grant
    /// scoped to `project_id` that carries the privilege counts too (#1311:
    /// a person's access to one project). Provided as [`Self::may_use`], so
    /// an authority written before it answers for the organization.
    async fn may_use_in_project(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
        project_id: Uuid,
        privilege: &str,
    ) -> bool {
        let _ = project_id;
        self.may_use(ctx, org_id, privilege).await
    }

    /// Is the caller a platform administrator: does their person hold a
    /// membership of the platform's root? One spelling of the rule, the
    /// core's studio-user's, for a kit deciding what only a platform
    /// administrator may (a Git space's approval). Provided as `false`, so an
    /// authority written before it still builds and admits nobody.
    async fn may_administer_platform(&self, ctx: &SecurityContext) -> bool {
        let _ = ctx;
        false
    }
}

/// Read-only alias resolution: who a confirmed external identity (a GitHub
/// login) belongs to, among the people of one organization. Published by the
/// core's studio-user under [`IDENTITY_INSTANCE_ID`].
///
/// Deliberately narrow: a consumer may ask who a confirmed external identity
/// belongs to and nothing else. Writing an attribution is a self-service act
/// that needs the person's own `SecurityContext`, so it has no place on a
/// gear-to-gear interface.
///
/// Bounded by a proof: `reached` is the organization whose people are asked
/// about ([`Reached::tenant`]), and only its active members are answered. A
/// person of another organization is absent, as somebody nobody has proven
/// is.
#[async_trait::async_trait]
pub trait AliasResolver: Send + Sync + 'static {
    /// The active members of `reached`'s organization who confirmed
    /// `external_ids` of one `kind`, keyed by identifier.
    ///
    /// Identifiers with no confirmed alias, or one confirmed by somebody
    /// outside the organization, are absent from the map; read that as
    /// "nobody of ours has proven this one". Claims and suggestions are never
    /// returned: they attribute nothing, so a consumer must not be able to
    /// mistake one for an attribution (ADR-0012).
    async fn confirmed_owners(
        &self,
        reached: &Reached,
        kind: &str,
        external_ids: &[String],
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>>;

    /// The other way round: the confirmed identities of one `kind` each of
    /// `people` holds, keyed by person, for those of `people` who are active
    /// members of `reached`'s organization. A person holding none, or not a
    /// member, is absent. Confirmed only, for the same reason.
    async fn confirmed_identities(
        &self,
        reached: &Reached,
        kind: &str,
        people: &[String],
    ) -> anyhow::Result<std::collections::BTreeMap<String, Vec<String>>>;
}

/// Who is in an organization, for a gear that has to count or match them.
/// Published by the core's studio-user under [`IDENTITY_INSTANCE_ID`].
///
/// Membership is the authority for who belongs (ADR-0011 §2), and this is the
/// read of it that crosses a gear boundary. It hands out **active** members
/// only: a suspended membership grants nothing while it stands, so a headcount
/// that included it would count somebody who cannot open the project.
///
/// Deliberately not the members screen. That one returns names and emails and
/// is gated on `people.view`; this one exists for a count. The organization
/// is the proof's ([`Reached::tenant`]): a gear counts the people of an
/// organization its caller reaches, never of one it names.
#[async_trait::async_trait]
pub trait OrganizationRoster: Send + Sync + 'static {
    /// The active members of `reached`'s organization. An organization
    /// nobody belongs to (or a proof of a tenant that is no organization)
    /// answers with an empty list, which is a real answer; a failed read is
    /// an error, which is not.
    async fn active_members(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Vec<crate::overview::RosterMember>>;

    /// The names the profiles of `people` (person ids from
    /// [`Self::active_members`]) carry, for those who are active members of
    /// `reached`'s organization; a person whose profile has none, or who is
    /// not a member, is absent. For a screen that says who, never an
    /// address.
    async fn display_names(
        &self,
        _reached: &Reached,
        _people: &[String],
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        Ok(std::collections::BTreeMap::new())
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
///
/// Answered by the core's studio-user, published under
/// [`IDENTITY_INSTANCE_ID`]; moved here from it (which re-exports it) for
/// the delivery kit's crate (#1201).
#[async_trait::async_trait]
pub trait PersonResolver: Send + Sync + 'static {
    /// The caller's canonical user id, provisioning a person the first time this
    /// sign-in method is seen.
    ///
    /// Provisioning is safe here because the subject comes off a bearer the
    /// platform has already authenticated — this is the same act `/me` performs,
    /// made available to every gear instead of only to the profile screen.
    async fn resolve_caller(&self, ctx: &SecurityContext) -> anyhow::Result<String>;

    /// The person behind a sign-in method already recorded somewhere, or `None`
    /// when no login knows it.
    ///
    /// The migration seam: a column that stores a token subject (`created_by`,
    /// `requested_by`, an author id) can be read *as a person* through this
    /// without being rewritten. Never provisions — nobody has authenticated a
    /// subject read out of storage.
    async fn resolve_recorded_subject(&self, subject: &str) -> anyhow::Result<Option<String>>;

    /// The caller as [`Self::resolve_caller`] answers them, with the name
    /// their profile carries (`None` when it carries none): what a record of
    /// "who did this" shows a person instead of an id. Still the caller
    /// only, never a lookup of somebody else.
    async fn resolve_caller_named(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<(String, Option<String>)> {
        Ok((self.resolve_caller(ctx).await?, None))
    }
}

/// A member of one organization that an external account is attributed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributedMember {
    /// The canonical person id.
    pub person: String,
    /// The name their profile carries, when it carries one.
    pub display_name: Option<String>,
}

/// Which accounts on a provider are people of an organization.
///
/// What a screen about work in a repository needs to say "Bob" instead of
/// `bob-gh`: the login a pull request names, read as a member. Narrower than
/// the members screen on purpose — no address, no role, and only accounts
/// whose attribution is CONFIRMED (ADR-0012); a claim or a guess names nobody.
/// An account that belongs to somebody outside the organization, or to a
/// suspended member, is absent, which a caller reads as "not one of ours".
///
/// Bounded by a proof, as [`AliasResolver`] and [`OrganizationRoster`] are:
/// the organization is `reached`'s ([`Reached::tenant`]), one the caller was
/// shown to reach, never one a gear names.
#[async_trait::async_trait]
pub trait MemberAliases: Send + Sync + 'static {
    /// Active members of `reached`'s organization owning `external_ids` of
    /// `kind` (a provider key such as `github`), keyed by the identifier
    /// lowercased.
    async fn members_by_alias(
        &self,
        reached: &Reached,
        kind: &str,
        external_ids: &[String],
    ) -> anyhow::Result<std::collections::BTreeMap<String, AttributedMember>>;
}
