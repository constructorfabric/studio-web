//! The sync a push asks for: an `artifact.ingest` run, the task of the same
//! kit's artifact-ingest gear, which is still a module of the core's crate.
//!
//! A serde mirror of that task's payload (`artifact_ingest::IngestPayload`):
//! the same JSON and the same partition key, so a push and the portal's
//! Re-sync queue behind each other. The core's test
//! `artifact_ingest::ingest_task` reads this crate's payload back as its own
//! and holds the two to the same key. When artifact-ingest moves into this
//! crate, the mirror goes.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The task type the sync runs as.
pub const INGEST_TASK_TYPE: &str = "artifact.ingest";

/// What an `artifact.ingest` run is queued with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestPayload {
    pub provider: String,
    #[serde(default)]
    pub base_url: Option<String>,
    /// credstore reference for the connector token -- not the token.
    pub secret_ref: String,
    pub repo_full_path: String,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub repo_dir: Option<String>,
    /// The organization the run is filed under and writes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<Uuid>,
    /// The home tenant of whoever asked, for the token check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_in: Option<Uuid>,
}

impl IngestPayload {
    /// Two syncs that would write the same graph keys must not run at once:
    /// the key artifact-ingest's own payload answers, from the same four
    /// things.
    pub fn partition_key(&self) -> String {
        let scope = self
            .project_id
            .as_deref()
            .or(self.workspace_id.as_deref())
            .unwrap_or("unscoped");
        format!(
            "{}:{}:{scope}:{}",
            self.provider, self.secret_ref, self.repo_full_path
        )
    }
}
