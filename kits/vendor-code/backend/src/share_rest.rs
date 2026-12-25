//! The project share's routes (ADR-0086), under
//! `/studio-vendor-code/v1/shares…`: the vendor starts a share, changes its
//! selection, publishes versions and revokes; an owner of the company
//! organization reads its invitations and accepts or declines. Every route
//! has its MCP tool (`mcp`), which calls it as the caller, so the checks are
//! the same.
//!
//! A share is found by its id from the caller's organization (or the one
//! `organization_id` names): the vendor's side when that organization gives
//! it, the company's when it received it. The company's answer names the
//! vendor, the project's name, the parts' kinds and what each published
//! version copied -- nothing else of the vendor's project.
//!
//! Accepting places the company's project in the vendor's workspace in the
//! company (ADR-0086 Amendment 3): `GET …/shares/{id}/workspace` says where
//! it would go, and `POST …/accept` takes an optional choice of another.

use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::http::HeaderMap;
use axum::{Extension, Router};
use serde::Deserialize;
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientScope;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::audit::Audit;
use studio_kit_ports::git::GitSpaces;
use studio_kit_ports::mcp::api_as;
use studio_kit_ports::org::{OrganizationDirectory, OrganizationVendors};
use studio_kit_ports::pagination::PageQuery;
use studio_kit_ports::project::{ProjectConfigs, ProjectCreation, ProjectSources};
use studio_kit_ports::records::KitRecords;
use studio_kit_ports::tasks::{TASK_QUEUE_INSTANCE_ID, TaskQueue};

use super::artifacts::CallerArtifacts;
use super::rest::{License, State, VendorCodeError};
use super::service::{
    Accepted, Denied, NOT_A_VENDOR, NOT_AN_OWNER, Ports, Seen, SharePlan, ShareProject,
};
use super::share::{
    CopiedPart, PartKind, ProjectShare, RepositoryChoice, RepositoryPart, RepositoryTarget,
    SharePart, ShareVersion, VersionState, target_name,
};
use super::workspace::{AmWorkspaces, CompanyWorkspaces, Placed, WorkspaceChoice, WorkspacePlan};

fn unavailable(why: impl Into<String>) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(why.into())
        .create()
}

fn refusal(d: Denied) -> CanonicalError {
    match d {
        Denied::NotFound(what) => VendorCodeError::not_found(what.clone())
            .with_resource(what)
            .create(),
        Denied::NotAVendor => VendorCodeError::permission_denied()
            .with_reason(NOT_A_VENDOR)
            .create(),
        Denied::NotAnOwner => VendorCodeError::permission_denied()
            .with_reason(NOT_AN_OWNER)
            .create(),
        Denied::Invalid { field, why } => VendorCodeError::invalid_argument()
            .with_field_violation(field, why, "INVALID")
            .create(),
        Denied::State { reason, why } => VendorCodeError::failed_precondition()
            .with_precondition_violation("share", why, reason)
            .create(),
        Denied::Unavailable(why) => unavailable(why),
    }
}

/// The steps' ports, resolved for this request: the caller's own header
/// reads the artifacts.
fn ports(st: &State, headers: &HeaderMap) -> Result<Ports, CanonicalError> {
    let hub = &st.hub;
    Ok(Ports {
        reach: hub
            .get::<dyn studio_kit_ports::reach::TenantReach>()
            .map_err(|_| unavailable("organizations are not available in this deployment"))?,
        records: hub
            .get::<dyn KitRecords>()
            .map_err(|_| unavailable("the kits' records are not available in this deployment"))?,
        vendors: hub
            .get::<dyn OrganizationVendors>()
            .map_err(|_| unavailable("organizations are not available in this deployment"))?,
        directory: hub
            .get::<dyn OrganizationDirectory>()
            .map_err(|_| unavailable("organizations are not available in this deployment"))?,
        audit: Audit::new(Arc::clone(hub)),
        artifacts: Arc::new(CallerArtifacts {
            api: api_as(headers.get(axum::http::header::AUTHORIZATION).cloned()),
            sources: hub.get::<dyn ProjectSources>().ok(),
        }),
        spaces: hub.get::<dyn GitSpaces>().ok(),
        queue: hub
            .get_scoped::<dyn TaskQueue>(&ClientScope::gts_id(TASK_QUEUE_INSTANCE_ID))
            .ok(),
        configs: hub.get::<dyn ProjectConfigs>().ok(),
        creation: hub.get::<dyn ProjectCreation>().ok(),
        workspaces: hub
            .get::<dyn account_management_sdk::AccountManagementClient>()
            .ok()
            .map(|am| Arc::new(AmWorkspaces(am)) as Arc<dyn CompanyWorkspaces>),
    })
}

/// A repository's copy target while the company has no Git space.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareTargetRequest {
    /// The tenant the connection is looked up from.
    pub tenant: Uuid,
    pub connection_id: Uuid,
    /// `owner/name` or `group/subgroup/name`.
    pub repository: String,
}

/// A repository of the vendor's project, as a part.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareRepositoryRequest {
    /// The vendor's connection that reaches it (one of the project's
    /// sources' connections).
    pub connection_id: Uuid,
    /// `owner/name` or `group/subgroup/name`.
    pub full_path: String,
    /// The branch, tag or commit each version copies; `main` when absent.
    pub git_ref: Option<String>,
    /// Its name in the company's Git space; the path's last segment when
    /// absent.
    pub name: Option<String>,
    /// Where it goes while the company organization has no Git space.
    pub target: Option<ProjectShareTargetRequest>,
}

/// One part of a selection.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectSharePartRequest {
    /// `repository`, `specifications` or `dependency-map` (offered only where
    /// the dependency-map kit answers for the project).
    pub kind: String,
    /// For a `repository` part.
    pub repository: Option<ProjectShareRepositoryRequest>,
}

/// Start sharing a project with a company organization.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareStartRequest {
    /// The vendor's project; its organization must be a vendor.
    pub project_id: Uuid,
    /// The company: another organization of this installation.
    pub company_organization_id: Uuid,
    /// What the share's versions copy.
    pub parts: Vec<ProjectSharePartRequest>,
}

/// A new selection: what the next version copies.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareSelectRequest {
    pub parts: Vec<ProjectSharePartRequest>,
}

/// The models a share's code may be sent to (#1307): entries such as
/// `claude-sonnet-4-5`, `claude-*`, `anthropic/claude-*`. Absent (`null`)
/// drops the list: the vendor's falls back to the installation's default, the
/// company's narrowing goes.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareModelsRequest {
    pub models: Option<Vec<String>>,
}

/// The vendor's files a share's copies may ship as they are in a running
/// product (#1306): `*` globs on repository paths (`public/*`). Empty for
/// none.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareRuntimePathsRequest {
    pub runtime_paths: Vec<String>,
}

/// Where an accepted share's company project goes (ADR-0086 Amendment 3).
/// Neither: the vendor's workspace, made as `<vendor> — projects` when the
/// company has none.
#[derive(Debug, Default)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareAcceptRequest {
    /// A workspace of the company organization.
    pub workspace_id: Option<Uuid>,
    /// The workspace of this name, made (and marked as the vendor's) when
    /// the company has none by it.
    pub workspace_name: Option<String>,
}

impl ProjectShareAcceptRequest {
    fn choice(self) -> Result<WorkspaceChoice, CanonicalError> {
        let name = self
            .workspace_name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty());
        match (self.workspace_id, name) {
            (Some(_), Some(_)) => Err(refusal(Denied::Invalid {
                field: "workspace_name".to_owned(),
                why: "name a workspace or choose one, not both".to_owned(),
            })),
            (Some(id), None) => Ok(WorkspaceChoice::Existing(id)),
            (None, Some(name)) => Ok(WorkspaceChoice::Named(name)),
            (None, None) => Ok(WorkspaceChoice::Vendors),
        }
    }
}

/// The accept's body, which old callers leave out: none, or an empty one,
/// is the default choice.
fn accept_request(body: &[u8]) -> Result<ProjectShareAcceptRequest, CanonicalError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(ProjectShareAcceptRequest::default());
    }
    serde_json::from_slice(body).map_err(|e| {
        VendorCodeError::invalid_argument()
            .with_field_violation("body", e.to_string(), "INVALID")
            .create()
    })
}

fn parts_of(parts: Vec<ProjectSharePartRequest>) -> Result<Vec<SharePart>, CanonicalError> {
    parts
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let kind = PartKind::parse(&p.kind).ok_or_else(|| {
                refusal(Denied::Invalid {
                    field: format!("parts[{i}].kind"),
                    why: "repository, specifications or dependency-map".to_owned(),
                })
            })?;
            Ok(SharePart {
                kind,
                repository: p.repository.map(|r| RepositoryPart {
                    connection_id: r.connection_id,
                    full_path: r.full_path,
                    git_ref: r
                        .git_ref
                        .map(|g| g.trim().to_owned())
                        .filter(|g| !g.is_empty())
                        .unwrap_or_else(|| "main".to_owned()),
                    name: r
                        .name
                        .map(|n| n.trim().to_owned())
                        .filter(|n| !n.is_empty()),
                    target: r.target.map(|t| RepositoryTarget {
                        tenant: t.tenant,
                        connection_id: t.connection_id,
                        repository: t.repository,
                    }),
                }),
            })
        })
        .collect()
}

/// One part of a share's selection. The company reads its kind only.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectSharePartDto {
    pub kind: String,
    /// The vendor's repository (vendor side only).
    pub repository: Option<String>,
    pub git_ref: Option<String>,
    /// Its name in the company's Git space, when set.
    pub name: Option<String>,
}

/// A project share.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareDto {
    pub id: String,
    /// `vendor` or `company`: the side the caller reads the share from.
    pub side: String,
    pub vendor_organization_id: String,
    pub vendor_name: Option<String>,
    /// The vendor's project (vendor side only).
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub company_organization_id: String,
    pub company_name: Option<String>,
    /// `invited` | `accepted` | `declined` | `revoked`.
    pub state: String,
    /// What the next version copies.
    pub parts: Vec<ProjectSharePartDto>,
    /// The newest published version's number.
    pub latest_version: Option<u32>,
    pub invited_by: String,
    pub invited_at: String,
    pub answered_by: Option<String>,
    pub answered_at: Option<String>,
    pub revoked_by: Option<String>,
    pub revoked_at: Option<String>,
    /// The company's linked project, once made.
    pub linked_project_id: Option<String>,
    /// The published version the company's project holds.
    pub linked_version: Option<u32>,
    pub updated_at: String,
    /// The share follows the whole project: each version reads its
    /// repositories again (ADR-0086 Amendment 1).
    pub whole_project: bool,
    /// Whether a company repository a version makes is private.
    pub private: bool,
    /// The product's name in the snapshots' commit subject.
    pub product_name: Option<String>,
    /// The newest version, whatever its state (the company's side: the
    /// newest published).
    pub newest_version: Option<ProjectShareVersionDto>,
    /// The company's workspace its project goes to, chosen on accept
    /// (company side only; absent for a share accepted before ADR-0086
    /// Amendment 3, whose project went to the company's first workspace).
    pub company_workspace_id: Option<String>,
    /// The accept's answer only: that workspace by name, and how it was
    /// found or whether this accept made it.
    pub workspace: Option<ProjectShareWorkspaceDto>,
    /// The accept's answer only: why the company's project, asked for now,
    /// was not made. The share stays accepted; the next version asks again.
    pub project_error: Option<String>,
    /// The models the share's code may be sent to, as the vendor set them
    /// (#1307); absent while the installation's default applies.
    pub allowed_models: Option<Vec<String>>,
    /// The company's narrowing of them: a model must be on both lists.
    pub company_models: Option<Vec<String>>,
    /// The vendor's files the share's copies may ship as they are in a
    /// running product (#1306), as globs on repository paths.
    pub runtime_paths: Vec<String>,
}

/// A workspace of the company organization, as the vendor's share sees it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareWorkspaceDto {
    pub id: String,
    pub name: String,
    /// How it is the vendor's: `marker` (it carries the vendor's mark),
    /// `name` (no mark, the name asked for), `choice` (chosen by id); absent
    /// for one the accept made, or not the vendor's.
    pub found_by: Option<String>,
    /// Made by this accept.
    pub created: bool,
}

/// Where an invitation's company project would go if accepted now.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareWorkspacePlanDto {
    /// The vendor's workspace, when the company has one: accepting without
    /// a choice puts the project there.
    pub workspace: Option<ProjectShareWorkspaceDto>,
    /// What accepting without a choice names the workspace it makes when
    /// the company has none: `<vendor> — projects`.
    pub default_name: String,
    /// The company's workspaces, to choose another (`workspace_id`); the
    /// vendor's among them carries its `found_by`.
    pub workspaces: Vec<ProjectShareWorkspaceDto>,
}

fn placed_dto(p: &Placed) -> ProjectShareWorkspaceDto {
    ProjectShareWorkspaceDto {
        id: p.id.to_string(),
        name: p.name.clone(),
        found_by: p.found_by.map(|f| f.as_str().to_owned()),
        created: p.created,
    }
}

fn workspace_plan_dto(plan: &WorkspacePlan) -> ProjectShareWorkspacePlanDto {
    ProjectShareWorkspacePlanDto {
        workspace: plan.vendors.as_ref().map(placed_dto),
        default_name: plan.default_name.clone(),
        workspaces: plan
            .workspaces
            .iter()
            .map(|w| {
                let vendors = plan.vendors.as_ref().filter(|v| v.id == w.id);
                ProjectShareWorkspaceDto {
                    id: w.id.to_string(),
                    name: w.name.clone(),
                    found_by: vendors
                        .and_then(|v| v.found_by)
                        .map(|f| f.as_str().to_owned()),
                    created: false,
                }
            })
            .collect(),
    }
}

/// The accept's answer: the share, the workspace its project goes to, and
/// why the project was not made now when it was not.
fn accepted_dto(a: &Accepted) -> ProjectShareDto {
    let mut dto = share_dto(&a.share, Seen::Company);
    dto.workspace = a.workspace.as_ref().map(placed_dto);
    dto.project_error = a.project_error.clone();
    dto
}

/// Shares, newest first.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareListDto {
    pub items: Vec<ProjectShareDto>,
    pub total: u32,
}

/// What a version copied of one part.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareCopiedPartDto {
    pub kind: String,
    /// `copying` | `copied` | `failed`.
    pub state: String,
    /// The vendor's repository and ref (vendor side only).
    pub source_repository: Option<String>,
    pub git_ref: Option<String>,
    /// The vendor's commit whose tree was copied.
    pub source_commit: Option<String>,
    /// The company's repository, branch and the snapshot's commit.
    pub target_repository: Option<String>,
    pub branch: Option<String>,
    pub commit: Option<String>,
    /// The snapshot run (vendor side only).
    pub run_id: Option<String>,
    /// A frozen artifact's id and content hash.
    pub artifact_id: Option<String>,
    pub content_hash: Option<String>,
    pub files: Option<u32>,
    /// Why it was not copied (vendor side only).
    pub error: Option<String>,
}

/// One version of a share.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareVersionDto {
    pub number: u32,
    /// `publishing` | `published` | `failed`.
    pub state: String,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub parts: Vec<ProjectShareCopiedPartDto>,
    /// Why it failed (vendor side only).
    pub error: Option<String>,
}

/// A share's versions, newest first. The company reads the published ones.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareVersionListDto {
    pub items: Vec<ProjectShareVersionDto>,
    pub total: u32,
}

/// One Inbox item: an invitation waiting on an owner of the company.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareInboxItemDto {
    pub id: String,
    pub title: String,
    pub share_id: String,
    pub vendor_organization_id: String,
    pub vendor_name: Option<String>,
    pub project_name: Option<String>,
    /// The kinds of the parts selected.
    pub parts: Vec<String>,
    pub at: String,
}

/// The caller's share invitations, as the Inbox reads them.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareInboxDto {
    pub items: Vec<ProjectShareInboxItemDto>,
    /// Every waiting invitation: the list is never paged.
    pub total: u32,
}

fn part_dto(p: &SharePart, seen: Seen) -> ProjectSharePartDto {
    let vendor = seen == Seen::Vendor;
    ProjectSharePartDto {
        kind: p.kind.as_str().to_owned(),
        repository: p
            .repository
            .as_ref()
            .filter(|_| vendor)
            .map(|r| r.full_path.clone()),
        git_ref: p
            .repository
            .as_ref()
            .filter(|_| vendor)
            .map(|r| r.git_ref.clone()),
        name: p
            .repository
            .as_ref()
            .filter(|_| vendor)
            .and_then(|r| r.name.clone()),
    }
}

pub fn share_dto(s: &ProjectShare, seen: Seen) -> ProjectShareDto {
    let id = |u: Uuid| u.to_string();
    ProjectShareDto {
        id: id(s.id),
        side: match seen {
            Seen::Vendor => "vendor",
            Seen::Company => "company",
        }
        .to_owned(),
        vendor_organization_id: id(s.vendor_organization_id),
        vendor_name: s.vendor_name.clone(),
        project_id: (seen == Seen::Vendor).then(|| id(s.project_id)),
        project_name: s.project_name.clone(),
        company_organization_id: id(s.company_organization_id),
        company_name: s.company_name.clone(),
        state: s.state.as_str().to_owned(),
        parts: s.selection.iter().map(|p| part_dto(p, seen)).collect(),
        latest_version: s.latest_published(),
        invited_by: id(s.invited_by),
        invited_at: s.invited_at.clone(),
        answered_by: s.answered_by.map(id),
        answered_at: s.answered_at.clone(),
        revoked_by: s.revoked_by.map(id),
        revoked_at: s.revoked_at.clone(),
        linked_project_id: s.linked_project_id.map(id),
        linked_version: s.linked_version,
        updated_at: s.updated_at.clone(),
        whole_project: s.whole_project,
        private: s.private,
        product_name: s.product_name.clone(),
        newest_version: s
            .versions
            .iter()
            .filter(|v| seen == Seen::Vendor || v.state == VersionState::Published)
            .max_by_key(|v| v.number)
            .map(|v| version_dto(v, seen)),
        company_workspace_id: s
            .company_workspace_id
            .filter(|_| seen == Seen::Company)
            .map(id),
        workspace: None,
        project_error: None,
        allowed_models: s.allowed_models.clone(),
        company_models: s.company_models.clone(),
        runtime_paths: s.runtime_paths.clone(),
    }
}

fn copied_dto(p: &CopiedPart, seen: Seen) -> ProjectShareCopiedPartDto {
    let vendor = seen == Seen::Vendor;
    ProjectShareCopiedPartDto {
        kind: p.kind.map(|k| k.as_str()).unwrap_or_default().to_owned(),
        state: p.state.map(|s| s.as_str()).unwrap_or_default().to_owned(),
        source_repository: p.source_repository.clone().filter(|_| vendor),
        git_ref: p.git_ref.clone().filter(|_| vendor),
        source_commit: p.source_commit.clone(),
        target_repository: p.target_repository.clone(),
        branch: p.branch.clone(),
        commit: p.commit.clone(),
        run_id: p.run_id.filter(|_| vendor).map(|r| r.to_string()),
        artifact_id: p.artifact_id.clone(),
        content_hash: p.content_hash.clone(),
        files: p.files,
        error: p.error.clone().filter(|_| vendor),
    }
}

pub fn version_dto(v: &ShareVersion, seen: Seen) -> ProjectShareVersionDto {
    ProjectShareVersionDto {
        number: v.number,
        state: v.state.as_str().to_owned(),
        created_at: v.created_at.clone(),
        finished_at: v.finished_at.clone(),
        parts: v.parts.iter().map(|p| copied_dto(p, seen)).collect(),
        error: v.error.clone().filter(|_| seen == Seen::Vendor),
    }
}

/// The Inbox's title of an invitation: where it is answered too, since the
/// item opens nothing (a kit's `destination.route` names only its own
/// screens). The portal answers it in "Invitations from vendors" at the top
/// of the Inbox, above the list the item is in, which needs no workspace
/// (ADR-0086 Amendment 4); the Overview's copy of the item points there too.
pub fn inbox_title(s: &ProjectShare) -> String {
    format!(
        "{} shares {} with your organization: accept or decline it in Invitations from vendors, \
         at the top of the Inbox",
        s.vendor_name.as_deref().unwrap_or("A vendor"),
        s.project_name.as_deref().unwrap_or("a project")
    )
}

#[derive(Debug, Deserialize)]
pub struct SharesQuery {
    /// The vendor's project: its shares.
    #[serde(default)]
    project_id: Option<Uuid>,
    /// The organization the caller acts in; its home when absent.
    #[serde(default)]
    organization_id: Option<Uuid>,
    #[serde(flatten)]
    page: PageQuery,
}

#[derive(Debug, Deserialize)]
pub struct OrgQuery {
    #[serde(default)]
    organization_id: Option<Uuid>,
    #[serde(flatten)]
    page: PageQuery,
}

fn page<T>(items: Vec<T>, q: &PageQuery) -> (Vec<T>, u32) {
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let items = items.into_iter().skip(q.offset()).take(q.limit()).collect();
    (items, total)
}

async fn start_share(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Json(req): Json<ProjectShareStartRequest>,
) -> ApiResult<(StatusCode, JsonBody<ProjectShareDto>)> {
    let parts = parts_of(req.parts)?;
    let share = ports(&st, &headers)?
        .start(&ctx, req.project_id, req.company_organization_id, parts)
        .await
        .map_err(refusal)?;
    Ok((StatusCode::CREATED, Json(share_dto(&share, Seen::Vendor))))
}

async fn list_shares(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Query(q): Query<SharesQuery>,
) -> ApiResult<JsonBody<ProjectShareListDto>> {
    let shares = ports(&st, &headers)?
        .given(&ctx, q.organization_id, q.project_id)
        .await
        .map_err(refusal)?;
    let (items, total) = page(shares, &q.page);
    Ok(Json(ProjectShareListDto {
        items: items.iter().map(|s| share_dto(s, Seen::Vendor)).collect(),
        total,
    }))
}

async fn get_share(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let (share, seen) = ports(&st, &headers)?
        .find(&ctx, id, q.organization_id)
        .await
        .map_err(refusal)?;
    Ok(Json(share_dto(&share, seen)))
}

async fn select_parts(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<ProjectShareSelectRequest>,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let parts = parts_of(req.parts)?;
    let share = ports(&st, &headers)?
        .select(&ctx, id, q.organization_id, parts)
        .await
        .map_err(refusal)?;
    Ok(Json(share_dto(&share, Seen::Vendor)))
}

async fn set_models(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<ProjectShareModelsRequest>,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let share = ports(&st, &headers)?
        .set_models(&ctx, id, q.organization_id, req.models)
        .await
        .map_err(refusal)?;
    Ok(Json(share_dto(&share, Seen::Vendor)))
}

async fn set_runtime_paths(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<ProjectShareRuntimePathsRequest>,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let share = ports(&st, &headers)?
        .set_runtime_paths(&ctx, id, q.organization_id, req.runtime_paths)
        .await
        .map_err(refusal)?;
    Ok(Json(share_dto(&share, Seen::Vendor)))
}

async fn narrow_models(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<ProjectShareModelsRequest>,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let share = ports(&st, &headers)?
        .narrow_models(&ctx, id, q.organization_id, req.models)
        .await
        .map_err(refusal)?;
    Ok(Json(share_dto(&share, Seen::Company)))
}

async fn publish_version(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<(StatusCode, JsonBody<ProjectShareVersionDto>)> {
    let version = ports(&st, &headers)?
        .publish(&ctx, id, q.organization_id)
        .await
        .map_err(refusal)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(version_dto(&version, Seen::Vendor)),
    ))
}

async fn list_versions(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<ProjectShareVersionListDto>> {
    let (_, seen, versions) = ports(&st, &headers)?
        .versions(&ctx, id, q.organization_id)
        .await
        .map_err(refusal)?;
    let (items, total) = page(versions, &q.page);
    Ok(Json(ProjectShareVersionListDto {
        items: items.iter().map(|v| version_dto(v, seen)).collect(),
        total,
    }))
}

async fn revoke_share(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let share = ports(&st, &headers)?
        .revoke(&ctx, id, q.organization_id)
        .await
        .map_err(refusal)?;
    Ok(Json(share_dto(&share, Seen::Vendor)))
}

async fn accept_share(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
    body: axum::body::Bytes,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let choice = accept_request(&body)?.choice()?;
    let accepted = ports(&st, &headers)?
        .accept(&ctx, id, q.organization_id, choice)
        .await
        .map_err(refusal)?;
    Ok(Json(accepted_dto(&accepted)))
}

async fn share_workspace(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<ProjectShareWorkspacePlanDto>> {
    let plan = ports(&st, &headers)?
        .workspace_plan(&ctx, id, q.organization_id)
        .await
        .map_err(refusal)?;
    Ok(Json(workspace_plan_dto(&plan)))
}

async fn decline_share(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<ProjectShareDto>> {
    let share = ports(&st, &headers)?
        .answer(&ctx, id, q.organization_id, false)
        .await
        .map_err(refusal)?;
    Ok(Json(share_dto(&share, Seen::Company)))
}

async fn list_invitations(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<ProjectShareListDto>> {
    let shares = ports(&st, &headers)?
        .received(&ctx, q.organization_id)
        .await
        .map_err(refusal)?;
    let (items, total) = page(shares, &q.page);
    Ok(Json(ProjectShareListDto {
        items: items.iter().map(|s| share_dto(s, Seen::Company)).collect(),
        total,
    }))
}

/// `?organization_id=`: the organization the Inbox is read for, which the
/// core's Inbox sends to every `endpoint` source.
#[derive(Debug, Deserialize)]
pub struct InboxQuery {
    /// The organization on screen; the caller's home when absent.
    #[serde(default)]
    organization_id: Option<Uuid>,
}

async fn share_inbox(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Query(q): Query<InboxQuery>,
) -> ApiResult<JsonBody<ProjectShareInboxDto>> {
    let shares = ports(&st, &headers)?
        .inbox(&ctx, q.organization_id)
        .await
        .map_err(refusal)?;
    Ok(Json(ProjectShareInboxDto {
        total: u32::try_from(shares.len()).unwrap_or(u32::MAX),
        items: shares
            .iter()
            .map(|s| ProjectShareInboxItemDto {
                id: format!("share-invitation:{}", s.id),
                title: inbox_title(s),
                share_id: s.id.to_string(),
                vendor_organization_id: s.vendor_organization_id.to_string(),
                vendor_name: s.vendor_name.clone(),
                project_name: s.project_name.clone(),
                parts: s
                    .selection
                    .iter()
                    .map(|p| p.kind.as_str().to_owned())
                    .collect(),
                at: s.invited_at.clone(),
            })
            .collect(),
    }))
}

/// One row of Share project's proposal: a repository of the project and the
/// company repository it goes to.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectSharePlanRowDto {
    /// The vendor's connection that reaches it.
    pub connection_id: String,
    /// The vendor's repository.
    pub full_path: String,
    /// The ref a version copies: the share's, else its branch in Sources,
    /// else `main`.
    pub git_ref: String,
    /// Its name in the company's Git space, editable.
    pub name: String,
    /// `<space owner>/<name>`, when the company has a Git space.
    pub target_repository: Option<String>,
}

/// What Share project proposes for a project and a company.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectSharePlanDto {
    pub project_id: String,
    pub company_organization_id: String,
    pub company_name: String,
    /// The company's Git space's owner (its group or organization), where
    /// every repository goes; absent until the company has one.
    pub git_space_owner: Option<String>,
    /// A row per repository of the project, in its order.
    pub rows: Vec<ProjectSharePlanRowDto>,
    /// The live share with this company, shared again by Share project.
    pub share_id: Option<String>,
    pub share_state: Option<String>,
    /// The live share's choices, or the defaults.
    pub private: bool,
    pub product_name: Option<String>,
    /// The artifact kinds the project offers beside its repositories, and
    /// those the live share holds.
    pub offered: Vec<String>,
    pub selected: Vec<String>,
}

/// A row of Share project changed from the proposal.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareRepositoryChoiceRequest {
    /// The vendor's repository, one of the project's.
    pub full_path: String,
    /// Its name in the company's Git space: one path segment.
    pub name: Option<String>,
    /// The ref copied.
    pub git_ref: Option<String>,
}

/// Share a whole project with a company organization.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProjectShareProjectRequest {
    /// The vendor's project: every repository of its Sources is shared.
    pub project_id: Uuid,
    /// The company: another organization of this installation.
    pub company_organization_id: Uuid,
    /// Rows changed from the proposal (`GET share-plan`).
    pub repositories: Option<Vec<ProjectShareRepositoryChoiceRequest>>,
    /// `specifications`, `dependency-map`: the artifact parts beside the
    /// repositories.
    pub artifacts: Option<Vec<String>>,
    /// A company repository a version makes is private (default yes).
    pub private: Option<bool>,
    /// The product's name in the snapshots' commit subject.
    pub product_name: Option<String>,
}

/// The share and the version Share project published.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectShareProjectDto {
    pub share: ProjectShareDto,
    pub version: ProjectShareVersionDto,
}

#[derive(Debug, Deserialize)]
pub struct PlanQuery {
    project_id: Uuid,
    company_organization_id: Uuid,
}

pub fn plan_dto(project: Uuid, company: Uuid, plan: &SharePlan) -> ProjectSharePlanDto {
    let owner = plan
        .space
        .as_ref()
        .map(|s| s.owner.trim_matches('/').to_owned());
    ProjectSharePlanDto {
        project_id: project.to_string(),
        company_organization_id: company.to_string(),
        company_name: plan.company_name.clone(),
        git_space_owner: owner.clone(),
        rows: plan
            .parts
            .iter()
            .filter_map(|p| p.repository.as_ref())
            .map(|r| {
                let name = target_name(r);
                ProjectSharePlanRowDto {
                    connection_id: r.connection_id.to_string(),
                    full_path: r.full_path.clone(),
                    git_ref: r.git_ref.clone(),
                    target_repository: owner.as_ref().map(|o| format!("{o}/{name}")),
                    name,
                }
            })
            .collect(),
        share_id: plan.share.as_ref().map(|s| s.id.to_string()),
        share_state: plan.share.as_ref().map(|s| s.state.as_str().to_owned()),
        private: plan.share.as_ref().is_none_or(|s| s.private),
        product_name: plan.share.as_ref().and_then(|s| s.product_name.clone()),
        offered: plan.offered.iter().map(|k| k.as_str().to_owned()).collect(),
        selected: plan
            .share
            .as_ref()
            .map(|s| {
                s.selection
                    .iter()
                    .filter(|p| p.kind.is_artifact())
                    .map(|p| p.kind.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The request as the service's: the artifact kinds parsed.
pub fn share_project_of(req: ProjectShareProjectRequest) -> Result<ShareProject, CanonicalError> {
    let artifacts = req
        .artifacts
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, k)| {
            PartKind::parse(&k)
                .filter(|k| k.is_artifact())
                .ok_or_else(|| {
                    refusal(Denied::Invalid {
                        field: format!("artifacts[{i}]"),
                        why: "specifications or dependency-map".to_owned(),
                    })
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ShareProject {
        project: req.project_id,
        company: req.company_organization_id,
        repositories: req
            .repositories
            .unwrap_or_default()
            .into_iter()
            .map(|r| RepositoryChoice {
                full_path: r.full_path,
                name: r.name,
                git_ref: r.git_ref,
            })
            .collect(),
        artifacts,
        private: req.private,
        product_name: req.product_name,
    })
}

async fn share_plan(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Query(q): Query<PlanQuery>,
) -> ApiResult<JsonBody<ProjectSharePlanDto>> {
    let plan = ports(&st, &headers)?
        .plan(&ctx, q.project_id, q.company_organization_id)
        .await
        .map_err(refusal)?;
    Ok(Json(plan_dto(
        q.project_id,
        q.company_organization_id,
        &plan,
    )))
}

async fn share_project(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    headers: HeaderMap,
    Json(req): Json<ProjectShareProjectRequest>,
) -> ApiResult<(StatusCode, JsonBody<ProjectShareProjectDto>)> {
    let req = share_project_of(req)?;
    let (share, version) = ports(&st, &headers)?
        .share_project(&ctx, req)
        .await
        .map_err(refusal)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(ProjectShareProjectDto {
            share: share_dto(&share, Seen::Vendor),
            version: version_dto(&version, Seen::Vendor),
        }),
    ))
}

const ORG_PARAM: &str = "The organization the caller acts in, when it is not its home";

pub fn register_routes(router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    let router = OperationBuilder::get("/studio-vendor-code/v1/share-plan")
        .operation_id("studio_vendor_code.get_share_plan")
        .summary("What Share project proposes for a vendor's project and a company")
        .description(
            "ADR-0086 Amendment 1: a row per repository of the project's Sources, in its order, \
             with the company repository it goes to (`<space owner>/<name>`; the name is the \
             repository's last segment, flattened where two would collide, and the name the live \
             share gave it is kept), the company's Git space, the live share with that company \
             and the artifact parts the project offers. The project's organization must be a \
             vendor (403 `NOT_A_VENDOR`) and the caller must reach the project.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The vendor's project")
        .query_param("company_organization_id", true, "The company organization")
        .handler(share_plan)
        .json_response_with_schema::<ProjectSharePlanDto>(openapi, StatusCode::OK, "The proposal")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-vendor-code/v1/project-shares")
        .operation_id("studio_vendor_code.create_project_share")
        .summary("Share a vendor's whole project with a company organization")
        .description(
            "ADR-0086 Amendment 1: every repository of the project's Sources goes into the \
             company's Git space, named as `repositories` asks or as `GET share-plan` proposes, \
             with the `artifacts` asked for. The live share with that company is shared again \
             (its names kept, a repository added since joins), else a new share starts invited. \
             The next version is published at once: a snapshot run per repository (a company \
             repository that holds no snapshot of the same vendor repository fails its row with \
             `TARGET_TAKEN`). Once the company's owner accepts and a version is published, the \
             company's \"Work on vendor code\" project is made with the same repositories in the \
             same order. 400 `VERSION_PUBLISHING` while a version is still being published. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the share's start or its version (ADR-0092): that step changed nothing.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .handler(share_project)
        .json_request::<ProjectShareProjectRequest>(
            openapi,
            "The project, the company and the rows changed",
        )
        .json_response_with_schema::<ProjectShareProjectDto>(
            openapi,
            StatusCode::ACCEPTED,
            "The share and the version being published",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-vendor-code/v1/shares")
        .operation_id("studio_vendor_code.start_share")
        .summary("Start sharing a vendor's project with a company organization")
        .description(
            "Starts a project share (ADR-0086): the project's organization must be a vendor (403 \
             `NOT_A_VENDOR` otherwise) and the caller must reach the project; the company is \
             another organization of this installation. The share starts `invited`, with the \
             parts given (repositories, `specifications`, and `dependency-map` where the \
             dependency-map kit answers for the project, 400 `PART_NOT_OFFERED` otherwise). The \
             invitation reaches the company's owners' Inbox. Nothing is copied until a version is \
             published. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the step (ADR-0092): nothing changed.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .handler(start_share)
        .json_request::<ProjectShareStartRequest>(openapi, "The project, the company and the parts")
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::CREATED, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-vendor-code/v1/shares")
        .operation_id("studio_vendor_code.list_shares")
        .summary("The shares a vendor organization gives, or one project's")
        .description(
            "The project shares `organization_id` (the caller's home when absent) gives, newest \
             first, or those of `project_id`: each with its state, its selection and its newest \
             published version. Answered to whoever reaches the organization or the project.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", false, "The vendor's project")
        .query_param("organization_id", false, ORG_PARAM)
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "1..=200 (default 50)", "integer")
        .handler(list_shares)
        .json_response_with_schema::<ProjectShareListDto>(openapi, StatusCode::OK, "The shares")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-vendor-code/v1/shares/{share_id}")
        .operation_id("studio_vendor_code.get_share")
        .summary("One project share, from the vendor's side or the company's")
        .description(
            "The share as the caller's organization (or `organization_id`) sees it: the vendor's \
             side when it gives the share (the caller reaches the project), the company's when it \
             received it (the caller owns the company organization). The company's side names \
             the vendor, the project's name and the parts' kinds, nothing else of the project.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(get_share)
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-vendor-code/v1/shares/{share_id}/parts")
        .operation_id("studio_vendor_code.update_share_parts")
        .summary("Change what a share's next version copies")
        .description(
            "Replaces the share's selection. The change is the share's at once and reaches the \
             company only with the next published version; versions already published keep what \
             they copied. Vendor side only; refused for a declined or revoked share (400 `SHARE_DECLINED`, `SHARE_REVOKED`).",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(select_parts)
        .json_request::<ProjectShareSelectRequest>(openapi, "The new selection")
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-vendor-code/v1/shares/{share_id}/models")
        .operation_id("studio_vendor_code.update_share_models")
        .summary("Set the models a share's code may be sent to")
        .description(
            "The vendor's list of models (`claude-sonnet-4-5`), prefixes (`claude-*`) and \
             provider-bound entries (`anthropic/claude-*`) the share's code may reach. A model \
             request from the company's workspace of the share is refused \
             (`MODEL_NOT_APPROVED`) for any other model. `null` takes the installation's \
             default again; an empty list allows none. Vendor side only.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(set_models)
        .json_request::<ProjectShareModelsRequest>(openapi, "The list")
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-vendor-code/v1/shares/{share_id}/runtime-paths")
        .operation_id("studio_vendor_code.update_share_runtime_paths")
        .summary("Set which of the vendor's files may ship in a running product")
        .description(
            "The vendor's files the share's copies may ship as they are in a company's running \
             product (static assets, `public/*`), as `*` globs on repository paths. Where the \
             edition guarantees build protection, a company's build is refused when its image \
             carries any other copy of the vendor's files. An empty list allows none. Vendor \
             side only: the company cannot widen it.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(set_runtime_paths)
        .json_request::<ProjectShareRuntimePathsRequest>(openapi, "The paths")
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-vendor-code/v1/shares/{share_id}/company-models")
        .operation_id("studio_vendor_code.update_share_company_models")
        .summary("Narrow the models a received share's code may be sent to")
        .description(
            "The company's narrowing of the vendor's list: a model must be on both, so the \
             company can take models away, never add one. `null` drops the narrowing. An owner \
             of the company organization only.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(narrow_models)
        .json_request::<ProjectShareModelsRequest>(openapi, "The narrowing")
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-vendor-code/v1/shares/{share_id}/versions")
        .operation_id("studio_vendor_code.create_share_version")
        .summary("Publish a share's next version")
        .description(
            "Numbers the next version and copies the selection into it at this moment: each \
             artifact part frozen now (read as the caller), each repository by a \
             `vendor_code.snapshot` run into the company organization's Git space (or the \
             repository the part names while the company has none). Answers 202 with the version \
             `publishing`; it becomes `published` when every part is copied, `failed` when one is \
             not, and does not change after. One version at a time (400 `VERSION_PUBLISHING`); refused after revoke (400 `SHARE_REVOKED`). \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the step (ADR-0092): nothing changed.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(publish_version)
        .json_response_with_schema::<ProjectShareVersionDto>(
            openapi,
            StatusCode::ACCEPTED,
            "The version, publishing",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-vendor-code/v1/shares/{share_id}/versions")
        .operation_id("studio_vendor_code.list_share_versions")
        .summary("A share's versions, newest first")
        .description(
            "Each version's number, state and what it copied of each part: for a repository the \
             vendor's commit and the company's snapshot commit, for an artifact the frozen copy's \
             id and hash. The company reads the published versions only.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "1..=200 (default 50)", "integer")
        .handler(list_versions)
        .json_response_with_schema::<ProjectShareVersionListDto>(
            openapi,
            StatusCode::OK,
            "The versions",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-vendor-code/v1/shares/{share_id}/revoke")
        .operation_id("studio_vendor_code.revoke_share")
        .summary("Revoke a project share")
        .description(
            "No version is published after; a pending invitation leaves the company's Inbox. \
             What the company already received stays with it (ADR-0086 §7). Vendor side only. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the step (ADR-0092): nothing changed.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(revoke_share)
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-vendor-code/v1/shares/{share_id}/workspace")
        .operation_id("studio_vendor_code.get_share_workspace")
        .summary("Where an invitation's company project would go")
        .description(
            "Where the company's \"Work on vendor code\" project of share `share_id` would go if \
             accepted now (ADR-0086 Amendment 3): the vendor's workspace in the company when it \
             has one (`workspace`: the one marked as the vendor's, else the unmarked one named \
             `default_name`, compared without case), the name a new one gets by default \
             (`<vendor> — projects`), and the company's workspaces to choose another. An owner \
             of the company organization's (403 `NOT_AN_OWNER` for anybody else).",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(share_workspace)
        .json_response_with_schema::<ProjectShareWorkspacePlanDto>(
            openapi,
            StatusCode::OK,
            "Where the project would go",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-vendor-code/v1/shares/{share_id}/accept")
        .operation_id("studio_vendor_code.accept_share")
        .summary("Accept a project share, as an owner of the company organization")
        .description(
            "An owner of the company organization accepts an invited share (403 `NOT_AN_OWNER` \
             for anybody else; 400 `SHARE_ANSWERED` or `SHARE_REVOKED` once it was answered or \
             revoked). The company's \"Work on vendor code\" project goes to the vendor's \
             workspace in the company (ADR-0086 Amendment 3): without a body, the one \
             `GET …/workspace` names, made as `<vendor> — projects` and marked as the vendor's \
             when the company has none; `workspace_id` puts it in another workspace of the \
             company, `workspace_name` in the workspace of that name (made and marked when the \
             company has none by it). The workspace is found or made before the share changes: \
             400 on `workspace_id` or `workspace_name` when it cannot be, and the share stays \
             invited. With a version published the project is asked for at once; the answer is \
             the share after that (`linked_project_id`), `workspace` (where it goes, \
             `created` when this accept made it) and `project_error` when the project was not \
             made now (the share stays accepted; the next version asks again). \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the step (ADR-0092): nothing changed.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .json_request::<ProjectShareAcceptRequest>(
            openapi,
            "Where the company's project goes; optional",
        )
        .request_optional()
        .handler(accept_share)
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-vendor-code/v1/shares/{share_id}/decline")
        .operation_id("studio_vendor_code.decline_share")
        .summary("Decline a project share, as an owner of the company organization")
        .description(
            "An owner of the company organization declines an invited share (403 `NOT_AN_OWNER` \
             for anybody else). A declined share stays declined; the vendor may start a new one.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("share_id", "The share")
        .query_param("organization_id", false, ORG_PARAM)
        .handler(decline_share)
        .json_response_with_schema::<ProjectShareDto>(openapi, StatusCode::OK, "The share")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-vendor-code/v1/share-invitations")
        .operation_id("studio_vendor_code.list_share_invitations")
        .summary("The shares a company organization received")
        .description(
            "The project shares `organization_id` (the caller's home when absent) received, \
             newest first: invitations waiting for an answer and the shares it answered. Its \
             owners' (403 `NOT_AN_OWNER` for anybody else).",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("organization_id", false, ORG_PARAM)
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "1..=200 (default 50)", "integer")
        .handler(list_invitations)
        .json_response_with_schema::<ProjectShareListDto>(openapi, StatusCode::OK, "The shares")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    OperationBuilder::get("/studio-vendor-code/v1/share-inbox")
        .operation_id("studio_vendor_code.list_inbox_share_invitations")
        .summary("The caller's share invitations, as Inbox items")
        .description(
            "The Vendor code kit's Inbox source (`kit.json` `inbox`, kind `endpoint`): the \
             invitations waiting on an owner of the organization the Inbox is read for, one item \
             each, titled with where the portal answers them. Empty for anybody who is not its \
             owner; a revoked or answered share has no item.",
        )
        .tag("StudioVendorCode")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "organization_id",
            false,
            "The organization the Inbox is read for (the one on screen), when it is not the \
             caller's home",
        )
        .handler(share_inbox)
        .json_response_with_schema::<ProjectShareInboxDto>(openapi, StatusCode::OK, "The items")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
}
