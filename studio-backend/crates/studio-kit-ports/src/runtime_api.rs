//! The kit-runtime port over REST (studio-kits §3.23 step 3; ADR-0077 §5,
//! ADR-0079 Amendment 3): what Studio serves a kit gear running beside it, in
//! place of [`KitObjects`] and [`ProjectAccess`], which a process of its own
//! cannot hold.
//!
//! Both sides of the wire are here, so they cannot drift: the routes
//! ([`register_routes`]), which studio-kits serves over its in-process ports,
//! and the paths, bodies and header the remote implementations send
//! (`crate::remote`, feature `remote`).
//!
//! **Every route acts as the caller, and checks again.** A request carries
//! the person's own token (`Authorization`), which the gateway validates as
//! for any route, and the calling gear's platform-plane token in
//! [`GEAR_TOKEN_HEADER`], which [`KitGearCheck`] verifies and holds to the
//! gear's kit. Each route then proves that the caller reaches the tenant it
//! names, with the check a kit function's route makes in process
//! ([`ProjectAccess::reach`]), and acts as the caller acting there. A route is
//! handed ids and the caller's token, never a proof or a scope: what a gear
//! holds is its own convenience and is never taken on its word.
//!
//! The toolkit's own platform-plane header (`x-toolkit-internal-token`) cannot
//! carry the gear's token on these calls: the gateway refuses a request that
//! presents it beside a bearer (`MIXED_CREDENTIALS`, one plane per request),
//! and these routes need the person's token. So the gear's token travels in
//! Studio's own header, and Studio checks it.

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::{Extension, Router, extract::Query};
use serde::Deserialize;
use serde_json::Value;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_macros::api_dto;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::runtime::{KitObjects, KitScope, ProjectAccess, Refusal};

/// The header a kit gear's platform-plane token travels in on a call to
/// Studio: the projected service-account token its deployment mounts.
pub const GEAR_TOKEN_HEADER: &str = "x-studio-kit-gear-token";

/// `GET`: whether the caller reaches a tenant ([`ProjectAccess::reach`]).
pub const REACH_PATH: &str = "/studio-kits/v1/kit-runtime/reach";
/// `GET`: where a kit applies to a project ([`KitObjects::applies`]).
pub const SCOPE_PATH: &str = "/studio-kits/v1/kit-runtime/scope";
/// `GET`, `PUT`: the project's own object ([`KitObjects::project_object`],
/// [`KitObjects::put_project_object`]).
pub const PROJECT_OBJECT_PATH: &str = "/studio-kits/v1/kit-runtime/project-object";
/// `GET`, `PUT`, `DELETE`: the kit's objects of a type in a project
/// ([`KitObjects::list`], [`KitObjects::upsert`], [`KitObjects::delete`]).
pub const OBJECTS_PATH: &str = "/studio-kits/v1/kit-runtime/objects";
/// `GET`: an organization's projects by a field ([`KitObjects::projects_where`]).
pub const PROJECTS_PATH: &str = "/studio-kits/v1/kit-runtime/projects";

/// Separates the values of `any_of` on [`PROJECTS_PATH`]: a value holds none.
pub const ANY_OF_SEPARATOR: char = ',';

/// The `permission_denied` reason when a request carries no gear's
/// platform-plane token Studio verified.
pub const KIT_GEAR_UNVERIFIED: &str = "KIT_GEAR_UNVERIFIED";
/// The `permission_denied` reason when a gear acts for a kit that is not the
/// one it runs for.
pub const KIT_GEAR_OTHER_KIT: &str = "KIT_GEAR_OTHER_KIT";

/// Studio's check of the kit gear that calls one of these routes.
///
/// `token` is the gear's platform-plane token as [`GEAR_TOKEN_HEADER`]
/// carried it (`None` when the request carried none). The check verifies it,
/// maps the gear to the kit that runs it, and, where the route acts for a
/// kit (`kit`), holds that kit to the gear's own. A refusal is the REST
/// answer. Studio's kit egress check (studio-kits §3.23 step 6) answers it;
/// until then Studio refuses every request.
#[async_trait]
pub trait KitGearCheck: Send + Sync + 'static {
    async fn admit(&self, token: Option<&str>, kit: Option<&str>) -> Result<(), CanonicalError>;
}

/// What the routes act through: the in-process ports, the gear check, and
/// how a refusal is answered (studio-kits' own answer).
#[derive(Clone)]
pub struct Served {
    pub objects: Arc<dyn KitObjects>,
    pub access: Arc<dyn ProjectAccess>,
    pub gears: Arc<dyn KitGearCheck>,
    pub refused: fn(Refusal) -> CanonicalError,
}

impl Served {
    /// The calling gear, admitted for `kit` (or for no kit in particular).
    async fn admit(&self, headers: &HeaderMap, kit: Option<&str>) -> Result<(), CanonicalError> {
        let token = headers
            .get(GEAR_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|t| !t.is_empty());
        self.gears.admit(token, kit).await
    }

    /// Where `kit` applies to `project`, once the caller is shown to reach
    /// it: the in-process scope, the caller acting there.
    async fn scope(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<Option<KitScope>, CanonicalError> {
        let reached = self.access.reach(ctx, project).await?;
        self.objects
            .applies(reached.acting(), project, kit)
            .await
            .map_err(self.refused)
    }

    /// [`Self::scope`], refused with `KIT_NOT_INSTALLED` where the kit does
    /// not apply.
    async fn applied(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<KitScope, CanonicalError> {
        self.scope(ctx, project, kit)
            .await?
            .ok_or_else(|| (self.refused)(Refusal::KitNotInstalled(kit.to_owned())))
    }
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// Studio's word that the caller reaches a tenant.
#[derive(Debug, Clone)]
#[api_dto(request, response)]
pub struct KitRuntimeReachDto {
    /// The tenant reached: the one asked for.
    pub tenant_id: String,
    /// The subject that reaches it: the caller's own.
    pub subject_id: String,
}

/// Where a kit applies to a project, for the caller.
#[derive(Debug, Clone)]
#[api_dto(request, response)]
pub struct KitRuntimeScopeDto {
    /// The kit applies to the project (a base kit, the organization's or the
    /// project's own); everything else is about the project when it does.
    pub applies: bool,
    pub kit: String,
    pub project_id: String,
    /// The organization the project belongs to; absent where the kit does
    /// not apply.
    pub organization_id: Option<String>,
}

/// The project's own object, whole; absent when it has none yet.
#[derive(Debug, Clone)]
#[api_dto(request, response)]
pub struct KitRuntimeObjectDto {
    pub payload: Option<Value>,
}

/// An object written whole.
#[derive(Debug, Clone)]
#[api_dto(request, response)]
pub struct KitRuntimePayloadDto {
    pub payload: Value,
}

/// One of a kit's objects in a project.
#[derive(Debug, Clone)]
#[api_dto(request, response)]
pub struct KitRuntimeObjectRowDto {
    /// The id the store gave it: what a delete names.
    pub instance_id: String,
    pub payload: Value,
}

/// A kit's objects of one type in a project, in no particular order.
#[derive(Debug, Clone)]
#[api_dto(request, response)]
pub struct KitRuntimeObjectListDto {
    pub items: Vec<KitRuntimeObjectRowDto>,
    pub total: u32,
}

/// An organization's project objects whose field holds one of the values.
#[derive(Debug, Clone)]
#[api_dto(request, response)]
pub struct KitRuntimeProjectListDto {
    /// The kit applies to the organization; the list is empty when it does
    /// not.
    pub applies: bool,
    /// Each project's object whole, its project's id in `tenant_id`.
    pub items: Vec<Value>,
    pub total: u32,
}

#[derive(Debug, Deserialize)]
struct ReachQuery {
    tenant_id: Uuid,
}

#[derive(Debug, Deserialize)]
struct KitProjectQuery {
    kit: String,
    project_id: Uuid,
}

#[derive(Debug, Deserialize)]
struct KitTypeQuery {
    kit: String,
    project_id: Uuid,
    type_name: String,
}

#[derive(Debug, Deserialize)]
struct KitKeyQuery {
    kit: String,
    project_id: Uuid,
    type_name: String,
    key: String,
}

#[derive(Debug, Deserialize)]
struct KitInstanceQuery {
    kit: String,
    project_id: Uuid,
    instance_id: String,
}

#[derive(Debug, Deserialize)]
struct KitProjectsQuery {
    kit: String,
    organization_id: Uuid,
    field: String,
    #[serde(default)]
    any_of: String,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

async fn resolve_reach(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<ReachQuery>,
) -> ApiResult<JsonBody<KitRuntimeReachDto>> {
    s.admit(&headers, None).await?;
    let reached = s.access.reach(&ctx, q.tenant_id).await?;
    Ok(Json(KitRuntimeReachDto {
        tenant_id: reached.tenant().to_string(),
        subject_id: reached.caller().subject_id().to_string(),
    }))
}

async fn get_scope(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<KitProjectQuery>,
) -> ApiResult<JsonBody<KitRuntimeScopeDto>> {
    s.admit(&headers, Some(&q.kit)).await?;
    let scope = s.scope(&ctx, q.project_id, &q.kit).await?;
    Ok(Json(KitRuntimeScopeDto {
        applies: scope.is_some(),
        kit: q.kit,
        project_id: q.project_id.to_string(),
        organization_id: scope.map(|s| s.organization().to_string()),
    }))
}

async fn get_project_object(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<KitProjectQuery>,
) -> ApiResult<JsonBody<KitRuntimeObjectDto>> {
    s.admit(&headers, Some(&q.kit)).await?;
    let scope = s.applied(&ctx, q.project_id, &q.kit).await?;
    let payload = s.objects.project_object(&scope).await.map_err(s.refused)?;
    Ok(Json(KitRuntimeObjectDto { payload }))
}

async fn update_project_object(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<KitProjectQuery>,
    Json(body): Json<KitRuntimePayloadDto>,
) -> ApiResult<StatusCode> {
    s.admit(&headers, Some(&q.kit)).await?;
    let scope = s.applied(&ctx, q.project_id, &q.kit).await?;
    s.objects
        .put_project_object(&scope, body.payload)
        .await
        .map_err(s.refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_objects(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<KitTypeQuery>,
) -> ApiResult<JsonBody<KitRuntimeObjectListDto>> {
    s.admit(&headers, Some(&q.kit)).await?;
    let scope = s.applied(&ctx, q.project_id, &q.kit).await?;
    let items: Vec<KitRuntimeObjectRowDto> = s
        .objects
        .list(&scope, &q.type_name)
        .await
        .map_err(s.refused)?
        .into_iter()
        .map(|o| KitRuntimeObjectRowDto {
            instance_id: o.instance_id,
            payload: o.payload,
        })
        .collect();
    let total = count(items.len());
    Ok(Json(KitRuntimeObjectListDto { items, total }))
}

async fn upsert_object(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<KitKeyQuery>,
    Json(body): Json<KitRuntimePayloadDto>,
) -> ApiResult<StatusCode> {
    s.admit(&headers, Some(&q.kit)).await?;
    let scope = s.applied(&ctx, q.project_id, &q.kit).await?;
    s.objects
        .upsert(&scope, &q.type_name, &q.key, body.payload)
        .await
        .map_err(s.refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_object(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<KitInstanceQuery>,
) -> ApiResult<StatusCode> {
    s.admit(&headers, Some(&q.kit)).await?;
    let scope = s.applied(&ctx, q.project_id, &q.kit).await?;
    s.objects
        .delete(&scope, &q.instance_id)
        .await
        .map_err(s.refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_projects(
    Extension(ctx): Extension<SecurityContext>,
    Extension(s): Extension<Served>,
    headers: HeaderMap,
    Query(q): Query<KitProjectsQuery>,
) -> ApiResult<JsonBody<KitRuntimeProjectListDto>> {
    s.admit(&headers, Some(&q.kit)).await?;
    let reached = s.access.reach(&ctx, q.organization_id).await?;
    let any_of: Vec<String> = q
        .any_of
        .split(ANY_OF_SEPARATOR)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect();
    let rows = s
        .objects
        .projects_where(&reached, &q.kit, &q.field, &any_of)
        .await
        .map_err(s.refused)?;
    let applies = rows.is_some();
    let items = rows.unwrap_or_default();
    let total = count(items.len());
    Ok(Json(KitRuntimeProjectListDto {
        applies,
        items,
        total,
    }))
}

/// The kit-runtime port's routes, served through `served`. Studio mounts
/// them on studio-kits; a test mounts them over its own ports.
pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    served: Served,
) -> Router {
    router = OperationBuilder::get("/studio-kits/v1/kit-runtime/reach")
        .operation_id("studio_kits.resolve_kit_runtime_reach")
        .summary("Whether the caller reaches a tenant (a kit gear out of process)")
        .description(
            "For a kit gear running beside Studio, with the person's token and the gear's \
             platform-plane token (`x-studio-kit-gear-token`), which Studio verifies first (403 \
             `KIT_GEAR_UNVERIFIED`). Answers the tenant and the subject when the caller reaches \
             the tenant, as a kit function's route checks it in process; 404 otherwise. What the \
             gear makes of the answer is its own: every other route here checks again.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "tenant_id",
            true,
            "The tenant: an organization, a workspace or a project",
            "string",
        )
        .handler(resolve_reach)
        .json_response_with_schema::<KitRuntimeReachDto>(openapi, StatusCode::OK, "Reached")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/kit-runtime/scope")
        .operation_id("studio_kits.get_kit_runtime_scope")
        .summary("Where a kit applies to a project (a kit gear out of process)")
        .description(
            "For a kit gear running beside Studio, for its own kit only (403 `KIT_GEAR_OTHER_KIT`). \
             Once the caller is shown to reach the project (404 otherwise), whether the kit \
             applies there and the project's organization; the organization's model is brought \
             in step with its kits first.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("kit", true, "The kit, by slug: the calling gear's", "string")
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_scope)
        .json_response_with_schema::<KitRuntimeScopeDto>(openapi, StatusCode::OK, "The scope")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/kit-runtime/project-object")
        .operation_id("studio_kits.get_kit_runtime_project_object")
        .summary("A project's own object, as a kit gear out of process reads it")
        .description(
            "For a kit gear running beside Studio, for its own kit only. The project's object \
             whole, its kit's fields included, read as the caller; `payload` is absent when it \
             has none yet. 400 `KIT_NOT_INSTALLED` where the kit does not apply to the project.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "kit",
            true,
            "The kit, by slug: the calling gear's",
            "string",
        )
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_project_object)
        .json_response_with_schema::<KitRuntimeObjectDto>(openapi, StatusCode::OK, "The object")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-kits/v1/kit-runtime/project-object")
        .operation_id("studio_kits.update_kit_runtime_project_object")
        .summary("Write a project's own object, as a kit gear out of process")
        .description(
            "For a kit gear running beside Studio, for its own kit only. Writes the project's \
             object whole, as the caller: the PDP's `domain.edit` decides (403 \
             `DOMAIN_EDIT_REQUIRED`). 400 `KIT_NOT_INSTALLED` where the kit does not apply.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "kit",
            true,
            "The kit, by slug: the calling gear's",
            "string",
        )
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<KitRuntimePayloadDto>(openapi, "The object, whole")
        .handler(update_project_object)
        .no_content_response(StatusCode::NO_CONTENT, "Written")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/kit-runtime/objects")
        .operation_id("studio_kits.list_kit_runtime_objects")
        .summary("A kit's objects of one type in a project (a kit gear out of process)")
        .description(
            "For a kit gear running beside Studio, for its own kit only. Every object of the \
             kit's type `type_name` (its name in the kit's overlay) in the project, read as the \
             caller, in no particular order. 400 `KIT_NOT_INSTALLED` where the kit does not \
             apply.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "kit",
            true,
            "The kit, by slug: the calling gear's",
            "string",
        )
        .query_param_typed("project_id", true, "The project", "string")
        .query_param_typed(
            "type_name",
            true,
            "The type, by its name in the kit's overlay",
            "string",
        )
        .handler(list_objects)
        .json_response_with_schema::<KitRuntimeObjectListDto>(
            openapi,
            StatusCode::OK,
            "The objects",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-kits/v1/kit-runtime/objects")
        .operation_id("studio_kits.upsert_kit_runtime_object")
        .summary("Create or replace a kit's object in a project (a kit gear out of process)")
        .description(
            "For a kit gear running beside Studio, for its own kit only. Writes the object of the \
             kit's type `type_name` keyed `key` in the project whole, as the caller: the PDP's \
             `domain.edit` decides (403 `DOMAIN_EDIT_REQUIRED`). 400 `KIT_NOT_INSTALLED` where \
             the kit does not apply.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "kit",
            true,
            "The kit, by slug: the calling gear's",
            "string",
        )
        .query_param_typed("project_id", true, "The project", "string")
        .query_param_typed(
            "type_name",
            true,
            "The type, by its name in the kit's overlay",
            "string",
        )
        .query_param_typed("key", true, "The object's key within the type", "string")
        .json_request::<KitRuntimePayloadDto>(openapi, "The object, whole")
        .handler(upsert_object)
        .no_content_response(StatusCode::NO_CONTENT, "Written")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-kits/v1/kit-runtime/objects")
        .operation_id("studio_kits.delete_kit_runtime_object")
        .summary("Delete a kit's object in a project (a kit gear out of process)")
        .description(
            "For a kit gear running beside Studio, for its own kit only. Deletes the object \
             `instance_id` (as the objects list names it), as the caller: the PDP's \
             `domain.edit` decides (403 `DOMAIN_EDIT_REQUIRED`). 400 `KIT_NOT_INSTALLED` where \
             the kit does not apply.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "kit",
            true,
            "The kit, by slug: the calling gear's",
            "string",
        )
        .query_param_typed("project_id", true, "The project", "string")
        .query_param_typed(
            "instance_id",
            true,
            "The object, as the objects list names it",
            "string",
        )
        .handler(delete_object)
        .no_content_response(StatusCode::NO_CONTENT, "Deleted")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/kit-runtime/projects")
        .operation_id("studio_kits.list_kit_runtime_projects")
        .summary("An organization's projects by a kit's field (a kit gear out of process)")
        .description(
            "For a kit gear running beside Studio, for its own kit only. Once the caller is shown \
             to reach the organization (404 otherwise), every project object whose `field` (one \
             the kit brings to the project) holds one of `any_of` (comma-separated), each whole, \
             its project's id in `tenant_id`. `applies` is false, and the list empty, where the \
             kit does not apply to the organization.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "kit",
            true,
            "The kit, by slug: the calling gear's",
            "string",
        )
        .query_param_typed("organization_id", true, "The organization", "string")
        .query_param_typed(
            "field",
            true,
            "The field the kit brings to the project",
            "string",
        )
        .query_param_typed(
            "any_of",
            false,
            "The values the field may hold, comma-separated",
            "string",
        )
        .handler(list_projects)
        .json_response_with_schema::<KitRuntimeProjectListDto>(
            openapi,
            StatusCode::OK,
            "The projects",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(served))
}

/// Studio's routes over a test's own ports, on a port of this machine: what
/// a kit gear's tests call its remote ports against (a kit crate's tests
/// with `test-support`).
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use std::sync::Arc;

    use async_trait::async_trait;
    use axum::Router;
    use axum::extract::{Request, State};
    use axum::http::header::AUTHORIZATION;
    use axum::middleware::{Next, from_fn_with_state};
    use axum::response::Response;
    use toolkit::api::OpenApiRegistryImpl;
    use toolkit::api::canonical_prelude::*;
    use toolkit_security::SecurityContext;

    use super::{KIT_GEAR_OTHER_KIT, KIT_GEAR_UNVERIFIED, KitGearCheck, Served, register_routes};

    #[resource_error(gts_id!("cf.studio.kits.registry.v1~"))]
    struct TestGearError;

    /// Who a bearer token is, as the gateway answers it in Studio: `None`
    /// is a 401.
    pub type Authenticate = Arc<dyn Fn(&str) -> Option<SecurityContext> + Send + Sync>;

    /// The gears a test admits: each gear token with the kit it runs for.
    pub struct GearTokens(pub Vec<(String, String)>);

    #[async_trait]
    impl KitGearCheck for GearTokens {
        async fn admit(
            &self,
            token: Option<&str>,
            kit: Option<&str>,
        ) -> Result<(), CanonicalError> {
            let Some((_, own)) = self.0.iter().find(|(t, _)| Some(t.as_str()) == token) else {
                return Err(TestGearError::permission_denied()
                    .with_reason(KIT_GEAR_UNVERIFIED)
                    .create());
            };
            match kit {
                Some(kit) if kit != own => Err(TestGearError::permission_denied()
                    .with_reason(KIT_GEAR_OTHER_KIT)
                    .create()),
                _ => Ok(()),
            }
        }
    }

    async fn authenticated(
        State(authenticate): State<Authenticate>,
        mut request: Request,
        next: Next,
    ) -> Response {
        let ctx = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .and_then(|token| authenticate(token));
        match ctx {
            Some(ctx) => {
                request.extensions_mut().insert(ctx);
                next.run(request).await
            }
            None => CanonicalError::unauthenticated()
                .with_reason("MISSING_BEARER")
                .create()
                .into_response(),
        }
    }

    /// Serve the routes over `served` on `127.0.0.1`, each request's caller
    /// as `authenticate` says; the API's URL (no prefix).
    pub async fn serve(served: Served, authenticate: Authenticate) -> std::io::Result<String> {
        let registry = OpenApiRegistryImpl::new();
        let router = register_routes(Router::new(), &registry, served)
            .layer(from_fn_with_state(authenticate, authenticated));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(format!("http://{address}"))
    }
}

#[cfg(test)]
#[path = "runtime_api_tests.rs"]
pub(crate) mod tests;
