//! The routes that read the trail out (ADR-0092 D12, D13, D14; #1308,
//! #1310): a reviewer's read of the events (one session's, one person's), an
//! organization's exports to its SIEM, the pull a SIEM that polls reads, and
//! the alerts its rules raise with the rules themselves.
//!
//! The organization is `?organization_id=`, the caller's home when absent; the
//! organization's authority answers whether the caller holds the privilege
//! (`audit.export`, `audit.read`, `audit.settings`), as a platform
//! administrator or the organization's owner does.

use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::{Extension, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use studio_kit_ports::access::{Privilege, SeededRole};
use studio_kit_ports::audit::{Audit, AuditAction, AuditEvent, Gate};
use studio_kit_ports::connectors::ConnectionCatalog;
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use studio_kit_ports::pagination::PageQuery;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::alerts::{self, Alerts, Rule};
use crate::entity::{alerts as alert_rows, exports as export_rows};
use crate::export::{self, ExportError, Exports};
use crate::rest::StudioAuditError;
use crate::siem;
use crate::store::Store;

/// Reading an organization's trail and its alerts.
pub const READ_PRIVILEGE: &str = "audit.read";
/// Sending an organization's trail out: its exports and the pull.
pub const EXPORT_PRIVILEGE: &str = "audit.export";
/// An organization's audit settings: its alert rules.
pub const SETTINGS_PRIVILEGE: &str = "audit.settings";

/// `NOT_A_SIEM_CONNECTION`: an export names a connection of another kind.
pub const NOT_A_SIEM_CONNECTION: &str = "NOT_A_SIEM_CONNECTION";
/// `EXPORT_EXISTS`: the organization already exports to that connection.
pub const EXPORT_EXISTS: &str = "EXPORT_EXISTS";
/// `ALERT_NOT_OPEN`: the alert was already marked reviewed.
pub const ALERT_NOT_OPEN: &str = "ALERT_NOT_OPEN";

inventory::submit! {
    Privilege {
        kit: "audit",
        id: READ_PRIVILEGE,
        order: 1110,
        roles: &[SeededRole::Admin],
        group: "Audit",
        label: "Read the audit and review its alerts",
    }
}
inventory::submit! {
    Privilege {
        kit: "audit",
        id: EXPORT_PRIVILEGE,
        order: 1111,
        roles: &[SeededRole::Admin],
        group: "Audit",
        label: "Send the audit to a SIEM",
    }
}
inventory::submit! {
    Privilege {
        kit: "audit",
        id: SETTINGS_PRIVILEGE,
        order: 1112,
        roles: &[SeededRole::Admin],
        group: "Audit",
        label: "Change the audit's settings and alert rules",
    }
}

inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: export::CREATED,
        gate: Gate::Gated,
        routes: &["POST /studio-audit/v1/exports"],
        detail: &["export_id", "connection_id", "provider", "position"],
        summary: "An organization's audit was set to be sent to a SIEM connection.",
    }
}
inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: export::CHANGED,
        gate: Gate::Gated,
        routes: &["PATCH /studio-audit/v1/exports/{export_id}"],
        detail: &["export_id", "enabled"],
        summary: "An export of the audit to a SIEM was switched on or off.",
    }
}
inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: export::DELETED,
        gate: Gate::Gated,
        routes: &["DELETE /studio-audit/v1/exports/{export_id}"],
        detail: &["export_id"],
        summary: "An export of the audit to a SIEM was removed.",
    }
}
inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: export::DEAD_LETTERED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["export_id", "seq"],
        summary: "A SIEM refused one of the audit's events on its own; the export set it aside and went on.",
    }
}
inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: PULLED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["after", "count"],
        summary: "A SIEM read the organization's audit from a position in its chain.",
    }
}
inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: alerts::RAISED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["alert_id", "rule", "count", "first_seq", "last_seq"],
        summary: "A rule over the audit found suspicious activity and alerted the organization's reviewers.",
    }
}
inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: alerts::RESOLVED,
        gate: Gate::Noted,
        routes: &["POST /studio-audit/v1/alerts/{alert_id}/resolve"],
        detail: &["alert_id", "rule"],
        summary: "A reviewer marked an alert as reviewed.",
    }
}
inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: alerts::RULES_CHANGED,
        gate: Gate::Gated,
        routes: &["PUT /studio-audit/v1/alert-rules"],
        detail: &["count", "enabled"],
        summary: "An organization changed the rules its audit is watched by.",
    }
}

/// `audit_export.pulled`: a read of the chain through the pull.
pub const PULLED: &str = "audit_export.pulled";
/// `audit.read`: a reviewer read the trail (ADR-0092 D12), with the filter
/// used, never the results.
pub const READ: &str = "audit.read";

inventory::submit! {
    AuditAction {
        gear: crate::GEAR,
        action: READ,
        gate: Gate::Gated,
        routes: &["GET /studio-audit/v1/events"],
        detail: &["session", "person", "action", "from", "to", "offset", "limit", "count", "total"],
        summary: "A reviewer read the organization's audit; the filter used, never the results.",
    }
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// What the routes read and write.
pub struct Trail {
    pub hub: Arc<ClientHub>,
    pub store: Arc<Store>,
    pub exports: Arc<Exports>,
    pub alerts: Arc<Alerts>,
    pub audit: Audit,
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

fn internal(e: impl std::fmt::Display) -> CanonicalError {
    CanonicalError::internal(e.to_string()).create()
}

fn unavailable(detail: String) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(detail)
        .create()
}

#[derive(Debug, Default, Deserialize)]
pub struct OrgQuery {
    /// The organization; the caller's home when absent.
    #[serde(default)]
    organization_id: Option<Uuid>,
}

/// The organization the request names, once the caller holds `privilege`
/// in it.
async fn organization(
    trail: &Trail,
    ctx: &SecurityContext,
    named: Option<Uuid>,
    privilege: &str,
) -> Result<Uuid, CanonicalError> {
    let org = named.unwrap_or_else(|| ctx.subject_tenant_id());
    let allowed = match trail
        .hub
        .get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
    {
        Ok(authority) => authority.may_administer(ctx, org, privilege).await,
        Err(_) => false,
    };
    if allowed {
        Ok(org)
    } else {
        Err(StudioAuditError::permission_denied()
            .with_reason(format!("{privilege} is needed in the organization"))
            .create())
    }
}

/* ── Exports ── */

/// An event an export set aside.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditDeadLetterDto {
    pub seq: i64,
    pub event_id: String,
    /// What the receiver said.
    pub error: String,
    /// When it was set aside (RFC 3339).
    pub at: String,
}

/// An organization's export to one SIEM connection.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditExportDto {
    pub id: String,
    pub connection_id: String,
    pub enabled: bool,
    /// The last `seq` of the organization's chain delivered or set aside.
    pub position: i64,
    /// The chain's last `seq` now.
    pub head: i64,
    /// Events not delivered yet: `head - position`.
    pub lag: i64,
    pub delivered_total: i64,
    /// Events the receiver refused on their own, set aside.
    pub dead_letters: i64,
    /// Tries in a row that did not land.
    pub failures: i32,
    /// When it is tried next (RFC 3339).
    pub next_attempt_at: String,
    pub last_attempt_at: Option<String>,
    pub last_delivered_at: Option<String>,
    /// Why the last try did not land, until one does.
    pub last_error: Option<String>,
    /// The person who set it up; the task opens the connection as them.
    pub created_by: String,
    pub created_at: String,
    /// The latest events it set aside, newest first (at most five).
    pub recent_dead_letters: Vec<AuditDeadLetterDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditExportListDto {
    pub items: Vec<AuditExportDto>,
    pub total: u32,
}

/// A new export.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AuditExportCreateRequest {
    /// The organization's SIEM connection (`siem-webhook` or `siem-syslog`).
    pub connection_id: Uuid,
    /// Where in the chain it starts: `now` (the next event, the default) or
    /// `start` (the whole chain).
    #[serde(default)]
    pub from: Option<String>,
}

/// A change to an export.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AuditExportPatchRequest {
    /// Switched on or off; on again, it is tried at once.
    pub enabled: bool,
}

async fn export_dto(
    trail: &Trail,
    e: export_rows::Model,
) -> Result<AuditExportDto, CanonicalError> {
    let head = trail
        .store
        .head(e.organization)
        .await
        .map_err(internal)?
        .seq;
    let recent = trail
        .exports
        .dead_letters(e.organization, e.id, 5)
        .await
        .map_err(internal)?
        .into_iter()
        .map(|d| AuditDeadLetterDto {
            seq: d.seq,
            event_id: d.event_id,
            error: d.error,
            at: rfc3339(d.at),
        })
        .collect();
    Ok(AuditExportDto {
        id: e.id.to_string(),
        connection_id: e.connection_id.to_string(),
        enabled: e.enabled,
        position: e.position,
        head,
        lag: (head - e.position).max(0),
        delivered_total: e.delivered_total,
        dead_letters: e.dead_letters,
        failures: e.failures,
        next_attempt_at: rfc3339(e.next_attempt_at),
        last_attempt_at: e.last_attempt_at.map(rfc3339),
        last_delivered_at: e.last_delivered_at.map(rfc3339),
        last_error: e.last_error,
        created_by: e.created_by.to_string(),
        created_at: rfc3339(e.created_at),
        recent_dead_letters: recent,
    })
}

async fn list_exports(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<AuditExportListDto>> {
    let org = organization(&trail, &ctx, q.organization_id, EXPORT_PRIVILEGE).await?;
    let rows = trail.exports.list(org).await.map_err(internal)?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        items.push(export_dto(&trail, row).await?);
    }
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(AuditExportListDto { items, total }))
}

async fn create_export(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<AuditExportCreateRequest>,
) -> ApiResult<(StatusCode, JsonBody<AuditExportDto>)> {
    let org = organization(&trail, &ctx, q.organization_id, EXPORT_PRIVILEGE).await?;
    let start = match req.from.as_deref().unwrap_or("now") {
        "now" => true,
        "start" => false,
        other => {
            return Err(StudioAuditError::invalid_argument()
                .with_field_violation("from", format!("`{other}` is `now` or `start`"), "INVALID")
                .create());
        }
    };
    let catalog = trail
        .hub
        .get::<dyn ConnectionCatalog>()
        .map_err(|_| unavailable("connections are not available in this deployment".into()))?;
    let info = catalog
        .find(&ctx, org, req.connection_id)
        .await
        .ok_or_else(|| {
            StudioAuditError::not_found(format!("connection {} is not found", req.connection_id))
                .with_resource(req.connection_id.to_string())
                .create()
        })?;
    if info.provider != siem::WEBHOOK && info.provider != siem::SYSLOG {
        return Err(StudioAuditError::failed_precondition()
            .with_precondition_violation(
                format!("connection:{}", info.id),
                format!(
                    "connection {} is a `{}` connection, not a SIEM's",
                    info.id, info.provider
                ),
                NOT_A_SIEM_CONNECTION,
            )
            .create());
    }
    if let Err(why) = catalog
        .check_owned(&ctx, org, info.located, Some(info.holder))
        .await
    {
        return Err(StudioAuditError::failed_precondition()
            .with_precondition_violation(
                format!("connection:{}", info.id),
                why,
                NOT_A_SIEM_CONNECTION,
            )
            .create());
    }
    let position = if start {
        trail.store.head(org).await.map_err(internal)?.seq
    } else {
        0
    };
    let attempt = trail
        .audit
        .attempt(
            &ctx,
            AuditEvent::new(&ctx, org, crate::GEAR, export::CREATED)
                .on(req.connection_id.to_string()),
        )
        .await
        .map_err(|u| unavailable(u.detail()))?;
    match trail
        .exports
        .create(org, req.connection_id, position, ctx.subject_id())
        .await
    {
        Ok(row) => {
            attempt
                .done(json!({
                    "export_id": row.id,
                    "connection_id": row.connection_id,
                    "provider": info.provider,
                    "position": row.position,
                }))
                .await;
            keep_schedule(&trail, &ctx, org).await;
            Ok((StatusCode::CREATED, Json(export_dto(&trail, row).await?)))
        }
        Err(ExportError::Exists) => {
            attempt.refused(EXPORT_EXISTS).await;
            Err(StudioAuditError::already_exists(format!(
                "{EXPORT_EXISTS}: the organization already exports to connection {}",
                req.connection_id
            ))
            .with_resource(req.connection_id.to_string())
            .create())
        }
        Err(e) => {
            attempt.failed(format!("{e:?}")).await;
            Err(internal(format!("{e:?}")))
        }
    }
}

/// The organization's export schedule, enabled while one of its exports is:
/// kept on the caller's proof of the organization, the core's. Best effort.
async fn keep_schedule(trail: &Trail, ctx: &SecurityContext, org: Uuid) {
    let organization = match studio_kit_ports::reach::reach(&trail.hub, ctx, org).await {
        Ok(organization) => organization,
        Err(e) => {
            tracing::warn!(%org, "studio-audit: the export schedule could not be kept: {e}");
            return;
        }
    };
    let enabled = match trail.exports.list(org).await {
        Ok(rows) => rows.iter().any(|r| r.enabled),
        Err(e) => {
            tracing::warn!(%org, "studio-audit: the export schedule could not be kept: {e:#}");
            return;
        }
    };
    export::ensure_schedule(&trail.hub, &organization, enabled).await;
}

fn export_not_found(id: Uuid) -> CanonicalError {
    StudioAuditError::not_found(format!("export {id} is not found"))
        .with_resource(id.to_string())
        .create()
}

async fn patch_export(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Path(export_id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<AuditExportPatchRequest>,
) -> ApiResult<JsonBody<AuditExportDto>> {
    let org = organization(&trail, &ctx, q.organization_id, EXPORT_PRIVILEGE).await?;
    if trail
        .exports
        .get(org, export_id)
        .await
        .map_err(internal)?
        .is_none()
    {
        return Err(export_not_found(export_id));
    }
    let attempt = trail
        .audit
        .attempt(
            &ctx,
            AuditEvent::new(&ctx, org, crate::GEAR, export::CHANGED).on(export_id.to_string()),
        )
        .await
        .map_err(|u| unavailable(u.detail()))?;
    match trail.exports.set_enabled(org, export_id, req.enabled).await {
        Ok(row) => {
            attempt
                .done(json!({ "export_id": export_id, "enabled": req.enabled }))
                .await;
            keep_schedule(&trail, &ctx, org).await;
            Ok(Json(export_dto(&trail, row).await?))
        }
        Err(ExportError::NotFound) => {
            attempt.failed("not found").await;
            Err(export_not_found(export_id))
        }
        Err(e) => {
            attempt.failed(format!("{e:?}")).await;
            Err(internal(format!("{e:?}")))
        }
    }
}

async fn delete_export(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Path(export_id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<StatusCode> {
    let org = organization(&trail, &ctx, q.organization_id, EXPORT_PRIVILEGE).await?;
    if trail
        .exports
        .get(org, export_id)
        .await
        .map_err(internal)?
        .is_none()
    {
        return Err(export_not_found(export_id));
    }
    let attempt = trail
        .audit
        .attempt(
            &ctx,
            AuditEvent::new(&ctx, org, crate::GEAR, export::DELETED).on(export_id.to_string()),
        )
        .await
        .map_err(|u| unavailable(u.detail()))?;
    match trail.exports.delete(org, export_id).await {
        Ok(()) => {
            attempt.done(json!({ "export_id": export_id })).await;
            keep_schedule(&trail, &ctx, org).await;
            Ok(StatusCode::NO_CONTENT)
        }
        Err(ExportError::NotFound) => {
            attempt.failed("not found").await;
            Err(export_not_found(export_id))
        }
        Err(e) => {
            attempt.failed(format!("{e:?}")).await;
            Err(internal(format!("{e:?}")))
        }
    }
}

/* ── The pull ── */

#[derive(Debug, Default, Deserialize)]
pub struct PullQuery {
    #[serde(default)]
    organization_id: Option<Uuid>,
    /// The position read after: a `seq` of the chain, 0 for its start.
    #[serde(default)]
    after: Option<i64>,
    #[serde(flatten)]
    page: PageQuery,
}

/// One event of the chain, as the pull answers it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditChainEventDto {
    pub seq: i64,
    /// The chain's hash of this event: SHA-256 of the previous event's hash
    /// and this record's canonical JSON.
    pub hash: String,
    /// The event as the chain keeps it (format `schema`).
    #[schema(value_type = Object)]
    pub record: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditChainEventListDto {
    pub items: Vec<AuditChainEventDto>,
    /// Events in the chain after `after`.
    pub total: u32,
}

async fn export_events(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Query(q): Query<PullQuery>,
) -> ApiResult<JsonBody<AuditChainEventListDto>> {
    let org = organization(&trail, &ctx, q.organization_id, EXPORT_PRIVILEGE).await?;
    let after = q.after.unwrap_or(0).max(0);
    let head = trail.store.head(org).await.map_err(internal)?.seq;
    let links = trail
        .store
        .chain(org, after, q.page.limit() as u64)
        .await
        .map_err(internal)?;
    trail
        .audit
        .note(
            &ctx,
            AuditEvent::new(&ctx, org, crate::GEAR, PULLED)
                .with(json!({ "after": after, "count": links.len() })),
        )
        .await;
    let items = links
        .into_iter()
        .map(|l| AuditChainEventDto {
            seq: l.seq,
            hash: l.hash,
            record: l.record,
        })
        .collect();
    let total = u32::try_from((head - after).max(0)).unwrap_or(u32::MAX);
    Ok(Json(AuditChainEventListDto { items, total }))
}

/* ── A reviewer's read ── */

#[derive(Debug, Default, Deserialize)]
pub struct EventsQuery {
    #[serde(default)]
    organization_id: Option<Uuid>,
    /// One IDE session's events (`x-studio-session`).
    #[serde(default)]
    session: Option<String>,
    /// One person's events.
    #[serde(default)]
    person: Option<String>,
    /// One action's events (`file.read`).
    #[serde(default)]
    action: Option<String>,
    /// From this moment on (RFC 3339).
    #[serde(default)]
    from: Option<String>,
    /// Before this moment (RFC 3339).
    #[serde(default)]
    to: Option<String>,
    #[serde(flatten)]
    page: PageQuery,
}

/// A filter value in a plain shape, at most `max` long, or a 400.
fn plain(
    field: &str,
    value: Option<&str>,
    max: usize,
    ok: fn(char) -> bool,
) -> Result<Option<String>, CanonicalError> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if value.len() > max || !value.chars().all(ok) {
        return Err(StudioAuditError::invalid_argument()
            .with_field_violation(field, format!("`{field}` is not a valid value"), "INVALID")
            .create());
    }
    Ok(Some(value.to_owned()))
}

fn moment(field: &str, value: Option<&str>) -> Result<Option<OffsetDateTime>, CanonicalError> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| {
            OffsetDateTime::parse(v, &Rfc3339).map_err(|_| {
                StudioAuditError::invalid_argument()
                    .with_field_violation(
                        field,
                        format!("`{field}` is an RFC 3339 time"),
                        "INVALID",
                    )
                    .create()
            })
        })
        .transpose()
}

/// The filter a reviewer's query names, checked.
fn filter_of(q: &EventsQuery) -> Result<crate::store::Filter, CanonicalError> {
    Ok(crate::store::Filter {
        session: plain("session", q.session.as_deref(), 64, |c| {
            c.is_ascii_alphanumeric() || c == '-'
        })?,
        person: plain("person", q.person.as_deref(), 200, |c| {
            !c.is_control() && c != '\''
        })?,
        action: plain("action", q.action.as_deref(), 128, |c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.')
        })?,
        from: moment("from", q.from.as_deref())?,
        to: moment("to", q.to.as_deref())?,
    })
}

async fn list_events(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Query(q): Query<EventsQuery>,
) -> ApiResult<JsonBody<AuditChainEventListDto>> {
    let org = organization(&trail, &ctx, q.organization_id, READ_PRIVILEGE).await?;
    let filter = filter_of(&q)?;
    let (offset, limit) = (q.page.offset() as u64, q.page.limit() as u64);
    let said = json!({
        "session": filter.session,
        "person": filter.person,
        "action": filter.action,
        "from": filter.from.map(rfc3339),
        "to": filter.to.map(rfc3339),
        "offset": offset,
        "limit": limit,
    });
    // Every read of the audit is recorded before it is answered (D12).
    let attempt = trail
        .audit
        .attempt(
            &ctx,
            AuditEvent::new(&ctx, org, crate::GEAR, READ).with(said),
        )
        .await
        .map_err(|e| unavailable(e.detail()))?;
    let (links, total) = match trail.store.find(org, &filter, offset, limit).await {
        Ok(found) => found,
        Err(e) => {
            attempt.failed(format!("{e:#}")).await;
            return Err(internal(format!("{e:#}")));
        }
    };
    attempt
        .done(json!({ "count": links.len(), "total": total }))
        .await;
    let items = links
        .into_iter()
        .map(|l| AuditChainEventDto {
            seq: l.seq,
            hash: l.hash,
            record: l.record,
        })
        .collect();
    Ok(Json(AuditChainEventListDto {
        items,
        total: u32::try_from(total).unwrap_or(u32::MAX),
    }))
}

/* ── Alerts ── */

#[derive(Debug, Default, Deserialize)]
pub struct AlertsQuery {
    #[serde(default)]
    organization_id: Option<Uuid>,
    /// `open` (the default), `resolved` or `all`.
    #[serde(default)]
    state: Option<String>,
    #[serde(flatten)]
    page: PageQuery,
}

/// An event that tripped a rule.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditAlertEventDto {
    pub seq: i64,
    pub id: String,
}

/// What a rule found.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditAlertDto {
    pub id: String,
    /// The rule's id.
    pub rule: String,
    /// What the rule counted by: a person, a session, a person and client.
    pub key: String,
    pub summary: String,
    /// When the last event that tripped it happened (RFC 3339).
    pub at: String,
    pub first_seq: i64,
    pub last_seq: i64,
    /// The events that tripped it (at most fifty), to read in the trail.
    pub events: Vec<AuditAlertEventDto>,
    /// `open` or `resolved`.
    pub state: String,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditAlertListDto {
    pub items: Vec<AuditAlertDto>,
    pub total: u32,
}

/// Marking an alert reviewed.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AuditAlertResolveRequest {
    /// What the reviewer found, for the others.
    #[serde(default)]
    pub note: Option<String>,
}

fn alert_dto(a: alert_rows::Model) -> AuditAlertDto {
    let events = a
        .events
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| AuditAlertEventDto {
            seq: e.get("seq").and_then(Value::as_i64).unwrap_or_default(),
            id: e
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
        .collect();
    AuditAlertDto {
        id: a.id.to_string(),
        rule: a.rule,
        key: a.key,
        summary: a.summary,
        at: rfc3339(a.at),
        first_seq: a.first_seq,
        last_seq: a.last_seq,
        events,
        state: a.state,
        resolved_by: a.resolved_by.map(|u| u.to_string()),
        resolved_at: a.resolved_at.map(rfc3339),
        note: a.note,
    }
}

async fn list_alerts(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Query(q): Query<AlertsQuery>,
) -> ApiResult<JsonBody<AuditAlertListDto>> {
    let org = organization(&trail, &ctx, q.organization_id, READ_PRIVILEGE).await?;
    let state = match q.state.as_deref().unwrap_or("open") {
        "open" => Some("open"),
        "resolved" => Some("resolved"),
        "all" => None,
        other => {
            return Err(StudioAuditError::invalid_argument()
                .with_field_violation(
                    "state",
                    format!("`{other}` is `open`, `resolved` or `all`"),
                    "INVALID",
                )
                .create());
        }
    };
    let (rows, total) = trail
        .alerts
        .list(org, state, q.page.offset() as u64, q.page.limit() as u64)
        .await
        .map_err(internal)?;
    Ok(Json(AuditAlertListDto {
        items: rows.into_iter().map(alert_dto).collect(),
        total: u32::try_from(total).unwrap_or(u32::MAX),
    }))
}

async fn resolve_alert(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Path(alert_id): Path<Uuid>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<AuditAlertResolveRequest>,
) -> ApiResult<JsonBody<AuditAlertDto>> {
    let org = organization(&trail, &ctx, q.organization_id, READ_PRIVILEGE).await?;
    let Some(alert) = trail.alerts.get(org, alert_id).await.map_err(internal)? else {
        return Err(
            StudioAuditError::not_found(format!("alert {alert_id} is not found"))
                .with_resource(alert_id.to_string())
                .create(),
        );
    };
    let note = req.note.map(|n| n.chars().take(2000).collect::<String>());
    if !trail
        .alerts
        .resolve(org, alert_id, ctx.subject_id(), note)
        .await
        .map_err(internal)?
    {
        return Err(StudioAuditError::failed_precondition()
            .with_precondition_violation(
                format!("alert:{alert_id}"),
                format!("alert {alert_id} was already marked reviewed"),
                ALERT_NOT_OPEN,
            )
            .create());
    }
    trail
        .audit
        .note(
            &ctx,
            AuditEvent::new(&ctx, org, crate::GEAR, alerts::RESOLVED)
                .on(alert_id.to_string())
                .with(json!({ "alert_id": alert_id, "rule": alert.rule })),
        )
        .await;
    let resolved = trail
        .alerts
        .get(org, alert_id)
        .await
        .map_err(internal)?
        .unwrap_or(alert);
    Ok(Json(alert_dto(resolved)))
}

/// An open alert, as the portal's Inbox lists it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditInboxAlertDto {
    pub id: String,
    pub title: String,
    pub rule: String,
    pub key: String,
    /// When the last event that tripped it happened (RFC 3339).
    pub at: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditInboxAlertListDto {
    pub items: Vec<AuditInboxAlertDto>,
    pub total: u32,
}

/// The caller's home organization's open alerts, for its Inbox: none for
/// somebody who does not review its audit.
async fn list_inbox_alerts(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
) -> ApiResult<JsonBody<AuditInboxAlertListDto>> {
    let Ok(org) = organization(&trail, &ctx, None, READ_PRIVILEGE).await else {
        return Ok(Json(AuditInboxAlertListDto {
            items: Vec::new(),
            total: 0,
        }));
    };
    let (rows, total) = trail
        .alerts
        .list(org, Some("open"), 0, 50)
        .await
        .map_err(internal)?;
    Ok(Json(AuditInboxAlertListDto {
        items: rows
            .into_iter()
            .map(|a| AuditInboxAlertDto {
                id: a.id.to_string(),
                title: format!("Review an audit alert: {}", a.summary),
                rule: a.rule,
                key: a.key,
                at: rfc3339(a.at),
            })
            .collect(),
        total: u32::try_from(total).unwrap_or(u32::MAX),
    }))
}

/// An organization's alert rules.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AuditAlertRulesDto {
    pub rules: Vec<Rule>,
    /// Whether the organization set its own; the defaults otherwise.
    pub customized: bool,
}

/// The rules an organization sets, replacing all of them.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AuditAlertRulesRequest {
    pub rules: Vec<Rule>,
}

async fn get_alert_rules(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Query(q): Query<OrgQuery>,
) -> ApiResult<JsonBody<AuditAlertRulesDto>> {
    let org = organization(&trail, &ctx, q.organization_id, READ_PRIVILEGE).await?;
    let (rules, customized) = trail.alerts.rules(org).await.map_err(internal)?;
    Ok(Json(AuditAlertRulesDto { rules, customized }))
}

async fn update_alert_rules(
    Extension(ctx): Extension<SecurityContext>,
    Extension(trail): Extension<Arc<Trail>>,
    Query(q): Query<OrgQuery>,
    Json(req): Json<AuditAlertRulesRequest>,
) -> ApiResult<JsonBody<AuditAlertRulesDto>> {
    let org = organization(&trail, &ctx, q.organization_id, SETTINGS_PRIVILEGE).await?;
    if let Some(why) = alerts::invalid(&req.rules) {
        return Err(StudioAuditError::invalid_argument()
            .with_field_violation("rules", why, "INVALID")
            .create());
    }
    let attempt = trail
        .audit
        .attempt(
            &ctx,
            AuditEvent::new(&ctx, org, crate::GEAR, alerts::RULES_CHANGED),
        )
        .await
        .map_err(|u| unavailable(u.detail()))?;
    match trail
        .alerts
        .set_rules(org, &req.rules, ctx.subject_id())
        .await
    {
        Ok(()) => {
            attempt
                .done(json!({
                    "count": req.rules.len(),
                    "enabled": req.rules.iter().filter(|r| r.enabled).count(),
                }))
                .await;
            Ok(Json(AuditAlertRulesDto {
                rules: req.rules,
                customized: true,
            }))
        }
        Err(e) => {
            attempt.failed(format!("{e:#}")).await;
            Err(internal(format!("{e:#}")))
        }
    }
}

pub fn register_routes(router: Router, openapi: &dyn OpenApiRegistry, trail: Arc<Trail>) -> Router {
    let org_param = "The organization; the caller's home when absent";
    let router = OperationBuilder::get("/studio-audit/v1/exports")
        .operation_id("studio_audit.list_exports")
        .summary("The organization's exports of its audit to its SIEM")
        .description(
            "Holders of `audit.export` in the organization. Each export's connection, its \
             position in the organization's chain and the chain's head (`lag` events not \
             delivered yet), what it delivered, the events the receiver refused on their own \
             (`dead_letters`, the latest listed), and why the last try did not land.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, org_param, "string")
        .handler(list_exports)
        .json_response_with_schema::<AuditExportListDto>(openapi, StatusCode::OK, "The exports")
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::post("/studio-audit/v1/exports")
        .operation_id("studio_audit.create_export")
        .summary("Send the organization's audit to one of its SIEM connections")
        .description(
            "Holders of `audit.export`. `connection_id` is the organization's own `siem-webhook` \
             or `siem-syslog` connection (400 `NOT_A_SIEM_CONNECTION` otherwise). From `now` \
             (the default: the next event on) or the chain's `start`. Delivered at least once, \
             in the chain's order; a receiver deduplicates by the event's id. 409 \
             `EXPORT_EXISTS` when the organization already exports to that connection. \
             Recorded as `audit_export.created`, gated.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, org_param, "string")
        .handler(create_export)
        .json_request::<AuditExportCreateRequest>(openapi, "The connection, and where to start")
        .json_response_with_schema::<AuditExportDto>(openapi, StatusCode::CREATED, "The export")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_409(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    let router = OperationBuilder::patch("/studio-audit/v1/exports/{export_id}")
        .operation_id("studio_audit.patch_export")
        .summary("Switch an export of the audit on or off")
        .description(
            "Holders of `audit.export`. Off, nothing is sent and the position stays; on \
             again, it is tried at once from where it stopped. Recorded as \
             `audit_export.changed`, gated.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("export_id", "The export")
        .query_param_typed("organization_id", false, org_param, "string")
        .handler(patch_export)
        .json_request::<AuditExportPatchRequest>(openapi, "On or off")
        .json_response_with_schema::<AuditExportDto>(openapi, StatusCode::OK, "The export")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    let router = OperationBuilder::delete("/studio-audit/v1/exports/{export_id}")
        .operation_id("studio_audit.delete_export")
        .summary("Stop sending the audit to a SIEM connection")
        .description(
            "Holders of `audit.export`. The connection stays; only the export and its \
             position go. Recorded as `audit_export.deleted`, gated.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("export_id", "The export")
        .query_param_typed("organization_id", false, org_param, "string")
        .handler(delete_export)
        .no_content_response(StatusCode::NO_CONTENT, "Removed")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    let router = OperationBuilder::get("/studio-audit/v1/export")
        .operation_id("studio_audit.export_events")
        .summary("Read the organization's audit from a position in its chain")
        .description(
            "For a SIEM that polls (ADR-0092 D13), as a holder of `audit.export`. The events \
             after `after` (a `seq` of the organization's chain, 0 for its start), in order, \
             `limit` at most (default 50, at most 200), each with its chain hash; `total` is \
             how many follow `after`. Read on with the last `seq` as `after`. A position, not \
             an opaque cursor: the one deviation from B2 that D13 records. Each read is \
             recorded as `audit_export.pulled`.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, org_param, "string")
        .query_param_typed(
            "after",
            false,
            "The position read after: a seq, 0 for the start",
            "integer",
        )
        .query_param_typed("limit", false, "1..=200 (default 50)", "integer")
        .handler(export_events)
        .json_response_with_schema::<AuditChainEventListDto>(openapi, StatusCode::OK, "The events")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::get("/studio-audit/v1/events")
        .operation_id("studio_audit.list_events")
        .summary("Read the organization's audit: one session's events, one person's")
        .description(
            "For a reviewer, as a holder of `audit.read` (ADR-0092 D12). The organization's \
             events, newest first, narrowed by each filter given: `session` (an IDE session's \
             id, as its events carry it), `person`, `action` (exactly, `file.read`), `from` \
             and `to` (RFC 3339, `to` excluded); `offset` and `limit` (default 50, at most \
             200) page them, and `total` is how many the filter takes. Each read is recorded \
             as `audit.read` with the filter, never the results, before it is answered: \
             where the edition guarantees the audit, a read that cannot be recorded is \
             refused with `AUDIT_UNAVAILABLE` (503).",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, org_param, "string")
        .query_param_typed("session", false, "An IDE session's id", "string")
        .query_param_typed(
            "person",
            false,
            "A person, as the events name them",
            "string",
        )
        .query_param_typed("action", false, "An action, exactly", "string")
        .query_param_typed("from", false, "From this moment (RFC 3339)", "string")
        .query_param_typed("to", false, "Before this moment (RFC 3339)", "string")
        .query_param_typed("offset", false, "Events skipped (default 0)", "integer")
        .query_param_typed("limit", false, "1..=200 (default 50)", "integer")
        .handler(list_events)
        .json_response_with_schema::<AuditChainEventListDto>(openapi, StatusCode::OK, "The events")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    let router = OperationBuilder::get("/studio-audit/v1/alerts")
        .operation_id("studio_audit.list_alerts")
        .summary("The alerts the audit's rules raised in the organization")
        .description(
            "Reviewers: holders of `audit.read`. Newest first; `state` is `open` (the \
             default), `resolved` or `all`. Each alert names its rule, what it counted by (a \
             person, a session), and the events that tripped it, to read in the trail.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, org_param, "string")
        .query_param_typed(
            "state",
            false,
            "`open` (default), `resolved` or `all`",
            "string",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "1..=200 (default 50)", "integer")
        .handler(list_alerts)
        .json_response_with_schema::<AuditAlertListDto>(openapi, StatusCode::OK, "The alerts")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::post("/studio-audit/v1/alerts/{alert_id}/resolve")
        .operation_id("studio_audit.resolve_alert")
        .summary("Mark an alert as reviewed")
        .description(
            "Reviewers: holders of `audit.read`, with what they found (`note`). 400 \
             `ALERT_NOT_OPEN` when it was already marked. Recorded as `audit_alert.resolved`.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("alert_id", "The alert")
        .query_param_typed("organization_id", false, org_param, "string")
        .handler(resolve_alert)
        .json_request::<AuditAlertResolveRequest>(openapi, "What the reviewer found")
        .json_response_with_schema::<AuditAlertDto>(openapi, StatusCode::OK, "The alert")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::get("/studio-audit/v1/inbox/alerts")
        .operation_id("studio_audit.list_inbox_alerts")
        .summary("The open alerts waiting for the caller's review, for the Inbox")
        .description(
            "The caller's home organization's open alerts (at most fifty, newest first), when              the caller reviews its audit (`audit.read`); none otherwise. The audit kit's Inbox              source.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .handler(list_inbox_alerts)
        .json_response_with_schema::<AuditInboxAlertListDto>(openapi, StatusCode::OK, "The alerts")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::get("/studio-audit/v1/alert-rules")
        .operation_id("studio_audit.get_alert_rules")
        .summary("The rules the organization's audit is watched by")
        .description(
            "Holders of `audit.read`. The organization's own rules, or the defaults \
             (`customized: false`): a burst of file reads, repeated downloads, refusals in a \
             row, an agent reading far more than a task, activity outside working hours, and a \
             client not seen for that person.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, org_param, "string")
        .handler(get_alert_rules)
        .json_response_with_schema::<AuditAlertRulesDto>(openapi, StatusCode::OK, "The rules")
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::put("/studio-audit/v1/alert-rules")
        .operation_id("studio_audit.update_alert_rules")
        .summary("Set the rules the organization's audit is watched by")
        .description(
            "Holders of `audit.settings`. Replaces every rule: each a `threshold` (events \
             matching its `actions`, `outcomes` and `channels`, `*` a wildcard, by one person \
             or session, within `window_secs`), `off_hours` (the working day in the \
             organization's UTC offset) or `new_client` (a client not seen for that person in \
             `lookback_days`). Recorded as `audit_alert_rules.changed`, gated.",
        )
        .tag("StudioAudit")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, org_param, "string")
        .handler(update_alert_rules)
        .json_request::<AuditAlertRulesRequest>(openapi, "Every rule")
        .json_response_with_schema::<AuditAlertRulesDto>(openapi, StatusCode::OK, "The rules")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    router.layer(Extension(trail))
}
