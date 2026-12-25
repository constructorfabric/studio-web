//! An organization's Studio access config: who holds which role in it.
//!
//! The document lives in account-management's tenant metadata under
//! `cf.studio.access.config.v1~`, and it is what the Studio PDP reads to decide
//! whether a caller holds a privilege (`studio_authz_plugin`). Three places in
//! this assembly used to carry their own copy of its shape — the directory that
//! writes the owner grant, the identity gear that asks whether somebody owns an
//! organization, and the PDP that evaluates it — which is three chances for the
//! written shape and the read shape to disagree about a field name nobody
//! notices until a grant silently stops matching.
//!
//! This module is the shape, the read and the write. The PDP keeps its own
//! deserialization for now: it also carries `roles` and privilege expansion,
//! and it sits on the authorization path where a refactor is not free. Folding
//! it in is worth doing once something else needs roles.
//!
//! **Membership is the authority for organization access (ADR-0011 §2); this
//! document is what the PDP happens to evaluate.** They are written together
//! and must not drift — which is the other reason for one writer rather than
//! three. Since ADR-0040 the owner grant has exactly one writer, studio-user,
//! and every grant it writes names the canonical person.

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::{Context, Result};
use gts::GtsTypeId;
use serde::Deserialize;
use studio_kit_ports::access::{Privilege, SeededRole};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The tenant-metadata type the access config is stored under.
pub const ACCESS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.access.config.v1~";

/// `subjectType` for a grant naming one person rather than a team.
const SUBJECT_MEMBER: &str = "member";
/// `scopeType` for a grant covering a whole organization.
const SCOPE_ORG: &str = "org";
/// `scopeType` for a grant covering one project of the organization.
const SCOPE_PROJECT: &str = "project";
/// The role key that makes somebody an owner.
pub const ROLE_OWNER: &str = "owner";
/// The role key an organization's administrator holds.
pub const ROLE_ADMIN: &str = "admin";

/// The core's own privileges (ADR-0019 §2): each `(resource type, action)`
/// question the PDP can be asked about what the core does, with where it
/// stands in the catalogue and the seeded roles that hold it besides the
/// owner. What a kit's gears ask, the kit declares
/// (`studio_kit_ports::access::Privilege`), and [`catalogue`] composes the
/// two.
///
/// `project.*` and `work.*` from the prototype's older catalogue are absent on
/// purpose: projects are account-management tenants (ADR-0010), so reaching one
/// is membership rather than a privilege, and an entry that must be granted to
/// everybody in order not to break them is worse than no entry.
const CORE_PRIVILEGES: [(&str, u16, &[SeededRole]); 14] = {
    use SeededRole::{Admin, Editor, Viewer};
    [
        ("people.view", 100, &[Admin, Editor, Viewer]),
        ("people.invite", 110, &[Admin]),
        ("people.manage", 120, &[Admin]),
        // Redefining the roles themselves: the owner's alone (ADR-0019 §2).
        ("access.manage", 200, &[]),
        ("connector.view", 300, &[Admin, Editor, Viewer]),
        ("connector.manage", 310, &[Admin]),
        ("secret.view", 400, &[Admin, Editor, Viewer]),
        ("secret.manage", 410, &[Admin]),
        ("session.open", 600, &[Admin, Editor]),
        // The domain model (ADR-0035): reading and writing its objects are row
        // questions the PDP answers; changing the model is administration.
        ("domain.view", 700, &[Admin, Editor, Viewer]),
        ("domain.edit", 710, &[Admin, Editor]),
        ("domain.model", 720, &[Admin]),
        // Kits an organization installs for itself (ADR-0069 §4): administration
        // asked of studio-user.
        ("kit.manage", 1000, &[Admin]),
        // Onboarding a customer organization for a vendor organization (#1311):
        // meaningful only where the organization is flagged a vendor.
        (ORGANIZATION_ONBOARD, 1100, &[Admin]),
    ]
};

/// Create a customer organization and invite its first owner, for an
/// organization flagged a vendor (#1311). Its holder gets nothing in the
/// organization they create.
pub const ORGANIZATION_ONBOARD: &str = "organization.onboard";

/// One privilege of the catalogue: the core's own, or one a switched-on kit
/// declares.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    /// `<resource>.<action>`.
    pub id: &'static str,
    /// Where it stands, lowest first.
    order: u16,
    /// The seeded roles that hold it, besides the owner.
    roles: &'static [SeededRole],
    /// The kit's declaration, for a kit's privilege; `None` for the core's.
    pub declared: Option<&'static Privilege>,
}

/// The privilege catalogue: the core's own privileges and those the kits
/// that are switched on in this deployment declare, in catalogue order.
///
/// A switched-off kit contributes nothing. A privilege two kits declare is
/// one entry while either is on; a kit's declaration of a core privilege
/// changes nothing.
pub(crate) fn catalogue() -> Vec<Entry> {
    compose(
        studio_kit_ports::access::declared_privileges(),
        crate::composition::kit_on,
    )
}

fn compose(
    declared: impl IntoIterator<Item = &'static Privilege>,
    kit_on: impl Fn(&str) -> bool,
) -> Vec<Entry> {
    let mut entries: Vec<Entry> = CORE_PRIVILEGES
        .iter()
        .map(|&(id, order, roles)| Entry {
            id,
            order,
            roles,
            declared: None,
        })
        .collect();
    let mut kits: Vec<&'static Privilege> =
        declared.into_iter().filter(|p| kit_on(p.kit)).collect();
    // Which of two declarations of one id stands for it does not depend on
    // the order the linker put them in.
    kits.sort_by_key(|p| (p.order, p.id, p.kit));
    for p in kits {
        if entries.iter().any(|e| e.id == p.id) {
            continue;
        }
        entries.push(Entry {
            id: p.id,
            order: p.order,
            roles: p.roles,
            declared: Some(p),
        });
    }
    entries.sort_by_key(|e| (e.order, e.id));
    entries
}

/// Every privilege the policy decision point understands in this deployment,
/// in catalogue order (ADR-0019 §2).
#[must_use]
pub fn privileges() -> Vec<&'static str> {
    catalogue().into_iter().map(|e| e.id).collect()
}

/// The kits' declarations of the privileges in the catalogue, in catalogue
/// order: what a screen calls each, in its kit's words.
#[must_use]
pub(crate) fn kit_privileges() -> Vec<&'static Privilege> {
    catalogue().into_iter().filter_map(|e| e.declared).collect()
}

/// Does a role with `privileges` carry `wanted`?
///
/// Exactly, or by implication for the domain model (ADR-0066 §8a): the model
/// holds every gear's records, so a role that may see any of them (any
/// `*.view`, `*.edit`, `*.manage`) may read domain objects, and one that may
/// change any of them (`*.edit`, `*.manage`) may write them. Which records a
/// person then reaches is still the gear's and the scope's to say. Without this
/// a custom role written before the records moved would see empty screens.
pub(crate) fn carries(privileges: &[String], wanted: &str) -> bool {
    let writes = |p: &String| p.ends_with(".edit") || p.ends_with(".manage");
    privileges.iter().any(|p| p == wanted)
        || match wanted {
            "domain.view" => privileges.iter().any(|p| p.ends_with(".view") || writes(p)),
            "domain.edit" => privileges
                .iter()
                .filter(|p| *p != "domain.model")
                .any(writes),
            _ => false,
        }
}

/// The role ladder a fresh organization is seeded with (ADR-0019 §2).
///
/// This is written into the document rather than supplied by whoever reads it.
/// The prototype fills the ladder in on read, in the browser, which means the
/// stored document never gains it — and a grant naming a role the document does
/// not contain carries nothing. See [`set_owner_grant`] for what that cost.
///
/// `owner` is seeded for editing, not for deciding: an owner's authority does
/// not depend on this array (ADR-0019 §7).
///
/// Composed from [`catalogue`], so it holds the switched-on kits' privileges
/// and no other kit's. An organization seeded while a kit is off keeps a
/// ladder without that kit's privileges when the kit is switched on later,
/// as it does a privilege a later release adds: its roles are its own to
/// edit.
pub(crate) fn default_roles() -> serde_json::Value {
    ladder(&catalogue())
}

/// The seeded ladder over `catalogue`: the owner holds every privilege, each
/// other role those its entries name.
fn ladder(catalogue: &[Entry]) -> serde_json::Value {
    let every: Vec<&'static str> = catalogue.iter().map(|e| e.id).collect();
    let held_by = |role: SeededRole| -> Vec<&'static str> {
        catalogue
            .iter()
            .filter(|e| e.roles.contains(&role))
            .map(|e| e.id)
            .collect()
    };
    serde_json::json!([
        { "key": ROLE_OWNER, "name": "Owner", "system": true, "privileges": every },
        { "key": ROLE_ADMIN, "name": "Admin", "system": true, "privileges": held_by(SeededRole::Admin) },
        { "key": SeededRole::Editor.key(), "name": "Editor", "system": true, "privileges": held_by(SeededRole::Editor) },
        { "key": SeededRole::Viewer.key(), "name": "Viewer", "system": true, "privileges": held_by(SeededRole::Viewer) },
    ])
}

/// The role an active membership of an organization carries in that
/// organization's access config, derived when a question is asked and never
/// written (a projection, so it cannot drift from the membership: a demotion
/// or a membership that ends takes it away on the next decision).
///
/// * `owner` → `owner`: what the stored owner grant already says.
/// * `admin` → `admin`: an organization's administrator administers it, as
///   the membership screen promises. On Dev an `admin` member held no grant,
///   and the `roles` model refused them every domain object.
/// * `member` → nothing. The `roles` model narrows on purpose: being a member
///   is not itself a grant (ADR-0019), and projecting `viewer` onto every
///   member would undo that for every organization that opted in. A member's
///   access stays what their explicit grants say.
///
/// A suspended membership projects nothing, and neither does any role this
/// list does not name.
#[must_use]
pub(crate) fn projected_role(
    membership_role: &str,
    membership_status: &str,
) -> Option<&'static str> {
    if membership_status != "active" {
        return None;
    }
    match membership_role {
        ROLE_OWNER => Some(ROLE_OWNER),
        ROLE_ADMIN => Some(ROLE_ADMIN),
        _ => None,
    }
}

/// Does a projected `role` carry `privilege`? An owner carries every one
/// (ADR-0019 §7). Any other role is read from the document's own ladder when
/// it defines the role — the organization decides what its administrators may
/// do — and from the default ladder when it does not, so a document written
/// before the ladder was seeded does not strip its administrators.
#[must_use]
pub(crate) fn projected_role_carries(
    defined: Option<&[String]>,
    role: &str,
    privilege: &str,
) -> bool {
    if role == ROLE_OWNER {
        return true;
    }
    match defined {
        Some(privileges) => carries(privileges, privilege),
        None => default_privileges(role).is_some_and(|p| carries(&p, privilege)),
    }
}

/// The privileges the default ladder gives `role`.
fn default_privileges(role: &str) -> Option<Vec<String>> {
    default_roles()
        .as_array()?
        .iter()
        .find(|r| r["key"] == role)
        .map(|r| {
            r["privileges"]
                .as_array()
                .map(|p| {
                    p.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        })
}

/// The `model` value that turns role evaluation on for an organization.
const MODEL_ROLES: &str = "roles";

/// The subset of the document this assembly writes and asks questions of.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccessConfig {
    #[serde(default)]
    model: String,
    #[serde(default)]
    roles: Vec<RoleDef>,
    #[serde(default)]
    grants: Vec<GrantDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct RoleDef {
    key: String,
    #[serde(default)]
    privileges: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GrantDef {
    #[serde(rename = "subjectType")]
    subject_type: String,
    #[serde(rename = "subjectId")]
    subject_id: String,
    #[serde(rename = "roleKey")]
    role_key: String,
    #[serde(rename = "scopeType")]
    scope_type: String,
    /// The project a `project`-scoped grant covers. Unread for `org` grants,
    /// whose scope is the document's own organization.
    #[serde(rename = "scopeId", default)]
    scope_id: Option<String>,
}

impl AccessConfig {
    /// Does the person behind `subjects` hold the organization-wide owner grant?
    ///
    /// `subjects` is every key of one person (`grant_keys_of`): the person id,
    /// which is what a grant names (ADR-0040 §5), and every sign-in subject of
    /// theirs, which is what a grant written before that names. Matching a
    /// single token subject would answer a question about a *login*: the same
    /// human, signed in the other way, would not be the owner.
    #[must_use]
    pub fn grants_ownership_to(&self, subjects: &[String]) -> bool {
        self.grants.iter().any(|g| {
            g.subject_type == SUBJECT_MEMBER
                && subjects.contains(&g.subject_id)
                && g.role_key == ROLE_OWNER
                && g.scope_type == SCOPE_ORG
        })
    }

    /// Has this organization opted into role-based access?
    ///
    /// Everything that exists today answers `false`, which is what keeps
    /// ADR-0019 releasable: a privilege can only ever *add* a way in, and only
    /// where somebody deliberately switched the model.
    #[must_use]
    pub fn is_roles_model(&self) -> bool {
        self.model == MODEL_ROLES
    }

    /// Does `subject` hold `privilege` across the whole organization?
    ///
    /// Only organization-scoped grants count. A project-scoped grant narrows
    /// which rows somebody may touch inside one project; it says nothing about
    /// administering the organization, and reading it as though it did would
    /// let a grant about one project decide who may change memberships.
    ///
    /// `subjects` is every grant key of one person — see
    /// [`Self::grants_ownership_to`] for why that is the unit of the question.
    #[must_use]
    pub fn grants_privilege_to(&self, subjects: &[String], privilege: &str) -> bool {
        self.grants.iter().any(|g| {
            g.subject_type == SUBJECT_MEMBER
                && subjects.contains(&g.subject_id)
                && g.scope_type == SCOPE_ORG
                && self.role_carries(&g.role_key, privilege)
        })
    }

    /// Does `subjects` hold `privilege` in project `project_id` by a grant
    /// scoped to that project? Organization-wide grants are
    /// [`Self::grants_privilege_to`]'s; this is the narrowing the PDP applies
    /// to a project-scoped grant, asked of one project (#1311).
    #[must_use]
    pub fn grants_privilege_on_project_to(
        &self,
        subjects: &[String],
        project_id: &str,
        privilege: &str,
    ) -> bool {
        self.grants.iter().any(|g| {
            g.subject_type == SUBJECT_MEMBER
                && subjects.contains(&g.subject_id)
                && g.scope_type == SCOPE_PROJECT
                && g.scope_id.as_deref().map(str::trim) == Some(project_id)
                && g.role_key != ROLE_OWNER
                && self.role_carries(&g.role_key, privilege)
        })
    }

    /// The role a member grant gives `subjects` on `project_id`, organization
    /// grants first: what a screen shows as a person's access to one project.
    /// `None` when no member grant places them there.
    pub fn role_on_project(&self, subjects: &[String], project_id: &str) -> Option<(&str, &str)> {
        let mine =
            |g: &&GrantDef| g.subject_type == SUBJECT_MEMBER && subjects.contains(&g.subject_id);
        self.grants
            .iter()
            .filter(mine)
            .find(|g| g.scope_type == SCOPE_ORG)
            .map(|g| (g.role_key.as_str(), SCOPE_ORG))
            .or_else(|| {
                self.grants
                    .iter()
                    .filter(mine)
                    .find(|g| {
                        g.scope_type == SCOPE_PROJECT
                            && g.scope_id.as_deref().map(str::trim) == Some(project_id)
                    })
                    .map(|g| (g.role_key.as_str(), SCOPE_PROJECT))
            })
    }

    /// The subjects a member grant places on `project_id`: every
    /// organization-wide grant, and every grant scoped to that project.
    ///
    /// The same set the prototype's project Team screen lists
    /// (`grantsForProject` in `people.tsx`): under the roles model a project's
    /// team is exactly who holds a role there. Team grants are left out, as
    /// they are there — a team is not a person.
    pub fn subjects_granted_on_project<'a>(
        &'a self,
        project_id: &'a str,
    ) -> impl Iterator<Item = &'a str> + 'a {
        self.grants
            .iter()
            .filter(move |g| {
                g.subject_type == SUBJECT_MEMBER
                    && (g.scope_type == SCOPE_ORG
                        || (g.scope_type == SCOPE_PROJECT
                            && g.scope_id.as_deref() == Some(project_id)))
            })
            .map(|g| g.subject_id.as_str())
    }

    /// Does a role an active membership projects ([`projected_role`]) carry
    /// `privilege` in this document?
    #[must_use]
    pub fn projected_role_carries(&self, role: &str, privilege: &str) -> bool {
        let defined = self
            .roles
            .iter()
            .find(|r| r.key == role)
            .map(|r| r.privileges.as_slice());
        projected_role_carries(defined, role, privilege)
    }

    /// Does the named role carry `privilege`?
    ///
    /// An owner's authority is definitional rather than looked up (ADR-0019 §7):
    /// a document whose `roles` array does not define `owner` — every document
    /// written before the ladder was seeded — would otherwise strip its owner of
    /// every privilege, `access.manage` included, leaving nobody able to repair
    /// it. The same rule holds in the PDP, and the two must not disagree.
    fn role_carries(&self, role_key: &str, privilege: &str) -> bool {
        role_key == ROLE_OWNER
            || self
                .roles
                .iter()
                .find(|r| r.key == role_key)
                .is_some_and(|r| carries(&r.privileges, privilege))
    }
}

/// Read an organization's effective access config.
///
/// Resolves through the ancestor chain, the same way the PDP sees it. A tenant
/// with no document of its own, or an unreadable one, reads as "no grants" —
/// which denies rather than permits.
pub async fn read(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    tenant_id: Uuid,
) -> AccessConfig {
    match am
        .resolve_metadata(ctx, tenant_id, GtsTypeId::new(ACCESS_METADATA_TYPE))
        .await
    {
        Ok(Some(entry)) => serde_json::from_value(entry.value).unwrap_or_default(),
        _ => AccessConfig::default(),
    }
}

/// Read an organization's access config, or `None` when it could not be read.
///
/// [`read`] folds a failed read into "no grants", which is right for a
/// decision: it denies. It is wrong for a count, where "nobody holds a grant"
/// and "nobody could tell me" must stay two answers. An organization with no
/// document at all is on the `tenant` model, which is a known answer, so it
/// reads as the default document rather than as `None`.
pub async fn try_read(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    tenant_id: Uuid,
) -> Option<AccessConfig> {
    match am
        .resolve_metadata(ctx, tenant_id, GtsTypeId::new(ACCESS_METADATA_TYPE))
        .await
    {
        Ok(Some(entry)) => serde_json::from_value(entry.value).ok(),
        Ok(None) => Some(AccessConfig::default()),
        Err(_) => None,
    }
}

/// Who an owner grant is for.
pub struct GrantSubject<'a> {
    /// What the grant names: the canonical person id (ADR-0040 §5).
    pub key: &'a str,
    /// What a screen shows for it — `subjectName` in the document.
    pub name: &'a str,
    /// Keys older writers named the same person by — their sign-in subjects.
    /// An owner grant on any of them is removed, whatever `owner` says, so the
    /// person ends up holding at most one, on `key`.
    pub legacy_keys: &'a [String],
}

/// Give a person the organization-wide owner grant, or take it away.
///
/// Idempotent: every matching grant is removed and, for an owner, one is
/// added back, so calling twice leaves one grant and calling with
/// `owner = false` leaves none.
///
/// studio-user is the only caller (ADR-0040 §2): the grant is a projection of
/// an active `owner` membership, and a second writer is how the two drifted.
/// The PDP and `may_administer` match it against the caller's grant keys —
/// the person id and every login — so a grant on the person is the person's
/// however they signed in.
pub async fn set_owner_grant(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    tenant_id: Uuid,
    tenant_name: &str,
    subject: &GrantSubject<'_>,
    owner: bool,
) -> Result<()> {
    let type_id = GtsTypeId::new(ACCESS_METADATA_TYPE);
    // Retry on a competing role edit by reapplying the owner change to its new document.
    for _ in 0..4 {
        let (mut config, version) = match am.get_metadata(ctx, tenant_id, type_id.clone()).await {
            Ok(entry) => (entry.value, entry.version),
            Err(CanonicalError::NotFound { .. }) => (
                serde_json::json!({ "model": "tenant", "roles": default_roles(), "grants": [] }),
                0,
            ),
            Err(error) => {
                return Err(anyhow::anyhow!(
                    "cannot read the organization's access config: {error}"
                ));
            }
        };
        update_owner_grant(&mut config, tenant_id, tenant_name, subject, owner)?;
        let input =
            UpsertMetadataRequest::new(type_id.clone(), config).with_expected_version(version);
        match am.upsert_metadata(ctx, tenant_id, input).await {
            Ok(_) => return Ok(()),
            Err(error) if is_metadata_version_mismatch(&error) => continue,
            Err(error) => {
                return Err(anyhow::anyhow!(
                    "cannot update the organization's owner grant: {error}"
                ));
            }
        }
    }
    anyhow::bail!("the organization's access config kept changing during the owner grant update")
}

pub(crate) fn is_metadata_version_mismatch(error: &CanonicalError) -> bool {
    matches!(error, CanonicalError::Aborted { ctx, .. } if ctx.reason == "METADATA_VERSION_MISMATCH")
}

fn update_owner_grant(
    config: &mut serde_json::Value,
    tenant_id: Uuid,
    tenant_name: &str,
    subject: &GrantSubject<'_>,
    owner: bool,
) -> Result<()> {
    let object = config
        .as_object_mut()
        .context("organization access config is not an object")?;

    // Backfill the ladder into a document written before it was seeded. A grant
    // naming a role the document does not define carries no privilege, so an
    // organization switching to the roles model with an empty `roles` array
    // would deny every role-gated request — `access.manage` among them, which
    // is the only way back. Writing the ladder here means the document is
    // repaired the next time anything touches its grants.
    let missing_roles = object
        .get("roles")
        .and_then(serde_json::Value::as_array)
        .is_none_or(Vec::is_empty);
    if missing_roles {
        object.insert("roles".to_owned(), default_roles());
    }
    let grants = object
        .entry("grants")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .context("organization access grants are not an array")?;

    grants.retain(|grant| {
        let field = |name: &str| grant.get(name).and_then(serde_json::Value::as_str);
        let names_them = field("subjectId")
            .is_some_and(|id| id == subject.key || subject.legacy_keys.iter().any(|k| k == id));
        field("subjectType") != Some(SUBJECT_MEMBER)
            || !names_them
            || field("scopeType") != Some(SCOPE_ORG)
            || field("roleKey") != Some(ROLE_OWNER)
    });
    if owner {
        grants.push(serde_json::json!({
            "id": Uuid::new_v4().to_string(),
            "subjectType": SUBJECT_MEMBER,
            "subjectId": subject.key,
            "subjectName": subject.name,
            "roleKey": ROLE_OWNER,
            "scopeType": SCOPE_ORG,
            "scopeId": tenant_id.to_string(),
            "scopeName": tenant_name,
        }));
    }

    Ok(())
}

/// Point every member grant of a document at the key `rekey` gives it.
///
/// `rekey` answers with the new key for a grant's `subjectId`, or `None` to
/// leave the grant alone — a subject nobody resolves, a team, a grant already
/// on its person. Returns how many grants changed, after dropping the
/// duplicates a rewrite produces (one person granted the same role on the same
/// scope through two logins is one grant once both name the person). Pure, so
/// the rule is a test.
pub fn rekey_member_grants(
    document: &mut serde_json::Value,
    rekey: &dyn Fn(&str) -> Option<String>,
) -> usize {
    let Some(grants) = document
        .get_mut("grants")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return 0;
    };
    let mut changed = 0;
    for grant in grants.iter_mut() {
        let field = |name: &str| grant.get(name).and_then(serde_json::Value::as_str);
        if field("subjectType") != Some(SUBJECT_MEMBER) {
            continue;
        }
        let Some(new_key) = field("subjectId").and_then(rekey) else {
            continue;
        };
        if field("subjectId") == Some(new_key.as_str()) {
            continue;
        }
        grant["subjectId"] = serde_json::Value::String(new_key);
        changed += 1;
    }
    let before = grants.len();
    let mut seen = std::collections::HashSet::new();
    grants.retain(|grant| {
        let field = |name: &str| {
            grant
                .get(name)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        seen.insert((
            field("subjectType"),
            field("subjectId"),
            field("roleKey"),
            field("scopeType"),
            // An org grant's scope is the document's own organization, whatever
            // its `scopeId` happens to say.
            if field("scopeType") == SCOPE_ORG {
                String::new()
            } else {
                field("scopeId")
            },
        ))
    });
    changed + (before - grants.len())
}

/// Rewrite one organization's own access config with [`rekey_member_grants`],
/// and write it back only when something changed.
///
/// `resolve` is asked once per distinct member `subjectId` in the document and
/// answers with the key that grant should carry, or `None` to leave it.
///
/// The organization's own document, not the resolved one: rekeying a document
/// inherited from an ancestor would copy the ancestor's grants into this
/// organization. An organization with no document of its own has nothing to
/// rekey.
pub async fn rekey_grants_in<F, Fut>(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    tenant_id: Uuid,
    resolve: F,
) -> Result<usize>
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = Result<Option<String>>>,
{
    let type_id = GtsTypeId::new(ACCESS_METADATA_TYPE);
    let (mut document, version) = match am.get_metadata(ctx, tenant_id, type_id.clone()).await {
        Ok(entry) => (entry.value, entry.version),
        Err(toolkit_canonical_errors::CanonicalError::NotFound { .. }) => return Ok(0),
        Err(error) => {
            return Err(anyhow::anyhow!(
                "cannot read the access config of {tenant_id}: {error}"
            ));
        }
    };
    let subjects: std::collections::BTreeSet<String> = document
        .get("grants")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|g| {
            g.get("subjectType").and_then(serde_json::Value::as_str) == Some(SUBJECT_MEMBER)
        })
        .filter_map(|g| g.get("subjectId").and_then(serde_json::Value::as_str))
        .map(str::to_owned)
        .collect();
    let mut keys = std::collections::HashMap::new();
    for subject in subjects {
        if let Some(key) = resolve(subject.clone()).await? {
            keys.insert(subject, key);
        }
    }
    let changed = rekey_member_grants(&mut document, &|s| keys.get(s).cloned());
    if changed > 0 {
        am.upsert_metadata(
            ctx,
            tenant_id,
            UpsertMetadataRequest::new(type_id, document).with_expected_version(version),
        )
        .await
        .map_err(|error| {
            anyhow::anyhow!("cannot write the access config of {tenant_id}: {error}")
        })?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_that_sees_or_changes_any_records_reaches_the_domain_model() {
        let p = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(carries(&p(&["widget.manage"]), "domain.view"));
        assert!(carries(&p(&["widget.manage"]), "domain.edit"));
        assert!(carries(&p(&["widget.view"]), "domain.view"));
        assert!(!carries(&p(&["widget.view"]), "domain.edit"));
        assert!(!carries(&p(&["domain.model"]), "domain.edit"));
        assert!(!carries(&p(&["session.open"]), "domain.view"));
        assert!(!carries(&p(&["people.view"]), "access.manage"));
    }

    #[test]
    fn a_rekey_moves_member_grants_and_folds_what_becomes_the_same() {
        let mut doc = serde_json::json!({ "grants": [
            { "subjectType": "member", "subjectId": "login-a", "roleKey": "owner", "scopeType": "org", "scopeId": "x" },
            { "subjectType": "member", "subjectId": "login-b", "roleKey": "owner", "scopeType": "org", "scopeId": "y" },
            { "subjectType": "member", "subjectId": "person", "roleKey": "viewer", "scopeType": "org" },
            { "subjectType": "team", "subjectId": "login-a", "roleKey": "viewer", "scopeType": "org" },
        ]});
        let rekey = |s: &str| matches!(s, "login-a" | "login-b").then(|| "person".to_owned());
        // Two rewritten, and one of them is now the other's duplicate — an org
        // grant's scope is the document's organization, whatever `scopeId` says.
        assert_eq!(rekey_member_grants(&mut doc, &rekey), 3);
        let grants = doc["grants"].as_array().unwrap();
        assert_eq!(grants.len(), 3);
        assert_eq!(grants[0]["subjectId"], "person");
        assert_eq!(grants[1]["roleKey"], "viewer");
        assert_eq!(grants[2]["subjectType"], "team", "a team is not a person");
        assert_eq!(rekey_member_grants(&mut doc, &rekey), 0, "idempotent");
    }

    #[test]
    fn a_document_without_grants_rekeys_nothing() {
        let mut doc = serde_json::json!({ "model": "tenant" });
        assert_eq!(rekey_member_grants(&mut doc, &|_| Some("p".to_owned())), 0);
    }

    /// One login, the way every caller looked before a person could have two.
    fn one(subject: &str) -> Vec<String> {
        vec![subject.to_owned()]
    }

    fn config(json: serde_json::Value) -> AccessConfig {
        serde_json::from_value(json).expect("valid access config")
    }

    #[test]
    fn an_org_scoped_owner_grant_is_ownership() {
        let cfg = config(serde_json::json!({
            "grants": [{
                "subjectType": "member", "subjectId": "ada",
                "roleKey": "owner", "scopeType": "org"
            }]
        }));
        assert!(cfg.grants_ownership_to(&one("ada")));
        assert!(!cfg.grants_ownership_to(&one("bob")));
    }

    #[test]
    fn a_grant_that_differs_in_any_field_is_not_ownership() {
        // Each of these is one field away from the real thing, and each of them
        // is a way the write side and the read side could quietly disagree.
        for grant in [
            serde_json::json!({"subjectType": "team", "subjectId": "ada", "roleKey": "owner", "scopeType": "org"}),
            serde_json::json!({"subjectType": "member", "subjectId": "ada", "roleKey": "admin", "scopeType": "org"}),
            serde_json::json!({"subjectType": "member", "subjectId": "ada", "roleKey": "owner", "scopeType": "project"}),
        ] {
            let cfg = config(serde_json::json!({ "grants": [grant] }));
            assert!(!cfg.grants_ownership_to(&one("ada")));
        }
    }

    #[test]
    fn a_document_with_no_grants_denies() {
        assert!(!AccessConfig::default().grants_ownership_to(&one("ada")));
        assert!(!config(serde_json::json!({})).grants_ownership_to(&one("ada")));
    }

    /* ── Holding a privilege (ADR-0019 §2, §3) ── */

    fn roles_doc(grants: serde_json::Value) -> AccessConfig {
        config(serde_json::json!({
            "model": "roles", "roles": default_roles(), "grants": grants
        }))
    }

    fn grant(subject: &str, role: &str, scope: &str) -> serde_json::Value {
        serde_json::json!({
            "subjectType": "member", "subjectId": subject,
            "roleKey": role, "scopeType": scope
        })
    }

    /// The property that makes this releasable: every organization that exists
    /// is on the `tenant` model, and there a privilege opens nothing. Ownership
    /// stays the only way in, exactly as before ADR-0019.
    #[test]
    fn the_tenant_model_grants_no_privilege_however_the_roles_read() {
        let cfg = config(serde_json::json!({
            "model": "tenant",
            "roles": default_roles(),
            "grants": [grant("ada", "admin", "org")],
        }));
        assert!(!cfg.is_roles_model());
        assert!(!cfg.grants_ownership_to(&one("ada")));
    }

    #[test]
    fn an_admin_on_the_roles_model_holds_people_manage_but_not_access_manage() {
        let cfg = roles_doc(serde_json::json!([grant("ada", "admin", "org")]));
        assert!(cfg.is_roles_model());
        assert!(cfg.grants_privilege_to(&one("ada"), "people.manage"));
        assert!(cfg.grants_privilege_to(&one("ada"), "people.invite"));
        assert!(
            !cfg.grants_privilege_to(&one("ada"), "access.manage"),
            "ADR-0011 §7: a role is denied operations outside its privilege set"
        );
    }

    #[test]
    fn a_viewer_holds_reads_and_nothing_that_writes() {
        let cfg = roles_doc(serde_json::json!([grant("ada", "viewer", "org")]));
        assert!(cfg.grants_privilege_to(&one("ada"), "people.view"));
        for privilege in ["people.manage", "people.invite", "access.manage"] {
            assert!(
                !cfg.grants_privilege_to(&one("ada"), privilege),
                "a viewer was allowed {privilege}"
            );
        }
    }

    /// ADR-0019 §7 again, from the other side of the assembly: the gear and the
    /// PDP must not disagree about what an owner holds.
    #[test]
    fn an_owner_holds_every_privilege_even_when_the_ladder_is_missing() {
        let cfg = config(serde_json::json!({
            "model": "roles",
            "roles": [],
            "grants": [grant("ada", "owner", "org")],
        }));
        for privilege in privileges() {
            assert!(
                cfg.grants_privilege_to(&one("ada"), privilege),
                "an owner was denied {privilege} because the document omits the role"
            );
        }
    }

    #[test]
    fn a_project_is_granted_to_org_wide_grants_and_its_own_only() {
        let cfg = roles_doc(serde_json::json!([
            grant("ada", "owner", "org"),
            { "subjectType": "member", "subjectId": "bob", "roleKey": "editor",
              "scopeType": "project", "scopeId": "p1" },
            { "subjectType": "member", "subjectId": "cy", "roleKey": "editor",
              "scopeType": "project", "scopeId": "p2" },
            { "subjectType": "team", "subjectId": "t", "roleKey": "editor",
              "scopeType": "project", "scopeId": "p1" },
        ]));
        let on = |p: &'static str| cfg.subjects_granted_on_project(p).collect::<Vec<_>>();
        assert_eq!(on("p1"), vec!["ada", "bob"]);
        assert_eq!(on("p2"), vec!["ada", "cy"]);
        assert_eq!(on("p3"), vec!["ada"]);
    }

    /// A project grant with no `scopeId` names no project, so it covers none.
    #[test]
    fn a_project_grant_without_a_scope_id_covers_no_project() {
        let cfg = roles_doc(serde_json::json!([grant("bob", "editor", "project")]));
        assert_eq!(cfg.subjects_granted_on_project("p1").count(), 0);
    }

    /// A grant about one project is not authority over the organization.
    #[test]
    fn a_project_scoped_grant_does_not_administer_the_organization() {
        let cfg = roles_doc(serde_json::json!([grant("ada", "admin", "project")]));
        assert!(!cfg.grants_privilege_to(&one("ada"), "people.manage"));
    }

    #[test]
    fn a_member_with_no_grant_holds_nothing() {
        let cfg = roles_doc(serde_json::json!([grant("bob", "admin", "org")]));
        assert!(!cfg.grants_privilege_to(&one("ada"), "people.manage"));
    }

    /// The defect this set exists to close (ADR-0023 follow-up 2). A grant
    /// records whichever login was in front of whoever wrote it. Ada owns the
    /// organization; she also signs in with GitHub. Asked about that login
    /// alone, she is not the owner of the place she owns.
    #[test]
    fn an_owner_is_the_owner_whichever_way_they_signed_in() {
        let cfg = config(serde_json::json!({
            "grants": [grant("ada-keycloak", "owner", "org")]
        }));
        let both = vec!["ada-github".to_owned(), "ada-keycloak".to_owned()];

        assert!(cfg.grants_ownership_to(&both));
        assert!(
            !cfg.grants_ownership_to(&one("ada-github")),
            "this is the old behaviour, kept here to say what changed"
        );
        assert!(cfg.grants_ownership_to(&one("ada-keycloak")));
    }

    /// The set is one person's logins, never a way to borrow somebody else's.
    #[test]
    fn another_persons_login_in_the_set_grants_nothing() {
        let cfg = config(serde_json::json!({
            "grants": [grant("bob", "owner", "org")]
        }));
        assert!(!cfg.grants_ownership_to(&["ada-github".to_owned(), "ada-keycloak".to_owned()]));
    }

    #[test]
    fn a_privilege_follows_the_person_too() {
        let cfg = roles_doc(serde_json::json!([grant("ada-keycloak", "admin", "org")]));
        let both = vec!["ada-github".to_owned(), "ada-keycloak".to_owned()];
        assert!(cfg.grants_privilege_to(&both, "people.manage"));
        assert!(!cfg.grants_privilege_to(&both, "access.manage"));
    }

    /// The ladder is what a grant's `roleKey` is resolved against, so every key
    /// the writer can produce has to exist in it.
    #[test]
    fn the_seeded_ladder_defines_the_role_the_owner_grant_names() {
        let roles = default_roles();
        let keys: Vec<&str> = roles
            .as_array()
            .expect("the ladder is an array")
            .iter()
            .map(|r| r["key"].as_str().expect("a role has a key"))
            .collect();
        assert!(
            keys.contains(&ROLE_OWNER),
            "set_owner_grant writes roleKey {ROLE_OWNER}, and the ladder must define it"
        );
        assert_eq!(keys, [ROLE_OWNER, "admin", "editor", "viewer"]);
    }

    /// ADR-0019 §2: an administrator runs the organization; redefining the
    /// roles themselves is the one thing that decides who may do any of it.
    #[test]
    fn admin_holds_everything_except_redefining_access() {
        let roles = default_roles();
        let held = |key: &str| -> Vec<String> {
            roles
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["key"] == key)
                .expect("role present")["privileges"]
                .as_array()
                .expect("privileges is an array")
                .iter()
                .map(|p| p.as_str().expect("a privilege is a string").to_owned())
                .collect()
        };

        let owner = held(ROLE_OWNER);
        assert_eq!(
            owner.len(),
            privileges().len(),
            "the owner ladder is the whole catalogue"
        );

        let admin = held("admin");
        assert!(!admin.contains(&"access.manage".to_owned()));
        assert!(admin.contains(&"people.manage".to_owned()));
        assert_eq!(admin.len(), privileges().len() - 1);

        let viewer = held("viewer");
        let reads: Vec<String> = privileges()
            .into_iter()
            .filter(|p| p.ends_with(".view"))
            .map(str::to_owned)
            .collect();
        assert_eq!(viewer, reads, "a viewer holds the reads and nothing else");
        assert!(!viewer.is_empty());
    }

    /// Both guards below were a TypeScript test that PARSED THIS FILE with a
    /// regular expression, because the portal kept a second copy of the
    /// catalogue. The copy is gone — the portal reads
    /// `GET /studio-organizations/v1/access-catalogue` — so the rules come
    /// home to the side that owns them.
    #[test]
    fn no_role_in_the_ladder_names_a_privilege_that_does_not_exist() {
        // A role naming an unknown privilege is not a compile error and not a
        // runtime one: the PDP simply never matches it, and the role silently
        // carries less than it says.
        for role in default_roles().as_array().expect("the ladder is an array") {
            let key = role["key"].as_str().expect("a role has a key");
            for privilege in role["privileges"].as_array().expect("an array") {
                let id = privilege.as_str().expect("a privilege is a string");
                assert!(
                    privileges().contains(&id),
                    "role {key} names unknown privilege {id}"
                );
            }
        }
    }

    #[test]
    fn the_catalogue_names_nothing_the_product_retired() {
        // Projects are account-management tenants (ADR-0010), so reaching one
        // is membership; `studio-project` — the gear "Works" belonged to — is
        // gone. A privilege for either would have to be granted to everybody
        // in order not to break them, which is worse than no privilege.
        for id in privileges() {
            assert!(
                !id.starts_with("project.") && !id.starts_with("work."),
                "{id} names a retired resource"
            );
        }
    }

    #[test]
    fn every_privilege_is_a_resource_and_an_action() {
        // The shape the PDP splits on. An id with no dot, or with two, is not
        // a question anybody can be asked.
        for id in privileges() {
            assert_eq!(
                id.split('.').count(),
                2,
                "{id} is not `<resource>.<action>`"
            );
        }
    }

    /* ── Membership projected into the document ── */

    #[test]
    fn an_active_admin_or_owner_membership_projects_its_role_and_nothing_else_does() {
        assert_eq!(projected_role("admin", "active"), Some(ROLE_ADMIN));
        assert_eq!(projected_role("owner", "active"), Some(ROLE_OWNER));
        assert_eq!(projected_role("member", "active"), None);
        assert_eq!(projected_role("admin", "suspended"), None);
        assert_eq!(projected_role("steward", "active"), None);
    }

    #[test]
    fn a_projected_admin_reads_the_documents_ladder_and_the_default_without_one() {
        let defined: AccessConfig = serde_json::from_value(serde_json::json!({
            "model": "roles",
            "roles": [{ "key": "admin", "privileges": ["people.view"] }],
        }))
        .unwrap();
        assert!(defined.projected_role_carries(ROLE_ADMIN, "people.view"));
        assert!(
            !defined.projected_role_carries(ROLE_ADMIN, "connector.manage"),
            "the organization's own ladder decides what its administrators may do"
        );
        let legacy: AccessConfig =
            serde_json::from_value(serde_json::json!({ "model": "roles" })).unwrap();
        assert!(legacy.projected_role_carries(ROLE_ADMIN, "domain.edit"));
        assert!(
            !legacy.projected_role_carries(ROLE_ADMIN, "access.manage"),
            "the default admin does not manage access"
        );
        assert!(legacy.projected_role_carries(ROLE_OWNER, "access.manage"));
    }

    /* ── The kits' privileges (ADR-0079 §4) ── */

    static WIDGET_VIEW: Privilege = Privilege {
        kit: "fixture-kit",
        id: "widget.view",
        order: 950,
        roles: &[SeededRole::Admin, SeededRole::Viewer],
        group: "Widgets",
        label: "View widgets",
    };
    static WIDGET_MANAGE: Privilege = Privilege {
        kit: "fixture-kit",
        id: "widget.manage",
        order: 960,
        roles: &[SeededRole::Admin],
        group: "Widgets",
        label: "Manage widgets",
    };
    static WIDGET_MANAGE_TOO: Privilege = Privilege {
        kit: "another-fixture-kit",
        id: "widget.manage",
        order: 960,
        roles: &[SeededRole::Admin],
        group: "Widgets",
        label: "Manage widgets",
    };
    static GADGET_EDIT: Privilege = Privilege {
        kit: "another-fixture-kit",
        id: "gadget.edit",
        order: 150,
        roles: &[SeededRole::Admin, SeededRole::Editor],
        group: "Gadgets",
        label: "Edit gadgets",
    };
    static PEOPLE_VIEW_AGAIN: Privilege = Privilege {
        kit: "fixture-kit",
        id: "people.view",
        order: 5,
        roles: &[],
        group: "People",
        label: "See everybody",
    };

    fn ids(catalogue: &[Entry]) -> Vec<&'static str> {
        catalogue.iter().map(|e| e.id).collect()
    }

    fn held_by(ladder: &serde_json::Value, key: &str) -> Vec<String> {
        ladder
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["key"] == key)
            .unwrap()["privileges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn the_core_alone_has_its_own_privileges_and_no_kits() {
        let core = compose(std::iter::empty(), |_| true);
        assert_eq!(ids(&core).len(), CORE_PRIVILEGES.len());
        assert!(core.iter().all(|e| e.declared.is_none()));
        let ladder = ladder(&core);
        assert_eq!(held_by(&ladder, ROLE_OWNER).len(), CORE_PRIVILEGES.len());
        assert_eq!(
            held_by(&ladder, ROLE_ADMIN).len(),
            CORE_PRIVILEGES.len() - 1,
            "the admin holds every core privilege but access.manage"
        );
    }

    #[test]
    fn a_switched_on_kits_privileges_stand_where_it_says_held_by_the_roles_it_names() {
        let catalogue = compose([&WIDGET_VIEW, &WIDGET_MANAGE, &GADGET_EDIT], |_| true);
        let ids = ids(&catalogue);
        let at = |id: &str| ids.iter().position(|i| *i == id).unwrap();
        assert!(at("people.manage") < at("gadget.edit") && at("gadget.edit") < at("access.manage"));
        assert!(at("domain.model") < at("widget.view") && at("widget.view") < at("widget.manage"));
        assert!(at("widget.manage") < at("kit.manage"));
        assert_eq!(ids.len(), CORE_PRIVILEGES.len() + 3);

        let ladder = ladder(&catalogue);
        assert!(held_by(&ladder, ROLE_OWNER).contains(&"widget.manage".to_owned()));
        assert!(held_by(&ladder, ROLE_ADMIN).contains(&"widget.manage".to_owned()));
        assert!(held_by(&ladder, "viewer").contains(&"widget.view".to_owned()));
        assert!(!held_by(&ladder, "viewer").contains(&"widget.manage".to_owned()));
        assert!(held_by(&ladder, "editor").contains(&"gadget.edit".to_owned()));
        assert!(!held_by(&ladder, "editor").contains(&"widget.view".to_owned()));
        let declared: Vec<&str> = catalogue
            .iter()
            .filter_map(|e| e.declared)
            .map(|p| p.label)
            .collect();
        assert_eq!(declared, ["Edit gadgets", "View widgets", "Manage widgets"]);
    }

    #[test]
    fn a_switched_off_kit_contributes_nothing() {
        let catalogue = compose([&WIDGET_VIEW, &WIDGET_MANAGE, &GADGET_EDIT], |kit| {
            kit != "fixture-kit"
        });
        let ids = ids(&catalogue);
        assert!(!ids.contains(&"widget.view") && !ids.contains(&"widget.manage"));
        assert!(ids.contains(&"gadget.edit"));
        let ladder = ladder(&catalogue);
        for role in [ROLE_OWNER, ROLE_ADMIN, "editor", "viewer"] {
            assert!(
                held_by(&ladder, role)
                    .iter()
                    .all(|p| !p.starts_with("widget.")),
                "{role} holds a switched-off kit's privilege"
            );
        }
    }

    #[test]
    fn a_privilege_two_kits_declare_is_one_entry_while_either_is_on() {
        let both = compose([&WIDGET_MANAGE, &WIDGET_MANAGE_TOO], |_| true);
        assert_eq!(
            ids(&both).iter().filter(|i| **i == "widget.manage").count(),
            1
        );
        let one = compose([&WIDGET_MANAGE, &WIDGET_MANAGE_TOO], |kit| {
            kit == "another-fixture-kit"
        });
        assert!(ids(&one).contains(&"widget.manage"));
        let none = compose([&WIDGET_MANAGE, &WIDGET_MANAGE_TOO], |_| false);
        assert!(!ids(&none).contains(&"widget.manage"));
    }

    #[test]
    fn a_kit_does_not_redeclare_a_core_privilege() {
        let catalogue = compose([&PEOPLE_VIEW_AGAIN], |_| true);
        assert_eq!(ids(&catalogue), ids(&compose(std::iter::empty(), |_| true)));
        assert!(held_by(&ladder(&catalogue), "viewer").contains(&"people.view".to_owned()));
        assert!(catalogue.iter().all(|e| e.declared.is_none()));
    }

    /// What the linked kits declare, checked where the core composes it.
    #[test]
    fn the_linked_kits_declare_their_privileges_alike_and_none_of_the_cores() {
        let linked = crate::composition::known_kits();
        let declared: Vec<&Privilege> = studio_kit_ports::access::declared_privileges().collect();
        for p in &declared {
            assert!(
                linked.contains(p.kit),
                "{} is declared by {}, which this build does not link",
                p.id,
                p.kit
            );
            assert!(
                CORE_PRIVILEGES.iter().all(|(id, _, _)| *id != p.id),
                "{} redeclares the core's {}",
                p.kit,
                p.id
            );
            assert!(
                !p.label.is_empty() && !p.group.is_empty(),
                "{} has no words",
                p.id
            );
            for q in &declared {
                if p.id == q.id {
                    assert!(
                        p.order == q.order
                            && p.roles == q.roles
                            && p.group == q.group
                            && p.label == q.label,
                        "{} and {} declare {} differently",
                        p.kit,
                        q.kit,
                        p.id
                    );
                }
            }
        }
    }
}
