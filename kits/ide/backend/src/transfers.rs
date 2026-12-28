//! Reviewed downloads out of an IDE session (#1305).
//!
//! Where the edition guarantees reviewed transfers
//! (`studio_kit_ports::composition::TRANSFERS_REVIEWED`), the core's IDE
//! proxy refuses the IDE's own download paths, so a file leaves a session
//! only through here:
//!
//! 1. the person asks (`POST /studio-theia/v1/transfers/downloads`, needs
//!    `session.open`): the backend reads the file out of the person's live
//!    session over the control channel (`readFile`, a token only the backend
//!    holds), hashes it and checks it itself: no directory, no archive (by
//!    name and by content), not too large, not the same content as a request
//!    of theirs still pending, within the person's daily count and volume
//!    (the limits: [`crate::transfer_limits`]);
//! 2. a reviewer of the organization (`transfer.review`), never the person
//!    who asked, approves or declines it
//!    (`POST .../downloads/{download_id}/decision`), seeing how many times
//!    the person already downloaded the same content and, for a text file,
//!    its beginning ([`crate::transfer_previews`]); open requests are in the
//!    reviewer's Inbox (the MCP `inbox` tool's `download` items);
//! 3. the person fetches it once (`GET .../downloads/{download_id}/content`)
//!    while the approval holds: the backend reads the file again, serves
//!    it only if its hash is still the one approved, and marks it served
//!    before the first byte leaves, so a second fetch is refused.
//!
//! Every request, refusal, decision and served download is in the
//! organization's audit; serving and deciding are gated, so where the audit
//! is guaranteed neither happens unrecorded. The requests are kept on the
//! organization as one document only this gear writes (`KitRecords`), with
//! the organization's narrowing of the limits; entries older than the
//! limits' retention are dropped.

use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::{Extension, Router};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::audit::{Audit, AuditEvent, Outcome};
use studio_kit_ports::reach::{NotReached, Reached};
use studio_kit_ports::records::{KitRecords, RecordConflict};

use crate::sdk::SessionTarget;
use crate::service::TheiaService;
use crate::transfer_limits::{Narrowing, TransferLimits};
use studio_kit_ports::transfers::{OutputFile, TransferApprovals};

pub(crate) const GEAR: &str = "studio-theia";

/// The metadata type the requests are kept under, on the organization.
pub const TRANSFERS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.theia.transfers.v1~";

inventory::submit! {
    studio_kit_ports::access::GearHeldMetadata {
        gear: GEAR,
        type_ids: &[TRANSFERS_METADATA_TYPE],
    }
}

inventory::submit! {
    studio_kit_ports::gts_inventory::ProfileDeclaredType {
        gear: GEAR,
        type_id: TRANSFERS_METADATA_TYPE,
    }
}

/// To ask for a download: what opens the IDE.
const REQUEST_PRIVILEGE: &str = "session.open";
/// To approve or decline one.
pub const REVIEW_PRIVILEGE: &str = "transfer.review";

inventory::submit! {
    studio_kit_ports::access::Privilege {
        kit: "ide",
        id: REVIEW_PRIVILEGE,
        order: 520,
        roles: &[studio_kit_ports::access::SeededRole::Admin],
        group: "IDE sessions",
        label: "Review downloads out of IDE sessions",
    }
}

/* ── The audit ── */

/// A person asked to download a file out of their session.
pub const DOWNLOAD_REQUESTED: &str = "file_transfer.download_requested";
/// A reviewer approved a download.
pub const DOWNLOAD_APPROVED: &str = "file_transfer.download_approved";
/// A reviewer declined a download.
pub const DOWNLOAD_DECLINED: &str = "file_transfer.download_declined";
/// An approved download was served to the person who asked.
pub const DOWNLOADED: &str = "file_transfer.downloaded";
/// A request or a fetch was refused (an archive, a limit, a repeat, ...).
pub const TRANSFER_REFUSED: &str = "file_transfer.refused";

const ROUTE_REQUEST: &str = "POST /studio-theia/v1/transfers/downloads";
const ROUTE_DECIDE: &str = "POST /studio-theia/v1/transfers/downloads/{download_id}/decision";
const ROUTE_CONTENT: &str = "GET /studio-theia/v1/transfers/downloads/{download_id}/content";

inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: DOWNLOAD_REQUESTED,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &[ROUTE_REQUEST],
        detail: &["download_id", "project_id", "bytes", "sha256", "already_downloaded"],
        summary: "A person asked to download a file out of their IDE session; a reviewer decides.",
    }
}
inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: DOWNLOAD_APPROVED,
        gate: studio_kit_ports::audit::Gate::Gated,
        routes: &[ROUTE_DECIDE],
        detail: &["download_id", "project_id", "requested_by", "bytes", "sha256", "already_downloaded"],
        summary: "A reviewer approved a download out of an IDE session.",
    }
}
inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: DOWNLOAD_DECLINED,
        gate: studio_kit_ports::audit::Gate::Gated,
        routes: &[ROUTE_DECIDE],
        detail: &["download_id", "project_id", "requested_by", "bytes", "sha256", "already_downloaded"],
        summary: "A reviewer declined a download out of an IDE session.",
    }
}
inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: DOWNLOADED,
        gate: studio_kit_ports::audit::Gate::Gated,
        routes: &[ROUTE_CONTENT],
        detail: &["download_id", "project_id", "bytes", "sha256", "approved_by"],
        summary: "An approved download was served, once, to the person who asked for it.",
    }
}
inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: GEAR,
        action: TRANSFER_REFUSED,
        gate: studio_kit_ports::audit::Gate::Noted,
        routes: &[ROUTE_REQUEST, ROUTE_CONTENT],
        detail: &["code", "direction", "download_id", "project_id", "bytes"],
        summary: "A download out of an IDE session was refused, with its code.",
    }
}

/* ── Limits and codes ── */

const DAY_SECS: i64 = 24 * 3600;
/// How many times a write that raced another is redone.
const WRITE_ATTEMPTS: usize = 4;

/// A directory leaves a session only as an archive: refused.
pub const TRANSFER_DIRECTORY_REFUSED: &str = "TRANSFER_DIRECTORY_REFUSED";
/// An archive (zip, tar, a git bundle, ...), by its name or its content.
pub const TRANSFER_ARCHIVE_REFUSED: &str = "TRANSFER_ARCHIVE_REFUSED";
/// Larger than the limits' largest file.
pub const TRANSFER_TOO_LARGE: &str = "TRANSFER_TOO_LARGE";
/// Over the person's daily count or volume.
pub const TRANSFER_LIMIT_REACHED: &str = "TRANSFER_LIMIT_REACHED";
/// A request for a build's output, fetched from the build's outputs.
pub const TRANSFER_FROM_BUILD_OUTPUTS: &str = "TRANSFER_FROM_BUILD_OUTPUTS";
/// A request of the person's for the same content is still pending.
pub const TRANSFER_REPEATED: &str = "TRANSFER_REPEATED";
/// No such file in the workspace, or a path that leaves it.
pub const TRANSFER_FILE_NOT_FOUND: &str = "TRANSFER_FILE_NOT_FOUND";
/// Asking needs `session.open`.
pub const TRANSFER_REQUEST_DENIED: &str = "TRANSFER_REQUEST_DENIED";
/// Deciding needs `transfer.review`.
pub const TRANSFER_REVIEW_DENIED: &str = "TRANSFER_REVIEW_DENIED";
/// Nobody reviews their own download.
pub const TRANSFER_SELF_REVIEW: &str = "TRANSFER_SELF_REVIEW";
/// Decided already.
pub const TRANSFER_NOT_PENDING: &str = "TRANSFER_NOT_PENDING";
/// Not approved (pending or declined).
pub const TRANSFER_NOT_APPROVED: &str = "TRANSFER_NOT_APPROVED";
/// Approved longer ago than the limits' approval holds, and never fetched.
pub const TRANSFER_EXPIRED: &str = "TRANSFER_EXPIRED";
/// Served already: an approved download is served once.
pub const TRANSFER_ALREADY_SERVED: &str = "TRANSFER_ALREADY_SERVED";
/// The file in the session is no longer the one approved.
pub const TRANSFER_CONTENT_CHANGED: &str = "TRANSFER_CONTENT_CHANGED";

/// Names a session's file may not have: archives and packed repositories.
const ARCHIVE_EXTENSIONS: &[&str] = &[
    "zip", "jar", "war", "ear", "apk", "aar", "ipa", "whl", "egg", "nupkg", "crate", "vsix", "tar",
    "tgz", "tbz", "tbz2", "txz", "tzst", "gz", "bz2", "xz", "zst", "lz", "lz4", "lzma", "z", "7z",
    "rar", "cab", "iso", "dmg", "deb", "rpm", "ar", "cpio", "bundle", "pack", "asar",
];

/// Whether `path` or `bytes` is an archive: by its extension, or by the
/// signature its content starts with (zip, gzip, bzip2, xz, zstd, 7z, rar,
/// lz4, lzip, cab, ar, xar, a tar's `ustar`, a git bundle or pack).
pub fn is_archive(path: &str, bytes: &[u8]) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    if let Some((_, ext)) = name.rsplit_once('.')
        && ARCHIVE_EXTENSIONS.contains(&ext)
    {
        return true;
    }
    const SIGNATURES: &[&[u8]] = &[
        b"PK\x03\x04",
        b"PK\x05\x06",
        b"PK\x07\x08",
        b"\x1f\x8b",
        b"BZh",
        b"\xfd7zXZ\x00",
        b"\x28\xb5\x2f\xfd",
        b"7z\xbc\xaf\x27\x1c",
        b"Rar!\x1a\x07",
        b"\x04\x22\x4d\x18",
        b"LZIP",
        b"MSCF",
        b"!<arch>",
        b"xar!",
        b"# v2 git bundle",
        b"# v3 git bundle",
        b"PACK\x00\x00\x00",
        b"\x1f\x9d",
    ];
    if SIGNATURES.iter().any(|s| bytes.starts_with(s)) {
        return true;
    }
    bytes.len() > 262 && &bytes[257..262] == b"ustar"
}

/* ── What is kept ── */

/// Where a download stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Pending,
    Approved,
    Declined,
    Served,
}

impl DownloadState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Declined => "declined",
            Self::Served => "served",
        }
    }
}

/// One download request, as kept on the organization.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadRecord {
    pub id: Uuid,
    pub project_id: Uuid,
    /// The workspace path, relative to the session's root.
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub requested_by: Uuid,
    /// Unix seconds.
    pub requested_at: i64,
    #[serde(default)]
    pub reason: Option<String>,
    pub state: DownloadState,
    #[serde(default)]
    pub decided_by: Option<Uuid>,
    #[serde(default)]
    pub decided_at: Option<i64>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub served_at: Option<i64>,
    /// Whether the reviewer can read its beginning.
    #[serde(default)]
    pub preview: PreviewState,
    /// A file of a build's outputs rather than of a session (#1306): fetched
    /// from the build's outputs once approved, never from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputSource>,
}

/// A file of a build's outputs: a CI artifact, or one file of a release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSource {
    pub output_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
}

impl DownloadRecord {
    /// What a repeat is told by: a session file's content (its SHA-256), or
    /// the build output's file.
    pub(crate) fn key(&self) -> String {
        match &self.output {
            None => self.sha256.clone(),
            Some(o) => output_key(&o.output_id, o.asset.as_deref()),
        }
    }
}

fn output_key(output_id: &str, asset: Option<&str>) -> String {
    format!("output:{output_id}/{}", asset.unwrap_or(""))
}

/// Whether a request's beginning is kept for its reviewer
/// ([`crate::transfer_previews`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewState {
    /// A text file: its beginning is kept while the request is pending.
    Kept,
    /// Not a text file: the reviewer sees its path, size, hash and reason.
    #[default]
    Binary,
    /// A text file whose beginning could not be kept (the organization's
    /// pending previews are full, or the write failed).
    NotKept,
}

impl PreviewState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::Binary => "binary",
            Self::NotKept => "not_kept",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Ledger {
    #[serde(default)]
    pub(crate) downloads: Vec<DownloadRecord>,
    /// The organization's narrowing of the installation's limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) narrowing: Option<Narrowing>,
}

impl Ledger {
    /// Drop what is older than `keep_secs` and no longer waits on anyone.
    fn prune(&mut self, now: i64, keep_secs: i64) {
        let horizon = now.saturating_sub(keep_secs);
        self.downloads
            .retain(|d| d.requested_at >= horizon || d.state == DownloadState::Pending);
    }

    /// The limits that apply to the organization under `ceiling`.
    pub(crate) fn limits(&self, ceiling: TransferLimits) -> TransferLimits {
        ceiling.narrowed(self.narrowing.as_ref())
    }

    /// How many times `person` was served content `sha256`.
    fn served(&self, person: Uuid, key: &str) -> usize {
        self.downloads
            .iter()
            .filter(|d| {
                d.requested_by == person && d.state == DownloadState::Served && d.key() == key
            })
            .count()
    }

    /// Why `person` may not ask for `bytes` of content `key` (a session
    /// file's SHA-256, a build output's file: [`DownloadRecord::key`]) now, or
    /// `None`: a pending request for the same content, then the daily count,
    /// then the daily volume. Content served before may be asked for again:
    /// it needs a new approval, and the reviewer sees how many times it was
    /// served.
    fn refusal_for(
        &self,
        person: Uuid,
        sha256: &str,
        bytes: u64,
        now: i64,
        limits: TransferLimits,
    ) -> Option<&'static str> {
        let mine = || {
            self.downloads
                .iter()
                .filter(move |d| d.requested_by == person)
        };
        if mine().any(|d| d.state == DownloadState::Pending && d.key() == sha256) {
            return Some(TRANSFER_REPEATED);
        }
        let today = || mine().filter(move |d| d.requested_at > now - DAY_SECS);
        if today().count() as u64 >= limits.daily_count {
            return Some(TRANSFER_LIMIT_REACHED);
        }
        let volume: u64 = today()
            .filter(|d| d.state != DownloadState::Declined)
            .map(|d| d.bytes)
            .sum();
        if volume.saturating_add(bytes) > limits.daily_bytes {
            return Some(TRANSFER_LIMIT_REACHED);
        }
        None
    }
}

pub(crate) fn now_secs() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

pub(crate) fn rfc3339(secs: i64) -> Option<String> {
    OffsetDateTime::from_unix_timestamp(secs)
        .ok()?
        .format(&time::format_description::well_known::Rfc3339)
        .ok()
}

/* ── REST ── */

/// Errors about a download out of an IDE session.
#[resource_error(gts_id!("cf.studio.theia.transfer.v1~"))]
pub struct TransferError;

pub(crate) struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// What the routes need.
#[derive(Clone)]
pub struct TransferRoutes {
    pub hub: Arc<ClientHub>,
    pub authority: Option<Arc<dyn studio_kit_ports::org::OrgAuthority>>,
    pub audit: Audit,
    /// The bridge; `None` while it is switched off.
    pub service: Option<Arc<TheiaService>>,
    /// The installation's limits ([`crate::transfer_limits`]).
    pub ceiling: TransferLimits,
    /// The OAuth clients a pending download's text is shown to: the
    /// portal's ([`crate::transfer_previews`]).
    pub preview_clients: Arc<[String]>,
}

/// Ask to download one file out of the project's live IDE session.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct RequestDownloadRequest {
    pub project_id: Uuid,
    /// A file of the caller's live IDE session, relative to the workspace's
    /// root; or else `output_id`.
    #[serde(default)]
    pub path: Option<String>,
    /// A build's output (#1306): a CI artifact, or with `asset` one file of a
    /// release. Fetched from the build's outputs once approved.
    #[serde(default)]
    pub output_id: Option<String>,
    /// The release's file, for a release's output.
    #[serde(default)]
    pub asset: Option<String>,
    /// Why, for the reviewer.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Approve or decline a download.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct DecideDownloadRequest {
    /// `approve` or `decline`.
    pub action: String,
    /// What the reviewer says; needed to decline.
    #[serde(default)]
    pub note: Option<String>,
}

/// One download request.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct DownloadDto {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub requested_by: Uuid,
    pub requested_at: Option<String>,
    pub reason: Option<String>,
    /// `pending`, `approved`, `declined` or `served`.
    pub state: String,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<String>,
    pub note: Option<String>,
    pub served_at: Option<String>,
    /// Until when an approved download may be fetched.
    pub expires_at: Option<String>,
    /// How many times the person was already served the same content.
    pub already_downloaded: u32,
    /// `kept` (a text file: its reviewer can read its beginning), `binary`
    /// or `not_kept`.
    pub preview: String,
    /// For a file of a build's outputs (#1306): the output, fetched from the
    /// build's outputs once approved; absent for a session's file.
    pub output_id: Option<String>,
    /// The release's file, for a release's output.
    pub asset: Option<String>,
}

/// Download requests.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct DownloadListDto {
    pub items: Vec<DownloadDto>,
    /// How many requests there are; the list is not paged, so `items.len()`.
    pub total: u32,
}

pub(crate) fn dto(
    org: Uuid,
    d: &DownloadRecord,
    ledger: &Ledger,
    limits: TransferLimits,
) -> DownloadDto {
    DownloadDto {
        id: d.id,
        organization_id: org,
        project_id: d.project_id,
        path: d.path.clone(),
        bytes: d.bytes,
        sha256: d.sha256.clone(),
        requested_by: d.requested_by,
        requested_at: rfc3339(d.requested_at),
        reason: d.reason.clone(),
        state: d.state.as_str().to_owned(),
        decided_by: d.decided_by,
        decided_at: d.decided_at.and_then(rfc3339),
        note: d.note.clone(),
        served_at: d.served_at.and_then(rfc3339),
        expires_at: match d.state {
            DownloadState::Approved => d
                .decided_at
                .and_then(|t| rfc3339(t.saturating_add(limits.approval_secs()))),
            _ => None,
        },
        already_downloaded: u32::try_from(ledger.served(d.requested_by, &d.key()))
            .unwrap_or(u32::MAX),
        preview: d.preview.as_str().to_owned(),
        output_id: d.output.as_ref().map(|o| o.output_id.clone()),
        asset: d.output.as_ref().and_then(|o| o.asset.clone()),
    }
}

/// `?organization_id=&state=`.
#[derive(Debug, Deserialize)]
struct ListQuery {
    organization_id: Option<Uuid>,
    state: Option<String>,
    /// Only what the caller may decide: others' pending requests, and none
    /// for a caller who does not review.
    #[serde(default)]
    review: bool,
    /// Only the caller's own requests, a reviewer's too.
    #[serde(default)]
    mine: bool,
}

/// `?organization_id=`.
#[derive(Debug, Deserialize)]
pub(crate) struct OrganizationQuery {
    pub(crate) organization_id: Option<Uuid>,
}

pub(crate) fn unavailable(e: impl std::fmt::Display) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(e.to_string())
        .create()
}

pub(crate) fn records(hub: &ClientHub) -> ApiResult<Arc<dyn KitRecords>> {
    hub.get::<dyn KitRecords>()
        .map_err(|_| unavailable("the kits' records are not available"))
}

pub(crate) fn denied(code: &'static str) -> CanonicalError {
    TransferError::permission_denied()
        .with_reason(code)
        .create()
}

pub(crate) fn precondition(subject: String, why: &str, code: &'static str) -> CanonicalError {
    TransferError::failed_precondition()
        .with_precondition_violation(subject, why.to_owned(), code)
        .create()
}

pub(crate) fn not_reached(e: NotReached, what: Uuid) -> CanonicalError {
    match e {
        NotReached::Refused(_) => TransferError::not_found("Not found")
            .with_resource(what.to_string())
            .create(),
        NotReached::Unavailable(why) => unavailable(why),
    }
}

pub(crate) async fn may(
    routes: &TransferRoutes,
    ctx: &SecurityContext,
    org: Uuid,
    privilege: &str,
    administer: bool,
) -> ApiResult<bool> {
    let Some(authority) = &routes.authority else {
        return Err(unavailable(
            "studio-user is not available, so who may move files out of a session is unknown",
        ));
    };
    Ok(if administer {
        authority.may_administer(ctx, org, privilege).await
    } else {
        authority.may_use(ctx, org, privilege).await
    })
}

pub(crate) async fn load(
    records: &dyn KitRecords,
    at: &Reached,
) -> ApiResult<(Ledger, Option<i64>)> {
    let row = records
        .load(GEAR, at, at.tenant(), TRANSFERS_METADATA_TYPE)
        .await
        .map_err(|e| unavailable(format!("{e:#}")))?;
    Ok(match row {
        None => (Ledger::default(), None),
        Some(row) => (
            serde_json::from_value(row.value).unwrap_or_default(),
            Some(row.version),
        ),
    })
}

/// Change the organization's ledger with `change`, redone when another
/// write raced it. `change` answers what to give back, or a refusal that
/// leaves the ledger as it was.
pub(crate) async fn update<T>(
    records: &dyn KitRecords,
    at: &Reached,
    ceiling: TransferLimits,
    mut change: impl FnMut(&mut Ledger) -> ApiResult<T>,
) -> ApiResult<T> {
    for _ in 0..WRITE_ATTEMPTS {
        let (mut ledger, version) = load(records, at).await?;
        let answer = change(&mut ledger)?;
        let keep = ledger.limits(ceiling).keep_secs();
        ledger.prune(now_secs(), keep);
        let value = serde_json::to_value(&ledger).map_err(unavailable)?;
        match records
            .save(
                GEAR,
                at,
                at.tenant(),
                TRANSFERS_METADATA_TYPE,
                value,
                version,
            )
            .await
        {
            Ok(()) => return Ok(answer),
            Err(e) if e.downcast_ref::<RecordConflict>().is_some() => continue,
            Err(e) => return Err(unavailable(format!("{e:#}"))),
        }
    }
    Err(unavailable(
        "the organization's downloads kept changing; try again",
    ))
}

/// What the session answers `readFile` with.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ReadAnswer {
    File {
        #[serde(rename = "contentBase64")]
        content_base64: String,
    },
    Directory,
    TooLarge {
        size: u64,
    },
    Missing,
    NotAFile,
    Outside,
}

/// The file's bytes, read out of the caller's live session on `project`.
async fn read_file(
    routes: &TransferRoutes,
    ctx: &SecurityContext,
    project: Uuid,
    path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, ReadRefusal> {
    let Some(service) = &routes.service else {
        return Err(ReadRefusal::Unavailable(
            "the IDE bridge is switched off in this deployment".to_owned(),
        ));
    };
    let answer: ReadAnswer = service
        .call(
            ctx,
            &SessionTarget {
                workspace_id: project,
            },
            "readFile",
            &json!({ "path": path, "maxBytes": max_bytes }),
        )
        .await
        .map_err(ReadRefusal::Session)?;
    match answer {
        ReadAnswer::File { content_base64 } => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(content_base64.as_bytes())
                .map_err(|e| {
                    ReadRefusal::Unavailable(format!("the session's answer is not base64: {e}"))
                })?;
            if bytes.len() as u64 > max_bytes {
                return Err(ReadRefusal::Code(TRANSFER_TOO_LARGE, bytes.len() as u64));
            }
            Ok(bytes)
        }
        ReadAnswer::Directory => Err(ReadRefusal::Code(TRANSFER_DIRECTORY_REFUSED, 0)),
        ReadAnswer::TooLarge { size } => Err(ReadRefusal::Code(TRANSFER_TOO_LARGE, size)),
        ReadAnswer::Missing | ReadAnswer::NotAFile | ReadAnswer::Outside => {
            Err(ReadRefusal::Code(TRANSFER_FILE_NOT_FOUND, 0))
        }
    }
}

enum ReadRefusal {
    /// A refusal of the file itself, with its size where known.
    Code(&'static str, u64),
    /// The session could not be asked (none live, not the caller's, ...).
    Session(CanonicalError),
    Unavailable(String),
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// A clean workspace-relative path, or `None` for one that could leave it.
/// An absolute path is kept as it is: the session resolves it and refuses
/// one outside its workspace (the IDE names files by their absolute path).
fn clean_path(raw: &str) -> Option<String> {
    let path = raw.trim().replace('\\', "/");
    let rest = path.trim_start_matches('/');
    if rest.is_empty() || path.len() > 1024 || rest.split('/').any(|p| p == "..") {
        return None;
    }
    Some(path)
}

/// Note a refusal in the organization's audit, and answer it.
#[allow(clippy::too_many_arguments)]
async fn refused(
    routes: &TransferRoutes,
    ctx: &SecurityContext,
    org: Uuid,
    project: Uuid,
    subject: &str,
    download: Option<Uuid>,
    code: &'static str,
    bytes: u64,
) -> CanonicalError {
    let mut event = AuditEvent::new(ctx, org, GEAR, TRANSFER_REFUSED)
        .on(subject)
        .with(json!({
            "code": code,
            "direction": "download",
            "download_id": download,
            "project_id": project,
            "bytes": bytes,
        }));
    event.outcome = Outcome::Refused;
    routes.audit.note(ctx, event).await;
    let why: String = match code {
        TRANSFER_DIRECTORY_REFUSED => "a directory leaves a session only as an archive, and archives do not leave it: ask for its files one by one".to_owned(),
        TRANSFER_ARCHIVE_REFUSED => "archives (zip, tar, a git bundle and the like) do not leave a session".to_owned(),
        TRANSFER_TOO_LARGE => "the file is larger than the organization's downloads may be".to_owned(),
        TRANSFER_LIMIT_REACHED => "over the organization's downloads per person in 24 hours".to_owned(),
        TRANSFER_REPEATED => "a request of yours for this content is still waiting for a reviewer".to_owned(),
        TRANSFER_FILE_NOT_FOUND => "no such file in the session's workspace".to_owned(),
        TRANSFER_CONTENT_CHANGED => "the file changed since it was approved: ask again".to_owned(),
        _ => code.to_owned(),
    };
    match code {
        TRANSFER_FILE_NOT_FOUND => TransferError::not_found(why)
            .with_resource(subject.to_owned())
            .create(),
        TRANSFER_CONTENT_CHANGED => precondition(format!("download:{subject}"), &why, code),
        // The reason is the code; the route's description says what each means.
        _ => TransferError::permission_denied()
            .with_reason(code)
            .create(),
    }
}

async fn request_download(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    Json(body): Json<RequestDownloadRequest>,
) -> ApiResult<(StatusCode, Json<DownloadDto>)> {
    if body.output_id.is_some() {
        return request_output(ctx, routes, body).await;
    }
    let path = clean_path(body.path.as_deref().unwrap_or("")).ok_or_else(|| {
        TransferError::invalid_argument()
            .with_field_violation("path", "a path inside the workspace", "INVALID")
            .create()
    })?;
    let at = studio_kit_ports::reach::reach_organization_of(&routes.hub, &ctx, body.project_id)
        .await
        .map_err(|e| not_reached(e, body.project_id))?;
    let org = at.tenant();
    if !may(&routes, &ctx, org, REQUEST_PRIVILEGE, false).await? {
        return Err(denied(TRANSFER_REQUEST_DENIED));
    }
    let person = ctx.subject_id();
    let records = records(&routes.hub)?;
    let (ledger, _) = load(records.as_ref(), &at).await?;
    let limits = ledger.limits(routes.ceiling);
    let bytes = match read_file(&routes, &ctx, body.project_id, &path, limits.max_file_bytes).await
    {
        Ok(bytes) => bytes,
        Err(ReadRefusal::Code(code, size)) => {
            return Err(
                refused(&routes, &ctx, org, body.project_id, &path, None, code, size).await,
            );
        }
        Err(ReadRefusal::Session(e)) => return Err(e),
        Err(ReadRefusal::Unavailable(why)) => return Err(unavailable(why)),
    };
    let size = bytes.len() as u64;
    if is_archive(&path, &bytes) {
        return Err(refused(
            &routes,
            &ctx,
            org,
            body.project_id,
            &path,
            None,
            TRANSFER_ARCHIVE_REFUSED,
            size,
        )
        .await);
    }
    let sha256 = sha256_hex(&bytes);
    // Refused before its preview is kept, where the ledger already says so;
    // the write below says it again against the ledger as it then is.
    if let Some(code) = ledger.refusal_for(person, &sha256, size, now_secs(), limits) {
        return Err(refused(&routes, &ctx, org, body.project_id, &path, None, code, size).await);
    }
    let id = Uuid::new_v4();
    let decided: Vec<Uuid> = ledger
        .downloads
        .iter()
        .filter(|d| d.state != DownloadState::Pending)
        .map(|d| d.id)
        .collect();
    let preview = crate::transfer_previews::keep(records.as_ref(), &at, id, &bytes, &decided).await;
    drop(bytes);
    let record = DownloadRecord {
        id,
        project_id: body.project_id,
        path: path.clone(),
        bytes: size,
        sha256: sha256.clone(),
        requested_by: person,
        requested_at: now_secs(),
        reason: body
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| r.chars().take(2000).collect()),
        state: DownloadState::Pending,
        decided_by: None,
        decided_at: None,
        note: None,
        served_at: None,
        preview,
        output: None,
    };
    file_request(&routes, &ctx, &at, record).await
}

/// File `record` in the organization's ledger, refused where the person's
/// pending request or daily limits say so, and note it.
async fn file_request(
    routes: &TransferRoutes,
    ctx: &SecurityContext,
    at: &Reached,
    record: DownloadRecord,
) -> ApiResult<(StatusCode, Json<DownloadDto>)> {
    let org = at.tenant();
    let records = records(&routes.hub)?;
    let ceiling = routes.ceiling;
    let (person, key, size) = (record.requested_by, record.key(), record.bytes);
    let outcome = update(records.as_ref(), at, ceiling, |ledger| {
        let limits = ledger.limits(ceiling);
        if let Some(code) = ledger.refusal_for(person, &key, size, now_secs(), limits) {
            return Ok(Err(code));
        }
        ledger.downloads.push(record.clone());
        Ok(Ok(dto(org, &record, ledger, limits)))
    })
    .await?;
    let answer = match outcome {
        Ok(answer) => answer,
        Err(code) => {
            crate::transfer_previews::forget(records.as_ref(), at, record.id).await;
            return Err(refused(
                routes,
                ctx,
                org,
                record.project_id,
                &record.path,
                None,
                code,
                size,
            )
            .await);
        }
    };
    let event = AuditEvent::new(ctx, org, GEAR, DOWNLOAD_REQUESTED)
        .on(record.path.clone())
        .with(json!({
            "download_id": record.id,
            "project_id": record.project_id,
            "bytes": size,
            "sha256": (!record.sha256.is_empty()).then_some(&record.sha256),
            "already_downloaded": answer.already_downloaded,
        }));
    routes.audit.note(ctx, event).await;
    Ok((StatusCode::ACCEPTED, Json(answer)))
}

/// Ask to download a file of a build's outputs (#1306): the reviewer sees
/// which output and file; once approved, the build's outputs serve it once
/// ([`OutputApprovals`]). Studio does not read it here: its size and hash
/// are the build's, and the build's outputs check it when it is fetched.
async fn request_output(
    ctx: SecurityContext,
    routes: TransferRoutes,
    body: RequestDownloadRequest,
) -> ApiResult<(StatusCode, Json<DownloadDto>)> {
    let clean = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| v.chars().take(500).collect::<String>())
    };
    let Some(output_id) = clean(body.output_id.as_deref()) else {
        return Err(TransferError::invalid_argument()
            .with_field_violation("output_id", "a build output's id", "INVALID")
            .create());
    };
    let asset = clean(body.asset.as_deref());
    let at = studio_kit_ports::reach::reach_organization_of(&routes.hub, &ctx, body.project_id)
        .await
        .map_err(|e| not_reached(e, body.project_id))?;
    if !may(&routes, &ctx, at.tenant(), REQUEST_PRIVILEGE, false).await? {
        return Err(denied(TRANSFER_REQUEST_DENIED));
    }
    let path = match &asset {
        Some(asset) => format!("build output {output_id}: {asset}"),
        None => format!("build output {output_id}"),
    };
    let record = DownloadRecord {
        id: Uuid::new_v4(),
        project_id: body.project_id,
        path,
        bytes: 0,
        sha256: String::new(),
        requested_by: ctx.subject_id(),
        requested_at: now_secs(),
        reason: body
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| r.chars().take(2000).collect()),
        state: DownloadState::Pending,
        decided_by: None,
        decided_at: None,
        note: None,
        served_at: None,
        preview: PreviewState::Binary,
        output: Some(OutputSource { output_id, asset }),
    };
    file_request(&routes, &ctx, &at, record).await
}

/// The build outputs' question (`studio_kit_ports::transfers`): an approved
/// request of the caller's for one file of a build's outputs, taken once.
pub struct OutputApprovals {
    pub routes: TransferRoutes,
}

#[async_trait::async_trait]
impl TransferApprovals for OutputApprovals {
    async fn take_output(&self, ctx: &SecurityContext, file: &OutputFile) -> anyhow::Result<bool> {
        let routes = &self.routes;
        let at = studio_kit_ports::reach::reach_organization_of(&routes.hub, ctx, file.project_id)
            .await
            .map_err(|e| anyhow::anyhow!("the project's organization is not reached: {e:?}"))?;
        let records = records(&routes.hub).map_err(|e| anyhow::anyhow!("{e}"))?;
        let (ledger, _) = load(records.as_ref(), &at)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let me = ctx.subject_id();
        let now = now_secs();
        let valid = ledger.limits(routes.ceiling).approval_secs();
        let wanted = output_key(&file.output_id, file.asset.as_deref());
        let found = ledger.downloads.iter().find(|d| {
            d.requested_by == me
                && d.project_id == file.project_id
                && d.state == DownloadState::Approved
                && d.output.is_some()
                && d.key() == wanted
                && d.decided_at.is_some_and(|t| now <= t.saturating_add(valid))
        });
        let Some(found) = found.cloned() else {
            return Ok(false);
        };
        let detail = json!({
            "download_id": found.id,
            "project_id": found.project_id,
            "bytes": found.bytes,
            "sha256": null,
            "approved_by": found.decided_by,
        });
        let event = AuditEvent::new(ctx, at.tenant(), GEAR, DOWNLOADED)
            .on(found.path.clone())
            .with(detail.clone());
        // Gated: where the audit cannot keep it, the download is held.
        let attempt = routes
            .audit
            .attempt(ctx, event)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let id = found.id;
        let marked = update(records.as_ref(), &at, routes.ceiling, |ledger| {
            match ledger.downloads.iter_mut().find(|d| d.id == id) {
                Some(d) if d.state == DownloadState::Approved => {
                    d.state = DownloadState::Served;
                    d.served_at = Some(now_secs());
                    Ok(true)
                }
                // Taken by a download racing this one.
                _ => Ok(false),
            }
        })
        .await;
        match marked {
            Ok(true) => {
                attempt.done(detail).await;
                Ok(true)
            }
            Ok(false) => {
                attempt.failed("served already".to_owned()).await;
                Ok(false)
            }
            Err(e) => {
                attempt.failed(e.to_string()).await;
                Err(anyhow::anyhow!("{e}"))
            }
        }
    }
}

async fn list_downloads(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<DownloadListDto>> {
    let org = query
        .organization_id
        .unwrap_or_else(|| ctx.subject_tenant_id());
    let at = studio_kit_ports::reach::reach(&routes.hub, &ctx, org)
        .await
        .map_err(|e| not_reached(e, org))?;
    let reviewer = may(&routes, &ctx, at.tenant(), REVIEW_PRIVILEGE, true).await?;
    let records = records(&routes.hub)?;
    let (ledger, _) = load(records.as_ref(), &at).await?;
    let me = ctx.subject_id();
    let limits = ledger.limits(routes.ceiling);
    let mut items: Vec<DownloadDto> = ledger
        .downloads
        .iter()
        .filter(|d| (reviewer && !query.mine) || d.requested_by == me)
        .filter(|d| {
            !query.review || (reviewer && d.requested_by != me && d.state == DownloadState::Pending)
        })
        .filter(|d| query.state.as_deref().is_none_or(|s| s == d.state.as_str()))
        .map(|d| dto(at.tenant(), d, &ledger, limits))
        .collect();
    items.reverse();
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(DownloadListDto { items, total }))
}

async fn decide_download(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    Path(download_id): Path<Uuid>,
    Query(query): Query<OrganizationQuery>,
    Json(body): Json<DecideDownloadRequest>,
) -> ApiResult<Json<DownloadDto>> {
    let approve = match body.action.trim() {
        "approve" => true,
        "decline" => false,
        other => {
            return Err(TransferError::invalid_argument()
                .with_field_violation(
                    "action",
                    format!("`approve` or `decline`, not `{other}`"),
                    "INVALID",
                )
                .create());
        }
    };
    let note = body
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(2000).collect::<String>());
    if !approve && note.is_none() {
        return Err(TransferError::invalid_argument()
            .with_field_violation("note", "a decline says why", "REQUIRED")
            .create());
    }
    let org = query
        .organization_id
        .unwrap_or_else(|| ctx.subject_tenant_id());
    let at = studio_kit_ports::reach::reach(&routes.hub, &ctx, org)
        .await
        .map_err(|e| not_reached(e, org))?;
    if !may(&routes, &ctx, at.tenant(), REVIEW_PRIVILEGE, true).await? {
        return Err(denied(TRANSFER_REVIEW_DENIED));
    }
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
            "the download was decided already",
            TRANSFER_NOT_PENDING,
        ));
    }
    let action = if approve {
        DOWNLOAD_APPROVED
    } else {
        DOWNLOAD_DECLINED
    };
    let detail = json!({
        "download_id": download_id,
        "project_id": found.project_id,
        "requested_by": found.requested_by,
        "bytes": found.bytes,
        "sha256": found.sha256,
        "already_downloaded": ledger.served(found.requested_by, &found.key()),
    });
    let event = AuditEvent::new(&ctx, at.tenant(), GEAR, action)
        .on(found.path.clone())
        .with(detail.clone());
    let attempt = routes.audit.attempt(&ctx, event).await.map_err(|e| {
        CanonicalError::service_unavailable()
            .with_detail(format!(
                "the audit could not keep the decision, so nothing changed: {e}"
            ))
            .create()
    })?;
    let me = ctx.subject_id();
    let ceiling = routes.ceiling;
    let decided = update(records.as_ref(), &at, ceiling, |ledger| {
        let Some(d) = ledger.downloads.iter_mut().find(|d| d.id == download_id) else {
            return Err(TransferError::not_found("No such download")
                .with_resource(download_id.to_string())
                .create());
        };
        if d.state != DownloadState::Pending {
            return Err(precondition(
                format!("download:{download_id}"),
                "the download was decided already",
                TRANSFER_NOT_PENDING,
            ));
        }
        d.state = if approve {
            DownloadState::Approved
        } else {
            DownloadState::Declined
        };
        d.decided_by = Some(me);
        d.decided_at = Some(now_secs());
        d.note = note.clone();
        let d = d.clone();
        Ok(dto(at.tenant(), &d, ledger, ledger.limits(ceiling)))
    })
    .await;
    match decided {
        Ok(d) => {
            attempt.done(detail).await;
            // Decided: its preview is no longer anybody's to read.
            crate::transfer_previews::forget(records.as_ref(), &at, download_id).await;
            Ok(Json(d))
        }
        Err(e) => {
            attempt.failed(e.to_string()).await;
            Err(e)
        }
    }
}

async fn get_download_content(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
    Path(download_id): Path<Uuid>,
    Query(query): Query<OrganizationQuery>,
) -> ApiResult<axum::response::Response> {
    use axum::http::header;
    let org = query
        .organization_id
        .unwrap_or_else(|| ctx.subject_tenant_id());
    let at = studio_kit_ports::reach::reach(&routes.hub, &ctx, org)
        .await
        .map_err(|e| not_reached(e, org))?;
    let records = records(&routes.hub)?;
    let (ledger, _) = load(records.as_ref(), &at).await?;
    let me = ctx.subject_id();
    // Only the person who asked fetches it; to anyone else it does not exist.
    let found = ledger
        .downloads
        .iter()
        .find(|d| d.id == download_id && d.requested_by == me)
        .cloned()
        .ok_or_else(|| {
            TransferError::not_found("No such download")
                .with_resource(download_id.to_string())
                .create()
        })?;
    let subject = format!("download:{download_id}");
    if found.output.is_some() {
        return Err(precondition(
            subject,
            "a build's output is fetched from the build's outputs once approved, not from here",
            TRANSFER_FROM_BUILD_OUTPUTS,
        ));
    }
    let now = now_secs();
    let limits = ledger.limits(routes.ceiling);
    match found.state {
        DownloadState::Approved => {}
        DownloadState::Served => {
            let _ = refused(
                &routes,
                &ctx,
                at.tenant(),
                found.project_id,
                &found.path,
                Some(download_id),
                TRANSFER_ALREADY_SERVED,
                found.bytes,
            )
            .await;
            return Err(precondition(
                subject,
                "an approved download is served once",
                TRANSFER_ALREADY_SERVED,
            ));
        }
        DownloadState::Pending | DownloadState::Declined => {
            return Err(precondition(
                subject,
                "the download is not approved",
                TRANSFER_NOT_APPROVED,
            ));
        }
    }
    if found
        .decided_at
        .is_none_or(|t| now > t.saturating_add(limits.approval_secs()))
    {
        let _ = refused(
            &routes,
            &ctx,
            at.tenant(),
            found.project_id,
            &found.path,
            Some(download_id),
            TRANSFER_EXPIRED,
            found.bytes,
        )
        .await;
        return Err(precondition(
            subject,
            "the approval no longer holds: ask again",
            TRANSFER_EXPIRED,
        ));
    }
    let bytes = match read_file(
        &routes,
        &ctx,
        found.project_id,
        &found.path,
        limits.max_file_bytes.max(found.bytes),
    )
    .await
    {
        Ok(bytes) => bytes,
        Err(ReadRefusal::Code(code, size)) => {
            return Err(refused(
                &routes,
                &ctx,
                at.tenant(),
                found.project_id,
                &found.path,
                Some(download_id),
                code,
                size,
            )
            .await);
        }
        Err(ReadRefusal::Session(e)) => return Err(e),
        Err(ReadRefusal::Unavailable(why)) => return Err(unavailable(why)),
    };
    if sha256_hex(&bytes) != found.sha256 || is_archive(&found.path, &bytes) {
        return Err(refused(
            &routes,
            &ctx,
            at.tenant(),
            found.project_id,
            &found.path,
            Some(download_id),
            TRANSFER_CONTENT_CHANGED,
            bytes.len() as u64,
        )
        .await);
    }
    let detail = json!({
        "download_id": download_id,
        "project_id": found.project_id,
        "bytes": found.bytes,
        "sha256": found.sha256,
        "approved_by": found.decided_by,
    });
    let event = AuditEvent::new(&ctx, at.tenant(), GEAR, DOWNLOADED)
        .on(found.path.clone())
        .with(detail.clone());
    let attempt = routes.audit.attempt(&ctx, event).await.map_err(|e| {
        CanonicalError::service_unavailable()
            .with_detail(format!(
                "the audit could not keep the download, so nothing was served: {e}"
            ))
            .create()
    })?;
    // Served once: marked before the first byte leaves, so a second fetch,
    // or one racing this, finds it served.
    let marked = update(records.as_ref(), &at, routes.ceiling, |ledger| {
        let Some(d) = ledger.downloads.iter_mut().find(|d| d.id == download_id) else {
            return Err(TransferError::not_found("No such download")
                .with_resource(download_id.to_string())
                .create());
        };
        if d.state != DownloadState::Approved {
            return Err(precondition(
                format!("download:{download_id}"),
                "an approved download is served once",
                TRANSFER_ALREADY_SERVED,
            ));
        }
        d.state = DownloadState::Served;
        d.served_at = Some(now_secs());
        Ok(())
    })
    .await;
    if let Err(e) = marked {
        attempt.failed(e.to_string()).await;
        return Err(e);
    }
    attempt.done(detail).await;
    let name = found
        .path
        .rsplit('/')
        .next()
        .unwrap_or("download")
        .replace(['"', '\r', '\n', '\\'], "_");
    axum::response::Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, bytes.len())
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::from(bytes))
        .map_err(|e| {
            CanonicalError::internal(format!("could not answer the download: {e}")).create()
        })
}

/// A pending download, as the portal's Inbox lists it.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct DownloadInboxItemDto {
    pub id: String,
    pub title: String,
    pub project_id: String,
    pub detail: String,
    pub overdue: bool,
}

/// The pending downloads waiting for the caller's review.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct DownloadInboxListDto {
    pub items: Vec<DownloadInboxItemDto>,
    pub total: u32,
}

/// The caller's home organization's pending downloads, not their own, when
/// they review downloads (`transfer.review`); none otherwise. An Inbox
/// source of kind `endpoint` (the kit's `kit.json`).
async fn inbox_downloads(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<TransferRoutes>,
) -> ApiResult<Json<DownloadInboxListDto>> {
    let org = ctx.subject_tenant_id();
    let none = || {
        Json(DownloadInboxListDto {
            items: Vec::new(),
            total: 0,
        })
    };
    let Ok(at) = studio_kit_ports::reach::reach(&routes.hub, &ctx, org).await else {
        return Ok(none());
    };
    if !may(&routes, &ctx, at.tenant(), REVIEW_PRIVILEGE, true).await? {
        return Ok(none());
    }
    let records = records(&routes.hub)?;
    let (ledger, _) = load(records.as_ref(), &at).await?;
    let me = ctx.subject_id();
    let items: Vec<DownloadInboxItemDto> = ledger
        .downloads
        .iter()
        .rev()
        .filter(|d| d.state == DownloadState::Pending && d.requested_by != me)
        .take(50)
        .map(|d| DownloadInboxItemDto {
            id: d.id.to_string(),
            title: format!("Review a download out of an IDE session: {}", d.path),
            project_id: d.project_id.to_string(),
            detail: if d.output.is_some() {
                format!(
                    "a build's output, already downloaded {} times",
                    ledger.served(d.requested_by, &d.key())
                )
            } else {
                format!(
                    "{} bytes, sha256 {}, already downloaded {} times{}",
                    d.bytes,
                    d.sha256,
                    ledger.served(d.requested_by, &d.key()),
                    if d.preview == PreviewState::Kept {
                        ", its beginning can be read"
                    } else {
                        ""
                    }
                )
            },
            overdue: false,
        })
        .collect();
    Ok(Json(DownloadInboxListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }))
}

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    routes: TransferRoutes,
) -> Router {
    router = OperationBuilder::post("/studio-theia/v1/transfers/downloads")
        .operation_id("studio_theia.create_download")
        .summary("Ask to download a file out of the project's IDE session")
        .description(
            "Reads the file out of the caller's live IDE session on the project, checks it and \
             files a request an organization's reviewer (`transfer.review`) approves or \
             declines (#1305). Refused, with the code as the reason: 403 \
             `TRANSFER_DIRECTORY_REFUSED`, `TRANSFER_ARCHIVE_REFUSED` (by name or content), \
             `TRANSFER_TOO_LARGE` and `TRANSFER_LIMIT_REACHED` (the organization's limits, \
             `GET /studio-theia/v1/transfer-limits`: the largest file, the requests and bytes \
             a person in 24 hours), `TRANSFER_REPEATED` (a request of the caller's for the \
             same content is still pending; content served before may be asked for again, \
             and the reviewer sees `already_downloaded`), `TRANSFER_REQUEST_DENIED` (no \
             `session.open`); 404 `TRANSFER_FILE_NOT_FOUND`. Each request and refusal is in \
             the organization's audit. With `output_id` (and `asset` for a release's file) \
             instead of `path`, asks for a file of a build's outputs where build protection \
             holds them (#1306): reviewed the same way, then fetched once from the build's \
             outputs.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<RequestDownloadRequest>(openapi, "The file")
        .handler(request_download)
        .json_response_with_schema::<DownloadDto>(
            openapi,
            StatusCode::ACCEPTED,
            "The request, pending",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/transfers/downloads")
        .operation_id("studio_theia.list_downloads")
        .summary("Download requests out of an organization's IDE sessions")
        .description(
            "A reviewer (`transfer.review`) sees every request of the organization; anyone \
             else their own. Newest first. `?state=` is `pending`, `approved`, `declined` or \
             `served`; `?organization_id=` the caller's own when absent. `?review=true`: \
             only what the caller may decide (others' pending requests; none for a caller \
             who does not review), as the portal's Inbox shows them. `?mine=true`: only \
             the caller's own requests, a reviewer's too.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "organization_id",
            false,
            "The organization; the caller's own when absent",
        )
        .query_param("state", false, "Only requests in this state")
        .query_param(
            "review",
            false,
            "`true`: only others' pending requests the caller may decide",
        )
        .query_param("mine", false, "`true`: only the caller's own requests")
        .handler(list_downloads)
        .json_response_with_schema::<DownloadListDto>(openapi, StatusCode::OK, "The requests")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-theia/v1/transfers/downloads/{download_id}/decision")
        .operation_id("studio_theia.decide_download")
        .summary("Approve or decline a download out of an IDE session")
        .description(
            "A reviewer (`transfer.review`) approves or declines (with a `note`) a pending \
             request; nobody decides their own (403 `TRANSFER_SELF_REVIEW`). 403 \
             `TRANSFER_REVIEW_DENIED` without the privilege; 400 precondition \
             `TRANSFER_NOT_PENDING` once decided. Gated in the organization's audit. An \
             approval may be fetched once, while it holds (the limits' `approval_hours`).",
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
        .json_request::<DecideDownloadRequest>(openapi, "The decision")
        .handler(decide_download)
        .json_response_with_schema::<DownloadDto>(openapi, StatusCode::OK, "The request, decided")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/transfers/downloads/{download_id}/content")
        .operation_id("studio_theia.get_download_content")
        .summary("Fetch an approved download, once")
        .description(
            "For the person who asked: reads the file out of their live session again and \
             serves it, `Content-Disposition: attachment`, only if it is still the content \
             approved. Served once: a second fetch is 400 precondition \
             `TRANSFER_ALREADY_SERVED`. Also `TRANSFER_NOT_APPROVED`, `TRANSFER_EXPIRED` (an \
             approval older than the limits' `approval_hours`), `TRANSFER_CONTENT_CHANGED`. Gated in the \
             organization's audit.",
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
        .handler(get_download_content)
        .text_response(StatusCode::OK, "The file", "application/octet-stream")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-theia/v1/inbox/downloads-awaiting-review")
        .operation_id("studio_theia.list_inbox_downloads_awaiting_review")
        .summary("Downloads out of IDE sessions waiting for the caller's review, for the Inbox")
        .description(
            "The caller's home organization's pending download requests (at most fifty, \
             newest first), not their own, when the caller reviews downloads \
             (`transfer.review`); none otherwise. The IDE kit's Inbox source.",
        )
        .tag("StudioTheia")
        .authenticated()
        .require_license_features::<License>([])
        .handler(inbox_downloads)
        .json_response_with_schema::<DownloadInboxListDto>(openapi, StatusCode::OK, "The items")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(routes))
}

/* ── The reviewer's Inbox ── */

inventory::submit! {
    studio_kit_ports::inbox::InboxToolSource {
        kind: "download",
        gear: GEAR,
        order: 45,
        describes: "downloads out of IDE sessions waiting for a reviewer",
        read: pending_downloads,
    }
}

fn pending_downloads(
    api: studio_kit_ports::mcp::Api,
    scope: studio_kit_ports::inbox::InboxScope,
) -> studio_kit_ports::inbox::ToolItemsFuture {
    Box::pin(async move {
        let answer = api
            .get_answer(
                "/studio-theia/v1/transfers/downloads",
                &[
                    ("organization_id".to_owned(), scope.organization_id.clone()),
                    ("state".to_owned(), "pending".to_owned()),
                ],
            )
            .await?;
        if !answer.ok() {
            return Ok(Vec::new());
        }
        Ok(inbox_items(
            &answer.body["items"],
            &scope.me,
            &scope.organization_id,
        ))
    })
}

/// The pending requests a reviewer may decide: not their own.
fn inbox_items(list: &Value, me: &[String], organization_id: &str) -> Vec<Value> {
    use studio_kit_ports::inbox::text;
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|d| !me.iter().any(|m| m == text(d, "requested_by")))
        .map(|d| {
            json!({
                "source": "download",
                "key": format!("download:{}", text(d, "id")),
                "title": format!("Review a download out of an IDE session: {}", text(d, "path")),
                "detail": format!(
                    "{} bytes, sha256 {}, already downloaded {} times, preview {}",
                    d["bytes"],
                    text(d, "sha256"),
                    d["already_downloaded"].as_u64().unwrap_or(0),
                    text(d, "preview")
                ),
                "at": d["requested_at"],
                "act": {
                    "tool": "ide_download_decide",
                    "arguments": {
                        "download_id": d["id"],
                        "organization_id": organization_id,
                        "action": "approve or decline",
                        "note": "why, to decline"
                    }
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_are_known_by_name_and_by_content() {
        assert!(is_archive("src/a.zip", b""));
        assert!(is_archive("dist/app.TAR", b""));
        assert!(is_archive("repo.bundle", b""));
        assert!(is_archive("notes.txt", b"PK\x03\x04rest"));
        assert!(is_archive("notes.txt", b"\x1f\x8b\x08"));
        assert!(is_archive("x", b"# v2 git bundle\n"));
        let mut tar = vec![0u8; 600];
        tar[257..262].copy_from_slice(b"ustar");
        assert!(is_archive("plain", &tar));
        assert!(!is_archive("src/main.rs", b"fn main() {}"));
    }

    fn record(
        person: Uuid,
        sha: &str,
        bytes: u64,
        at: i64,
        state: DownloadState,
    ) -> DownloadRecord {
        DownloadRecord {
            id: Uuid::new_v4(),
            project_id: Uuid::nil(),
            path: "a".into(),
            bytes,
            sha256: sha.into(),
            requested_by: person,
            requested_at: at,
            reason: None,
            state,
            decided_by: None,
            decided_at: None,
            note: None,
            served_at: None,
            preview: PreviewState::Binary,
            output: None,
        }
    }

    #[test]
    fn only_a_pending_repeat_and_the_daily_limits_are_refused() {
        let limits = TransferLimits::default();
        let me = Uuid::new_v4();
        let now = 1_000_000;
        let mut ledger = Ledger::default();
        ledger
            .downloads
            .push(record(me, "h1", 10, now - 10, DownloadState::Served));
        // Served before: asked again, for a new approval, and counted.
        assert_eq!(ledger.refusal_for(me, "h1", 10, now, limits), None);
        assert_eq!(ledger.served(me, "h1"), 1);
        ledger
            .downloads
            .push(record(me, "h1", 10, now - 5, DownloadState::Pending));
        assert_eq!(
            ledger.refusal_for(me, "h1", 10, now, limits),
            Some(TRANSFER_REPEATED)
        );
        assert_eq!(
            ledger.refusal_for(Uuid::new_v4(), "h1", 10, now, limits),
            None
        );
        assert_eq!(
            ledger.refusal_for(me, "h2", limits.daily_bytes, now, limits),
            Some(TRANSFER_LIMIT_REACHED)
        );
        for i in 0..limits.daily_count {
            ledger.downloads.push(record(
                me,
                &format!("d{i}"),
                1,
                now - 5,
                DownloadState::Declined,
            ));
        }
        assert_eq!(
            ledger.refusal_for(me, "h3", 1, now, limits),
            Some(TRANSFER_LIMIT_REACHED)
        );
        // A day later the count starts again; the pending one stays refused.
        assert_eq!(
            ledger.refusal_for(me, "h3", 1, now + DAY_SECS, limits),
            None
        );
        assert_eq!(
            ledger.refusal_for(me, "h1", 1, now + DAY_SECS, limits),
            Some(TRANSFER_REPEATED)
        );
        // An organization's narrowing applies.
        ledger.narrowing = Some(Narrowing {
            daily_bytes: Some(5),
            ..Narrowing::default()
        });
        let narrowed = ledger.limits(limits);
        assert_eq!(
            ledger.refusal_for(me, "h4", 6, now + DAY_SECS, narrowed),
            Some(TRANSFER_LIMIT_REACHED)
        );
    }

    #[test]
    fn a_build_output_is_told_apart_by_its_output_and_file() {
        let limits = TransferLimits::default();
        let me = Uuid::new_v4();
        let now = 1_000_000;
        let mut pending = record(me, "", 0, now - 5, DownloadState::Pending);
        pending.output = Some(OutputSource {
            output_id: "run-1".into(),
            asset: Some("app.apk".into()),
        });
        assert_eq!(pending.key(), output_key("run-1", Some("app.apk")));
        let mut ledger = Ledger::default();
        ledger.downloads.push(pending);
        let same = output_key("run-1", Some("app.apk"));
        let other = output_key("run-1", Some("app.ipa"));
        assert_eq!(
            ledger.refusal_for(me, &same, 0, now, limits),
            Some(TRANSFER_REPEATED)
        );
        assert_eq!(ledger.refusal_for(me, &other, 0, now, limits), None);
        // A session file with no hash is not that output.
        assert_eq!(ledger.refusal_for(me, "", 0, now, limits), None);
    }

    #[test]
    fn a_path_that_leaves_the_workspace_is_not_clean() {
        assert_eq!(clean_path(" src/a.rs ").as_deref(), Some("src/a.rs"));
        assert_eq!(clean_path("/w/src/a.rs").as_deref(), Some("/w/src/a.rs"));
        assert_eq!(clean_path("src\\b.rs").as_deref(), Some("src/b.rs"));
        assert!(clean_path("../etc/passwd").is_none());
        assert!(clean_path("a/../../b").is_none());
        assert!(clean_path("  ").is_none());
        assert!(clean_path("/").is_none());
    }

    #[test]
    fn a_reviewer_is_not_offered_their_own_request() {
        let list = json!([
            { "id": "d1", "path": "a.rs", "requested_by": "me", "bytes": 3, "sha256": "h" },
            { "id": "d2", "path": "b.rs", "requested_by": "other", "bytes": 3, "sha256": "h" }
        ]);
        let items = inbox_items(&list, &["me".to_owned()], "org");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["key"], "download:d2");
        assert_eq!(items[0]["act"]["tool"], "ide_download_decide");
    }
}
