//! The reviewed-transfers port (#1305, #1306): a build's output leaves
//! Studio, where the edition guarantees build protection, only as a reviewer
//! approved, through the same requests and reviewers as a file out of an IDE
//! session.
//!
//! The IDE kit's gear keeps the requests and their reviews and publishes
//! [`TransferApprovals`] on the ClientHub. The gear that serves a build's
//! outputs asks it, per file, before it hands one out: an approved request
//! of the caller's for that output is taken (marked served, once) and the
//! download goes; none, and it is held. Absent, nothing is approved.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// One file of a build's outputs: a CI artifact (`asset` `None`) or one
/// file of a release (`asset` its name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputFile {
    pub project_id: Uuid,
    pub output_id: String,
    pub asset: Option<String>,
}

#[async_trait]
pub trait TransferApprovals: Send + Sync {
    /// Take the caller's approved request for `file`, not served yet and
    /// still within its approval: marked served before the answer, so a
    /// second download needs a new request. `false` when there is none.
    async fn take_output(&self, ctx: &SecurityContext, file: &OutputFile) -> anyhow::Result<bool>;
}
