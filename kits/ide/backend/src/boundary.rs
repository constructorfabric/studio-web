//! An organization's IDE boundary policy (#1146).
//!
//! The installation's policy (its edition's values) is the ceiling; an
//! organization's administrator may only narrow it: take commands, file
//! kinds and the terminal away, add protected paths, switch the boundary on
//! and lock it, keep fewer of the agent's tools and of the environments
//! deploys may go to (#1303) ([`studio_kit_ports::ide_boundary::narrow`]). The narrowing is
//! kept on the organization, as a document only this gear writes, and read by
//! the core when it launches a session ([`OrganizationBoundary`]); the session
//! gets the joined policy and the IDE applies it, deciding nothing.
//!
//! - `GET /studio-theia/v1/boundary-policy`: the ceiling, the organization's
//!   narrowing and the policy its sessions get;
//! - `PUT /studio-theia/v1/boundary-policy`: an administrator (`access.manage`)
//!   sets or drops the narrowing; gated in the organization's audit.

use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::Query;
use axum::{Extension, Router};
use serde_json::{Value, json};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::ide_boundary::{
    BoundaryCeiling, DEPLOY_TARGETS, OrganizationBoundary, TOOLS, checked_narrowing, narrow,
};
use studio_kit_ports::reach::{NotReached, Reached};
use studio_kit_ports::records::{KitRecords, RecordConflict};

/// The gear that keeps the narrowing.
const GEAR: &str = "studio-theia";

/// The metadata type the narrowing is kept under, on the organization.
pub const BOUNDARY_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.theia.boundary_policy.v1~";

// Only this gear writes it; the PDP refuses a caller's own write.
inventory::submit! {
    studio_kit_ports::access::GearHeldMetadata {
        gear: GEAR,
        type_ids: &[BOUNDARY_METADATA_TYPE],
    }
}

// A deployment's profile declares it (the kit's config files' `types:`).
inventory::submit! {
    studio_kit_ports::gts_inventory::ProfileDeclaredType {
        gear: GEAR,
        type_id: BOUNDARY_METADATA_TYPE,
    }
}

/// To read the policy: what opens the IDE.
const VIEW_PRIVILEGE: &str = "session.open";
/// To change it: who decides who may see what.
const MANAGE_PRIVILEGE: &str = "access.manage";

/// An administrator changed the organization's narrowing of the IDE
/// boundary: it changes what a session's agent may do, so it is gated.
const BOUNDARY_UPDATED: &str = "ide_boundary.updated";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: BOUNDARY_UPDATED,
        gate: studio_kit_ports::audit::Gate::Gated,
        routes: &["PUT /studio-theia/v1/boundary-policy"],
        detail: &["narrowing"],
        summary: "An administrator set or dropped the organization's narrowing of the IDE boundary policy.",
    }
}

/// How many times a write that raced another is redone.
const WRITE_ATTEMPTS: usize = 4;

fn records(hub: &ClientHub) -> anyhow::Result<Arc<dyn KitRecords>> {
    hub.get::<dyn KitRecords>()
        .map_err(|_| anyhow::anyhow!("the kits' records are not available"))
}

/// The organization's narrowing and its document's version.
async fn load(
    records: &dyn KitRecords,
    at: &Reached,
) -> anyhow::Result<(Option<Value>, Option<i64>)> {
    let Some(row) = records
        .load(GEAR, at, at.tenant(), BOUNDARY_METADATA_TYPE)
        .await?
    else {
        return Ok((None, None));
    };
    let narrowing = row
        .value
        .get("narrowing")
        .filter(|n| n.is_object())
        .cloned();
    Ok((narrowing, Some(row.version)))
}

/// The narrowing as the core reads it at a session's launch.
pub struct KeptBoundary {
    hub: Arc<ClientHub>,
}

impl KeptBoundary {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self { hub }
    }
}

#[async_trait]
impl OrganizationBoundary for KeptBoundary {
    async fn settings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> anyhow::Result<Option<Value>> {
        let at = match studio_kit_ports::reach::reach_organization_of(&self.hub, ctx, workspace_id)
            .await
        {
            Ok(at) => at,
            Err(NotReached::Refused(_)) => {
                anyhow::bail!("the caller does not reach workspace {workspace_id}")
            }
            Err(NotReached::Unavailable(why)) => anyhow::bail!("{why}"),
        };
        let records = records(&self.hub)?;
        Ok(load(records.as_ref(), &at).await?.0)
    }
}

/* ── REST ── */

/// Errors about an organization's IDE boundary policy.
#[resource_error(gts_id!("cf.studio.theia.boundary_policy.v1~"))]
pub struct BoundaryPolicyError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// What the routes need.
#[derive(Clone)]
pub struct BoundaryRoutes {
    pub hub: Arc<ClientHub>,
    pub authority: Option<Arc<dyn studio_kit_ports::org::OrgAuthority>>,
    pub audit: studio_kit_ports::audit::Audit,
}

/// One boundary policy, or a narrowing of one: a field left out of a
/// narrowing keeps the installation's.
#[derive(Debug, Clone, Default)]
#[toolkit_macros::api_dto(request, response)]
pub struct BoundaryPolicyFields {
    /// Whether a member who never chose starts with the boundary on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The member cannot turn it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    /// Shell commands the agent keeps, as `*` globs over the whole command line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_allow: Option<Vec<String>>,
    /// Workspace paths the agent cannot change (`*` globs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected_paths: Option<Vec<String>>,
    /// File extensions "text files only" leaves visible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_files: Option<Vec<String>>,
    /// Whether the terminal stays available while the boundary is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<bool>,
    /// The agent's tools it may call (`*` globs over the tool's name, an MCP
    /// server's `server_tool` included); absent, no list limits them (#1303).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    /// The environments the organization's projects may be deployed to
    /// (`*` globs over the environment's name), whoever asks; absent, no list
    /// limits them (#1303).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy_targets: Option<Vec<String>>,
}

impl BoundaryPolicyFields {
    /// As the IDE and the port read a policy (camelCase).
    fn to_policy(&self) -> Value {
        let mut out = serde_json::Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                out.insert(key.to_owned(), value);
            }
        };
        put("enabled", self.enabled.map(Value::Bool));
        put("locked", self.locked.map(Value::Bool));
        put("shellAllow", self.shell_allow.clone().map(|v| json!(v)));
        put(
            "protectedPaths",
            self.protected_paths.clone().map(|v| json!(v)),
        );
        put("textFiles", self.text_files.clone().map(|v| json!(v)));
        put("terminal", self.terminal.map(Value::Bool));
        put(TOOLS, self.tools.clone().map(|v| json!(v)));
        put(
            DEPLOY_TARGETS,
            self.deploy_targets.clone().map(|v| json!(v)),
        );
        Value::Object(out)
    }

    fn of_policy(policy: &Value) -> Self {
        let list = |key: &str| {
            policy.get(key).and_then(Value::as_array).map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
        };
        Self {
            enabled: policy.get("enabled").and_then(Value::as_bool),
            locked: policy.get("locked").and_then(Value::as_bool),
            shell_allow: list("shellAllow"),
            protected_paths: list("protectedPaths"),
            text_files: list("textFiles"),
            terminal: policy.get("terminal").and_then(Value::as_bool),
            tools: list(TOOLS),
            deploy_targets: list(DEPLOY_TARGETS),
        }
    }
}

/// An organization's IDE boundary policy.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct BoundaryPolicyDto {
    pub organization_id: Uuid,
    /// The installation's policy, the ceiling; absent when it has none.
    pub ceiling: Option<BoundaryPolicyFields>,
    /// What the organization's administrators narrowed; absent when nothing.
    pub narrowing: Option<BoundaryPolicyFields>,
    /// The policy the organization's sessions get; absent for no boundary.
    pub effective: Option<BoundaryPolicyFields>,
}

/// Set or drop the organization's narrowing.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct UpdateBoundaryPolicyRequest {
    /// The organization; the caller's own when absent.
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    /// The narrowing; absent or null drops it.
    #[serde(default)]
    pub narrowing: Option<BoundaryPolicyFields>,
}

/// `?organization_id=`: the organization; the caller's own when absent.
#[derive(Debug, serde::Deserialize)]
struct OrganizationQuery {
    organization_id: Option<Uuid>,
}

fn ceiling(hub: &ClientHub) -> Option<Value> {
    hub.get::<dyn BoundaryCeiling>()
        .ok()
        .and_then(|c| c.ceiling())
}

fn dto(
    organization_id: Uuid,
    ceiling: Option<Value>,
    narrowing: Option<Value>,
) -> BoundaryPolicyDto {
    let effective = narrow(ceiling.as_ref(), narrowing.as_ref());
    BoundaryPolicyDto {
        organization_id,
        ceiling: ceiling.as_ref().map(BoundaryPolicyFields::of_policy),
        narrowing: narrowing.as_ref().map(BoundaryPolicyFields::of_policy),
        effective: effective.as_ref().map(BoundaryPolicyFields::of_policy),
    }
}

/// The organization the caller is shown to reach, and that they hold
/// `privilege` in it.
async fn reached(
    routes: &BoundaryRoutes,
    ctx: &SecurityContext,
    organization_id: Option<Uuid>,
    privilege: &str,
    manage: bool,
) -> ApiResult<Reached> {
    let org = organization_id.unwrap_or_else(|| ctx.subject_tenant_id());
    let at = studio_kit_ports::reach::reach(&routes.hub, ctx, org)
        .await
        .map_err(|e| match e {
            NotReached::Refused(_) => BoundaryPolicyError::not_found("Organization not found")
                .with_resource(org.to_string())
                .create(),
            NotReached::Unavailable(why) => CanonicalError::service_unavailable()
                .with_detail(why)
                .create(),
        })?;
    let Some(authority) = &routes.authority else {
        return Err(CanonicalError::service_unavailable()
            .with_detail(
                "studio-user is not available, so who may see the boundary policy is unknown",
            )
            .create());
    };
    let may = if manage {
        authority.may_administer(ctx, org, privilege).await
    } else {
        authority.may_use(ctx, org, privilege).await
    };
    if !may {
        return Err(BoundaryPolicyError::permission_denied()
            .with_reason("BOUNDARY_POLICY_DENIED")
            .create());
    }
    Ok(at)
}

fn unavailable(e: &anyhow::Error) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(format!("{e:#}"))
        .create()
}

async fn get_boundary_policy(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<BoundaryRoutes>,
    Query(query): Query<OrganizationQuery>,
) -> ApiResult<Json<BoundaryPolicyDto>> {
    let at = reached(&routes, &ctx, query.organization_id, VIEW_PRIVILEGE, false).await?;
    let records = records(&routes.hub).map_err(|e| unavailable(&e))?;
    let (narrowing, _) = load(records.as_ref(), &at)
        .await
        .map_err(|e| unavailable(&e))?;
    Ok(Json(dto(at.tenant(), ceiling(&routes.hub), narrowing)))
}

async fn update_boundary_policy(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<BoundaryRoutes>,
    Json(body): Json<UpdateBoundaryPolicyRequest>,
) -> ApiResult<Json<BoundaryPolicyDto>> {
    let at = reached(&routes, &ctx, body.organization_id, MANAGE_PRIVILEGE, true).await?;
    let narrowing = match &body.narrowing {
        None => None,
        Some(fields) => Some(checked_narrowing(&fields.to_policy()).map_err(|why| {
            BoundaryPolicyError::invalid_argument()
                .with_field_violation("narrowing", why, "INVALID")
                .create()
        })?),
    };
    let records = records(&routes.hub).map_err(|e| unavailable(&e))?;
    let event = studio_kit_ports::audit::AuditEvent::new(&ctx, at.tenant(), GEAR, BOUNDARY_UPDATED)
        .with(json!({ "narrowing": narrowing }));
    let attempt = routes.audit.attempt(&ctx, event).await.map_err(|e| {
        CanonicalError::service_unavailable()
            .with_detail(format!(
                "the audit could not keep the change, so nothing changed: {e}"
            ))
            .create()
    })?;
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        let version = match load(records.as_ref(), &at).await {
            Ok((_, version)) => version,
            Err(e) => {
                last = Some(e);
                break;
            }
        };
        match records
            .save(
                GEAR,
                &at,
                at.tenant(),
                BOUNDARY_METADATA_TYPE,
                json!({ "narrowing": narrowing }),
                version,
            )
            .await
        {
            Ok(()) => {
                attempt.done(json!({ "narrowing": narrowing })).await;
                return Ok(Json(dto(at.tenant(), ceiling(&routes.hub), narrowing)));
            }
            Err(e) if e.downcast_ref::<RecordConflict>().is_some() => last = Some(e),
            Err(e) => {
                last = Some(e);
                break;
            }
        }
    }
    let e = last.unwrap_or_else(|| anyhow::anyhow!("the policy kept changing"));
    attempt.failed(format!("{e:#}")).await;
    Err(unavailable(&e))
}

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    routes: BoundaryRoutes,
) -> Router {
    router = OperationBuilder::get("/studio-theia/v1/boundary-policy")
        .operation_id("studio_theia.get_boundary_policy")
        .summary("Read an organization's IDE boundary policy")
        .description(
            "The installation's boundary policy (the ceiling), what the organization's \
             administrators narrowed of it, and the policy its IDE sessions get (#1146). \
             `?organization_id=` names the organization; the caller's own when absent.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "organization_id",
            false,
            "The organization; the caller's own when absent",
        )
        .handler(get_boundary_policy)
        .json_response_with_schema::<BoundaryPolicyDto>(openapi, StatusCode::OK, "The policy")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-theia/v1/boundary-policy")
        .operation_id("studio_theia.update_boundary_policy")
        .summary("Set or drop an organization's narrowing of the IDE boundary policy")
        .description(
            "An administrator narrows the installation's boundary policy for the \
             organization's IDE sessions: commands, file kinds and the terminal can be \
             taken away, protected paths added, the boundary switched on and locked, \
             the agent's tools and the environments deploys may go to kept fewer \
             (#1303); nothing the installation does not give can be added (#1146). A null \
             narrowing drops it. Applies to sessions started after the change.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<UpdateBoundaryPolicyRequest>(openapi, "The narrowing")
        .handler(update_boundary_policy)
        .json_response_with_schema::<BoundaryPolicyDto>(openapi, StatusCode::OK, "The policy")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(routes))
}

#[cfg(test)]
#[path = "boundary_tests.rs"]
mod tests;
