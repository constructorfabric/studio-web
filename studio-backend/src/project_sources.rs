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
use credstore_sdk::{CredStoreClientV1, SecretRef};
use gts::GtsTypeId;
use serde_json::Value;
use studio_kit_ports::project::{SnapshotAt, SourceSnapshot};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::connectors::sdk::{check_owned, connection_by_id, git_checkout, holder_of_row};

/// One Git source of a project, as a session or a desktop clones it, and why
/// it goes upstream without a token: the kits' port's
/// (`studio_kit_ports::git`), re-exported where they were.
pub use studio_kit_ports::git::{NoToken, RemoteSource as Source};

/// The record's shape and its reading, which a kit's crate names too: the
/// sources port's (`studio_kit_ports::sources`), moved there when the sync
/// moved into the Project Git kit's crate (#1201), re-exported where they were.
pub use studio_kit_ports::sources::{
    PERSONAL_SCOPE, PROJECT_CONFIG_TYPE, ProjectSource, Resolved, ShareMode, parse, read,
    read_checked, same_repository,
};
#[cfg(test)]
pub use studio_kit_ports::sources::{checkout_dir, repository_key};

fn text<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// What a project's sources are for and the config edits that move it (the
/// `gears_here` and `publish_here` flags): the kits' port's
/// (`studio_kit_ports::source_roles`), which a kit's crate writes a project's
/// config with, re-exported where they were.
pub use studio_kit_ports::source_roles::description_home;
#[cfg(test)]
pub use studio_kit_ports::source_roles::{
    fold_gear_repo, gears_source, mark_only, publish_source, set_gears_here,
};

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

    async fn snapshot(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        source: &str,
        at: SnapshotAt<'_>,
    ) -> anyhow::Result<Option<std::sync::Arc<dyn SourceSnapshot>>> {
        let Some(checkout) = self.synced_checkout(ctx, project_id, source).await else {
            return Ok(None);
        };
        let rev = match at {
            SnapshotAt::Synced => git_checkout::SYNCED_REF.to_owned(),
            SnapshotAt::Branch(branch) => {
                if let Err(error) = self
                    .fetch_heads(ctx, project_id, source, &checkout.dir)
                    .await
                {
                    tracing::warn!(
                        %project_id, source, error = %format!("{error:#}"),
                        "project source: its branches could not be fetched; read as last fetched"
                    );
                }
                format!("refs/remotes/origin/{branch}")
            }
        };
        let opened = tokio::task::spawn_blocking(move || {
            git_checkout::GitSnapshot::open(&checkout.dir, &rev)
        });
        let opened = opened
            .await
            .map_err(|e| anyhow::anyhow!("the commit read did not finish: {e}"))??;
        Ok(opened.map(|s| std::sync::Arc::new(s) as _))
    }
}

/// How long a reader of a branch waits for the source's host.
const FETCH_HEADS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

impl HubProjectSources {
    /// Brings the branches of source `source`'s checkout up to its host's,
    /// with the token of the source's connection where the project's sessions
    /// are lent it ([`to_git_source`]). A gear's own identity in the project
    /// does not see the organization that holds the connection and is lent
    /// none: a background run reads what the request that started it fetched.
    async fn fetch_heads(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        source: &str,
        checkout: &std::path::Path,
    ) -> anyhow::Result<()> {
        use studio_kit_ports::git::ProjectRemotes as _;
        let remotes = self.git_sources(ctx, project).await.unwrap_or_default();
        let remote = remotes.into_iter().find(|s| s.name == source);
        let remote = remote.ok_or_else(|| anyhow::anyhow!("no such source"))?;
        let token = match (&remote.token_ref, remote.no_token) {
            // The organization's token, read in that organization: a caller
            // at home elsewhere reaches the project, not that credstore.
            (Some(token), _) => {
                match studio_kit_ports::reach::reach_organization_of(&self.0, ctx, project).await {
                    Ok(reached) => self.secret(reached.acting(), token).await?,
                    Err(_) => self.secret(ctx, token).await?,
                }
            }
            // A public repository, cloned without a credential.
            (None, None | Some(NoToken::NoConnection)) => String::new(),
            (None, Some(why)) => anyhow::bail!("its connection lends no token: {why:?}"),
        };
        let dir = checkout.to_path_buf();
        let fetch = tokio::task::spawn_blocking(move || {
            git_checkout::refresh_branch_heads(&dir, "oauth2", &token)
        });
        // The blocking git goes on and ends by itself (`http.lowSpeedTime`).
        tokio::time::timeout(FETCH_HEADS_TIMEOUT, fetch)
            .await
            .map_err(|_| anyhow::anyhow!("the host did not answer in time"))???;
        Ok(())
    }

    async fn secret(&self, ctx: &SecurityContext, name: &str) -> anyhow::Result<String> {
        let store = self
            .0
            .get::<dyn CredStoreClientV1>()
            .map_err(|_| anyhow::anyhow!("no credstore here"))?;
        let key = SecretRef::new(name).map_err(|e| anyhow::anyhow!("bad token reference: {e}"))?;
        let secret = store
            .get(ctx, &key)
            .await
            .map_err(|e| anyhow::anyhow!("credstore: {e}"))?
            .ok_or_else(|| anyhow::anyhow!("the connection's token is not readable"))?;
        String::from_utf8(secret.value.as_bytes().to_vec())
            .map_err(|_| anyhow::anyhow!("the connection's token is not UTF-8"))
    }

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
