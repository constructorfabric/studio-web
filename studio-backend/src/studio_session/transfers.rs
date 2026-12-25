//! Files moving between a proxied IDE session and the browser (#1305).
//!
//! The IDE proxy ([`super::proxy`]) is the only way a browser reaches a
//! Kubernetes session, and it runs outside the session, so what it holds the
//! session's user cannot undo from inside. Where the edition guarantees
//! reviewed transfers ([`TRANSFERS_REVIEWED`]), each request is matched
//! against the transfer paths the session's IDE runtime registered
//! ([`studio_kit_ports::ide::IdeTransferPaths`]; the core names no IDE):
//!
//! - **a download path** is refused with `403 TRANSFER_NEEDS_REVIEW` and the
//!   refusal is noted in the audit (`file_transfer.refused`): a file leaves a
//!   session only through the IDE kit's reviewed download;
//! - **an upload path** is recorded: the attempt (`file_transfer.uploaded`,
//!   gated) is kept before a byte reaches the session, naming the files the
//!   multipart body declares, and closed with the bytes that went through
//!   and the session's answer. Where the attempt cannot be kept the upload is
//!   refused (`503 AUDIT_UNAVAILABLE`); a shared session, where the proxy
//!   cannot tell who uploads, refuses it (`403 TRANSFER_UNATTRIBUTED`).
//!
//! What this does not see: the IDE's WebSocket RPC (the editor reads and
//! writes files over it, so a browser can too) and the clipboard. Those are
//! the browser's to hold (Construct Browser, #1315).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::{Body, Bytes};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use serde_json::json;
use studio_kit_ports::composition::TRANSFERS_REVIEWED;
use studio_kit_ports::ide::{TransferPath, transfer_path};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::service::Session;
use crate::audit::{Attempt, Audit, AuditEvent};

const GEAR: &str = "studio-session";

/// A browser asked the IDE's own download path of a session where
/// downloads are reviewed: refused.
pub const FILE_TRANSFER_REFUSED: &str = "file_transfer.refused";
/// A browser uploaded files into a session through the IDE's upload path.
pub const FILE_TRANSFER_UPLOADED: &str = "file_transfer.uploaded";

/// The refusal of the IDE's own download path.
pub const TRANSFER_NEEDS_REVIEW: &str = "TRANSFER_NEEDS_REVIEW";
/// An upload into a shared session, where nobody can be named for it.
pub const TRANSFER_UNATTRIBUTED: &str = "TRANSFER_UNATTRIBUTED";

const PROXY_ROUTE: &str = "POST /studio-session/v1/ide/{id}/{*rest}";

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: FILE_TRANSFER_REFUSED,
        gate: crate::audit::Gate::Noted,
        routes: &["GET /studio-session/v1/ide/{id}/{*rest}", PROXY_ROUTE],
        detail: &["code", "direction", "session_id", "project_id"],
        summary: "A file transfer between an IDE session and a browser was refused.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: FILE_TRANSFER_UPLOADED,
        gate: crate::audit::Gate::Gated,
        routes: &[PROXY_ROUTE],
        detail: &["session_id", "project_id", "files", "declared_bytes", "bytes", "status"],
        summary: "A person uploaded files from their browser into an IDE session.",
    }
}

/// How much of an upload's body is read before it is forwarded, to name the
/// files its multipart parts declare.
const PEEK_BYTES: usize = 16 * 1024;
/// How many file names an event names.
const MAX_NAMES: usize = 20;

/// What the proxy does with a request under a session.
pub enum Verdict {
    /// Not a transfer path: forward the body as it came.
    Pass(Body),
    /// Refused, with the answer to send.
    Refused(Response),
    /// An upload whose attempt is kept: forward `body`, then [`Upload::close`].
    Upload(Box<Upload>, Body),
}

/// An upload going through, to close once the session answered.
pub struct Upload {
    attempt: Attempt,
    bytes: Arc<AtomicU64>,
    files: usize,
    declared: Option<u64>,
}

impl Upload {
    /// Close the attempt with what went through and the session's answer.
    pub async fn close(self, status: StatusCode) {
        let detail = json!({
            "files": self.files,
            "declared_bytes": self.declared,
            "bytes": self.bytes.load(Ordering::Relaxed),
            "status": status.as_u16(),
        });
        if status.is_success() {
            self.attempt.done(detail).await;
        } else {
            self.attempt
                .failed(format!("the session answered {status}"))
                .await;
        }
    }
}

/// Whether this deployment reviews transfers out of a session.
pub fn reviewed() -> bool {
    studio_kit_ports::composition::guaranteed(TRANSFERS_REVIEWED)
}

/// What to do with `method rest` under `session`, where transfers are
/// reviewed.
pub async fn hold(
    audit: &Audit,
    session: &Session,
    method: &axum::http::Method,
    rest: &str,
    declared: Option<u64>,
    body: Body,
) -> Verdict {
    let Some(runtime) = session.ide else {
        return Verdict::Pass(body);
    };
    match transfer_path(runtime.id, rest) {
        None => Verdict::Pass(body),
        Some(TransferPath::Download) => {
            refuse_noted(audit, session, "download", TRANSFER_NEEDS_REVIEW).await;
            Verdict::Refused(refusal(
                StatusCode::FORBIDDEN,
                TRANSFER_NEEDS_REVIEW,
                "Files leave a Glasshouse session only through a download a reviewer \
                 approved: ask for one from the project's IDE page.",
            ))
        }
        Some(TransferPath::Upload) if method == axum::http::Method::POST => {
            upload(audit, session, declared, body).await
        }
        // A GET of the upload path moves nothing in.
        Some(TransferPath::Upload) => Verdict::Pass(body),
    }
}

async fn upload(audit: &Audit, session: &Session, declared: Option<u64>, body: Body) -> Verdict {
    let Some(owner) = owner_of(session) else {
        refuse_noted(audit, session, "upload", TRANSFER_UNATTRIBUTED).await;
        return Verdict::Refused(refusal(
            StatusCode::FORBIDDEN,
            TRANSFER_UNATTRIBUTED,
            "Uploads into a shared session are off where transfers are recorded: \
                 nobody could be named for them. Upload in your own session.",
        ));
    };
    let (head, rest) = match peek(body, PEEK_BYTES).await {
        Ok(read) => read,
        Err(e) => {
            return Verdict::Refused(refusal(
                StatusCode::BAD_REQUEST,
                "UPLOAD_UNREADABLE",
                &format!("the upload's body could not be read: {e}"),
            ));
        }
    };
    let names = multipart_file_names(&head, MAX_NAMES);
    let Ok(ctx) = person_context(owner, session.tenant_id) else {
        return Verdict::Refused(refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            "UPLOAD_UNRECORDED",
            "the upload could not be attributed",
        ));
    };
    let event = AuditEvent::by_subject(owner, session.tenant_id, GEAR, FILE_TRANSFER_UPLOADED)
        .on(subject_of(&names))
        .with(json!({
            "session_id": session.id,
            "project_id": session.workspace_id,
            "files": names.len(),
            "declared_bytes": declared,
        }));
    let attempt = match audit.attempt(&ctx, event).await {
        Ok(attempt) => attempt,
        Err(e) => {
            return Verdict::Refused(refusal(
                StatusCode::SERVICE_UNAVAILABLE,
                studio_kit_ports::audit::AUDIT_UNAVAILABLE,
                &format!("the audit could not keep the upload, so nothing was uploaded: {e}"),
            ));
        }
    };
    let bytes = Arc::new(AtomicU64::new(head.len() as u64));
    let counter = Arc::clone(&bytes);
    let rest = rest.into_data_stream().map(move |chunk| {
        if let Ok(chunk) = &chunk {
            counter.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        chunk
    });
    let forwarded = Body::from_stream(
        futures_util::stream::once(async move { Ok::<Bytes, axum::Error>(head) }).chain(rest),
    );
    Verdict::Upload(
        Box::new(Upload {
            attempt,
            bytes,
            files: names.len(),
            declared,
        }),
        forwarded,
    )
}

/// The person a one-person session is for.
fn owner_of(session: &Session) -> Option<Uuid> {
    session.owner.as_deref().and_then(|o| o.parse().ok())
}

/// The session's owner, as the audit's recorder resolves the person from:
/// the proxy has no caller's token (the session's gate is the credential),
/// so the core names the person the session was launched for.
fn person_context(owner: Uuid, tenant: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(owner)
        .subject_type("user")
        .subject_tenant_id(tenant)
        .build()
        .map_err(|e| anyhow::anyhow!("studio-session: cannot name the session's owner: {e}"))
}

async fn refuse_noted(audit: &Audit, session: &Session, direction: &str, code: &str) {
    let actor = owner_of(session).unwrap_or(Uuid::nil());
    let Ok(ctx) = person_context(actor, session.tenant_id) else {
        return;
    };
    let mut event = AuditEvent::by_subject(actor, session.tenant_id, GEAR, FILE_TRANSFER_REFUSED)
        .on(session.id.to_string())
        .with(json!({
            "code": code,
            "direction": direction,
            "session_id": session.id,
            "project_id": session.workspace_id,
        }));
    event.outcome = studio_kit_ports::audit::Outcome::Refused;
    audit.note(&ctx, event).await;
}

fn refusal(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        axum::Json(json!({ "code": code, "reason": code, "error": message })),
    )
        .into_response()
}

/// The first `limit` bytes of `body` (fewer when it is shorter), and the body
/// that follows them.
async fn peek(mut body: Body, limit: usize) -> Result<(Bytes, Body), axum::Error> {
    let mut head = Vec::new();
    while head.len() < limit {
        match body.frame().await {
            None => break,
            Some(frame) => {
                if let Ok(data) = frame?.into_data() {
                    head.extend_from_slice(&data);
                }
            }
        }
    }
    Ok((Bytes::from(head), body))
}

/// The file names the multipart parts in `head` declare
/// (`Content-Disposition: form-data; name="file"; filename="a.txt"`), at most
/// `limit`, without any directory part.
pub(crate) fn multipart_file_names(head: &[u8], limit: usize) -> Vec<String> {
    let text = String::from_utf8_lossy(head);
    let mut names = Vec::new();
    let mut rest = text.as_ref();
    while names.len() < limit {
        let Some(at) = rest.find("filename=\"") else {
            break;
        };
        rest = &rest[at + "filename=\"".len()..];
        let Some(end) = rest.find('"') else { break };
        let name = &rest[..end];
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
        if !base.is_empty() {
            names.push(base.chars().take(200).collect());
        }
        rest = &rest[end..];
    }
    names
}

/// What an upload event is about: the files, as named.
fn subject_of(names: &[String]) -> String {
    if names.is_empty() {
        "(unnamed upload)".to_owned()
    } else {
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_names_a_multipart_body_declares_are_read_without_their_directories() {
        let body = b"--b\r\nContent-Disposition: form-data; name=\"uri\"\r\n\r\nfile:///w/src\r\n\
                     --b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"dir/a.txt\"\r\n\r\nAAA\r\n\
                     --b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"b.png\"\r\n\r\n";
        assert_eq!(multipart_file_names(body, 20), ["a.txt", "b.png"]);
        assert_eq!(multipart_file_names(body, 1), ["a.txt"]);
        assert!(multipart_file_names(b"no parts", 20).is_empty());
    }
}
