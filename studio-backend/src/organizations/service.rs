//! Creating an organization: one operation, three writes, resumable.
//!
//! A person who can sign in may create an organization and owns it (ADR-0018
//! §2). "Owns it" is not one fact in one place — it is three, in two systems:
//!
//! 1. the **tenant** in account-management, which is what an organization *is*;
//! 2. the **membership** `(person, org, owner)`, which is the authority for
//!    organization access (ADR-0011 §2) and what the portal reads;
//! 3. the **owner grant** in the tenant's access config, which is what the
//!    Studio PDP evaluates.
//!
//! This gear writes the first. The other two are facts about a person, and
//! studio-user writes them, in one call (`AssignmentRecorder::record_creation`)
//! — the grant is a projection of the membership, and it has one writer
//! (ADR-0040 §2).
//!
//! There is no transaction across Postgres and account-management, so the
//! operation is ordered and resumable instead: the writes go in the order above,
//! and a failure names the organization it got as far as creating so the same
//! call can be repeated with `organization_id` to finish the rest. A resume is
//! its creator's alone -- the person whose membership the creation recorded,
//! an active owner by creation -- and writes only the owner grant that
//! membership implies: it never writes a membership, so nobody becomes an
//! owner, or active again, by naming an organization they are in. A creation
//! that stopped before its membership has no creator on record and is not
//! resumed.
//!
//! The order matters. The tenant first, because the other two need its id. The
//! membership before the grant, because membership is the authority.

use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, CreateTenantRequest};
use anyhow::{Result, anyhow};
use gts::GtsTypeId;
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::tenant_delete::{ProjectGraphs, RemoveError, Removed, Remover, STRUCTURE_PRIVILEGE};
use crate::user_profile::{
    AssignmentRecorder, MembershipEvictor, OrgAuthority, OrganizationReader, OrganizationRequest,
    OrganizationRequests, RequestRefusal,
};

/// The tenant type an organization has.
///
/// The same id the portal filters the context switcher on; a tenant of any
/// other type is a workspace or a project and never appears as an organization.
pub const ORGANIZATION_TENANT_TYPE: &str =
    "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~";

/// Longest organization name accepted.
///
/// Names are free text and are not unique (ADR-0018 §5); this only stops a name
/// the UI cannot render and the column should not hold.
pub const MAX_NAME_LEN: usize = 120;

/// What a caller gets back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Organization {
    pub id: Uuid,
    pub name: String,
}

/// How far a failed attempt got, so the error can say what to repeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The submitted name is no name. Nothing was written.
    Name,
    /// The caller may not create an organization of their own: the
    /// installation's creation is not `open`, the caller is not a signed-in
    /// person, or account-management refused the tenant (#1331). Nothing
    /// was written.
    Refused,
    /// The edition guarantees the audit and `organization.created` was not
    /// kept: nothing was written. The error is a [`crate::audit::AuditUnavailable`].
    Audit,
    Tenant,
    /// The membership and the owner grant: one call into studio-user.
    Membership,
    /// A resume that is not the caller's to make: the tenant is no
    /// organization they reach, or no creation of theirs is left unfinished
    /// there. Nothing was written.
    Resume,
}

/// May the caller create an organization of their own (#1331)? The
/// installation's creation is `open`, and the caller is a signed-in person:
/// not a service, and not the nil subject.
pub(crate) fn may_create_own(
    ctx: &SecurityContext,
    creation: super::creation::Creation,
) -> Result<()> {
    if creation != super::creation::Creation::Open {
        return Err(anyhow!(
            "this installation does not let people create organizations (organization_creation \
             is {})",
            creation.as_str()
        ));
    }
    if ctx.subject_id().is_nil() || ctx.subject_type() == Some("service") {
        return Err(anyhow!(
            "only a signed-in person creates an organization of their own"
        ));
    }
    Ok(())
}

/// Studio's own context in `tenant`, for the writes the gear decided the
/// caller may have made (#1331).
fn as_studio(tenant: Uuid) -> Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(super::logo::SERVICE_SUBJECT_ID)
        .subject_type("service")
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("cannot build Studio's context: {e}"))
}

/// Trim a submitted name and refuse the ones that are not names.
///
/// Pure, so the rule is stated as a test. Uniqueness is deliberately *not*
/// checked: two organizations may share a name, and telling somebody they may
/// not call theirs what they want would be us pretending to know better
/// (ADR-0018 §5).
pub fn clean_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(anyhow!("an organization needs a name"));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(anyhow!(
            "an organization name must be at most {MAX_NAME_LEN} characters"
        ));
    }
    Ok(name.to_owned())
}

/// What deleting an organization took with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Deletion {
    pub people: usize,
    pub connections: usize,
    /// What it held, gone with it when the caller asked (`cascade`).
    pub workspaces: usize,
    pub projects: usize,
    pub sessions: usize,
    /// Graph rows graph-storage removed so far for its projects' tenants.
    pub graph_rows: u64,
    /// Projects whose graph graph-storage is still removing.
    pub graphs_pending: usize,
}

/// What choosing an organization's CI came to (ADR-0090 §3).
#[derive(Debug)]
pub enum CiChange {
    /// Kept; the organization's CI as it now reads.
    Done(super::ci::CiView),
    /// No organization of that id for this caller.
    NotFound,
    /// A kit the choice needs does not apply to the organization.
    KitMissing(String),
}

/// What [`OrganizationService::onboard`] is asked.
#[derive(Clone, Copy, Debug)]
pub struct OnboardRequest<'a> {
    pub name: &'a str,
    pub first_owner_email: &'a str,
    pub access_model: &'a str,
    pub resume: Option<Uuid>,
    /// The vendor organization the caller onboards for; `None` for a platform
    /// administrator's onboarding.
    pub vendor: Option<Uuid>,
}

pub struct OrganizationService {
    am: Arc<dyn AccountManagementClient>,
    memberships: Arc<dyn AssignmentRecorder>,
    evictions: Arc<dyn MembershipEvictor>,
    authority: Arc<dyn OrgAuthority>,
    /// Organization requests (ADR-0051). Optional: without them the request
    /// routes answer 503 and everything else works.
    requests: Option<Arc<dyn OrganizationRequests>>,
    reader: Option<Arc<dyn OrganizationReader>>,
    /// The tenant every organization is created under.
    platform_root: Uuid,
    /// Where a new organization's domain model is prepared; `None` in tests
    /// and in a build without the domain model.
    hub: Option<Arc<toolkit::client_hub::ClientHub>>,
    /// Where a deleted project's graph is offboarded, when not resolved from
    /// the hub: a test's.
    graphs: Option<Arc<dyn ProjectGraphs>>,
    /// The read model a deleted project's rows are dropped from, when not
    /// resolved from the hub: a test's.
    read_model: Option<Arc<dyn crate::domain_model::mirror::TenantReadModel>>,
}

/// An organization onboarded for somebody else, and its first owner's
/// invitation.
pub struct Onboarded {
    pub organization: Organization,
    pub access_model: String,
    pub invitation: crate::user_profile::FirstOwnerInvitation,
}

/// Why an onboarding did not finish.
#[derive(Debug)]
pub enum OnboardError {
    /// Not a platform administrator.
    Forbidden,
    /// A bad name or model; nothing was written.
    Invalid(anyhow::Error),
    /// The audit could not keep the attempt; nothing was written.
    Audit(crate::audit::AuditUnavailable),
    /// The first owner could not be invited (a bad address, an owner there
    /// already). The organization exists: repeat with its id.
    Invitation { id: Uuid, error: anyhow::Error },
    /// A step failed past the first write. Repeating with `id` finishes it.
    Failed {
        id: Uuid,
        step: &'static str,
        error: anyhow::Error,
    },
}

/// Why an approval did not finish.
#[derive(Debug)]
pub enum ApprovalError {
    /// The request is not there, or not pending.
    Refused(RequestRefusal),
    /// The name the administrator gave is not a name.
    BadName(anyhow::Error),
    /// Something failed past the first write. Approving again finishes it.
    Failed(anyhow::Error),
    /// The edition guarantees the audit and `organization.created` was not
    /// kept: nothing was written.
    Audit(crate::audit::AuditUnavailable),
}

impl OrganizationService {
    pub(crate) fn new(
        am: Arc<dyn AccountManagementClient>,
        memberships: Arc<dyn AssignmentRecorder>,
        evictions: Arc<dyn MembershipEvictor>,
        authority: Arc<dyn OrgAuthority>,
        requests: Option<Arc<dyn OrganizationRequests>>,
        reader: Option<Arc<dyn OrganizationReader>>,
        platform_root: Uuid,
    ) -> Self {
        Self {
            am,
            memberships,
            evictions,
            authority,
            requests,
            reader,
            platform_root,
            hub: None,
            graphs: None,
            read_model: None,
        }
    }

    /// Offboard a deleted project's graph through `graphs` rather than the
    /// graph-storage client the hub resolves.
    #[cfg(test)]
    pub(crate) fn with_project_graphs(mut self, graphs: Arc<dyn ProjectGraphs>) -> Self {
        self.graphs = Some(graphs);
        self
    }

    /// Drop a deleted project's read-model rows through `read_model`.
    #[cfg(test)]
    pub(crate) fn with_read_model(
        mut self,
        read_model: Arc<dyn crate::domain_model::mirror::TenantReadModel>,
    ) -> Self {
        self.read_model = Some(read_model);
        self
    }

    /// Prepare each new organization's domain model through the gear the hub
    /// resolves.
    pub(crate) fn with_hub(mut self, hub: Arc<toolkit::client_hub::ClientHub>) -> Self {
        self.hub = Some(hub);
        self
    }

    /// Studio's own model, stored for a new organization with its types
    /// registered, so the first screen and the first gear write find it. A
    /// failure is logged and left to the start-up sweep and the first write:
    /// the organization exists either way.
    async fn prepare_model(&self, ctx: &SecurityContext, org: Uuid) {
        let Some(port) = self
            .hub
            .as_ref()
            .and_then(|h| h.get::<dyn crate::domain_model::port::DomainObjects>().ok())
        else {
            return;
        };
        let prepared = match crate::org_scope::acting_in(ctx, org) {
            Ok(acting) => port.prepare_model(&acting).await,
            Err(e) => Err(anyhow!("{e}")),
        };
        if let Err(e) = prepared {
            tracing::warn!(%org, error = %e, "studio-organizations: the new organization's domain model is not prepared yet");
        }
    }

    /// The request store, when studio-user publishes it.
    pub fn requests(&self) -> Option<&Arc<dyn OrganizationRequests>> {
        self.requests.as_ref()
    }

    /// Is the caller a platform administrator? `false` when nobody can say.
    pub async fn is_platform_admin(&self, ctx: &SecurityContext) -> bool {
        match &self.reader {
            Some(reader) => reader
                .is_platform_admin(&ctx.subject_id().to_string())
                .await
                .unwrap_or(false),
            None => false,
        }
    }

    /// How many organizations the caller owns because they made them, for
    /// the installation's `max_owned`. `None` when studio-user cannot say.
    pub async fn self_made_ownerships(&self, ctx: &SecurityContext) -> Result<Option<usize>> {
        match &self.requests {
            Some(requests) => Ok(Some(requests.self_made_ownerships(ctx).await?)),
            None => Ok(None),
        }
    }

    /// Approve a request: create the organization with the request's id and
    /// make the requester its owner (ADR-0051 §4).
    ///
    /// The tenant first, under the request's id — so a repeated approval finds
    /// the tenant it created rather than making a second one — then
    /// studio-user's half: the owner membership, the owner grant, and the
    /// request marked approved, in that order. `name` overrides the requested
    /// name; the request keeps what was asked for.
    pub async fn approve(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        name: Option<&str>,
    ) -> Result<OrganizationRequest, ApprovalError> {
        let requests = self
            .requests
            .as_ref()
            .ok_or_else(|| ApprovalError::Failed(anyhow!("studio-user keeps no requests here")))?;
        let request = requests
            .find_request(id)
            .await
            .map_err(ApprovalError::Failed)?
            .ok_or(ApprovalError::Refused(RequestRefusal::NotFound))?;
        if request.status == crate::user_profile::REQUEST_APPROVED
            && request.organization_id == Some(id)
        {
            return Ok(request);
        }
        if request.status != crate::user_profile::REQUEST_PENDING {
            return Err(ApprovalError::Refused(RequestRefusal::NotPending(
                request.status,
            )));
        }
        let name = clean_name(name.unwrap_or(&request.name)).map_err(ApprovalError::BadName)?;

        // `organization.created`, in the new organization's trail, the
        // approving administrator its actor; gated where the edition
        // guarantees the audit.
        let (attempt, detail) = self
            .attempt_created(
                ctx,
                id,
                super::access_audit::CREATED_APPROVED_REQUEST,
                serde_json::json!({ "requested_by": request.requested_by }),
            )
            .await
            .map_err(ApprovalError::Audit)?;
        let made = self.approve_steps(ctx, requests, id, name).await;
        Self::close_created(attempt, detail, &made).await;
        made
    }

    async fn approve_steps(
        &self,
        ctx: &SecurityContext,
        requests: &Arc<dyn OrganizationRequests>,
        id: Uuid,
        name: String,
    ) -> Result<OrganizationRequest, ApprovalError> {
        match self.am.get_tenant(ctx, id).await {
            Ok(tenant) => {
                if tenant.tenant_type.as_deref() != Some(ORGANIZATION_TENANT_TYPE) {
                    return Err(ApprovalError::Failed(anyhow!(
                        "{id} exists and is not an organization"
                    )));
                }
            }
            Err(_) => {
                let create = CreateTenantRequest::new(
                    id,
                    self.platform_root,
                    name,
                    GtsTypeId::new(ORGANIZATION_TENANT_TYPE),
                );
                self.am.create_tenant(ctx, create).await.map_err(|e| {
                    ApprovalError::Failed(anyhow!("cannot create organization {id}: {e}"))
                })?;
            }
        }

        match requests.settle_approval(ctx, id, id).await {
            Ok(Ok(request)) => Ok(request),
            Ok(Err(refusal)) => Err(ApprovalError::Refused(refusal)),
            Err(error) => Err(ApprovalError::Failed(error)),
        }
    }

    /// May the caller delete this organization?
    ///
    /// Its owner may, and so may a platform administrator — the second for the
    /// case ADR-0018 §6 calls break-glass, where the owner is gone and somebody
    /// still has to dispose of what they left. Nobody else, whatever they can
    /// otherwise reach inside it.
    ///
    /// studio-user answers (`OrgAuthority::may_dispose`): who owns an
    /// organization is a fact about people, and this gear does not read the
    /// access config to re-derive it (ADR-0040 §2).
    pub async fn may_delete(&self, ctx: &SecurityContext, org_id: Uuid) -> bool {
        self.authority.may_dispose(ctx, org_id).await
    }

    /// May the caller change the organization's logo? Whoever administers
    /// its access, or a platform administrator.
    pub async fn may_change_logo(&self, ctx: &SecurityContext, org_id: Uuid) -> bool {
        self.authority
            .may_administer(ctx, org_id, super::logo::LOGO_PRIVILEGE)
            .await
    }

    /// The organization's logo, as the caller reads it.
    pub async fn logo(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
    ) -> anyhow::Result<Option<super::logo::Logo>> {
        Ok(super::logo::read(&self.am, ctx, org_id)
            .await?
            .map(|(logo, _)| logo))
    }

    /// Keep a new logo for the organization, or remove it with `None`.
    pub async fn set_logo(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
        logo: Option<&super::logo::Logo>,
    ) -> anyhow::Result<()> {
        super::logo::write(&self.am, org_id, logo).await?;
        self.announce(
            ctx,
            org_id,
            super::events::LOGO_CHANGED,
            serde_json::json!({ "has_logo": logo.is_some() }),
        )
        .await;
        Ok(())
    }

    /// Is `org` an organization the caller reaches? Account-management
    /// answers the tenant only to whoever may see it.
    async fn reaches_organization(&self, ctx: &SecurityContext, org_id: Uuid) -> bool {
        self.am
            .get_tenant(ctx, org_id)
            .await
            .is_ok_and(|t| t.tenant_type.as_deref() == Some(super::sdk::ORGANIZATION_TENANT_TYPE))
    }

    /// Whether `org` is a vendor (ADR-0073 Amendment 4); `None` when the
    /// caller does not reach an organization of that id.
    pub async fn vendor(&self, ctx: &SecurityContext, org_id: Uuid) -> Result<Option<bool>> {
        if !self.reaches_organization(ctx, org_id).await {
            return Ok(None);
        }
        super::vendor::read(&self.am, org_id).await.map(Some)
    }

    /// Mark `org` a vendor, or not; the caller is a platform administrator.
    /// `None` when there is no organization of that id.
    pub async fn set_vendor(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
        vendor: bool,
    ) -> Result<Option<bool>> {
        if !self.reaches_organization(ctx, org_id).await {
            return Ok(None);
        }
        super::vendor::write(&self.am, org_id, vendor).await?;
        Ok(Some(vendor))
    }

    /// The kits that apply to `org`, through studio-kits' `KitPresence`. An
    /// assembly without studio-kits, or one that cannot answer, has none:
    /// the choices that need a kit are then not offered.
    async fn effective_kits(&self, ctx: &SecurityContext, org_id: Uuid) -> Vec<String> {
        use crate::kit_registry::port::KitPresence;
        let Some(kits) = self
            .hub
            .as_ref()
            .and_then(|hub| hub.get::<dyn KitPresence>().ok())
        else {
            return Vec::new();
        };
        match kits.effective(ctx, org_id).await {
            Ok(kits) => kits,
            Err(error) => {
                tracing::warn!(%error, org = %org_id, "studio-organizations: the organization's kits could not be read");
                Vec::new()
            }
        }
    }

    /// The organization's CI (ADR-0090 §3); `None` when the caller does not
    /// reach an organization of that id.
    pub async fn ci(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
    ) -> Result<Option<super::ci::CiView>> {
        if !self.reaches_organization(ctx, org_id).await {
            return Ok(None);
        }
        let stored = super::ci::read(&self.am, org_id).await?;
        let kits = self.effective_kits(ctx, org_id).await;
        Ok(Some(super::ci::view(stored, &kits)))
    }

    /// May the caller choose `org`'s CI? Whoever administers its builds
    /// (its owner, a role with a privilege of [`super::ci::ci_privileges`]),
    /// or a platform administrator. With no kit that administers builds
    /// switched on, its owner or a platform administrator: who may dispose
    /// of it.
    pub async fn may_set_ci(&self, ctx: &SecurityContext, org_id: Uuid) -> bool {
        let privileges = super::ci::ci_privileges();
        if privileges.is_empty() {
            return self.authority.may_dispose(ctx, org_id).await;
        }
        for privilege in privileges {
            if self.authority.may_administer(ctx, org_id, privilege).await {
                return true;
            }
        }
        self.is_platform_admin(ctx).await
    }

    /// Keep `ci` as `org`'s CI, once every kit it needs applies to `org`.
    /// The caller's right to it is checked before.
    pub async fn set_ci(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
        ci: super::ci::Ci,
    ) -> Result<CiChange> {
        if !self.reaches_organization(ctx, org_id).await {
            return Ok(CiChange::NotFound);
        }
        let kits = self.effective_kits(ctx, org_id).await;
        if let Err(why) = super::ci::check(ci, &kits) {
            return Ok(CiChange::KitMissing(why));
        }
        super::ci::write(&self.am, org_id, ci).await?;
        Ok(CiChange::Done(super::ci::view(ci, &kits)))
    }

    /// May the caller change who holds which role in `org`?
    pub async fn may_manage_access(&self, ctx: &SecurityContext, org_id: Uuid) -> bool {
        self.authority
            .may_administer(ctx, org_id, super::access_grants::ACCESS_PRIVILEGE)
            .await
    }

    async fn require_access_organization(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<(), super::access_grants::ChangeError> {
        let tenant = self
            .am
            .get_tenant(ctx, org)
            .await
            .map_err(|_| super::access_grants::ChangeError::NotFound)?;
        if tenant.tenant_type.as_deref() != Some(ORGANIZATION_TENANT_TYPE) {
            return Err(super::access_grants::ChangeError::NotFound);
        }
        Ok(())
    }

    pub async fn access_document(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<(serde_json::Value, i64), super::access_grants::ChangeError> {
        self.require_access_organization(ctx, org).await?;
        super::access_grants::read_document(self.am.as_ref(), ctx, org).await
    }

    pub async fn save_access_document(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        expected: i64,
        draft: serde_json::Value,
    ) -> Result<(serde_json::Value, i64), super::access_grants::ChangeError> {
        self.require_access_organization(ctx, org).await?;
        let (prior, _) = super::access_grants::read_document(self.am.as_ref(), ctx, org).await?;
        let grants = draft
            .get("grants")
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        let attempt = self
            .attempt_access(
                ctx,
                org,
                super::access_audit::ACCESS_CONFIG_SAVED,
                &org.to_string(),
                serde_json::json!({ "model": draft.get("model"), "grants": grants }),
            )
            .await
            .map_err(|e| super::access_grants::ChangeError::Internal(e.into()))?;
        let saved =
            super::access_grants::save_document(self.am.as_ref(), ctx, org, expected, draft).await;
        let mut ended = crate::studio_session::sdk::SessionsEnded::default();
        let mut narrowed = 0;
        if let Ok((next, _)) = &saved {
            for (person, project) in super::access_audit::narrowed_by(&prior, next) {
                narrowed += 1;
                let e = self.narrowed(ctx, org, &person, project).await;
                ended.own += e.own;
                ended.shared += e.shared;
            }
        }
        if let Some(attempt) = attempt {
            match &saved {
                Ok((next, _)) => {
                    attempt
                        .done(serde_json::json!({
                            "model": next.get("model"),
                            "grants": grants,
                            "narrowed": narrowed,
                            "sessions_ended_own": ended.own,
                            "shared_sessions_cut_off": ended.shared,
                        }))
                        .await;
                }
                Err(_) => attempt.failed("the access config was not saved").await,
            }
        }
        let saved = saved?;
        self.announce(
            ctx,
            org,
            super::events::ACCESS_CHANGED,
            serde_json::json!({}),
        )
        .await;
        Ok(saved)
    }

    /// The audit handle: the recorder on the hub; none in a test without one.
    fn audit(&self) -> Option<crate::audit::Audit> {
        self.hub.clone().map(crate::audit::Audit::new)
    }

    /// Write an access change's attempt in organization `org`, ahead of it
    /// (ADR-0092 D6). Where the edition guarantees the audit and the attempt
    /// is not kept, the change is refused.
    pub async fn attempt_access(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        action: &str,
        subject: &str,
        detail: serde_json::Value,
    ) -> Result<Option<crate::audit::Attempt>, crate::audit::AuditUnavailable> {
        let Some(audit) = self.audit() else {
            return Ok(None);
        };
        let event = crate::audit::AuditEvent::new(ctx, org, super::access_audit::GEAR, action)
            .on(subject.to_owned())
            .with(detail);
        audit.attempt(ctx, event).await.map(Some)
    }

    /// Write `organization.created`'s attempt in the new organization `org`,
    /// ahead of its creation, the caller its actor. `mode` is one of
    /// `access_audit::CREATED_*`; `extra` adds ids, never a name or an
    /// address.
    async fn attempt_created(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        mode: &str,
        extra: serde_json::Value,
    ) -> Result<(Option<crate::audit::Attempt>, serde_json::Value), crate::audit::AuditUnavailable>
    {
        let mut detail = serde_json::json!({ "mode": mode, "organization_id": org });
        if let (Some(into), Some(from)) = (detail.as_object_mut(), extra.as_object()) {
            into.extend(from.clone());
        }
        let attempt = self
            .attempt_access(
                ctx,
                org,
                super::access_audit::ORGANIZATION_CREATED,
                &org.to_string(),
                detail.clone(),
            )
            .await?;
        Ok((attempt, detail))
    }

    /// Close `organization.created`'s attempt with how the creation went.
    async fn close_created<T, E>(
        attempt: Option<crate::audit::Attempt>,
        detail: serde_json::Value,
        made: &Result<T, E>,
    ) {
        if let Some(attempt) = attempt {
            match made {
                Ok(_) => attempt.done(detail).await,
                Err(_) => attempt.failed("the organization was not finished").await,
            }
        }
    }

    /// A person's access in `org` was taken away or narrowed, on `project`
    /// or the whole organization: their sessions there end (#1311). A
    /// failure is logged: the change is made and stands.
    pub async fn narrowed(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        person: &str,
        project: Option<Uuid>,
    ) -> crate::studio_session::sdk::SessionsEnded {
        match self
            .memberships
            .access_narrowed(ctx, person, org, project.map(|p| vec![p]))
            .await
        {
            Ok(ended) => ended,
            Err(error) => {
                tracing::warn!(
                    %person,
                    organization = %org,
                    error = %format!("{error:#}"),
                    "studio-organizations: the access was changed and the person's sessions could not be ended"
                );
                crate::studio_session::sdk::SessionsEnded::default()
            }
        }
    }

    /// Onboard an organization for somebody else (#1311): create it, put it
    /// on `access_model`, and invite its first owner by address, whatever the
    /// installation's self-service says. The caller gets no membership of it.
    ///
    /// Who may: a platform administrator (`vendor` `None`), or, with `vendor`
    /// naming an organization flagged a vendor ([`super::vendor`]), somebody
    /// holding `organization.onboard` there (its owner, and its administrators
    /// by the seeded ladder). On that path the tenant and its access model
    /// are written as Studio, the caller being no member of what they make,
    /// and the event is kept in both organizations' trails.
    ///
    /// `resume` names an organization an earlier call created and did not
    /// finish; the tenant is then found, not made again. Only a platform
    /// administrator resumes one that exists: a vendor's administrator naming
    /// an existing organization could otherwise invite an owner into any
    /// organization left without one.
    pub async fn onboard(
        &self,
        ctx: &SecurityContext,
        request: OnboardRequest<'_>,
    ) -> Result<Onboarded, OnboardError> {
        let OnboardRequest {
            name,
            first_owner_email,
            access_model,
            resume,
            vendor,
        } = request;
        match vendor {
            None => {
                if !self.authority.may_administer_platform(ctx).await {
                    return Err(OnboardError::Forbidden);
                }
            }
            Some(vendor) => {
                if !self.may_onboard_for(ctx, vendor).await {
                    return Err(OnboardError::Forbidden);
                }
            }
        }
        let name = clean_name(name).map_err(OnboardError::Invalid)?;
        if !matches!(access_model, "roles" | "tenant") {
            return Err(OnboardError::Invalid(anyhow!(
                "access_model must be roles or tenant"
            )));
        }
        let id = resume.unwrap_or_else(Uuid::new_v4);
        if vendor.is_some() && resume.is_some() && self.am.get_tenant(ctx, id).await.is_ok() {
            return Err(OnboardError::Invalid(anyhow!(
                "organization {id} exists: a vendor's administrator onboards new organizations \
                 only; a platform administrator finishes one that was left unfinished"
            )));
        }
        let mut detail = serde_json::json!({ "organization_id": id, "access_model": access_model });
        if let Some(vendor) = vendor {
            detail["vendor_organization_id"] = serde_json::json!(vendor);
        }
        let mut attempts = Vec::new();
        for org in std::iter::once(id).chain(vendor) {
            let attempt = self
                .attempt_access(
                    ctx,
                    org,
                    super::access_audit::ORGANIZATION_ONBOARDED,
                    &id.to_string(),
                    detail.clone(),
                )
                .await;
            match attempt {
                Ok(Some(attempt)) => attempts.push(attempt),
                Ok(None) => {}
                Err(e) => {
                    for kept in attempts {
                        kept.failed("the audit of the other organization is unavailable")
                            .await;
                    }
                    return Err(OnboardError::Audit(e));
                }
            }
        }
        let mut extra = serde_json::json!({ "resumed": resume.is_some() });
        if let Some(vendor) = vendor {
            extra["vendor_organization_id"] = serde_json::json!(vendor);
        }
        let (created, created_detail) = match self
            .attempt_created(ctx, id, super::access_audit::CREATED_ONBOARDING, extra)
            .await
        {
            Ok(kept) => kept,
            Err(e) => {
                for kept in attempts {
                    kept.failed("the audit of the creation is unavailable")
                        .await;
                }
                return Err(OnboardError::Audit(e));
            }
        };
        let made = self
            .onboard_steps(ctx, id, &name, first_owner_email, access_model, vendor)
            .await;
        Self::close_created(created, created_detail, &made).await;
        for attempt in attempts {
            match &made {
                Ok(done) => {
                    let mut done_detail = detail.clone();
                    done_detail["invitation_id"] = serde_json::json!(done.invitation.id);
                    attempt.done(done_detail).await;
                }
                Err(_) => attempt.failed("the onboarding did not finish").await,
            }
        }
        made
    }

    /// May the caller onboard organizations for `vendor`: it is flagged a
    /// vendor, and the caller holds `organization.onboard` there.
    async fn may_onboard_for(&self, ctx: &SecurityContext, vendor: Uuid) -> bool {
        match super::vendor::read(&self.am, vendor).await {
            Ok(true) => {}
            Ok(false) => return false,
            Err(error) => {
                tracing::warn!(
                    organization = %vendor,
                    error = %format!("{error:#}"),
                    "studio-organizations: cannot read whether the organization is a vendor; onboarding refused"
                );
                return false;
            }
        }
        self.authority
            .may_administer(ctx, vendor, crate::access_config::ORGANIZATION_ONBOARD)
            .await
    }

    async fn onboard_steps(
        &self,
        caller: &SecurityContext,
        id: Uuid,
        name: &str,
        first_owner_email: &str,
        access_model: &str,
        vendor: Option<Uuid>,
    ) -> Result<Onboarded, OnboardError> {
        // A vendor's administrator is no member of what they make: the
        // tenant and its access model are written as Studio.
        let service;
        let ctx = match vendor {
            None => caller,
            Some(_) => {
                service = super::project_create::service_ctx(self.platform_root).map_err(|e| {
                    OnboardError::Failed {
                        id,
                        step: "tenant",
                        error: anyhow!("{e:?}"),
                    }
                })?;
                &service
            }
        };
        let failed = |step: &'static str| {
            move |e: anyhow::Error| OnboardError::Failed { id, step, error: e }
        };
        let name = match self.am.get_tenant(ctx, id).await {
            Ok(tenant) => {
                if tenant.tenant_type.as_deref() != Some(ORGANIZATION_TENANT_TYPE) {
                    return Err(OnboardError::Invalid(anyhow!(
                        "{id} exists and is not an organization"
                    )));
                }
                tenant.name
            }
            Err(_) => {
                let create = CreateTenantRequest::new(
                    id,
                    self.platform_root,
                    name.to_owned(),
                    GtsTypeId::new(ORGANIZATION_TENANT_TYPE),
                );
                self.am
                    .create_tenant(ctx, create)
                    .await
                    .map_err(|e| anyhow!("cannot create organization {id}: {e}"))
                    .map_err(failed("tenant"))?;
                self.prepare_model(ctx, id).await;
                name.to_owned()
            }
        };
        let in_org;
        let ctx = match vendor {
            None => caller,
            Some(_) => {
                in_org =
                    super::project_create::service_ctx(id).map_err(|e| OnboardError::Failed {
                        id,
                        step: "access model",
                        error: anyhow!("{e:?}"),
                    })?;
                &in_org
            }
        };
        if access_model == "roles" {
            super::access_grants::change(self.am.as_ref(), ctx, id, &|doc| {
                doc["model"] = serde_json::json!("roles");
                let seeded = doc
                    .get("roles")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|r| !r.is_empty());
                if !seeded {
                    doc["roles"] = crate::access_config::default_roles();
                }
                Ok(())
            })
            .await
            .map_err(|e| match e {
                super::access_grants::ChangeError::Internal(e) => e,
                other => anyhow!("{other:?}"),
            })
            .map_err(failed("access model"))?;
        }
        let invitation = self
            .memberships
            .invite_first_owner(caller, id, first_owner_email, vendor)
            .await
            .map_err(|e| {
                if e.downcast_ref::<crate::audit::AuditUnavailable>().is_some() {
                    OnboardError::Failed {
                        id,
                        step: "invitation",
                        error: e,
                    }
                } else {
                    OnboardError::Invitation { id, error: e }
                }
            })?;
        self.announce(
            ctx,
            id,
            super::events::ACCESS_CHANGED,
            serde_json::json!({}),
        )
        .await;
        Ok(Onboarded {
            organization: Organization { id, name },
            access_model: access_model.to_owned(),
            invitation,
        })
    }

    /// Change one grant of `org`'s access config as the caller
    /// ([`super::access_grants::change`]), and say so on its channel.
    pub async fn change_access<T>(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
        change: &(dyn Fn(&mut serde_json::Value) -> Result<T, String> + Send + Sync),
    ) -> Result<T, super::access_grants::ChangeError> {
        let out = super::access_grants::change(self.am.as_ref(), ctx, org_id, change).await?;
        self.announce(
            ctx,
            org_id,
            super::events::ACCESS_CHANGED,
            serde_json::json!({}),
        )
        .await;
        Ok(out)
    }

    /// Rename an organization or a workspace, as the caller (account-management
    /// decides whether they may), and say so on the organization's channel.
    pub async fn rename(
        &self,
        ctx: &SecurityContext,
        tenant_id: Uuid,
        name: &str,
    ) -> Result<String> {
        let tenant = self
            .am
            .get_tenant(ctx, tenant_id)
            .await
            .map_err(|e| anyhow!("there is no tenant {tenant_id} for this caller: {e}"))?;
        let kind = tenant.tenant_type.clone().unwrap_or_default();
        if kind != ORGANIZATION_TENANT_TYPE && kind != super::rollups::WORKSPACE_TENANT_TYPE {
            return Err(anyhow!(
                "{tenant_id} is not an organization or a workspace: a project is renamed in \
                 its project config"
            ));
        }
        let renamed = self
            .am
            .update_tenant(
                ctx,
                tenant_id,
                account_management_sdk::UpdateTenantRequest::new().with_name(name),
            )
            .await
            .map_err(|e| anyhow!("cannot rename {tenant_id}: {e}"))?;
        self.announce(
            ctx,
            tenant_id,
            super::events::RENAMED,
            serde_json::json!({ "name": renamed.name, "tenant_type": kind }),
        )
        .await;
        Ok(renamed.name)
    }

    /// Publish `kind` about `tenant` on its organization's channel.
    async fn announce(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        kind: &str,
        payload: serde_json::Value,
    ) {
        let Some(hub) = &self.hub else { return };
        let org = crate::org_scope::org_of(self.am.as_ref(), ctx, tenant).await;
        super::events::publish(hub, org, tenant, kind, payload);
    }

    /// Create an organization owned by the caller, or finish creating one.
    ///
    /// `resume` carries the id from a previous attempt's error. With it, the
    /// creation the caller started there is finished ([`Self::resume`]);
    /// without it, a fresh organization is created.
    ///
    /// The gear decides who may (#1331): `creation` is `open` and the caller
    /// is a signed-in person. The tenant is then created under the platform
    /// root, and the owner grant written, as Studio: the root counts only
    /// for a platform administrator and a service in the PDP, so the
    /// caller's own context is refused there. The caller stays the owner (the
    /// membership names their subject) and the actor of what they asked.
    pub async fn create(
        &self,
        ctx: &SecurityContext,
        name: &str,
        resume: Option<Uuid>,
        creation: super::creation::Creation,
    ) -> Result<Organization, (Step, anyhow::Error, Option<Uuid>)> {
        may_create_own(ctx, creation).map_err(|e| (Step::Refused, e, None))?;
        let name = clean_name(name).map_err(|e| (Step::Name, e, None))?;
        let subject = ctx.subject_id().to_string();

        // `organization.created`, in the new organization's trail, the
        // caller its actor; gated where the edition guarantees the audit.
        let id = resume.unwrap_or_else(Uuid::new_v4);
        let (attempt, detail) = self
            .attempt_created(
                ctx,
                id,
                super::access_audit::CREATED_OPEN,
                serde_json::json!({ "resumed": resume.is_some() }),
            )
            .await
            .map_err(|e| (Step::Audit, anyhow::Error::new(e), None))?;
        let made = match resume {
            Some(id) => self.resume(ctx, &subject, id).await,
            None => self.create_new(ctx, &subject, id, name).await,
        };
        Self::close_created(attempt, detail, &made).await;
        made
    }

    async fn create_new(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        id: Uuid,
        name: String,
    ) -> Result<Organization, (Step, anyhow::Error, Option<Uuid>)> {
        let subject = subject.to_owned();
        let org = {
            let request = CreateTenantRequest::new(
                id,
                self.platform_root,
                name.clone(),
                GtsTypeId::new(ORGANIZATION_TENANT_TYPE),
            );
            let studio = as_studio(self.platform_root).map_err(|e| (Step::Tenant, e, None))?;
            self.am
                .create_tenant(&studio, request)
                .await
                .map_err(|e| match e {
                    CanonicalError::PermissionDenied { .. } => (
                        Step::Refused,
                        anyhow!("cannot create organization: {e}"),
                        None,
                    ),
                    e => (
                        Step::Tenant,
                        anyhow!("cannot create organization: {e}"),
                        None,
                    ),
                })?;
            Organization { id, name }
        };

        // The membership, and the owner grant the PDP reads, in one call:
        // studio-user writes both, the membership first (ADR-0040 §2). The
        // grant is written as Studio in the organization: the caller is
        // named by `subject`.
        let studio = as_studio(org.id).map_err(|e| (Step::Membership, e, Some(org.id)))?;
        self.memberships
            .record_creation(&studio, &subject, org.id)
            .await
            .map_err(|e| (Step::Membership, e, Some(org.id)))?;

        self.prepare_model(ctx, org.id).await;
        Ok(org)
    }

    /// Finish the creation of organization `id` that the caller started:
    /// only an organization they reach, only when they are its creator --
    /// the person whose membership the creation recorded, an active owner by
    /// creation -- and then only the owner grant that membership implies.
    /// No membership is written, so resuming changes nobody's role; anybody
    /// else's resume is refused with nothing written ([`Step::Resume`]).
    async fn resume(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        id: Uuid,
    ) -> Result<Organization, (Step, anyhow::Error, Option<Uuid>)> {
        let refused = |why: String| (Step::Resume, anyhow!(why), None);
        let tenant = self.am.get_tenant(ctx, id).await.map_err(|e| {
            refused(format!(
                "there is no organization {id} for this caller: {e}"
            ))
        })?;
        if tenant.tenant_type.as_deref() != Some(ORGANIZATION_TENANT_TYPE) {
            return Err(refused(format!("{id} is not an organization")));
        }
        // The caller reaches it (read above as them); the grant left is
        // written as Studio, as a creation writes it.
        let studio = as_studio(id).map_err(|e| (Step::Membership, e, Some(id)))?;
        match self.memberships.resume_creation(&studio, subject, id).await {
            Ok(true) => {}
            Ok(false) => {
                return Err(refused(format!(
                    "organization {id} has no creation of yours left to finish"
                )));
            }
            Err(e) => return Err((Step::Membership, e, Some(id))),
        }
        self.prepare_model(ctx, id).await;
        Ok(Organization {
            id,
            name: tenant.name,
        })
    }

    /// Delete an organization: what it holds (with `cascade`), then the
    /// memberships, then the tenant.
    ///
    /// The order is creation's, reversed, and for the same reason creation has
    /// one. The memberships and the personal connections that hang off them live
    /// *inside* the tenant — its metadata holds the connection catalogue — so
    /// removing the tenant first would leave nothing to read them through, and
    /// the credentials of everybody who was in it would stay behind in
    /// credstore. Membership is also the authority for access (ADR-0011 §2):
    /// while it exists the organization is still somebody's, and it must be the
    /// first thing about the organization itself to stop being true. Its
    /// workspaces and projects go before it, while its members still reach them.
    ///
    /// Deleting a tenant is a soft delete with a retention window in
    /// account-management, and it refuses a tenant that still has children — a
    /// workspace or a project. Without `cascade` that refusal is made here,
    /// first, naming what it holds, and nothing is touched: an organization
    /// with work in it is not something to remove by answering one prompt.
    /// With `cascade` the caller asked for that work to go too, after a
    /// confirmation that named it ([`super::tenant_delete`]).
    ///
    /// Idempotent as far as it can be: emptying an organization with no members
    /// removes nothing, and account-management returns the existing tombstone
    /// for a tenant already deleted.
    pub async fn delete(
        &self,
        ctx: &SecurityContext,
        org_id: Uuid,
        cascade: bool,
    ) -> Result<Deletion, RemoveError> {
        let sessions = self.project_sessions();
        let graphs = self.project_graphs();
        let read_model = self.read_model();
        // Also the check that this is an organization: a workspace and a
        // project are tenants too, and this route must not be a way to delete
        // one of those by naming it an organization.
        let held = Remover {
            am: self.am.as_ref(),
            sessions: sessions.as_deref(),
            graphs: graphs.as_deref(),
            read_model: read_model.as_deref(),
        }
        .organization_contents(ctx, org_id, cascade)
        .await?;
        self.announce_deleted(org_id, &held.deleted);
        self.audit_graphs(ctx, Some(org_id), &held).await;

        let evicted = self
            .evictions
            .evict_everybody(ctx, org_id)
            .await
            .map_err(RemoveError::Refused)?;
        self.am.delete_tenant(ctx, org_id).await.map_err(|e| {
            RemoveError::Refused(anyhow!("cannot delete organization {org_id}: {e}"))
        })?;
        // Its own channel: whoever still has it on screen leaves it.
        self.announce_deleted(org_id, &[(org_id, ORGANIZATION_TENANT_TYPE)]);
        let held = held.graphs_settled()?;
        Ok(Deletion {
            people: evicted.people,
            connections: evicted.connections,
            workspaces: held.workspaces,
            projects: held.projects,
            sessions: held.sessions,
            graph_rows: held.graph_rows(),
            graphs_pending: held.graphs_pending(),
        })
    }

    /// May the caller delete this workspace or project? Whoever administers
    /// its organization ([`STRUCTURE_PRIVILEGE`]), or a platform administrator
    /// — the only one who may for a tenant that hangs under no organization.
    pub async fn may_restructure(&self, ctx: &SecurityContext, tenant: Uuid) -> bool {
        match super::sdk::organization_of(self.am.as_ref(), ctx, tenant).await {
            Some(org) => {
                self.authority
                    .may_administer(ctx, org, STRUCTURE_PRIVILEGE)
                    .await
            }
            None => self.is_platform_admin(ctx).await,
        }
    }

    /// Delete a project: its IDE sessions end, then its tenant goes
    /// ([`super::tenant_delete`]). The route checks the caller first.
    pub async fn delete_project(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<Removed, RemoveError> {
        let org = super::sdk::organization_of(self.am.as_ref(), ctx, project).await;
        let sessions = self.project_sessions();
        let graphs = self.project_graphs();
        let read_model = self.read_model();
        let removed = Remover {
            am: self.am.as_ref(),
            sessions: sessions.as_deref(),
            graphs: graphs.as_deref(),
            read_model: read_model.as_deref(),
        }
        .project(ctx, project)
        .await?;
        if let Some(org) = org {
            self.announce_deleted(org, &removed.deleted);
        }
        self.audit_graphs(ctx, org, &removed).await;
        removed.graphs_settled()
    }

    /// Delete a workspace; with `cascade`, its projects first. The route
    /// checks the caller first.
    pub async fn delete_workspace(
        &self,
        ctx: &SecurityContext,
        workspace: Uuid,
        cascade: bool,
    ) -> Result<Removed, RemoveError> {
        let org = super::sdk::organization_of(self.am.as_ref(), ctx, workspace).await;
        let sessions = self.project_sessions();
        let graphs = self.project_graphs();
        let read_model = self.read_model();
        let removed = Remover {
            am: self.am.as_ref(),
            sessions: sessions.as_deref(),
            graphs: graphs.as_deref(),
            read_model: read_model.as_deref(),
        }
        .workspace(ctx, workspace, cascade)
        .await?;
        if let Some(org) = org {
            self.announce_deleted(org, &removed.deleted);
        }
        self.audit_graphs(ctx, org, &removed).await;
        removed.graphs_settled()
    }

    /// The session gear's port, where container sessions run.
    fn project_sessions(
        &self,
    ) -> Option<Arc<dyn crate::studio_session::sdk::ProjectSessionsClientV1>> {
        self.hub.as_ref().and_then(|hub| {
            hub.get::<dyn crate::studio_session::sdk::ProjectSessionsClientV1>()
                .ok()
        })
    }

    /// Where a deleted project's graph is offboarded: graph-storage's client
    /// on the hub, where the gear is linked.
    fn project_graphs(&self) -> Option<Arc<dyn ProjectGraphs>> {
        if let Some(graphs) = &self.graphs {
            return Some(Arc::clone(graphs));
        }
        #[cfg(feature = "graph")]
        {
            let client = self
                .hub
                .as_ref()?
                .get::<dyn graph_storage_sdk::GraphStorageClientV1>()
                .ok()?;
            Some(Arc::new(super::tenant_graph::GraphStorageOffboarding {
                client,
            }))
        }
        #[cfg(not(feature = "graph"))]
        None
    }

    /// The domain model's read model, where it has a database.
    fn read_model(&self) -> Option<Arc<dyn crate::domain_model::mirror::TenantReadModel>> {
        if let Some(read_model) = &self.read_model {
            return Some(Arc::clone(read_model));
        }
        self.hub
            .as_ref()?
            .get::<dyn crate::domain_model::mirror::TenantReadModel>()
            .ok()
    }

    /// `project_graph.offboarded`, one per deleted project whose graph was
    /// asked for, in `org`'s trail (the project's own when it hangs under no
    /// organization): counts only.
    async fn audit_graphs(&self, ctx: &SecurityContext, org: Option<Uuid>, removed: &Removed) {
        let Some(audit) = self.audit() else { return };
        for graph in &removed.graphs {
            let tenant = org.unwrap_or(graph.project);
            let event = crate::audit::AuditEvent::new(
                ctx,
                tenant,
                super::access_audit::GEAR,
                super::access_audit::PROJECT_GRAPH_OFFBOARDED,
            )
            .on(graph.project.to_string());
            let event = match &graph.outcome {
                Ok(r) => event.with(serde_json::json!({
                    "complete": r.complete,
                    "nodes": r.nodes,
                    "edges": r.edges,
                    "types": r.types,
                    "rows": r.rows,
                    "failed_steps": r.failures,
                })),
                Err(_) => {
                    let mut event = event.with(serde_json::json!({
                        "reason": "graph-storage could not be asked to remove the graph",
                    }));
                    event.outcome = studio_kit_ports::audit::Outcome::Failed;
                    event
                }
            };
            audit.note(ctx, event).await;
        }
    }

    /// `tenant.deleted` on `org`'s channel, one per tenant that went.
    fn announce_deleted(&self, org: Uuid, deleted: &[(Uuid, &'static str)]) {
        let Some(hub) = &self.hub else { return };
        for (tenant, kind) in deleted {
            super::events::publish(
                hub,
                org,
                *tenant,
                super::events::DELETED,
                serde_json::json!({ "tenant_type": kind }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_trimmed_and_kept_as_written() {
        assert_eq!(clean_name("  Acme  ").expect("valid"), "Acme");
        assert_eq!(clean_name("Acme Ltd.").expect("valid"), "Acme Ltd.");
    }

    #[test]
    fn a_name_that_is_only_space_is_not_a_name() {
        assert!(clean_name("   ").is_err());
        assert!(clean_name("").is_err());
    }

    #[test]
    fn the_length_limit_counts_characters_not_bytes() {
        assert!(clean_name(&"я".repeat(MAX_NAME_LEN)).is_ok());
        assert!(clean_name(&"a".repeat(MAX_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn two_organizations_may_share_a_name() {
        // Not a uniqueness check anywhere, on purpose: whether somebody wants a
        // second organization called the same thing is their business
        // (ADR-0018 §5). This test exists so removing that stays a decision.
        assert_eq!(
            clean_name("Acme").expect("valid"),
            clean_name("Acme").expect("valid")
        );
    }
}
