//! Platform administrators, managed inside Studio (ADR-0018, Amendment 1).
//!
//! A platform administrator is a person with an active membership of the
//! platform root (ADR-0018 §3). There are two ways to become one:
//!
//! - **installation**: the deployment names their sign-in subjects
//!   (`STUDIO_PLATFORM_ADMINS`, the chart's `backend.platformAdmins`), and the
//!   membership is seeded at every start. Only that list is seeded, so a
//!   membership given or taken here is never undone by a restart;
//! - **granted**: another platform administrator made them one here, through
//!   the Admin screen, REST or MCP. Who granted it and when is kept beside the
//!   membership (`identity_platform_admin_grant`, `m0010`).
//!
//! Revoking is for granted administrators only: an installation administrator
//! would be seeded again at the next start, so the refusal says to take them
//! out of the configuration, restart, and revoke them here (a start only adds
//! memberships, so the one they had stays until it is revoked). The last
//! administrator is never revoked, which also keeps the one person left from
//! revoking themselves; two revokes racing on different replicas are caught by
//! a second look after the change, which puts the membership back.
//!
//! The rules live in [`PlatformAdmins`]; the root's memberships are reached
//! through [`RootMembers`] (the identity service) and the grants through
//! [`AdminGrantStore`], so the rules are tested without a database or an
//! identity provider. Every grant and revoke, refusals included, is an audit
//! event, written ahead of the change: where the edition guarantees the audit
//! and the attempt is not kept, nothing changes (ADR-0092 D2).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use sea_orm::{ColumnTrait, Condition, EntityTrait};
use time::OffsetDateTime;
use toolkit_db::secure::{SecureDeleteExt, SecureEntityExt, SecureInsertExt};
use toolkit_security::{AccessScope, SecurityContext};

use super::entity::{self, ROOT_TENANT};
use super::platform_access::Caller;
use super::service::{IdentityService, PLATFORM_ROOT_TENANT_ID, PROVIDER_KEYCLOAK};
use crate::audit::{Attempt, Audit, AuditEvent, AuditUnavailable};

/// The gear these records belong to, as audit events name it.
const GEAR: &str = "studio-user";

/// Somebody was made a platform administrator inside Studio.
pub const PLATFORM_ADMIN_GRANTED: &str = "platform_admin.granted";
/// A platform administrator made one inside Studio stopped being one.
pub const PLATFORM_ADMIN_REVOKED: &str = "platform_admin.revoked";

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: PLATFORM_ADMIN_GRANTED,
        gate: crate::audit::Gate::Gated,
        routes: &["POST /studio-user/v1/platform/administrators"],
        detail: &["via", "unchanged"],
        summary: "A platform administrator made a person a platform administrator.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: PLATFORM_ADMIN_REVOKED,
        gate: crate::audit::Gate::Gated,
        routes: &["DELETE /studio-user/v1/platform/administrators/{person_id}"],
        detail: &[],
        summary: "A platform administrator took a person's platform administration away.",
    }
}

/// Named in the installation's configuration, seeded at every start.
pub const SOURCE_INSTALLATION: &str = "installation";
/// Made an administrator inside Studio by another administrator.
pub const SOURCE_GRANTED: &str = "granted";

/// `PLATFORM_ADMIN_REQUIRED`: only a platform administrator manages them.
pub const PLATFORM_ADMIN_REQUIRED: &str = "PLATFORM_ADMIN_REQUIRED";
/// `LAST_PLATFORM_ADMIN`: the installation would have nobody to administer it.
pub const LAST_PLATFORM_ADMIN: &str = "LAST_PLATFORM_ADMIN";
/// `PLATFORM_ADMIN_FROM_INSTALLATION`: the configuration names them.
pub const PLATFORM_ADMIN_FROM_INSTALLATION: &str = "PLATFORM_ADMIN_FROM_INSTALLATION";

/// One platform administrator, as the list shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformAdmin {
    /// The canonical person id (ADR-0025).
    pub person_id: String,
    /// Their sign-in subjects in Studio's realm.
    pub subjects: Vec<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    /// [`SOURCE_INSTALLATION`] or [`SOURCE_GRANTED`].
    pub source: &'static str,
    /// The person who granted it; `None` for an installation administrator,
    /// and for a membership of the root written before grants were kept.
    pub granted_by: Option<String>,
    /// When it was granted, with `granted_by`.
    pub granted_at_epoch_ms: Option<i64>,
    /// When their membership of the root was first written.
    pub since_epoch_ms: i64,
}

impl PlatformAdmin {
    /// Whether the list may offer to revoke them.
    pub fn revocable(&self) -> bool {
        self.source == SOURCE_GRANTED
    }
}

/// One active member of the platform root, as the identity records know them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootMember {
    pub person_id: String,
    /// Their sign-in subjects in Studio's realm.
    pub subjects: Vec<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub since_epoch_ms: i64,
}

/// Who made a person an administrator inside Studio, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminGrant {
    pub person_id: String,
    pub granted_by: String,
    pub granted_at_epoch_ms: i64,
}

/// Who is to be made an administrator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A canonical person id.
    Person(String),
    /// A sign-in subject of Studio's realm, as All identities lists them. A
    /// realm user who has never opened Studio is provisioned as a person, as
    /// the installation's seed does.
    Subject(String),
    /// An address the identity provider verified for somebody who has signed
    /// in at least once.
    Email(String),
    /// None of them, or more than one: refused, and the refusal audited.
    Unclear,
}

impl Target {
    /// How the person was named, as the audit records it (never the address).
    pub fn via(&self) -> &'static str {
        match self {
            Self::Person(_) => "person",
            Self::Subject(_) => "subject",
            Self::Email(_) => "email",
            Self::Unclear => "unclear",
        }
    }
}

/// Why a request is refused.
#[derive(Debug)]
pub enum Refusal {
    /// The caller is not a platform administrator.
    Forbidden,
    /// The request itself is wrong.
    Invalid(String),
    /// Nobody to act on; the text says what to do instead.
    NotFound(String),
    /// Revoking them would leave the installation with no administrator.
    LastAdministrator,
    /// The installation's configuration names them; a revoke would be undone
    /// at the next start.
    Installation,
    /// The edition guarantees the audit and the change's attempt was not kept
    /// (ADR-0092 D2): nothing changed.
    AuditUnavailable(AuditUnavailable),
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for Refusal {
    fn from(e: anyhow::Error) -> Self {
        Self::Internal(e)
    }
}

impl Refusal {
    /// What a person reads, and what the audit keeps as the refusal's reason.
    pub fn message(&self) -> String {
        match self {
            Self::Forbidden => {
                "only a platform administrator manages platform administrators".to_owned()
            }
            Self::Invalid(why) | Self::NotFound(why) => why.clone(),
            Self::LastAdministrator => "this is the installation's last platform administrator; \
                 make somebody else one first"
                .to_owned(),
            Self::Installation => "this administrator is named in the installation's \
                 configuration (STUDIO_PLATFORM_ADMINS, the chart's backend.platformAdmins) and is \
                 made an administrator again at every start; remove them there, restart the \
                 backend, then revoke them here while another administrator remains"
                .to_owned(),
            Self::AuditUnavailable(unavailable) => unavailable.detail(),
            Self::Internal(e) => format!("{e:#}"),
        }
    }
}

/// The platform root's memberships and the people behind them: the identity
/// service.
#[async_trait]
pub(crate) trait RootMembers: Send + Sync {
    /// Every active member of the platform root.
    async fn members(&self) -> Result<Vec<RootMember>>;
    /// The canonical id of the person by this id, following a merge; `None`
    /// when there is nobody by it.
    async fn canonical_person(&self, person_id: &str) -> Result<Option<String>>;
    /// The person behind a sign-in subject of Studio's realm, when Studio
    /// knows them. Writes nothing.
    async fn person_of_subject(&self, subject: &str) -> Result<Option<String>>;
    /// Whether Studio's realm has a user by this subject. Writes nothing.
    async fn realm_has(&self, subject: &str) -> Result<bool>;
    /// The person for a user of the realm who never opened Studio, provisioned.
    async fn provision(&self, subject: &str) -> Result<String>;
    /// The people with a sign-in whose identity provider verified `email`.
    async fn people_with_verified_email(&self, email: &str) -> Result<Vec<String>>;
    /// Write their membership of the root.
    async fn add(&self, person_id: &str) -> Result<()>;
    /// End their membership of the root.
    async fn remove(&self, person_id: &str) -> Result<()>;
}

/// Where the grants are kept.
#[async_trait]
pub(crate) trait AdminGrantStore: Send + Sync {
    async fn grants(&self) -> Result<Vec<AdminGrant>>;
    /// Keep `grant`, replacing an earlier one for the same person.
    async fn put(&self, grant: &AdminGrant) -> Result<()>;
    async fn remove(&self, person_id: &str) -> Result<()>;
}

/// Who a target names, before anything is written.
enum Named {
    Person(String),
    /// A user of the realm who never opened Studio: provisioned once the
    /// grant's attempt is kept.
    NewSubject(String),
}

/// The rules, over the root's memberships, the grants and the audit.
pub struct PlatformAdmins {
    members: Arc<dyn RootMembers>,
    grants: Arc<dyn AdminGrantStore>,
    audit: Option<Audit>,
    /// The subjects the installation's configuration names.
    installation: BTreeSet<String>,
    /// One revoke at a time on this replica; across replicas, the second
    /// look after the change.
    revoking: tokio::sync::Mutex<()>,
}

impl PlatformAdmins {
    pub(crate) fn new(
        members: Arc<dyn RootMembers>,
        grants: Arc<dyn AdminGrantStore>,
        installation: &[String],
    ) -> Self {
        Self {
            members,
            grants,
            audit: None,
            installation: installation
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
            revoking: tokio::sync::Mutex::new(()),
        }
    }

    /// Audit every grant and revoke through `audit`.
    #[must_use]
    pub fn with_audit(mut self, audit: Audit) -> Self {
        self.audit = Some(audit);
        self
    }

    /// Every platform administrator, the installation's first. A platform
    /// administrator's.
    pub async fn list(&self, caller: &Caller) -> Result<Vec<PlatformAdmin>, Refusal> {
        if !caller.administrator {
            return Err(Refusal::Forbidden);
        }
        Ok(self.current().await?)
    }

    /// Make the person `target` names a platform administrator. A platform
    /// administrator's. One already is: answered as they are, nothing written.
    pub async fn grant(
        &self,
        ctx: &SecurityContext,
        caller: &Caller,
        target: &Target,
    ) -> Result<PlatformAdmin, Refusal> {
        let via = target.via();
        let detail = serde_json::json!({ "via": via });
        if !caller.administrator {
            return Err(self
                .refuse(ctx, PLATFORM_ADMIN_GRANTED, "-", detail, Refusal::Forbidden)
                .await);
        }
        // Read only: nothing is written before the attempt is kept.
        let named = match self.resolve(target).await {
            Ok(named) => named,
            Err(refusal) => {
                return Err(self
                    .refuse(ctx, PLATFORM_ADMIN_GRANTED, "-", detail, refusal)
                    .await);
            }
        };
        if let Named::Person(person) = &named
            && let Some(already) = self.find(person).await?
        {
            // Nothing to write, the original grant kept; still audited.
            let unchanged = serde_json::json!({ "via": via, "unchanged": true });
            let attempt = self
                .attempt(ctx, PLATFORM_ADMIN_GRANTED, person, unchanged.clone())
                .await?;
            close(attempt, true, unchanged).await;
            return Ok(already);
        }
        let on = match &named {
            Named::Person(person) => person.clone(),
            Named::NewSubject(subject) => subject.clone(),
        };
        let attempt = self
            .attempt(ctx, PLATFORM_ADMIN_GRANTED, &on, detail.clone())
            .await?;
        let made: Result<String> = async {
            let person = match named {
                Named::Person(person) => person,
                Named::NewSubject(subject) => self.members.provision(&subject).await?,
            };
            let grant = AdminGrant {
                person_id: person.clone(),
                granted_by: caller.person.to_string(),
                granted_at_epoch_ms: now_ms(),
            };
            // The grant first: a membership without it would read as granted
            // by nobody; a grant without the membership makes nobody anything.
            self.grants.put(&grant).await?;
            self.members.add(&person).await?;
            Ok(person)
        }
        .await;
        close(attempt, made.is_ok(), detail).await;
        let person = made?;
        self.find(&person).await?.ok_or_else(|| {
            Refusal::Internal(anyhow!(
                "{person} was made a platform administrator and is not listed as one"
            ))
        })
    }

    /// Stop `person_id` being a platform administrator. A platform
    /// administrator's, for a granted administrator who is not the last.
    pub async fn revoke(
        &self,
        ctx: &SecurityContext,
        caller: &Caller,
        person_id: &str,
    ) -> Result<(), Refusal> {
        let detail = serde_json::json!({});
        let person = person_id.trim();
        if !caller.administrator {
            return Err(self
                .refuse(
                    ctx,
                    PLATFORM_ADMIN_REVOKED,
                    person,
                    detail,
                    Refusal::Forbidden,
                )
                .await);
        }
        let _one = self.revoking.lock().await;
        let admins = self.current().await?;
        let refusal = match admins.iter().find(|a| a.person_id == person) {
            None => Some(Refusal::NotFound(format!(
                "{person} is not a platform administrator"
            ))),
            Some(admin) if !admin.revocable() => Some(Refusal::Installation),
            // Also the rule that keeps the last one from revoking themselves.
            Some(_) if admins.len() <= 1 => Some(Refusal::LastAdministrator),
            Some(_) => None,
        };
        if let Some(refusal) = refusal {
            return Err(self
                .refuse(ctx, PLATFORM_ADMIN_REVOKED, person, detail, refusal)
                .await);
        }
        let attempt = self
            .attempt(ctx, PLATFORM_ADMIN_REVOKED, person, detail.clone())
            .await?;
        let removed = self.members.remove(person).await;
        if removed.is_err() {
            close(attempt, false, detail).await;
            return Ok(removed?);
        }
        // A revoke on another replica may have passed the same check: look
        // again, and put the membership back if nobody is left.
        if self
            .members
            .members()
            .await
            .is_ok_and(|left| left.is_empty())
        {
            if let Err(e) = self.members.add(person).await {
                tracing::error!(
                    person,
                    "platform-admins: the last administrator's membership could not be put back ({e:#})"
                );
            }
            let refusal = Refusal::LastAdministrator;
            if let Some(attempt) = attempt {
                attempt.refused(refusal.message()).await;
            }
            return Err(refusal);
        }
        // The membership is what made them one, and it is gone: the revoke is
        // done. A grant row left behind names nobody (the list reads grants
        // of members only) and is replaced by the next grant.
        if let Err(e) = self.grants.remove(person).await {
            tracing::warn!(
                person,
                "platform-admins: revoked, and its grant record could not be removed ({e:#})"
            );
        }
        close(attempt, true, detail).await;
        Ok(())
    }

    /// The administrators now, the installation's first, then by name.
    async fn current(&self) -> Result<Vec<PlatformAdmin>> {
        let grants: BTreeMap<String, AdminGrant> = self
            .grants
            .grants()
            .await?
            .into_iter()
            .map(|g| (g.person_id.clone(), g))
            .collect();
        let mut admins: Vec<PlatformAdmin> = self
            .members
            .members()
            .await?
            .into_iter()
            .map(|m| {
                let installation = m.subjects.iter().any(|s| self.installation.contains(s));
                // An installation administrator granted here as well is the
                // installation's: revoking the grant would change nothing.
                let grant = grants.get(&m.person_id).filter(|_| !installation);
                PlatformAdmin {
                    source: if installation {
                        SOURCE_INSTALLATION
                    } else {
                        SOURCE_GRANTED
                    },
                    granted_by: grant.map(|g| g.granted_by.clone()),
                    granted_at_epoch_ms: grant.map(|g| g.granted_at_epoch_ms),
                    person_id: m.person_id,
                    subjects: m.subjects,
                    display_name: m.display_name,
                    email: m.email,
                    since_epoch_ms: m.since_epoch_ms,
                }
            })
            .collect();
        admins.sort_by(|a, b| {
            let key = |p: &PlatformAdmin| {
                (
                    p.source != SOURCE_INSTALLATION,
                    p.display_name
                        .clone()
                        .or_else(|| p.email.clone())
                        .unwrap_or_default()
                        .to_lowercase(),
                    p.person_id.clone(),
                )
            };
            key(a).cmp(&key(b))
        });
        Ok(admins)
    }

    async fn find(&self, person: &str) -> Result<Option<PlatformAdmin>> {
        Ok(self
            .current()
            .await?
            .into_iter()
            .find(|a| a.person_id == person))
    }

    /// The person `target` names, read without writing anything.
    async fn resolve(&self, target: &Target) -> Result<Named, Refusal> {
        match target {
            Target::Unclear => Err(Refusal::Invalid(
                "name the person by exactly one of person_id, subject or email".to_owned(),
            )),
            Target::Person(raw) => {
                let id = uuid::Uuid::parse_str(raw.trim()).map_err(|_| {
                    Refusal::Invalid(format!("`{}` is not a person id", raw.trim()))
                })?;
                // A merged person's id names the person it was merged into.
                self.members
                    .canonical_person(&id.to_string())
                    .await?
                    .map(Named::Person)
                    .ok_or_else(|| Refusal::NotFound(format!("there is no person {id}")))
            }
            Target::Subject(raw) => {
                let subject = raw.trim();
                if subject.is_empty() {
                    return Err(Refusal::Invalid("the subject is empty".to_owned()));
                }
                if let Some(person) = self.members.person_of_subject(subject).await? {
                    return Ok(Named::Person(person));
                }
                if self.members.realm_has(subject).await? {
                    return Ok(Named::NewSubject(subject.to_owned()));
                }
                Err(Refusal::NotFound(format!(
                    "Studio's identity provider has no user {subject}; pick them from \
                     All identities"
                )))
            }
            Target::Email(raw) => {
                let email = raw.trim().to_lowercase();
                if email.len() < 3 || !email.contains('@') {
                    return Err(Refusal::Invalid("that is not an e-mail address".to_owned()));
                }
                let mut people = self.members.people_with_verified_email(&email).await?;
                match people.len() {
                    0 => Err(Refusal::NotFound(
                        "nobody who has signed in has that address verified by the identity \
                         provider; ask them to sign in once, or pick them from All identities"
                            .to_owned(),
                    )),
                    1 => Ok(Named::Person(people.remove(0))),
                    _ => Err(Refusal::Invalid(
                        "more than one person has that verified address; pick the person from \
                         All identities"
                            .to_owned(),
                    )),
                }
            }
        }
    }

    /// Write `action` on `subject` ahead of the change (ADR-0092 D6): `None`
    /// with no audit handle; refused where the edition guarantees the audit
    /// and the attempt is not kept.
    async fn attempt(
        &self,
        ctx: &SecurityContext,
        action: &str,
        subject: &str,
        detail: serde_json::Value,
    ) -> Result<Option<Attempt>, Refusal> {
        let Some(audit) = &self.audit else {
            return Ok(None);
        };
        let event = AuditEvent::new(ctx, ROOT_TENANT, GEAR, action)
            .on(subject.to_owned())
            .with(detail);
        audit
            .attempt(ctx, event)
            .await
            .map(Some)
            .map_err(Refusal::AuditUnavailable)
    }

    /// Record `refusal` of `action` on `subject` and hand it back. A refusal
    /// changes nothing, so an audit that cannot keep it does not turn it into
    /// another answer: the gap is logged by the audit handle.
    async fn refuse(
        &self,
        ctx: &SecurityContext,
        action: &str,
        subject: &str,
        detail: serde_json::Value,
        refusal: Refusal,
    ) -> Refusal {
        if let Ok(Some(attempt)) = self.attempt(ctx, action, subject, detail).await {
            attempt.refused(refusal.message()).await;
        }
        refusal
    }
}

async fn close(attempt: Option<Attempt>, made: bool, detail: serde_json::Value) {
    let Some(attempt) = attempt else { return };
    if made {
        attempt.done(detail).await;
    } else {
        attempt.failed("the change failed").await;
    }
}

fn now_ms() -> i64 {
    (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}

fn scope() -> AccessScope {
    AccessScope::for_tenant(ROOT_TENANT)
}

// ── The identity service as the root's memberships ─────────────────────────

#[async_trait]
impl RootMembers for IdentityService {
    async fn members(&self) -> Result<Vec<RootMember>> {
        let mut out = Vec::new();
        for m in self
            .members_of(&PLATFORM_ROOT_TENANT_ID.to_string())
            .await?
            .into_iter()
            // A suspended membership grants nothing (ADR-0011 §2).
            .filter(|m| m.status == super::leaving::STATUS_ACTIVE)
        {
            let profile = self.get_profile(&m.user_id).await?;
            let subjects = self
                .list_logins(&m.user_id)
                .await?
                .into_iter()
                .filter(|l| l.provider == PROVIDER_KEYCLOAK)
                .map(|l| l.subject)
                .collect();
            out.push(RootMember {
                person_id: m.user_id,
                subjects,
                display_name: profile.as_ref().and_then(|p| p.display_name.clone()),
                email: profile.as_ref().and_then(|p| p.email.clone()),
                since_epoch_ms: m.created_at_epoch_ms,
            });
        }
        Ok(out)
    }

    async fn canonical_person(&self, person_id: &str) -> Result<Option<String>> {
        Ok(self.get_profile(person_id).await?.map(|p| p.id))
    }

    async fn person_of_subject(&self, subject: &str) -> Result<Option<String>> {
        self.resolve_subject(PROVIDER_KEYCLOAK, subject).await
    }

    async fn realm_has(&self, subject: &str) -> Result<bool> {
        Ok(self.realm_person_of(subject).await?.is_some())
    }

    async fn provision(&self, subject: &str) -> Result<String> {
        // Never opened Studio: a person is minted only for a user the realm
        // vouches for, never for a string somebody typed.
        let realm = self
            .realm_person_of(subject)
            .await?
            .ok_or_else(|| anyhow!("Studio's identity provider has no user {subject}"))?;
        let name = realm
            .display_name
            .clone()
            .or_else(|| Some(realm.username.clone()).filter(|u| !u.trim().is_empty()));
        let email = realm.email.clone().filter(|_| realm.email_verified);
        self.resolve_or_provision(
            PROVIDER_KEYCLOAK,
            subject,
            name.as_deref(),
            email.as_deref(),
            true,
        )
        .await
    }

    async fn people_with_verified_email(&self, email: &str) -> Result<Vec<String>> {
        IdentityService::people_with_verified_email(self, email).await
    }

    async fn add(&self, person_id: &str) -> Result<()> {
        self.record_platform_admin(person_id).await.map(|_| ())
    }

    async fn remove(&self, person_id: &str) -> Result<()> {
        self.end_platform_admin(person_id).await
    }
}

// ── Where grants live ──────────────────────────────────────────────────────

fn grant_of(m: entity::platform_admin_grant::Model) -> AdminGrant {
    AdminGrant {
        person_id: m.id.to_string(),
        granted_by: m.granted_by,
        granted_at_epoch_ms: (m.granted_at.unix_timestamp_nanos() / 1_000_000) as i64,
    }
}

#[async_trait]
impl AdminGrantStore for super::store::PgStore {
    async fn grants(&self) -> Result<Vec<AdminGrant>> {
        let conn = self
            .db()
            .conn()
            .map_err(|e| anyhow!("identity db connect: {e}"))?;
        Ok(entity::platform_admin_grant::Entity::find()
            .secure()
            .scope_with(&scope())
            .all(&conn)
            .await?
            .into_iter()
            .map(grant_of)
            .collect())
    }

    async fn put(&self, grant: &AdminGrant) -> Result<()> {
        use sea_orm::IntoActiveModel;
        let person = uuid::Uuid::parse_str(&grant.person_id)
            .map_err(|e| anyhow!("invalid person id '{}': {e}", grant.person_id))?;
        AdminGrantStore::remove(self, &grant.person_id).await?;
        let conn = self
            .db()
            .conn()
            .map_err(|e| anyhow!("identity db connect: {e}"))?;
        let model = entity::platform_admin_grant::Model {
            id: person,
            tenant_id: ROOT_TENANT,
            granted_by: grant.granted_by.clone(),
            granted_at: OffsetDateTime::from_unix_timestamp_nanos(
                i128::from(grant.granted_at_epoch_ms) * 1_000_000,
            )
            .unwrap_or_else(|_| OffsetDateTime::now_utc()),
        };
        entity::platform_admin_grant::Entity::insert(model.into_active_model())
            .secure()
            .scope_unchecked(&scope())?
            .exec(&conn)
            .await?;
        Ok(())
    }

    async fn remove(&self, person_id: &str) -> Result<()> {
        let person = uuid::Uuid::parse_str(person_id)
            .map_err(|e| anyhow!("invalid person id '{person_id}': {e}"))?;
        let conn = self
            .db()
            .conn()
            .map_err(|e| anyhow!("identity db connect: {e}"))?;
        entity::platform_admin_grant::Entity::delete_many()
            .secure()
            .scope_with(&scope())
            .filter(Condition::all().add(entity::platform_admin_grant::Column::Id.eq(person)))
            .exec(&conn)
            .await?;
        Ok(())
    }
}

// ── In memory, for the rules' tests ────────────────────────────────────────

/// A known person: `(person, subjects, verified addresses)`.
#[cfg(test)]
pub(crate) type KnownPerson = (String, Vec<String>, Vec<String>);

/// The root's members and the grants in memory.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryAdmins {
    pub members: Mutex<Vec<RootMember>>,
    pub people: Mutex<Vec<KnownPerson>>,
    pub grants: Mutex<Vec<AdminGrant>>,
    /// `(merged person, the person it was merged into)`.
    pub merged: Mutex<Vec<(String, String)>>,
    /// Users of the realm who never opened Studio: `(subject, the person
    /// provisioning makes)`.
    pub realm: Mutex<Vec<(String, String)>>,
}

#[cfg(test)]
#[async_trait]
impl RootMembers for MemoryAdmins {
    async fn members(&self) -> Result<Vec<RootMember>> {
        Ok(self.members.lock().unwrap().clone())
    }
    async fn canonical_person(&self, person_id: &str) -> Result<Option<String>> {
        if let Some((_, into)) = self
            .merged
            .lock()
            .unwrap()
            .iter()
            .find(|(from, _)| from == person_id)
        {
            return Ok(Some(into.clone()));
        }
        Ok(self
            .people
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _, _)| p == person_id)
            .map(|(p, _, _)| p.clone()))
    }
    async fn person_of_subject(&self, subject: &str) -> Result<Option<String>> {
        Ok(self
            .people
            .lock()
            .unwrap()
            .iter()
            .find(|(_, s, _)| s.iter().any(|x| x == subject))
            .map(|(p, _, _)| p.clone()))
    }
    async fn realm_has(&self, subject: &str) -> Result<bool> {
        Ok(self.realm.lock().unwrap().iter().any(|(s, _)| s == subject))
    }
    async fn provision(&self, subject: &str) -> Result<String> {
        let person = self
            .realm
            .lock()
            .unwrap()
            .iter()
            .find(|(s, _)| s == subject)
            .map(|(_, p)| p.clone())
            .ok_or_else(|| anyhow!("no realm user {subject}"))?;
        self.people
            .lock()
            .unwrap()
            .push((person.clone(), vec![subject.to_owned()], vec![]));
        Ok(person)
    }
    async fn people_with_verified_email(&self, email: &str) -> Result<Vec<String>> {
        Ok(self
            .people
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, _, e)| e.iter().any(|x| x == email))
            .map(|(p, _, _)| p.clone())
            .collect())
    }
    async fn add(&self, person_id: &str) -> Result<()> {
        let subjects = self
            .people
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _, _)| p == person_id)
            .map(|(_, s, _)| s.clone())
            .unwrap_or_default();
        let mut members = self.members.lock().unwrap();
        if !members.iter().any(|m| m.person_id == person_id) {
            members.push(RootMember {
                person_id: person_id.to_owned(),
                subjects,
                display_name: None,
                email: None,
                since_epoch_ms: 0,
            });
        }
        Ok(())
    }
    async fn remove(&self, person_id: &str) -> Result<()> {
        self.members
            .lock()
            .unwrap()
            .retain(|m| m.person_id != person_id);
        Ok(())
    }
}

#[cfg(test)]
#[async_trait]
impl AdminGrantStore for MemoryAdmins {
    async fn grants(&self) -> Result<Vec<AdminGrant>> {
        Ok(self.grants.lock().unwrap().clone())
    }
    async fn put(&self, grant: &AdminGrant) -> Result<()> {
        let mut grants = self.grants.lock().unwrap();
        grants.retain(|g| g.person_id != grant.person_id);
        grants.push(grant.clone());
        Ok(())
    }
    async fn remove(&self, person_id: &str) -> Result<()> {
        self.grants
            .lock()
            .unwrap()
            .retain(|g| g.person_id != person_id);
        Ok(())
    }
}

#[cfg(test)]
#[path = "platform_admins_tests.rs"]
mod tests;
