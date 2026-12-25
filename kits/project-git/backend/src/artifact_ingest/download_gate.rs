//! A build's outputs (CI artifacts, release assets) under build protection
//! (#1306): where the deployment's edition guarantees it, an output is not
//! handed out by a link or streamed through Studio until a reviewer approved
//! the download.
//!
//! The approval path is Glasshouse's transfers (#1305: downloads approved by
//! a reviewer). Until it can approve one, every download of an output is
//! refused with [`DOWNLOAD_NEEDS_APPROVAL`] and the refusal is noted in the
//! organization's audit: an output can carry the project's source (a source
//! archive, a bundle with its source maps), and nothing here can tell.
//! Listing the outputs stays open; only their content is held.

use std::sync::Arc;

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

/// Refused, and noted, where the edition guarantees build protection;
/// nothing elsewhere.
pub(super) async fn check(
    hub: Option<&Arc<ClientHub>>,
    ctx: &SecurityContext,
    project: Uuid,
    output_id: &str,
) -> Result<(), BuildRefusal> {
    if !studio_kit_ports::composition::guaranteed(studio_kit_ports::composition::BUILD_PROTECTION) {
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
