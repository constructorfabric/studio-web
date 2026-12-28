//! The steps of a project share (ADR-0086), each with its check of who asks:
//!
//! - **Vendor side** -- start, change the selection, publish, revoke, and the
//!   vendor's lists: the project's organization must be a vendor
//!   (`NOT_A_VENDOR` otherwise) and the caller must reach the project (the
//!   vendor flag is read as the caller, so a project the caller does not
//!   reach is not found).
//! - **Company side** -- the invitations, accept, decline: the caller must be
//!   an owner of the company organization (`NOT_AN_OWNER` otherwise).
//!
//! A company reads its share through these steps only, never the vendor's
//! project: the share's record names the project, the parts' kinds and what
//! each published version copied, nothing more.
//!
//! Every step writes an audit event naming the person, both organizations,
//! the share and, for a version, its number.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::audit::{Attempt, Audit, AuditAction, AuditEvent, Gate};
use studio_kit_ports::git::{GitSpace, GitSpaces};
use studio_kit_ports::org::{OrganizationDirectory, OrganizationVendors};
use studio_kit_ports::project::{NewProject, NewProjectSource, ProjectConfigs, ProjectCreation};
use studio_kit_ports::reach::{NotReached, Reached, TenantReach};
use studio_kit_ports::records::{KitRecords, RecordConflict};
use studio_kit_ports::tasks::{NewRun, TaskQueue};

use super::model_rules;
use super::share::{
    CopiedPart, Ledger, PartKind, PartState, ProjectRepository, ProjectShare, ReceivedShare,
    Refused, RepositoryChoice, SharePart, ShareState, ShareVersion, VersionState,
    checked_selection, linked_project_id, whole_project_parts,
};
use super::store::{self, Failed, GEAR};
use super::task::{ShareLink, Side, SnapshotPayload, TASK_TYPE, owner_and_name};
use super::workspace::{
    CompanyWorkspace, CompanyWorkspaces, FoundBy, Made, ORIGIN_METADATA_TYPE, Placed,
    WORKSPACE_IDS, WorkspaceChoice, WorkspaceOrigin, WorkspacePlan, default_name, same_name,
    vendors_workspace, workspace_id,
};

/// A frozen copy of an artifact part, as its reader answers it.
#[derive(Debug, Clone, PartialEq)]
pub struct Frozen {
    /// The copy: data, never a secret.
    pub content: Value,
    /// How many files it holds (one for a document that is not a set).
    pub files: u32,
}

/// The artifact parts a project has, read as the caller: the owning kits'
/// public reads (project-specs for the specifications, the dependency-map
/// kit for the map, #1220).
#[async_trait]
pub trait Artifacts: Send + Sync {
    /// Whether `project` has a part of `kind` to copy. The dependency map is
    /// offered only where its kit answers for the project.
    async fn offers(&self, ctx: &SecurityContext, project: Uuid, kind: PartKind) -> bool;

    /// The part's frozen copy, now.
    async fn freeze(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kind: PartKind,
    ) -> Result<Frozen, String>;
}

/// What the steps reach out through. Each is resolved per request from the
/// ClientHub (`rest`), or a test's double.
#[derive(Clone)]
pub struct Ports {
    /// The core's check that the caller reaches an organization: the proof
    /// the directory, the Git spaces and the project creation take.
    pub reach: Arc<dyn TenantReach>,
    pub records: Arc<dyn KitRecords>,
    pub vendors: Arc<dyn OrganizationVendors>,
    pub directory: Arc<dyn OrganizationDirectory>,
    /// The audit: an assembly without the audit kit keeps nothing.
    pub audit: Audit,
    pub artifacts: Arc<dyn Artifacts>,
    pub spaces: Option<Arc<dyn GitSpaces>>,
    pub queue: Option<Arc<dyn TaskQueue>>,
    /// The project's repositories with their connections (Share project).
    pub configs: Option<Arc<dyn ProjectConfigs>>,
    /// The company's project, made as Studio once the share is accepted.
    pub creation: Option<Arc<dyn ProjectCreation>>,
    /// The company's workspaces, where that project goes (ADR-0086
    /// Amendment 3); without them it goes to the company's first workspace.
    pub workspaces: Option<Arc<dyn CompanyWorkspaces>>,
}

/// What accepting a share came to: the share once its company project was
/// asked for, the workspace that project goes to, and why the project was
/// not made now when it was asked for and was not.
#[derive(Debug, Clone, PartialEq)]
pub struct Accepted {
    pub share: ProjectShare,
    pub workspace: Option<Placed>,
    pub project_error: Option<String>,
}

/// What Share project asks (ADR-0086 Amendment 1): the whole project, with
/// one company organization.
#[derive(Debug, Clone, Default)]
pub struct ShareProject {
    pub project: Uuid,
    pub company: Uuid,
    /// Rows changed from the proposal: another name, another ref.
    pub repositories: Vec<RepositoryChoice>,
    /// The artifact parts beside the repositories.
    pub artifacts: Vec<PartKind>,
    /// Whether a company repository a version makes is private; the share's
    /// (yes for a new one) when absent.
    pub private: Option<bool>,
    /// The product's name in the snapshots' commit subject.
    pub product_name: Option<String>,
}

/// The proposal Share project starts from.
#[derive(Debug, Clone)]
pub struct SharePlan {
    pub company_name: String,
    /// The company's Git space, where the repositories go.
    pub space: Option<GitSpace>,
    /// A repository part per repository of the project, named.
    pub parts: Vec<SharePart>,
    /// The live share of the project with this company, shared again.
    pub share: Option<ProjectShare>,
    /// The artifact kinds the project offers.
    pub offered: Vec<PartKind>,
}

/// The type of the company's project: the Vendor code kit's "Work on vendor
/// code" (ADR-0073 Amendment 3).
pub const WORK_ON_VENDOR_CODE_TYPE: &str =
    "gts.cf.studio.domain.project.v1~cf.studio.kit_vendor_code.project.v1~";
/// This kit, the company project's type kit.
pub const VENDOR_CODE_KIT: &str = "vendor-code";
/// The kit that reads a project's map from its repositories (#1220).
pub const DEPENDENCY_MAP_KIT: &str = "dependency-map";
/// The branch a company's project checks its repositories out at: the
/// first snapshot's, and the company's own after.
const COMPANY_BRANCH: &str = "main";

/// Why a step was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denied {
    NotFound(String),
    /// The project's organization is no vendor.
    NotAVendor,
    /// The caller is no owner of the company organization.
    NotAnOwner,
    Invalid {
        field: String,
        why: String,
    },
    /// The share's state does not allow the step (`reason` names it).
    State {
        reason: &'static str,
        why: String,
    },
    Unavailable(String),
}

pub const NOT_A_VENDOR: &str = "NOT_A_VENDOR";
pub const NOT_AN_OWNER: &str = "NOT_AN_OWNER";
pub const PART_NOT_OFFERED: &str = "PART_NOT_OFFERED";

fn invalid(field: impl Into<String>, why: impl Into<String>) -> Denied {
    Denied::Invalid {
        field: field.into(),
        why: why.into(),
    }
}

fn not_found(id: Uuid) -> Denied {
    Denied::NotFound(format!("share {id} is not found"))
}

/// The longest workspace name account-management keeps.
const WORKSPACE_NAME_MAX: usize = 255;

/// Account-management's refusal of a new workspace, as the accept says it.
fn workspace_refused(e: &toolkit_canonical_errors::CanonicalError) -> Denied {
    use toolkit_canonical_errors::CanonicalError as E;
    match e {
        E::InvalidArgument { .. } | E::AlreadyExists { .. } | E::FailedPrecondition { .. } => {
            invalid("workspace_name", format!("the workspace was not made: {e}"))
        }
        E::PermissionDenied { .. } => Denied::NotAnOwner,
        _ => Denied::Unavailable(format!("the workspace was not made: {e}")),
    }
}

/// What a refusal says, in words.
fn denied_text(d: &Denied) -> String {
    match d {
        Denied::NotFound(why) | Denied::Unavailable(why) => why.clone(),
        Denied::NotAVendor => NOT_A_VENDOR.to_owned(),
        Denied::NotAnOwner => NOT_AN_OWNER.to_owned(),
        Denied::Invalid { field, why } => format!("{field}: {why}"),
        Denied::State { why, .. } => why.clone(),
    }
}

impl From<Refused> for Denied {
    fn from(r: Refused) -> Self {
        match r {
            Refused::State(reason, why) => Denied::State { reason, why },
            Refused::VersionFinal(n) => Denied::State {
                reason: "VERSION_FINAL",
                why: format!("version {n} is final"),
            },
            Refused::NoVersion(n) => Denied::NotFound(format!("version {n} is not found")),
            Refused::NoShare => Denied::NotFound("the share is not found".to_owned()),
        }
    }
}

impl From<Failed<Denied>> for Denied {
    fn from(f: Failed<Denied>) -> Self {
        match f {
            Failed::Refused(d) => d,
            Failed::Store(e) => Denied::Unavailable(format!("{e:#}")),
        }
    }
}

impl From<Failed<Refused>> for Denied {
    fn from(f: Failed<Refused>) -> Self {
        match f {
            Failed::Refused(r) => r.into(),
            Failed::Store(e) => Denied::Unavailable(format!("{e:#}")),
        }
    }
}

pub fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// Which side of a share the caller stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Vendor,
    Company,
}

impl Ports {
    /// The vendor organization of `project`, once the caller is shown to
    /// reach the project and the organization is a vendor: the core's proof
    /// of it, its tenant the vendor.
    async fn vendor_side(&self, ctx: &SecurityContext, project: Uuid) -> Result<Reached, Denied> {
        let org = match self.vendors.vendor_of(ctx, project).await {
            Err(e) => {
                return Err(Denied::Unavailable(format!(
                    "whether the organization is a vendor is unknown: {e:#}"
                )));
            }
            Ok(None) => return Err(Denied::NotFound(format!("project {project} is not found"))),
            Ok(Some((_, false))) => return Err(Denied::NotAVendor),
            Ok(Some((org, true))) => org,
        };
        match self.reach.reach_organization_of(ctx, project).await {
            Ok(reached) if reached.tenant() == org => Ok(reached),
            Ok(_) | Err(NotReached::Refused(_)) => {
                Err(Denied::NotFound(format!("project {project} is not found")))
            }
            Err(NotReached::Unavailable(why)) => Err(Denied::Unavailable(why)),
        }
    }

    /// The caller owns `org`: the core's proof that it reaches it.
    async fn company_side(&self, ctx: &SecurityContext, org: Uuid) -> Result<Reached, Denied> {
        if !self.directory.is_owner(ctx, org).await {
            return Err(Denied::NotAnOwner);
        }
        match self.reach.reach(ctx, org).await {
            Ok(reached) => Ok(reached),
            Err(NotReached::Refused(_)) => Err(Denied::NotAnOwner),
            Err(NotReached::Unavailable(why)) => Err(Denied::Unavailable(why)),
        }
    }

    /// The core's proof that the caller reaches `org`: a tenant they do
    /// not reach reads as not found.
    async fn reached(&self, ctx: &SecurityContext, org: Uuid) -> Result<Reached, Denied> {
        match self.reach.reach(ctx, org).await {
            Ok(reached) => Ok(reached),
            Err(NotReached::Refused(_)) => Err(Denied::NotFound(format!("{org} is not found"))),
            Err(NotReached::Unavailable(why)) => Err(Denied::Unavailable(why)),
        }
    }

    /// `org`'s ledger, read on `within`'s proof.
    async fn ledger(&self, within: &Reached, org: Uuid) -> Result<Ledger, Denied> {
        store::ledger(self.records.as_ref(), within, org)
            .await
            .map_err(|e| Denied::Unavailable(format!("{e:#}")))
    }

    /// The audit's event of a step: in the tenant `at` proves (the side that
    /// took it), with the other side as a party, so both read it (ADR-0086,
    /// ADR-0092 D3).
    async fn note(&self, ctx: &SecurityContext, at: &Reached, action: &str, detail: Value) {
        self.audit.note(ctx, share_event(at, action, detail)).await;
    }

    /// A gated step written ahead, before it changes anything (ADR-0092
    /// D5, D6). Where the edition guarantees the audit and the attempt is
    /// not kept, the step is refused: `503`, the detail starting
    /// `AUDIT_UNAVAILABLE`, and nothing changed.
    async fn attempt(
        &self,
        ctx: &SecurityContext,
        at: &Reached,
        action: &str,
        detail: Value,
    ) -> Result<Attempt, Denied> {
        self.audit
            .attempt(ctx, share_event(at, action, detail))
            .await
            .map_err(|unavailable| Denied::Unavailable(unavailable.detail()))
    }

    /// The company's name, once it is another organization of this
    /// installation than the vendor (`vendor`, the vendor side's proof).
    async fn company(&self, vendor: &Reached, company: Uuid) -> Result<String, Denied> {
        if company == vendor.tenant() {
            return Err(invalid(
                "company_organization_id",
                "a share goes to another organization",
            ));
        }
        match self.directory.organization(vendor, company).await {
            Ok(Some(name)) => Ok(name),
            Ok(None) => Err(invalid(
                "company_organization_id",
                "no organization of this installation",
            )),
            Err(e) => Err(Denied::Unavailable(format!("{e:#}"))),
        }
    }

    /// The project's repositories, in its order, each once and with its
    /// connection, read as the caller.
    async fn project_repositories(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<Vec<ProjectRepository>, Denied> {
        let Some(configs) = &self.configs else {
            return Err(Denied::Unavailable(
                "the project's sources are not readable in this deployment".to_owned(),
            ));
        };
        let sources = configs
            .source_connections(ctx, project)
            .await
            .map_err(Denied::Unavailable)?;
        let mut out: Vec<ProjectRepository> = Vec::new();
        for s in sources {
            let Some(connection_id) = s.connection_id else {
                continue;
            };
            let path = s.full_path.trim().trim_matches('/').to_owned();
            if path.is_empty() || out.iter().any(|r| r.full_path.eq_ignore_ascii_case(&path)) {
                continue;
            }
            out.push(ProjectRepository {
                connection_id,
                full_path: path,
                branch: s.branch,
            });
        }
        Ok(out)
    }

    /// What Share project proposes for `project` and `company`: a row per
    /// repository of the project with the company repository it goes to,
    /// the names the live share gave kept.
    pub async fn plan(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        company: Uuid,
    ) -> Result<SharePlan, Denied> {
        let vendor_at = self.vendor_side(ctx, project).await?;
        let vendor = vendor_at.tenant();
        let company_name = self.company(&vendor_at, company).await?;
        let repositories = self.project_repositories(ctx, project).await?;
        let share = live_share(&self.ledger(&vendor_at, vendor).await?, project, company);
        let previous = share
            .as_ref()
            .map(|s| s.selection.clone())
            .unwrap_or_default();
        let parts = whole_project_parts(&repositories, &previous, &[])
            .map_err(|b| invalid(b.field, b.why))?;
        let space = match &self.spaces {
            Some(spaces) => spaces
                .space_of(&vendor_at, company)
                .await
                .map_err(|e| Denied::Unavailable(format!("{e:#}")))?,
            None => None,
        };
        let mut offered = Vec::new();
        for kind in [PartKind::Specifications, PartKind::DependencyMap] {
            if self.artifacts.offers(ctx, project, kind).await {
                offered.push(kind);
            }
        }
        Ok(SharePlan {
            company_name,
            space,
            parts,
            share,
            offered,
        })
    }

    /// Share the whole project with a company (ADR-0086 Amendment 1): every
    /// repository of its Sources, named as asked or proposed, and the
    /// artifacts asked for; the live share with that company is shared
    /// again, else a new one starts. The next version is published at once.
    pub async fn share_project(
        &self,
        ctx: &SecurityContext,
        req: ShareProject,
    ) -> Result<(ProjectShare, ShareVersion), Denied> {
        let vendor_at = self.vendor_side(ctx, req.project).await?;
        let vendor = vendor_at.tenant();
        self.company(&vendor_at, req.company).await?;
        let repositories = self.project_repositories(ctx, req.project).await?;
        if repositories.is_empty() {
            return Err(invalid(
                "project_id",
                "the project has no repositories in its Sources to share",
            ));
        }
        let live = live_share(
            &self.ledger(&vendor_at, vendor).await?,
            req.project,
            req.company,
        );
        let previous = live
            .as_ref()
            .map(|s| s.selection.clone())
            .unwrap_or_default();
        let mut parts = whole_project_parts(&repositories, &previous, &req.repositories)
            .map_err(|b| invalid(b.field, b.why))?;
        for (i, kind) in req.artifacts.iter().enumerate() {
            if !kind.is_artifact() {
                return Err(invalid(
                    format!("artifacts[{i}]"),
                    "the repositories are the project's; artifacts are specifications or dependency-map",
                ));
            }
            if !parts.iter().any(|p| p.kind == *kind) {
                parts.push(SharePart {
                    kind: *kind,
                    repository: None,
                });
            }
        }
        let selection = self.selection(ctx, req.project, parts).await?;
        let product_name = req
            .product_name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty());
        let id = match live {
            Some(s) => s.id,
            None => {
                self.start(ctx, req.project, req.company, selection.clone())
                    .await?
                    .id
            }
        };
        let at = now();
        store::update(self.records.as_ref(), &vendor_at, vendor, |l| {
            let s = l.share_mut(id).ok_or(Refused::NoShare)?;
            s.select(selection.clone(), &at)?;
            s.whole_project = true;
            if let Some(p) = req.private {
                s.private = p;
            }
            if product_name.is_some() {
                s.product_name = product_name.clone();
            }
            Ok::<_, Refused>(())
        })
        .await?;
        let version = self.publish(ctx, id, Some(vendor)).await?;
        let share = self
            .ledger(&vendor_at, vendor)
            .await?
            .share(id)
            .cloned()
            .ok_or_else(|| not_found(id))?;
        self.note(
            ctx,
            &vendor_at,
            "project_share.project_shared",
            detail(
                &share,
                Some(version.number),
                json!({ "parts": part_keys(&share.selection) }),
            ),
        )
        .await;
        Ok((share, version))
    }

    /// Make or extend the company's project of share `id`, when it is
    /// accepted and its newest published version is not in the project yet,
    /// under `reached` (the vendor's proof, or the accepting owner's of the
    /// company). `Err` says why it was asked for and not made (logged too).
    async fn link(
        &self,
        ctx: &SecurityContext,
        reached: &Reached,
        vendor: Uuid,
        id: Uuid,
    ) -> Result<(), String> {
        let Some(creation) = &self.creation else {
            return Ok(());
        };
        match ensure_linked(
            self.records.as_ref(),
            creation.as_ref(),
            reached,
            vendor,
            id,
        )
        .await
        {
            Ok(Some((project, run))) => {
                if let Ok(ledger) = self.ledger(reached, vendor).await
                    && let Some(share) = ledger.share(id)
                {
                    // Taken by the vendor's publish, on its proof; the
                    // company reads it as a party.
                    self.note(
                        ctx,
                        reached,
                        "project_share.company_project",
                        detail(
                            share,
                            share.linked_version,
                            json!({ "linked_project_id": project, "run_id": run }),
                        ),
                    )
                    .await;
                }
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(share = %id, "studio-vendor-code: the company's project was not made: {e:?}");
                return Err(denied_text(&e));
            }
        }
        Ok(())
    }

    /// The parts asked for, checked, each offered by the project.
    async fn selection(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        parts: Vec<SharePart>,
    ) -> Result<Vec<SharePart>, Denied> {
        let parts = checked_selection(parts).map_err(|b| invalid(b.field, b.why))?;
        for p in parts.iter().filter(|p| p.kind.is_artifact()) {
            if !self.artifacts.offers(ctx, project, p.kind).await {
                return Err(Denied::State {
                    reason: PART_NOT_OFFERED,
                    why: format!(
                        "the project has no {} to share{}",
                        p.kind.as_str(),
                        if p.kind == PartKind::DependencyMap {
                            ": the dependency-map kit is not installed for it"
                        } else {
                            ""
                        }
                    ),
                });
            }
        }
        Ok(parts)
    }

    /// Start sharing `project` with `company`: the share is invited, and the
    /// company finds the invitation.
    pub async fn start(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        company: Uuid,
        parts: Vec<SharePart>,
    ) -> Result<ProjectShare, Denied> {
        let vendor_at = self.vendor_side(ctx, project).await?;
        let vendor = vendor_at.tenant();
        let company_name = self.company(&vendor_at, company).await?;
        let selection = self.selection(ctx, project, parts).await?;
        let at = now();
        let mut share = ProjectShare::invite(
            Uuid::new_v4(),
            vendor,
            project,
            company,
            selection,
            ctx.subject_id(),
            &at,
        );
        share.project_name = self
            .directory
            .name_of(&vendor_at, project)
            .await
            .ok()
            .flatten();
        share.vendor_name = self
            .directory
            .name_of(&vendor_at, vendor)
            .await
            .ok()
            .flatten();
        share.company_name = Some(company_name);
        let started = detail(
            &share,
            None,
            json!({ "parts": part_keys(&share.selection) }),
        );
        let attempt = self
            .attempt(ctx, &vendor_at, "project_share.started", started.clone())
            .await?;
        let made = self.record_start(&vendor_at, &share, &at).await;
        close(attempt, &made, |()| started).await;
        made?;
        Ok(share)
    }

    /// Record a started share: the company's pointer first, since a share
    /// the company cannot find would be an invitation nobody sees, and a
    /// pointer to nothing is skipped; then the vendor's share. Both on the
    /// vendor's proof (`vendor_at`): a share lands in the company.
    async fn record_start(
        &self,
        vendor_at: &Reached,
        share: &ProjectShare,
        at: &str,
    ) -> Result<(), Denied> {
        let pointer = ReceivedShare {
            share_id: share.id,
            vendor_organization_id: share.vendor_organization_id,
            at: at.to_owned(),
        };
        store::update(
            self.records.as_ref(),
            vendor_at,
            share.company_organization_id,
            |l| {
                l.received.push(pointer.clone());
                Ok::<_, Denied>(())
            },
        )
        .await?;
        let given = share.clone();
        store::update(
            self.records.as_ref(),
            vendor_at,
            share.vendor_organization_id,
            |l| {
                l.given.push(given.clone());
                Ok::<_, Denied>(())
            },
        )
        .await?;
        Ok(())
    }

    /// The shares an organization gives, or those of one project. `org` is
    /// the caller's home when neither is named.
    pub async fn given(
        &self,
        ctx: &SecurityContext,
        org: Option<Uuid>,
        project: Option<Uuid>,
    ) -> Result<Vec<ProjectShare>, Denied> {
        let org = match project.or(org) {
            Some(t) => match self.vendors.vendor_of(ctx, t).await {
                Ok(Some((org, _))) => org,
                Ok(None) => return Err(Denied::NotFound(format!("{t} is not found"))),
                Err(e) => return Err(Denied::Unavailable(format!("{e:#}"))),
            },
            None => ctx.subject_tenant_id(),
        };
        let within = self.reached(ctx, org).await?;
        let mut shares = self.ledger(&within, org).await?.given;
        if let Some(p) = project {
            shares.retain(|s| s.project_id == p);
        }
        shares.sort_by(|a, b| b.invited_at.cmp(&a.invited_at));
        Ok(shares)
    }

    /// Share `id`, as the vendor's record has it, and the side the caller
    /// reads it from: the vendor's when `org` (the caller's home when absent)
    /// gives it, the company's when it received it.
    pub async fn find(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<(ProjectShare, Seen), Denied> {
        self.found(ctx, id, org)
            .await
            .map(|(share, seen, _)| (share, seen))
    }

    /// [`Self::find`], with the core's proof of the side the caller stands
    /// on: the vendor organization's, or the company's.
    async fn found(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<(ProjectShare, Seen, Reached), Denied> {
        let home = org.unwrap_or_else(|| ctx.subject_tenant_id());
        let home_at = self.reached(ctx, home).await.map_err(|d| match d {
            Denied::NotFound(_) => not_found(id),
            d => d,
        })?;
        let ledger = self.ledger(&home_at, home).await?;
        if let Some(share) = ledger.share(id) {
            let vendor_at = self.vendor_side(ctx, share.project_id).await?;
            return Ok((share.clone(), Seen::Vendor, vendor_at));
        }
        if let Some(r) = ledger.received(id) {
            let company_at = self.company_side(ctx, home).await?;
            let vendor = r.vendor_organization_id;
            let share = self
                .ledger(&company_at, vendor)
                .await?
                .share(id)
                .cloned()
                .filter(|s| s.company_organization_id == home)
                .ok_or_else(|| not_found(id))?;
            return Ok((share, Seen::Company, company_at));
        }
        Err(not_found(id))
    }

    /// The vendor's share `id`, after the vendor side's check, and its
    /// proof.
    async fn vendors_share(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<(ProjectShare, Reached), Denied> {
        match self.found(ctx, id, org).await? {
            (share, Seen::Vendor, vendor_at) => Ok((share, vendor_at)),
            // The company does not act on the vendor's side.
            (_, Seen::Company, _) => Err(not_found(id)),
        }
    }

    /// Change what the next version copies.
    pub async fn select(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
        parts: Vec<SharePart>,
    ) -> Result<ProjectShare, Denied> {
        let (share, vendor_at) = self.vendors_share(ctx, id, org).await?;
        let selection = self.selection(ctx, share.project_id, parts).await?;
        let at = now();
        let changed = store::update(
            self.records.as_ref(),
            &vendor_at,
            share.vendor_organization_id,
            |l| {
                let s = l.share_mut(id).ok_or(Refused::NoShare)?;
                s.select(selection.clone(), &at)?;
                Ok::<_, Refused>(s.clone())
            },
        )
        .await?;
        self.note(
            ctx,
            &vendor_at,
            "project_share.selection_changed",
            detail(
                &changed,
                None,
                json!({ "parts": part_keys(&changed.selection) }),
            ),
        )
        .await;
        Ok(changed)
    }

    /// Publish the next version: its artifacts frozen now, its repositories
    /// copied by `vendor_code.snapshot` runs into the company's Git space
    /// (or the repository a part names, while the company has none).
    /// Answers the version as it starts.
    pub async fn publish(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<ShareVersion, Denied> {
        let (share, vendor_at) = self.vendors_share(ctx, id, org).await?;
        let attempt = self
            .attempt(
                ctx,
                &vendor_at,
                "project_share.version_published",
                detail(&share, None, json!({})),
            )
            .await?;
        let made = self.publish_version(ctx, &vendor_at, &share).await;
        close(attempt, &made, |(shared, version)| {
            detail(
                shared,
                Some(version.number),
                json!({ "state": version.state.as_str(), "parts": version.parts.iter().map(CopiedPart::key).collect::<Vec<_>>() }),
            )
        })
        .await;
        let (_, version) = made?;
        // Published with the share accepted: the company's project is made
        // or extended now (ADR-0086 Amendment 1).
        if version.state == VersionState::Published {
            // Not made now: logged, and asked for again by the next version.
            let _ = self
                .link(ctx, &vendor_at, share.vendor_organization_id, share.id)
                .await;
        }
        Ok(version)
    }

    /// Number share `share`'s next version and copy its selection into it:
    /// the share as it stands after, and the version.
    async fn publish_version(
        &self,
        ctx: &SecurityContext,
        vendor_at: &Reached,
        share: &ProjectShare,
    ) -> Result<(ProjectShare, ShareVersion), Denied> {
        let id = share.id;
        let vendor = share.vendor_organization_id;
        // A whole-project share reads the project's repositories again: one
        // added since joins this version, one removed leaves it.
        let refreshed = if share.whole_project && share.is_live() {
            let repositories = self.project_repositories(ctx, share.project_id).await?;
            let mut parts = whole_project_parts(&repositories, &share.selection, &[])
                .map_err(|b| invalid(b.field, b.why))?;
            parts.extend(
                share
                    .selection
                    .iter()
                    .filter(|p| p.kind.is_artifact())
                    .cloned(),
            );
            Some(checked_selection(parts).map_err(|b| invalid(b.field, b.why))?)
        } else {
            None
        };
        let at = now();
        let (number, selection) = store::update(self.records.as_ref(), vendor_at, vendor, |l| {
            let s = l.share_mut(id).ok_or(Refused::NoShare)?;
            if let Some(parts) = &refreshed {
                s.select(parts.clone(), &at)?;
            }
            let n = s.begin_version(ctx.subject_id(), &at)?;
            Ok::<_, Refused>((n, s.selection.clone()))
        })
        .await?;

        // The artifacts, frozen at this moment.
        for part in selection.iter().filter(|p| p.kind.is_artifact()) {
            let copied = match self
                .artifacts
                .freeze(ctx, share.project_id, part.kind)
                .await
            {
                Ok(frozen) => {
                    match store::keep_artifact(
                        self.records.as_ref(),
                        vendor_at,
                        vendor,
                        part.kind,
                        &frozen.content,
                    )
                    .await
                    {
                        Ok((artifact_id, hash)) => CopiedPart {
                            state: Some(PartState::Copied),
                            artifact_id: Some(artifact_id),
                            content_hash: Some(hash),
                            files: Some(frozen.files),
                            ..CopiedPart::default()
                        },
                        Err(e) => failed_part(format!("{e:#}")),
                    }
                }
                Err(why) => failed_part(why),
            };
            self.record(vendor_at, vendor, id, number, &part.key(), copied)
                .await?;
        }

        // The repositories, each by a snapshot run.
        let space = match (
            &self.spaces,
            selection.iter().any(|p| !p.kind.is_artifact()),
        ) {
            (Some(spaces), true) => spaces
                .space_of(vendor_at, share.company_organization_id)
                .await
                .map_err(|e| Denied::Unavailable(format!("{e:#}")))?,
            _ => None,
        };
        let label = share
            .product_name
            .clone()
            .or_else(|| share.project_name.clone())
            .unwrap_or_else(|| "Vendor".to_owned());
        for (index, part) in selection.iter().enumerate() {
            let Some(r) = &part.repository else {
                continue;
            };
            let key = part.key();
            let (target, in_space) = match (&space, &r.target) {
                (Some(space), _) => {
                    let name = r
                        .name
                        .clone()
                        .unwrap_or_else(|| owner_and_name(&r.full_path).1.to_owned());
                    (
                        Side {
                            tenant: share.company_organization_id,
                            connection_id: space.connection_id,
                            repository: format!("{}/{name}", space.owner.trim_matches('/')),
                        },
                        true,
                    )
                }
                (None, Some(t)) => (
                    Side {
                        tenant: t.tenant,
                        connection_id: t.connection_id,
                        repository: t.repository.trim().trim_matches('/').to_owned(),
                    },
                    false,
                ),
                (None, None) => {
                    let why = "the company organization has no Git space yet, and the part \
                               names no repository to copy into";
                    self.record(
                        vendor_at,
                        vendor,
                        id,
                        number,
                        &key,
                        failed_part(why.to_owned()),
                    )
                    .await?;
                    continue;
                }
            };
            let payload = SnapshotPayload {
                source: Side {
                    tenant: vendor,
                    connection_id: r.connection_id,
                    repository: r.full_path.clone(),
                },
                git_ref: r.git_ref.clone(),
                target: target.clone(),
                label: label.clone(),
                private: share.private,
                company: share.company_name.clone(),
                project_id: Some(share.project_id),
                share: Some(ShareLink {
                    share_id: id,
                    vendor_organization_id: vendor,
                    version: number,
                    part: key.clone(),
                    index,
                }),
                target_in_git_space: in_space,
            };
            match self.enqueue(vendor_at, &payload).await {
                Ok(run_id) => {
                    let pending = CopiedPart {
                        state: Some(PartState::Copying),
                        source_repository: Some(r.full_path.clone()),
                        git_ref: Some(r.git_ref.clone()),
                        target_tenant: Some(target.tenant),
                        target_connection_id: Some(target.connection_id),
                        target_repository: Some(target.repository.clone()),
                        run_id: Some(run_id),
                        ..CopiedPart::default()
                    };
                    self.record(vendor_at, vendor, id, number, &key, pending)
                        .await?;
                }
                Err(why) => {
                    self.record(vendor_at, vendor, id, number, &key, failed_part(why))
                        .await?;
                }
            }
        }
        let after = self.ledger(vendor_at, vendor).await?;
        let shared = after.share(id).ok_or_else(|| not_found(id))?;
        let version = shared
            .version(number)
            .cloned()
            .ok_or_else(|| Denied::NotFound(format!("version {number} is not found")))?;
        Ok((shared.clone(), version))
    }

    /// Queue `p`'s snapshot in the vendor's organization, on the core's proof
    /// of it (`vendor_at`): the queue files a run only in the tenant proven.
    async fn enqueue(&self, vendor_at: &Reached, p: &SnapshotPayload) -> Result<Uuid, String> {
        let Some(queue) = &self.queue else {
            return Err("background work is not available in this deployment".to_owned());
        };
        let partition = format!("{}:{}", p.target.connection_id, p.target.repository);
        // One run per part of a version: a resend queues none twice.
        let key = p
            .share
            .as_ref()
            .map(|l| format!("{TASK_TYPE}:{}:{}:{}", l.share_id, l.version, l.part));
        let value = serde_json::to_value(p).map_err(|e| format!("{e:#}"))?;
        queue
            .enqueue(
                vendor_at,
                NewRun {
                    tenant: p.source.tenant,
                    task_type: TASK_TYPE,
                    payload: value,
                    partition_key: Some(&partition),
                    idempotency_key: key.as_deref(),
                    coalesce_queued: false,
                    notify_workspace_id: None,
                },
            )
            .await
            .map_err(|e| format!("the snapshot could not be queued: {e:#}"))
    }

    /// Record what was copied of one part of a version, on the vendor's
    /// proof.
    async fn record(
        &self,
        vendor_at: &Reached,
        vendor: Uuid,
        id: Uuid,
        number: u32,
        key: &str,
        copied: CopiedPart,
    ) -> Result<(), Denied> {
        record_part(
            self.records.as_ref(),
            vendor_at,
            vendor,
            id,
            number,
            key,
            copied,
        )
        .await
    }

    /// The share's versions, newest first. The company reads the published
    /// ones only.
    pub async fn versions(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<(ProjectShare, Seen, Vec<ShareVersion>), Denied> {
        let (share, seen) = self.find(ctx, id, org).await?;
        let mut versions = share.versions.clone();
        if seen == Seen::Company {
            versions.retain(|v| v.state == super::share::VersionState::Published);
        }
        versions.sort_by_key(|v| std::cmp::Reverse(v.number));
        Ok((share, seen, versions))
    }

    /// The vendor revokes: no version after; the invitation is withdrawn.
    pub async fn revoke(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<ProjectShare, Denied> {
        let (share, vendor_at) = self.vendors_share(ctx, id, org).await?;
        let attempt = self
            .attempt(
                ctx,
                &vendor_at,
                "project_share.revoked",
                detail(&share, share.latest_published(), json!({})),
            )
            .await?;
        let at = now();
        let made = store::update(
            self.records.as_ref(),
            &vendor_at,
            share.vendor_organization_id,
            |l| {
                let s = l.share_mut(id).ok_or(Refused::NoShare)?;
                s.revoke(ctx.subject_id(), &at)?;
                Ok::<_, Refused>(s.clone())
            },
        )
        .await
        .map_err(Denied::from);
        close(attempt, &made, |revoked| {
            detail(revoked, revoked.latest_published(), json!({}))
        })
        .await;
        made
    }

    /// The shares organization `org` (the caller's home when absent)
    /// received: its invitations and the shares it accepted. Its owners'.
    pub async fn received(
        &self,
        ctx: &SecurityContext,
        org: Option<Uuid>,
    ) -> Result<Vec<ProjectShare>, Denied> {
        let org = org.unwrap_or_else(|| ctx.subject_tenant_id());
        let company_at = self.company_side(ctx, org).await?;
        let pointers = self.ledger(&company_at, org).await?.received;
        let mut out = Vec::new();
        for r in pointers {
            let Ok(vendor) = self.ledger(&company_at, r.vendor_organization_id).await else {
                continue;
            };
            if let Some(s) = vendor
                .share(r.share_id)
                .filter(|s| s.company_organization_id == org)
            {
                out.push(s.clone());
            }
        }
        out.sort_by(|a, b| b.invited_at.cmp(&a.invited_at));
        Ok(out)
    }

    /// An owner of the company accepts or declines share `id`; an accepted
    /// share's project goes to the vendor's workspace ([`Self::accept`]).
    pub async fn answer(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
        accept: bool,
    ) -> Result<ProjectShare, Denied> {
        if accept {
            return Ok(self
                .accept(ctx, id, org, WorkspaceChoice::Vendors)
                .await?
                .share);
        }
        let (share, company_at) = self.company_share(ctx, id, org).await?;
        let at = now();
        let answered = store::update(
            self.records.as_ref(),
            &company_at,
            share.vendor_organization_id,
            |l| {
                let s = l.share_mut(id).ok_or(Refused::NoShare)?;
                s.decline(ctx.subject_id(), &at)?;
                Ok::<_, Refused>(s.clone())
            },
        )
        .await?;
        self.note(
            ctx,
            &company_at,
            "project_share.declined",
            detail(&answered, answered.latest_published(), json!({})),
        )
        .await;
        Ok(answered)
    }

    /// The vendor sets the models share `id`'s code may be sent to (#1307):
    /// `None` takes the installation's default again. Gated, written ahead:
    /// where the edition guarantees the audit and the attempt is not kept,
    /// nothing changes.
    pub async fn set_models(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
        models: Option<Vec<String>>,
    ) -> Result<ProjectShare, Denied> {
        let models = models
            .map(model_rules::checked)
            .transpose()
            .map_err(|e| invalid("models", e.0))?;
        let (share, vendor_at) = self.vendors_share(ctx, id, org).await?;
        let attempt = self
            .attempt(
                ctx,
                &vendor_at,
                "project_share.models_set",
                detail(&share, None, json!({ "models": models })),
            )
            .await?;
        let at = now();
        let made: Result<ProjectShare, Denied> = store::update(
            self.records.as_ref(),
            &vendor_at,
            share.vendor_organization_id,
            |l| {
                let s = l.share_mut(id).ok_or(Refused::NoShare)?;
                s.allowed_models = models.clone();
                s.updated_at = at.clone();
                Ok::<_, Refused>(s.clone())
            },
        )
        .await
        .map_err(Denied::from);
        close(attempt, &made, |s| json!({ "models": s.allowed_models })).await;
        made
    }

    /// The vendor sets which of its files share `id`'s copies may ship as
    /// they are in a company's running product (#1306): `*` globs on
    /// repository paths, empty for none. Build protection refuses an image
    /// carrying any other copy of the vendor's files. Vendor side only, so
    /// the company cannot widen it; gated as [`Self::set_models`].
    pub async fn set_runtime_paths(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
        paths: Vec<String>,
    ) -> Result<ProjectShare, Denied> {
        let paths = model_rules::checked_paths(paths).map_err(|e| invalid("runtime_paths", e.0))?;
        let (share, vendor_at) = self.vendors_share(ctx, id, org).await?;
        let attempt = self
            .attempt(
                ctx,
                &vendor_at,
                "project_share.runtime_paths_set",
                detail(&share, None, json!({ "runtime_paths": paths.len() })),
            )
            .await?;
        let at = now();
        let made: Result<ProjectShare, Denied> = store::update(
            self.records.as_ref(),
            &vendor_at,
            share.vendor_organization_id,
            |l| {
                let s = l.share_mut(id).ok_or(Refused::NoShare)?;
                s.runtime_paths = paths.clone();
                s.updated_at = at.clone();
                Ok::<_, Refused>(s.clone())
            },
        )
        .await
        .map_err(Denied::from);
        close(
            attempt,
            &made,
            |s| json!({ "runtime_paths": s.runtime_paths.len() }),
        )
        .await;
        made
    }

    /// An owner of the company narrows the models share `id`'s code may be
    /// sent to (#1307): a model must then be on the vendor's list and on
    /// this one, so the company can take a model away and never add one.
    /// `None` drops the narrowing. Kept in the vendor's ledger, as the
    /// company's answer to the share is; gated as [`Self::set_models`].
    pub async fn narrow_models(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
        models: Option<Vec<String>>,
    ) -> Result<ProjectShare, Denied> {
        let models = models
            .map(model_rules::checked)
            .transpose()
            .map_err(|e| invalid("models", e.0))?;
        let (share, company_at) = self.company_share(ctx, id, org).await?;
        let attempt = self
            .attempt(
                ctx,
                &company_at,
                "project_share.models_narrowed",
                detail(&share, None, json!({ "models": models })),
            )
            .await?;
        let at = now();
        let made: Result<ProjectShare, Denied> = store::update(
            self.records.as_ref(),
            &company_at,
            share.vendor_organization_id,
            |l| {
                let s = l.share_mut(id).ok_or(Refused::NoShare)?;
                s.company_models = models.clone();
                s.updated_at = at.clone();
                Ok::<_, Refused>(s.clone())
            },
        )
        .await
        .map_err(Denied::from);
        close(attempt, &made, |s| json!({ "models": s.company_models })).await;
        made
    }

    /// An owner of the company accepts share `id`, its project going to the
    /// workspace `choice` says (ADR-0086 Amendment 3): the vendor's, made
    /// under the default name when the company has none, by default. The
    /// workspace is found or made, and marked, before the share changes, so
    /// a refused workspace or mark leaves the invitation as it was. With a
    /// version published, the company's project is asked for at once; when
    /// that fails, the share stays accepted and the answer says why (the
    /// next version asks again).
    pub async fn accept(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
        choice: WorkspaceChoice,
    ) -> Result<Accepted, Denied> {
        let (share, company_at) = self.company_share(ctx, id, org).await?;
        // Answered or revoked: refused before anything is made.
        share.clone().accept(ctx.subject_id(), &now())?;
        // Accepting is gated, written ahead.
        let attempt = self
            .attempt(
                ctx,
                &company_at,
                "project_share.accepted",
                detail(&share, share.latest_published(), json!({})),
            )
            .await?;
        let placed = match self.place(ctx, &company_at, &share, choice).await {
            Ok(placed) => placed,
            Err(denied) => {
                close(attempt, &Err::<(), _>(denied.clone()), |_| json!({})).await;
                return Err(denied);
            }
        };
        let at = now();
        let workspace = placed.as_ref().map(|p| p.id);
        let made = store::update(
            self.records.as_ref(),
            &company_at,
            share.vendor_organization_id,
            |l| {
                let s = l.share_mut(id).ok_or(Refused::NoShare)?;
                s.accept(ctx.subject_id(), &at)?;
                if workspace.is_some() {
                    s.company_workspace_id = workspace;
                }
                Ok::<_, Refused>(s.clone())
            },
        )
        .await
        .map_err(Denied::from);
        close(attempt, &made, |answered| {
            detail(answered, answered.latest_published(), json!({}))
        })
        .await;
        let answered = made?;
        // Accepted with a version published: the company's project is made
        // now (ADR-0086 Amendment 1); else when the first version lands.
        let vendor = answered.vendor_organization_id;
        let project_error = self.link(ctx, &company_at, vendor, id).await.err();
        // The share as the link left it: its project, once asked for.
        let share = match self.ledger(&company_at, vendor).await {
            Ok(ledger) => ledger.share(id).cloned().unwrap_or(answered),
            Err(_) => answered,
        };
        Ok(Accepted {
            share,
            workspace: placed,
            project_error,
        })
    }

    /// Where share `id`'s project would go if accepted now: the vendor's
    /// workspace when the company has one, the default name of a new one,
    /// and the company's workspaces. An owner of the company's only.
    pub async fn workspace_plan(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<WorkspacePlan, Denied> {
        let (share, company_at) = self.company_share(ctx, id, org).await?;
        let workspaces = self.workspaces_port()?;
        self.plan_of(ctx, &company_at, workspaces.as_ref(), &share)
            .await
    }

    /// Share `id` as its company's owner reads it, and the core's proof
    /// that the owner reaches the company.
    async fn company_share(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<(ProjectShare, Reached), Denied> {
        let (share, seen, company_at) = self.found(ctx, id, org).await?;
        if seen != Seen::Company {
            // The vendor does not answer its own invitation.
            return Err(Denied::NotAnOwner);
        }
        Ok((share, company_at))
    }

    fn workspaces_port(&self) -> Result<&Arc<dyn CompanyWorkspaces>, Denied> {
        self.workspaces.as_ref().ok_or_else(|| {
            Denied::Unavailable(
                "the organization's workspaces are not reachable in this deployment".to_owned(),
            )
        })
    }

    /// The company's workspaces with the vendor each is marked for, and the
    /// vendor's among them.
    async fn plan_of(
        &self,
        ctx: &SecurityContext,
        company_at: &Reached,
        workspaces: &dyn CompanyWorkspaces,
        share: &ProjectShare,
    ) -> Result<WorkspacePlan, Denied> {
        let listed = workspaces
            .list(ctx, share.company_organization_id)
            .await
            .map_err(|e| Denied::Unavailable(format!("{e:#}")))?;
        let mut marked = Vec::with_capacity(listed.len());
        for (id, name) in listed {
            marked.push(CompanyWorkspace {
                id,
                name,
                marked_for: self.marked_for(company_at, id).await?,
            });
        }
        let default_name = default_name(&self.vendor_name(company_at, share).await);
        let vendors = vendors_workspace(&marked, share.vendor_organization_id, &default_name).map(
            |(i, by)| Placed {
                id: marked[i].id,
                name: marked[i].name.clone(),
                found_by: Some(by),
                created: false,
            },
        );
        Ok(WorkspacePlan {
            vendors,
            default_name,
            workspaces: marked,
        })
    }

    /// The vendor workspace `id` is marked for; none when it carries no
    /// mark. A mark that cannot be read or decoded refuses: taken for none,
    /// another vendor's workspace could be found by its name and its mark
    /// replaced.
    async fn marked_for(&self, company_at: &Reached, id: Uuid) -> Result<Option<Uuid>, Denied> {
        let unreadable = |e: String| {
            Denied::Unavailable(format!("the mark of workspace {id} is unreadable: {e}"))
        };
        let row = self
            .records
            .load(GEAR, company_at, id, ORIGIN_METADATA_TYPE)
            .await
            .map_err(|e| unreadable(format!("{e:#}")))?;
        let Some(row) = row else {
            return Ok(None);
        };
        serde_json::from_value::<WorkspaceOrigin>(row.value)
            .map(|o| Some(o.shared_from_organization_id))
            .map_err(|e| unreadable(e.to_string()))
    }

    /// Mark workspace `id` as `vendor`'s, so its later shares find it under
    /// any name. A mark already on it is never replaced: `vendor`'s is kept,
    /// another vendor's refuses. A mark not kept refuses too, so the accept
    /// stops before the share changes and its next attempt finds the
    /// workspace again.
    async fn mark(&self, company_at: &Reached, id: Uuid, vendor: Uuid) -> Result<(), Denied> {
        let unkept = |e: String| {
            Denied::Unavailable(format!("the mark of workspace {id} was not kept: {e}"))
        };
        let value = serde_json::to_value(WorkspaceOrigin {
            shared_from_organization_id: vendor,
        })
        .map_err(|e| unkept(e.to_string()))?;
        // A save that raced another is read again: that one's mark decides.
        for _ in 0..2 {
            match self.marked_for(company_at, id).await? {
                Some(v) if v == vendor => return Ok(()),
                Some(_) => {
                    return Err(Denied::Unavailable(format!(
                        "workspace {id} was marked as another vendor's meanwhile; try again"
                    )));
                }
                None => {}
            }
            match self
                .records
                .save(
                    GEAR,
                    company_at,
                    id,
                    ORIGIN_METADATA_TYPE,
                    value.clone(),
                    None,
                )
                .await
            {
                Ok(()) => return Ok(()),
                Err(e) if e.downcast_ref::<RecordConflict>().is_some() => continue,
                Err(e) => return Err(unkept(format!("{e:#}"))),
            }
        }
        Err(unkept(
            "it changed under every attempt to write it".to_owned(),
        ))
    }

    /// The vendor's name, as the share keeps it or the directory says it
    /// (a vendor's name is anybody's to read, ADR-0086).
    async fn vendor_name(&self, company_at: &Reached, share: &ProjectShare) -> String {
        if let Some(name) = share
            .vendor_name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
        {
            return name.to_owned();
        }
        match self
            .directory
            .name_of(company_at, share.vendor_organization_id)
            .await
        {
            Ok(Some(name)) if !name.trim().is_empty() => name,
            _ => "Vendor".to_owned(),
        }
    }

    /// The workspace the project of `share` goes to, found or made as
    /// `choice` says. `None` only when this deployment reaches no
    /// workspaces and nothing was chosen: the company's first then.
    async fn place(
        &self,
        ctx: &SecurityContext,
        company_at: &Reached,
        share: &ProjectShare,
        choice: WorkspaceChoice,
    ) -> Result<Option<Placed>, Denied> {
        if self.workspaces.is_none() && choice == WorkspaceChoice::Vendors {
            return Ok(None);
        }
        let workspaces = self.workspaces_port()?;
        let vendor = share.vendor_organization_id;
        let plan = self
            .plan_of(ctx, company_at, workspaces.as_ref(), share)
            .await?;
        let name =
            match choice {
                WorkspaceChoice::Existing(id) => {
                    let Some(w) = plan.workspaces.iter().find(|w| w.id == id) else {
                        return Err(invalid(
                            "workspace_id",
                            format!("{id} is no workspace of the company organization"),
                        ));
                    };
                    return Ok(Some(Placed {
                        id,
                        name: w.name.clone(),
                        found_by: Some(FoundBy::Choice),
                        created: false,
                    }));
                }
                WorkspaceChoice::Vendors => {
                    if let Some(found) = plan.vendors {
                        if found.found_by == Some(FoundBy::Name) {
                            self.mark(company_at, found.id, vendor).await?;
                        }
                        return Ok(Some(found));
                    }
                    plan.default_name
                }
                WorkspaceChoice::Named(name) => {
                    let name = name.trim().to_owned();
                    if name.is_empty() || name.chars().count() > WORKSPACE_NAME_MAX {
                        return Err(invalid(
                            "workspace_name",
                            format!("a workspace's name is 1 to {WORKSPACE_NAME_MAX} characters"),
                        ));
                    }
                    // A workspace of that name the company has, no other
                    // vendor's, is the one: asking twice makes one.
                    if let Some(w) = plan.workspaces.iter().find(|w| {
                        w.marked_for.is_none_or(|v| v == vendor) && same_name(&w.name, &name)
                    }) {
                        if w.marked_for.is_none() {
                            self.mark(company_at, w.id, vendor).await?;
                        }
                        return Ok(Some(Placed {
                            id: w.id,
                            name: w.name.clone(),
                            found_by: Some(if w.marked_for.is_some() {
                                FoundBy::Marker
                            } else {
                                FoundBy::Name
                            }),
                            created: false,
                        }));
                    }
                    name
                }
            };
        // Made under an id derived from the company, the vendor and the name:
        // two accepts that make it at once make one, the later one finding
        // the earlier one's.
        let company = share.company_organization_id;
        for n in 0..WORKSPACE_IDS {
            let id = workspace_id(company, vendor, &name, n);
            let made = workspaces
                .create(ctx, company, id, &name)
                .await
                .map_err(|e| workspace_refused(&e))?;
            match made {
                Made::Created => {
                    // Not marked: refused, the workspace kept; the next
                    // attempt finds it by its id.
                    self.mark(company_at, id, vendor).await?;
                    return Ok(Some(Placed {
                        id,
                        name,
                        found_by: None,
                        created: true,
                    }));
                }
                Made::Exists(current) => {
                    let marked = self.marked_for(company_at, id).await?;
                    // Another vendor's took it by its name: the next id.
                    if marked.is_some_and(|v| v != vendor) {
                        continue;
                    }
                    if marked.is_none() {
                        self.mark(company_at, id, vendor).await?;
                    }
                    return Ok(Some(Placed {
                        id,
                        name: current,
                        found_by: Some(if marked.is_some() {
                            FoundBy::Marker
                        } else {
                            FoundBy::Name
                        }),
                        created: false,
                    }));
                }
                // The company deleted it: the next id.
                Made::Deleted => continue,
                Made::Making => {
                    return Err(Denied::Unavailable(format!(
                        "the workspace \"{name}\" is being made by another accept now; try again"
                    )));
                }
            }
        }
        Err(Denied::Unavailable(format!(
            "the workspace \"{name}\" was not made: its {WORKSPACE_IDS} ids are taken"
        )))
    }

    /// The caller's Inbox items: the invitations waiting on an owner of
    /// `org`, the organization the Inbox is read for (the caller's home when
    /// `None`), so an item is answered where the Inbox shows it. None for
    /// anybody but its owner; a revoked share has none.
    pub async fn inbox(
        &self,
        ctx: &SecurityContext,
        org: Option<Uuid>,
    ) -> Result<Vec<ProjectShare>, Denied> {
        let org = org.unwrap_or_else(|| ctx.subject_tenant_id());
        if !self.directory.is_owner(ctx, org).await {
            return Ok(Vec::new());
        }
        let mut shares = self.received(ctx, Some(org)).await?;
        shares.retain(|s| s.state == ShareState::Invited);
        Ok(shares)
    }
}

/// The live (invited or accepted) share of `project` with `company`.
fn live_share(ledger: &Ledger, project: Uuid, company: Uuid) -> Option<ProjectShare> {
    ledger
        .given
        .iter()
        .filter(|s| s.project_id == project && s.company_organization_id == company && s.is_live())
        .max_by(|a, b| a.invited_at.cmp(&b.invited_at))
        .cloned()
}

/// The company's project `share` asks for now (ADR-0086 Amendment 1): once
/// accepted, the repositories its newest published version copied, in the
/// selection's order (the vendor project's), when that version is not in
/// the project yet. `None` when there is nothing to make.
pub fn linked_project(share: &ProjectShare) -> Option<(NewProject, u32)> {
    if share.state != ShareState::Accepted {
        return None;
    }
    let number = share.latest_published()?;
    if share.linked_version == Some(number) && share.linked_run_id.is_some() {
        return None;
    }
    let version = share.version(number)?;
    let sources: Vec<NewProjectSource> = version
        .parts
        .iter()
        .filter(|p| p.kind == Some(PartKind::Repository) && p.state == Some(PartState::Copied))
        .filter_map(|p| {
            Some(NewProjectSource {
                connection_id: p.target_connection_id?,
                full_path: p.target_repository.clone()?,
                clone_url: p.clone_url.clone()?,
                branch: Some(COMPANY_BRANCH.to_owned()),
            })
        })
        .collect();
    if sources.is_empty() {
        return None;
    }
    let mut fields = serde_json::Map::new();
    fields.insert("share".into(), json!(share.id.to_string()));
    fields.insert(
        "vendor_organization".into(),
        json!(share.vendor_organization_id.to_string()),
    );
    fields.insert("share_version".into(), json!(number));
    let map = version
        .parts
        .iter()
        .any(|p| p.kind == Some(PartKind::DependencyMap) && p.state == Some(PartState::Copied));
    let name = share
        .project_name
        .clone()
        .or_else(|| share.product_name.clone())
        .unwrap_or_else(|| "Vendor project".to_owned());
    Some((
        NewProject {
            organization_id: share.company_organization_id,
            project_id: linked_project_id(share.id),
            name,
            asked_by: share.answered_by.unwrap_or(share.invited_by),
            owner_id: share.answered_by,
            project_type_kit: Some(VENDOR_CODE_KIT.to_owned()),
            project_type_id: Some(WORK_ON_VENDOR_CODE_TYPE.to_owned()),
            fields,
            sources,
            kits: if map {
                vec![DEPENDENCY_MAP_KIT.to_owned()]
            } else {
                Vec::new()
            },
        },
        number,
    ))
}

/// Make or extend the company's project of share `id` through the core's
/// creation port, and record it on the share: the publish step's, the
/// acceptance's and the snapshot run's. `reached` is the core's proof the
/// port asks for: the vendor's (its shares go to other organizations) or the
/// company's. Answers the project and its run when one was asked for.
pub async fn ensure_linked(
    records: &dyn KitRecords,
    creation: &dyn ProjectCreation,
    reached: &Reached,
    vendor: Uuid,
    id: Uuid,
) -> Result<Option<(Uuid, Uuid)>, Denied> {
    let ledger = store::ledger(records, reached, vendor)
        .await
        .map_err(|e| Denied::Unavailable(format!("{e:#}")))?;
    let share = ledger.share(id).ok_or_else(|| not_found(id))?;
    let Some((project, number)) = linked_project(share) else {
        return Ok(None);
    };
    let project_id = project.project_id;
    // In the workspace chosen on accept; a share accepted before has none.
    let run = match share.company_workspace_id {
        Some(workspace) => {
            creation
                .ensure_project_in(reached, project, workspace)
                .await
        }
        None => creation.ensure_project(reached, project).await,
    }
    .map_err(|e| Denied::Unavailable(format!("the company's project: {e:#}")))?;
    let at = now();
    store::update(records, reached, vendor, |l| {
        let s = l.share_mut(id).ok_or(Refused::NoShare)?;
        s.linked_project_id = Some(project_id);
        s.linked_run_id = Some(run);
        s.linked_version = Some(number);
        s.updated_at = at.clone();
        Ok::<_, Refused>(())
    })
    .await?;
    Ok(Some((project_id, run)))
}

/// Close a gated step's `attempt` with what the step came to: `done` with
/// `detail`, `refused` for a check after the attempt, `failed` when a store
/// did not answer.
async fn close<T>(attempt: Attempt, made: &Result<T, Denied>, detail: impl FnOnce(&T) -> Value) {
    match made {
        Ok(value) => attempt.done(detail(value)).await,
        Err(Denied::Unavailable(_)) => attempt.failed("the step failed").await,
        Err(denied) => attempt.refused(reason(denied)).await,
    }
}

/// What a refused step's outcome says: the code, then why.
fn reason(denied: &Denied) -> String {
    match denied {
        Denied::NotFound(what) => what.clone(),
        Denied::NotAVendor => NOT_A_VENDOR.to_owned(),
        Denied::NotAnOwner => NOT_AN_OWNER.to_owned(),
        Denied::Invalid { field, why } => format!("{field}: {why}"),
        Denied::State { reason, why } => format!("{reason}: {why}"),
        Denied::Unavailable(why) => why.clone(),
    }
}

fn failed_part(why: String) -> CopiedPart {
    CopiedPart {
        state: Some(PartState::Failed),
        error: Some(why),
        ..CopiedPart::default()
    }
}

/// Record what was copied of part `key` of version `number` of share `id`,
/// in the vendor's ledger: the publish step's and the snapshot run's, on the
/// proof of the vendor's side (`within`: the vendor's member, or the run's).
pub async fn record_part(
    records: &dyn KitRecords,
    within: &Reached,
    vendor: Uuid,
    id: Uuid,
    number: u32,
    key: &str,
    mut copied: CopiedPart,
) -> Result<(), Denied> {
    let at = now();
    store::update(records, within, vendor, |l| {
        let s = l.share_mut(id).ok_or(Refused::NoShare)?;
        // Keep what the publish step knew of a repository part (its target,
        // its run) under what the run reports.
        if let Some(prior) = s
            .version(number)
            .and_then(|v| v.parts.iter().find(|p| p.key() == key))
        {
            copied.source_repository = copied
                .source_repository
                .take()
                .or_else(|| prior.source_repository.clone());
            copied.git_ref = copied.git_ref.take().or_else(|| prior.git_ref.clone());
            copied.target_tenant = copied.target_tenant.or(prior.target_tenant);
            copied.target_connection_id =
                copied.target_connection_id.or(prior.target_connection_id);
            copied.target_repository = copied
                .target_repository
                .take()
                .or_else(|| prior.target_repository.clone());
            copied.run_id = copied.run_id.or(prior.run_id);
            copied.clone_url = copied.clone_url.take().or_else(|| prior.clone_url.clone());
        }
        if copied.state == Some(PartState::Copying) {
            // Only the run's start: the version is not settled by it.
            let v = s
                .versions
                .iter_mut()
                .find(|v| v.number == number)
                .ok_or(Refused::NoVersion(number))?;
            if let Some(p) = v.parts.iter_mut().find(|p| p.key() == key) {
                let kind = p.kind;
                *p = CopiedPart {
                    kind,
                    ..copied.clone()
                };
            }
            return Ok::<_, Refused>(());
        }
        s.record_part(number, key, copied.clone(), &at)?;
        Ok(())
    })
    .await
    .map_err(Denied::from)
}

fn part_keys(parts: &[SharePart]) -> Vec<String> {
    parts.iter().map(SharePart::key).collect()
}

/// An audit event's detail: both organizations, the share, the version.
/// A share's step as the audit keeps it: on the share, with both
/// organizations as parties (the one the core proved it was taken in is the
/// tenant).
fn share_event(at: &Reached, action: &str, detail: Value) -> AuditEvent {
    let subject = detail["share_id"].as_str().map(str::to_owned);
    let parties: Vec<Uuid> = ["vendor_organization_id", "company_organization_id"]
        .iter()
        .filter_map(|k| detail[*k].as_str().and_then(|v| v.parse().ok()))
        .collect();
    let mut event = AuditEvent::in_reached(at, GEAR, action)
        .with(detail)
        .parties(parties);
    if let Some(s) = subject {
        event = event.on(s);
    }
    event
}

/// The detail keys of a share's steps: the share, its project, both
/// organizations, its state and version, and the parts' keys.
const SHARE_DETAIL: &[&str] = &[
    "share_id",
    "project_id",
    "vendor_organization_id",
    "company_organization_id",
    "state",
    "version",
    "parts",
    "models",
    "runtime_paths",
];

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.started",
        gate: Gate::Gated,
        routes: &[
            "POST /studio-vendor-code/v1/shares",
            "POST /studio-vendor-code/v1/project-shares",
        ],
        detail: SHARE_DETAIL,
        summary: "A vendor started sharing a project with a company.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.selection_changed",
        gate: Gate::Noted,
        routes: &["PUT /studio-vendor-code/v1/shares/{share_id}/parts"],
        detail: SHARE_DETAIL,
        summary: "A vendor changed the parts a project share copies.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.version_published",
        gate: Gate::Gated,
        routes: &[
            "POST /studio-vendor-code/v1/shares/{share_id}/versions",
            "POST /studio-vendor-code/v1/project-shares",
        ],
        detail: SHARE_DETAIL,
        summary: "A vendor published a version of a project share.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.revoked",
        gate: Gate::Gated,
        routes: &["POST /studio-vendor-code/v1/shares/{share_id}/revoke"],
        detail: SHARE_DETAIL,
        summary: "A vendor revoked a project share.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.accepted",
        gate: Gate::Gated,
        routes: &["POST /studio-vendor-code/v1/shares/{share_id}/accept"],
        detail: SHARE_DETAIL,
        summary: "A company's owner accepted a project share.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.models_set",
        gate: Gate::Gated,
        routes: &["PUT /studio-vendor-code/v1/shares/{share_id}/models"],
        detail: SHARE_DETAIL,
        summary: "A vendor set the models a project share's code may be sent to.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.runtime_paths_set",
        gate: Gate::Gated,
        routes: &["PUT /studio-vendor-code/v1/shares/{share_id}/runtime-paths"],
        detail: SHARE_DETAIL,
        summary: "A vendor set which of its files a project share's copies may ship as they \
                  are in a running product.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.models_narrowed",
        gate: Gate::Gated,
        routes: &["PUT /studio-vendor-code/v1/shares/{share_id}/company-models"],
        detail: SHARE_DETAIL,
        summary: "A company's owner narrowed the models a project share's code may be sent to.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.declined",
        gate: Gate::Noted,
        routes: &["POST /studio-vendor-code/v1/shares/{share_id}/decline"],
        detail: SHARE_DETAIL,
        summary: "A company's owner declined a project share.",
    }
}

// Share project (ADR-0086 Amendment 1) is noted: what it changes goes
// through the gated steps above, a share started and a version published.
inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.project_shared",
        gate: Gate::Noted,
        routes: &["POST /studio-vendor-code/v1/project-shares"],
        detail: SHARE_DETAIL,
        summary: "A vendor shared its whole project with a company, a version published at once.",
    }
}

/// The detail keys of the company's project: a share's, with the project
/// made and its creation run.
const COMPANY_PROJECT_DETAIL: &[&str] = &[
    "share_id",
    "project_id",
    "vendor_organization_id",
    "company_organization_id",
    "state",
    "version",
    "linked_project_id",
    "run_id",
];

// Noted in the company, after the gated step that asked for it closed: the
// code it holds was published into the company's space by that step.
inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.company_project",
        gate: Gate::Noted,
        routes: &[
            "POST /studio-vendor-code/v1/project-shares",
            "POST /studio-vendor-code/v1/shares/{share_id}/versions",
            "POST /studio-vendor-code/v1/shares/{share_id}/accept",
        ],
        detail: COMPANY_PROJECT_DETAIL,
        summary: "The company's project of an accepted share was made or given its newest version.",
    }
}

fn detail(share: &ProjectShare, version: Option<u32>, more: Value) -> Value {
    let mut d = json!({
        "share_id": share.id,
        "project_id": share.project_id,
        "vendor_organization_id": share.vendor_organization_id,
        "company_organization_id": share.company_organization_id,
        "state": share.state.as_str(),
        "version": version,
    });
    if let (Some(d), Some(more)) = (d.as_object_mut(), more.as_object()) {
        for (k, v) in more {
            d.insert(k.clone(), v.clone());
        }
    }
    d
}
