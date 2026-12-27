//! A project's repositories, as its configuration lists them: one record,
//! `project.config` `sources[]` on the project's tenant (account-management's
//! tenant metadata), which the portal's project wizard writes:
//!
//! ```json
//! { "connection_id": "<uuid>", "full_path": "acme/api",
//!   "clone_url": "https://github.com/acme/api.git", "branch": "main",
//!   "share_mode": "pull_request" }
//! ```
//!
//! The record's shape and its reading, which the core and a kit's crate both
//! name: moved from the core's `project_sources`, which re-exports each item,
//! when the sync moved into the Project Git kit's crate (#1201). The rest of
//! what the core does with a project's sources (folding an old gear
//! repository in, the MCP tools, the ports it fills over them) stays there.
//!
//! The directory a source is checked out into is not stored. It is derived
//! from `full_path` here exactly as the portal derives it
//! (`checkoutDirectory`), so "open this file in the editor" and the clone
//! agree on where the file is.
//!
//! What resolves a source's connection is the core's connection catalogue:
//! [`SourceConnections`], published on the ClientHub by the core
//! (studio-organizations).

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use gts::GtsTypeId;
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::mcp::Api;

fn flag(entry: &Value, key: &str) -> bool {
    entry.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn text<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Project attributes, including the repositories it is made of.
pub const PROJECT_CONFIG_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.project.config.v1~";

/// A connection whose token only its owner may use. Its repositories are still
/// the project's, but a session several people share must not clone them with
/// one person's credential.
pub const PERSONAL_SCOPE: &str = "personal";

/// The directory name for a source whose `full_path` has no last segment.
const FALLBACK_DIR: &str = "source";

/// How "Share with the team" lands edits in a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShareMode {
    /// Commit and push to the working branch.
    #[default]
    Branch,
    /// Push to a per-person branch and open a pull request into the working
    /// branch.
    PullRequest,
}

impl ShareMode {
    /// `"pull_request"` is the one value with a meaning of its own; anything
    /// else, absent included, is [`ShareMode::Branch`].
    pub fn parse(raw: Option<&str>) -> Self {
        match raw {
            Some("pull_request") => Self::PullRequest,
            _ => Self::Branch,
        }
    }

    /// The value as the project config spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::PullRequest => "pull_request",
        }
    }
}

/// One repository of a project.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectSource {
    /// The connection it is read through. `None` when the entry names none or
    /// names it unreadably: it is still cloned, without credentials.
    pub connection_id: Option<Uuid>,
    /// `owner/repo` (or a GitLab group path) on the provider.
    pub full_path: String,
    pub clone_url: String,
    /// The branch to check out; the repository's default when absent.
    pub branch: Option<String>,
    /// The directory under the workspace root it is checked out into.
    pub dir: String,
    /// How "Share with the team" lands edits here.
    pub share_mode: ShareMode,
    /// "Create a gear" puts new gears here.
    pub gears_here: bool,
    /// A published `product.gdl` goes here.
    pub publish_here: bool,
}

/// `acme/Studio.Web` → `studio-web`: the last segment, lower case, anything
/// outside `[a-z0-9_-]` replaced by `-`.
pub fn checkout_dir(full_path: &str) -> String {
    let last = full_path.split('/').rfind(|s| !s.is_empty()).unwrap_or("");
    let dir: String = last
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if dir.is_empty() {
        FALLBACK_DIR.to_owned()
    } else {
        dir
    }
}

/// The `sources` of a project config, in order, each with its directory.
///
/// An entry without a `clone_url` has nothing to clone and is left out, and it
/// takes no directory: a second source with the same last segment is `-2`,
/// `-3`… in the order they are listed, the same suffixes the portal gives.
pub fn parse(config: &Value) -> Vec<ProjectSource> {
    let entries = config
        .get("sources")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut taken = HashSet::new();
    let mut out = Vec::new();
    for entry in entries {
        let Some(clone_url) = text(entry, "clone_url") else {
            continue;
        };
        let full_path = text(entry, "full_path").unwrap_or("");
        let base = checkout_dir(full_path);
        let mut dir = base.clone();
        let mut suffix = 2;
        while !taken.insert(dir.clone()) {
            dir = format!("{base}-{suffix}");
            suffix += 1;
        }
        out.push(ProjectSource {
            connection_id: text(entry, "connection_id").and_then(|id| Uuid::parse_str(id).ok()),
            full_path: full_path.to_owned(),
            clone_url: clone_url.to_owned(),
            branch: text(entry, "branch").map(str::to_owned),
            dir,
            share_mode: ShareMode::parse(text(entry, "share_mode")),
            gears_here: flag(entry, "gears_here"),
            publish_here: flag(entry, "publish_here"),
        });
    }
    out
}

/// A clone URL reduced to what names the repository: host and path, without
/// the scheme, credentials, a query, a fragment, a trailing slash or `.git`,
/// in lower case. A query can carry a token (`?access_token=`), and the key is
/// stored (`artifact_ingest::clone_status`), so it never keeps one.
pub fn repository_key(url: &str) -> Option<String> {
    let (_, rest) = url.trim().split_once("://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let path = path.trim_end_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("{host}/{path}").to_ascii_lowercase())
}

/// Whether two clone URLs name the same repository: what differs between a
/// URL somebody pasted and the one the provider answered with does not count.
pub fn same_repository(a: &str, b: &str) -> bool {
    match (repository_key(a), repository_key(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The source whose clone URL names the repository `url` names.
pub fn source_for_url<'a>(sources: &'a [ProjectSource], url: &str) -> Option<&'a ProjectSource> {
    sources.iter().find(|s| same_repository(&s.clone_url, url))
}

/// The project's sources, read under the caller's identity. `None` when its
/// config is not there or not visible to the caller (account-management
/// answers both as not found); a config that could not be read for any other
/// reason is `None` too, and logged with its cause. A reader that must tell
/// the two apart -- an unreadable config is not "no sources" -- asks
/// [`read_checked`].
pub async fn read(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> Option<Vec<ProjectSource>> {
    match read_checked(am, ctx, project).await {
        Ok(sources) => sources,
        Err(reason) => {
            tracing::warn!(project_id = %project, %reason, "project sources: the project's config could not be read");
            None
        }
    }
}

/// What a reader names as the source that could not be read when the
/// project's config itself, its list of sources, could not be.
pub const CONFIG_SOURCE: &str = "project config";

/// The project's sources, read under the caller's identity: `Ok(None)` when
/// it has no config the caller sees, `Err` with the reason when its config
/// could not be read.
pub async fn read_checked(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> Result<Option<Vec<ProjectSource>>, String> {
    sources_of(
        am.get_metadata(ctx, project, GtsTypeId::new(PROJECT_CONFIG_TYPE))
            .await
            .map(|entry| entry.value),
    )
}

/// What a read of `project.config` says of the sources: not found is no
/// config; any other failure is a reason, never "no sources".
fn sources_of(
    read: Result<Value, toolkit_canonical_errors::CanonicalError>,
) -> Result<Option<Vec<ProjectSource>>, String> {
    match read {
        Ok(value) => Ok(Some(parse(&value))),
        Err(toolkit_canonical_errors::CanonicalError::NotFound { .. }) => Ok(None),
        Err(e) => Err(format!("the project's config could not be read: {e}")),
    }
}

/// The workflow that builds the project's product (ADR-0045): `build` in
/// `project.config`, `{ "repo": "acme/api", "workflow": "build.yml" }`, set
/// from the project's Builds tab. Build starts it, and the tab speaks of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildWorkflow {
    pub repo: String,
    pub workflow: String,
}

/// The project's build workflow, when its config names one in full.
pub fn build_workflow(config: &Value) -> Option<BuildWorkflow> {
    let build = config.get("build")?;
    Some(BuildWorkflow {
        repo: text(build, "repo")?.to_owned(),
        workflow: text(build, "workflow")?.to_owned(),
    })
}

/// The project's config as it is stored, read under the caller's identity.
/// `None` when it cannot be read, as [`read`].
pub async fn read_config(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> Option<Value> {
    am.get_metadata(ctx, project, GtsTypeId::new(PROJECT_CONFIG_TYPE))
        .await
        .ok()
        .map(|entry| entry.value)
}

/// Change the project's config as `ctx` and write it back, version-checked so
/// a concurrent writer is not lost: `change` answers whether it changed
/// anything, and nothing is written when it did not. `Ok(false)` when there
/// was nothing to change.
pub async fn update_config(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
    mut change: impl FnMut(&mut Value) -> bool,
) -> anyhow::Result<bool> {
    let mut last = None;
    for _ in 0..3 {
        let (mut value, version) = match am
            .get_metadata(ctx, project, GtsTypeId::new(PROJECT_CONFIG_TYPE))
            .await
        {
            Ok(entry) => (entry.value, entry.version),
            Err(e) => return Err(anyhow::anyhow!("the project's config cannot be read: {e}")),
        };
        if !change(&mut value) {
            return Ok(false);
        }
        let mut request = account_management_sdk::UpsertMetadataRequest::new(
            GtsTypeId::new(PROJECT_CONFIG_TYPE),
            value,
        );
        if version > 0 {
            request = request.with_expected_version(version);
        }
        match am.upsert_metadata(ctx, project, request).await {
            Ok(_) => return Ok(true),
            Err(e) => last = Some(e.to_string()),
        }
    }
    Err(anyhow::anyhow!(
        "the project's config could not be written: {}",
        last.unwrap_or_default()
    ))
}

/// A source with what its connection says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub source: ProjectSource,
    /// The connection's credstore reference, when the connection is found
    /// from this project. It also keys the server's synced clone.
    pub secret_ref: Option<String>,
    /// The connection is one person's: its token is theirs alone.
    pub personal: bool,
    /// The tenant whose catalogue row holds the connection -- possibly
    /// above the project, which sees its ancestors' connections.
    pub holder: Option<Uuid>,
    /// Set by [`git_sources`] when that holder is outside the project's
    /// organization (the platform's root, another organization): the
    /// connection is not the organization's to clone or push with
    /// (`cpt-studio-constraint-connector-own-connections`).
    pub held_outside: Option<Uuid>,
}

/// What a kit's gear reads of each of a project's sources, added to
/// the core's `project_sources` under its `key` (a port, ADR-0079 §4): the clone status
/// is project-git's. Registered in the gear's own module with
/// `inventory::submit! { studio_kit_ports::sources::SourceReading { … } }`.
pub struct SourceReading {
    /// Where each source carries it (`clone`). A list read and sent back to
    /// `project_sources_set` keeps none of it: it is a reading, not a setting.
    pub key: &'static str,
    /// The gear that reads it, for readers of the registry.
    pub gear: &'static str,
    /// The project's readings as the person may read them,
    /// `{"items": [{"clone_url", …}]}` matched to the sources by
    /// `clone_url`; `None` when there are none to read.
    pub read: fn(Api, String) -> ReadingFuture,
}

pub type ReadingFuture = Pin<Box<dyn Future<Output = Option<Value>> + Send>>;

inventory::collect!(SourceReading);

/// A project's sources with what their connections say, and one connection
/// as a source names it: what a kit reads of the connection catalogue for a
/// project's repositories, published on the ClientHub by the core
/// (studio-organizations), which keeps the catalogue. Every read is the
/// caller's (#1201).
#[async_trait]
pub trait SourceConnections: Send + Sync + 'static {
    /// The project's sources, each with its connection's credstore
    /// reference, read as `ctx`. `None` when its config cannot be read.
    async fn resolve(&self, ctx: &SecurityContext, project: Uuid) -> Option<Vec<Resolved>>;

    /// Connection `id`, looked for from `project` up its tenant tree as
    /// `ctx` reads the catalogue: its provider key and credstore reference.
    /// `None` when it is not there for that caller.
    async fn connection(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        id: Uuid,
    ) -> Option<SourceConnectionRef>;
}

/// What a kit's gear does when a person changed a tenant's sources (an
/// organization's or a project's `project.config` `sources[]`): read them
/// again now, rather than on its next walk. The core's studio-user asks
/// every registration whose kit applies to the organization
/// (`POST /studio-user/v1/me/sources-changed`), as the person through the
/// registration's own routes ([`Api`]), and names no kit.
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::sources::SourcesChanged {
///         id: "acme",
///         kit: "acme",
///         gear: "studio-acme",
///         order: 10,
///         run: acme_reread,
///     }
/// }
/// ```
pub struct SourcesChanged {
    /// Its id, as the answer names the registrations that were asked.
    pub id: &'static str,
    /// The kit it belongs to: it is asked only where that kit applies to the
    /// organization.
    pub kit: &'static str,
    /// The gear that runs it: a gear the deployment does not run is not
    /// asked.
    pub gear: &'static str,
    /// Where it stands among the registrations, lowest first.
    pub order: u16,
    /// Read the sources of `tenant` (the organization's or a project's id)
    /// in `organization` again, as the person. An `Err` says why it could
    /// not; the sources are saved whatever it answers.
    pub run: fn(Api, SourcesOf) -> SourcesChangedFuture,
}

/// Whose sources changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourcesOf {
    /// The organization the person acts in.
    pub organization: String,
    /// The tenant whose `sources[]` changed: the organization or one of its
    /// projects.
    pub tenant: String,
}

pub type SourcesChangedFuture =
    Pin<Box<dyn Future<Output = Result<(), crate::mcp::ToolError>> + Send>>;

inventory::collect!(SourcesChanged);

/// Every [`SourcesChanged`] registration, as submitted (the core orders and
/// filters them).
pub fn on_change() -> impl Iterator<Item = &'static SourcesChanged> {
    inventory::iter::<SourcesChanged>.into_iter()
}

/// A source's connection as [`SourceConnections::connection`] finds it:
/// never its credential, only where credstore keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceConnectionRef {
    /// The driver key: `github`, `gitlab`, …
    pub provider: String,
    /// The connection's credstore reference.
    pub secret_ref: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_unreadable_config_is_a_reason_not_no_sources() {
        let read = sources_of(Ok(json!({ "sources": [
            { "full_path": "acme/api", "clone_url": "https://github.com/acme/api.git" },
        ]})))
        .unwrap()
        .unwrap();
        assert_eq!(read.len(), 1);
        let failed = sources_of(Err(toolkit_canonical_errors::CanonicalError::internal(
            "account-management is down",
        )
        .create()));
        let reason = failed.expect_err("a failed read is not an empty list");
        assert!(
            reason.contains("could not be read"),
            "the reason says what failed: {reason}"
        );
    }
}
