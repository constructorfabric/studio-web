//! HTTP surface of a project's own settings (`project_settings`): what
//! Project › Settings shows and the `project_settings` MCP tools answer.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use axum::extract::Query;
use axum::{Extension, Router};
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::project_settings::{
    COLORS, GLYPHS, ProjectSettings, SettingsChange, SettingsError, checked, read, write,
};
use super::rest::OrganizationError;

/// What the routes read and write through.
#[derive(Clone)]
pub struct SettingsApi {
    pub am: Arc<dyn AccountManagementClient>,
}

/// A project's own settings.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectSettingsDto {
    pub project_id: String,
    pub name: String,
    /// What the project is for, in its team's words (`project.config`
    /// `brief`); null when nobody wrote one.
    pub description: Option<String>,
    /// The icon's glyph and colour, names the portal defines (`glyphs`,
    /// `colors`); both null when none was chosen and the portal draws its
    /// default.
    pub icon_glyph: Option<String>,
    pub icon_color: Option<String>,
    /// Every glyph an icon may take.
    pub glyphs: Vec<String>,
    /// Every colour an icon may take.
    pub colors: Vec<String>,
}

/// A change of a project's settings: each field left out stays as it is.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PutProjectSettingsRequest {
    /// The new name, 1..=200 characters.
    #[serde(default)]
    pub name: Option<String>,
    /// The new description, at most 2000 characters; empty clears it.
    #[serde(default)]
    pub description: Option<String>,
    /// One of `glyphs`; with `icon_color`. Both empty clear the icon.
    #[serde(default)]
    pub icon_glyph: Option<String>,
    /// One of `colors`; with `icon_glyph`.
    #[serde(default)]
    pub icon_color: Option<String>,
}

/// Whose settings: `?project_id=`.
#[derive(Debug, serde::Deserialize)]
pub struct ProjectSettingsQuery {
    #[serde(default)]
    pub project_id: Option<String>,
}

pub(super) fn project_of(query: &ProjectSettingsQuery) -> ApiResult<Uuid> {
    query
        .project_id
        .as_deref()
        .and_then(|raw| Uuid::parse_str(raw.trim()).ok())
        .ok_or_else(|| {
            OrganizationError::invalid_argument()
                .with_constraint("project_id must be the project's uuid")
                .create()
        })
}

pub(super) fn settings_dto(project: Uuid, settings: ProjectSettings) -> ProjectSettingsDto {
    let (icon_glyph, icon_color) = match settings.icon {
        Some((glyph, color)) => (Some(glyph), Some(color)),
        None => (None, None),
    };
    ProjectSettingsDto {
        project_id: project.to_string(),
        name: settings.name,
        description: settings.description,
        icon_glyph,
        icon_color,
        glyphs: GLYPHS.iter().map(|g| (*g).to_owned()).collect(),
        colors: COLORS.iter().map(|c| (*c).to_owned()).collect(),
    }
}

pub(super) fn configured(api: Option<SettingsApi>) -> ApiResult<SettingsApi> {
    api.ok_or_else(|| {
        CanonicalError::service_unavailable()
            .with_detail("account-management is not available, so no project can be read")
            .create()
    })
}

pub(super) fn refused(error: SettingsError, project: Uuid) -> CanonicalError {
    match error {
        SettingsError::NotFound => {
            OrganizationError::not_found(format!("there is no project {project} for this caller"))
                .with_resource(project.to_string())
                .create()
        }
        SettingsError::Failed(error) => CanonicalError::internal(format!("{error:#}")).create(),
    }
}

async fn get_project_settings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(api): Extension<Option<SettingsApi>>,
    Query(query): Query<ProjectSettingsQuery>,
) -> ApiResult<JsonBody<ProjectSettingsDto>> {
    let api = configured(api)?;
    let project = project_of(&query)?;
    let settings = read(&api.am, &ctx, project)
        .await
        .map_err(|e| refused(e, project))?;
    Ok(Json(settings_dto(project, settings)))
}

async fn put_project_settings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(api): Extension<Option<SettingsApi>>,
    Query(query): Query<ProjectSettingsQuery>,
    Json(request): Json<PutProjectSettingsRequest>,
) -> ApiResult<JsonBody<ProjectSettingsDto>> {
    let api = configured(api)?;
    let project = project_of(&query)?;
    let icon = match (request.icon_glyph, request.icon_color) {
        (None, None) => None,
        (glyph, color) => Some((glyph.unwrap_or_default(), color.unwrap_or_default())),
    };
    let change = checked(SettingsChange {
        name: request.name,
        description: request.description,
        icon,
    })
    .map_err(|why| {
        OrganizationError::invalid_argument()
            .with_constraint(why)
            .create()
    })?;
    let settings = write(&api.am, &ctx, project, &change)
        .await
        .map_err(|e| refused(e, project))?;
    Ok(Json(settings_dto(project, settings)))
}

pub fn register(router: Router, openapi: &dyn OpenApiRegistry, api: Option<SettingsApi>) -> Router {
    let router = OperationBuilder::get("/studio-organizations/v1/project-settings")
        .operation_id("studio_organizations.get_project_settings")
        .summary("A project's own settings")
        .description(
            "The project's name, its description (`project.config` `brief`) and its icon (a \
             glyph and a colour out of `glyphs` and `colors`, both null when none was chosen), \
             as Project › Settings shows them. Read as the caller; 404 for a project the \
             caller does not reach.",
        )
        .tag("StudioOrganizations")
        .authenticated()
        .require_license_features::<super::rest::License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_project_settings)
        .json_response_with_schema::<ProjectSettingsDto>(openapi, StatusCode::OK, "Its settings")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-organizations/v1/project-settings")
        .operation_id("studio_organizations.update_project_settings")
        .summary("Change a project's own settings")
        .description(
            "Each field sent changes, each left out stays: `name` renames the project's tenant, \
             `description` and `icon_glyph` with `icon_color` are written to its configuration \
             with every other field kept (an empty description, or an empty glyph and colour, \
             clear them). Written as the caller, so account-management decides who may. 400 \
             for a value out of range or an icon out of `glyphs` and `colors`. Answers the \
             settings as they now read.",
        )
        .tag("StudioOrganizations")
        .authenticated()
        .require_license_features::<super::rest::License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<PutProjectSettingsRequest>(openapi, "What changes")
        .handler(put_project_settings)
        .json_response_with_schema::<ProjectSettingsDto>(
            openapi,
            StatusCode::OK,
            "The settings as kept",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router.layer(Extension(api))
}
