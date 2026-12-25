//! A build's outputs (CI artifacts, release assets) under build protection
//! (#1306): where the deployment's edition guarantees it, an output is not
//! handed out by a link or streamed through Studio until a reviewer approved
//! the download.
//!
//! Whether a download may go is a [`DownloadApproval`]'s answer: the
//! approval path is Glasshouse's transfers (#1305: downloads approved by a
//! reviewer, per file), wired in where the branches combine by answering
//! "an approved request exists" from [`approval`]. Until then the answer is
//! [`Hold`]: every download of an output is refused with
//! [`DOWNLOAD_NEEDS_APPROVAL`] and the refusal is noted in the organization's
//! audit: an output can carry the project's source (a source archive, a
//! bundle with its source maps), and nothing here can tell. Listing the
//! outputs stays open; only their content is held.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use studio_kit_ports::audit::{Audit, AuditAction, AuditEvent, Gate, Outcome};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::builds::BuildRefusal;

const GEAR: &str = "studio-artifact-ingest";

/// The code a held download answers with.
pub const DOWNLOAD_NEEDS_APPROVAL: &str = "DOWNLOAD_NEEDS_APPROVAL";

const OUTPUT_DOWNLOAD_REFUSED: &str = "build_output_download.refused";

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: OUTPUT_DOWNLOAD_REFUSED,
        gate: Gate::Noted,
        routes: &[
            "GET /studio-artifact-ingest/v1/outputs/{output_id}/download",
            "GET /studio-artifact-ingest/v1/outputs/{output_id}/content",
        ],
        detail: &["project_id", "output_id", "code"],
        summary: "A download of a build's output was held by build protection until a \
                  reviewer approves it.",
    }
}

/// Whether one download of a build's output is approved, under build
/// protection: `asset` is a release's file, `None` a CI artifact.
#[async_trait]
pub trait DownloadApproval: Send + Sync {
    async fn approved(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        output_id: &str,
        asset: Option<&str>,
    ) -> anyhow::Result<bool>;
}

/// No download is approved: every one is held.
pub struct Hold;

#[async_trait]
impl DownloadApproval for Hold {
    async fn approved(
        &self,
        _ctx: &SecurityContext,
        _project: Uuid,
        _output_id: &str,
        _asset: Option<&str>,
    ) -> anyhow::Result<bool> {
        Ok(false)
    }
}

/// The approval this deployment asks: [`Hold`], until the transfers'
/// approvals answer it.
pub fn approval(_hub: Option<&Arc<ClientHub>>) -> Arc<dyn DownloadApproval> {
    Arc::new(Hold)
}

/// Refused, and noted, where the edition guarantees build protection and
/// the download is not approved; nothing elsewhere. An approval that cannot
/// be read holds the download.
pub(super) async fn check(
    hub: Option<&Arc<ClientHub>>,
    ctx: &SecurityContext,
    project: Uuid,
    output_id: &str,
    asset: Option<&str>,
) -> Result<(), BuildRefusal> {
    if !studio_kit_ports::composition::guaranteed(studio_kit_ports::composition::BUILD_PROTECTION) {
        return Ok(());
    }
    let approved = approval(hub)
        .approved(ctx, project, output_id, asset)
        .await
        .unwrap_or(false);
    if approved {
        return Ok(());
    }
    if let Some(hub) = hub {
        let mut event = AuditEvent::new(ctx, project, GEAR, OUTPUT_DOWNLOAD_REFUSED)
            .on(output_id.to_owned())
            .with(json!({
                "project_id": project,
                "output_id": output_id,
                "code": DOWNLOAD_NEEDS_APPROVAL,
            }));
        event.outcome = Outcome::Refused;
        Audit::new(hub.clone()).note(ctx, event).await;
    }
    Err(BuildRefusal::NeedsApproval(format!(
        "build protection holds the download of output {output_id} until a reviewer approves it"
    )))
}
