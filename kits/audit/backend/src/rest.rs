//! The audit's REST surface: `GET /studio-audit/v1/status` so far (ADR-0092
//! D14); reading, verifying and exporting come in later steps of §3.26.

use std::sync::Arc;

use axum::{Extension, Router};
use studio_kit_ports::audit;
use studio_kit_ports::composition;
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use time::format_description::well_known::Rfc3339;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;

use crate::buffer::Buffer;
use crate::store::Store;

/// Errors of the audit's routes.
#[resource_error(gts_id!("cf.studio.audit.trail.v1~"))]
pub struct StudioAuditError;

/// `PLATFORM_ADMIN_REQUIRED`: the audit's state is the platform's to read.
pub const PLATFORM_ADMIN_REQUIRED: &str = "PLATFORM_ADMIN_REQUIRED";

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// What the status route reads.
pub struct Status {
    pub hub: Arc<ClientHub>,
    /// `None` without a database: nothing is kept.
    pub store: Option<Arc<Store>>,
    pub buffer: Option<Arc<Buffer>>,
}

/// Whether the audit keeps what the gears give it, now.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditStatusDto {
    /// Whether an audit recorder is on the ClientHub: every gear's events
    /// reach one. `false` with no database, or with the kit switched off.
    pub recording: bool,
    /// The store: `ok` (it answered just now), `unavailable` (it did not;
    /// see `last_error`) or `none` (no database is configured for the gear).
    pub store: String,
    /// Whether this deployment's edition guarantees the audit: a gated
    /// action whose event is not kept is then refused (`AUDIT_UNAVAILABLE`).
    pub guaranteed: bool,
    /// Noted events waiting in the buffer, and its bound.
    pub buffered: u64,
    pub buffer_capacity: u64,
    /// Noted events kept since the gear started.
    pub kept_total: u64,
    /// Noted events dropped since the gear started (the buffer full, or the
    /// store down past the retry window); each organization's count is in
    /// its trail as `audit.events_dropped`.
    pub dropped_total: u64,
    /// Events a gear could not hand over or have kept, as this process
    /// counted them (the handle's count).
    pub not_kept_total: u64,
    /// When the store last kept something (RFC 3339), if it has.
    pub last_kept_at: Option<String>,
    /// Why the last write failed, until one succeeds.
    pub last_error: Option<String>,
}

async fn get_status(
    Extension(ctx): Extension<SecurityContext>,
    Extension(status): Extension<Arc<Status>>,
) -> ApiResult<JsonBody<AuditStatusDto>> {
    let admin = match status
        .hub
        .get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
    {
        Ok(authority) => authority.may_administer_platform(&ctx).await,
        Err(_) => false,
    };
    if !admin {
        return Err(StudioAuditError::permission_denied()
            .with_reason(PLATFORM_ADMIN_REQUIRED)
            .create());
    }
    let state = status
        .buffer
        .as_ref()
        .map(|b| b.state())
        .unwrap_or_default();
    let (store, ping_error) = match &status.store {
        None => ("none", None),
        Some(store) => match store.ping().await {
            Ok(()) => ("ok", None),
            Err(e) => ("unavailable", Some(e.to_string())),
        },
    };
    Ok(Json(AuditStatusDto {
        recording: status.hub.get::<dyn audit::AuditRecorder>().is_ok(),
        store: store.to_owned(),
        guaranteed: composition::guaranteed(audit::GUARANTEE),
        buffered: state.buffered,
        buffer_capacity: state.capacity,
        kept_total: state.kept_total,
        dropped_total: state.dropped_total,
        not_kept_total: audit::not_kept(),
        last_kept_at: state.last_kept_at.and_then(|t| t.format(&Rfc3339).ok()),
        last_error: ping_error.or(state.last_error),
    }))
}

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    status: Arc<Status>,
) -> Router {
    let router = OperationBuilder::get("/studio-audit/v1/status")
        .operation_id("studio_audit.get_status")
        .summary("Whether the audit keeps what Studio's gears give it")
        .description(
            "Platform administrators only. Whether an audit recorder is on (`recording`), \
             whether its store answers now (`store`: `ok`, `unavailable` or `none` when no \
             database is configured), whether this deployment's edition guarantees the audit \
             (`guaranteed`: a gated action whose event is not kept is then refused with \
             `AUDIT_UNAVAILABLE`), the buffer of noted events (`buffered` of \
             `buffer_capacity`), what was kept and dropped since the gear started, what the \
             gears could not hand over (`not_kept_total`), and the last write's time and \
             error. Reads no event.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_status)
        .json_response_with_schema::<AuditStatusDto>(openapi, StatusCode::OK, "The audit's state")
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router.layer(Extension(status))
}
