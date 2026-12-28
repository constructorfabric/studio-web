//! The graph-store contract for artifact ingest.
//!
//! Artifacts are normalized into typed GTS nodes and handed to a
//! [`GraphStore`]. The real store is the graph-storage gear (see
//! `graph_backend::GraphStorageBackend`); [`InMemoryGraphStore`] is the
//! fallback when that gear is not linked (the `graph` Cargo feature is off) or
//! its client is not available.
//!
//! Every operation carries the caller's [`SecurityContext`] because the real
//! store is tenant-scoped; the in-memory fallback ignores it.
//!
//! Vectors are the store's business, not the producer's: the graph-storage
//! gear computes a node's embedding itself from the payload paths its type
//! declares, with the one provider the deployment runs, so the same model
//! embeds both the stored text and the query. This contract therefore carries
//! text only.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;

use super::activity::FeedKey;
use super::gts;
use super::port::IngestedFile;

/// A GTS node to persist: its type id (`gts.cf.studio.artifact.*`), a
/// deterministic instance id (uuid5 of a stable key — idempotent across
/// syncs), and the payload.
#[derive(Debug, Clone)]
pub struct GtsNode {
    pub type_id: &'static str,
    pub instance_id: String,
    pub value: Value,
}

/// A GTS edge to persist: its type id (`gts.cf.studio.rel.*`) and the instance
/// ids of its endpoints (the same ids nodes are keyed on). Idempotent by
/// `(type, from, to)`, so re-syncing the same relation upserts.
#[derive(Debug, Clone)]
pub struct GtsEdge {
    pub type_id: &'static str,
    pub from: String,
    pub to: String,
}

/// A relation read back for the UI: endpoints resolved to node instance ids, so
/// the portal can match them against the nodes it already holds.
#[derive(Debug, Clone)]
pub struct GtsEdgeView {
    pub type_id: String,
    pub from: String,
    pub to: String,
}

/// What a table of projects folds its rows from ([`GraphStore::row_inputs_in`]),
/// keyed by project.
#[derive(Debug, Default)]
pub struct RowInputs {
    pub findings: HashMap<String, Vec<GtsNode>>,
    pub comments: HashMap<String, Vec<GtsNode>>,
    pub pulls: HashMap<String, Vec<GtsNode>>,
    pub repos: HashMap<String, Vec<GtsNode>>,
    /// The projects that have any pull request at all, when `pulls` holds
    /// only the ones the fold uses; `None` when it holds every one.
    pub pulls_known: Option<HashSet<String>>,
}

/// [`GraphStore::row_inputs_in`] by reading every finding, comment, pull
/// request and repository of the projects, side by side.
pub async fn whole_row_inputs<S: GraphStore + ?Sized>(
    store: &S,
    ctx: &SecurityContext,
    projects: &[String],
) -> anyhow::Result<RowInputs> {
    let (findings, comments, pulls, repos) = tokio::try_join!(
        store.list_in_projects(ctx, Some("spec_finding"), projects),
        store.list_in_projects(ctx, Some("comment"), projects),
        store.list_in_projects(ctx, Some("pull_request"), projects),
        store.list_in_projects(ctx, Some("repo"), projects),
    )?;
    Ok(RowInputs {
        findings,
        comments,
        pulls,
        repos,
        pulls_known: None,
    })
}

/// The graph store contract. Batched, idempotent by instance id, and readable
/// back so the UI can list what was ingested.
#[async_trait]
pub trait GraphStore: Send + Sync {
    async fn upsert_nodes(&self, ctx: &SecurityContext, nodes: &[GtsNode]) -> anyhow::Result<()>;

    /// Upsert relations between already-upserted nodes. Endpoints are addressed
    /// by node instance id; a batch with a dangling endpoint is the caller's
    /// bug, so implementations may drop or reject such an edge.
    async fn upsert_edges(&self, ctx: &SecurityContext, edges: &[GtsEdge]) -> anyhow::Result<()>;

    /// Forget nodes their source no longer has, with the relations that touch
    /// them, and return how many this call removed.
    ///
    /// Idempotent: a node that is absent or already removed is not an error
    /// and is not counted. A node forgotten here must stay writable under the
    /// same instance id, because every id is deterministic — a file that leaves
    /// a repository and comes back, or a checkout switched to another branch
    /// and back, needs the key it had. The next upsert of the key brings the
    /// node back.
    async fn delete_nodes(&self, ctx: &SecurityContext, nodes: &[GtsNode])
    -> anyhow::Result<usize>;

    /// Rank nodes by relevance to a query. The real store runs hybrid
    /// retrieval — lexical and vector arms fused — embedding the query with
    /// the same provider that embedded the nodes. Defaulted to empty for a
    /// store with no search.
    ///
    /// A file comes back as a file however it was found — a hit on its
    /// content node is folded into it ([`fold_content_hits`]) — so a caller
    /// never sees a `file_content` node here.
    async fn search(
        &self,
        _ctx: &SecurityContext,
        _text: &str,
        _limit: u32,
    ) -> anyhow::Result<Vec<GtsNode>> {
        Ok(Vec::new())
    }

    /// Stored nodes for the listing: the four first-class artifacts by default,
    /// or one type when `type_filter` names it (full GTS id, or the bare leaf).
    ///
    /// SHARED, NOT OWNED. The real store cannot narrow this read — `scope`,
    /// `repo` and the `updated_at` order all live in the node payload, which
    /// graph-storage's projection cannot filter or order on — so one call
    /// returns the whole typed node set and the caller narrows it. On
    /// studio-dev that is 28,717 nodes; handing every caller its own copy
    /// would replace a slow read with a large memcpy, and the cache behind
    /// this would be paying for itself only once. Callers that need owned
    /// values clone the ones they keep, which is a page rather than the set.
    async fn list(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Arc<Vec<GtsNode>>>;

    /// The relations the UI draws — authored_by / modifies / artifact_of /
    /// contains — as endpoint instance-id pairs.
    async fn list_relations(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<GtsEdgeView>>;

    /// [`GraphStore::list_relations`] when the caller already holds the
    /// nodes they start from: `nodes` holds every node of the listable types
    /// ([`gts::LISTABLE_NODE_TYPES`]), and maybe others. The move into the
    /// domain model has just read all of them type by type; the real store
    /// would otherwise walk the whole projection once more to find them
    /// again (`projection walked nodes=32879 pages=203`, about 43 s, at
    /// every attempt; studio-web#1077). Defaulted to
    /// [`GraphStore::list_relations`].
    async fn list_relations_from(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
    ) -> anyhow::Result<Vec<GtsEdgeView>> {
        let _ = nodes;
        self.list_relations(ctx).await
    }

    /// [`GraphStore::list_relations`] narrowed to the relations whose both
    /// ends are among `ids` (node instance ids): what a scoped graph reads.
    /// The domain model reads them from those nodes' edges, by index, rather
    /// than every relation of the organization. Defaulted to the whole set
    /// narrowed here.
    async fn list_relations_among(
        &self,
        ctx: &SecurityContext,
        ids: &HashSet<String>,
    ) -> anyhow::Result<Vec<GtsEdgeView>> {
        Ok(self
            .list_relations(ctx)
            .await?
            .into_iter()
            .filter(|e| ids.contains(&e.from) && ids.contains(&e.to))
            .collect())
    }

    /// The payload this store keeps for a node — what a later read returns.
    ///
    /// The graph does not keep what it is given: file content becomes a
    /// bounded excerpt, and an oversized payload loses fields. Whoever mirrors
    /// the store (the artifact index) has to mirror THAT, or a page served
    /// from the mirror would differ from the same page served from the graph.
    fn stored_payload(&self, value: &Value) -> Value {
        value.clone()
    }

    /// The nodes of [`GraphStore::list`] whose payload names `scope` as its
    /// workspace or its project.
    ///
    /// Defaulted to the whole projection narrowed here, which is what every
    /// caller did before there was an index to ask. The index overrides it.
    async fn list_in_scope(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        scope: &str,
    ) -> anyhow::Result<Vec<GtsNode>> {
        Ok(self
            .list(ctx, type_filter)
            .await?
            .iter()
            .filter(|n| super::rest::node_in_scope(&n.value, Some(scope)))
            .cloned()
            .collect())
    }

    /// How many of those there are, without handing them over.
    async fn count_in_scope(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        scope: &str,
    ) -> anyhow::Result<u64> {
        let n = self
            .list(ctx, type_filter)
            .await?
            .iter()
            .filter(|n| super::rest::node_in_scope(&n.value, Some(scope)))
            .count();
        Ok(u64::try_from(n).unwrap_or(u64::MAX))
    }

    /// The nodes of one type whose payload `repo` names `repo`: what a sync
    /// reads back of the repository it walks (the files it may forget).
    ///
    /// Defaulted to the type's whole projection narrowed here, which is what
    /// the sync did. The domain model overrides it with a query narrowed by
    /// the declared `repo` field, so a sync reads one repository's files
    /// rather than every file of the organization.
    async fn list_of_repo(
        &self,
        ctx: &SecurityContext,
        type_id: &str,
        repo: &str,
    ) -> anyhow::Result<Vec<GtsNode>> {
        Ok(self
            .list(ctx, Some(type_id))
            .await?
            .iter()
            .filter(|n| node_of_repo(n, repo))
            .cloned()
            .collect())
    }

    /// How many of those there are, without handing them over.
    async fn count_of_repo(
        &self,
        ctx: &SecurityContext,
        type_id: &str,
        repo: &str,
    ) -> anyhow::Result<u64> {
        let n = self
            .list(ctx, Some(type_id))
            .await?
            .iter()
            .filter(|n| node_of_repo(n, repo))
            .count();
        Ok(u64::try_from(n).unwrap_or(u64::MAX))
    }

    /// [`GraphStore::list_in_scope`] for several projects at once, keyed by
    /// project: what a table of projects reads, so it asks once per type
    /// rather than once per type and project. A node naming two of them is
    /// listed under both, as two separate reads would list it.
    ///
    /// Defaulted to one read per project. The domain model overrides it
    /// with one query per type, narrowed by the indexed `scope` column, which
    /// holds an artifact's project (else its workspace) — so these must be
    /// projects, not workspaces: a workspace's artifacts sit under its
    /// projects there.
    async fn list_in_projects(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        projects: &[String],
    ) -> anyhow::Result<std::collections::HashMap<String, Vec<GtsNode>>> {
        let mut out = std::collections::HashMap::new();
        for p in projects {
            let nodes = self.list_in_scope(ctx, type_filter, p).await?;
            out.insert(p.clone(), nodes);
        }
        Ok(out)
    }

    /// [`GraphStore::count_in_scope`] for several projects at once, keyed by
    /// project; every project asked for has an entry. Same rules as
    /// [`GraphStore::list_in_projects`].
    async fn count_in_projects(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        projects: &[String],
    ) -> anyhow::Result<std::collections::HashMap<String, u64>> {
        let mut out = std::collections::HashMap::new();
        for p in projects {
            let n = self.count_in_scope(ctx, type_filter, p).await?;
            out.insert(p.clone(), n);
        }
        Ok(out)
    }

    /// The pull requests of `scope` that may be open (`state: "open"`): what
    /// a person's Inbox lists, per workspace. Defaulted to every pull
    /// request of the scope; the domain model reads only the open ones
    /// (studio-web#1077). The caller still decides which are open.
    async fn open_pulls_in_scope(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<GtsNode>> {
        self.list_in_scope(ctx, Some("pull_request"), scope).await
    }

    /// The pull requests of several projects that may be open
    /// (`state: "open"`), keyed as [`GraphStore::list_in_projects`] keys
    /// them: what the Overview's Delivery block lists. Defaulted to every
    /// pull request of the projects; the domain model reads only the open
    /// ones, where the whole read was every pull request the organization
    /// ever had (studio-web#1077). The caller still decides which are open.
    async fn open_pulls_in_projects(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
    ) -> anyhow::Result<HashMap<String, Vec<GtsNode>>> {
        self.list_in_projects(ctx, Some("pull_request"), projects)
            .await
    }

    /// What the rows of a table of projects are folded from
    /// (`activity::project_signals`), for several projects at once and keyed
    /// as [`GraphStore::list_in_projects`] keys them.
    ///
    /// The fold uses some of a project's artifacts only: the findings that
    /// place something or fail, the newest finding and comment, the pull
    /// requests open now or moved since `since` (a `YYYY-MM-DD` at or before
    /// the window's first day), and the repositories. Defaulted to every one
    /// of them, four whole reads ([`whole_row_inputs`]); the domain model
    /// reads only what the fold uses (studio-web#1077).
    async fn row_inputs_in(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
        since: &str,
    ) -> anyhow::Result<RowInputs> {
        let _ = since;
        whole_row_inputs(self, ctx, projects).await
    }

    /// The scope's files, as the documents gear lists them.
    async fn files_in_scope(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<IngestedFile>> {
        Ok(self
            .list(ctx, Some(super::gts::FILE_TYPE))
            .await?
            .iter()
            .filter(|n| super::rest::node_in_scope(&n.value, Some(scope)))
            .filter_map(ingested_file)
            .collect())
    }

    /// The repository each of `node_ids` came from, for those that are files
    /// of `scope` ([`GraphStore::files_in_scope`]) with a repository.
    ///
    /// Defaulted to the scope's whole file listing narrowed here, which is
    /// the reference. The index overrides it with a query narrowed by id, so
    /// counting a project's specs per repository reads only their rows.
    async fn repos_of_files(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        node_ids: &[String],
    ) -> anyhow::Result<HashMap<String, String>> {
        repos_of_listed_files(self, ctx, scope, node_ids).await
    }

    /// A window of movement per repository of `scope`, by
    /// [`super::activity::repo_activity`]'s rules, measured at `now` (epoch
    /// ms) over `days` days.
    ///
    /// Defaulted to every pull request and commit of the scope, read side by
    /// side and folded here: the reference. The index overrides it with
    /// queries that read a few columns, and of the commits only the window's.
    async fn repo_activity(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        now: i64,
        days: usize,
    ) -> anyhow::Result<std::collections::BTreeMap<String, super::activity::RepoActivity>> {
        activity_of_listing(self, ctx, scope, now, days).await
    }

    /// One page of the listing, narrowed, ordered and sliced.
    ///
    /// Defaulted to the whole projection narrowed in process
    /// ([`page_of_nodes`]) — what `/nodes` has always done. The index
    /// overrides it with a query.
    async fn page(
        &self,
        ctx: &SecurityContext,
        query: &NodePageQuery<'_>,
    ) -> anyhow::Result<NodePage> {
        let nodes = self.list(ctx, query.type_filter).await?;
        Ok(page_of_nodes(&nodes, query))
    }

    /// One page of a project's activity feed (`GET /activity`): the first
    /// `limit` of its findings and comments after `after`, in the feed's
    /// order ([`FeedKey`]).
    ///
    /// Defaulted to every finding and comment of the scope, cut here
    /// ([`whole_feed_page`]): the reference. The domain model reads the
    /// page instead, `limit + 1` of each kind (studio-web#1077).
    async fn feed_page(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        after: Option<&FeedKey>,
        limit: usize,
    ) -> anyhow::Result<FeedPage> {
        whole_feed_page(self, ctx, scope, after, limit).await
    }

    /// The pull requests, issues and repositories the `comments` of a feed
    /// page are on, by their repository and number.
    ///
    /// Defaulted to every pull request, issue and repository of the scope
    /// ([`whole_feed_targets`]); the domain model reads only those the
    /// comments name.
    async fn feed_targets(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        comments: &[GtsNode],
    ) -> anyhow::Result<FeedTargets> {
        let _ = comments;
        Ok(whole_feed_targets(self, ctx, scope).await)
    }
}

/// One page of a project's activity feed, as the store read it.
#[derive(Debug, Default)]
pub struct FeedPage {
    /// The page's events: its findings and its comments, at most the limit
    /// between them.
    pub findings: Vec<GtsNode>,
    pub comments: Vec<GtsNode>,
    /// The page's last event, when more follow it: where the next page
    /// starts. `None` on the last page.
    pub next: Option<FeedKey>,
    /// How many events there are from this page's first on, this page's
    /// among them: the whole feed for a first page.
    pub total: u64,
}

/// What the comments of a feed page are on.
#[derive(Debug, Default)]
pub struct FeedTargets {
    pub pulls: Vec<GtsNode>,
    pub issues: Vec<GtsNode>,
    pub repos: Vec<GtsNode>,
}

/// Cut a page out of `findings` and `comments`: the first `limit` of those
/// after `after`, in the feed's order. Each may hold more than the page
/// (the whole scope, or `limit + 1` read past `after`), never fewer of the
/// page's events than it has. `total` is handed through.
pub fn cut_feed(
    findings: Vec<GtsNode>,
    comments: Vec<GtsNode>,
    after: Option<&FeedKey>,
    limit: usize,
    total: u64,
) -> FeedPage {
    let mut keyed: Vec<(FeedKey, bool, GtsNode)> = findings
        .into_iter()
        .map(|n| (FeedKey::of_finding(&n.instance_id, &n.value), true, n))
        .chain(
            comments
                .into_iter()
                .map(|n| (FeedKey::of_comment(&n.instance_id, &n.value), false, n)),
        )
        .filter(|(key, _, _)| after.is_none_or(|after| key > after))
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    let more = keyed.len() > limit;
    keyed.truncate(limit);
    let next = if more {
        keyed.last().map(|(key, _, _)| key.clone())
    } else {
        None
    };
    let mut page = FeedPage {
        next,
        total,
        ..FeedPage::default()
    };
    for (_, finding, node) in keyed {
        if finding {
            page.findings.push(node);
        } else {
            page.comments.push(node);
        }
    }
    page
}

/// [`GraphStore::feed_page`] from every finding and comment of the scope:
/// the reference, and what a store without a narrower read answers.
pub async fn whole_feed_page<S: GraphStore + ?Sized>(
    store: &S,
    ctx: &SecurityContext,
    scope: &str,
    after: Option<&FeedKey>,
    limit: usize,
) -> anyhow::Result<FeedPage> {
    let (findings, comments) = tokio::try_join!(
        store.list_in_scope(ctx, Some("spec_finding"), scope),
        store.list_in_scope(ctx, Some("comment"), scope),
    )?;
    let total = findings
        .iter()
        .map(|n| FeedKey::of_finding(&n.instance_id, &n.value))
        .chain(
            comments
                .iter()
                .map(|n| FeedKey::of_comment(&n.instance_id, &n.value)),
        )
        .filter(|key| after.is_none_or(|after| key > after))
        .count();
    let total = u64::try_from(total).unwrap_or(u64::MAX);
    Ok(cut_feed(findings, comments, after, limit, total))
}

/// [`GraphStore::feed_targets`] from every pull request, issue and
/// repository of the scope. Each is best-effort, as the feed always took
/// them: one that cannot be read leaves comments reading by number.
pub async fn whole_feed_targets<S: GraphStore + ?Sized>(
    store: &S,
    ctx: &SecurityContext,
    scope: &str,
) -> FeedTargets {
    let (pulls, issues, repos) = tokio::join!(
        store.list_in_scope(ctx, Some("pull_request"), scope),
        store.list_in_scope(ctx, Some("issue"), scope),
        store.list_in_scope(ctx, Some("repo"), scope),
    );
    FeedTargets {
        pulls: pulls.unwrap_or_default(),
        issues: issues.unwrap_or_default(),
        repos: repos.unwrap_or_default(),
    }
}

/// Whether a node's payload names `repo` as the repository it came from.
pub(crate) fn node_of_repo(node: &GtsNode, repo: &str) -> bool {
    node.value.get("repo").and_then(Value::as_str) == Some(repo)
}

/// [`GraphStore::repos_of_files`] from the scope's whole file listing: the
/// reference, and what a store without a narrower read answers.
pub(crate) async fn repos_of_listed_files<S: GraphStore + ?Sized>(
    store: &S,
    ctx: &SecurityContext,
    scope: &str,
    node_ids: &[String],
) -> anyhow::Result<HashMap<String, String>> {
    let wanted: HashSet<&str> = node_ids.iter().map(String::as_str).collect();
    Ok(store
        .files_in_scope(ctx, scope)
        .await?
        .into_iter()
        .filter(|f| !f.repo.is_empty() && wanted.contains(f.node_id.as_str()))
        .map(|f| (f.node_id, f.repo))
        .collect())
}

/// [`GraphStore::repo_activity`] from every pull request and commit of the
/// scope, read side by side: the reference.
pub(crate) async fn activity_of_listing<S: GraphStore + ?Sized>(
    store: &S,
    ctx: &SecurityContext,
    scope: &str,
    now: i64,
    days: usize,
) -> anyhow::Result<std::collections::BTreeMap<String, super::activity::RepoActivity>> {
    let (pulls, commits) = tokio::join!(
        store.list_in_scope(ctx, Some("pull_request"), scope),
        store.list_in_scope(ctx, Some("commit"), scope)
    );
    let values = |nodes: Vec<GtsNode>| nodes.into_iter().map(|n| n.value).collect::<Vec<_>>();
    Ok(super::activity::repo_activity(
        &values(pulls?),
        &values(commits?),
        now,
        days,
    ))
}

/// What `/nodes` asks for.
#[derive(Debug, Clone)]
pub struct NodePageQuery<'a> {
    /// As [`GraphStore::list`]'s `type_filter`.
    pub type_filter: Option<&'a str>,
    /// Keep nodes whose payload names this as its workspace or its project.
    /// `None` is every node.
    pub scope: Option<&'a str>,
    /// Keep nodes whose payload `repo` equals this.
    pub repo: Option<&'a str>,
    /// Keep nodes whose payload `subject` equals this — a `spec_finding`'s
    /// document, so one document's verdicts are a page of their own rather
    /// than a filter over every finding in the project.
    pub subject: Option<&'a str>,
    /// Already lower-cased. Matched against title, author, path, full path
    /// and the number, as the listing always has.
    pub needle: Option<&'a str>,
    /// Newest `updated_at` first, ties by instance id; else by instance id.
    pub by_updated: bool,
    pub start: PageStart<'a>,
    pub limit: usize,
}

/// Where a page starts.
#[derive(Debug, Clone, Copy)]
pub enum PageStart<'a> {
    Offset(usize),
    /// Just after this instance id, in the page's order. An id the filtered
    /// set does not contain starts at the beginning, as it always has.
    After(&'a str),
}

/// One page and how many nodes the filter matches across every page.
#[derive(Debug, Clone)]
pub struct NodePage {
    pub nodes: Vec<GtsNode>,
    pub total: u64,
    /// The position of the first node of `nodes` in the filtered set.
    pub start: u64,
}

/// Narrow, order and slice a projection in process — the listing's rules,
/// written once, and the reference the index is tested against.
pub fn page_of_nodes(nodes: &[GtsNode], q: &NodePageQuery<'_>) -> NodePage {
    // `nodes` may be the store's shared projection. Narrow by reference and
    // clone only the page: the filters typically keep a page out of tens of
    // thousands.
    let mut kept: Vec<&GtsNode> = nodes
        .iter()
        .filter(|n| super::rest::node_in_scope(&n.value, q.scope))
        // Repo nodes carry no `repo` field, so they drop out when a repo
        // filter is set — which is the intent (you're listing its contents).
        .filter(|n| match q.repo {
            Some(r) => n.value.get("repo").and_then(Value::as_str) == Some(r),
            None => true,
        })
        .filter(|n| match q.subject {
            Some(s) => n.value.get("subject").and_then(Value::as_str) == Some(s),
            None => true,
        })
        .filter(|n| match q.needle {
            None => true,
            Some(needle) => {
                let v = &n.value;
                let hay = [
                    v.get("title").and_then(Value::as_str).unwrap_or(""),
                    v.get("author").and_then(Value::as_str).unwrap_or(""),
                    v.get("path").and_then(Value::as_str).unwrap_or(""),
                    v.get("full_path").and_then(Value::as_str).unwrap_or(""),
                ]
                .join(" ")
                .to_lowercase();
                let num = v
                    .get("number")
                    .and_then(Value::as_i64)
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                hay.contains(needle) || num.contains(needle)
            }
        })
        .collect();
    // Newest `updated_at` first when asked, else a stable order by instance id
    // (the graph returns storage pages in any order). ISO-8601 timestamps sort
    // lexically, so a string compare is chronological.
    if q.by_updated {
        fn updated(n: &GtsNode) -> &str {
            n.value
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
        }
        kept.sort_by(|a, b| {
            updated(b)
                .cmp(updated(a))
                .then_with(|| a.instance_id.cmp(&b.instance_id))
        });
    } else {
        kept.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
    }
    let start = match q.start {
        PageStart::Offset(offset) => offset.min(kept.len()),
        PageStart::After(cursor) => kept
            .iter()
            .position(|n| n.instance_id == cursor)
            .map_or(0, |i| i + 1),
    };
    let end = start.saturating_add(q.limit).min(kept.len());
    NodePage {
        nodes: kept[start..end].iter().map(|n| (*n).clone()).collect(),
        total: u64::try_from(kept.len()).unwrap_or(u64::MAX),
        start: u64::try_from(start).unwrap_or(u64::MAX),
    }
}

/// A file node as the documents gear wants it, or `None` for a directory or a
/// node with no path — neither is anything a spec screen can show.
pub fn ingested_file(node: &GtsNode) -> Option<IngestedFile> {
    let obj = node.value.as_object()?;
    if obj.get("is_dir").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let path = obj.get("path").and_then(Value::as_str).unwrap_or_default();
    if path.is_empty() {
        return None;
    }
    Some(IngestedFile {
        node_id: node.instance_id.clone(),
        path: path.to_owned(),
        repo: obj
            .get("repo")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

/// The file ids that `hits` reach only through a content node.
///
/// What a store has to read before [`fold_content_hits`] can answer: a file
/// that is itself among the hits is already in hand.
pub(crate) fn files_behind_content(hits: &[GtsNode]) -> Vec<String> {
    let present: HashSet<&str> = hits.iter().map(|h| h.instance_id.as_str()).collect();
    let mut wanted: Vec<String> = Vec::new();
    for hit in hits.iter().filter(|h| h.type_id == gts::FILE_CONTENT_TYPE) {
        if let Some(file) = hit.value.get("file").and_then(Value::as_str)
            && !present.contains(file)
            && !wanted.iter().any(|w| w == file)
        {
            wanted.push(file.to_owned());
        }
    }
    wanted
}

/// Search hits as the artifacts a caller asked about, in rank order.
///
/// A file's text is its own node, so a query that matches a file's words hits
/// the content node and a query that matches its name hits the file — and one
/// that matches both hits both. Neither is what a caller searching the graph
/// means by a result: the content becomes its file, carrying the excerpt that
/// matched as `text_excerpt` (the field the file node used to hold), and a
/// file reached twice is kept once, at the better of its two ranks.
///
/// `files` holds the files reached only through content (see
/// [`files_behind_content`]). A content hit whose file is not there — retired,
/// or never written — is dropped rather than shown as a node nobody can open.
pub(crate) fn fold_content_hits(
    hits: Vec<GtsNode>,
    files: &HashMap<String, GtsNode>,
    limit: usize,
) -> Vec<GtsNode> {
    fn attach(file: &mut GtsNode, excerpt: Option<&Value>) {
        if let (Some(excerpt), Some(obj)) = (excerpt, file.value.as_object_mut()) {
            obj.entry("text_excerpt").or_insert_with(|| excerpt.clone());
        }
    }

    // A file that ranks below its own content is still the one the content
    // stands for, so the content takes its place from here.
    let ranked_files: HashMap<String, GtsNode> = hits
        .iter()
        .filter(|h| h.type_id == gts::FILE_TYPE)
        .map(|h| (h.instance_id.clone(), h.clone()))
        .collect();
    let mut out: Vec<GtsNode> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for hit in hits {
        if hit.type_id != gts::FILE_CONTENT_TYPE {
            if !at.contains_key(&hit.instance_id) {
                at.insert(hit.instance_id.clone(), out.len());
                out.push(hit);
            }
            continue;
        }
        let Some(file_id) = hit.value.get("file").and_then(Value::as_str) else {
            continue;
        };
        let excerpt = hit.value.get("text_excerpt");
        if let Some(&i) = at.get(file_id) {
            attach(&mut out[i], excerpt);
            continue;
        }
        let Some(file) = files.get(file_id).or_else(|| ranked_files.get(file_id)) else {
            continue;
        };
        let mut file = file.clone();
        attach(&mut file, excerpt);
        at.insert(file.instance_id.clone(), out.len());
        out.push(file);
    }
    out.truncate(limit);
    out
}

/// In-memory store: keyed by instance id, so a re-sync upserts. Not persistent
/// — it resets when the backend restarts. The fallback for a build without the
/// graph-storage gear.
#[derive(Default)]
pub struct InMemoryGraphStore {
    nodes: Mutex<HashMap<String, GtsNode>>,
    /// Keyed by `type|from|to` so a re-sync upserts rather than duplicates.
    edges: Mutex<HashMap<String, GtsEdge>>,
}

#[async_trait]
impl GraphStore for InMemoryGraphStore {
    async fn upsert_nodes(&self, _ctx: &SecurityContext, nodes: &[GtsNode]) -> anyhow::Result<()> {
        let total = {
            let mut map = self
                .nodes
                .lock()
                .map_err(|_| anyhow::anyhow!("graph store lock poisoned"))?;
            for n in nodes {
                map.insert(n.instance_id.clone(), n.clone());
            }
            map.len()
        };
        tracing::info!(
            batch = nodes.len(),
            total,
            "studio-artifact-ingest: in-memory graph upsert"
        );
        Ok(())
    }

    async fn upsert_edges(&self, _ctx: &SecurityContext, edges: &[GtsEdge]) -> anyhow::Result<()> {
        let total = {
            let mut map = self
                .edges
                .lock()
                .map_err(|_| anyhow::anyhow!("graph store lock poisoned"))?;
            for e in edges {
                map.insert(format!("{}|{}|{}", e.type_id, e.from, e.to), e.clone());
            }
            map.len()
        };
        tracing::info!(
            batch = edges.len(),
            total,
            "studio-artifact-ingest: in-memory graph edge upsert"
        );
        Ok(())
    }

    /// A real removal: nothing here outlives the process, so there is no
    /// tombstone to keep a key from coming back.
    async fn delete_nodes(
        &self,
        _ctx: &SecurityContext,
        nodes: &[GtsNode],
    ) -> anyhow::Result<usize> {
        let gone: HashSet<&str> = nodes.iter().map(|n| n.instance_id.as_str()).collect();
        let removed = {
            let mut map = self
                .nodes
                .lock()
                .map_err(|_| anyhow::anyhow!("graph store lock poisoned"))?;
            gone.iter().filter(|id| map.remove(**id).is_some()).count()
        };
        self.edges
            .lock()
            .map_err(|_| anyhow::anyhow!("graph store lock poisoned"))?
            .retain(|_, e| !gone.contains(e.from.as_str()) && !gone.contains(e.to.as_str()));
        Ok(removed)
    }

    async fn list(
        &self,
        _ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Arc<Vec<GtsNode>>> {
        let out = {
            let map = self
                .nodes
                .lock()
                .map_err(|_| anyhow::anyhow!("graph store lock poisoned"))?;
            let types = super::gts::resolve_listable_types(type_filter);
            map.values()
                .filter(|n| types.contains(&n.type_id))
                .cloned()
                .collect()
        };
        Ok(Arc::new(out))
    }

    async fn list_relations(&self, _ctx: &SecurityContext) -> anyhow::Result<Vec<GtsEdgeView>> {
        let out = {
            let map = self
                .edges
                .lock()
                .map_err(|_| anyhow::anyhow!("graph store lock poisoned"))?;
            // Not `content_of`: its source is a node no listing returns, and
            // the graph-storage store never reaches it from the seeds it walks.
            map.values()
                .filter(|e| e.type_id != gts::REL_CONTENT_OF)
                .map(|e| GtsEdgeView {
                    type_id: e.type_id.to_string(),
                    from: e.from.clone(),
                    to: e.to.clone(),
                })
                .collect()
        };
        Ok(out)
    }

    /// Naive lexical fallback: substring match over each node's serialized value.
    async fn search(
        &self,
        _ctx: &SecurityContext,
        text: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<GtsNode>> {
        let needle = text.trim().to_lowercase();
        let out = {
            let map = self
                .nodes
                .lock()
                .map_err(|_| anyhow::anyhow!("graph store lock poisoned"))?;
            let hits: Vec<GtsNode> = map
                .values()
                .filter(|n| {
                    needle.is_empty() || n.value.to_string().to_lowercase().contains(&needle)
                })
                .cloned()
                .collect();
            let files: HashMap<String, GtsNode> = files_behind_content(&hits)
                .into_iter()
                .filter_map(|id| map.get(&id).map(|f| (id, f.clone())))
                .collect();
            fold_content_hits(hits, &files, limit as usize)
        };
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;
    use crate::artifact_ingest::gts;
    use serde_json::json;
    use uuid::Uuid;

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xca7))
            .subject_type("service")
            .subject_tenant_id(Uuid::from_u128(0x7e4a47))
            .build()
            .expect("security context")
    }

    fn node(id: &str) -> GtsNode {
        GtsNode {
            type_id: gts::FILE_TYPE,
            instance_id: id.to_string(),
            value: json!({ "path": id }),
        }
    }

    fn edge(from: &str, to: &str) -> GtsEdge {
        GtsEdge {
            type_id: gts::REL_CONTAINS,
            from: from.to_string(),
            to: to.to_string(),
        }
    }

    fn content(file: &str, excerpt: &str) -> GtsNode {
        GtsNode {
            type_id: gts::FILE_CONTENT_TYPE,
            instance_id: gts::file_content_instance_id(file),
            value: json!({ "file": file, "path": file, "text_excerpt": excerpt }),
        }
    }

    fn ids(nodes: &[GtsNode]) -> Vec<&str> {
        nodes.iter().map(|n| n.instance_id.as_str()).collect()
    }

    /// A hit on a file's words is a hit on the file, and it brings the words
    /// that matched along.
    #[test]
    fn a_content_hit_comes_back_as_its_file_with_the_excerpt() {
        let hits = vec![content("a", "the matching words"), node("b")];
        let behind = files_behind_content(&hits);
        assert_eq!(behind, ["a"]);
        let files = HashMap::from([("a".to_owned(), node("a"))]);

        let out = fold_content_hits(hits, &files, 10);
        assert_eq!(ids(&out), ["a", "b"]);
        assert_eq!(out[0].type_id, gts::FILE_TYPE);
        assert_eq!(out[0].value["text_excerpt"], "the matching words");
        assert!(out[1].value.get("text_excerpt").is_none());
    }

    /// A file found by its name and by its words is one result, at the better
    /// of the two ranks, whichever of them came first.
    #[test]
    fn a_file_found_twice_is_one_result_at_its_better_rank() {
        let name_first = vec![node("a"), node("b"), content("a", "words")];
        assert!(files_behind_content(&name_first).is_empty());
        let out = fold_content_hits(name_first, &HashMap::new(), 10);
        assert_eq!(ids(&out), ["a", "b"]);
        assert_eq!(out[0].value["text_excerpt"], "words");

        let words_first = vec![content("a", "words"), node("b"), node("a")];
        let out = fold_content_hits(words_first, &HashMap::new(), 10);
        assert_eq!(ids(&out), ["a", "b"]);
        assert_eq!(out[0].value["text_excerpt"], "words");
    }

    /// Content whose file cannot be read is not a result, and the limit is on
    /// what is left.
    #[test]
    fn content_without_its_file_is_dropped_and_the_limit_holds() {
        let hits = vec![content("gone", "x"), node("a"), node("b"), node("c")];
        let out = fold_content_hits(hits, &HashMap::new(), 2);
        assert_eq!(ids(&out), ["a", "b"]);
    }

    /// A scoped graph's relations are those whose both ends are in scope: a
    /// relation leaving the set, from either end, is not one of them.
    #[tokio::test]
    async fn relations_among_keep_only_those_inside_the_set() {
        let store = InMemoryGraphStore::default();
        let ctx = ctx();
        store
            .upsert_nodes(&ctx, &[node("repo"), node("a"), node("b"), node("out")])
            .await
            .unwrap();
        store
            .upsert_edges(
                &ctx,
                &[
                    edge("repo", "a"),
                    edge("a", "b"),
                    edge("repo", "out"),
                    edge("out", "b"),
                ],
            )
            .await
            .unwrap();

        let ids: HashSet<String> = ["repo", "a", "b"].map(str::to_owned).into();
        let mut among: Vec<(String, String)> = store
            .list_relations_among(&ctx, &ids)
            .await
            .unwrap()
            .into_iter()
            .map(|e| (e.from, e.to))
            .collect();
        among.sort();
        assert_eq!(
            among,
            [
                ("a".to_owned(), "b".to_owned()),
                ("repo".to_owned(), "a".to_owned())
            ]
        );
        assert!(
            store
                .list_relations_among(&ctx, &HashSet::new())
                .await
                .unwrap()
                .is_empty()
        );
    }

    /// A forgotten node takes the relations that touch it along, from either
    /// end, and leaves every other node and relation where it was.
    #[tokio::test]
    async fn forgetting_a_node_takes_its_relations_and_nothing_else() {
        let store = InMemoryGraphStore::default();
        let ctx = ctx();
        store
            .upsert_nodes(&ctx, &[node("repo"), node("a"), node("b")])
            .await
            .unwrap();
        store
            .upsert_edges(
                &ctx,
                &[edge("repo", "a"), edge("repo", "b"), edge("a", "b")],
            )
            .await
            .unwrap();

        let removed = store.delete_nodes(&ctx, &[node("a")]).await.unwrap();
        assert_eq!(removed, 1);

        let mut left: Vec<String> = store
            .list(&ctx, Some("file"))
            .await
            .unwrap()
            .iter()
            .map(|n| n.instance_id.clone())
            .collect();
        left.sort();
        assert_eq!(left, ["b", "repo"]);
        let relations = store.list_relations(&ctx).await.unwrap();
        assert_eq!(relations.len(), 1);
        assert_eq!(
            (relations[0].from.as_str(), relations[0].to.as_str()),
            ("repo", "b")
        );

        // Again, and for a node that was never there: nothing to do, no error.
        let again = store
            .delete_nodes(&ctx, &[node("a"), node("nope")])
            .await
            .unwrap();
        assert_eq!(again, 0);
    }

    fn event(type_id: &'static str, id: &str, value: Value) -> GtsNode {
        GtsNode {
            type_id,
            instance_id: id.to_string(),
            value,
        }
    }

    /// A project's feed: findings and comments, a few sharing a time, a
    /// comment dated only by its edit, a few undated, and another project's.
    fn feed_nodes() -> Vec<GtsNode> {
        let mut out = Vec::new();
        for n in 0..7 {
            out.push(event(
                gts::SPEC_FINDING_TYPE,
                &format!("f{n}"),
                json!({ "project_id": "p", "subject": format!("d{n}"),
                        "recorded_at": format!("2026-12-{:02}T10:00:00Z", 10 + n % 4) }),
            ));
        }
        for n in 0..9 {
            out.push(event(
                gts::COMMENT_TYPE,
                &format!("c{n}"),
                json!({ "project_id": "p", "target_number": n,
                        "created_at": format!("2026-12-{:02}T10:00:00Z", 9 + n % 5) }),
            ));
        }
        out.push(event(
            gts::COMMENT_TYPE,
            "edited",
            json!({ "project_id": "p", "updated_at": "2026-12-12T11:00:00Z" }),
        ));
        out.push(event(
            gts::SPEC_FINDING_TYPE,
            "undated-1",
            json!({ "project_id": "p" }),
        ));
        out.push(event(
            gts::COMMENT_TYPE,
            "undated-2",
            json!({ "project_id": "p" }),
        ));
        out.push(event(
            gts::COMMENT_TYPE,
            "elsewhere",
            json!({ "project_id": "q", "created_at": "2026-12-20T10:00:00Z" }),
        ));
        out
    }

    fn page_ids(page: &FeedPage) -> Vec<FeedKey> {
        let mut keys: Vec<FeedKey> = page
            .findings
            .iter()
            .map(|n| FeedKey::of_finding(&n.instance_id, &n.value))
            .chain(
                page.comments
                    .iter()
                    .map(|n| FeedKey::of_comment(&n.instance_id, &n.value)),
            )
            .collect();
        keys.sort();
        keys
    }

    /// Walked a page at a time, the feed is every event of the project once,
    /// in the order of the feed read whole, and each page says how many
    /// events there are from it on.
    #[tokio::test]
    async fn the_feed_paged_is_every_event_once_in_order() {
        let ctx = ctx();
        let store = InMemoryGraphStore::default();
        store.upsert_nodes(&ctx, &feed_nodes()).await.unwrap();

        let whole = store.feed_page(&ctx, "p", None, 1000).await.unwrap();
        assert!(whole.next.is_none());
        assert_eq!(whole.total, 19);
        let all = page_ids(&whole);
        assert_eq!(all.len(), 19);
        let first: Vec<&str> = all.iter().take(3).map(|k| k.id.as_str()).collect();
        assert_eq!(
            first,
            ["c4", "f3", "edited"],
            "the newest first, ties by id"
        );
        assert_eq!(
            all.iter()
                .rev()
                .take(2)
                .map(|k| k.id.as_str())
                .collect::<Vec<_>>(),
            ["undated-2", "undated-1"],
            "the undated last"
        );
        assert!(all.iter().any(|k| k.id == "edited"));

        for limit in [1, 2, 3, 5, 18, 19] {
            let (mut walked, mut after, mut pages) = (Vec::new(), None::<FeedKey>, 0);
            loop {
                let page = store
                    .feed_page(&ctx, "p", after.as_ref(), limit)
                    .await
                    .unwrap();
                let keys = page_ids(&page);
                assert!(keys.len() <= limit);
                assert_eq!(
                    usize::try_from(page.total).unwrap(),
                    19 - walked.len(),
                    "limit {limit}"
                );
                walked.extend(keys);
                pages += 1;
                match page.next {
                    Some(next) => {
                        assert_eq!(Some(&next), walked.last());
                        after = Some(next);
                    }
                    None => break,
                }
            }
            assert_eq!(walked, all, "limit {limit}");
            assert_eq!(pages, 19usize.div_ceil(limit), "limit {limit}");
        }
    }

    /// The feed's order is the key's: time as text, newest first; undated
    /// last; ties by id. A cursor travels as text and comes back the same.
    #[test]
    fn a_feed_key_orders_and_a_cursor_round_trips() {
        let key = |at: Option<&str>, id: &str| FeedKey {
            at: at.map(str::to_owned),
            id: id.to_owned(),
        };
        let mut keys = [
            key(None, "b"),
            key(Some("2026-12-01T00:00:00Z"), "z"),
            key(None, "a"),
            key(Some("2026-12-02T00:00:00Z"), "y"),
            key(Some("2026-12-01T00:00:00Z"), "a"),
        ];
        keys.sort();
        let ids: Vec<&str> = keys.iter().map(|k| k.id.as_str()).collect();
        assert_eq!(ids, ["y", "a", "z", "a", "b"]);

        for after in [key(Some("2026-12-01T00:00:00Z"), "x"), key(None, "u")] {
            let cursor = super::super::activity::FeedCursor { after, total: 42 };
            let token = cursor.encode();
            assert!(!token.contains('=') && !token.contains('+') && !token.contains('/'));
            assert_eq!(
                super::super::activity::FeedCursor::decode(&token),
                Some(cursor)
            );
        }
        for junk in ["", "not a cursor", "e30", "eyJpZCI6MX0"] {
            assert_eq!(
                super::super::activity::FeedCursor::decode(junk),
                None,
                "{junk}"
            );
        }
    }
}
