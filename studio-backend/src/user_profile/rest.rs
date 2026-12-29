//! HTTP surface for the identity/user gear.
//!
//! `/studio-user/v1/me*` is self-service: any authenticated caller resolves to
//! their own canonical user and reads/edits their profile, sign-in methods and
//! memberships. Membership WRITES for an organization are gated on being an
//! OWNER of that organization (per-org authority, not a platform-wide admin).
//! Cross-org identity operations (read any user, alias, merge, resolve) are a
//! narrow platform-admin action.

use std::sync::Arc;

use axum::{
    Extension, Router,
    extract::{Path, Query},
};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::alias_policy::Confidence;
use super::leaving;
use super::service::{
    AliasOutcome, Colleague, ConfirmReport, DirectoryProfile, IdentityService, LoginView,
    MembershipView, Offered, PersonEmail, ProfilePatch, UserProfile, check_ui_preferences,
};

#[resource_error(gts_id!("cf.studio.user.profile.v1~"))]
pub struct UserProfileError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

// ── DTOs ────────────────────────────────────────────────────────────────────

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct UserProfileDto {
    pub id: String,
    pub display_name: Option<String>,
    /// The address the person typed. `emails` lists every address they hold.
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub locale: Option<String>,
    pub created_at_epoch_ms: i64,
    pub updated_at_epoch_ms: i64,
    pub merged_into: Option<String>,
    /// Every address the person can be reached at: the profile's, each
    /// sign-in's and each attributed `email` identity, primary first marked.
    pub emails: Vec<PersonEmailDto>,
    /// When the person last made a request, to within five minutes; null
    /// until they are seen.
    pub last_seen_at_epoch_ms: Option<i64>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct UpdateProfileRequest {
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub locale: Option<String>,
}

/// The caller's remembered UI choices.
///
/// A flat map of short strings whose keys the portal owns — `projects.view`
/// is `table` or `tiles`, and this gear has no opinion on either. What it does
/// own is the size: see `check_ui_preferences`.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct UiPreferencesDto {
    pub preferences: std::collections::BTreeMap<String, String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct UpdateUiPreferencesRequest {
    /// The complete set. Sent whole, stored whole — a merge would leave no way
    /// to forget a preference, because an absent key would mean "unchanged"
    /// rather than "drop it".
    pub preferences: std::collections::BTreeMap<String, String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct LoginDto {
    pub provider: String,
    pub subject: String,
    pub verified: bool,
    pub linked_at_epoch_ms: i64,
    /// The address the identity provider holds for this sign-in, as last read.
    pub email: Option<String>,
    /// Whether the identity provider vouches for that address.
    pub email_verified: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct LoginListDto {
    pub items: Vec<LoginDto>,
}

/// A person's membership in one organization, carrying the role held there.
///
/// **Not** `MembershipDto`: the resource-group system gear already registers a
/// schema by that name, and the OpenAPI registry is shared across the whole
/// assembly — a second definition under the same name panics the boot, not the
/// request. Nothing in `cargo build`, `clippy` or the tests catches it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OrgMembershipDto {
    pub user_id: String,
    pub org_id: String,
    pub role: String,
    /// `active` or `suspended`. A suspended membership grants nothing while it
    /// stands — the organization does not appear in what this person may reach
    /// — and still records that they belong here and in what role.
    pub status: String,
    pub source: String,
    pub created_at_epoch_ms: i64,
    pub updated_at_epoch_ms: i64,
    /// The organization's name, on the caller's own list (`/me/memberships`):
    /// a member of an organization outside their token's subtree cannot read
    /// it any other way, and needs it to switch there.
    pub org_name: Option<String>,
    /// On the caller's own list (`/me/memberships`) only: whether they may
    /// administer this organization, by the rule its administration screens'
    /// guards apply (a platform administrator, its owner, or on the roles
    /// model a holder of an administrative privilege). The portal shows the
    /// organization's settings by it. `false` for a suspended membership;
    /// absent on every other list.
    pub may_administer: Option<bool>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MembershipListDto {
    pub items: Vec<OrgMembershipDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SwitchHomeOrganizationRequest {
    /// An organization the caller holds an active membership in.
    pub org_id: String,
}

/// The caller's home organization after a switch: what their next token is
/// scoped to, and the role it carries there.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct HomeOrganizationDto {
    pub org_id: String,
    pub role: String,
}

/// One address a person can be reached at.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PersonEmailDto {
    /// Lowercased.
    pub address: String,
    /// `profile` (typed by the person), `sign_in` (what the identity provider
    /// holds for one of their logins) or `alias` (an attributed `email`
    /// identity).
    pub source: String,
    /// Whether the identity provider, or a confirmed alias, vouches for it.
    pub verified: bool,
    /// The one to show first.
    pub primary: bool,
}

/// How an organization describes one of its people. Shown, never decided
/// from.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MemberDirectoryDto {
    /// The company the person works for.
    pub affiliation: Option<String>,
    pub department: Option<String>,
    /// Job title.
    pub title: Option<String>,
    /// The member they report to, as a user id.
    pub reports_to: Option<String>,
}

/// How the organization describes one member, sent whole: an absent or
/// blank field clears it.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct UpdateMemberDirectoryRequest {
    pub affiliation: Option<String>,
    pub department: Option<String>,
    pub title: Option<String>,
    /// A member of the same organization, by user id.
    pub reports_to: Option<String>,
}

/// A photo to store, base64-encoded.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct UploadAvatarRequest {
    /// `image/png`, `image/jpeg`, `image/webp` or `image/gif`; it must match
    /// the bytes.
    pub content_type: String,
    /// Standard base64 of the image, at most 1 MiB decoded.
    pub data: String,
}

/// Somebody the caller shares an organization with, as any member of it
/// sees them (ADR-0036). No addresses and no sign-ins: those stay with
/// `people.view`.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ColleagueDto {
    /// The organization this row is about; a person in two shared
    /// organizations has a row in each, with that organization's description.
    pub org_id: String,
    pub user_id: String,
    /// Absent when the person never gave a name and the realm had none.
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    /// `owner`, `admin` or `member`.
    pub role: String,
    pub directory: MemberDirectoryDto,
    /// When they last made a request, to within five minutes.
    pub last_seen_at_epoch_ms: Option<i64>,
}

/// A page of colleagues.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ColleagueListDto {
    pub items: Vec<ColleagueDto>,
    pub total: u32,
}

/// One member of an organization, with who they are: what a members screen
/// shows. The profile fields are absent when the person's profile cannot be
/// read (a person merged away, a row older than profiles).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OrganizationMemberDto {
    pub user_id: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    /// Every address the member holds; see `UserProfileDto.emails`.
    pub emails: Vec<PersonEmailDto>,
    pub avatar_url: Option<String>,
    /// When the member last made a request; null until they are seen.
    pub last_seen_at_epoch_ms: Option<i64>,
    /// How the organization describes the member.
    pub directory: MemberDirectoryDto,
    pub role: String,
    /// `active` or `suspended`.
    pub status: String,
    /// How the membership arose: `creation`, `assignment`, `invitation`,
    /// `bootstrap`, `first_login`, `manual`.
    pub source: String,
    pub created_at_epoch_ms: i64,
    pub updated_at_epoch_ms: i64,
    /// With `include=aliases`: the external identities attributed to the
    /// member, strongest first, as `.../members/{user_id}/identities` lists
    /// them, so a picker needs no request per member. Null otherwise.
    pub aliases: Option<Vec<AliasDto>>,
}

/// `GET .../members`' query: what to answer with each member, and the page.
#[derive(Debug, Default, serde::Deserialize)]
pub struct MembersQuery {
    /// `aliases`: each member's attributed identities too.
    #[serde(default)]
    pub include: Option<String>,
    #[serde(flatten)]
    pub page: crate::pagination::PageQuery,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OrganizationMemberListDto {
    pub items: Vec<OrganizationMemberDto>,
    /// Members across every page.
    pub total: u32,
}

/// Everything that identifies one member: how they sign in, and which external
/// accounts are attributed to them. What a members screen shows when a row is
/// opened.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MemberIdentitiesDto {
    pub user_id: String,
    /// Sign-in methods, oldest first. For `provider: keycloak` the `subject` is
    /// the realm user id the identity directory lists.
    pub logins: Vec<LoginDto>,
    /// Attributed external identities, strongest first.
    pub aliases: Vec<AliasDto>,
}

/// The roles a membership may carry. `owner` is the one that administers
/// (its access-config grant is kept in step with it); `admin` and `member`
/// are what an invitation may offer.
pub const MEMBERSHIP_ROLES: &[&str] = &[crate::access_config::ROLE_OWNER, "admin", "member"];

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PutMembershipRequest {
    /// The role this person holds in THIS organization.
    pub role: String,
    /// `active` (the default) or `suspended`.
    ///
    /// Suspending is not removing: the row stays, with the role it would come
    /// back to. It is the same edit to the same row as changing a role, so it
    /// arrives on the same request and passes the same rule — an organization
    /// cannot be left with no owner who can act, whichever of the two did it.
    #[serde(default)]
    pub status: Option<String>,
    /// How the membership was established: "assignment", "grant", "manual".
    pub source: Option<String>,
    /// How the organization describes the person — company, department,
    /// title, manager. Absent leaves the description as it is; present
    /// replaces it whole.
    #[serde(default)]
    pub directory: Option<UpdateMemberDirectoryRequest>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AddAliasRequest {
    pub kind: String,
    pub external_id: String,
    /// `suggested`, `claimed` or `confirmed`. Defaults to `suggested`.
    ///
    /// An unrecognised value is a 400, not a silent downgrade to `suggested` —
    /// a typo'd `confirmd` used to become a hypothesis without telling anyone.
    pub confidence: Option<String>,
}

/// The external identity a self-service call is about.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AliasRefRequest {
    /// `github` | `gitlab` | `bitbucket` | ...
    pub kind: String,
    /// The provider-native login or identifier.
    pub external_id: String,
}

/// One external identity attributed to the caller.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AliasDto {
    pub kind: String,
    pub external_id: String,
    /// `suggested` | `claimed` | `confirmed`.
    pub confidence: String,
    /// Whether activity on this identity is attributed to the caller. True only
    /// for `confirmed`.
    pub attributes: bool,
    pub added_at_epoch_ms: i64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AliasListDto {
    pub aliases: Vec<AliasDto>,
}

/// The answer to a self-service alias write.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AliasWriteDto {
    /// `written` | `written_over_a_proof` | `already_held` | `refused`.
    pub outcome: String,
    /// Present when `outcome` is `refused`: why, in terms the caller can act on.
    pub reason: Option<String>,
    /// The caller's identities after the write.
    pub aliases: Vec<AliasDto>,
}

/// What one confirmation pass over the caller's connections did.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConfirmReportDto {
    pub confirmed: Vec<AliasPairDto>,
    pub already_confirmed: i64,
    /// Team or bot credentials: proving control of a shared account says
    /// nothing about who the caller is.
    pub skipped_shared: i64,
    /// Personal connections belonging to somebody else.
    pub skipped_other_owner: i64,
    /// Personal connections written before the record named its creator.
    pub skipped_unknown_owner: i64,
    /// Brokered logins whose provider reported no handle to attribute.
    pub skipped_no_handle: i64,
    pub refused: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct InviteRequest {
    /// The address the invitation is bound to. Only somebody whose identity
    /// provider has verified this address can accept it.
    pub email: String,
    /// `member` or `admin`. Not `owner` — ownership is not something a link
    /// can confer.
    pub role: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InvitationDto {
    pub id: String,
    pub org_id: String,
    pub email: String,
    pub role: String,
    pub expires_at_epoch_ms: i64,
    pub accepted_at_epoch_ms: Option<i64>,
}

/// One project of an organization, in its access view.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AccessProjectDto {
    pub project_id: String,
    pub name: String,
    pub workspace_id: String,
    pub workspace_name: String,
}

/// What one person's grants give them in one project.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectReachDto {
    pub project_id: String,
    /// The role they hold there (an access-config role key, or the
    /// membership's role on the `tenant` model); none when they do not
    /// reach it.
    pub role: Option<String>,
    /// `organization` (a grant on the whole organization), `project` (a
    /// grant on this project), `membership` (the role an `admin` or `owner`
    /// membership carries), `model` (every member, on the `tenant` model),
    /// or `none`.
    pub via: String,
    /// Whether they may open the project's IDE sessions (`session.open`).
    pub session_open: bool,
}

/// One member of an organization and what they reach.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PersonAccessDto {
    pub user_id: String,
    pub display_name: Option<String>,
    pub role: String,
    pub status: String,
    pub projects: Vec<ProjectReachDto>,
}

/// Who reaches what in an organization (#1311).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OrganizationAccessDto {
    pub organization_id: String,
    /// `tenant` (every member reaches every project) or `roles` (grants
    /// decide, per organization or per project).
    pub model: String,
    pub projects: Vec<AccessProjectDto>,
    pub people: Vec<PersonAccessDto>,
    /// Invitations not yet accepted; tokens are never included.
    pub invitations: Vec<InvitationDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InvitationCreatedDto {
    pub invitation: InvitationDto,
    /// Shown once and never again — only its digest is stored. Hand it to the
    /// person being invited.
    pub token: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InvitationListDto {
    pub items: Vec<InvitationDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AcceptInvitationRequest {
    /// The token from the invitation message. Send this or `invitation_id`.
    #[serde(default)]
    pub token: Option<String>,
    /// The id of one of the invitations `GET /me/invitations` listed for you.
    ///
    /// That listing is built by matching invitations to addresses this person
    /// has proven, so an id from it carries the same proof the token does —
    /// which is what makes accepting from the portal possible at all, since the
    /// token is never stored and cannot be shown again.
    #[serde(default)]
    pub invitation_id: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AliasPairDto {
    pub kind: String,
    pub external_id: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct MergeRequest {
    pub from_user_id: String,
    pub into_user_id: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MergeResultDto {
    pub logins_moved: u32,
    pub aliases_moved: u32,
    pub memberships_moved: u32,
    /// Grants that named the merged-away person and now name the target.
    pub grants_moved: u32,
}

/// What a grant rekey did (ADR-0040 §5).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RekeyReportDto {
    /// Organizations whose access config was read.
    pub organizations: u32,
    /// Grants that now name a person rather than a login, plus the duplicates
    /// the rewrite produced and removed. Zero on a second run.
    pub rewritten: u32,
    /// Organizations that could not be read or written; re-run to retry them.
    pub failed: u32,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ResolveRequest {
    pub provider: String,
    pub subject: String,
    /// What to call the person when this is the first time they are seen —
    /// an administrator adding somebody who has not signed in yet knows their
    /// name from the identity provider. Ignored for a person who exists.
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ResolveResultDto {
    pub user_id: String,
}

fn to_dto(p: UserProfile, emails: Vec<PersonEmail>) -> UserProfileDto {
    UserProfileDto {
        id: p.id,
        display_name: p.display_name,
        email: p.email,
        avatar_url: p.avatar_url,
        locale: p.locale,
        created_at_epoch_ms: p.created_at_epoch_ms,
        updated_at_epoch_ms: p.updated_at_epoch_ms,
        merged_into: p.merged_into,
        emails: emails.into_iter().map(email_dto).collect(),
        last_seen_at_epoch_ms: p.last_seen_at_epoch_ms,
    }
}

fn login_to_dto(l: LoginView) -> LoginDto {
    LoginDto {
        provider: l.provider,
        subject: l.subject,
        verified: l.verified,
        linked_at_epoch_ms: l.linked_at_epoch_ms,
        email: l.email,
        email_verified: l.email_verified,
    }
}

fn membership_to_dto(m: MembershipView) -> OrgMembershipDto {
    OrgMembershipDto {
        user_id: m.user_id,
        org_id: m.org_id,
        role: m.role,
        status: m.status,
        source: m.source,
        created_at_epoch_ms: m.created_at_epoch_ms,
        updated_at_epoch_ms: m.updated_at_epoch_ms,
        org_name: None,
        may_administer: None,
    }
}

fn email_dto(e: PersonEmail) -> PersonEmailDto {
    PersonEmailDto {
        address: e.address,
        source: e.source.to_owned(),
        verified: e.verified,
        primary: e.primary,
    }
}

fn directory_dto(d: DirectoryProfile) -> MemberDirectoryDto {
    MemberDirectoryDto {
        affiliation: d.affiliation,
        department: d.department,
        title: d.title,
        reports_to: d.reports_to,
    }
}

/// A profile as the API answers it: with every address the person holds.
async fn profile_dto(service: &IdentityService, profile: UserProfile) -> ApiResult<UserProfileDto> {
    let emails = service
        .emails_of(&profile.id, profile.email.as_deref())
        .await
        .map_err(internal)?;
    Ok(to_dto(profile, emails))
}

/// How many people a members listing asks the realm about at once.
const REALM_READ_WINDOW: usize = 4;

fn colleague_dto(c: Colleague) -> ColleagueDto {
    ColleagueDto {
        org_id: c.org_id,
        user_id: c.user_id,
        display_name: c.display_name,
        avatar_url: c.avatar_url,
        role: c.role,
        directory: directory_dto(c.directory),
        last_seen_at_epoch_ms: c.last_seen_at_epoch_ms,
    }
}

async fn list_my_colleagues(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Query(page): Query<crate::pagination::PageQuery>,
) -> ApiResult<JsonBody<ColleagueListDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let items = service
        .colleagues(&user_id)
        .await
        .map_err(internal)?
        .into_iter()
        .map(colleague_dto)
        .collect();
    let (items, total) = crate::pagination::page_of(items, page);
    Ok(Json(ColleagueListDto { items, total }))
}

async fn upsert_my_avatar(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<UploadAvatarRequest>,
) -> ApiResult<JsonBody<UserProfileDto>> {
    use base64::Engine as _;
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(req.data.trim())
        .map_err(|_| {
            UserProfileError::invalid_argument()
                .with_constraint("data must be standard base64")
                .create()
        })?;
    let profile = service
        .set_avatar(&user_id, &req.content_type, bytes)
        .await
        .map_err(invalid)?;
    Ok(Json(profile_dto(&service, profile).await?))
}

async fn delete_my_avatar(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<UserProfileDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let profile = service.remove_avatar(&user_id).await.map_err(internal)?;
    Ok(Json(profile_dto(&service, profile).await?))
}

/// Serve a stored photo. Anonymous because an `<img>` sends no token; the
/// digest in the path is only learned from a profile read the caller was
/// allowed to make. The answer for a version is the same forever, so it is
/// cached as immutable.
async fn get_avatar(
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path((user_id, digest)): Path<(String, String)>,
) -> axum::response::Response {
    use axum::http::{HeaderValue, header};
    use axum::response::IntoResponse;
    let not_found = || (StatusCode::NOT_FOUND, "no such photo").into_response();
    let Some(service) = service else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "studio-user has no database",
        )
            .into_response();
    };
    match service.avatar(&user_id, &digest).await {
        Ok(Some(avatar)) => {
            let mut response = avatar.bytes.into_response();
            let headers = response.headers_mut();
            if let Ok(value) = HeaderValue::from_str(&avatar.content_type) {
                headers.insert(header::CONTENT_TYPE, value);
            }
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=31536000, immutable"),
            );
            headers.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            headers.insert(
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; sandbox"),
            );
            response
        }
        Ok(None) => not_found(),
        Err(error) => {
            tracing::warn!(user = %user_id, "studio-user: could not read a photo: {error:#}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "the photo could not be read",
            )
                .into_response()
        }
    }
}

// ── Guards & helpers ──────────────────────────────────────────────────────────

fn internal(error: anyhow::Error) -> CanonicalError {
    if let Some(unavailable) = error.downcast_ref::<crate::audit::AuditUnavailable>() {
        return audit_unavailable(unavailable);
    }
    CanonicalError::internal(format!("identity service failed: {error:#}")).create()
}

/// A gated change whose audit attempt was not kept (ADR-0092 D5): 503.
fn audit_unavailable(unavailable: &crate::audit::AuditUnavailable) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(unavailable.detail())
        .create()
}

/// Where a membership change narrows what the person reaches, so their
/// running sessions end (#1311): suspended, or a lower role than before.
fn narrows(before: Option<&str>, role: &str, status: &str) -> bool {
    let rank = |r: &str| match r {
        crate::access_config::ROLE_OWNER => 3,
        crate::access_config::ROLE_ADMIN => 2,
        _ => 1,
    };
    status != leaving::STATUS_ACTIVE || before.is_some_and(|b| rank(role) < rank(b))
}

/// A request the service rejected on its own terms — a malformed key, a missing
/// user, no connector to confirm against. A client error, not a fault, so it
/// must not read as a 500 the way `internal` would.
fn invalid(error: anyhow::Error) -> CanonicalError {
    if let Some(unavailable) = error.downcast_ref::<crate::audit::AuditUnavailable>() {
        return audit_unavailable(unavailable);
    }
    UserProfileError::invalid_argument()
        .with_constraint(error.to_string())
        .create()
}

fn configured(service: Option<Arc<IdentityService>>) -> ApiResult<Arc<IdentityService>> {
    service.ok_or_else(|| {
        CanonicalError::service_unavailable()
            .with_detail("studio-user has no database configured")
            .create()
    })
}

/// Is the caller a platform administrator?
///
/// One signal: **a membership of the platform root**. That is an answer about
/// the *person*, so it holds however they signed in.
///
/// The token's tenant used to be accepted as well. It was an answer about one
/// *login*, which made somebody an administrator through one sign-in method and
/// an ordinary member through another — the thing ADR-0018 §3 set out to end.
/// This is that migration's third step: the installation seeds its
/// administrators (`platform_admins`), the backfill wrote the rows for the
/// identities that already carried the `tenant_id` attribute, and with the
/// reading gone the attribute has no organizational purpose left — which is
/// what ADR-0016's follow-up was waiting for.
async fn is_platform_admin(ctx: &SecurityContext, service: &Arc<IdentityService>) -> bool {
    service
        .is_platform_admin(&ctx.subject_id().to_string())
        .await
        .unwrap_or(false)
}

async fn require_platform_admin(
    ctx: &SecurityContext,
    service: &Arc<IdentityService>,
) -> ApiResult<()> {
    if is_platform_admin(ctx, service).await {
        Ok(())
    } else {
        Err(UserProfileError::permission_denied()
            .with_reason("PLATFORM_ADMIN_REQUIRED")
            .create())
    }
}

/// An administrative act on an organization needs authority over it: its owner
/// has it, a platform administrator has it, and — for an organization on the
/// roles model — so does whoever holds `privilege` (ADR-0019 §2).
///
/// The platform arm is not a convenience. Assignment from the identity directory
/// is a platform act (ADR-0011 §4 — only a platform administrator appoints an
/// organization's first owner), so an owner-only gate makes the very first
/// membership of a fresh organization unwritable: there is nobody to write it.
///
/// The refusal still says `ORG_OWNER_REQUIRED`. Every organization is on the
/// `tenant` model, where ownership is the only arm that can fire, so the reason
/// is still true of every refusal this can currently produce — and ADR-0016
/// documents that code against these routes.
async fn require_org_authority(
    ctx: &SecurityContext,
    service: &Arc<IdentityService>,
    org_id: Uuid,
    privilege: &str,
) -> ApiResult<()> {
    if is_platform_admin(ctx, service).await || service.may_administer(ctx, org_id, privilege).await
    {
        Ok(())
    } else {
        Err(UserProfileError::permission_denied()
            .with_reason("ORG_OWNER_REQUIRED")
            .create())
    }
}

/// Turn a last-owner refusal into an answer the caller can act on.
///
/// `NotAMember` is a 404 — there is no membership at that address to end. The
/// other two are 400: the request is well-formed and the caller is allowed, but
/// the organization would be left without an owner, and the message says what
/// to do first.
fn refused(refusal: leaving::Refusal, user_id: &str, org_id: &str) -> CanonicalError {
    match refusal {
        leaving::Refusal::NotAMember => UserProfileError::not_found(refusal.message())
            .with_resource(format!("{user_id}@{org_id}"))
            .create(),
        _ => UserProfileError::invalid_argument()
            .with_constraint(refusal.message())
            .create(),
    }
}

/// The platform root's memberships are platform administration, and change
/// only through `/platform/administrators` (ADR-0018 Amendment 1): its rules
/// (the installation's administrators, the last one, the audit) would be
/// bypassed by the generic membership routes.
fn not_the_platform_root(org: Uuid) -> ApiResult<()> {
    if org != super::service::PLATFORM_ROOT_TENANT_ID {
        return Ok(());
    }
    Err(UserProfileError::failed_precondition()
        .with_precondition_violation(
            org.to_string(),
            "the platform root's members are its platform administrators; grant or revoke them \
             through /studio-user/v1/platform/administrators",
            "PLATFORM_ADMINS_MANAGED_SEPARATELY",
        )
        .create())
}

fn parse_org(org_id: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(org_id).map_err(|_| {
        UserProfileError::invalid_argument()
            .with_constraint("org_id must be a uuid")
            .create()
    })
}

/// Resolve the caller's canonical user id, provisioning on first sight.
///
/// Thin on purpose: the resolution itself belongs to the service, where every
/// other gear reaches it through `PersonResolver` (ADR-0025). Two copies of this
/// rule is how a human ends up keyed two different ways.
async fn caller_user_id(
    ctx: &SecurityContext,
    service: &Arc<IdentityService>,
) -> ApiResult<String> {
    service.resolve_caller(ctx).await.map_err(internal)
}

// ── Handlers ────────────────────────────────────────────────────────────────

async fn get_me(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<UserProfileDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    // A person first seen through a token has no name yet; the realm has one.
    service.refresh_from_realm(&user_id).await;
    let profile = service
        .get_profile(&user_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| internal(anyhow::anyhow!("profile missing right after provisioning")))?;
    Ok(Json(profile_dto(&service, profile).await?))
}

async fn update_me(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<UpdateProfileRequest>,
) -> ApiResult<JsonBody<UserProfileDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let patch = ProfilePatch {
        display_name: req.display_name,
        email: req.email,
        avatar_url: req.avatar_url,
        locale: req.locale,
    };
    let updated = service
        .update_profile(&user_id, patch)
        .await
        .map_err(internal)?;
    Ok(Json(profile_dto(&service, updated).await?))
}

/// One person's week of capacity.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CapacityRowDto {
    /// `github:<login>` (as the roadmap plan names people) or a Studio id.
    pub person: String,
    pub name: Option<String>,
    pub team: Option<String>,
    /// `set` (someone set it), `plan` (the plan's power × 40 h) or `none`.
    pub source: String,
    pub available_hours: f64,
    pub allocations: Vec<CapacityAllocationDto>,
    pub allocated_hours: f64,
    /// Negative when over-allocated.
    pub free_hours: f64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CapacityAllocationDto {
    pub project_id: String,
    pub hours: f64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CapacityListDto {
    pub items: Vec<CapacityRowDto>,
    pub total: u32,
    /// The week's Monday.
    pub week: String,
}

#[derive(Debug, serde::Deserialize)]
pub struct CapacityQuery {
    pub organization_id: String,
    /// Any day of the week; defaults to this week.
    pub week: Option<String>,
    pub project_id: Option<String>,
}

/// Set or clear one person's availability in a week.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AvailabilityRequest {
    pub organization_id: String,
    pub person: String,
    /// Any day of the week.
    pub week: String,
    /// `null` clears it: the plan's power speaks again.
    pub hours: Option<f64>,
}

/// Set or clear one person's hours on a project in a week.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AllocationRequest {
    pub organization_id: String,
    pub person: String,
    pub project_id: String,
    pub week: String,
    /// `null` or 0 clears it.
    pub hours: Option<f64>,
}

/// The caller's membership of `org`: refused unless active.
async fn org_membership(
    service: &IdentityService,
    me: &str,
    org: &str,
) -> ApiResult<super::service::MembershipView> {
    service
        .list_memberships(me)
        .await
        .map_err(internal)?
        .into_iter()
        .find(|m| m.org_id == org && m.status == "active")
        .ok_or_else(|| {
            UserProfileError::permission_denied()
                .with_reason("ORG_MEMBER_REQUIRED")
                .create()
        })
}

fn this_week() -> String {
    let today = time::OffsetDateTime::now_utc().date();
    let monday = today - time::Duration::days(i64::from(today.weekday().number_days_from_monday()));
    format!(
        "{:04}-{:02}-{:02}",
        monday.year(),
        u8::from(monday.month()),
        monday.day()
    )
}

async fn list_capacity(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Query(query): Query<CapacityQuery>,
) -> ApiResult<JsonBody<CapacityListDto>> {
    let service = configured(service)?;
    let me = caller_user_id(&ctx, &service).await?;
    let org = parse_org(query.organization_id.trim())?;
    org_membership(&service, &me, &org.to_string()).await?;
    let week = match query
        .week
        .as_deref()
        .map(str::trim)
        .filter(|w| !w.is_empty())
    {
        Some(w) => super::capacity::monday_of(w).map_err(|e| invalid(anyhow::anyhow!(e)))?,
        None => this_week(),
    };
    let items: Vec<CapacityRowDto> = service
        .capacity(
            &ctx,
            org,
            &week,
            query
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty()),
        )
        .await
        .map_err(internal)?
        .into_iter()
        .map(|r| CapacityRowDto {
            person: r.person,
            name: r.name,
            team: r.team,
            source: r.source.to_string(),
            available_hours: r.available_hours,
            allocations: r
                .allocations
                .into_iter()
                .map(|(project_id, hours)| CapacityAllocationDto { project_id, hours })
                .collect(),
            allocated_hours: r.allocated_hours,
            free_hours: r.free_hours,
        })
        .collect();
    Ok(Json(CapacityListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
        week,
    }))
}

/// An owner of the organization edits anyone's capacity; a member only their own.
fn may_edit(m: &super::service::MembershipView, me: &str, person: &str) -> ApiResult<()> {
    if m.role == crate::access_config::ROLE_OWNER || person == me {
        Ok(())
    } else {
        Err(UserProfileError::permission_denied()
            .with_reason("ORG_OWNER_REQUIRED")
            .create())
    }
}

async fn update_availability(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<AvailabilityRequest>,
) -> ApiResult<StatusCode> {
    let service = configured(service)?;
    let me = caller_user_id(&ctx, &service).await?;
    let org = parse_org(req.organization_id.trim())?;
    let m = org_membership(&service, &me, &org.to_string()).await?;
    let person = req.person.trim();
    if person.is_empty() || person.len() > 200 {
        return Err(invalid(anyhow::anyhow!("person is 1 to 200 characters")));
    }
    may_edit(&m, &me, person)?;
    let week = super::capacity::monday_of(&req.week).map_err(|e| invalid(anyhow::anyhow!(e)))?;
    let hours = match req.hours {
        Some(h) => Some(super::capacity::check_hours(h).map_err(|e| invalid(anyhow::anyhow!(e)))?),
        None => None,
    };
    service
        .set_availability(org, person, &week, hours, &me)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_allocation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<AllocationRequest>,
) -> ApiResult<StatusCode> {
    let service = configured(service)?;
    let me = caller_user_id(&ctx, &service).await?;
    let org = parse_org(req.organization_id.trim())?;
    let m = org_membership(&service, &me, &org.to_string()).await?;
    let person = req.person.trim();
    if person.is_empty() || person.len() > 200 {
        return Err(invalid(anyhow::anyhow!("person is 1 to 200 characters")));
    }
    may_edit(&m, &me, person)?;
    let project = Uuid::parse_str(req.project_id.trim())
        .map_err(|_| invalid(anyhow::anyhow!("project_id must be a UUID")))?;
    let week = super::capacity::monday_of(&req.week).map_err(|e| invalid(anyhow::anyhow!(e)))?;
    let hours = match req.hours.filter(|h| *h != 0.0) {
        Some(h) => Some(super::capacity::check_hours(h).map_err(|e| invalid(anyhow::anyhow!(e)))?),
        None => None,
    };
    service
        .set_allocation(org, person, project, &week, hours, &me)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// One mark on an inbox item.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InboxMarkDto {
    pub item_key: String,
    /// `done`, `snoozed`, or `open` when the mark was just cleared.
    pub state: String,
    /// When a snooze ends, RFC 3339.
    pub until: Option<String>,
    pub updated_at: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InboxMarkListDto {
    pub items: Vec<InboxMarkDto>,
    pub total: u32,
}

/// Mark one inbox item.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct InboxMarkRequest {
    /// What the portal calls the item, e.g. `review:<request id>`.
    pub item_key: String,
    /// `done`, `snoozed` (with `until`), or `open` to clear the mark.
    pub state: String,
    /// RFC 3339; required for `snoozed`.
    pub until: Option<String>,
}

fn inbox_mark_dto(m: super::service::InboxMark) -> InboxMarkDto {
    let fmt = |t: time::OffsetDateTime| {
        t.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    };
    InboxMarkDto {
        item_key: m.item_key,
        state: m.state,
        until: m.until.map(fmt),
        updated_at: fmt(m.updated_at),
    }
}

async fn list_my_inbox_marks(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<InboxMarkListDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let items: Vec<InboxMarkDto> = service
        .inbox_marks(&user_id)
        .await
        .map_err(internal)?
        .into_iter()
        .map(inbox_mark_dto)
        .collect();
    Ok(Json(InboxMarkListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }))
}

async fn upsert_my_inbox_mark(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<InboxMarkRequest>,
) -> ApiResult<JsonBody<InboxMarkDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let until = match req
        .until
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(u) => Some(
            time::OffsetDateTime::parse(u, &time::format_description::well_known::Rfc3339)
                .map_err(|_| invalid(anyhow::anyhow!("`until` must be RFC 3339")))?,
        ),
        None => None,
    };
    if let Err(why) = super::service::check_inbox_mark(
        &req.item_key,
        &req.state,
        until,
        time::OffsetDateTime::now_utc(),
    ) {
        return Err(invalid(anyhow::anyhow!("{why}")));
    }
    let mark = service
        .set_inbox_mark(&user_id, &req.item_key, &req.state, until)
        .await
        .map_err(internal)?;
    Ok(Json(inbox_mark_dto(mark)))
}

/// The kit an Inbox item comes from.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InboxKitDto {
    pub slug: String,
    /// The kit's name, for the person.
    pub name: String,
    /// The version installed.
    pub version: String,
}

/// One thing waiting on the caller.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InboxItemDto {
    /// What a mark on it is kept under (`PUT /me/inbox-marks`):
    /// `review:<id>`, or `pr:<id>@<updated_at>` for a pull request, which
    /// comes back after a mark once somebody moves it.
    pub key: String,
    /// Where it comes from: the id a kit's gear registers its source under
    /// (the Inbox port), the shell's own `failed-runs`, or a kit's source,
    /// `kit:<slug>/<source id>` (ADR-0068 §6); a client renders one it does
    /// not know by `title`.
    pub source: String,
    /// The kit an item comes from: the kit that lists a registered source
    /// (ADR-0070 §7), the kit of a kit's source; null for the shell's own
    /// (`failed-runs`), and for a registered source when the installed kits
    /// could not be read. Without its kit installed
    /// for the organization a source has no items.
    pub kit: Option<InboxKitDto>,
    pub workspace_id: String,
    pub workspace_name: String,
    pub title: String,
    pub url: Option<String>,
    /// When it is due, RFC 3339.
    pub due_at: Option<String>,
    pub overdue: bool,
    /// The source's own record, as its route answers it: a review request,
    /// an open pull request.
    pub record: serde_json::Value,
    /// Which screen and tool answer it, as its kit's source declares
    /// (`{route?, mcp_tool?}`, `GET /studio-kits/v1/inbox-sources`); null for
    /// the shell's own sources and a source naming none, whose item opens
    /// the kit's workspace.
    pub destination: Option<serde_json::Value>,
}

/// The caller's Inbox, one view of it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InboxDto {
    pub items: Vec<InboxItemDto>,
    pub total: u32,
    /// How many items the other view holds: hidden ones on `open`, open ones
    /// on `hidden`.
    pub other: u32,
    /// The sources that could not be read, each with why: what they hold
    /// is not known, never nothing.
    pub unread: Vec<String>,
    /// Whether pull requests' accounts were matched to the organization's
    /// members. False: an empty list may mean the caller's account is not
    /// known, not that nothing waits.
    pub members_known: bool,
    /// How many workspaces of the organization were read.
    pub workspaces: u32,
}

#[derive(Debug, serde::Deserialize)]
pub struct InboxQuery {
    /// `open` (default) or `hidden` (done, or snoozed until later).
    #[serde(default)]
    pub view: Option<String>,
    /// The organization whose workspaces and kits are read; the caller's
    /// home when absent. Each source checks the caller reaches it.
    #[serde(default)]
    pub organization_id: Option<uuid::Uuid>,
    #[serde(flatten)]
    pub page: crate::pagination::PageQuery,
}

/// `?view=`: `false` for `open` (the default), `true` for `hidden`.
fn hidden_view(view: Option<&str>) -> ApiResult<bool> {
    match view.map(str::trim) {
        None | Some("" | "open") => Ok(false),
        Some("hidden") => Ok(true),
        Some(_) => Err(invalid(anyhow::anyhow!("`view` must be open or hidden"))),
    }
}

/// The caller's Inbox split into what waits and what their marks hide, and
/// the read it came from.
///
/// The facts (every source of every workspace) are kept 30 s per (person,
/// organization) and computed once for callers that ask together
/// ([`super::service::InboxReads`]): the badge, the Inbox and the Overview
/// used to read every source each, on every page and every two minutes. A
/// review request published since moves the epoch and the facts are read
/// again. The marks are NOT kept: they are read and applied on every call, so
/// a mark the person just made shows at once, from the kept facts.
async fn my_inbox(
    ctx: &SecurityContext,
    service: &Arc<IdentityService>,
    headers: &axum::http::HeaderMap,
    organization_id: Option<uuid::Uuid>,
) -> ApiResult<(
    Arc<super::inbox::Read>,
    Vec<super::inbox::Item>,
    Vec<super::inbox::Item>,
)> {
    let user_id = caller_user_id(ctx, service).await?;
    let api = crate::mcp::api_as(headers.get(axum::http::header::AUTHORIZATION).cloned())
        .ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail(
                    "studio-mcp is not running here, so the Inbox's sources cannot be read",
                )
                .create()
        })?;
    // `"$me"` in a kit's source is the caller as the domain model knows
    // them: their subject (what `phase_owner` and other kit fields record).
    let me = ctx.subject_id().to_string();
    let org = organization_id.map(|o| o.to_string());
    // Whether the caller reaches the organization is asked on every call,
    // kept facts or not: a person who left is not served what they saw.
    let am = service.account_management();
    let access = crate::studio_session::sdk::TenantMembership::new(Arc::clone(&am));
    let in_org = crate::org_scope::resolve(&access, ctx, organization_id).await;
    // The organization's workspaces, from the tenant tree alone: the Inbox
    // used to ask `GET /rollups` for them and threw every count away, which
    // made it 10 s at the median on Dev (#1077).
    let (api, me, org, am, in_org) = (&api, &me, &org, &am, &in_org);
    let read_facts = move || async move {
        let workspaces = async move {
            let in_org = in_org.as_ref().map_err(ToString::to_string)?;
            crate::organizations::sdk::portfolio_workspaces(am.as_ref(), in_org)
                .await
                .map(|spaces| {
                    spaces
                        .into_iter()
                        .map(|(id, name)| (id.to_string(), name))
                        .collect()
                })
                .map_err(|e| format!("{e:#}"))
        };
        Arc::new(super::inbox::read(api, me, org.as_deref(), workspaces).await)
    };
    let facts = async {
        match in_org.as_ref() {
            // Refused: read (and name why) without keeping anything.
            Err(_) => read_facts().await,
            Ok(in_org) => {
                let key = (user_id.clone(), in_org.subject_tenant_id());
                service.inbox_reads().get(key, read_facts).await
            }
        }
    };
    let (read, marks) = tokio::join!(facts, service.inbox_marks(&user_id));
    let marks: Vec<super::inbox::Mark> = marks
        .map_err(internal)?
        .into_iter()
        .map(|m| super::inbox::Mark {
            item_key: m.item_key,
            state: m.state,
            until: m.until,
        })
        .collect();
    let (open, hidden) =
        super::inbox::inbox(read.items.clone(), &marks, time::OffsetDateTime::now_utc());
    Ok((read, open, hidden))
}

async fn get_my_inbox(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(query): axum::extract::Query<InboxQuery>,
) -> ApiResult<JsonBody<InboxDto>> {
    let service = configured(service)?;
    let hidden_view = hidden_view(query.view.as_deref())?;
    let (read, open, hidden) = my_inbox(&ctx, &service, &headers, query.organization_id).await?;
    let (shown, other) = if hidden_view {
        (hidden, open.len())
    } else {
        (open, hidden.len())
    };
    let rows: Vec<InboxItemDto> = shown
        .into_iter()
        .map(|i| InboxItemDto {
            key: i.key,
            source: i.source,
            kit: i.kit.map(|k| InboxKitDto {
                slug: k.slug,
                name: k.name,
                version: k.version,
            }),
            workspace_id: i.workspace_id,
            workspace_name: i.workspace_name,
            title: i.title,
            url: i.url,
            due_at: i.due_at,
            overdue: i.overdue,
            record: i.record,
            destination: i.destination,
        })
        .collect();
    let (items, total) = crate::pagination::page_of(rows, query.page);
    Ok(Json(InboxDto {
        items,
        total,
        other: u32::try_from(other).unwrap_or(u32::MAX),
        unread: read.unread.clone(),
        members_known: read.members_known,
        workspaces: u32::try_from(read.workspaces).unwrap_or(u32::MAX),
    }))
}

/// How many items wait on the caller, without the items: the header badge.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InboxCountDto {
    /// How many items the view holds: what `GET /me/inbox` reports as
    /// `total` for the same view.
    pub total: u32,
    /// How many items the other view holds.
    pub other: u32,
    /// The sources that could not be read, each with why.
    pub unread: Vec<String>,
    /// Whether pull requests' accounts were matched to the organization's
    /// members.
    pub members_known: bool,
    /// How many workspaces of the organization were read.
    pub workspaces: u32,
}

#[derive(Debug, serde::Deserialize)]
pub struct InboxCountQuery {
    #[serde(default)]
    pub view: Option<String>,
    #[serde(default)]
    pub organization_id: Option<uuid::Uuid>,
}

async fn get_my_inbox_count(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(query): axum::extract::Query<InboxCountQuery>,
) -> ApiResult<JsonBody<InboxCountDto>> {
    let service = configured(service)?;
    let hidden_view = hidden_view(query.view.as_deref())?;
    let (read, open, hidden) = my_inbox(&ctx, &service, &headers, query.organization_id).await?;
    let (shown, other) = if hidden_view {
        (hidden.len(), open.len())
    } else {
        (open.len(), hidden.len())
    };
    Ok(Json(InboxCountDto {
        total: u32::try_from(shown).unwrap_or(u32::MAX),
        other: u32::try_from(other).unwrap_or(u32::MAX),
        unread: read.unread.clone(),
        members_known: read.members_known,
        workspaces: u32::try_from(read.workspaces).unwrap_or(u32::MAX),
    }))
}

async fn get_my_ui_preferences(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<UiPreferencesDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let preferences = service.ui_preferences(&user_id).await.map_err(internal)?;
    Ok(Json(UiPreferencesDto { preferences }))
}

async fn update_my_ui_preferences(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<UpdateUiPreferencesRequest>,
) -> ApiResult<JsonBody<UiPreferencesDto>> {
    let service = configured(service)?;
    // Refused before the caller is resolved would be tidier, but resolving is
    // what provisions a first-time user — and a person whose very first act is
    // to change a view should not have to sign in twice for it to stick.
    let user_id = caller_user_id(&ctx, &service).await?;
    if let Err(why) = check_ui_preferences(&req.preferences) {
        return Err(invalid(anyhow::anyhow!("{why}")));
    }
    let preferences = service
        .set_ui_preferences(&user_id, req.preferences)
        .await
        .map_err(internal)?;
    Ok(Json(UiPreferencesDto { preferences }))
}

async fn get_my_logins(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<LoginListDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let items = service
        .list_logins(&user_id)
        .await
        .map_err(internal)?
        .into_iter()
        .map(login_to_dto)
        .collect();
    Ok(Json(LoginListDto { items }))
}

async fn get_my_memberships(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<MembershipListDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let held = service.list_memberships(&user_id).await.map_err(internal)?;
    // Named together: one read per organization, and a person belongs to few.
    let mut reads = Vec::with_capacity(held.len());
    for m in &held {
        reads.push(service.organization_name(&m.org_id));
    }
    let names = futures_util::future::join_all(reads).await;
    // Asked the way the administration screens' guards ask it, per
    // organization; a suspended membership grants nothing while it stands.
    let mut abilities = Vec::with_capacity(held.len());
    for m in &held {
        let org = Uuid::parse_str(&m.org_id)
            .ok()
            .filter(|_| m.status == "active");
        let service = service.clone();
        let ctx = ctx.clone();
        abilities.push(async move {
            match org {
                Some(org) => service.may_administer_organization(&ctx, org).await,
                None => false,
            }
        });
    }
    let abilities = futures_util::future::join_all(abilities).await;
    let items = held
        .into_iter()
        .zip(names)
        .zip(abilities)
        .map(|((m, name), may_administer)| OrgMembershipDto {
            org_name: name,
            may_administer: Some(may_administer),
            ..membership_to_dto(m)
        })
        .collect();
    Ok(Json(MembershipListDto { items }))
}

/// Make one of the caller's organizations their home: the tenant their next
/// token is scoped to (ADR-0011 §2, by moving the home tenant). 404 for an
/// organization they hold no active membership in, whether or not it exists.
async fn switch_my_home_organization(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<SwitchHomeOrganizationRequest>,
) -> ApiResult<JsonBody<HomeOrganizationDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let org_id = req.org_id.trim().to_owned();
    let role = service
        .switch_home(&ctx.subject_id().to_string(), &user_id, &org_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            UserProfileError::not_found("not a member of this organization")
                .with_resource(org_id.clone())
                .create()
        })?;
    Ok(Json(HomeOrganizationDto { org_id, role }))
}

async fn get_user(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path(user_id): Path<String>,
) -> ApiResult<JsonBody<UserProfileDto>> {
    let service = configured(service)?;
    require_platform_admin(&ctx, &service).await?;
    let profile = service
        .get_profile(&user_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            UserProfileError::not_found("no such user")
                .with_resource(user_id.clone())
                .create()
        })?;
    Ok(Json(profile_dto(&service, profile).await?))
}

async fn get_user_memberships(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path(user_id): Path<String>,
) -> ApiResult<JsonBody<MembershipListDto>> {
    let service = configured(service)?;
    require_platform_admin(&ctx, &service).await?;
    let items = service
        .list_memberships(&user_id)
        .await
        .map_err(internal)?
        .into_iter()
        .map(membership_to_dto)
        .collect();
    Ok(Json(MembershipListDto { items }))
}

async fn list_organization_members(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path(org_id): Path<String>,
    Query(query): Query<MembersQuery>,
) -> ApiResult<JsonBody<OrganizationMemberListDto>> {
    let page = query.page;
    let with_aliases = query
        .include
        .as_deref()
        .is_some_and(|i| i.split(',').any(|p| p.trim() == "aliases"));
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    require_org_authority(&ctx, &service, org, "people.view").await?;
    let org_key = org.to_string();
    let mut rows = service
        .members_with_profiles(&org_key)
        .await
        .map_err(internal)?;
    // Name the people the realm can name before answering, a few at a time.
    // Each person is asked once per process, so a later listing pays nothing.
    let unnamed: Vec<String> = rows
        .iter()
        .filter(|(_, p)| {
            p.as_ref()
                .is_none_or(|p| p.display_name.is_none() || p.email.is_none())
        })
        .map(|(m, _)| m.user_id.clone())
        .collect();
    if !unnamed.is_empty() {
        use futures_util::StreamExt as _;
        futures_util::stream::iter(unnamed)
            .for_each_concurrent(REALM_READ_WINDOW, |user_id| {
                let service = service.clone();
                async move { service.refresh_from_realm(&user_id).await }
            })
            .await;
        rows = service
            .members_with_profiles(&org_key)
            .await
            .map_err(internal)?;
    }
    let directory = service.directory_of(&org_key).await.map_err(internal)?;
    let people: Vec<(String, Option<String>)> = rows
        .iter()
        .map(|(m, p)| (m.user_id.clone(), p.as_ref().and_then(|p| p.email.clone())))
        .collect();
    let mut emails_of = service.emails_of_people(&people).await.map_err(internal)?;
    let mut aliases_of = if with_aliases {
        let ids: Vec<String> = people.iter().map(|(id, _)| id.clone()).collect();
        Some(service.aliases_of_people(&ids).await.map_err(internal)?)
    } else {
        None
    };
    let mut items = Vec::with_capacity(rows.len());
    for (m, profile) in rows {
        let emails = emails_of.remove(&m.user_id).unwrap_or_default();
        let aliases = aliases_of.as_mut().map(|of| {
            of.remove(&m.user_id)
                .unwrap_or_default()
                .into_iter()
                .map(alias_dto)
                .collect()
        });
        let described = directory.get(&m.user_id).cloned().unwrap_or_default();
        items.push(OrganizationMemberDto {
            display_name: profile.as_ref().and_then(|p| p.display_name.clone()),
            email: profile.as_ref().and_then(|p| p.email.clone()),
            emails: emails.into_iter().map(email_dto).collect(),
            avatar_url: profile.as_ref().and_then(|p| p.avatar_url.clone()),
            last_seen_at_epoch_ms: profile.as_ref().and_then(|p| p.last_seen_at_epoch_ms),
            directory: directory_dto(described),
            user_id: m.user_id,
            role: m.role,
            status: m.status,
            source: m.source,
            created_at_epoch_ms: m.created_at_epoch_ms,
            updated_at_epoch_ms: m.updated_at_epoch_ms,
            aliases,
        });
    }
    let (items, total) = crate::pagination::page_of(items, page);
    Ok(Json(OrganizationMemberListDto { items, total }))
}

async fn get_member_identities(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path((org_id, user_id)): Path<(String, String)>,
) -> ApiResult<JsonBody<MemberIdentitiesDto>> {
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    require_org_authority(&ctx, &service, org, "people.view").await?;
    let (logins, aliases) = service
        .member_identities(&org.to_string(), &user_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            UserProfileError::not_found("not a member of this organization")
                .with_resource(format!("{user_id}@{org}"))
                .create()
        })?;
    Ok(Json(MemberIdentitiesDto {
        user_id,
        logins: logins.into_iter().map(login_to_dto).collect(),
        aliases: aliases.into_iter().map(alias_dto).collect(),
    }))
}

async fn put_membership(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path((user_id, org_id)): Path<(String, String)>,
    Json(req): Json<PutMembershipRequest>,
) -> ApiResult<JsonBody<OrgMembershipDto>> {
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    not_the_platform_root(org)?;
    require_org_authority(&ctx, &service, org, "people.manage").await?;
    if !MEMBERSHIP_ROLES.contains(&req.role.as_str()) {
        return Err(UserProfileError::invalid_argument()
            .with_constraint(format!(
                "role must be one of {}",
                MEMBERSHIP_ROLES.join(", ")
            ))
            .create());
    }
    let status = req.status.as_deref().unwrap_or(leaving::STATUS_ACTIVE);
    if !leaving::STATUSES.contains(&status) {
        return Err(UserProfileError::invalid_argument()
            .with_constraint(format!(
                "status must be one of {}",
                leaving::STATUSES.join(", ")
            ))
            .create());
    }
    // Checked before anything is written, so a bad description cannot
    // leave the role changed and the request refused.
    let directory = match req.directory {
        Some(d) => Some(
            service
                .checked_directory(
                    &org.to_string(),
                    &user_id,
                    DirectoryProfile {
                        affiliation: d.affiliation,
                        department: d.department,
                        title: d.title,
                        reports_to: d.reports_to,
                    },
                )
                .await
                .map_err(invalid)?,
        ),
        None => None,
    };
    let after = leaving::Standing {
        role: req.role.clone(),
        status: status.to_owned(),
    };
    let source = req.source.unwrap_or_else(|| "manual".to_string());
    let before = service
        .members_of(&org_id)
        .await
        .map_err(internal)?
        .into_iter()
        .find(|m| m.user_id == user_id)
        .map(|m| (m.role, m.status));
    let attempt = service
        .attempt(
            &ctx,
            org,
            super::people_access::MEMBERSHIP_SET,
            &user_id,
            serde_json::json!({ "role": after.role, "status": after.status }),
        )
        .await
        .map_err(internal)?;
    // A role change or a suspension can remove the last owner who can act just
    // as surely as a removal can, so both go through the one gate.
    let made = service
        .set_membership_standing(&user_id, &org_id, &after, &source)
        .await;
    let ended = match &made {
        Ok(Ok(m))
            if narrows(
                before
                    .as_ref()
                    .filter(|(_, status)| status == leaving::STATUS_ACTIVE)
                    .map(|(role, _)| role.as_str()),
                &m.role,
                &m.status,
            ) =>
        {
            service.end_sessions_or_log(&ctx, &m.user_id, org).await
        }
        _ => crate::studio_session::sdk::SessionsEnded::default(),
    };
    super::people_access::close_refusable(
        attempt,
        &made,
        |why| why.message().to_owned(),
        |m| {
            let mut detail = super::people_access::ended_detail(ended);
            detail["role"] = serde_json::json!(m.role);
            detail["status"] = serde_json::json!(m.status);
            detail
        },
    )
    .await;
    match made.map_err(internal)? {
        Ok(membership) => {
            // The grant follows the row: an active owner administers, anyone
            // else — demoted, suspended — does not.
            let owner = membership.role == crate::access_config::ROLE_OWNER
                && membership.status == leaving::STATUS_ACTIVE;
            service
                .sync_owner_grant(&ctx, &membership.user_id, org, owner)
                .await
                .map_err(internal)?;
            if let Some(directory) = directory {
                service
                    .set_member_directory(&org.to_string(), &membership.user_id, directory)
                    .await
                    .map_err(internal)?;
            }
            Ok(Json(membership_to_dto(membership)))
        }
        Err(refusal) => Err(refused(refusal, &user_id, &org_id)),
    }
}

async fn delete_membership(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path((user_id, org_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    not_the_platform_root(org)?;
    require_org_authority(&ctx, &service, org, "people.manage").await?;
    // Removed by an owner or walking out on their own, the departure is the
    // same one: the same invariant holds it back, and the same credentials go
    // with it.
    leave(&ctx, &service, &user_id, org).await
}

async fn leave_my_organization(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path(org_id): Path<String>,
) -> ApiResult<StatusCode> {
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    not_the_platform_root(org)?;
    // No authority gate: leaving is nobody's permission to give. The last-owner
    // rule is the only thing that can hold it back.
    let user_id = caller_user_id(&ctx, &service).await?;
    leave(&ctx, &service, &user_id, org).await
}

async fn leave(
    ctx: &SecurityContext,
    service: &Arc<IdentityService>,
    user_id: &str,
    org: Uuid,
) -> ApiResult<StatusCode> {
    let attempt = service
        .attempt(
            ctx,
            org,
            super::people_access::MEMBERSHIP_ENDED,
            user_id,
            serde_json::json!({}),
        )
        .await
        .map_err(internal)?;
    let made = service.leave_organization(ctx, user_id, org).await;
    // Gone from the room, gone from its sessions (#1311): a session keeps
    // its gate token whatever the membership says.
    let ended = match &made {
        Ok(Ok(_)) => service.end_sessions_or_log(ctx, user_id, org).await,
        _ => crate::studio_session::sdk::SessionsEnded::default(),
    };
    super::people_access::close_refusable(
        attempt,
        &made,
        |why| why.message().to_owned(),
        |_| super::people_access::ended_detail(ended),
    )
    .await;
    match made.map_err(internal)? {
        Ok(connections_removed) => {
            // Gone from the room, gone from its administration: an owner grant
            // left behind would let somebody who is not a member any more
            // still administer the organization.
            service
                .sync_owner_grant(ctx, user_id, org, false)
                .await
                .map_err(internal)?;
            // How many credentials went with the membership is logged, not
            // answered: a DELETE is 204.
            tracing::info!(
                user = %user_id,
                organization = %org,
                connections_removed,
                "studio-user: membership ended"
            );
            Ok(StatusCode::NO_CONTENT)
        }
        Err(refusal) => Err(refused(refusal, user_id, &org.to_string())),
    }
}

fn parse_confidence(raw: Option<&str>) -> ApiResult<Confidence> {
    let raw = raw.unwrap_or("suggested");
    Confidence::parse(raw).ok_or_else(|| {
        UserProfileError::invalid_argument()
            .with_constraint("confidence must be suggested, claimed or confirmed")
            .create()
    })
}

fn alias_dto(record: super::service::AliasRecord) -> AliasDto {
    let confidence = Confidence::parse(&record.confidence);
    AliasDto {
        kind: record.kind,
        external_id: record.external_id,
        attributes: confidence.is_some_and(Confidence::attributes),
        confidence: record.confidence,
        added_at_epoch_ms: record.added_at_epoch_ms,
    }
}

/// Render an outcome plus the caller's resulting identities, so the UI needs one
/// round trip rather than a write followed by a list.
async fn alias_write_dto(
    service: &Arc<IdentityService>,
    user_id: &str,
    outcome: AliasOutcome,
) -> ApiResult<AliasWriteDto> {
    let aliases = service.list_aliases(user_id).await.map_err(internal)?;
    let (name, reason) = match outcome {
        AliasOutcome::Written => ("written", None),
        AliasOutcome::WrittenOverAProof => ("written_over_a_proof", None),
        AliasOutcome::AlreadyHeld => ("already_held", None),
        AliasOutcome::Refused(reason) => ("refused", Some(reason.to_owned())),
    };
    Ok(AliasWriteDto {
        outcome: name.to_owned(),
        reason,
        aliases: aliases.into_iter().map(alias_dto).collect(),
    })
}

fn confirm_report_dto(report: ConfirmReport) -> ConfirmReportDto {
    ConfirmReportDto {
        confirmed: report
            .confirmed
            .into_iter()
            .map(|(kind, external_id)| AliasPairDto { kind, external_id })
            .collect(),
        already_confirmed: report.already_confirmed as i64,
        skipped_shared: report.skipped_shared as i64,
        skipped_other_owner: report.skipped_other_owner as i64,
        skipped_unknown_owner: report.skipped_unknown_owner as i64,
        skipped_no_handle: report.skipped_no_handle as i64,
        refused: report.refused,
    }
}

async fn add_alias(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path(user_id): Path<String>,
    Json(req): Json<AddAliasRequest>,
) -> ApiResult<JsonBody<AliasWriteDto>> {
    let service = configured(service)?;
    require_platform_admin(&ctx, &service).await?;
    let confidence = parse_confidence(req.confidence.as_deref())?;
    // Through the same gate as the self-service path: an admin writing on
    // somebody's behalf must not be able to silently take an identity another
    // person has proven either.
    let outcome = service
        .attribute_alias(&user_id, &req.kind, &req.external_id, confidence)
        .await
        .map_err(invalid)?;
    Ok(Json(alias_write_dto(&service, &user_id, outcome).await?))
}

// ── self-service (ADR-0012): the person attributes their own identities ─────

async fn list_my_aliases(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<AliasListDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let aliases = service.list_aliases(&user_id).await.map_err(internal)?;
    Ok(Json(AliasListDto {
        aliases: aliases.into_iter().map(alias_dto).collect(),
    }))
}

async fn claim_my_alias(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<AliasRefRequest>,
) -> ApiResult<JsonBody<AliasWriteDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let outcome = service
        .claim_alias(&user_id, &req.kind, &req.external_id)
        .await
        .map_err(invalid)?;
    Ok(Json(alias_write_dto(&service, &user_id, outcome).await?))
}

async fn revoke_my_alias(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<AliasRefRequest>,
) -> ApiResult<JsonBody<AliasWriteDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let outcome = service
        .revoke_alias(&user_id, &req.kind, &req.external_id)
        .await
        .map_err(invalid)?;
    Ok(Json(alias_write_dto(&service, &user_id, outcome).await?))
}

async fn confirm_my_aliases(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<ConfirmReportDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    // The caller's own tenant: the connection catalogue is tenant-scoped, and
    // the credentials that prove an identity are the ones they can read.
    let tenant = ctx.subject_tenant_id();
    let report = service
        .confirm_aliases(&ctx, &user_id, tenant)
        .await
        .map_err(invalid)?;
    Ok(Json(confirm_report_dto(report)))
}

fn invitation_dto(r: super::service::InvitationRecord) -> InvitationDto {
    InvitationDto {
        id: r.id,
        org_id: r.org_id,
        email: r.email,
        role: r.role,
        expires_at_epoch_ms: r.expires_at_epoch_ms,
        accepted_at_epoch_ms: r.accepted_at_epoch_ms,
    }
}

async fn invite_to_organization(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path(org_id): Path<String>,
    Json(req): Json<InviteRequest>,
) -> ApiResult<JsonBody<InvitationCreatedDto>> {
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    require_org_authority(&ctx, &service, org, "people.invite").await?;
    // An owner by invitation is a platform administrator's to name
    // (ADR-0011 §4, #1311); the role check says so to anybody else.
    let names_owner = is_platform_admin(&ctx, &service).await;
    let inviter = caller_user_id(&ctx, &service).await?;
    let (record, token) = service
        .invite_audited(&ctx, org, &inviter, &req.email, &req.role, names_owner)
        .await
        .map_err(invalid)?;
    Ok(Json(InvitationCreatedDto {
        invitation: invitation_dto(record),
        token,
    }))
}

async fn list_organization_invitations(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path(org_id): Path<String>,
) -> ApiResult<JsonBody<InvitationListDto>> {
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    require_org_authority(&ctx, &service, org, "people.view").await?;
    let items = service
        .invitations_of(org)
        .await
        .map_err(internal)?
        .into_iter()
        .map(invitation_dto)
        .collect();
    Ok(Json(InvitationListDto { items }))
}

/// `?organization_id=` of the access view.
#[derive(Debug, serde::Deserialize)]
pub struct OrganizationAccessQuery {
    #[serde(default)]
    pub organization_id: Option<String>,
}

async fn organization_access(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Query(query): Query<OrganizationAccessQuery>,
) -> ApiResult<JsonBody<OrganizationAccessDto>> {
    let service = configured(service)?;
    let org = parse_org(query.organization_id.as_deref().unwrap_or_default())?;
    require_org_authority(&ctx, &service, org, "people.view").await?;
    let view = service.access_view(&ctx, org).await.map_err(internal)?;
    let mut people = Vec::with_capacity(view.people.len());
    for person in view.people {
        let display_name = service
            .get_profile(&person.user_id)
            .await
            .map_err(internal)?
            .and_then(|p| p.display_name);
        people.push(PersonAccessDto {
            display_name,
            projects: person
                .projects
                .into_iter()
                .map(|r| ProjectReachDto {
                    project_id: r.project_id.to_string(),
                    role: r.role,
                    via: r.via.to_owned(),
                    session_open: r.session_open,
                })
                .collect(),
            user_id: person.user_id,
            role: person.role,
            status: person.status,
        });
    }
    Ok(Json(OrganizationAccessDto {
        organization_id: org.to_string(),
        model: view.model.to_owned(),
        projects: view
            .projects
            .into_iter()
            .map(|p| AccessProjectDto {
                project_id: p.id.to_string(),
                name: p.name,
                workspace_id: p.workspace_id.to_string(),
                workspace_name: p.workspace_name,
            })
            .collect(),
        people,
        invitations: view.invitations.into_iter().map(invitation_dto).collect(),
    }))
}

async fn revoke_invitation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Path((org_id, invitation_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let service = configured(service)?;
    let org = parse_org(&org_id)?;
    require_org_authority(&ctx, &service, org, "people.invite").await?;
    let attempt = service
        .attempt(
            &ctx,
            org,
            super::people_access::INVITATION_WITHDRAWN,
            &invitation_id,
            serde_json::json!({ "invitation_id": invitation_id }),
        )
        .await
        .map_err(internal)?;
    let made = service.revoke_invitation(org, &invitation_id).await;
    super::people_access::close(
        attempt,
        &made,
        |_| serde_json::json!({ "invitation_id": invitation_id }),
    )
    .await;
    if made.map_err(internal)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(
            UserProfileError::not_found("no such invitation in this organization")
                .with_resource(invitation_id)
                .create(),
        )
    }
}

async fn my_invitations(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<InvitationListDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let emails = service.verified_emails(&user_id).await.map_err(internal)?;
    let items = service
        .invitations_waiting_for(&emails)
        .await
        .map_err(internal)?
        .into_iter()
        .map(invitation_dto)
        .collect();
    Ok(Json(InvitationListDto { items }))
}

async fn accept_invitation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<AcceptInvitationRequest>,
) -> ApiResult<JsonBody<OrgMembershipDto>> {
    let service = configured(service)?;
    let user_id = caller_user_id(&ctx, &service).await?;
    let emails = service.verified_emails(&user_id).await.map_err(internal)?;
    let offered = match (req.token.as_deref(), req.invitation_id.as_deref()) {
        (Some(token), None) => Offered::Token(token),
        (None, Some(id)) => Offered::Id(id),
        _ => {
            return Err(UserProfileError::invalid_argument()
                .with_constraint("send exactly one of token or invitation_id")
                .create());
        }
    };
    match service
        .accept_invitation_audited(&ctx, &user_id, &offered, &emails)
        .await
        .map_err(internal)?
    {
        Ok(membership) => {
            // The first owner's invitation (#1311): the owner grant follows
            // the membership, as it does wherever an owner is recorded.
            if membership.role == crate::access_config::ROLE_OWNER
                && let Ok(org) = Uuid::parse_str(&membership.org_id)
            {
                service
                    .sync_owner_grant(&ctx, &membership.user_id, org, true)
                    .await
                    .map_err(internal)?;
            }
            Ok(Json(membership_to_dto(membership)))
        }
        // Every refusal is the caller's to act on and none of them reveals
        // anything about an invitation they do not hold.
        Err(refusal) => Err(UserProfileError::invalid_argument()
            .with_constraint(refusal.message())
            .create()),
    }
}

async fn merge_users(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<MergeRequest>,
) -> ApiResult<JsonBody<MergeResultDto>> {
    let service = configured(service)?;
    require_platform_admin(&ctx, &service).await?;
    let result = service
        .merge_with_grants(&ctx, &req.from_user_id, &req.into_user_id)
        .await
        .map_err(internal)?;
    Ok(Json(MergeResultDto {
        logins_moved: result.logins_moved as u32,
        aliases_moved: result.aliases_moved as u32,
        memberships_moved: result.memberships_moved as u32,
        grants_moved: result.grants_moved as u32,
    }))
}

async fn rekey_grants(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
) -> ApiResult<JsonBody<RekeyReportDto>> {
    let service = configured(service)?;
    require_platform_admin(&ctx, &service).await?;
    let report = service.rekey_all_grants(&ctx).await.map_err(internal)?;
    Ok(Json(RekeyReportDto {
        organizations: report.organizations as u32,
        rewritten: report.rewritten as u32,
        failed: report.failed as u32,
    }))
}

async fn resolve_identity(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    Json(req): Json<ResolveRequest>,
) -> ApiResult<JsonBody<ResolveResultDto>> {
    let service = configured(service)?;
    require_platform_admin(&ctx, &service).await?;
    let user_id = service
        .resolve_or_provision(
            &req.provider,
            &req.subject,
            req.display_name.as_deref(),
            req.email.as_deref(),
            true,
        )
        .await
        .map_err(internal)?;
    Ok(Json(ResolveResultDto { user_id }))
}

// ── Routes ──────────────────────────────────────────────────────────────────

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Option<Arc<IdentityService>>,
) -> Router {
    let router = OperationBuilder::get("/studio-user/v1/me")
        .operation_id("studio_user.get_me")
        .summary("Resolve the caller to their canonical Studio user and profile")
        .description(
            "Resolves the caller's token subject to their canonical Studio user \
             and returns the profile, provisioning the user on first sight: an \
             authenticated subject nobody has seen before is a new person, not an \
             error.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_me)
        .json_response_with_schema::<UserProfileDto>(
            openapi,
            StatusCode::OK,
            "The caller's profile",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::post("/studio-user/v1/me")
        .operation_id("studio_user.update_me")
        .summary("Update the caller's own profile")
        .description(
            "Updates the caller's own profile. Roles are not here — a role is \
             held in an organization and lives on the membership.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<UpdateProfileRequest>(openapi, "Profile fields to change")
        .handler(update_me)
        .json_response_with_schema::<UserProfileDto>(openapi, StatusCode::OK, "The updated profile")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/capacity")
        .operation_id("studio_user.list_capacity")
        .summary("An organization's capacity for one week: availability and allocation per person")
        .description(
            "Each person's available hours in the week and their hours per project, with what \
             is left (`free_hours`, negative when over-allocated). Availability someone set \
             wins (`source: set`); otherwise the roadmap plan's power × 40 h \
             (`source: plan`), as the reports gear mirrors the plan into the Studio domain model. \
             `week` is any day of it (this week by default); `project_id` keeps the people \
             allocated to that project. For members of the organization (issue #785).",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("organization_id", true, "The organization")
        .query_param("week", false, "Any day of the week, YYYY-MM-DD")
        .query_param(
            "project_id",
            false,
            "Only the people allocated to this project",
        )
        .handler(list_capacity)
        .json_response_with_schema::<CapacityListDto>(openapi, StatusCode::OK, "The week")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::put("/studio-user/v1/capacity/availability")
        .operation_id("studio_user.update_capacity_availability")
        .summary("Set or clear one person's available hours in a week")
        .description(
            "0 to 80 hours; `null` clears it, and the plan's power speaks again. An owner of \
             the organization sets anyone's; a member only their own (person = their id).",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<AvailabilityRequest>(openapi, "The person, week and hours")
        .handler(update_availability)
        .no_content_response(StatusCode::NO_CONTENT, "Set")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::put("/studio-user/v1/capacity/allocations")
        .operation_id("studio_user.update_capacity_allocation")
        .summary("Set or clear one person's hours on a project in a week")
        .description(
            "0 to 80 hours; `null` or 0 clears it. An owner of the organization sets anyone's; \
             a member only their own.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<AllocationRequest>(openapi, "The person, project, week and hours")
        .handler(update_allocation)
        .no_content_response(StatusCode::NO_CONTENT, "Set")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/me/inbox-marks")
        .operation_id("studio_user.list_my_inbox_marks")
        .summary("What the caller marked done or snoozed in their inbox")
        .description(
            "The caller's marks, newest first. The inbox items themselves are read from \
             their facts each time (review requests and pull requests waiting on the \
             caller); a mark is the only part that is the person's to keep. A snooze that \
             has run out is left out, so the item is back. At most 1000 are kept, the \
             oldest dropped first.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(list_my_inbox_marks)
        .json_response_with_schema::<InboxMarkListDto>(openapi, StatusCode::OK, "The marks")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::put("/studio-user/v1/me/inbox-marks")
        .operation_id("studio_user.upsert_my_inbox_mark")
        .summary("Mark one inbox item done, snooze it, or open it again")
        .description(
            "`done` hides the item until its fact changes (the portal keys a pull request \
             with when it was last updated, so new activity is a new item); `snoozed` hides \
             it until `until`; `open` clears the mark. The key is the portal's name for the \
             item, at most 200 characters.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<InboxMarkRequest>(openapi, "The item and its mark")
        .handler(upsert_my_inbox_mark)
        .json_response_with_schema::<InboxMarkDto>(openapi, StatusCode::OK, "The mark as now kept")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/me/inbox")
        .operation_id("studio_user.get_my_inbox")
        .summary("Everything whose next move is the caller's, across their workspaces")
        .description(
            "The person's Inbox (ADR-0068 §6): review requests waiting for their verdict, \
             pull requests whose next step is theirs, and the items of the Inbox sources the \
             kits installed for the organization bring (`GET /studio-kits/v1/inbox-sources`, \
             run as the caller; each item carries its `kit`), read from their facts — kept \
             at most 30 s per person and organization, and read again when an event a source \
             moves on was published since; never stored, so an item leaves by itself when the fact \
             changes — with the \
             caller's marks applied. `view=open` (the default) lists what waits, overdue \
             first, then by due date, then reviews before pull requests; `view=hidden` lists \
             what a mark hides (done, or snoozed until later), and `other` counts the view \
             not shown. Each item names its `source` (a source a kit registers, read only \
             while its kit is installed for the organization) and carries the source's own record, and its `key` is what \
             `PUT /me/inbox-marks` takes. Sources that could not be read are in `unread`: \
             what they hold is not known, never nothing.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("view", false, "`open` (default) or `hidden`")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            "The organization whose workspaces and kits are read (the one on screen); the \
             caller's home tenant when absent",
            "string",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(get_my_inbox)
        .json_response_with_schema::<InboxDto>(openapi, StatusCode::OK, "The inbox")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/me/inbox/count")
        .operation_id("studio_user.get_my_inbox_count")
        .summary("How many items wait on the caller, without the items")
        .description(
            "The header badge's read: the `total` of `GET /studio-user/v1/me/inbox` for the \
             same `view` and organization, with `other`, `unread`, `members_known` and \
             `workspaces` as that route reports them, and no items. Both routes answer from \
             one read of the sources, kept 30 s per person and organization and shared by \
             callers that ask together; a review request published since is read again. \
             The caller's marks are applied on every call, so a mark shows at once.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("view", false, "`open` (default) or `hidden`")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            "The organization whose workspaces and kits are read (the one on screen); the \
             caller's home tenant when absent",
            "string",
        )
        .handler(get_my_inbox_count)
        .json_response_with_schema::<InboxCountDto>(openapi, StatusCode::OK, "The count")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/me/ui-preferences")
        .operation_id("studio_user.get_my_ui_preferences")
        .summary("The caller's remembered UI choices")
        .description(
            "Returns what the caller has chosen about how Studio looks to them \
             — which screens they read as a table and which as tiles, and \
             anything else the portal decides to remember. An empty map is a \
             person who has changed nothing, which is not an error.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_my_ui_preferences)
        .json_response_with_schema::<UiPreferencesDto>(
            openapi,
            StatusCode::OK,
            "The caller's UI preferences",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::put("/studio-user/v1/me/ui-preferences")
        .operation_id("studio_user.update_my_ui_preferences")
        .summary("Replace the caller's remembered UI choices")
        .description(
            "Replaces the whole set. The portal holds it all anyway, and a \
             merge would give no way to forget a preference: an absent key \
             would read as \"unchanged\" rather than \"drop it\". Bounded — at \
             most 64 entries, keys of a-z 0-9 . _ - up to 64 characters, \
             values up to 128 — because a bag the client can key freely is a \
             schema-less table that grows until somebody stores a document in \
             it.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<UpdateUiPreferencesRequest>(openapi, "The complete set of preferences")
        .handler(update_my_ui_preferences)
        .json_response_with_schema::<UiPreferencesDto>(
            openapi,
            StatusCode::OK,
            "The preferences as now stored",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/me/logins")
        .operation_id("studio_user.get_my_logins")
        .summary("List the caller's linked sign-in methods")
        .description(
            "Returns the sign-in methods that resolve to the caller. One person \
             reached through different providers is one user with several logins.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_my_logins)
        .json_response_with_schema::<LoginListDto>(
            openapi,
            StatusCode::OK,
            "Linked sign-in methods",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/me/memberships")
        .operation_id("studio_user.get_my_memberships")
        .summary("List the caller's organization memberships and roles")
        .description(
            "Returns the organizations the caller belongs to, the role held \
             in each, and whether the caller may administer it \
             (`may_administer`: the rule the organization's administration \
             routes apply -- a platform administrator, its owner, or on the \
             roles model a holder of an administrative privilege).",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_my_memberships)
        .json_response_with_schema::<MembershipListDto>(
            openapi,
            StatusCode::OK,
            "The caller's memberships",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::put("/studio-user/v1/me/home-organization")
        .operation_id("studio_user.update_my_home_organization")
        .summary("Switch the caller to another of their organizations")
        .description(
            "Moves the caller's home tenant -- the tenant their next token is \
             scoped to -- to an organization they hold an active membership in. \
             The portal refreshes its token afterwards. 404 for an organization \
             the caller is not an active member of.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<SwitchHomeOrganizationRequest>(openapi, "The organization to switch to")
        .handler(switch_my_home_organization)
        .json_response_with_schema::<HomeOrganizationDto>(
            openapi,
            StatusCode::OK,
            "The caller's home organization now",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/users/{user_id}")
        .operation_id("studio_user.get_user")
        .summary("Read any user's profile (platform admin)")
        .description(
            "Returns any user's profile. Platform-admin view of what `/me` \
             returns to the user themselves.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("user_id", "Canonical Studio user id")
        .handler(get_user)
        .json_response_with_schema::<UserProfileDto>(openapi, StatusCode::OK, "The user's profile")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::get("/studio-user/v1/users/{user_id}/memberships")
        .operation_id("studio_user.get_user_memberships")
        .summary("List a user's organization memberships (platform admin)")
        .description(
            "Returns any user's organization memberships and roles. Platform- \
             admin view.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("user_id", "Canonical Studio user id")
        .handler(get_user_memberships)
        .json_response_with_schema::<MembershipListDto>(
            openapi,
            StatusCode::OK,
            "The user's memberships",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::put("/studio-user/v1/users/{user_id}/memberships/{org_id}")
        .operation_id("studio_user.put_membership")
        .summary("Set a user's role or standing in an organization (organization owner)")
        .description(
            "Records the role a person holds in one organization, and whether that membership \
             currently applies. Gated on being an OWNER of that organization; role lives on the \
             membership, never on the profile. `status: suspended` stops the membership granting \
             anything — the organization disappears from what that person may reach — while \
             keeping the record of where they belong and what they would come back to; leaving \
             and removal delete the row instead. Refused where it would leave the organization \
             with no owner able to act, whether by demotion or by suspension.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("user_id", "Canonical Studio user id")
        .path_param("org_id", "Organization (tenant) id")
        .json_request::<PutMembershipRequest>(openapi, "The role to record")
        .handler(put_membership)
        .json_response_with_schema::<OrgMembershipDto>(
            openapi,
            StatusCode::OK,
            "The recorded membership",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::delete("/studio-user/v1/users/{user_id}/memberships/{org_id}")
        .operation_id("studio_user.delete_membership")
        .summary("Remove a user's membership in an organization (organization owner)")
        .description(
            "Removes a user's membership in an organization, and the role that came with it, \
             along with the personal connections they created there. The user record and their \
             other memberships are untouched. Organization owners only, and refused where it \
             would leave the organization without an owner — the same rule that applies when \
             somebody leaves of their own accord. Answers 204 with no body.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("user_id", "Canonical Studio user id")
        .path_param("org_id", "Organization (tenant) id")
        .handler(delete_membership)
        .no_content_response(StatusCode::NO_CONTENT, "Membership removed")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::delete("/studio-user/v1/me/memberships/{org_id}")
        .operation_id("studio_user.leave_organization")
        .summary("Leave an organization")
        .description(
            "Ends the caller's own membership. Nobody's permission is needed for it, and the \
             only thing that refuses it is the rule that an organization always has an owner: \
             its only owner is told to appoint another first, and its only person is told that \
             leaving would mean deleting the organization, which is a separate act. Documents, \
             projects and authorship stay with the organization; the caller's personal \
             connections in it are removed with the membership. Answers 204 with no body.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("org_id", "Organization (tenant) id")
        .handler(leave_my_organization)
        .no_content_response(StatusCode::NO_CONTENT, "Left")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::post("/studio-user/v1/users/{user_id}/aliases")
        .operation_id("studio_user.add_alias")
        .summary("Attribute a non-login external identifier to a user (platform admin)")
        .description(
            "Records an external identifier (commit author, chat handle, external system id) as \
             belonging to a user. Only 'confirmed' attributes activity; 'claimed' and \
             'suggested' are recorded and grant nothing. Subject to the same write policy as \
             the self-service path: an identity another person has proven is not taken by an \
             unproven assertion, whoever writes it.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("user_id", "Canonical Studio user id")
        .json_request::<AddAliasRequest>(openapi, "The external identifier to attribute")
        .handler(add_alias)
        .json_response_with_schema::<AliasWriteDto>(
            openapi,
            StatusCode::OK,
            "The outcome and the user's identities after it",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // ── self-service (ADR-0012) ────────────────────────────────────────────
    //
    // The person, not an operator, attributes their own external identities:
    // only they know which GitLab account is theirs, and they are the party
    // with the interest in getting it right. The system may suggest; a claim
    // records intent; only a proof of control attributes anything.

    let router = OperationBuilder::get("/studio-user/v1/me/aliases")
        .operation_id("studio_user.list_my_aliases")
        .summary("List the external identities attributed to the caller")
        .description(
            "Returns the external identities attributed to the caller — emails \
             and handles they have claimed — and whether each is confirmed. An \
             unconfirmed alias cannot be used to absorb another account.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(list_my_aliases)
        .json_response_with_schema::<AliasListDto>(
            openapi,
            StatusCode::OK,
            "The caller's external identities",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-user/v1/me/aliases")
        .operation_id("studio_user.claim_my_alias")
        .summary("Claim an external identity as the caller's own (attributes nothing yet)")
        .description(
            "Records that the caller says this identity is theirs. It grants nothing until a \
             proof of control confirms it — see POST /me/aliases/confirm. Refused when another \
             person has already claimed or proven the same identity.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<AliasRefRequest>(openapi, "The external identity to claim")
        .handler(claim_my_alias)
        .json_response_with_schema::<AliasWriteDto>(
            openapi,
            StatusCode::OK,
            "The outcome and the caller's identities after it",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-user/v1/me/aliases/confirm")
        .operation_id("studio_user.confirm_my_aliases")
        .summary("Confirm the caller's identities from their own connector credentials")
        .description(
            "Every connection in the catalogue already passed the provider's \"who am I?\" \
             check with that credential, so a personal connection is standing proof that its \
             creator controls the account it resolved to. This records that proof; no token is \
             read and nothing is re-probed. Team and organization credentials are skipped: they \
             prove control of an account, not of the caller's own.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(confirm_my_aliases)
        .json_response_with_schema::<ConfirmReportDto>(
            openapi,
            StatusCode::OK,
            "What was confirmed and what was skipped",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-user/v1/me/aliases/revoke")
        .operation_id("studio_user.revoke_my_alias")
        .summary("Withdraw an external identity the caller holds")
        .description(
            "Removes the attribution, freeing the identity for whoever it really belongs to. \
             Refused for an identity attributed to somebody else. A POST with a body rather \
             than a DELETE with a path: a provider login is user-supplied text.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<AliasRefRequest>(openapi, "The external identity to withdraw")
        .handler(revoke_my_alias)
        .json_response_with_schema::<AliasWriteDto>(
            openapi,
            StatusCode::OK,
            "The outcome and the caller's identities after it",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::post("/studio-user/v1/resolve")
        .operation_id("studio_user.resolve_identity")
        .summary("Resolve a (provider, subject) to a canonical user id (platform admin)")
        .description(
            "Maps a sign-in identity onto its canonical Studio user, provisioning one on first \
             sight. For the authentication edge and administrative tooling.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ResolveRequest>(openapi, "The identity to resolve")
        .handler(resolve_identity)
        .json_response_with_schema::<ResolveResultDto>(
            openapi,
            StatusCode::OK,
            "The canonical user id",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::post("/studio-user/v1/organizations/{org_id}/invitations")
        .operation_id("studio_user.invite_to_organization")
        .summary("Invite an address into an organization")
        .description(
            "An owner or a platform administrator invites somebody by e-mail. The token comes \
             back once and is stored only as a digest, so it cannot be shown again — hand it to \
             the person being invited. It expires, it works once, and it can only be accepted by \
             somebody whose identity provider has verified that address: a forwarded invitation \
             is not a way into an organization. The role may be `member` or `admin`; `owner` \
             only from a platform administrator, who appoints an organization's first owner \
             (ADR-0011 §4, #1311): accepting it makes the person the owner, the owner grant \
             with it. Audited (`invitation.sent`).",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("org_id", "Organization tenant id")
        .json_request::<InviteRequest>(openapi, "Who to invite, and as what")
        .handler(invite_to_organization)
        .json_response_with_schema::<InvitationCreatedDto>(
            openapi,
            StatusCode::OK,
            "The invitation and its one-time token",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-user/v1/organizations/{org_id}/members")
        .operation_id("studio_user.list_organization_members")
        .summary("List an organization's members")
        .description(
            "Everybody with a membership in this organization — active or suspended — with \
             their role, how the membership arose, and the person's name and e-mail when their \
             profile can be read. The room a members screen shows before anyone is added, \
             removed, promoted or suspended. Gated on `people.view` (an owner, or a platform \
             administrator).",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("org_id", "Organization tenant id")
        .query_param(
            "include",
            false,
            "`aliases`: each member's attributed identities too",
        )
        .handler(list_organization_members)
        .json_response_with_schema::<OrganizationMemberListDto>(
            openapi,
            StatusCode::OK,
            "The organization's members",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get(
        "/studio-user/v1/organizations/{org_id}/members/{user_id}/identities",
    )
    .operation_id("studio_user.get_member_identities")
    .summary("One member's sign-in methods and attributed identities")
    .description(
        "Every login that resolves to this person and every external identity \
                 attributed to them, with how strongly. Only for a person who holds a \
                 membership in this organization (404 otherwise), and gated like the member \
                 list on `people.view`. Read from Studio's own records; the IdP is not asked.",
    )
    .tag("StudioUser")
    .authenticated()
    .require_license_features::<License>([])
    .path_param("org_id", "Organization tenant id")
    .path_param("user_id", "Canonical Studio person id")
    .handler(get_member_identities)
    .json_response_with_schema::<MemberIdentitiesDto>(
        openapi,
        StatusCode::OK,
        "The member's identities",
    )
    .error_400(openapi)
    .error_401(openapi)
    .error_403(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-user/v1/organizations/{org_id}/invitations")
        .operation_id("studio_user.list_organization_invitations")
        .summary("List an organization's invitations")
        .description("Tokens are never included — only their digests are stored.")
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("org_id", "Organization tenant id")
        .handler(list_organization_invitations)
        .json_response_with_schema::<InvitationListDto>(openapi, StatusCode::OK, "Invitations")
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-user/v1/organization-access")
        .operation_id("studio_user.get_organization_access")
        .summary("Who reaches what in an organization")
        .description(
            "Every member with their role and standing and, for each project of the \
             organization, the role their grants give them there, how (`organization`, \
             `project`, `membership`, `model`, `none`) and whether they may open its IDE \
             sessions; the invitations not yet accepted. On the `tenant` model every active \
             member reaches every project; on the `roles` model grants decide. Change a \
             person's access with `PUT`/`DELETE /studio-organizations/v1/access-grants`, their \
             role or standing with `PUT /studio-user/v1/users/{user_id}/memberships/{org_id}`; \
             a change that narrows it ends their running sessions there (#1311). Needs \
             `people.view`, or a platform administrator.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("organization_id", true, "Organization tenant id")
        .handler(organization_access)
        .json_response_with_schema::<OrganizationAccessDto>(
            openapi,
            StatusCode::OK,
            "Who reaches what",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::delete(
        "/studio-user/v1/organizations/{org_id}/invitations/{invitation_id}",
    )
    .operation_id("studio_user.revoke_invitation")
    .summary("Withdraw an invitation")
    .description(
        "Deletes it outright rather than marking it spent: an invitation nobody may use again \
         has nothing left to record, and a withdrawn row left behind would keep appearing in \
         the organization's list. Answers 404 when there is no such invitation in this \
         organization — the organization is part of the lookup, so one organization's owner \
         cannot withdraw another's.",
    )
    .tag("StudioUser")
    .authenticated()
    .require_license_features::<License>([])
    .path_param("org_id", "Organization tenant id")
    .path_param("invitation_id", "Invitation id")
    .handler(revoke_invitation)
    .no_content_response(StatusCode::NO_CONTENT, "Withdrawn")
    .error_401(openapi)
    .error_403(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-user/v1/me/invitations")
        .operation_id("studio_user.my_invitations")
        .summary("Invitations waiting for the signed-in person")
        .description(
            "Matched against every address this person's identity provider has verified, across \
             all of their sign-in methods — an invitation sent to the address on one login is \
             theirs whichever way they signed in today. The profile e-mail is not used: it is \
             self-service, so believing it would let anybody claim any invitation.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(my_invitations)
        .json_response_with_schema::<InvitationListDto>(openapi, StatusCode::OK, "Invitations")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-user/v1/me/invitations/accept")
        .operation_id("studio_user.accept_invitation")
        .summary("Accept an invitation and become a member")
        .description(
            "Single use, decided by the database rather than by a check followed by a write, so \
             two acceptances racing produce one member and one refusal.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<AcceptInvitationRequest>(openapi, "The invitation token")
        .handler(accept_invitation)
        .json_response_with_schema::<OrgMembershipDto>(
            openapi,
            StatusCode::OK,
            "The membership it produced",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-user/v1/me/colleagues")
        .operation_id("studio_user.list_my_colleagues")
        .summary("The people the caller shares an organization with")
        .description(
            "Everybody in each organization the caller is an active member of, as any member \
             sees them: name, photo, role, how the organization describes them and when they \
             were last seen. One row per organization and person, the caller included. \
             Suspended memberships count on neither side. No addresses and no sign-ins — \
             those stay with `people.view` on the members listing (ADR-0036). The \
             organizations come from the caller's own memberships, so none can be named to \
             look into. Paged with `offset` and `limit`.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("offset", false, "Zero-based index of the first row")
        .query_param("limit", false, "Rows per page")
        .handler(list_my_colleagues)
        .json_response_with_schema::<ColleagueListDto>(
            openapi,
            StatusCode::OK,
            "The caller's colleagues",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-user/v1/me/avatar")
        .operation_id("studio_user.upsert_my_avatar")
        .summary("Store the caller's photo")
        .description(
            "Stores a PNG, JPEG, WebP or GIF of at most 1 MiB as the caller's photo and points \
             `avatar_url` at it. The bytes decide the type: a body that is not the image it \
             declares is refused. The photo is served at the returned `avatar_url`, which \
             changes with every new photo.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<UploadAvatarRequest>(openapi, "The photo, base64-encoded")
        .handler(upsert_my_avatar)
        .json_response_with_schema::<UserProfileDto>(openapi, StatusCode::OK, "The updated profile")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::delete("/studio-user/v1/me/avatar")
        .operation_id("studio_user.delete_my_avatar")
        .summary("Remove the caller's stored photo")
        .description(
            "Removes the photo stored with `PUT /me/avatar`. An `avatar_url` the person set to \
             a picture elsewhere is not Studio's and stays.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(delete_my_avatar)
        .json_response_with_schema::<UserProfileDto>(openapi, StatusCode::OK, "The updated profile")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-user/v1/avatars/{user_id}/{digest}")
        .operation_id("studio_user.get_avatar")
        .summary("A stored photo")
        .description(
            "Serves one version of a person's photo. Anonymous, because an `<img>` sends no \
             token: the digest in the path is learned only from a profile the caller may read, \
             and anything but the current version answers 404. Cached as immutable.",
        )
        .tag("StudioUser")
        .anonymous()
        .exposed()
        .path_param("user_id", "The person")
        .path_param("digest", "The version, as `avatar_url` names it")
        .handler(get_avatar)
        .text_response(StatusCode::OK, "The photo", "image/*")
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-user/v1/grants/backfill")
        .operation_id("studio_user.backfill_grants")
        .summary("Point every member grant at its person (platform admin)")
        .description(
            "A migration step (ADR-0040 §5). In every organization somebody belongs to, each \
             member grant of the access config that names a known sign-in subject is rewritten \
             to name the canonical person instead, and the duplicates that produces are dropped. \
             Grants on a person, team grants and subjects no login knows are left alone. \
             Idempotent: a second run rewrites nothing.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .handler(rekey_grants)
        .json_response_with_schema::<RekeyReportDto>(openapi, StatusCode::OK, "What the rekey did")
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    OperationBuilder::post("/studio-user/v1/merge")
        .operation_id("studio_user.merge_users")
        .summary("Merge one user into another (platform admin)")
        .description(
            "Repoints every sign-in method, alias and membership from the source user onto the \
             target, carries the grants that named the source in those organizations to the \
             target, and tombstones the source with a merge pointer, so reads follow it. A \
             cross-organization operation, kept to the platform scope.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<MergeRequest>(openapi, "Source and target users")
        .handler(merge_users)
        .json_response_with_schema::<MergeResultDto>(
            openapi,
            StatusCode::OK,
            "What the merge moved",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service))
}
