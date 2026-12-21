//! A project's repositories: one record, `project.config` `sources[]`.
//!
//! The portal's project wizard writes each repository a project is made of as
//!
//! ```json
//! { "connection_id": "<uuid>", "full_path": "acme/api",
//!   "clone_url": "https://github.com/acme/api.git", "branch": "main",
//!   "share_mode": "pull_request" }
//! ```
//!
//! under the project's own tenant. Everything that asks "which repositories
//! does this project have" reads it through this module: the IDE session
//! (what to clone), the Git proxy (what a desktop may clone), the components
//! catalogue (whose dependencies to read), documents (which checkout to read)
//! and the push refresh (what to sync). The prototype's older record, the
//! workspace settings' `repos[]`, is no longer one of them; `backfill` moves
//! what it held into this one.
//!
//! The directory a source is checked out into is not stored. It is derived
//! from `full_path` here exactly as the portal derives it
//! (`checkoutDirectory`), so "open this file in the editor" and the clone
//! agree on where the file is.
//!
//! Two flags say what a source is for besides being cloned (ADR-0060):
//!
//! - `gears_here`: "Create a gear" puts new gears here. It is what the
//!   separate project gear repository (`project_gear_repo`) used to be;
//!   [`fold_gear_repo`] moves an old record into the list.
//! - `publish_here`: a product description published to the repository
//!   (ADR-0053 §3) goes here. Without one, Studio keeps the revisions only.
//!
//! Neither decides what a build clones: a build clones every source its
//! product uses ([`description_home`] for the `path(...)` ones).
//!
//! `share_mode` is how the IDE's "Share with the team" lands a person's edits
//! in that repository: `branch` commits and pushes to the working branch,
//! `pull_request` pushes to the person's own branch and opens a pull request
//! into it. Absent, or anything else, is `branch` — what every project did
//! before the choice existed.

use std::collections::HashSet;

use account_management_sdk::AccountManagementClient;
use gts::GtsTypeId;
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::connectors::sdk::{check_owned, connection_by_id, holder_of_row};

/// One Git source of a project, as a session or a desktop clones it, and why
/// it goes upstream without a token: the kits' port's
/// (`studio_kit_ports::git`), re-exported where they were.
pub use studio_kit_ports::git::{NoToken, RemoteSource as Source};

/// The record's shape and its reading, which a kit's crate names too: the
/// sources port's (`studio_kit_ports::sources`), moved there when the sync
/// moved into the Project Git kit's crate (#1201), re-exported where they were.
pub use studio_kit_ports::sources::{
    CONFIG_SOURCE, PERSONAL_SCOPE, PROJECT_CONFIG_TYPE, ProjectSource, Resolved, ShareMode, parse,
    read, read_checked, read_config, same_repository, source_for_url, update_config,
};
#[cfg(test)]
pub use studio_kit_ports::sources::{checkout_dir, repository_key};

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

/// The source the product's description travels with: the one marked
/// `publish_here`, else the first read through a connection, else the first.
/// A `path(...)` source of the description resolves inside it, and a build
/// lays the description in its checkout. `None` for a project with no
/// sources.
pub fn description_home(sources: &[ProjectSource]) -> Option<&ProjectSource> {
    sources
        .iter()
        .find(|s| s.publish_here)
        .or_else(|| sources.iter().find(|s| s.connection_id.is_some()))
        .or_else(|| sources.first())
}

/// The source a published description goes to: only the one marked
/// `publish_here`. `None` keeps the revisions in Studio alone.
pub fn publish_source(sources: &[ProjectSource]) -> Option<&ProjectSource> {
    sources.iter().find(|s| s.publish_here)
}

/// The source "Create a gear" writes into: the one marked `gears_here`.
pub fn gears_source(sources: &[ProjectSource]) -> Option<&ProjectSource> {
    sources.iter().find(|s| s.gears_here)
}

/// A project gear repository as it was recorded before it became a source
/// (`project_gear_repo`: `{tenant, connection_id, repo, branch}`), folded
/// into `config`'s `sources[]` as the source marked `gears_here`.
///
/// The source that is that repository already takes the flag; otherwise the
/// repository is appended, with `clone_url` on `host` (GitHub when the
/// connection's host is not known). Idempotent: a config with a `gears_here`
/// source already is left as it is. `true` when `config` changed.
pub fn fold_gear_repo(config: &mut Value, gear_repo: &Value, host: Option<&str>) -> bool {
    let Some(repo) = text(gear_repo, "repo").map(str::to_owned) else {
        return false;
    };
    if !config.is_object() {
        *config = Value::Object(serde_json::Map::new());
    }
    let Some(obj) = config.as_object_mut() else {
        return false;
    };
    let sources = obj
        .entry("sources")
        .or_insert_with(|| Value::Array(Vec::new()));
    if !sources.is_array() {
        *sources = Value::Array(Vec::new());
    }
    let Some(list) = sources.as_array_mut() else {
        return false;
    };
    if list.iter().any(|e| flag(e, "gears_here")) {
        return false;
    }
    let host = host
        .map(|h| h.trim().trim_end_matches('/'))
        .filter(|h| !h.is_empty())
        .unwrap_or("https://github.com");
    let url = format!("{host}/{repo}.git");
    let same = |e: &Value| {
        text(e, "clone_url").is_some_and(|u| same_repository(u, &url))
            || text(e, "full_path").is_some_and(|p| p.eq_ignore_ascii_case(&repo))
    };
    if let Some(entry) = list.iter_mut().find(|e| same(e)) {
        if let Some(e) = entry.as_object_mut() {
            e.insert("gears_here".into(), Value::Bool(true));
        }
        return true;
    }
    let mut entry = serde_json::Map::new();
    if let Some(c) = text(gear_repo, "connection_id") {
        entry.insert("connection_id".into(), Value::String(c.to_owned()));
    }
    entry.insert("full_path".into(), Value::String(repo));
    entry.insert("clone_url".into(), Value::String(url));
    if let Some(b) = text(gear_repo, "branch") {
        entry.insert("branch".into(), Value::String(b.to_owned()));
    }
    entry.insert("gears_here".into(), Value::Bool(true));
    entry.insert(
        "folded_from".into(),
        Value::String("project_gear_repo".into()),
    );
    list.push(Value::Object(entry));
    true
}

/// Make `repo` (`{connection_id, repo, branch}`, cloned from `url`) the
/// source marked `gears_here`: the flag moves to it, and it is added to the
/// sources when it is not one. Always a change.
pub fn set_gears_here(config: &mut Value, repo: &Value, url: &str, host: Option<&str>) -> bool {
    if !mark_only(config, "gears_here", Some(url)) {
        mark_only(config, "gears_here", None);
        fold_gear_repo(config, repo, host);
    }
    true
}

/// Mark the source of `config` that is `url`'s repository with `key`, and
/// clear it on every other: one source carries each flag. `false` when no
/// source is that repository.
pub fn mark_only(config: &mut Value, key: &str, url: Option<&str>) -> bool {
    let Some(list) = config.get_mut("sources").and_then(Value::as_array_mut) else {
        return url.is_none();
    };
    let mut found = url.is_none();
    for entry in list.iter_mut() {
        let this =
            url.is_some_and(|u| text(entry, "clone_url").is_some_and(|c| same_repository(c, u)));
        found |= this;
        if let Some(e) = entry.as_object_mut() {
            if this {
                e.insert(key.into(), Value::Bool(true));
            } else {
                e.remove(key);
            }
        }
    }
    found
}

/// Every repository the project's config names, as `owner/name` paths: its
/// sources (path and clone url), the git url it was seeded from, and the
/// repository its build runs in. A project working on a fork names the fork
/// as its source and the upstream as `source_git_url`; analytics keyed by
/// repository (Insight) hold the upstream, so a reader asking about the
/// project's work wants both.
pub fn repositories(config: &Value) -> Vec<String> {
    let str_at = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let mut out: Vec<String> = Vec::new();
    for s in parse(config) {
        out.push(s.full_path);
        out.extend(url_path(&s.clone_url));
    }
    out.extend(str_at(config, "source_git_url").and_then(|u| url_path(&u)));
    out.extend(config.get("build").and_then(|b| str_at(b, "repo")));
    let mut seen = HashSet::new();
    out.into_iter()
        .map(|r| r.trim().trim_matches('/').to_ascii_lowercase())
        .filter(|r| r.contains('/') && seen.insert(r.clone()))
        .collect()
}

/// The `owner/name` path of a git url: `https://host/owner/name(.git)` or
/// `git@host:owner/name(.git)`. `None` for anything without a path.
fn url_path(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = if let Some((_, after)) = url.split_once("://") {
        after.split_once('/')?.1
    } else {
        url.split_once(':')?.1
    };
    let path = rest.split(['?', '#']).next()?.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    path.contains('/').then(|| path.to_owned())
}

/// The repositories the project is made of ([`repositories`]), read under the
/// caller's identity. `None` when its config cannot be read.
pub async fn read_repositories(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> Option<Vec<String>> {
    let entry = am
        .get_metadata(ctx, project, GtsTypeId::new(PROJECT_CONFIG_TYPE))
        .await
        .ok()?;
    Some(repositories(&entry.value))
}

/// The project's sources, each with its connection's reference.
pub async fn resolve(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> Option<Vec<Resolved>> {
    let sources = read(am, ctx, project).await?;
    // Each lookup walks the catalogue up from the project, and they do not
    // depend on one another: asked together, a project of several sources
    // waits for one walk rather than one per source. `join_all` keeps the
    // sources' order.
    let lookups = futures_util::future::join_all(sources.iter().map(|source| async move {
        match source.connection_id {
            Some(id) => connection_by_id(am, ctx, project, id).await,
            None => None,
        }
    }))
    .await;
    let mut out = Vec::with_capacity(sources.len());
    for (source, found) in sources.into_iter().zip(lookups) {
        if found.is_none()
            && let Some(id) = source.connection_id
        {
            // The source names a connection nobody can find from here: it
            // goes on without a token, and a private repository then fails at
            // the provider with a reason ("could not read Username") that
            // points nowhere near this. Say so where it happens (#1067).
            tracing::warn!(
                %project,
                repo = %source.full_path,
                connection = %id,
                "project source: its connection is not found from this project — it is used without a token"
            );
        }
        let holder = found.as_ref().map(|(at, c)| holder_of_row(c, *at));
        let connection = found.map(|(_, c)| c);
        out.push(Resolved {
            secret_ref: connection.as_ref().map(|c| c.secret_ref.clone()),
            personal: connection
                .as_ref()
                .is_some_and(|c| c.scope == PERSONAL_SCOPE),
            holder,
            held_outside: None,
            source,
        });
    }
    Some(out)
}

/// A resolved source as a Git source to clone: named by its directory, with
/// the connection's token reference — unless the connection is personal,
/// whose token a session several people share must not carry, or held
/// outside the project's organization, whose token is not the
/// organization's to use.
pub fn to_git_source(resolved: Resolved) -> Source {
    let lends = !resolved.personal && resolved.held_outside.is_none();
    let no_token = if resolved.held_outside.is_some() {
        Some(NoToken::HeldOutside)
    } else if resolved.secret_ref.is_none() {
        Some(if resolved.source.connection_id.is_none() {
            NoToken::NoConnection
        } else {
            NoToken::ConnectionNotFound
        })
    } else if resolved.personal {
        Some(NoToken::Personal)
    } else {
        None
    };
    Source {
        no_token,
        name: resolved.source.dir,
        url: resolved.source.clone_url,
        branch: resolved.source.branch,
        target: None,
        token_ref: resolved.secret_ref.filter(|_| lends),
        held_outside: resolved.held_outside,
    }
}

/// The project's sources as Git sources to clone (see [`to_git_source`]).
/// A source whose connection is held outside the project's organization
/// carries no token and says whose it was ([`Source::held_outside`]).
pub async fn git_sources(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    project: Uuid,
) -> Option<Vec<Source>> {
    let mut resolved = resolve(am, ctx, project).await?;
    for r in &mut resolved {
        if let Some(holder) = r.holder
            && let Err(refused) = check_owned(am, ctx, project, project, Some(holder)).await
        {
            tracing::warn!(%project, repo = %r.source.full_path, holder = %refused.holder, "a project source's connection is held outside its organization; its token is not used");
            r.held_outside = Some(refused.holder);
        }
    }
    Some(resolved.into_iter().map(to_git_source).collect())
}

#[path = "project_sources_mcp.rs"]
mod mcp;
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
// The pipeline starts here: a project's sources (then its connections, the
// product's description, where it runs, its builds and their runs).
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-organizations",
        order: 80,
        tools: mcp::tools,
    }
}

/// A project's sources and their synced files as the kits' port has them
/// (`studio_kit_ports::project::ProjectSources`), for a kit whose backend is a
/// crate of its own: [`read`] for the list, the checkout port
/// (`crate::project_checkout`) for a file. Resolved per call, so the gear that
/// publishes it does not wait for the syncing kit's.
pub struct HubProjectSources(pub std::sync::Arc<toolkit::client_hub::ClientHub>);

#[async_trait::async_trait]
impl studio_kit_ports::project::ProjectSources for HubProjectSources {
    async fn sources(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Option<Vec<studio_kit_ports::project::SourceRef>> {
        let am = self.0.get::<dyn AccountManagementClient>().ok()?;
        let sources = read(am.as_ref(), ctx, project_id).await?;
        Some(
            sources
                .into_iter()
                .map(|s| studio_kit_ports::project::SourceRef {
                    dir: s.dir,
                    full_path: s.full_path,
                })
                .collect(),
        )
    }

    async fn first_synced_file(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        source: Option<&str>,
        paths: &[&str],
    ) -> anyhow::Result<Option<(usize, String)>> {
        let Ok(checkouts) = self.0.get::<dyn crate::project_checkout::ProjectCheckout>() else {
            return Ok(None);
        };
        let all = checkouts.project_checkouts(ctx, project_id).await;
        let found = match source {
            Some(name) => all.into_iter().find(|(s, _)| s.dir == name),
            None => all.into_iter().next(),
        };
        let Some((_, Some(checkout))) = found else {
            return Ok(None);
        };
        // The port reads only what a sync marked: `checkout.commit` falls back
        // to `HEAD` for a checkout no sync has marked yet (the first sync's
        // clone before it writes the ref, or the IDE's own), so resolve the
        // marker itself, once, and read every path at that commit.
        let Some(commit) = checkout
            .resolve(crate::connectors::sdk::git_checkout::SYNCED_REF)
            .await
        else {
            return Ok(None);
        };
        for (i, path) in paths.iter().enumerate() {
            if let Some(text) = checkout.read_file_at(&commit, path).await? {
                return Ok(Some((i, text)));
            }
        }
        Ok(None)
    }

    async fn synced_tree(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        source: &str,
    ) -> anyhow::Result<Option<studio_kit_ports::project::SyncedTree>> {
        let Some(checkout) = self.synced_checkout(ctx, project_id, source).await else {
            return Ok(None);
        };
        // Only what a sync marked, as `first_synced_file` reads.
        let Some(commit) = checkout
            .resolve(crate::connectors::sdk::git_checkout::SYNCED_REF)
            .await
        else {
            return Ok(None);
        };
        let (dir, rev) = (checkout.dir.clone(), commit.clone());
        let files = tokio::task::spawn_blocking(move || {
            crate::connectors::sdk::git_checkout::ls_tree_at(&dir, &rev)
        })
        .await
        .map_err(|e| anyhow::anyhow!("the tree read did not finish: {e}"))?
        .ok_or_else(|| anyhow::anyhow!("{}'s files could not be listed", checkout.full_path))?;
        Ok(Some(studio_kit_ports::project::SyncedTree {
            commit,
            files: files.into_iter().map(|(path, _, _)| path).collect(),
        }))
    }

    async fn synced_texts(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        source: &str,
        commit: &str,
        paths: &[String],
    ) -> anyhow::Result<Vec<(String, String)>> {
        let Some(checkout) = self.synced_checkout(ctx, project_id, source).await else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(paths.len());
        for path in paths {
            if let Some(text) = checkout.read_file_at(commit, path).await? {
                out.push((path.clone(), text));
            }
        }
        Ok(out)
    }
}

impl HubProjectSources {
    /// Source `source`'s checkout of `project_id`, read as `ctx` reads the
    /// project's config; `None` when it is no source the caller sees or it
    /// was never synced here.
    async fn synced_checkout(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        source: &str,
    ) -> Option<crate::project_checkout::SourceCheckout> {
        let checkouts = self
            .0
            .get::<dyn crate::project_checkout::ProjectCheckout>()
            .ok()?;
        checkouts
            .project_checkouts(ctx, project_id)
            .await
            .into_iter()
            .find(|(s, _)| s.dir == source)
            .and_then(|(_, checkout)| checkout)
    }
}

/// A project's Git sources as Studio's Git remote serves them, for the
/// Project Git kit's crate (`studio_kit_ports::git::ProjectRemotes`): the
/// core reads the project's config, its connections and its checkout, so the
/// kit names none of them.
/// A project's sources with their connections, and one connection as a
/// source names it, for the sync in the Project Git kit's crate (#1201): the
/// catalogue reads every core gear makes ([`resolve`], `connection_by_id`).
#[async_trait::async_trait]
impl studio_kit_ports::sources::SourceConnections for HubProjectSources {
    async fn resolve(&self, ctx: &SecurityContext, project: Uuid) -> Option<Vec<Resolved>> {
        let am = self.0.get::<dyn AccountManagementClient>().ok()?;
        resolve(am.as_ref(), ctx, project).await
    }

    async fn connection(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        id: Uuid,
    ) -> Option<studio_kit_ports::sources::SourceConnectionRef> {
        let am = self.0.get::<dyn AccountManagementClient>().ok()?;
        connection_by_id(am.as_ref(), ctx, project, id)
            .await
            .map(|(_, c)| studio_kit_ports::sources::SourceConnectionRef {
                provider: c.provider,
                secret_ref: c.secret_ref,
            })
    }
}

#[async_trait::async_trait]
impl studio_kit_ports::git::ProjectRemotes for HubProjectSources {
    async fn git_sources(&self, ctx: &SecurityContext, project: Uuid) -> Option<Vec<Source>> {
        let am = self.0.get::<dyn AccountManagementClient>().ok()?;
        git_sources(am.as_ref(), ctx, project).await
    }

    async fn pushed_sources(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        pushed_url: &str,
    ) -> Option<Vec<studio_kit_ports::git::PushedSource>> {
        let am = self.0.get::<dyn AccountManagementClient>().ok()?;
        let sources = read(am.as_ref(), ctx, project).await?;
        let mut out = Vec::new();
        for source in sources
            .into_iter()
            .filter(|s| same_repository(&s.clone_url, pushed_url))
        {
            let mut upstream = None;
            if let Some(id) = source.connection_id
                && let Some((at, c)) = connection_by_id(am.as_ref(), ctx, project, id).await
            {
                // The server's checkout is synced with this token: only the
                // organization's own (`connectors::sdk::ownership`).
                let holder = holder_of_row(&c, at);
                match check_owned(am.as_ref(), ctx, project, project, Some(holder)).await {
                    Ok(()) => {
                        upstream = Some(studio_kit_ports::git::SyncUpstream {
                            provider: c.provider,
                            base_url: c.base_url,
                            secret_ref: c.secret_ref,
                        });
                    }
                    Err(refused) => {
                        tracing::warn!(%project, holder = %refused.holder, "a pushed source's connection is not the organization's; not re-synced through it");
                    }
                }
            }
            out.push(studio_kit_ports::git::PushedSource {
                full_path: source.full_path,
                upstream,
            });
        }
        Some(out)
    }

    async fn organization_of(&self, ctx: &SecurityContext, tenant: Uuid) -> Option<Uuid> {
        let am = self.0.get::<dyn AccountManagementClient>().ok()?;
        crate::organizations::sdk::organization_of(am.as_ref(), ctx, tenant).await
    }

    async fn refresh_heads(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        full_path: &str,
        token: &str,
    ) -> anyhow::Result<Option<studio_kit_ports::git::HeadsRefreshed>> {
        let Ok(checkouts) = self.0.get::<dyn crate::project_checkout::ProjectCheckout>() else {
            return Ok(None);
        };
        let Some(checkout) = checkouts.checkout_of(ctx, project, full_path).await else {
            return Ok(None);
        };
        let (dir, token) = (checkout.dir, token.to_owned());
        let done = tokio::task::spawn_blocking(move || {
            crate::connectors::sdk::git_checkout::refresh_branch_heads(&dir, "oauth2", &token)
        })
        .await
        .map_err(|e| anyhow::anyhow!("the branches refresh did not finish: {e}"))??;
        Ok(Some(studio_kit_ports::git::HeadsRefreshed {
            updated: done.updated,
            dropped: done.dropped,
        }))
    }

    fn not_owned_text(&self, holder: Uuid) -> String {
        use crate::connectors::sdk::ownership::{CONNECTION_NOT_OWNED, NOT_OWNED_HINT, whose};
        format!(
            "{CONNECTION_NOT_OWNED}: this source's connection is held by {}, outside the project's organization. {NOT_OWNED_HINT}",
            whose(holder)
        )
    }
}

// A project's home repository and its files, as a gear that builds or reads
// the project's code needs them: the ports' (moved there for the delivery
// kit's crate, #1201), named here as before.
pub use studio_kit_ports::project::{ProjectRepository, RepositoryTarget};

/// The core's [`ProjectRepository`]: resolved per call from the hub, so the
/// gear that publishes it does not wait for the connectors' or the syncing
/// kit's.
pub struct HubProjectRepository(pub std::sync::Arc<toolkit::client_hub::ClientHub>);

impl HubProjectRepository {
    fn connectors(
        &self,
    ) -> anyhow::Result<std::sync::Arc<crate::connectors::sdk::ConnectorService>> {
        crate::connectors::sdk::Connectors::new(std::sync::Arc::clone(&self.0))
            .get()
            .ok_or_else(|| anyhow::anyhow!("connectors service unavailable"))
    }
}

/// What a read says when a project has no repository to read.
fn no_home_repository() -> anyhow::Error {
    anyhow::anyhow!("this project has no repository connected — add one on its Sources tab")
}

#[async_trait::async_trait]
impl ProjectRepository for HubProjectRepository {
    async fn repository(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<RepositoryTarget> {
        let project = Uuid::parse_str(project_id.trim())
            .map_err(|_| anyhow::anyhow!("`{project_id}` is not a project id"))?;
        let am = self
            .0
            .get::<dyn AccountManagementClient>()
            .map_err(|_| anyhow::anyhow!("account-management is not available here"))?;
        let sources = read(am.as_ref(), ctx, project).await.unwrap_or_default();
        let source = description_home(&sources)
            .cloned()
            .ok_or_else(no_home_repository)?;
        let connection_id = source.connection_id.ok_or_else(no_home_repository)?;
        let connectors = self.connectors()?;
        let tenant = connectors
            .locate(ctx, project, connection_id)
            .await
            .ok_or_else(no_home_repository)?;
        let target = RepositoryTarget {
            tenant,
            connection_id: Some(connection_id),
            repo: source.full_path,
            base_branch: source
                .branch
                .filter(|b| !b.trim().is_empty())
                .unwrap_or_else(|| "main".to_owned()),
        };
        // The same rule studio-product's writers hold: a connection the
        // project's organization does not own is not read through.
        crate::connectors::sdk::ownership::Ownership::ensure_owned(
            connectors.as_ref(),
            ctx,
            project,
            target.tenant,
            target.connection_id,
            "github",
        )
        .await?;
        Ok(target)
    }

    async fn read(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        let target = self.repository(ctx, project_id).await?;
        let project = Uuid::parse_str(project_id.trim())
            .map_err(|_| anyhow::anyhow!("`{project_id}` is not a project id"))?;
        let checkouts = self
            .0
            .get::<dyn crate::project_checkout::ProjectCheckout>()
            .map_err(|_| anyhow::anyhow!("the project checkouts are not kept on this server"))?;
        checkouts
            .checkout_of(ctx, project, &target.repo)
            .await
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "{} has not been synced to the server yet: Re-sync the project",
                    target.repo
                )
            })?
            .read_file(path)
            .await
    }
}

/// A project's configuration as the kits' port has it
/// (`studio_kit_ports::project::ProjectConfigs`, #1201): its owner and its
/// sources with their branches, read from account-management as the caller.
#[async_trait::async_trait]
impl studio_kit_ports::project::ProjectConfigs for HubProjectSources {
    async fn config(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Option<studio_kit_ports::project::ProjectConfig>, String> {
        let am = self.0.get::<dyn AccountManagementClient>().map_err(|_| {
            "the project's config could not be read: account-management is not running here"
                .to_owned()
        })?;
        let config = match am
            .get_metadata(ctx, project_id, GtsTypeId::new(PROJECT_CONFIG_TYPE))
            .await
        {
            Ok(entry) => entry.value,
            Err(toolkit_canonical_errors::CanonicalError::NotFound { .. }) => return Ok(None),
            Err(e) => return Err(format!("the project's config could not be read: {e}")),
        };
        Ok(Some(studio_kit_ports::project::ProjectConfig {
            owner_id: text(&config, "owner_id").map(str::to_owned),
            sources: parse(&config)
                .into_iter()
                .map(|s| studio_kit_ports::project::ConfiguredSource {
                    full_path: s.full_path,
                    branch: s.branch,
                })
                .collect(),
        }))
    }

    async fn source_connections(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Vec<studio_kit_ports::project::SourceConnection>, String> {
        let am = self.0.get::<dyn AccountManagementClient>().map_err(|_| {
            "the project's config could not be read: account-management is not running here"
                .to_owned()
        })?;
        let config = match am
            .get_metadata(ctx, project_id, GtsTypeId::new(PROJECT_CONFIG_TYPE))
            .await
        {
            Ok(entry) => entry.value,
            Err(toolkit_canonical_errors::CanonicalError::NotFound { .. }) => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(format!("the project's config could not be read: {e}")),
        };
        Ok(parse(&config)
            .into_iter()
            .map(|s| studio_kit_ports::project::SourceConnection {
                full_path: s.full_path,
                connection_id: s.connection_id,
                branch: s.branch,
            })
            .collect())
    }
}

/// A source's history as the kits' port has it
/// (`studio_kit_ports::project::SourceHistory`, #1201): from this server's
/// checkout of it (`crate::project_checkout`), never the provider.
#[async_trait::async_trait]
impl studio_kit_ports::project::SourceHistory for HubProjectSources {
    async fn authors(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        full_path: &str,
        max_commits: usize,
    ) -> Result<Vec<(String, u64)>, String> {
        let checkouts = self
            .0
            .get::<dyn crate::project_checkout::ProjectCheckout>()
            .map_err(|_| "the project checkouts are not kept on this server".to_owned())?;
        let checkout = checkouts
            .checkout_of(ctx, project_id, full_path)
            .await
            .ok_or_else(|| {
                format!("{full_path} has not been synced to the server yet: Re-sync the project")
            })?;
        checkout
            .authors(max_commits)
            .await
            .map_err(|e| format!("{e:#}"))
    }
}

/// The core's [`studio_kit_ports::project::SourceCheckouts`]: the project's
/// config read as the caller ([`read_checked`]), and the checkout of each
/// source through the checkout port the syncing kit fills, resolved per call.
pub struct HubSourceCheckouts(pub std::sync::Arc<toolkit::client_hub::ClientHub>);

fn source_entry(s: &ProjectSource) -> studio_kit_ports::project::ProjectSourceEntry {
    studio_kit_ports::project::ProjectSourceEntry {
        connection_id: s.connection_id,
        full_path: s.full_path.clone(),
        clone_url: s.clone_url.clone(),
        branch: s.branch.clone(),
        publish_here: s.publish_here,
    }
}

fn checkout_dir_of(
    c: crate::project_checkout::SourceCheckout,
) -> studio_kit_ports::project::CheckoutDir {
    studio_kit_ports::project::CheckoutDir {
        full_path: c.full_path,
        dir: c.dir,
        commit: c.commit,
        shallow: c.shallow,
    }
}

#[async_trait::async_trait]
impl studio_kit_ports::project::SourceCheckouts for HubSourceCheckouts {
    async fn sources(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Option<Vec<studio_kit_ports::project::ProjectSourceEntry>>, String> {
        let am = self
            .0
            .get::<dyn AccountManagementClient>()
            .map_err(|_| "account-management is not available here".to_owned())?;
        Ok(read_checked(am.as_ref(), ctx, project_id)
            .await?
            .map(|sources| sources.iter().map(source_entry).collect()))
    }

    async fn checkouts(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Vec<(
        studio_kit_ports::project::ProjectSourceEntry,
        Option<studio_kit_ports::project::CheckoutDir>,
    )> {
        let Ok(port) = self.0.get::<dyn crate::project_checkout::ProjectCheckout>() else {
            return Vec::new();
        };
        port.project_checkouts(ctx, project_id)
            .await
            .into_iter()
            .map(|(s, c)| (source_entry(&s), c.map(checkout_dir_of)))
            .collect()
    }

    async fn checkout_of(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        full_path: &str,
    ) -> Option<studio_kit_ports::project::CheckoutDir> {
        let port = self
            .0
            .get::<dyn crate::project_checkout::ProjectCheckout>()
            .ok()?;
        port.checkout_of(ctx, project_id, full_path)
            .await
            .map(checkout_dir_of)
    }
}

#[cfg(test)]
#[path = "project_sources_tests.rs"]
mod tests;
