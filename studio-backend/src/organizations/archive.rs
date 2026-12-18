//! An archived project: kept, read only, restorable.
//!
//! Archiving hides a project from its workspace's default list and refuses
//! every write that names it with `PROJECT_ARCHIVED`, until it is restored.
//! Nothing is deleted: its configuration, sources, documents and history stay
//! as they were, and unarchiving makes it writable again.
//!
//! **Kept** as one account-management metadata row on the project's tenant,
//! `cf.studio.project.archive.v1`, written only by this gear as the service
//! after checking that the caller administers the project's organization
//! (`people.manage`, as deleting it is): the PDP refuses anybody else's write
//! of the row (`studio_authz_plugin::GEAR_HELD_METADATA`). Read by anyone
//! who reaches the project.
//!
//! **Enforced** in two places, both through [`ProjectArchive`] on the
//! ClientHub:
//!
//! - every core and kit gear's REST router (`kit_registry::gate`, the layer
//!   each gear already puts on its router): a write (`POST`, `PUT`, `PATCH`,
//!   `DELETE`) that names a project -- `project_id` in its query or its JSON
//!   body, or a `/projects/{id}` path segment -- answers 400
//!   `failed_precondition` with `PROJECT_ARCHIVED` before its handler runs;
//! - studio-mcp: a tool that is not a read, called with an archived
//!   `project_id`, answers the same reason before it calls anything. That
//!   also covers the tools that write account-management directly
//!   (`project_sources_set`).
//!
//! Not covered: account-management's own routes, which are not Studio's
//! routers (the portal's direct writes of `project.config` and of the
//! tenant's name; the screen offers neither on an archived project), and a
//! write that names its project only some other way (a `tenant_id`, a nested
//! body field). [`EXEMPT`] lists what an archived project still takes.
//!
//! What a gear's router reads is cached for [`CACHED_FOR`]; archiving and
//! unarchiving here clear this replica's cache at once, another replica
//! catches up within that time.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::anyhow;
use gts::GtsTypeId;
use serde::{Deserialize, Serialize};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::logo::SERVICE_SUBJECT_ID;

/// The metadata type the archive row is kept under, on the project's tenant.
pub const ARCHIVE_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.project.archive.v1~";

/// The reason a write to an archived project is refused with.
pub const PROJECT_ARCHIVED: &str = "PROJECT_ARCHIVED";

/// How long a gear's router trusts what it read of a project's archive.
pub const CACHED_FOR: Duration = Duration::from_secs(15);

/// The stored row. Archived when `archived` is true; unarchiving keeps the
/// row with `archived: false`, so the last change stays readable.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveRow {
    #[serde(default)]
    pub archived: bool,
    /// RFC 3339, when it was last archived or restored.
    #[serde(default)]
    pub changed_at: Option<String>,
    /// The subject who did it.
    #[serde(default)]
    pub changed_by: Option<String>,
}

/// What an archived project still takes: `(method, path)`, `*` for any
/// method. Restoring it, deleting it, and the routes that carry what a person
/// is doing rather than what the project holds.
pub const EXEMPT: [(&str, &str); 4] = [
    ("*", "/studio-organizations/v1/project-archive"),
    ("DELETE", "/studio-organizations/v1/projects"),
    ("*", "/studio-presence/"),
    ("*", "/studio-events/"),
];

/// The last path segments of a `POST` that reads: it asks, it does not keep.
const READING_POSTS: [&str; 4] = ["plan", "preview", "search", "query"];

/// Whether a request may change what it names: not a read, and not one of
/// [`EXEMPT`] or a reading `POST`.
pub fn is_guarded_write(method: &str, path: &str) -> bool {
    if !matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") {
        return false;
    }
    let exempt = EXEMPT.iter().any(|(m, p)| {
        (*m == "*" || *m == method)
            && if p.ends_with('/') {
                path.starts_with(p)
            } else {
                path == *p
            }
    });
    if exempt {
        return false;
    }
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    !(method == "POST" && READING_POSTS.contains(&last))
}

/// The project a request names in its path (`/projects/{id}`) or its query
/// (`project_id=`), the path first.
pub fn project_in(path: &str, query: Option<&str>) -> Option<Uuid> {
    let mut segments = path.split('/');
    while let Some(segment) = segments.next() {
        if segment == "projects"
            && let Some(id) = segments
                .clone()
                .next()
                .and_then(|s| Uuid::parse_str(s).ok())
        {
            return Some(id);
        }
    }
    query?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == "project_id").then(|| Uuid::parse_str(v.trim()).ok())?
    })
}

/// The project a JSON body names at its top level (`project_id`).
pub fn project_in_body(body: &[u8]) -> Option<Uuid> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    Uuid::parse_str(value.get("project_id")?.as_str()?.trim()).ok()
}

/// The sentence a refusal carries.
pub fn refusal_detail(project: Uuid) -> String {
    format!(
        "project {project} is archived, so it is read only: an administrator of its organization \
         restores it under Project › Settings (or with `project_archive_set`) before it is \
         changed"
    )
}

/// The REST answer: 400 `failed_precondition`, `PROJECT_ARCHIVED`, the
/// project's id as the violation's subject.
pub fn refusal(project: Uuid) -> CanonicalError {
    super::rest::OrganizationError::failed_precondition()
        .with_precondition_violation(
            project.to_string(),
            refusal_detail(project),
            PROJECT_ARCHIVED,
        )
        .create()
}

/// The text an MCP tool answers with, marked as its error.
pub fn tool_text(project: Uuid) -> String {
    format!("{PROJECT_ARCHIVED}: {}", refusal_detail(project))
}

fn service_context(tenant: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(SERVICE_SUBJECT_ID)
        .subject_type("service")
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("studio-organizations: cannot build a service context: {e}"))
}

/// The row and its version, read as `ctx`; `None` when it was never written.
async fn row_as(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> anyhow::Result<Option<(ArchiveRow, i64)>> {
    match am
        .get_metadata(ctx, project, GtsTypeId::new(ARCHIVE_METADATA_TYPE))
        .await
    {
        Ok(entry) => {
            let row: ArchiveRow = serde_json::from_value(entry.value)
                .map_err(|e| anyhow!("the stored archive row is unreadable: {e}"))?;
            Ok(Some((row, entry.version)))
        }
        Err(CanonicalError::NotFound { .. }) => Ok(None),
        Err(e) => Err(anyhow!("cannot read whether the project is archived: {e}")),
    }
}

/// The project's archive row as the caller reads it; the default (not
/// archived) when it was never written.
pub async fn read_as(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> anyhow::Result<ArchiveRow> {
    Ok(row_as(am, ctx, project)
        .await?
        .map(|(row, _)| row)
        .unwrap_or_default())
}

/// Archive `project`, or restore it, as the service; the caller's right to
/// it is checked before. Answers the row as kept.
pub async fn write(
    am: &Arc<dyn AccountManagementClient>,
    project: Uuid,
    archived: bool,
    by: Uuid,
) -> anyhow::Result<ArchiveRow> {
    let ctx = service_context(project)?;
    let stored = row_as(am.as_ref(), &ctx, project).await?;
    // Restoring a project never archived: done already.
    if !archived && stored.is_none() {
        return Ok(ArchiveRow::default());
    }
    if let Some((row, _)) = &stored
        && row.archived == archived
    {
        return Ok(row.clone());
    }
    let row = ArchiveRow {
        archived,
        changed_at: Some(chrono::Utc::now().to_rfc3339()),
        changed_by: Some(by.to_string()),
    };
    let mut request = UpsertMetadataRequest::new(
        GtsTypeId::new(ARCHIVE_METADATA_TYPE),
        serde_json::to_value(&row)?,
    );
    if let Some((_, version)) = stored {
        request = request.with_expected_version(version);
    }
    am.upsert_metadata(&ctx, project, request)
        .await
        .map_err(|e| anyhow!("cannot keep whether the project is archived: {e}"))?;
    Ok(row)
}

/// Whether a project is archived, for a gear that is about to change it.
/// Published on the ClientHub by this gear.
#[async_trait::async_trait]
pub trait ProjectArchive: Send + Sync + 'static {
    /// `true` only when the project's row says so; a row that cannot be read
    /// is not a refusal (the write's own route answers what it answers).
    async fn archived(&self, project: Uuid) -> bool;
    /// Forget what was read: the project was archived or restored here.
    fn changed(&self);
}

/// [`ProjectArchive`] over account-management, read as the service and kept
/// for [`CACHED_FOR`].
pub struct ArchiveReader {
    am: Arc<dyn AccountManagementClient>,
    kept: crate::ttl_cache::TtlCache<Uuid, Option<bool>>,
    epoch: AtomicU64,
}

impl ArchiveReader {
    pub fn new(am: Arc<dyn AccountManagementClient>) -> Self {
        Self {
            am,
            kept: crate::ttl_cache::TtlCache::new(CACHED_FOR, 4096),
            epoch: AtomicU64::new(0),
        }
    }
}

#[async_trait::async_trait]
impl ProjectArchive for ArchiveReader {
    async fn archived(&self, project: Uuid) -> bool {
        let am = Arc::clone(&self.am);
        let read = self
            .kept
            .get_or_compute(
                project,
                self.epoch.load(Ordering::Acquire),
                || async move {
                    let ctx = service_context(project).ok()?;
                    match row_as(am.as_ref(), &ctx, project).await {
                        Ok(row) => Some(row.is_some_and(|(row, _)| row.archived)),
                        Err(error) => {
                            tracing::warn!(%project, error = %format!("{error:#}"), "studio-organizations: whether a project is archived could not be read; the write goes on");
                            None
                        }
                    }
                },
                Option::is_some,
            )
            .await;
        read.unwrap_or(false)
    }

    fn changed(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
