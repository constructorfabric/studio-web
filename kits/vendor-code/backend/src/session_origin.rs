//! What a session opening a vendor's code is told of it (#1320): the
//! revisions of the vendor's code imported into the repository it opens, as
//! `STUDIO_VENDOR_REVISION`, which the Glasshouse answers filter reads
//! (ADR-0094 D11): a file as it stood at one of them is the vendor's; a line
//! the company added later is the company's and may reach an outside client.
//!
//! Asked by the core's studio-session at launch
//! (`studio_kit_ports::session::SessionCodeOrigin`), as the person launching,
//! for the session's workspace and every repository it opens (its root's and
//! each git source's, #1333). The
//! revisions are this kit's own record of what it copied: the commits of the
//! snapshots on the share's versions (`share::CopiedPart::commit`), never a
//! commit message or anything else in the repository, which a session could
//! write. Read as Studio on the caller's proof that it reaches the workspace,
//! like the model guard (`model_guard`).
//!
//! Told nothing when the workspace holds no vendor's share, when no share's
//! copy is one of those repositories, or when the records cannot be read: the filter
//! then counts every tracked code file as the vendor's (fail closed).

use std::sync::Arc;

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::reach::TenantReach;
use studio_kit_ports::records::KitRecords;
use studio_kit_ports::session::{SessionCodeOrigin, VendorCodeImports, VendorImport};

use super::share::{Ledger, PartState, ShareState};
use super::store::{self, GEAR};
use super::workspace::{ORIGIN_METADATA_TYPE, WorkspaceOrigin};

/// The entry the session's answers filter reads.
pub const ENV: &str = "STUDIO_VENDOR_REVISION";

/// A repository's address compared without its scheme, credentials, case,
/// trailing `/` or `.git`: `https://user@git.example/Acme/App.git/` and
/// `git.example/acme/app` are one repository.
fn repository_key(url: &str) -> String {
    let url = url.trim();
    let url = url.split_once("://").map_or(url, |(_, rest)| rest);
    let url = url.rsplit_once('@').map_or(url, |(_, rest)| rest);
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    url.trim_end_matches('/').to_lowercase()
}

/// Whether a copy named `clone_url` / `target_repository` is the repository
/// at `url`.
fn same_repository(url: &str, clone_url: Option<&str>, target: Option<&str>) -> bool {
    let key = repository_key(url);
    if key.is_empty() {
        return false;
    }
    if clone_url.is_some_and(|c| repository_key(c) == key) {
        return true;
    }
    target
        .map(repository_key)
        .filter(|t| !t.is_empty())
        .is_some_and(|t| key.ends_with(&format!("/{t}")))
}

/// The revisions of vendor code copied into any of the repositories at
/// `urls` (every repository a session opens, #1333) by the shares whose
/// company project went to `workspace`, newest version first, each once: only
/// commit ids, so nothing else can reach the session's environment. The
/// session's filter reads each repository at the revisions it holds, so one
/// list serves them all.
pub fn vendor_revisions(vendor: &Ledger, workspace: Uuid, urls: &[String]) -> Vec<String> {
    let mut found: Vec<(u32, String)> = Vec::new();
    for share in vendor
        .given
        .iter()
        .filter(|s| s.company_workspace_id == Some(workspace) && s.state != ShareState::Declined)
    {
        for version in &share.versions {
            for part in version
                .parts
                .iter()
                .filter(|p| p.state == Some(PartState::Copied))
            {
                let Some(commit) = part.commit.as_deref().map(str::trim) else {
                    continue;
                };
                if commit.len() < 7 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                if urls.iter().any(|url| {
                    same_repository(
                        url,
                        part.clone_url.as_deref(),
                        part.target_repository.as_deref(),
                    )
                }) {
                    found.push((version.number, commit.to_ascii_lowercase()));
                }
            }
        }
    }
    found.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
    let mut out: Vec<String> = Vec::new();
    for (_, commit) in found {
        if !out.contains(&commit) {
            out.push(commit);
        }
    }
    out
}

/// The runtime paths the vendor set on the shares whose copies are the
/// repository at `url` in `workspace` (#1306), each once: the files of the
/// vendor's that may ship as they are in a running product.
pub fn vendor_runtime_paths(vendor: &Ledger, workspace: Uuid, url: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for share in vendor
        .given
        .iter()
        .filter(|s| s.company_workspace_id == Some(workspace) && s.state != ShareState::Declined)
    {
        let copies_it = share.versions.iter().any(|v| {
            v.parts.iter().any(|p| {
                p.state == Some(PartState::Copied)
                    && same_repository(url, p.clone_url.as_deref(), p.target_repository.as_deref())
            })
        });
        if copies_it {
            for path in &share.runtime_paths {
                if !out.contains(path) {
                    out.push(path.clone());
                }
            }
        }
    }
    out
}

/// The kit's answer to studio-session.
pub struct ShareSessionOrigin {
    hub: Arc<ClientHub>,
}

impl ShareSessionOrigin {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self { hub }
    }

    async fn revisions(
        &self,
        caller: &SecurityContext,
        workspace: Uuid,
        urls: &[String],
    ) -> anyhow::Result<Vec<String>> {
        let reach = self
            .hub
            .get::<dyn TenantReach>()
            .map_err(|_| anyhow::anyhow!("organizations are not available"))?;
        let records = self
            .hub
            .get::<dyn KitRecords>()
            .map_err(|_| anyhow::anyhow!("the kits' records are not available"))?;
        let at = reach
            .reach(caller, workspace)
            .await
            .map_err(|_| anyhow::anyhow!("the caller does not reach workspace {workspace}"))?;
        let Some(row) = records
            .load(GEAR, &at, workspace, ORIGIN_METADATA_TYPE)
            .await?
        else {
            return Ok(Vec::new());
        };
        let origin: WorkspaceOrigin = serde_json::from_value(row.value)
            .map_err(|e| anyhow::anyhow!("the workspace's mark is unreadable: {e}"))?;
        let vendor =
            store::ledger(records.as_ref(), &at, origin.shared_from_organization_id).await?;
        Ok(vendor_revisions(&vendor, workspace, urls))
    }

    /// [`Self::revisions`] with the vendor's runtime paths.
    async fn import(
        &self,
        caller: &SecurityContext,
        workspace: Uuid,
        url: &str,
    ) -> anyhow::Result<VendorImport> {
        let reach = self
            .hub
            .get::<dyn TenantReach>()
            .map_err(|_| anyhow::anyhow!("organizations are not available"))?;
        let records = self
            .hub
            .get::<dyn KitRecords>()
            .map_err(|_| anyhow::anyhow!("the kits' records are not available"))?;
        let at = reach
            .reach(caller, workspace)
            .await
            .map_err(|_| anyhow::anyhow!("the caller does not reach workspace {workspace}"))?;
        let Some(row) = records
            .load(GEAR, &at, workspace, ORIGIN_METADATA_TYPE)
            .await?
        else {
            return Ok(VendorImport::default());
        };
        let origin: WorkspaceOrigin = serde_json::from_value(row.value)
            .map_err(|e| anyhow::anyhow!("the workspace's mark is unreadable: {e}"))?;
        let vendor =
            store::ledger(records.as_ref(), &at, origin.shared_from_organization_id).await?;
        Ok(VendorImport::new(
            vendor_revisions(&vendor, workspace, &[url.to_owned()]),
            vendor_runtime_paths(&vendor, workspace, url),
        ))
    }
}

/// The kit's answer to build protection (#1306).
#[async_trait]
impl VendorCodeImports for ShareSessionOrigin {
    async fn import_of(
        &self,
        caller: &SecurityContext,
        workspace_id: Uuid,
        repository_url: &str,
    ) -> anyhow::Result<VendorImport> {
        self.import(caller, workspace_id, repository_url).await
    }
}

#[async_trait]
impl SessionCodeOrigin for ShareSessionOrigin {
    async fn origin_env(
        &self,
        caller: &SecurityContext,
        workspace_id: Uuid,
        repository_urls: &[String],
    ) -> Vec<String> {
        match self.revisions(caller, workspace_id, repository_urls).await {
            Ok(revisions) if !revisions.is_empty() => {
                vec![format!("{ENV}={}", revisions.join(","))]
            }
            Ok(_) => Vec::new(),
            Err(error) => {
                tracing::warn!(
                    workspace = %workspace_id,
                    "studio-vendor-code: the session is not told the vendor's revision ({error:#})"
                );
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
#[path = "session_origin_tests.rs"]
mod tests;
