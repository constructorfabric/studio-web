//! Who joins an organization and what they reach, kept and enforced (#1311).
//!
//! - The audit (ADR-0092): sending, withdrawing and accepting an invitation,
//!   setting a membership's role or standing and ending one are gated
//!   actions, written ahead of the change; where the edition guarantees the
//!   audit and the attempt is not kept, nothing changes (`AUDIT_UNAVAILABLE`).
//!   The detail names ids and counts, never an address or a name.
//! - A revoke reaches running sessions: a membership ended, suspended or
//!   changed in role ends the person's sessions in the organization's
//!   projects (studio-session's `ProjectSessionsClientV1`), and cuts them
//!   off the shared sessions there: their connections close, the session runs
//!   on for the others.
//! - The first owner of an organization a platform administrator, or a vendor
//!   organization's holder of `organization.onboard`, created for somebody
//!   else is invited by address (ADR-0011 §4), and becomes the owner on
//!   accepting it.

use anyhow::{Result, anyhow};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::service::{IdentityService, InvitationRecord};
use crate::audit::{Attempt, Audit, AuditEvent};
use crate::studio_session::sdk::SessionsEnded;

/// The gear these records belong to, as audit events name it.
const GEAR: &str = "studio-user";

pub const INVITATION_SENT: &str = "invitation.sent";
pub const INVITATION_WITHDRAWN: &str = "invitation.withdrawn";
pub const INVITATION_ACCEPTED: &str = "invitation.accepted";
pub const MEMBERSHIP_SET: &str = "membership.set";
pub const MEMBERSHIP_ENDED: &str = "membership.ended";

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: INVITATION_SENT,
        gate: crate::audit::Gate::Gated,
        routes: &[
            "POST /studio-user/v1/organizations/{org_id}/invitations",
            "POST /studio-organizations/v1/organization-onboardings",
        ],
        detail: &["invitation_id", "role", "expires_at_epoch_ms"],
        summary: "Somebody was invited into an organization by address, with a role.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: INVITATION_WITHDRAWN,
        gate: crate::audit::Gate::Gated,
        routes: &["DELETE /studio-user/v1/organizations/{org_id}/invitations/{invitation_id}"],
        detail: &["invitation_id"],
        summary: "An invitation into an organization was withdrawn before it was accepted.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: INVITATION_ACCEPTED,
        gate: crate::audit::Gate::Gated,
        routes: &["POST /studio-user/v1/me/invitations/accept"],
        detail: &["invitation_id", "role", "organization_id"],
        summary: "A person accepted an invitation and became a member of an organization.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: MEMBERSHIP_SET,
        gate: crate::audit::Gate::Gated,
        routes: &["PUT /studio-user/v1/users/{user_id}/memberships/{org_id}"],
        detail: &["role", "status", "sessions_ended_own", "shared_sessions_cut_off"],
        summary: "A person's role or standing in an organization was set.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: MEMBERSHIP_ENDED,
        gate: crate::audit::Gate::Gated,
        routes: &[
            "DELETE /studio-user/v1/users/{user_id}/memberships/{org_id}",
            "DELETE /studio-user/v1/me/memberships/{org_id}",
        ],
        detail: &["sessions_ended_own", "shared_sessions_cut_off"],
        summary: "A person's membership of an organization ended: removed, or they left.",
    }
}

/// The first owner's invitation, as the platform administrator who sent it
/// is answered: the token once, to hand to the person.
#[derive(Clone, Debug)]
pub struct FirstOwnerInvitation {
    pub id: String,
    pub email: String,
    pub role: String,
    pub expires_at_epoch_ms: i64,
    pub token: String,
}

/// Close `attempt` with the outcome of the change it announced.
pub(super) async fn close<T, E>(
    attempt: Option<Attempt>,
    made: &std::result::Result<T, E>,
    detail: impl FnOnce(&T) -> serde_json::Value,
) {
    let Some(attempt) = attempt else { return };
    match made {
        Ok(value) => attempt.done(detail(value)).await,
        Err(_) => attempt.failed("the change failed").await,
    }
}

/// Close `attempt` for a change the service may refuse on its own terms:
/// made, refused (with why), or failed.
pub(super) async fn close_refusable<T, R, E>(
    attempt: Option<Attempt>,
    made: &std::result::Result<std::result::Result<T, R>, E>,
    refusal: impl FnOnce(&R) -> String,
    detail: impl FnOnce(&T) -> serde_json::Value,
) {
    let Some(attempt) = attempt else { return };
    match made {
        Ok(Ok(value)) => attempt.done(detail(value)).await,
        Ok(Err(why)) => attempt.refused(refusal(why)).await,
        Err(_) => attempt.failed("the change failed").await,
    }
}

/// The sessions a change ended, as an event's detail says it.
pub(super) fn ended_detail(ended: SessionsEnded) -> serde_json::Value {
    serde_json::json!({
        "sessions_ended_own": ended.own,
        "shared_sessions_cut_off": ended.shared,
    })
}

impl IdentityService {
    /// The audit handle: the recorder on the hub, once the REST phase handed
    /// it over; `None` before, which keeps nothing and refuses nothing.
    fn audit(&self) -> Option<Audit> {
        self.hub().map(|hub| Audit::new(hub.clone()))
    }

    /// Write `action` on `subject` in organization `org` ahead of the change
    /// (ADR-0092 D6). Where the edition guarantees the audit and the attempt
    /// is not kept, an error that downcasts to `AuditUnavailable`.
    pub(super) async fn attempt(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        action: &str,
        subject: &str,
        detail: serde_json::Value,
    ) -> Result<Option<Attempt>> {
        let Some(audit) = self.audit() else {
            return Ok(None);
        };
        let event = AuditEvent::new(ctx, org, GEAR, action)
            .on(subject.to_owned())
            .with(detail);
        Ok(Some(audit.attempt(ctx, event).await?))
    }

    /// Invite `email` into `org` with `role`, audited. `names_owner` lets the
    /// role be `owner`: a platform administrator's call alone.
    pub(super) async fn invite_audited(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        inviter: &str,
        email: &str,
        role: &str,
        names_owner: bool,
    ) -> Result<(InvitationRecord, String)> {
        let attempt = self
            .attempt(
                ctx,
                org,
                INVITATION_SENT,
                &org.to_string(),
                serde_json::json!({ "role": role.trim().to_lowercase() }),
            )
            .await?;
        let made = self.invite(org, inviter, email, role, names_owner).await;
        close(attempt, &made, |(record, _)| {
            serde_json::json!({
                "invitation_id": record.id,
                "role": record.role,
                "expires_at_epoch_ms": record.expires_at_epoch_ms,
            })
        })
        .await;
        made
    }

    /// Accept an invitation as [`Self::accept_invitation`] does, audited in
    /// the organization the invitation is for. An invitation that is not
    /// there is refused without an event: there is no organization to write
    /// it in, and the refusal says nothing about invitations of others.
    pub async fn accept_invitation_audited(
        &self,
        ctx: &SecurityContext,
        user_id: &str,
        offered: &super::service::Offered<'_>,
        verified_emails: &[String],
    ) -> Result<std::result::Result<super::service::MembershipView, super::invitations::Refusal>>
    {
        let found = self.find_offered(offered).await?;
        let Some(record) = found else {
            return self
                .accept_invitation(user_id, offered, verified_emails)
                .await;
        };
        let Ok(org) = Uuid::parse_str(&record.org_id) else {
            return self
                .accept_invitation(user_id, offered, verified_emails)
                .await;
        };
        let attempt = self
            .attempt(
                ctx,
                org,
                INVITATION_ACCEPTED,
                user_id,
                serde_json::json!({ "invitation_id": record.id, "role": record.role }),
            )
            .await?;
        let made = self
            .accept_invitation(user_id, offered, verified_emails)
            .await;
        close_refusable(
            attempt,
            &made,
            |why| why.message().to_owned(),
            |m| {
                serde_json::json!({
                    "invitation_id": record.id,
                    "role": m.role,
                    "organization_id": m.org_id,
                })
            },
        )
        .await;
        made
    }

    /// Invite the first owner of `org`, which the caller created for
    /// somebody else: a platform administrator, or, with `vendor`, a holder
    /// of `organization.onboard` in that organization flagged a vendor.
    /// Refused once the organization has an active owner: from then on its
    /// owner invites. A vendor's administrator invites only into an
    /// organization with nobody in it, the one they have just made.
    pub async fn invite_first_owner(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        email: &str,
        vendor: Option<Uuid>,
    ) -> Result<FirstOwnerInvitation> {
        let platform = self
            .is_platform_admin(&ctx.subject_id().to_string())
            .await?;
        let for_vendor = match vendor {
            Some(vendor) if !platform => {
                let flagged =
                    crate::organizations::vendor::read(&self.account_management(), vendor).await?;
                if !flagged
                    || !<Self as crate::user_profile::OrgAuthority>::may_administer(
                        self,
                        ctx,
                        vendor,
                        crate::access_config::ORGANIZATION_ONBOARD,
                    )
                    .await
                {
                    return Err(anyhow!(
                        "only a platform administrator, or a vendor organization's holder of \
                         organization.onboard, invites an organization's first owner"
                    ));
                }
                true
            }
            Some(_) => false,
            None if platform => false,
            None => {
                return Err(anyhow!(
                    "only a platform administrator invites an organization's first owner"
                ));
            }
        };
        let members = self.members_of(&org.to_string()).await?;
        if for_vendor && !members.is_empty() {
            return Err(anyhow!(
                "organization {org} has people in it already; a vendor's administrator invites \
                 the first owner of an organization they have just made"
            ));
        }
        let owned = members
            .iter()
            .any(|m| m.role == crate::access_config::ROLE_OWNER && m.status == "active");
        if owned {
            return Err(anyhow!(
                "organization {org} has an owner already; its owner invites the people it adds"
            ));
        }
        let inviter = self.resolve_caller(ctx).await?;
        let (record, token) = self
            .invite_audited(
                ctx,
                org,
                &inviter,
                email,
                crate::access_config::ROLE_OWNER,
                true,
            )
            .await?;
        Ok(FirstOwnerInvitation {
            id: record.id,
            email: record.email,
            role: record.role,
            expires_at_epoch_ms: record.expires_at_epoch_ms,
            token,
        })
    }

    /// End the sessions `person` may still be in after their access in `org`
    /// was taken away or narrowed: in `projects`, or every project of the
    /// organization when `None`. Nothing to end where no sessions run.
    pub async fn end_sessions_after(
        &self,
        ctx: &SecurityContext,
        person: &str,
        org: Uuid,
        projects: Option<Vec<Uuid>>,
    ) -> Result<SessionsEnded> {
        let Some(hub) = self.hub() else {
            return Ok(SessionsEnded::default());
        };
        let Ok(sessions) = hub.get::<dyn crate::studio_session::sdk::ProjectSessionsClientV1>()
        else {
            return Ok(SessionsEnded::default());
        };
        let projects = match projects {
            Some(projects) => projects,
            None => {
                let Ok(of) = hub.get::<dyn crate::organizations::port::ProjectsOf>() else {
                    return Err(anyhow!(
                        "the organization's projects cannot be listed here, so its sessions \
                         cannot be ended"
                    ));
                };
                of.projects_of(ctx, org)
                    .await?
                    .into_iter()
                    .map(|p| p.id)
                    .collect()
            }
        };
        let mut subjects = vec![person.to_owned()];
        subjects.extend(
            self.list_logins(person)
                .await?
                .into_iter()
                .map(|login| login.subject),
        );
        sessions.end_sessions_reached_by(&subjects, &projects).await
    }

    /// End `person`'s sessions in `org` after a revoke, logging a failure
    /// instead of failing the change that is already made: the change stands,
    /// and the log says which sessions may still run.
    pub(super) async fn end_sessions_or_log(
        &self,
        ctx: &SecurityContext,
        person: &str,
        org: Uuid,
    ) -> SessionsEnded {
        match self.end_sessions_after(ctx, person, org, None).await {
            Ok(ended) => ended,
            Err(error) => {
                tracing::warn!(
                    %person,
                    organization = %org,
                    error = %format!("{error:#}"),
                    "studio-user: the access was changed and the person's sessions could not be ended"
                );
                SessionsEnded::default()
            }
        }
    }

    /// Who reaches what in `org` (#1311): every member with their role and
    /// standing and, for each project of the organization, the access their
    /// grants give them there and whether they may open its sessions. Read
    /// as the caller, who was shown to hold `people.view`.
    pub async fn access_view(&self, ctx: &SecurityContext, org: Uuid) -> Result<AccessView> {
        let cfg = crate::access_config::try_read(self.account_management().as_ref(), ctx, org)
            .await
            .ok_or_else(|| anyhow!("the organization's access config cannot be read"))?;
        let projects = match self
            .hub()
            .map(|hub| hub.get::<dyn crate::organizations::port::ProjectsOf>())
        {
            Some(Ok(of)) => of.projects_of(ctx, org).await?,
            _ => Vec::new(),
        };
        let roles_model = cfg.is_roles_model();
        let mut people = Vec::new();
        for member in self.members_of(&org.to_string()).await? {
            let mut keys = vec![member.user_id.clone()];
            keys.extend(
                self.list_logins(&member.user_id)
                    .await?
                    .into_iter()
                    .map(|login| login.subject),
            );
            let active = member.status == "active";
            let projected = crate::access_config::projected_role(&member.role, &member.status);
            let opens_everywhere = cfg.grants_ownership_to(&keys)
                || cfg.grants_privilege_to(&keys, SESSION_OPEN)
                || projected.is_some_and(|r| cfg.projected_role_carries(r, SESSION_OPEN));
            let reach = projects
                .iter()
                .map(|p| {
                    let pid = p.id.to_string();
                    let (role, via) = if !active {
                        (None, VIA_NONE)
                    } else if !roles_model {
                        (Some(member.role.clone()), VIA_MODEL)
                    } else if let Some((role, scope)) = cfg.role_on_project(&keys, &pid) {
                        (
                            Some(role.to_owned()),
                            if scope == "org" {
                                VIA_ORGANIZATION
                            } else {
                                VIA_PROJECT
                            },
                        )
                    } else if let Some(role) = projected {
                        (Some(role.to_owned()), VIA_MEMBERSHIP)
                    } else {
                        (None, VIA_NONE)
                    };
                    let opens = active
                        && (!roles_model
                            || opens_everywhere
                            || cfg.grants_privilege_on_project_to(&keys, &pid, SESSION_OPEN));
                    ProjectReach {
                        project_id: p.id,
                        role,
                        via,
                        session_open: opens,
                    }
                })
                .collect();
            people.push(PersonAccess {
                user_id: member.user_id,
                role: member.role,
                status: member.status,
                projects: reach,
            });
        }
        Ok(AccessView {
            model: if roles_model { "roles" } else { "tenant" },
            projects,
            people,
            invitations: self
                .invitations_of(org)
                .await?
                .into_iter()
                .filter(|i| i.accepted_at_epoch_ms.is_none())
                .collect(),
        })
    }
}

/// The member privilege a session needs (#1311).
const SESSION_OPEN: &str = "session.open";
/// How a person reaches a project: an organization grant, a grant on the
/// project, the role their membership projects (admin, owner), every member
/// on the `tenant` model, or not at all.
pub const VIA_ORGANIZATION: &str = "organization";
pub const VIA_PROJECT: &str = "project";
pub const VIA_MEMBERSHIP: &str = "membership";
pub const VIA_MODEL: &str = "model";
pub const VIA_NONE: &str = "none";

/// [`IdentityService::access_view`]'s answer.
pub struct AccessView {
    pub model: &'static str,
    pub projects: Vec<studio_kit_ports::org::OrgProject>,
    pub people: Vec<PersonAccess>,
    pub invitations: Vec<InvitationRecord>,
}

pub struct PersonAccess {
    pub user_id: String,
    pub role: String,
    pub status: String,
    pub projects: Vec<ProjectReach>,
}

pub struct ProjectReach {
    pub project_id: Uuid,
    pub role: Option<String>,
    pub via: &'static str,
    pub session_open: bool,
}
