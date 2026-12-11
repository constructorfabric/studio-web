//! What another gear may ask studio-artifact-ingest for.
//!
//! One method, and the mirror of `documents::port`. That seam exists because
//! the ingest walks a repository and ends up holding every file's text, while
//! the documents gear owns the type catalogue — neither can answer alone. This
//! one is the same shape read the other way: the documents gear knows which
//! files are specs and what type each is, and needs their TEXT to have them
//! analysed.
//!
//! Nobody stored that text on purpose. The graph keeps an excerpt and drops the
//! rest (`bounded_payload`), and a binding records a path and a verdict, never
//! the bytes. So the only thing that can produce a document's text is whatever
//! holds the checkout, which is this gear.
//!
//! Until this existed, the only caller that could join the two was the browser:
//! it read the files through `GET /repo-files`, held a repository in memory,
//! and posted the text back to be analysed — a full round trip of bytes the
//! backend had just read off its own disk.
//!
//! Published on the ClientHub rather than reached for directly, for the same
//! reason as the other seam: a deployment without a checkout volume simply has
//! no reader, and a consumer that resolves nothing says so instead of failing.

use std::collections::BTreeSet;

use async_trait::async_trait;

/// Reads the working copy a sync left on disk.
///
/// Its working tree, as it stands, by the workspace (or project) tenant and
/// directory -- the older of the two readers. A new reader of a project's
/// repository uses [`ProjectCheckout`], which reads the commit the last sync
/// read; the `*_synced_clone*` methods here read the legacy
/// `STUDIO_ARTIFACT_WORKDIR` layout and go when it does.
#[async_trait]
pub trait RepoFileReader: Send + Sync + 'static {
    /// Every text file of one repository's checkout, as `(path, text)`.
    ///
    /// `repo_dir` is the directory a sync cloned into, as the workspace's
    /// settings record it. An empty vector is the ordinary answer for a
    /// repository nobody has cloned yet — not an error, because a project may
    /// legitimately have sources it has never synced.
    async fn read_repo_files(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, String)>>;

    /// The same, from the copy a sync cloned for itself — addressed the way the
    /// sync was, by the connection's `secret_ref` and `owner/repo`. Empty when
    /// this deployment keeps no clones or has not cloned this one yet.
    async fn read_synced_clone(
        &self,
        _secret_ref: &str,
        _repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }

    /// Every file of the checkout [`Self::read_repo_files`] reads, text or
    /// not, as `(path, text)` — the text for exactly the files that method
    /// returns. A link in a document may lead to any file, a template or an
    /// image as much as another document, so whether it resolves is a
    /// question about this listing, not about the text files.
    ///
    /// The default knows only the text files, which is all a reader that
    /// cannot walk the checkout has to give.
    async fn read_repo_listing(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(self
            .read_repo_files(workspace_id, repo_dir)
            .await?
            .into_iter()
            .map(|(path, text)| (path, Some(text)))
            .collect())
    }

    /// The same, from the sync's clone [`Self::read_synced_clone`] reads.
    async fn read_synced_clone_listing(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(self
            .read_synced_clone(secret_ref, repo_full_path)
            .await?
            .into_iter()
            .map(|(path, text)| (path, Some(text)))
            .collect())
    }

    /// [`Self::read_repo_listing`], with the text of the `wanted` paths only:
    /// every other file is listed by its path alone. What a caller reading a
    /// few documents out of a large checkout asks, so the rest of its text is
    /// never loaded. The default reads the whole listing and drops the rest;
    /// an implementation that walks the checkout should not read it at all.
    async fn read_repo_listing_of(
        &self,
        workspace_id: &str,
        repo_dir: &str,
        wanted: &BTreeSet<String>,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(text_of(
            self.read_repo_listing(workspace_id, repo_dir).await?,
            wanted,
        ))
    }

    /// The same, from the sync's clone [`Self::read_synced_clone`] reads.
    async fn read_synced_clone_listing_of(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
        wanted: &BTreeSet<String>,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(text_of(
            self.read_synced_clone_listing(secret_ref, repo_full_path)
                .await?,
            wanted,
        ))
    }

    /// The commit and branch the checkout [`Self::read_repo_files`] reads is
    /// at: what a document read from it was read at. `None` when there is no
    /// such checkout or it is not a git one — the default, for a reader that
    /// cannot tell.
    async fn checkout_revision(&self, _workspace_id: &str, _repo_dir: &str) -> Option<GitRevision> {
        None
    }

    /// The same, for the sync's clone [`Self::read_synced_clone`] reads.
    async fn synced_clone_revision(
        &self,
        _secret_ref: &str,
        _repo_full_path: &str,
    ) -> Option<GitRevision> {
        None
    }

    /// Why the sync's own clone of a repository is missing, when it is known:
    /// the last clone of it failed, or the clone volume cannot be written.
    /// `None` when nothing failed — the default, for a reader that keeps no
    /// clones of its own.
    async fn clone_failure(&self, _secret_ref: &str, _repo_full_path: &str) -> Option<String> {
        None
    }

    /// The history of the checkout [`Self::read_repo_files`] reads: the
    /// newest `max` commits of its `HEAD`, each with the files it changed.
    /// Local git only, never the provider. `None` when there is no such
    /// checkout -- the default, for a reader that keeps none.
    async fn checkout_history(
        &self,
        _workspace_id: &str,
        _repo_dir: &str,
        _max: usize,
    ) -> anyhow::Result<Option<CheckoutHistory>> {
        Ok(None)
    }

    /// One text file of the checkout [`Self::read_repo_files`] reads, by its
    /// repo-relative `path`. `None` when the checkout does not hold it as text.
    ///
    /// The default walks the whole checkout; an implementation that can open
    /// the one file should, since a reader opening a document asks for one.
    async fn read_repo_file(
        &self,
        workspace_id: &str,
        repo_dir: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        Ok(self
            .read_repo_files(workspace_id, repo_dir)
            .await?
            .into_iter()
            .find_map(|(p, text)| (p == path).then_some(text)))
    }

    /// The same, from the sync's clone [`Self::read_synced_clone`] reads.
    async fn read_synced_clone_file(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        Ok(self
            .read_synced_clone(secret_ref, repo_full_path)
            .await?
            .into_iter()
            .find_map(|(p, text)| (p == path).then_some(text)))
    }
}

/// What a checkout on the server says of its own history
/// ([`RepoFileReader::checkout_history`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutHistory {
    /// The full SHA of `HEAD`: what the history was read at.
    pub commit: String,
    /// Newest first.
    pub commits: Vec<LoggedCommit>,
    /// The checkout holds only part of its history (a `--depth` clone): an
    /// author missing here may only be missing from the clone.
    pub shallow: bool,
}

pub(crate) use crate::connectors::sdk::git_checkout::LoggedCommit;

/// Where a checkout stands in its repository's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRevision {
    /// The full SHA of `HEAD`.
    pub commit: String,
    /// The branch checked out; `None` on a detached `HEAD`.
    pub git_ref: Option<String>,
}

pub use crate::project_checkout::{CheckoutLayout, ProjectCheckout, SourceCheckout};

/// `listing` with the text of the `wanted` paths only.
pub fn text_of(
    listing: Vec<(String, Option<String>)>,
    wanted: &BTreeSet<String>,
) -> Vec<(String, Option<String>)> {
    listing
        .into_iter()
        .map(|(path, text)| {
            let text = text.filter(|_| wanted.contains(&path));
            (path, text)
        })
        .collect()
}

/// How much of the artifact graph belongs to one scope: the core's rollup
/// counts port, which this gear answers (ADR-0079).
pub use crate::organizations::port::ArtifactCounter;

/// One ingested file, as a screen listing a project's specs needs it.
///
/// Four fields out of a node that carries far more: enough to show the row and
/// to match a later scan back to it, and nothing that would make this a second
/// spelling of the artifact DTO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestedFile {
    /// Graph instance id — what a binding and a finding are keyed on.
    pub node_id: String,
    /// Repo-relative path.
    pub path: String,
    /// The repository it came from, for the provenance column. Empty when the
    /// sync did not record one.
    pub repo: String,
}

/// The files a sync ingested, for the gear that decides what they are.
///
/// WHY THIS EXISTS, like [`ArtifactCounter`] beside it. The Specs screen built
/// this list in the browser: `GET /v1/nodes?type=file` in a loop over every
/// page, for the sole purpose of finding which files nothing has classified
/// yet and which repository each came from. The projection cannot narrow by a
/// payload field, so each of those pages is a slice of the tenant's whole
/// typed node set — the same walk the portfolio was paying for, this time once
/// per page rather than once per row.
///
/// Through here it is one projection read in this process, against the cache
/// the ingest gear already holds.
#[async_trait]
pub trait ArtifactFiles: Send + Sync + 'static {
    /// Every `file` node whose payload names `scope` as its workspace or its
    /// project, directories excluded.
    ///
    /// `Ok(files)` is the list. An `Err` means it is UNKNOWN — a caller must
    /// not render that as "this project has no files".
    async fn list_files(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<IngestedFile>>;

    /// The repository each of `node_ids` came from, for those that are
    /// files of `scope` with a repository: what counting specs per source
    /// needs, without the scope's whole file listing.
    ///
    /// Defaulted to [`ArtifactFiles::list_files`] narrowed here. An `Err`
    /// means it is UNKNOWN, as for `list_files`.
    async fn repos_of_files(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
        node_ids: &[String],
    ) -> anyhow::Result<std::collections::HashMap<String, String>> {
        let wanted: std::collections::HashSet<&str> = node_ids.iter().map(String::as_str).collect();
        Ok(self
            .list_files(ctx, scope)
            .await?
            .into_iter()
            .filter(|f| !f.repo.is_empty() && wanted.contains(f.node_id.as_str()))
            .map(|f| (f.node_id, f.repo))
            .collect())
    }

    /// Each document's recorded verdicts in `scope`, folded, keyed by the
    /// verdict's `subject`: a file's node id, or `studio-doc:<id>` for a
    /// document written in Studio. A document with no entry was never checked.
    ///
    /// Beside the files because the Specs list needs both, and paged every
    /// `spec_finding` in the browser to fold this itself.
    ///
    /// `dismissed` holds the fingerprints of findings members marked as not a
    /// problem; they are not counted.
    async fn reviews(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
        dismissed: &std::collections::BTreeSet<String>,
    ) -> anyhow::Result<std::collections::HashMap<String, ReviewSummary>>;

    /// `repo node id -> full_path` for every repository in `scope`: what
    /// [`IngestedFile::repo`] names, spelled the way a reader knows it.
    async fn repo_paths(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<std::collections::HashMap<String, String>>;

    /// Every open pull request the sync kept in `scope`, with the files it
    /// changes as the sync linked them (`modifies`): what is open against a
    /// directory, answered from what was synced rather than asked of the
    /// provider. An `Err` means it is UNKNOWN.
    async fn open_pull_files(
        &self,
        _ctx: &toolkit_security::SecurityContext,
        _scope: &str,
    ) -> anyhow::Result<Vec<OpenPullFiles>> {
        anyhow::bail!("open pull requests' files are not offered here")
    }
}

/// One open pull request and the files it changes ([`ArtifactFiles::open_pull_files`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenPullFiles {
    /// `owner/repo`.
    pub repo: String,
    pub number: i64,
    /// Repo-relative paths of the files the sync linked it to: those it
    /// changes that the repository's listing holds.
    pub paths: Vec<String>,
}

pub use super::activity::{ProjectSignals, ReviewSummary};

/// What a project's row in the projects table says about its review and its
/// sources: open findings, open comments, pull requests over a window and the
/// last thing that happened.
///
/// WHY THIS EXISTS, like [`ArtifactCounter`]: each of these is a screen of its
/// own (`/nodes?type=spec_finding`, `/source-activity`, `/activity`), and a
/// table that asked each of them for every row was the browser fan-out the
/// rollup replaced. Here it is four indexed reads in this process per project.
#[async_trait]
pub trait ProjectSignalSource: Send + Sync + 'static {
    /// The row for `scope` (a project's tenant id), over the last `days` days.
    ///
    /// An `Err` means every signal is UNKNOWN; a caller renders it as such.
    async fn project_signals(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
        days: usize,
    ) -> anyhow::Result<ProjectSignals>;

    /// [`Self::project_signals`] for several projects at once: four reads
    /// for all of them rather than four per project. A project missing from
    /// the answer is UNKNOWN. Defaulted to one read per project.
    async fn project_signals_in(
        &self,
        ctx: &toolkit_security::SecurityContext,
        projects: &[String],
        days: usize,
    ) -> std::collections::HashMap<String, ProjectSignals> {
        let mut out = std::collections::HashMap::new();
        for p in projects {
            if let Ok(s) = self.project_signals(ctx, p, days).await {
                out.insert(p.clone(), s);
            }
        }
        out
    }
}

pub use super::service::{QualityFinding, QualityLink};

pub use super::ci_runs::{CiRun, latest_completed as latest_completed_run};

/// What a project's synced repositories show about its delivery: the CI runs
/// and the pull requests waiting on a review — the evidence the documents
/// gear's stage gates of kind `tests` and `review` read (issue #782).
#[async_trait]
pub trait DeliveryEvidence: Send + Sync + 'static {
    /// Every CI run the sync kept in `scope` (a project's tenant id).
    async fn ci_runs(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<CiRun>>;

    /// How many open pull requests in `scope` wait on a reviewer.
    async fn pulls_waiting_on_review(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<u32>;
}

/// One open pull request and who it waits on, as `open-pull-requests`
/// classifies it — the accounts as the provider names them, for a gear that
/// reads them as people itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenPull {
    pub id: String,
    pub number: i64,
    pub title: String,
    pub url: Option<String>,
    /// The project whose sync wrote it.
    pub project_id: Option<String>,
    pub author: Option<String>,
    /// `review`, `author`, `merge`, `draft` or `nobody`.
    pub waiting: String,
    /// The accounts at the front of its queue.
    pub waiting_on: Vec<String>,
    /// Everybody asked to review it or who did.
    pub reviewers: Vec<String>,
    pub days_open: Option<u32>,
    pub days_since_update: Option<u32>,
}

/// A project's open pull requests, classified — what the organization's
/// overview counts stuck work from. One indexed read in scope.
#[async_trait]
pub trait OpenPullRequests: Send + Sync + 'static {
    async fn open_pulls(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<OpenPull>>;

    /// [`Self::open_pulls`] for several projects at once, in the order the
    /// projects are given: one read for all of them. A project whose read
    /// failed contributes nothing. Defaulted to one read per project.
    async fn open_pulls_in(
        &self,
        ctx: &toolkit_security::SecurityContext,
        projects: &[String],
    ) -> Vec<OpenPull> {
        let reads =
            futures_util::future::join_all(projects.iter().map(|p| self.open_pulls(ctx, p))).await;
        reads.into_iter().filter_map(Result::ok).flatten().collect()
    }
}

/// One piece of a project's work, as the sync keeps it: an issue, a pull
/// request or a commit, with the text a person wrote on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkItem {
    /// `issue`, `pull_request` or `commit`.
    pub kind: String,
    /// The issue's or pull request's number; `None` for a commit.
    pub number: Option<i64>,
    /// The title, or a commit's subject line.
    pub title: String,
    /// The body, or a commit's whole message. Empty when the sync dropped an
    /// oversized body.
    pub text: String,
    pub url: Option<String>,
    /// `open` or `closed` for an issue or pull request.
    pub state: Option<String>,
    pub merged: bool,
    /// A commit's short sha.
    pub sha: Option<String>,
}

/// A project's issues, pull requests and commits, for the gear that links
/// them to what the documents require (`docs/project-and-product.md`, "The
/// links"). Three indexed reads in scope, as [`ProjectSignalSource`] makes.
#[async_trait]
pub trait ProjectWork: Send + Sync + 'static {
    /// The work in `scope` (a project's tenant id), in no particular order.
    async fn project_work(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<WorkItem>>;
}

/// Writes spec-quality findings into the artifact graph.
///
/// The REST `POST /quality` writes the same nodes for a caller that parsed a
/// verdict itself. This is the seam for the one that does not need to: a
/// Spec Quality run that records its own results as each document finishes,
/// including a run started by a source sync with nobody watching it.
#[async_trait]
pub trait SpecFindingWriter: Send + Sync + 'static {
    /// One `spec_finding` node per (detector, document), its `finding_on`
    /// edge, and the derived document relations. Idempotent, as the REST
    /// route is. Returns (nodes, edges).
    async fn write_spec_findings(
        &self,
        ctx: &toolkit_security::SecurityContext,
        findings: &[QualityFinding],
        duplicates: &[QualityLink],
        workspace_id: Option<&str>,
        project_id: Option<&str>,
    ) -> anyhow::Result<(usize, usize)>;

    /// Forget every verdict recorded on `subjects` in `scope`, for the gear
    /// whose document went: a verdict outliving its document kept counting in
    /// the projects table's `open_findings` (studio-web#706). `subjects` are
    /// what verdicts are keyed on — `studio-doc:<id>` for a document written
    /// in Studio. Returns how many went; a subject with none is not an error.
    async fn forget_spec_findings(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
        subjects: &[String],
    ) -> anyhow::Result<usize>;
}

pub use super::service::MappingDecision;

/// Where the spec-mapping gear keeps a member's decisions
/// (`cpt-studio-fr-mapping-decisions`): `mapping_decision` nodes in this
/// graph, beside the documents they are about, written through the
/// `GraphStore` like every other artifact so the index follows them.
#[async_trait]
pub trait MappingDecisionStore: Send + Sync + 'static {
    /// Record one decision, replacing an earlier one on the same document,
    /// section, capability and gear. Answers the node's id and payload.
    async fn record_decision(
        &self,
        ctx: &toolkit_security::SecurityContext,
        decision: &MappingDecision,
    ) -> anyhow::Result<(String, serde_json::Value)>;

    /// Every decision recorded in a workspace or project, as (id, payload).
    async fn list_decisions(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<(String, serde_json::Value)>>;
}

#[cfg(test)]
mod text_of_tests {
    use super::*;

    #[test]
    fn only_the_wanted_paths_keep_their_text_and_every_path_stays_listed() {
        let listing = vec![
            ("docs/PRD.md".to_owned(), Some("# PRD".to_owned())),
            ("src/main.rs".to_owned(), Some("fn main() {}".to_owned())),
            ("logo.png".to_owned(), None),
        ];
        let wanted = BTreeSet::from(["docs/PRD.md".to_owned(), "logo.png".to_owned()]);
        assert_eq!(
            text_of(listing, &wanted),
            [
                ("docs/PRD.md".to_owned(), Some("# PRD".to_owned())),
                ("src/main.rs".to_owned(), None),
                ("logo.png".to_owned(), None),
            ]
        );
    }
}

/// One build as its record says (ADR-0045, ADR-0048 §4): what another gear
/// deploys when it is told a build's id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildRecord {
    pub build_id: String,
    /// Where it ran: `studio`, `research`, `ci`, `desktop`.
    pub r#where: Option<String>,
    /// `running` | `passed` | `failed` | `cancelled`.
    pub status: String,
    pub product: Option<String>,
    pub profile: Option<String>,
    pub commit: Option<String>,
    pub lock_hash: Option<String>,
    /// `(app, image)`: what it published, with registry and digest.
    pub images: Vec<(String, String)>,
    pub chart_ref: Option<String>,
    pub chart_version: Option<String>,
    /// Every chart of a build of several components (ADR-0054 §7), the
    /// first being [`Self::chart_ref`]; empty for a build of one chart.
    pub charts: Vec<BuildChart>,
    /// Why it failed, and the step it failed in: `start` when it never
    /// reached the cluster.
    pub failure: Option<String>,
    pub failure_step: Option<String>,
    /// Where it ran and with what, for a build Studio ran.
    pub place: BuildPlace,
    /// When it started, RFC 3339: every record written says.
    pub started_at: Option<String>,
    /// The repository it built, `owner/name`.
    pub repository: Option<String>,
}

/// Where a build Studio ran, and with what: the environment, the namespace,
/// the code it cloned and through which connection, the image its steps ran
/// in and the engine that generated it. Each is absent from a record written
/// before it was recorded, and from a build Studio did not run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildPlace {
    pub environment_id: Option<String>,
    /// The environment's name.
    pub environment: Option<String>,
    pub namespace: Option<String>,
    /// The branch, tag or commit asked for; the repository's branch when
    /// absent.
    pub git_ref: Option<String>,
    /// The connection the repository was cloned through, and its label.
    pub source_connection_id: Option<String>,
    pub source_connection: Option<String>,
    /// The image `prepare` and `publish` ran in.
    pub builder_image: Option<String>,
    /// The engine's commit in that image, as `publish` read it.
    pub gearbox_version: Option<String>,
    /// The commit of each source the build fetched, `id=commit` comma
    /// separated (ADR-0060 §3): what a dev build took from each branch.
    pub source_commits: Option<String>,
    /// What each image of a Research build was made from, `app=key` comma
    /// separated: a later build whose image has the same key reuses it
    /// rather than building it again.
    pub image_keys: Option<String>,
    /// For "Build and run in Research": the environment the build deploys
    /// to itself once its images are built.
    pub deploys_to: Option<String>,
    /// The deployment such a build started, once it did.
    pub deployment_id: Option<String>,
    /// Why such a build did not start its deploy.
    pub deploy_failure: Option<String>,
}

impl BuildPlace {
    /// The keys a build's node keeps these under, with their values.
    pub fn fields(&self) -> [(&'static str, Option<&str>); 13] {
        [
            ("environment_id", self.environment_id.as_deref()),
            ("environment", self.environment.as_deref()),
            ("namespace", self.namespace.as_deref()),
            ("git_ref", self.git_ref.as_deref()),
            ("source_connection_id", self.source_connection_id.as_deref()),
            ("source_connection", self.source_connection.as_deref()),
            ("builder_image", self.builder_image.as_deref()),
            ("gearbox_version", self.gearbox_version.as_deref()),
            ("source_commits", self.source_commits.as_deref()),
            ("image_keys", self.image_keys.as_deref()),
            ("deploys_to", self.deploys_to.as_deref()),
            ("deployment_id", self.deployment_id.as_deref()),
            ("deploy_failure", self.deploy_failure.as_deref()),
        ]
    }

    /// The place out of a build node's payload.
    pub fn of(value: &serde_json::Value) -> Self {
        let text = |k: &str| value.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        BuildPlace {
            environment_id: text("environment_id"),
            environment: text("environment"),
            namespace: text("namespace"),
            git_ref: text("git_ref"),
            source_connection_id: text("source_connection_id"),
            source_connection: text("source_connection"),
            builder_image: text("builder_image"),
            gearbox_version: text("gearbox_version"),
            source_commits: text("source_commits"),
            image_keys: text("image_keys"),
            deploys_to: text("deploys_to"),
            deployment_id: text("deployment_id"),
            deploy_failure: text("deploy_failure"),
        }
    }
}

impl BuildRecord {
    /// A record's fields out of its node's payload.
    pub fn of(value: &serde_json::Value) -> Self {
        let text = |k: &str| value.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        BuildRecord {
            build_id: text("build_id").unwrap_or_default(),
            r#where: text("where"),
            status: text("status").unwrap_or_default(),
            product: text("product"),
            profile: text("profile"),
            commit: text("commit"),
            lock_hash: text("lock_hash"),
            images: value
                .get("images")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|i| {
                            Some((
                                i.get("app")?.as_str()?.to_owned(),
                                i.get("image")?.as_str()?.to_owned(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            chart_ref: value
                .get("chart")
                .and_then(|c| c.get("reference"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            chart_version: value
                .get("chart")
                .and_then(|c| c.get("version"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            charts: value
                .get("charts")
                .and_then(|v| v.as_array())
                .map(|items| items.iter().filter_map(BuildChart::of).collect())
                .unwrap_or_default(),
            failure: text("failure"),
            failure_step: text("failure_step"),
            place: BuildPlace::of(value),
            started_at: text("started_at"),
            repository: text("repository"),
        }
    }
}

/// A build Studio ran in an organization's cluster (ADR-0048 §9), as its
/// gear records it: running, then passed with what it published, or failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildOutcome {
    pub build_id: String,
    /// `research` for a build Constructor Research compiled; `None` for one
    /// in the organization's cluster (`studio`).
    pub r#where: Option<String>,
    /// `running` | `passed` | `failed`.
    pub status: String,
    pub product: Option<String>,
    pub profile: Option<String>,
    /// `owner/name`.
    pub repository: Option<String>,
    pub commit: Option<String>,
    pub lock_hash: Option<String>,
    pub failure: Option<String>,
    pub failure_step: Option<String>,
    /// The step a running build is in.
    pub step: Option<String>,
    pub images: Vec<(String, String)>,
    pub chart_ref: Option<String>,
    pub chart_version: Option<String>,
    /// Every chart of a build of several components, the first being
    /// [`Self::chart_ref`]; empty for a build of one chart.
    pub charts: Vec<BuildChart>,
    /// The revision of the product description it was built with (ADR-0053
    /// §2); `None` when it read the file in the checkout.
    pub description_revision: Option<i64>,
    /// Where it ran and with what. A later record that leaves a field out
    /// keeps what an earlier one said.
    pub place: BuildPlace,
}

/// One chart of a build of several components (ADR-0054 §7): what a deploy
/// installs as a release of its own, named [`Self::product`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildChart {
    /// The chart's name, which is its release.
    pub product: String,
    /// `oci://…` and its version.
    pub reference: String,
    pub version: String,
    /// The repository it was built from, `full_path`, and its commit.
    pub source: Option<String>,
    pub commit: Option<String>,
    /// The applications whose images it runs, of the build's `images`.
    pub apps: Vec<String>,
}

impl BuildChart {
    /// One entry of a build node's `charts`.
    pub fn of(value: &serde_json::Value) -> Option<Self> {
        let text = |k: &str| value.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        Some(BuildChart {
            product: text("product")?,
            reference: text("reference")?,
            version: text("version")?,
            source: text("source"),
            commit: text("commit"),
            apps: value
                .get("apps")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    /// How a build node keeps it.
    pub fn to_value(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "product": self.product,
            "reference": self.reference,
            "version": self.version,
        });
        if let Some(s) = &self.source {
            v["source"] = s.clone().into();
        }
        if let Some(c) = &self.commit {
            v["commit"] = c.clone().into();
        }
        if !self.apps.is_empty() {
            v["apps"] = serde_json::json!(self.apps);
        }
        v
    }
}

impl BuildOutcome {
    pub fn running(build_id: &str, repository: &str, profile: &str) -> Self {
        Self {
            build_id: build_id.to_owned(),
            status: "running".into(),
            repository: Some(repository.to_owned()),
            profile: Some(profile.to_owned()),
            ..Self::default()
        }
    }

    pub fn failed(
        build_id: &str,
        repository: &str,
        profile: &str,
        failure: &str,
        step: &str,
    ) -> Self {
        Self {
            build_id: build_id.to_owned(),
            status: "failed".into(),
            repository: Some(repository.to_owned()),
            profile: Some(profile.to_owned()),
            failure: Some(one_line(failure).chars().take(500).collect()),
            failure_step: Some(step.to_owned()),
            ..Self::default()
        }
    }
}

/// A tool's output as the one line a build's `failure` holds: its lines
/// joined with ` · `, any other control character dropped. The record refuses
/// a control character, and a refused failure left the build `running` for
/// good, its watch giving up on recording it.
fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(test)]
mod build_outcome_tests {
    use super::*;

    #[test]
    fn a_record_reads_its_failure_and_where_it_ran() {
        let r = BuildRecord::of(&serde_json::json!({
            "build_id": "studio-1", "status": "failed",
            "failure": "the cluster said no", "failure_step": "start",
            "environment_id": "e1", "environment": "dev", "namespace": "shop-dev",
            "git_ref": "main", "repository": "acme/shop",
            "source_connection_id": "c1", "source_connection": "GitHub (acme)",
            "builder_image": "ghcr.io/acme/studio-backend:sha-1", "gearbox_version": "361e703",
        }));
        assert_eq!(r.failure_step.as_deref(), Some("start"));
        assert_eq!(r.failure.as_deref(), Some("the cluster said no"));
        assert_eq!(r.place.namespace.as_deref(), Some("shop-dev"));
        assert_eq!(r.place.source_connection.as_deref(), Some("GitHub (acme)"));
        assert_eq!(r.place.gearbox_version.as_deref(), Some("361e703"));
        // An older record has none of them.
        let old = BuildRecord::of(&serde_json::json!({ "build_id": "b", "status": "passed" }));
        assert_eq!(old.place, BuildPlace::default());
    }

    #[test]
    fn a_failure_of_many_lines_is_recorded_as_one() {
        let o = BuildOutcome::failed(
            "b",
            "acme/shop",
            "prod",
            "Error: gearbox generate failed: error [GBX0511] no plugin\r\n\terror: nothing was generated\n",
            "prepare",
        );
        assert_eq!(
            o.failure.as_deref(),
            Some(
                "Error: gearbox generate failed: error [GBX0511] no plugin · error: nothing was generated"
            )
        );
    }
}

/// A project's builds, by id, for the gear that deploys them -- and the
/// builds that gear runs itself.
#[async_trait]
pub trait BuildRecords: Send + Sync + 'static {
    /// The build `build_id` of `project_id` (its tenant id); `None` when the
    /// project has none by that id.
    async fn build(
        &self,
        ctx: &toolkit_security::SecurityContext,
        project_id: &str,
        build_id: &str,
    ) -> anyhow::Result<Option<BuildRecord>>;

    /// The project's builds -- not a deploy's runs -- newest first, at most
    /// `limit`: what a project's path to running starts from (#1050). A
    /// deployment that keeps none answers none.
    async fn builds(
        &self,
        _ctx: &toolkit_security::SecurityContext,
        _project_id: &str,
        _limit: usize,
    ) -> anyhow::Result<Vec<BuildRecord>> {
        Ok(Vec::new())
    }

    /// Record a build Studio runs (`where: studio`): its start, then its end.
    async fn record(
        &self,
        ctx: &toolkit_security::SecurityContext,
        project_id: &str,
        outcome: &BuildOutcome,
    ) -> anyhow::Result<()>;
}

pub use crate::clone_outcomes::{
    CloneCause, CloneChannel, CloneFailure, CloneOutcome, CloneOutcomes, clone_order,
};

/// The last build on the main branch of a project's CI runs, as its status
/// and its delivery path read it.
pub use super::status_part::last_build;
