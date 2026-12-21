//! CI evidence is read back from the provider, never taken from a webhook.
use crate::{connectors::ConnectionAuth, git_host::RemoteWorkflowJob};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub repo: String,
    pub path: String,
    pub blob: String,
    pub product: String,
    #[serde(default)]
    pub runner_prefix: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub proposal: Proposal,
    pub id: i64,
    pub sha: String,
    pub build: String,
    pub tenant: uuid::Uuid,
    pub connection: uuid::Uuid,
}
/// Platform-only configuration, mounted outside project workspaces.
pub fn robot_file(org: uuid::Uuid) -> Option<std::path::PathBuf> {
    let path = std::path::PathBuf::from(std::env::var_os("STUDIO_CI_ROBOTS_DIR")?)
        .join(format!("{org}.json"));
    path.is_file().then_some(path)
}
pub static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
#[async_trait::async_trait]
pub trait CiHost: Send + Sync {
    async fn file(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        path: &str,
        revision: &str,
    ) -> anyhow::Result<(String, String)>;
    async fn resolve(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        revision: &str,
    ) -> anyhow::Result<String>;
    async fn dispatch(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        path: &str,
        revision: &str,
    ) -> anyhow::Result<i64>;
    /// None while pending. An unrelated or unverifiable run must fail.
    async fn verified(&self, auth: &ConnectionAuth, run: &Run) -> anyhow::Result<Option<bool>>;
    async fn manifest(&self, auth: &ConnectionAuth, run: &Run)
    -> anyhow::Result<serde_json::Value>;
    async fn logs(
        &self,
        auth: &ConnectionAuth,
        run: &Run,
    ) -> anyhow::Result<Vec<(RemoteWorkflowJob, String)>>;
}
