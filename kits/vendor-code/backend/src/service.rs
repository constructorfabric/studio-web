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
use studio_kit_ports::git::GitSpaces;
use studio_kit_ports::org::{OrganizationDirectory, OrganizationVendors};
use studio_kit_ports::records::KitRecords;
use studio_kit_ports::tasks::{NewRun, TaskQueue};

use super::share::{
    CopiedPart, Ledger, PartKind, PartState, ProjectShare, ReceivedShare, Refused, SharePart,
    ShareState, ShareVersion, checked_selection,
};
use super::store::{self, Failed, GEAR};
use super::task::{ShareLink, Side, SnapshotPayload, TASK_TYPE, owner_and_name};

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
    pub records: Arc<dyn KitRecords>,
    pub vendors: Arc<dyn OrganizationVendors>,
    pub directory: Arc<dyn OrganizationDirectory>,
    /// The audit: an assembly without the audit kit keeps nothing.
    pub audit: Audit,
    pub artifacts: Arc<dyn Artifacts>,
    pub spaces: Option<Arc<dyn GitSpaces>>,
    pub queue: Option<Arc<dyn TaskQueue>>,
}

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
    /// reach the project and the organization is a vendor.
    async fn vendor_side(&self, ctx: &SecurityContext, project: Uuid) -> Result<Uuid, Denied> {
        match self.vendors.vendor_of(ctx, project).await {
            Err(e) => Err(Denied::Unavailable(format!(
                "whether the organization is a vendor is unknown: {e:#}"
            ))),
            Ok(None) => Err(Denied::NotFound(format!("project {project} is not found"))),
            Ok(Some((_, false))) => Err(Denied::NotAVendor),
            Ok(Some((org, true))) => Ok(org),
        }
    }

    /// The caller owns `org`.
    async fn company_side(&self, ctx: &SecurityContext, org: Uuid) -> Result<(), Denied> {
        if self.directory.is_owner(ctx, org).await {
            Ok(())
        } else {
            Err(Denied::NotAnOwner)
        }
    }

    async fn ledger(&self, org: Uuid) -> Result<Ledger, Denied> {
        store::ledger(self.records.as_ref(), org)
            .await
            .map_err(|e| Denied::Unavailable(format!("{e:#}")))
    }

    /// The audit's event of a step: in `tenant` (the side that took it),
    /// with the other side as a party, so both read it (ADR-0086, ADR-0092
    /// D3).
    async fn note(&self, ctx: &SecurityContext, tenant: Uuid, action: &str, detail: Value) {
        self.audit
            .note(ctx, share_event(ctx, tenant, action, detail))
            .await;
    }

    /// A gated step written ahead, before it changes anything (ADR-0092
    /// D5, D6). Where the edition guarantees the audit and the attempt is
    /// not kept, the step is refused: `503`, the detail starting
    /// `AUDIT_UNAVAILABLE`, and nothing changed.
    async fn attempt(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        action: &str,
        detail: Value,
    ) -> Result<Attempt, Denied> {
        self.audit
            .attempt(ctx, share_event(ctx, tenant, action, detail))
            .await
            .map_err(|unavailable| Denied::Unavailable(unavailable.detail()))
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
        let vendor = self.vendor_side(ctx, project).await?;
        if company == vendor {
            return Err(invalid(
                "company_organization_id",
                "a share goes to another organization",
            ));
        }
        let company_name = match self.directory.organization(company).await {
            Ok(Some(name)) => name,
            Ok(None) => {
                return Err(invalid(
                    "company_organization_id",
                    "no organization of this installation",
                ));
            }
            Err(e) => return Err(Denied::Unavailable(format!("{e:#}"))),
        };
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
        share.project_name = self.directory.name_of(project).await.ok().flatten();
        share.vendor_name = self.directory.name_of(vendor).await.ok().flatten();
        share.company_name = Some(company_name);
        let started = detail(
            &share,
            None,
            json!({ "parts": part_keys(&share.selection) }),
        );
        let attempt = self
            .attempt(ctx, vendor, "project_share.started", started.clone())
            .await?;
        let made = self.record_start(&share, &at).await;
        close(attempt, &made, |()| started).await;
        made?;
        Ok(share)
    }

    /// Record a started share: the company's pointer first, since a share
    /// the company cannot find would be an invitation nobody sees, and a
    /// pointer to nothing is skipped; then the vendor's share.
    async fn record_start(&self, share: &ProjectShare, at: &str) -> Result<(), Denied> {
        let pointer = ReceivedShare {
            share_id: share.id,
            vendor_organization_id: share.vendor_organization_id,
            at: at.to_owned(),
        };
        store::update(self.records.as_ref(), share.company_organization_id, |l| {
            l.received.push(pointer.clone());
            Ok::<_, Denied>(())
        })
        .await?;
        let given = share.clone();
        store::update(self.records.as_ref(), share.vendor_organization_id, |l| {
            l.given.push(given.clone());
            Ok::<_, Denied>(())
        })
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
        let mut shares = self.ledger(org).await?.given;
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
        let home = org.unwrap_or_else(|| ctx.subject_tenant_id());
        let ledger = self.ledger(home).await?;
        if let Some(share) = ledger.share(id) {
            self.vendor_side(ctx, share.project_id).await?;
            return Ok((share.clone(), Seen::Vendor));
        }
        if let Some(r) = ledger.received(id) {
            self.company_side(ctx, home).await?;
            let vendor = r.vendor_organization_id;
            let share = self
                .ledger(vendor)
                .await?
                .share(id)
                .cloned()
                .filter(|s| s.company_organization_id == home)
                .ok_or_else(|| not_found(id))?;
            return Ok((share, Seen::Company));
        }
        Err(not_found(id))
    }

    /// The vendor's share `id`, after the vendor side's check.
    async fn vendors_share(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<ProjectShare, Denied> {
        match self.find(ctx, id, org).await? {
            (share, Seen::Vendor) => Ok(share),
            // The company does not act on the vendor's side.
            (_, Seen::Company) => Err(not_found(id)),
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
        let share = self.vendors_share(ctx, id, org).await?;
        let selection = self.selection(ctx, share.project_id, parts).await?;
        let at = now();
        let changed = store::update(self.records.as_ref(), share.vendor_organization_id, |l| {
            let s = l.share_mut(id).ok_or(Refused::NoShare)?;
            s.select(selection.clone(), &at)?;
            Ok::<_, Refused>(s.clone())
        })
        .await?;
        self.note(
            ctx,
            changed.vendor_organization_id,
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
        let share = self.vendors_share(ctx, id, org).await?;
        let attempt = self
            .attempt(
                ctx,
                share.vendor_organization_id,
                "project_share.version_published",
                detail(&share, None, json!({})),
            )
            .await?;
        let made = self.publish_version(ctx, &share).await;
        close(attempt, &made, |(shared, version)| {
            detail(
                shared,
                Some(version.number),
                json!({ "state": version.state.as_str(), "parts": version.parts.iter().map(CopiedPart::key).collect::<Vec<_>>() }),
            )
        })
        .await;
        made.map(|(_, version)| version)
    }

    /// Number share `share`'s next version and copy its selection into it:
    /// the share as it stands after, and the version.
    async fn publish_version(
        &self,
        ctx: &SecurityContext,
        share: &ProjectShare,
    ) -> Result<(ProjectShare, ShareVersion), Denied> {
        let id = share.id;
        let vendor = share.vendor_organization_id;
        let at = now();
        let (number, selection) = store::update(self.records.as_ref(), vendor, |l| {
            let s = l.share_mut(id).ok_or(Refused::NoShare)?;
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
            self.record(vendor, id, number, &part.key(), copied).await?;
        }

        // The repositories, each by a snapshot run.
        let space = match (
            &self.spaces,
            selection.iter().any(|p| !p.kind.is_artifact()),
        ) {
            (Some(spaces), true) => spaces
                .space_of(share.company_organization_id)
                .await
                .map_err(|e| Denied::Unavailable(format!("{e:#}")))?,
            _ => None,
        };
        let label = share
            .project_name
            .clone()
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
                    self.record(vendor, id, number, &key, failed_part(why.to_owned()))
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
                private: true,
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
            match self.enqueue(ctx, &payload).await {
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
                    self.record(vendor, id, number, &key, pending).await?;
                }
                Err(why) => {
                    self.record(vendor, id, number, &key, failed_part(why))
                        .await?;
                }
            }
        }
        let after = self.ledger(vendor).await?;
        let shared = after.share(id).ok_or_else(|| not_found(id))?;
        let version = shared
            .version(number)
            .cloned()
            .ok_or_else(|| Denied::NotFound(format!("version {number} is not found")))?;
        Ok((shared.clone(), version))
    }

    async fn enqueue(&self, ctx: &SecurityContext, p: &SnapshotPayload) -> Result<Uuid, String> {
        let Some(queue) = &self.queue else {
            return Err("background work is not available in this deployment".to_owned());
        };
        let partition = format!("{}:{}", p.target.connection_id, p.target.repository);
        let value = serde_json::to_value(p).map_err(|e| format!("{e:#}"))?;
        queue
            .enqueue(
                ctx,
                NewRun {
                    tenant: p.source.tenant,
                    task_type: TASK_TYPE,
                    payload: value,
                    partition_key: Some(&partition),
                    idempotency_key: None,
                    coalesce_queued: false,
                    notify_workspace_id: None,
                },
            )
            .await
            .map_err(|e| format!("the snapshot could not be queued: {e:#}"))
    }

    /// Record what was copied of one part of a version.
    async fn record(
        &self,
        vendor: Uuid,
        id: Uuid,
        number: u32,
        key: &str,
        copied: CopiedPart,
    ) -> Result<(), Denied> {
        record_part(self.records.as_ref(), vendor, id, number, key, copied).await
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
        versions.sort_by(|a, b| b.number.cmp(&a.number));
        Ok((share, seen, versions))
    }

    /// The vendor revokes: no version after; the invitation is withdrawn.
    pub async fn revoke(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
    ) -> Result<ProjectShare, Denied> {
        let share = self.vendors_share(ctx, id, org).await?;
        let attempt = self
            .attempt(
                ctx,
                share.vendor_organization_id,
                "project_share.revoked",
                detail(&share, share.latest_published(), json!({})),
            )
            .await?;
        let at = now();
        let made = store::update(self.records.as_ref(), share.vendor_organization_id, |l| {
            let s = l.share_mut(id).ok_or(Refused::NoShare)?;
            s.revoke(ctx.subject_id(), &at)?;
            Ok::<_, Refused>(s.clone())
        })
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
        self.company_side(ctx, org).await?;
        let pointers = self.ledger(org).await?.received;
        let mut out = Vec::new();
        for r in pointers {
            let Ok(vendor) = self.ledger(r.vendor_organization_id).await else {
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

    /// An owner of the company accepts or declines share `id`.
    pub async fn answer(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        org: Option<Uuid>,
        accept: bool,
    ) -> Result<ProjectShare, Denied> {
        let (share, seen) = self.find(ctx, id, org).await?;
        if seen != Seen::Company {
            // The vendor does not answer its own invitation.
            return Err(Denied::NotAnOwner);
        }
        // Accepting is gated, written ahead; declining is noted after.
        let attempt = if accept {
            Some(
                self.attempt(
                    ctx,
                    share.company_organization_id,
                    "project_share.accepted",
                    detail(&share, share.latest_published(), json!({})),
                )
                .await?,
            )
        } else {
            None
        };
        let at = now();
        let made = store::update(self.records.as_ref(), share.vendor_organization_id, |l| {
            let s = l.share_mut(id).ok_or(Refused::NoShare)?;
            if accept {
                s.accept(ctx.subject_id(), &at)?;
            } else {
                s.decline(ctx.subject_id(), &at)?;
            }
            Ok::<_, Refused>(s.clone())
        })
        .await
        .map_err(Denied::from);
        // The linked "Work on vendor code" project is made by the company
        // side's work (#1216), from `latest_published()`, through the project
        // creation port; this step records the answer only.
        if let Some(attempt) = attempt {
            close(attempt, &made, |answered| {
                detail(answered, answered.latest_published(), json!({}))
            })
            .await;
            return made;
        }
        let answered = made?;
        self.note(
            ctx,
            answered.company_organization_id,
            "project_share.declined",
            detail(&answered, answered.latest_published(), json!({})),
        )
        .await;
        Ok(answered)
    }

    /// The caller's Inbox items: the invitations waiting on an owner of the
    /// caller's organization. None for anybody else; a revoked share has
    /// none.
    pub async fn inbox(&self, ctx: &SecurityContext) -> Result<Vec<ProjectShare>, Denied> {
        let org = ctx.subject_tenant_id();
        if !self.directory.is_owner(ctx, org).await {
            return Ok(Vec::new());
        }
        let mut shares = self.received(ctx, Some(org)).await?;
        shares.retain(|s| s.state == ShareState::Invited);
        Ok(shares)
    }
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
/// in the vendor's ledger: the publish step's and the snapshot run's.
pub async fn record_part(
    records: &dyn KitRecords,
    vendor: Uuid,
    id: Uuid,
    number: u32,
    key: &str,
    mut copied: CopiedPart,
) -> Result<(), Denied> {
    let at = now();
    store::update(records, vendor, |l| {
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
/// organizations as parties (the one it happened in is the tenant).
fn share_event(ctx: &SecurityContext, tenant: Uuid, action: &str, detail: Value) -> AuditEvent {
    let subject = detail["share_id"].as_str().map(str::to_owned);
    let parties: Vec<Uuid> = ["vendor_organization_id", "company_organization_id"]
        .iter()
        .filter_map(|k| detail[*k].as_str().and_then(|v| v.parse().ok()))
        .collect();
    let mut event = AuditEvent::new(ctx, tenant, GEAR, action)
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
];

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: "project_share.started",
        gate: Gate::Gated,
        routes: &["POST /studio-vendor-code/v1/shares"],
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
        routes: &["POST /studio-vendor-code/v1/shares/{share_id}/versions"],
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
        action: "project_share.declined",
        gate: Gate::Noted,
        routes: &["POST /studio-vendor-code/v1/shares/{share_id}/decline"],
        detail: SHARE_DETAIL,
        summary: "A company's owner declined a project share.",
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
