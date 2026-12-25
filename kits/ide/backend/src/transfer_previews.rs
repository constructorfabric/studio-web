//! What a reviewer may read of a pending download (#1305): the beginning of
//! a text file, read-only.
//!
//! The reviewer cannot reach the requester's session (a session answers its
//! own person only), so the beginning is kept when the request is made: at
//! most [`PREVIEW_BYTES`] of a file that reads as text (UTF-8, no NUL), in
//! one document of the organization's that only this gear writes, while the
//! request is pending, and dropped once it is decided. The organization's
//! pending previews together hold at most [`PREVIEWS_TOTAL_BYTES`]; past that
//! a request is filed without one (`not_kept`). A binary file keeps none: its
//! reviewer sees its path, size, hash and reason.
//!
//! `GET /studio-theia/v1/transfers/downloads/{download_id}/preview`: for a
//! reviewer (`transfer.review`), never of their own request, while it is
//! pending. Reading it moves the file's text to the reviewer, so it is gated
//! in the organization's audit (`file_transfer.previewed`): where the event
//! cannot be kept, nothing is shown.
//!
//! **The portal only.** No MCP tool reads it, and the route refuses
//! (`403 TRANSFER_PREVIEW_PORTAL_ONLY`) a token not issued to one of the
//! configured clients (`transfer_preview_clients`, the portal's
//! `studio-portal`): the token's `azp`, read from the bearer token the
//! gateway verified, so an MCP agent's token (`studio-mcp`), the desktop's
//! and a service's are refused whatever they say about themselves. A call
//! the MCP server makes for a tool says so ([`Channel::Mcp`]) and is refused
//! too, even with the portal's token.
//!
//! **One reading, one ticket.** The beginning is read with a ticket the
//! portal asks for right before (`POST …/{download_id}/preview-ticket`):
//! random, kept only as its SHA-256, good for [`TICKET_SECONDS`] and for one
//! reading, bound to the reviewer, the request and the sign-in session the
//! token names (`sid`). A token with no session (a service's) gets none; a
//! ticket read with another session's token, by another person or for
//! another request is refused (`403 TRANSFER_PREVIEW_TICKET`) and stays
//! unused. Both calls also want the browser's fetch metadata
//! (`Sec-Fetch-Site` same-origin or same-site): a script that does not
//! forge it is refused. What a token minted for the portal's client outside
//! the browser (its password grant) does with forged headers, no route can
//! tell: the token carries the same claims, a session included
//! (`docs/glasshouse/file-transfers.md`, "Not closed").

use std::collections::BTreeMap;

use axum::extract::{Path, Query};
use axum::http::HeaderMap;
use axum::{Extension, Router};
use base64::Engine as _;
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::audit::{AuditEvent, Channel, RequestFacts};
use studio_kit_ports::reach::Reached;
use studio_kit_ports::records::{KitRecords, RecordConflict};

use crate::transfers::{
    DownloadState, GEAR, License, OrganizationQuery, PreviewState, REVIEW_PRIVILEGE,
    TRANSFER_NOT_PENDING, TRANSFER_REVIEW_DENIED, TRANSFER_SELF_REVIEW, TransferError,
    TransferRoutes, denied, load, may, not_reached, now_secs, precondition, records, rfc3339,
    unavailable,
};

/// The metadata type the previews are kept under, on the organization.
pub const PREVIEWS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.theia.transfer_previews.v1~";

inventory::submit! {
    studio_kit_ports::access::GearHeldMetadata {
        gear: GEAR,
        type_ids: &[PREVIEWS_METADATA_TYPE],
    }
}

inventory::submit! {
    studio_kit_ports::gts_inventory::ProfileDeclaredType {
        gear: GEAR,
        type_id: PREVIEWS_METADATA_TYPE,
    }
}

/// How much of a text file its reviewer may read.
pub const PREVIEW_BYTES: usize = 256 * 1024;
/// How much the organization's pending previews hold together.
pub const PREVIEWS_TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// How far a file is looked into for a NUL, to call it binary.
const SNIFF_BYTES: usize = 8 * 1024;
const WRITE_ATTEMPTS: usize = 4;

/// A reviewer read the beginning of a pending download.
pub const DOWNLOAD_PREVIEWED: &str = "file_transfer.previewed";

/// The preview has no beginning to show: a binary file, or one not kept.
pub const TRANSFER_NO_PREVIEW: &str = "TRANSFER_NO_PREVIEW";
/// The preview is read in the portal only: not by an MCP agent, the desktop
/// app or a service.
pub const TRANSFER_PREVIEW_PORTAL_ONLY: &str = "TRANSFER_PREVIEW_PORTAL_ONLY";
/// The reading came without a ticket, or with one that is unknown, used,
/// expired, or another reviewer's, request's or sign-in session's.
pub const TRANSFER_PREVIEW_TICKET: &str = "TRANSFER_PREVIEW_TICKET";
/// How long a preview ticket is good for, in seconds.
pub const TICKET_SECONDS: i64 = 60;

/// The claims of a bearer token the gateway verified before the route ran,
/// so the issuer's word, not the caller's; `None` without a readable payload.
fn token_claims(token: &str) -> Option<serde_json::Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn claim(claims: &serde_json::Value, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|n| claims.get(*n).and_then(serde_json::Value::as_str))
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// The OAuth client the caller's token was issued to: its `azp` (OpenID
/// Connect's authorized party), else `client_id`.
pub fn token_client(token: &str) -> Option<String> {
    claim(&token_claims(token)?, &["azp", "client_id"])
}

/// The sign-in session the caller's token belongs to: its `sid`, else the
/// older `session_state`. A service's token has none.
pub fn token_session(token: &str) -> Option<String> {
    claim(&token_claims(token)?, &["sid", "session_state"])
}

/// Whether the call comes from the portal: a token of one of `clients`, and
/// not a call the MCP server makes for a tool.
fn from_portal(ctx: &SecurityContext, clients: &[String]) -> bool {
    let through_mcp = RequestFacts::current().is_some_and(|f| f.channel == Channel::Mcp);
    let client = ctx
        .bearer_token()
        .and_then(|t| token_client(t.expose_secret()));
    !through_mcp && client.is_some_and(|c| clients.contains(&c))
}

/// Whether the browser says the call comes from the page's own site: its
/// fetch metadata, `Sec-Fetch-Site` `same-origin` or `same-site`. Any client
/// can send the header, so it only turns away one that does not.
fn from_the_page(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| matches!(v, "same-origin" | "same-site"))
}

/// The portal's call, from the page, with a token that names its session.
fn portal_session(
    ctx: &SecurityContext,
    headers: &HeaderMap,
    clients: &[String],
) -> Result<String, CanonicalError> {
    if !from_portal(ctx, clients) || !from_the_page(headers) {
        return Err(denied(TRANSFER_PREVIEW_PORTAL_ONLY));
    }
    ctx.bearer_token()
        .and_then(|t| token_session(t.expose_secret()))
        .ok_or_else(|| denied(TRANSFER_PREVIEW_PORTAL_ONLY))
}

fn ticket_hash(ticket: &str) -> String {
    hex::encode(Sha256::digest(ticket.as_bytes()))
}

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: DOWNLOAD_PREVIEWED,
        gate: studio_kit_ports::audit::Gate::Gated,
        routes: &["GET /studio-theia/v1/transfers/downloads/{download_id}/preview"],
        detail: &["download_id", "project_id", "requested_by", "bytes_shown", "truncated"],
        summary: "A reviewer read the beginning of a text file someone asked to download out of an IDE session.",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Kept {
    text: String,
    truncated: bool,
}

/// A preview ticket, kept under its SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Ticket {
    download_id: Uuid,
    reviewer: Uuid,
    session: String,
    expires_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Previews {
    #[serde(default)]
    previews: BTreeMap<Uuid, Kept>,
    #[serde(default)]
    tickets: BTreeMap<String, Ticket>,
}

impl Previews {
    /// Take the ticket hashed `hash` for one reading of `download_id` by
    /// `reviewer` in `session` at `now`: removed if it is that, left alone if
    /// it is somebody else's. Expired tickets go either way.
    fn take_ticket(
        &mut self,
        hash: &str,
        download_id: Uuid,
        reviewer: Uuid,
        session: &str,
        now: i64,
    ) -> bool {
        self.tickets.retain(|_, t| t.expires_at > now);
        let fits = self.tickets.get(hash).is_some_and(|t| {
            t.download_id == download_id && t.reviewer == reviewer && t.session == session
        });
        if fits {
            self.tickets.remove(hash);
        }
        fits
    }
}

/// The beginning of `bytes` as text, if it reads as text: at most
/// [`PREVIEW_BYTES`], cut at a character's boundary, and whether it was cut.
pub fn text_beginning(bytes: &[u8]) -> Option<(String, bool)> {
    if bytes[..bytes.len().min(SNIFF_BYTES)].contains(&0) {
        return None;
    }
    let head = &bytes[..bytes.len().min(PREVIEW_BYTES)];
    let text = match std::str::from_utf8(head) {
        Ok(text) => text,
        // Cut inside a character at the end: keep what is whole.
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&head[..e.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    Some((text.to_owned(), head.len() < bytes.len()))
}

/// Keep the beginning of `bytes` for request `id`'s reviewer, dropping the
/// previews of requests in `decided` (a decision whose own drop failed).
/// Answers what was kept.
pub(crate) async fn keep(
    records: &dyn KitRecords,
    at: &Reached,
    id: Uuid,
    bytes: &[u8],
    decided: &[Uuid],
) -> PreviewState {
    let Some((text, truncated)) = text_beginning(bytes) else {
        return PreviewState::Binary;
    };
    let mut kept = PreviewState::NotKept;
    let written = change(records, at, |previews| {
        previews.previews.retain(|k, _| !decided.contains(k));
        let used: usize = previews.previews.values().map(|p| p.text.len()).sum();
        if used + text.len() > PREVIEWS_TOTAL_BYTES {
            kept = PreviewState::NotKept;
            return;
        }
        previews.previews.insert(
            id,
            Kept {
                text: text.clone(),
                truncated,
            },
        );
        kept = PreviewState::Kept;
    })
    .await;
    match written {
        Ok(()) => kept,
        Err(e) => {
            tracing::warn!(%id, "studio-theia: a download's preview was not kept: {e:#}");
            PreviewState::NotKept
        }
    }
}

/// Drop request `id`'s preview: it was decided, or never filed. A failure is
/// logged; the next write drops it with every preview of a request no
/// longer pending.
pub(crate) async fn forget(records: &dyn KitRecords, at: &Reached, id: Uuid) {
    if let Err(e) = change(records, at, |previews| {
        previews.previews.remove(&id);
    })
    .await
    {
        tracing::warn!(%id, "studio-theia: a download's preview was not dropped: {e:#}");
    }
}

async fn read(records: &dyn KitRecords, at: &Reached) -> anyhow::Result<(Previews, Option<i64>)> {
    Ok(
        match records
            .load(GEAR, at, at.tenant(), PREVIEWS_METADATA_TYPE)
            .await?
        {
            None => (Previews::default(), None),
            Some(row) => (
                serde_json::from_value(row.value).unwrap_or_default(),
                Some(row.version),
            ),
        },
    )
}

async fn change(
    records: &dyn KitRecords,
    at: &Reached,
    mut edit: impl FnMut(&mut Previews),
) -> anyhow::Result<()> {
    for _ in 0..WRITE_ATTEMPTS {
        let (mut previews, version) = read(records, at).await?;
        edit(&mut previews);
        match records
            .save(
                GEAR,
                at,
                at.tenant(),
                PREVIEWS_METADATA_TYPE,
                serde_json::to_value(&previews)?,
                version,
            )
            .await
        {
            Ok(()) => return Ok(()),
            Err(e) if e.downcast_ref::<RecordConflict>().is_some() => continue,
            Err(e) => return Err(e),
        }
    }
    anyhow::bail!("the organization's previews kept changing")
}

/// The beginning of a pending download's text file.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct DownloadPreviewDto {
    pub download_id: Uuid,
    pub path: String,
    /// The file's size, in bytes.
    pub bytes: u64,
    /// Its beginning, at most 256 KiB, as text.
    pub text: String,
    /// Whether the file goes on past `text`.
    pub truncated: bool,
}

/// `?organization_id=&ticket=`.
#[derive(Debug, Deserialize)]
struct PreviewQuery {
    organization_id: Option<Uuid>,
    ticket: Option<String>,
}

/// A ticket for one reading of a pending download's beginning.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct PreviewTicketDto {
    /// Pass it as `ticket` to `GET …/preview`, once.
    pub ticket: String,
    /// RFC 3339: when it is no longer good.
    pub expires_at: Option<String>,
}

/// What the preview's two calls check before anything is read: the
/// organization reached, a reviewer, the portal's call with its session, a
/// pending request of somebody else's. Answers the request and the session.
async fn reviewable(
    ctx: &SecurityContext,
    routes: &TransferRoutes,
    headers: &HeaderMap,
    organization_id: Option<Uuid>,
    download_id: Uuid,
) -> Result<(Reached, crate::transfers::DownloadRecord, String), CanonicalError> {
    let org = organization_id.unwrap_or_else(|| ctx.subject_tenant_id());
    let at = studio_kit_ports::reach::reach(&routes.hub, ctx, org)
        .await
        .map_err(|e| not_reached(e, org))?;
    if !may(routes, ctx, at.tenant(), REVIEW_PRIVILEGE, true).await? {
        return Err(denied(TRANSFER_REVIEW_DENIED));
    }
    let session = portal_session(ctx, headers, &routes.preview_clients)?;
    let records = records(&routes.hub)?;
    let (ledger, _) = load(records.as_ref(), &at).await?;
    let found = ledger
        .downloads
        .iter()
        .find(|d| d.id == download_id)
        .cloned()
        .ok_or_else(|| {
            TransferError::not_found("No such download")
                .with_resource(download_id.to_string())
                .create()
        })?;
    if found.requested_by == ctx.subject_id() {
        return Err(denied(TRANSFER_SELF_REVIEW));
    }
    if found.state != DownloadState::Pending {
        return Err(precondition(
            format!("download:{download_id}"),
            "only a pending download's beginning is read, while it is decided",
            TRANSFER_NOT_PENDING,
        ));
    }
    Ok((at, found, session))
}

async fn post_preview_ticket(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    headers: HeaderMap,
    Path(download_id): Path<Uuid>,
    Query(query): Query<OrganizationQuery>,
) -> ApiResult<Json<PreviewTicketDto>> {
    let (at, found, session) =
        reviewable(&ctx, &routes, &headers, query.organization_id, download_id).await?;
    if found.preview != PreviewState::Kept {
        return Err(no_preview(download_id, found.preview));
    }
    let ticket = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let now = now_secs();
    let expires_at = now + TICKET_SECONDS;
    let entry = Ticket {
        download_id,
        reviewer: ctx.subject_id(),
        session,
        expires_at,
    };
    let hash = ticket_hash(&ticket);
    let records = records(&routes.hub)?;
    change(records.as_ref(), &at, |previews| {
        previews.tickets.retain(|_, t| t.expires_at > now);
        previews.tickets.insert(hash.clone(), entry.clone());
    })
    .await
    .map_err(unavailable)?;
    Ok(Json(PreviewTicketDto {
        ticket,
        expires_at: rfc3339(expires_at),
    }))
}

fn no_preview(download_id: Uuid, preview: PreviewState) -> CanonicalError {
    let why = match preview {
        PreviewState::Binary => "not a text file: its path, size, hash and reason are all there is",
        _ => "its beginning was not kept",
    };
    precondition(format!("download:{download_id}"), why, TRANSFER_NO_PREVIEW)
}

async fn get_download_preview(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    headers: HeaderMap,
    Path(download_id): Path<Uuid>,
    Query(query): Query<PreviewQuery>,
) -> ApiResult<Json<DownloadPreviewDto>> {
    let (at, found, session) =
        reviewable(&ctx, &routes, &headers, query.organization_id, download_id).await?;
    let hash = ticket_hash(query.ticket.as_deref().unwrap_or_default());
    let records = records(&routes.hub)?;
    // The ticket is spent in the same write that finds it: two readings with
    // one ticket cannot both see it (the write is versioned).
    let reviewer = ctx.subject_id();
    let now = now_secs();
    let mut taken = false;
    let mut kept = None;
    change(records.as_ref(), &at, |previews| {
        taken = previews.take_ticket(&hash, download_id, reviewer, &session, now);
        kept = previews.previews.get(&download_id).cloned();
    })
    .await
    .map_err(unavailable)?;
    if !taken {
        return Err(denied(TRANSFER_PREVIEW_TICKET));
    }
    let Some(kept) = kept else {
        return Err(no_preview(download_id, found.preview));
    };
    let detail = json!({
        "download_id": download_id,
        "project_id": found.project_id,
        "requested_by": found.requested_by,
        "bytes_shown": kept.text.len(),
        "truncated": kept.truncated,
    });
    let event = AuditEvent::new(&ctx, at.tenant(), GEAR, DOWNLOAD_PREVIEWED)
        .on(found.path.clone())
        .with(detail.clone());
    let attempt = routes.audit.attempt(&ctx, event).await.map_err(|e| {
        CanonicalError::service_unavailable()
            .with_detail(format!(
                "the audit could not keep the reading, so nothing is shown: {e}"
            ))
            .create()
    })?;
    attempt.done(detail).await;
    Ok(Json(DownloadPreviewDto {
        download_id,
        path: found.path,
        bytes: found.bytes,
        text: kept.text,
        truncated: kept.truncated,
    }))
}

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    routes: TransferRoutes,
) -> Router {
    router =
        OperationBuilder::post("/studio-theia/v1/transfers/downloads/{download_id}/preview-ticket")
            .operation_id("studio_theia.create_download_preview_ticket")
            .summary("A ticket for one reading of a pending download's beginning")
            .description(
                "The portal asks for one right before it reads `GET …/preview`: good for one \
         reading within 60 seconds, by this reviewer, of this request, with a token of the \
         same sign-in session (`sid`). The same checks as the reading: a reviewer \
         (`transfer.review`), never of their own request, while it is pending, a token of \
         the portal's client with a session, from the page (`Sec-Fetch-Site` same-origin \
         or same-site), not a call made for an MCP tool (403 \
         `TRANSFER_PREVIEW_PORTAL_ONLY`); 400 precondition `TRANSFER_NO_PREVIEW` where \
         there is nothing to read.",
            )
            .tag("StudioTheia")
            .authenticated()
            .require_license_features::<License>([])
            .path_param("download_id", "The request")
            .query_param(
                "organization_id",
                false,
                "The organization; the caller's own when absent",
            )
            .handler(post_preview_ticket)
            .json_response_with_schema::<PreviewTicketDto>(openapi, StatusCode::OK, "The ticket")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .error_503(openapi)
            .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/transfers/downloads/{download_id}/preview")
        .operation_id("studio_theia.get_download_preview")
        .summary("Read the beginning of a pending download's text file, to decide it")
        .description(
            "For a reviewer (`transfer.review`) in the portal, never of their own request, \
             while it is pending: the first 256 KiB of a text file, kept when it was asked \
             for, with a `ticket` from `POST …/preview-ticket`, spent by the reading. Gated \
             in the organization's audit (`file_transfer.previewed`). 403 \
             `TRANSFER_PREVIEW_PORTAL_ONLY` for a token not issued to the portal's client \
             (an MCP agent's, the desktop app's, a service's), one with no sign-in session, \
             a call without the browser's fetch metadata, or one made for an MCP tool; 403 \
             `TRANSFER_PREVIEW_TICKET` without a good ticket (unknown, spent, expired, or \
             another reviewer's, request's or session's); 400 precondition \
             `TRANSFER_NO_PREVIEW` for a binary file or one whose beginning was not kept, \
             `TRANSFER_NOT_PENDING` once decided; 403 `TRANSFER_REVIEW_DENIED`, \
             `TRANSFER_SELF_REVIEW`.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("download_id", "The request")
        .query_param(
            "organization_id",
            false,
            "The organization; the caller's own when absent",
        )
        .query_param(
            "ticket",
            true,
            "From POST …/preview-ticket; good for one reading",
        )
        .handler(get_download_preview)
        .json_response_with_schema::<DownloadPreviewDto>(openapi, StatusCode::OK, "The beginning")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router.layer(Extension(routes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(claims: &str) -> String {
        let enc = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        format!("{}.{}.sig", enc(r#"{"alg":"RS256"}"#), enc(claims))
    }

    #[test]
    fn the_token_names_its_client() {
        assert_eq!(
            token_client(&token(r#"{"azp":"studio-portal","client_id":"x"}"#)).as_deref(),
            Some("studio-portal")
        );
        assert_eq!(
            token_client(&token(r#"{"client_id":"studio-mcp"}"#)).as_deref(),
            Some("studio-mcp")
        );
        assert_eq!(token_client(&token(r#"{"sub":"a"}"#)), None);
        assert_eq!(token_client("opaque"), None);
    }

    #[test]
    fn the_token_names_its_session() {
        assert_eq!(
            token_session(&token(r#"{"sid":"s1","session_state":"s0"}"#)).as_deref(),
            Some("s1")
        );
        assert_eq!(
            token_session(&token(r#"{"session_state":"s0"}"#)).as_deref(),
            Some("s0")
        );
        assert_eq!(token_session(&token(r#"{"sid":""}"#)), None);
        assert_eq!(token_session(&token(r#"{"azp":"svc"}"#)), None);
    }

    #[test]
    fn the_page_is_what_the_browser_says_it_is() {
        let with = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert("sec-fetch-site", v.parse().unwrap());
            h
        };
        assert!(from_the_page(&with("same-origin")));
        assert!(from_the_page(&with("same-site")));
        assert!(!from_the_page(&with("cross-site")));
        assert!(!from_the_page(&with("none")));
        assert!(!from_the_page(&HeaderMap::new()));
    }

    #[test]
    fn a_ticket_reads_once_for_its_reviewer_request_and_session() {
        let (download, reviewer) = (Uuid::new_v4(), Uuid::new_v4());
        let ticket = Ticket {
            download_id: download,
            reviewer,
            session: "s1".into(),
            expires_at: 100,
        };
        let mut p = Previews::default();
        p.tickets.insert(ticket_hash("t"), ticket.clone());
        // Somebody else's, another request, another session, a wrong ticket: refused, still there.
        assert!(!p.take_ticket(&ticket_hash("t"), download, Uuid::new_v4(), "s1", 10));
        assert!(!p.take_ticket(&ticket_hash("t"), Uuid::new_v4(), reviewer, "s1", 10));
        assert!(!p.take_ticket(&ticket_hash("t"), download, reviewer, "s2", 10));
        assert!(!p.take_ticket(&ticket_hash("u"), download, reviewer, "s1", 10));
        assert!(p.take_ticket(&ticket_hash("t"), download, reviewer, "s1", 10));
        // Spent.
        assert!(!p.take_ticket(&ticket_hash("t"), download, reviewer, "s1", 10));
        // Expired.
        p.tickets.insert(ticket_hash("t"), ticket);
        assert!(!p.take_ticket(&ticket_hash("t"), download, reviewer, "s1", 100));
        assert!(p.tickets.is_empty());
    }

    #[test]
    fn only_text_has_a_beginning_and_it_is_cut_whole() {
        assert_eq!(
            text_beginning(b"fn main() {}"),
            Some(("fn main() {}".into(), false))
        );
        assert_eq!(text_beginning(b"a\0b"), None);
        assert_eq!(text_beginning(&[0xff, 0xfe, 0x41]), None);
        let mut long = "é".repeat(PREVIEW_BYTES); // two bytes each
        long.push('x');
        let (text, truncated) = text_beginning(long.as_bytes()).unwrap();
        assert!(truncated);
        assert_eq!(text.len(), PREVIEW_BYTES);
        // A cut through a character keeps only whole ones.
        let odd = format!("a{}", "é".repeat(PREVIEW_BYTES));
        let (text, _) = text_beginning(odd.as_bytes()).unwrap();
        assert_eq!(text.len(), PREVIEW_BYTES - 1);
    }
}
