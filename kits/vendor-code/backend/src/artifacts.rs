//! The artifact parts of a share, read as the caller through the owning
//! kits' public reads (ADR-0086, "The kit boundary"), and frozen at the
//! moment a version is published:
//!
//! - **specifications**: project-specs' spec list (`GET
//!   /studio-documents/v1/spec-rows`), each repository file typed as a spec
//!   read at the commit its source's last sync marked
//!   (`studio_kit_ports::project::ProjectSources`). A spec written in Studio
//!   and not yet committed has no file to copy and is listed as left out.
//! - **dependency-map**: the dependency-map kit's read of the project's map
//!   ([`DEPENDENCY_MAP_READ`], #1220). The part is offered only where that
//!   read answers for the project, so this kit does not depend on that one
//!   being installed, or even built.
//!
//! Step 1's part copiers live here until #1214 fills them out.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::mcp::Api;
use studio_kit_ports::project::ProjectSources;

use super::service::{Artifacts, Frozen};
use super::share::PartKind;
use super::store::content_hash;

/// project-specs' list of a project's specs (its `permissions.reads`).
pub const SPEC_ROWS_READ: &str = "/studio-documents/v1/spec-rows";

/// The dependency-map kit's read of a project's map (#1220): the part is
/// offered where it answers 2xx.
pub const DEPENDENCY_MAP_READ: &str = "/studio-dependency-map/v1/map";

/// A spec row's `state` that makes the file a spec: a type a detector chose,
/// a person confirmed, or a person set.
const SPEC_STATES: [&str; 3] = ["detected", "confirmed", "manual"];

/// The artifacts as the caller reads them: the backend's API with the
/// caller's own header, and the project's synced files.
pub struct CallerArtifacts {
    pub api: Option<Api>,
    pub sources: Option<Arc<dyn ProjectSources>>,
}

fn project_query(project: Uuid) -> Vec<(String, String)> {
    vec![("project_id".to_owned(), project.to_string())]
}

#[async_trait]
impl Artifacts for CallerArtifacts {
    async fn offers(&self, _ctx: &SecurityContext, project: Uuid, kind: PartKind) -> bool {
        match kind {
            PartKind::Repository => true,
            // Project specs is a kit Vendor code requires.
            PartKind::Specifications => true,
            PartKind::DependencyMap => {
                let Some(api) = &self.api else {
                    return false;
                };
                api.get_answer(DEPENDENCY_MAP_READ, &project_query(project))
                    .await
                    .is_ok_and(|a| a.ok())
            }
        }
    }

    async fn freeze(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kind: PartKind,
    ) -> Result<Frozen, String> {
        let api = self
            .api
            .as_ref()
            .ok_or("Studio's own API is not reachable from this gear yet")?;
        match kind {
            PartKind::Repository => Err("a repository is copied by a snapshot run".to_owned()),
            PartKind::DependencyMap => {
                let map = api
                    .get(DEPENDENCY_MAP_READ, &project_query(project))
                    .await
                    .map_err(|e| format!("the dependency map could not be read: {}", e.0))?;
                Ok(Frozen {
                    content: json!({ "map": map }),
                    files: 1,
                })
            }
            PartKind::Specifications => {
                let rows = api
                    .get(SPEC_ROWS_READ, &project_query(project))
                    .await
                    .map_err(|e| format!("the specifications could not be listed: {}", e.0))?;
                let sources = self
                    .sources
                    .as_ref()
                    .ok_or("the project's sources are not readable in this deployment")?;
                let dirs = sources.sources(ctx, project).await.unwrap_or_default();
                let mut files = Vec::new();
                let mut left_out = Vec::new();
                for row in spec_files(&rows) {
                    let dir = dirs
                        .iter()
                        .find(|d| d.full_path.eq_ignore_ascii_case(&row.repository))
                        .map(|d| d.dir.clone());
                    let text = match dir {
                        Some(dir) => sources
                            .synced_file(ctx, project, Some(&dir), &row.path)
                            .await
                            .map_err(|e| format!("{} could not be read: {e:#}", row.path))?,
                        None => None,
                    };
                    match text {
                        Some(text) => files.push(json!({
                            "path": row.path,
                            "repository": row.repository,
                            "type_key": row.type_key,
                            "sha256": content_hash(&Value::String(text.clone())),
                            "text": text,
                        })),
                        None => left_out
                            .push(json!({ "path": row.path, "why": "not in the synced checkout" })),
                    }
                }
                for name in authored(&rows) {
                    left_out
                        .push(json!({ "name": name, "why": "written in Studio, not committed" }));
                }
                let count = u32::try_from(files.len()).unwrap_or(u32::MAX);
                Ok(Frozen {
                    content: json!({ "files": files, "left_out": left_out }),
                    files: count,
                })
            }
        }
    }
}

/// One repository file the spec list types as a spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecFile {
    pub path: String,
    pub repository: String,
    pub type_key: String,
}

/// The spec list's repository files typed as specs, in its order.
pub fn spec_files(rows: &Value) -> Vec<SpecFile> {
    rows["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["origin"] == "repository")
        .filter(|r| {
            r["state"]
                .as_str()
                .is_some_and(|s| SPEC_STATES.contains(&s))
        })
        .filter_map(|r| {
            Some(SpecFile {
                path: r["path"].as_str().filter(|p| !p.is_empty())?.to_owned(),
                repository: r["repo_full_path"]
                    .as_str()
                    .filter(|p| !p.is_empty())?
                    .to_owned(),
                type_key: r["type_key"].as_str()?.to_owned(),
            })
        })
        .collect()
}

/// The spec list's documents written in Studio, by name.
fn authored(rows: &Value) -> Vec<String> {
    rows["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["origin"] == "authored")
        .filter_map(|r| r["name"].as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_typed_repository_files_are_copied_as_specs() {
        let rows = json!({ "items": [
            { "origin": "repository", "path": "docs/prd.md", "repo_full_path": "acme/web", "type_key": "prd", "state": "confirmed" },
            { "origin": "repository", "path": "docs/adr.md", "repo_full_path": "acme/web", "type_key": "adr", "state": "detected" },
            { "origin": "repository", "path": "README.md", "repo_full_path": "acme/web", "type_key": null, "state": "not_a_document" },
            { "origin": "repository", "path": "notes.md", "repo_full_path": "acme/web", "type_key": "x", "state": "unknown" },
            { "origin": "repository", "path": "lost.md", "repo_full_path": "", "type_key": "prd", "state": "manual" },
            { "origin": "authored", "name": "Draft", "path": "", "type_key": "prd" }
        ]});
        let files = spec_files(&rows);
        assert_eq!(
            files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["docs/prd.md", "docs/adr.md"]
        );
        assert_eq!(files[0].repository, "acme/web");
        assert_eq!(authored(&rows), ["Draft"]);
        assert!(spec_files(&json!({})).is_empty());
    }
}
