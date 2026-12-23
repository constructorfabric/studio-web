//! What Search and People find through the kits (ADR-0079 §4): the search
//! port and the work-signals port (`studio_kit_ports::{search, signals}`).
//!
//! Search and People are the core's screens. Search finds the
//! organization's workspaces and projects by name itself; People places the
//! members on projects from who is online and whose desktop is open. What a
//! project's sources hold, and what they say of who works there, a kit
//! brings: its gear registers a provider, and these routes ask every one
//! whose kit applies to the organization, as the caller, through the
//! provider's own routes ([`Api`]). The core names no kit and no kit's
//! route; with no kit that brings one, Search finds places only and People
//! draws from what the core knows.
//!
//! Each answer names the providers that apply (`providers`), so a screen
//! shows a kit's part only where one does, and what could not be read
//! (`unread`): what such a provider holds is not known, never nothing.
//!
//! An agent reads the same through the MCP tools `me_search` and
//! `me_work_signals` (`super::mcp`), which send these routes' requests as
//! the caller: the same answer, the same limits.

use std::future::Future;
use std::sync::Arc;

use axum::{Extension, Router, extract::Query};
use futures_util::StreamExt as _;
use futures_util::future::join_all;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::search::{SearchHit, SearchProvider, SearchQuery, worth_asking};
use studio_kit_ports::signals::WorkSignals;

use super::service::IdentityService;
use crate::mcp::sdk::Api;

pub(super) struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// How many hits a provider answers when the caller says nothing.
const DEFAULT_HITS: u32 = 20;
/// The most a provider is asked for.
const MAX_HITS: u32 = 200;
/// The most projects one read of the work signals asks about.
const MAX_PROJECTS: usize = 50;
/// Projects whose signals are read at once, as People read them before.
const PROJECT_READS: usize = 4;

// ── DTOs ────────────────────────────────────────────────────────────────────

/// One thing a kit's search found (`studio_kit_ports::search::SearchHit`).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct FoundHitDto {
    /// The provider that found it.
    pub provider: String,
    /// Its id with its provider.
    pub id: String,
    /// What it is: `repository`, `file`, `issue`, `pull_request`, `commit`,
    /// `comment`, `person`; read any other word as something found.
    pub kind: String,
    /// What a person reads first.
    pub title: String,
    /// What tells two hits apart (a file's path); empty when nothing more
    /// is needed.
    pub detail: String,
    /// Where it came from (the host's page).
    pub url: Option<String>,
    /// The project whose source holds it.
    pub project_id: Option<String>,
    /// That project's workspace.
    pub workspace_id: Option<String>,
    /// A file's path in its repository: the hit opens in the project's IDE.
    pub path: Option<String>,
}

/// What the kits' searches found for the caller's words.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SearchFoundDto {
    /// The hits, each provider's most relevant first, the providers in their
    /// order.
    pub items: Vec<FoundHitDto>,
    pub total: u32,
    /// The providers that apply to the organization, whether or not they
    /// were asked: none means no kit here searches, and a screen shows no
    /// group for it.
    pub providers: Vec<String>,
    /// The providers that could not be read, each with why.
    pub unread: Vec<String>,
}

/// A part of a project's work signals that could not be read.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct WorkSignalUnreadDto {
    /// The registration that could not read it.
    pub provider: String,
    /// `open_pull_requests` or `events`.
    pub part: String,
    pub detail: String,
}

/// Where people work on one project, as the kits that apply know it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectWorkSignalsDto {
    pub project_id: String,
    /// The project's open pull requests, as each registration's route
    /// answers them (`studio_kit_ports::signals`).
    pub open_pull_requests: Vec<serde_json::Value>,
    /// What happened in the project (checks, comments), newest first per
    /// registration.
    pub events: Vec<serde_json::Value>,
    /// What could not be read.
    pub unread: Vec<WorkSignalUnreadDto>,
}

/// Where people work on the projects asked about, as the kits that apply
/// know it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct WorkSignalsDto {
    /// The registrations that apply to the organization: none means no kit
    /// here knows, nothing was read, and People draws from what the core
    /// knows.
    pub providers: Vec<String>,
    /// Each project asked about, in the order asked; none when no
    /// registration applies.
    pub projects: Vec<ProjectWorkSignalsDto>,
}

#[derive(Debug, serde::Deserialize)]
pub struct SearchParams {
    /// The organization in scope; the caller's home tenant when absent.
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, serde::Deserialize)]
pub struct WorkSignalsParams {
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    /// The projects whose signals are read, by id, comma-separated; none
    /// lists the providers only.
    #[serde(default)]
    pub project_ids: Option<String>,
}

// ── What applies ────────────────────────────────────────────────────────────

pub(super) fn configured(service: Option<Arc<IdentityService>>) -> ApiResult<Arc<IdentityService>> {
    service.ok_or_else(|| {
        CanonicalError::service_unavailable()
            .with_detail("studio-user has no database configured")
            .create()
    })
}

/// The caller's API, to read the providers' routes as the caller.
pub(super) fn api_for(headers: &axum::http::HeaderMap) -> ApiResult<Api> {
    crate::mcp::api_as(headers.get(axum::http::header::AUTHORIZATION).cloned()).ok_or_else(|| {
        CanonicalError::service_unavailable()
            .with_detail("studio-mcp is not running here, so the kits' parts cannot be read")
            .create()
    })
}

/// A registration of a kit's gear: its gear, its kit, its place.
pub(crate) trait Registered: 'static {
    fn id(&self) -> &'static str;
    fn kit(&self) -> &'static str;
    fn gear(&self) -> &'static str;
    fn order(&self) -> u16;
}

impl Registered for SearchProvider {
    fn id(&self) -> &'static str {
        self.id
    }
    fn kit(&self) -> &'static str {
        self.kit
    }
    fn gear(&self) -> &'static str {
        self.gear
    }
    fn order(&self) -> u16 {
        self.order
    }
}

impl Registered for WorkSignals {
    fn id(&self) -> &'static str {
        self.id
    }
    fn kit(&self) -> &'static str {
        self.kit
    }
    fn gear(&self) -> &'static str {
        self.gear
    }
    fn order(&self) -> u16 {
        self.order
    }
}

/// The registrations whose gear this deployment runs and whose kit applies
/// to the organization (`effective`: the kits that apply there, `None` when
/// that could not be told, which hides nothing), lowest order first.
pub(crate) fn applying<R: Registered>(
    all: impl Iterator<Item = &'static R>,
    effective: Option<&[String]>,
) -> Vec<&'static R> {
    let mut out: Vec<&'static R> = all
        .filter(|r| crate::composition::contributes(r.gear()))
        .filter(|r| crate::composition::kit_on(r.kit()))
        .filter(|r| effective.is_none_or(|kits| kits.iter().any(|k| k == r.kit())))
        .collect();
    out.sort_by_key(|r| (r.order(), r.id()));
    out
}

/// The kits that apply in the organization the caller asks about, read as
/// the caller (who must reach it); `None` when it could not be told.
pub(super) async fn effective_kits(
    service: &IdentityService,
    ctx: &SecurityContext,
    organization_id: Option<Uuid>,
) -> ApiResult<Option<Vec<String>>> {
    let am = service.account_management();
    let access = crate::studio_session::sdk::TenantMembership::new(Arc::clone(&am));
    let in_org = crate::org_scope::resolve(&access, ctx, organization_id).await?;
    let tenant = in_org.subject_tenant_id();
    let Some(presence) = service
        .hub()
        .and_then(|h| h.get::<dyn crate::kit_registry::port::KitPresence>().ok())
    else {
        return Ok(None);
    };
    match presence.effective(&in_org, tenant).await {
        Ok(kits) => Ok(Some(kits)),
        Err(e) => {
            tracing::warn!(%tenant, error = %format!("{e:#}"), "studio-user: installed kits not read");
            Ok(None)
        }
    }
}

// ── Search ──────────────────────────────────────────────────────────────────

fn found(provider: &str, hit: SearchHit) -> FoundHitDto {
    FoundHitDto {
        provider: provider.to_owned(),
        id: hit.id,
        kind: hit.kind,
        title: hit.title,
        detail: hit.detail,
        url: hit.url,
        project_id: hit.project_id,
        workspace_id: hit.workspace_id,
        path: hit.path,
    }
}

/// Every applying provider's hits for `text`, in the providers' order; none
/// is asked about fewer than two letters.
pub(crate) async fn search_with(
    providers: &[&'static SearchProvider],
    api: Option<Api>,
    text: &str,
    limit: u32,
) -> SearchFoundDto {
    let ids: Vec<String> = providers.iter().map(|p| p.id.to_owned()).collect();
    let mut items = Vec::new();
    let mut unread = Vec::new();
    if let Some(api) = api.filter(|_| worth_asking(text)) {
        let query = SearchQuery {
            text: text.trim().to_owned(),
            limit: limit.clamp(1, MAX_HITS),
        };
        let answers = join_all(
            providers
                .iter()
                .map(|p| (p.search)(api.clone(), query.clone())),
        )
        .await;
        for (p, answer) in providers.iter().zip(answers) {
            match answer {
                Ok(hits) => items.extend(hits.into_iter().map(|h| found(p.id, h))),
                Err(e) => unread.push(format!("{}: {}", p.id, e.0)),
            }
        }
    }
    SearchFoundDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
        providers: ids,
        unread,
    }
}

/// What `GET /me/search` answers for `params`: the providers of `all` whose
/// kit applies (`effective`, as [`applying`] reads it), asked as the caller
/// (`api`, taken only when someone is asked). The route passes the
/// registered providers; a test passes its own.
pub(crate) async fn search_answer(
    all: Vec<&'static SearchProvider>,
    effective: impl Future<Output = ApiResult<Option<Vec<String>>>>,
    api: impl FnOnce() -> ApiResult<Api>,
    params: SearchParams,
) -> ApiResult<SearchFoundDto> {
    let effective = effective.await?;
    let providers = applying(all.into_iter(), effective.as_deref());
    let text = params.text.unwrap_or_default();
    let api = if providers.is_empty() || !worth_asking(&text) {
        None
    } else {
        Some(api()?)
    };
    let limit = params.limit.unwrap_or(DEFAULT_HITS);
    Ok(search_with(&providers, api, &text, limit).await)
}

async fn search_my_organization(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    headers: axum::http::HeaderMap,
    Query(params): Query<SearchParams>,
) -> ApiResult<JsonBody<SearchFoundDto>> {
    let service = configured(service)?;
    let effective = effective_kits(&service, &ctx, params.organization_id);
    let found = search_answer(
        studio_kit_ports::search::providers().collect(),
        effective,
        || api_for(&headers),
        params,
    )
    .await?;
    Ok(Json(found))
}

// ── Work signals ────────────────────────────────────────────────────────────

/// Every applying registration's signals of one project, in their order.
async fn project_signals(
    registrations: &[&'static WorkSignals],
    api: &Api,
    project: String,
) -> ProjectWorkSignalsDto {
    let reads = join_all(
        registrations
            .iter()
            .map(|r| (r.read)(api.clone(), project.clone())),
    )
    .await;
    let mut answer = ProjectWorkSignalsDto {
        project_id: project,
        open_pull_requests: Vec::new(),
        events: Vec::new(),
        unread: Vec::new(),
    };
    for (r, read) in registrations.iter().zip(reads) {
        let mut unread = |part: &str, detail: String| {
            answer.unread.push(WorkSignalUnreadDto {
                provider: r.id.to_owned(),
                part: part.to_owned(),
                detail,
            })
        };
        match read.open_pull_requests {
            Ok(pulls) => answer.open_pull_requests.extend(pulls),
            Err(why) => unread("open_pull_requests", why),
        }
        match read.events {
            Ok(events) => answer.events.extend(events),
            Err(why) => unread("events", why),
        }
    }
    answer
}

/// Every applying registration's signals of each of `projects`, a few
/// projects at once, in the order asked. With no registration, or no API,
/// nothing is read.
pub(crate) async fn signals_with(
    registrations: &[&'static WorkSignals],
    api: Option<Api>,
    projects: Vec<String>,
) -> WorkSignalsDto {
    let providers = registrations.iter().map(|r| r.id.to_owned()).collect();
    let Some(api) = api.filter(|_| !registrations.is_empty()) else {
        return WorkSignalsDto {
            providers,
            projects: Vec::new(),
        };
    };
    let projects = futures_util::stream::iter(projects)
        .map(|p| project_signals(registrations, &api, p))
        .buffered(PROJECT_READS)
        .collect()
        .await;
    WorkSignalsDto {
        providers,
        projects,
    }
}

/// The project ids of `project_ids`, trimmed, the empty and repeated ones
/// out, in the order given.
fn project_list(project_ids: Option<&str>) -> ApiResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for id in project_ids.unwrap_or_default().split(',').map(str::trim) {
        if !id.is_empty() && !out.iter().any(|seen| seen == id) {
            out.push(id.to_owned());
        }
    }
    if out.len() > MAX_PROJECTS {
        return Err(super::rest::UserProfileError::invalid_argument()
            .with_constraint(format!(
                "project_ids: at most {MAX_PROJECTS} projects at once, {} asked",
                out.len()
            ))
            .create());
    }
    Ok(out)
}

/// What `GET /me/work-signals` answers for `params`: more than
/// [`MAX_PROJECTS`] is refused before anything is read; otherwise the
/// registrations of `all` whose kit applies (`effective`), each asked as the
/// caller (`api`, taken only when something is read). The route passes the
/// registered ones; a test passes its own.
pub(crate) async fn signals_answer(
    all: Vec<&'static WorkSignals>,
    effective: impl Future<Output = ApiResult<Option<Vec<String>>>>,
    api: impl FnOnce() -> ApiResult<Api>,
    params: WorkSignalsParams,
) -> ApiResult<WorkSignalsDto> {
    let projects = project_list(params.project_ids.as_deref())?;
    let effective = effective.await?;
    let registrations = applying(all.into_iter(), effective.as_deref());
    let api = if registrations.is_empty() || projects.is_empty() {
        None
    } else {
        Some(api()?)
    };
    Ok(signals_with(&registrations, api, projects).await)
}

async fn get_my_work_signals(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    headers: axum::http::HeaderMap,
    Query(params): Query<WorkSignalsParams>,
) -> ApiResult<JsonBody<WorkSignalsDto>> {
    let service = configured(service)?;
    let effective = effective_kits(&service, &ctx, params.organization_id);
    let signals = signals_answer(
        studio_kit_ports::signals::registrations().collect(),
        effective,
        || api_for(&headers),
        params,
    )
    .await?;
    Ok(Json(signals))
}

// ── Routes ──────────────────────────────────────────────────────────────────

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Option<Arc<IdentityService>>,
) -> Router {
    let router = OperationBuilder::get("/studio-user/v1/me/search")
        .operation_id("studio_user.search_my_organization")
        .summary("What the kits' searches find for the caller's words in an organization")
        .description(
            "Search's part the kits bring (`studio_kit_ports::search`): every search \
             provider whose kit applies to the organization is asked for `text`, as the \
             caller through its own routes, and the hits come back together, each naming its \
             provider. Text of fewer than two letters asks nobody, so the same call with no \
             `text` says which providers apply (`providers`; none: no kit here searches, \
             and Search shows its places only). A provider that could not be read is in \
             `unread`.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            "The organization in scope; the caller's home tenant when absent",
            "string",
        )
        .query_param("text", false, "What the person typed")
        .query_param_typed(
            "limit",
            false,
            "The most hits each provider answers, 1..=200 (default 20)",
            "integer",
        )
        .handler(search_my_organization)
        .json_response_with_schema::<SearchFoundDto>(openapi, StatusCode::OK, "The hits")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    OperationBuilder::get("/studio-user/v1/me/work-signals")
        .operation_id("studio_user.get_my_work_signals")
        .summary("Where people work on the organization's projects, as the kits that apply know it")
        .description(
            "People's part the kits bring (`studio_kit_ports::signals`): each project's open \
             pull requests and what happened in it (checks, comments), from every \
             registration whose kit applies to the organization, read as the caller through \
             its own routes, up to 50 projects in one read. With no `project_ids` nothing is \
             read and `providers` says which registrations apply (none: no kit here knows, \
             and People draws from what the core knows). A part that could not be read is in \
             the project's `unread`: what it holds is not known, never nothing.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            "The organization in scope; the caller's home tenant when absent",
            "string",
        )
        .query_param(
            "project_ids",
            false,
            "The projects whose signals are read, by id, comma-separated (at most 50)",
        )
        .handler(get_my_work_signals)
        .json_response_with_schema::<WorkSignalsDto>(openapi, StatusCode::OK, "The signals")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
        .layer(Extension(service))
}

#[cfg(test)]
#[path = "kit_ports_tests.rs"]
mod kit_ports_tests;
