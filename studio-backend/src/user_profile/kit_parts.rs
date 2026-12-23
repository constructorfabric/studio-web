//! What a core screen asks the kits for besides Search and People's signals
//! (ADR-0079 §4), each through a port a kit's gear fills:
//!
//! - the kit library's screen pictures (`studio_kit_ports::previews`);
//! - People's figures of the members' work (`studio_kit_ports::signals::PeopleFigures`);
//! - a re-read of a tenant's sources after a person changed them
//!   (`studio_kit_ports::sources::SourcesChanged`).
//!
//! As in `super::kit_ports`, each route asks every registration whose gear
//! runs here and whose kit applies to the organization, as the caller
//! through the registration's own routes, and names no kit. Each answer
//! names the registrations that apply (`providers`; none: no kit here brings
//! it, and the screen shows nothing of it) and what could not be read
//! (`unread`).

use std::future::Future;
use std::sync::Arc;

use axum::{Extension, Router, extract::Query};
use futures_util::future::join_all;
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::previews::{PreviewsQuery, ScreenPreviews};
use studio_kit_ports::signals::{FiguresQuery, PeopleFigures};
use studio_kit_ports::sources::{SourcesChanged, SourcesOf};

use super::kit_ports::{License, Registered, api_for, applying, configured, effective_kits};
use super::service::IdentityService;
use crate::mcp::sdk::Api;

/// People's window when the caller names none, and the longest.
const DEFAULT_DAYS: u32 = 90;
const MAX_DAYS: u32 = 365;
/// The most logins one read of the figures asks about.
const MAX_LOGINS: usize = 500;

macro_rules! registered {
    ($t:ty) => {
        impl Registered for $t {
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
    };
}
registered!(ScreenPreviews);
registered!(PeopleFigures);
registered!(SourcesChanged);

fn bad_argument(constraint: String) -> CanonicalError {
    super::rest::UserProfileError::invalid_argument()
        .with_constraint(constraint)
        .create()
}

// ── DTOs ────────────────────────────────────────────────────────────────────

/// The pictures the kits that apply keep of one micro-frontend's screens.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ScreenPreviewsDto {
    /// Each registration's pictures, in the registrations' order, as its
    /// route answers them (`studio_kit_ports::previews`).
    pub items: Vec<serde_json::Value>,
    pub total: u32,
    /// The registrations that apply: none means no kit here keeps pictures.
    pub providers: Vec<String>,
    /// The registrations that could not be read, each with why.
    pub unread: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct ScreenPreviewsParams {
    /// The organization in scope; the caller's home tenant when absent.
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    /// The micro-frontend's component name.
    pub component: String,
}

/// What People asks the kits to count of its members' work.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PeopleFiguresAsk {
    /// The organization whose people the figures are for.
    pub organization_id: Uuid,
    /// Git logins to ask about (at most 500); a registration answers only
    /// those the organization's members confirmed.
    pub logins: Vec<String>,
    /// The window, in days back from now: default 90, at most 365.
    #[serde(default)]
    pub days: Option<u32>,
}

/// One registration's figures.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProviderFiguresDto {
    pub provider: String,
    /// As its route answers them: `{logins, authored, reviewed, truncated}`
    /// (`studio_kit_ports::signals::PeopleFigures`).
    pub figures: serde_json::Value,
}

/// What the kits that apply count of the members' work.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PeopleFiguresDto {
    /// The registrations that apply: none means no kit here counts, and
    /// People shows no figures.
    pub providers: Vec<String>,
    /// Each registration's figures that could be read, in their order; one
    /// with nothing to say here is left out.
    pub figures: Vec<ProviderFiguresDto>,
    /// The registrations that could not be read, each with why.
    pub unread: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct SourcesChangedParams {
    /// The organization in scope; the caller's home tenant when absent.
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    /// The tenant whose sources changed: the organization or a project.
    pub tenant_id: Uuid,
}

/// Who was told that a tenant's sources changed.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourcesChangedDto {
    /// The registrations that apply, each asked to read the sources again;
    /// none: no kit here reads them.
    pub providers: Vec<String>,
    /// The registrations that could not be asked, each with why. The
    /// sources are saved whatever they answer.
    pub unread: Vec<String>,
}

// ── Screen previews ─────────────────────────────────────────────────────────

/// What `GET /me/screen-previews` answers: the registrations of `all` whose
/// kit applies (`effective`), each asked as the caller (`api`, taken only
/// when someone is asked).
pub(crate) async fn previews_answer(
    all: Vec<&'static ScreenPreviews>,
    effective: impl Future<Output = ApiResult<Option<Vec<String>>>>,
    api: impl FnOnce() -> ApiResult<Api>,
    params: ScreenPreviewsParams,
) -> ApiResult<ScreenPreviewsDto> {
    let component = params.component.trim().to_owned();
    if component.is_empty() {
        return Err(bad_argument("component: required".to_owned()));
    }
    let effective = effective.await?;
    let registrations = applying(all.into_iter(), effective.as_deref());
    let providers: Vec<String> = registrations.iter().map(|r| r.id.to_owned()).collect();
    let mut items = Vec::new();
    let mut unread = Vec::new();
    if !registrations.is_empty() {
        let api = api()?;
        let query = PreviewsQuery {
            component,
            organization: params.organization_id.map(|o| o.to_string()),
        };
        let reads = join_all(
            registrations
                .iter()
                .map(|r| (r.read)(api.clone(), query.clone())),
        )
        .await;
        for (r, read) in registrations.iter().zip(reads) {
            match read {
                Ok(found) => items.extend(found),
                Err(e) => unread.push(format!("{}: {}", r.id, e.0)),
            }
        }
    }
    Ok(ScreenPreviewsDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
        providers,
        unread,
    })
}

async fn get_screen_previews(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    headers: axum::http::HeaderMap,
    Query(params): Query<ScreenPreviewsParams>,
) -> ApiResult<JsonBody<ScreenPreviewsDto>> {
    let service = configured(service)?;
    let effective = effective_kits(&service, &ctx, params.organization_id);
    let answer = previews_answer(
        studio_kit_ports::previews::registrations().collect(),
        effective,
        || api_for(&headers),
        params,
    )
    .await?;
    Ok(Json(answer))
}

// ── People's figures ────────────────────────────────────────────────────────

/// What `POST /me/people-figures` answers: more than [`MAX_LOGINS`] logins
/// or a window past [`MAX_DAYS`] is refused before anything is read;
/// otherwise each registration of `all` whose kit applies, asked as the
/// caller.
pub(crate) async fn figures_answer(
    all: Vec<&'static PeopleFigures>,
    effective: impl Future<Output = ApiResult<Option<Vec<String>>>>,
    api: impl FnOnce() -> ApiResult<Api>,
    ask: PeopleFiguresAsk,
) -> ApiResult<PeopleFiguresDto> {
    if ask.logins.len() > MAX_LOGINS {
        return Err(bad_argument(format!(
            "logins: at most {MAX_LOGINS} at once, {} asked",
            ask.logins.len()
        )));
    }
    let days = ask.days.unwrap_or(DEFAULT_DAYS);
    if days == 0 || days > MAX_DAYS {
        return Err(bad_argument(format!("days: 1..={MAX_DAYS}")));
    }
    let effective = effective.await?;
    let registrations = applying(all.into_iter(), effective.as_deref());
    let providers: Vec<String> = registrations.iter().map(|r| r.id.to_owned()).collect();
    let mut figures = Vec::new();
    let mut unread = Vec::new();
    if !registrations.is_empty() && !ask.logins.is_empty() {
        let api = api()?;
        let query = FiguresQuery {
            organization: ask.organization_id.to_string(),
            logins: ask.logins,
            days,
        };
        let reads = join_all(
            registrations
                .iter()
                .map(|r| (r.read)(api.clone(), query.clone())),
        )
        .await;
        for (r, read) in registrations.iter().zip(reads) {
            match read {
                Ok(serde_json::Value::Null) => {}
                Ok(value) => figures.push(ProviderFiguresDto {
                    provider: r.id.to_owned(),
                    figures: value,
                }),
                Err(e) => unread.push(format!("{}: {}", r.id, e.0)),
            }
        }
    }
    Ok(PeopleFiguresDto {
        providers,
        figures,
        unread,
    })
}

async fn post_people_figures(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    headers: axum::http::HeaderMap,
    Json(ask): Json<PeopleFiguresAsk>,
) -> ApiResult<JsonBody<PeopleFiguresDto>> {
    let service = configured(service)?;
    let effective = effective_kits(&service, &ctx, Some(ask.organization_id));
    let answer = figures_answer(
        studio_kit_ports::signals::figures().collect(),
        effective,
        || api_for(&headers),
        ask,
    )
    .await?;
    Ok(Json(answer))
}

// ── Sources changed ─────────────────────────────────────────────────────────

/// What `POST /me/sources-changed` answers: each registration of `all`
/// whose kit applies, asked as the caller to read the tenant's sources
/// again.
pub(crate) async fn sources_changed_answer(
    all: Vec<&'static SourcesChanged>,
    effective: impl Future<Output = ApiResult<Option<Vec<String>>>>,
    api: impl FnOnce() -> ApiResult<Api>,
    organization: Uuid,
    tenant: Uuid,
) -> ApiResult<SourcesChangedDto> {
    let effective = effective.await?;
    let registrations = applying(all.into_iter(), effective.as_deref());
    let providers: Vec<String> = registrations.iter().map(|r| r.id.to_owned()).collect();
    let mut unread = Vec::new();
    if !registrations.is_empty() {
        let api = api()?;
        let of = SourcesOf {
            organization: organization.to_string(),
            tenant: tenant.to_string(),
        };
        let runs = join_all(
            registrations
                .iter()
                .map(|r| (r.run)(api.clone(), of.clone())),
        )
        .await;
        for (r, run) in registrations.iter().zip(runs) {
            if let Err(e) = run {
                unread.push(format!("{}: {}", r.id, e.0));
            }
        }
    }
    Ok(SourcesChangedDto { providers, unread })
}

async fn post_sources_changed(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Option<Arc<IdentityService>>>,
    headers: axum::http::HeaderMap,
    Query(params): Query<SourcesChangedParams>,
) -> ApiResult<JsonBody<SourcesChangedDto>> {
    let service = configured(service)?;
    let organization = params
        .organization_id
        .unwrap_or_else(|| ctx.subject_tenant_id());
    let effective = effective_kits(&service, &ctx, Some(organization));
    let answer = sources_changed_answer(
        studio_kit_ports::sources::on_change().collect(),
        effective,
        || api_for(&headers),
        organization,
        params.tenant_id,
    )
    .await?;
    Ok(Json(answer))
}

// ── Routes ──────────────────────────────────────────────────────────────────

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Option<Arc<IdentityService>>,
) -> Router {
    let router = OperationBuilder::get("/studio-user/v1/me/screen-previews")
        .operation_id("studio_user.get_screen_previews")
        .summary("The pictures the kits that apply keep of a micro-frontend's screens")
        .description(
            "The kit library's pictures (`studio_kit_ports::previews`): every registration \
             whose kit applies to the organization is asked for `component`'s, as the caller \
             through its own routes, and the pictures come back together. `providers` says \
             which registrations apply (none: no kit here keeps pictures, and the library \
             shows none); one that could not be read is in `unread`.",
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
        .query_param("component", true, "The micro-frontend's component name")
        .handler(get_screen_previews)
        .json_response_with_schema::<ScreenPreviewsDto>(openapi, StatusCode::OK, "The pictures")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    let router = OperationBuilder::post("/studio-user/v1/me/people-figures")
        .operation_id("studio_user.count_people_figures")
        .summary("What the kits that apply count of an organization's members' work")
        .description(
            "People's figures (`studio_kit_ports::signals::PeopleFigures`): pull requests \
             authored and reviews given over `days` (default 90, at most 365), per git login \
             of those given (at most 500) that the organization's members confirmed, from \
             every registration whose kit applies, read as the caller through its own \
             routes. `providers` says which apply (none: no kit here counts, and People \
             shows no figures); one that could not be read is in `unread`.",
        )
        .tag("StudioUser")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<PeopleFiguresAsk>(openapi, "Organization, logins and window")
        .handler(post_people_figures)
        .json_response_with_schema::<PeopleFiguresDto>(openapi, StatusCode::OK, "The figures")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
        .layer(Extension(service.clone()));

    OperationBuilder::post("/studio-user/v1/me/sources-changed")
        .operation_id("studio_user.send_sources_changed")
        .summary("Tell the kits that a tenant's sources changed, so they read them again now")
        .description(
            "After a person saved an organization's or a project's sources \
             (`project.config` `sources[]`): every registration whose kit applies to the \
             organization (`studio_kit_ports::sources::SourcesChanged`) is asked, as the \
             caller through its own routes, to read `tenant_id`'s sources again now rather \
             than on its next walk. `providers` says which were asked (none: no kit here \
             reads them); one that could not be asked is in `unread`. The sources are saved \
             whatever this answers.",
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
        .query_param_typed(
            "tenant_id",
            true,
            "The tenant whose sources changed: the organization or a project",
            "string",
        )
        .handler(post_sources_changed)
        .json_response_with_schema::<SourcesChangedDto>(openapi, StatusCode::OK, "Who was asked")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
        .layer(Extension(service))
}

#[cfg(test)]
#[path = "kit_parts_tests.rs"]
mod kit_parts_tests;
