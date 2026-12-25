//! The limits of reviewed downloads out of an IDE session (#1305): the
//! installation's ceiling and an organization's narrowing of it.
//!
//! The ceiling is the deployment's (the chart's `backend.sessions.transfers`,
//! this gear's `transfers` setting); an organization's administrator
//! (`access.manage`) may only tighten each value, never loosen one, as the
//! IDE boundary policy is narrowed. The narrowing is kept in the
//! organization's transfers document (`super::transfers`), so a request reads
//! its limits and the ledger it counts against in one read.
//!
//! - `GET /studio-theia/v1/transfer-limits`: the ceiling, the narrowing and
//!   the limits that apply;
//! - `PUT /studio-theia/v1/transfer-limits`: set or drop the narrowing; gated
//!   in the organization's audit (`transfer_limits.updated`).

use axum::extract::Query;
use axum::{Extension, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::audit::AuditEvent;

use crate::transfers::{
    GEAR, License, OrganizationQuery, TransferError, TransferRoutes, load, may, not_reached,
    records, update,
};

/// What sets or drops an organization's narrowing.
const MANAGE_PRIVILEGE: &str = "access.manage";
/// What reads the limits: what opens the IDE.
const VIEW_PRIVILEGE: &str = "session.open";

/// An administrator set or dropped the organization's narrowing.
pub const LIMITS_UPDATED: &str = "transfer_limits.updated";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: LIMITS_UPDATED,
        gate: studio_kit_ports::audit::Gate::Gated,
        routes: &["PUT /studio-theia/v1/transfer-limits"],
        detail: &["narrowing"],
        summary: "An administrator tightened, or dropped the tightening of, the organization's limits of downloads out of IDE sessions.",
    }
}

/// The limits of reviewed downloads: the installation's ceiling, or what
/// applies to an organization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferLimits {
    /// The largest file one download carries, in bytes.
    pub max_file_bytes: u64,
    /// Requests one person may make in 24 hours, declined ones included.
    pub daily_count: u64,
    /// Bytes one person may ask for in 24 hours, declined ones left out.
    pub daily_bytes: u64,
    /// How long an approval may be fetched, in hours.
    pub approval_hours: u64,
    /// How long a request is kept, in days.
    pub keep_days: u64,
}

impl Default for TransferLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 20 * 1024 * 1024,
            daily_count: 20,
            daily_bytes: 50 * 1024 * 1024,
            approval_hours: 24,
            keep_days: 30,
        }
    }
}

/// An organization's narrowing, as kept: each value left out keeps the
/// ceiling's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Narrowing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_file_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_hours: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u64>,
}

impl TransferLimits {
    /// What applies under `narrowing`: each value the lower of the two, so a
    /// narrowing never loosens the ceiling.
    pub fn narrowed(self, narrowing: Option<&Narrowing>) -> Self {
        let Some(n) = narrowing else { return self };
        let low = |ceiling: u64, own: Option<u64>| own.map_or(ceiling, |v| v.min(ceiling));
        Self {
            max_file_bytes: low(self.max_file_bytes, n.max_file_bytes),
            daily_count: low(self.daily_count, n.daily_count),
            daily_bytes: low(self.daily_bytes, n.daily_bytes),
            approval_hours: low(self.approval_hours, n.approval_hours),
            keep_days: low(self.keep_days, n.keep_days),
        }
    }

    pub(crate) fn approval_secs(self) -> i64 {
        i64::try_from(self.approval_hours.saturating_mul(3600)).unwrap_or(i64::MAX)
    }

    pub(crate) fn keep_secs(self) -> i64 {
        i64::try_from(self.keep_days.saturating_mul(24 * 3600)).unwrap_or(i64::MAX)
    }
}

/// Values of the limits, each left out where it says nothing.
#[derive(Debug, Clone, Default)]
#[toolkit_macros::api_dto(request, response)]
pub struct TransferLimitsFields {
    /// The largest file one download carries, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_file_bytes: Option<u64>,
    /// Requests one person may make in 24 hours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_count: Option<u64>,
    /// Bytes one person may ask for in 24 hours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_bytes: Option<u64>,
    /// How long an approval may be fetched, in hours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_hours: Option<u64>,
    /// How long a request is kept, in days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u64>,
}

impl TransferLimitsFields {
    fn of_limits(l: TransferLimits) -> Self {
        Self {
            max_file_bytes: Some(l.max_file_bytes),
            daily_count: Some(l.daily_count),
            daily_bytes: Some(l.daily_bytes),
            approval_hours: Some(l.approval_hours),
            keep_days: Some(l.keep_days),
        }
    }

    fn of_narrowing(n: &Narrowing) -> Self {
        Self {
            max_file_bytes: n.max_file_bytes,
            daily_count: n.daily_count,
            daily_bytes: n.daily_bytes,
            approval_hours: n.approval_hours,
            keep_days: n.keep_days,
        }
    }

    fn to_narrowing(&self) -> Narrowing {
        Narrowing {
            max_file_bytes: self.max_file_bytes,
            daily_count: self.daily_count,
            daily_bytes: self.daily_bytes,
            approval_hours: self.approval_hours,
            keep_days: self.keep_days,
        }
    }
}

/// An organization's limits of downloads out of its IDE sessions.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct TransferLimitsDto {
    pub organization_id: Uuid,
    /// The installation's limits: the ceiling.
    pub ceiling: TransferLimitsFields,
    /// What the organization's administrators tightened; absent when nothing.
    pub narrowing: Option<TransferLimitsFields>,
    /// The limits its downloads get.
    pub effective: TransferLimitsFields,
}

/// Set or drop the organization's narrowing.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct UpdateTransferLimitsRequest {
    /// The organization; the caller's own when absent.
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    /// The narrowing; absent or null drops it. A value above the ceiling
    /// is refused: an organization only tightens.
    #[serde(default)]
    pub narrowing: Option<TransferLimitsFields>,
}

fn dto(org: Uuid, ceiling: TransferLimits, narrowing: Option<&Narrowing>) -> TransferLimitsDto {
    TransferLimitsDto {
        organization_id: org,
        ceiling: TransferLimitsFields::of_limits(ceiling),
        narrowing: narrowing.map(TransferLimitsFields::of_narrowing),
        effective: TransferLimitsFields::of_limits(ceiling.narrowed(narrowing)),
    }
}

/// The first value of `n` above the ceiling, by its field name.
fn above_ceiling(n: &Narrowing, c: TransferLimits) -> Option<&'static str> {
    [
        ("max_file_bytes", n.max_file_bytes, c.max_file_bytes),
        ("daily_count", n.daily_count, c.daily_count),
        ("daily_bytes", n.daily_bytes, c.daily_bytes),
        ("approval_hours", n.approval_hours, c.approval_hours),
        ("keep_days", n.keep_days, c.keep_days),
    ]
    .into_iter()
    .find(|(_, own, ceiling)| own.is_some_and(|v| v > *ceiling))
    .map(|(name, _, _)| name)
}

async fn get_transfer_limits(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    Query(query): Query<OrganizationQuery>,
) -> ApiResult<Json<TransferLimitsDto>> {
    let org = query
        .organization_id
        .unwrap_or_else(|| ctx.subject_tenant_id());
    let at = studio_kit_ports::reach::reach(&routes.hub, &ctx, org)
        .await
        .map_err(|e| not_reached(e, org))?;
    if !may(&routes, &ctx, at.tenant(), VIEW_PRIVILEGE, false).await? {
        return Err(TransferError::permission_denied()
            .with_reason("TRANSFER_LIMITS_DENIED")
            .create());
    }
    let records = records(&routes.hub)?;
    let (ledger, _) = load(records.as_ref(), &at).await?;
    Ok(Json(dto(
        at.tenant(),
        routes.ceiling,
        ledger.narrowing.as_ref(),
    )))
}

async fn update_transfer_limits(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    Json(body): Json<UpdateTransferLimitsRequest>,
) -> ApiResult<Json<TransferLimitsDto>> {
    let org = body
        .organization_id
        .unwrap_or_else(|| ctx.subject_tenant_id());
    let at = studio_kit_ports::reach::reach(&routes.hub, &ctx, org)
        .await
        .map_err(|e| not_reached(e, org))?;
    if !may(&routes, &ctx, at.tenant(), MANAGE_PRIVILEGE, true).await? {
        return Err(TransferError::permission_denied()
            .with_reason("TRANSFER_LIMITS_DENIED")
            .create());
    }
    let narrowing = body
        .narrowing
        .as_ref()
        .map(TransferLimitsFields::to_narrowing);
    if let Some(field) = narrowing
        .as_ref()
        .and_then(|n| above_ceiling(n, routes.ceiling))
    {
        return Err(TransferError::invalid_argument()
            .with_field_violation(
                field,
                "above the installation's limit: an organization only tightens it",
                "ABOVE_CEILING",
            )
            .create());
    }
    let event = AuditEvent::new(&ctx, at.tenant(), GEAR, LIMITS_UPDATED)
        .with(json!({ "narrowing": narrowing }));
    let attempt = routes.audit.attempt(&ctx, event).await.map_err(|e| {
        CanonicalError::service_unavailable()
            .with_detail(format!(
                "the audit could not keep the change, so nothing changed: {e}"
            ))
            .create()
    })?;
    let records = records(&routes.hub)?;
    let kept = update(records.as_ref(), &at, routes.ceiling, |ledger| {
        ledger.narrowing = narrowing;
        Ok(())
    })
    .await;
    match kept {
        Ok(()) => {
            attempt.done(json!({ "narrowing": narrowing })).await;
            Ok(Json(dto(at.tenant(), routes.ceiling, narrowing.as_ref())))
        }
        Err(e) => {
            attempt.failed(e.to_string()).await;
            Err(e)
        }
    }
}

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    routes: TransferRoutes,
) -> Router {
    router = OperationBuilder::get("/studio-theia/v1/transfer-limits")
        .operation_id("studio_theia.get_transfer_limits")
        .summary("Read an organization's limits of downloads out of IDE sessions")
        .description(
            "The installation's limits (the ceiling), what the organization's administrators \
             tightened of them, and the limits its downloads get (#1305). `?organization_id=` \
             names the organization; the caller's own when absent. Needs `session.open`.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "organization_id",
            false,
            "The organization; the caller's own when absent",
        )
        .handler(get_transfer_limits)
        .json_response_with_schema::<TransferLimitsDto>(openapi, StatusCode::OK, "The limits")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-theia/v1/transfer-limits")
        .operation_id("studio_theia.update_transfer_limits")
        .summary("Tighten an organization's limits of downloads out of IDE sessions")
        .description(
            "An administrator (`access.manage`) tightens the installation's limits for the \
             organization: the largest file, the requests and bytes per person and day, how \
             long an approval holds, how long requests are kept. A value above the \
             installation's is refused (400 `ABOVE_CEILING`); a null narrowing drops it. \
             Gated in the organization's audit.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<UpdateTransferLimitsRequest>(openapi, "The narrowing")
        .handler(update_transfer_limits)
        .json_response_with_schema::<TransferLimitsDto>(openapi, StatusCode::OK, "The limits")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(routes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrowing_only_tightens() {
        let ceiling = TransferLimits::default();
        let n = Narrowing {
            daily_count: Some(5),
            keep_days: Some(400),
            ..Narrowing::default()
        };
        let applied = ceiling.narrowed(Some(&n));
        assert_eq!(applied.daily_count, 5);
        assert_eq!(applied.keep_days, ceiling.keep_days);
        assert_eq!(applied.max_file_bytes, ceiling.max_file_bytes);
        assert_eq!(above_ceiling(&n, ceiling), Some("keep_days"));
        assert_eq!(ceiling.narrowed(None), ceiling);
    }
}
