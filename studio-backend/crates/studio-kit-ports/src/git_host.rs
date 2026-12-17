//! The Git-host driver port (ADR-0079 §4, ADR-0090 §1): what a kit brings to
//! stand behind a source host -- its repositories, files, branches, issues,
//! pull requests and CI -- and what such a host answers.
//!
//! A [`GitHostDriver`] is a [`ProviderDriver`] (its name, hosts, form and
//! test) that also reads and writes repositories. The core's
//! studio-connector stores the connections and their secrets, checks every
//! address (`url_guard`) and keeps the driver contract; it reads a kit's
//! Git-host driver as one of its own source hosts. Each capability past the
//! test is a provided method that refuses in the provider's own words (or
//! answers nothing, where nothing is a fair answer), so a driver implements
//! what its provider does.
//!
//! A kit registers its driver in its plugin gear's `init` with
//! [`register_git_host`], under the plugin instance id the core looks a
//! source host up by. The answers ([`RemoteRepo`], [`RemoteIssue`], ...) are
//! the core's own shapes, moved here; the core re-exports them where they
//! were.

use std::sync::Arc;

use async_trait::async_trait;
use toolkit::context::GearCtx;

use crate::connectors::{ConnectionAuth, ProviderDriver, Registering};

/* ── What a source host answers ── */

/// Which kind of item a mention names, where the syntax says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    /// The syntax does not say: on GitHub an issue and a pull request share
    /// one sequence of numbers, so the number alone is the item.
    #[default]
    Any,
    /// A work item (`#42` on GitLab).
    Issue,
    /// A change request (`!42` on GitLab).
    ChangeRequest,
}

/// An item named by its number, in its repository, or in the one the text
/// belongs to when `repo` is `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct NumberRef {
    /// `owner/repo` (or `group/subgroup/repo`), as the text wrote it.
    pub repo: Option<String>,
    pub number: i64,
    /// Whether the text said it is an issue or a change request.
    pub kind: RefKind,
}

impl NumberRef {
    /// Whether this names an item of `repo_full_path`.
    pub fn is_in(&self, repo_full_path: &str) -> bool {
        self.repo
            .as_deref()
            .is_none_or(|r| r.eq_ignore_ascii_case(repo_full_path))
    }
}

/// One repository as the provider describes it.
#[derive(Debug, Clone)]
pub struct RemoteRepo {
    /// Provider-native id, stringified (GitLab numeric, GitHub node id).
    pub id: String,
    /// Short name — the default directory name inside a workspace.
    pub name: String,
    /// Namespaced path, e.g. `hypotheses/hypothesis-workspace`.
    pub full_path: String,
    /// HTTPS clone URL as advertised by the provider.
    pub clone_url: String,
    pub default_branch: Option<String>,
    pub description: Option<String>,
    /// `private` | `internal` | `public` when the provider reports it.
    pub visibility: Option<String>,
}

/// One issue as the provider describes it. Provider-native ids are stringified
/// so the ingest can key GTS instances on them stably across syncs.
#[derive(Debug, Clone)]
pub struct RemoteIssue {
    /// Provider-native id, stringified.
    pub id: String,
    /// Human-facing number within the repository (`#42`).
    pub number: i64,
    pub title: String,
    /// `open` | `closed` as the provider reports it.
    pub state: String,
    /// Login of the author, when the provider exposes it.
    pub author: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    /// RFC 3339 timestamps, passed through verbatim.
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub labels: Vec<String>,
    /// The work item this one is part of (a sub-issue's parent, an epic),
    /// when the provider says.
    pub parent: Option<NumberRef>,
    /// The iteration it is planned into, by name: a milestone, a sprint, a
    /// fix version.
    pub iteration: Option<String>,
}

/// One file (or directory) entry in a repository tree, as the provider
/// describes it. Produced from a recursive tree listing — no file content, just
/// the shape of the repo — so the ingest can turn each path into a File node.
#[derive(Debug, Clone)]
pub struct RemoteFile {
    /// Repo-relative path, e.g. `src/main.rs`.
    pub path: String,
    /// Provider blob/tree sha, stringified — the stable key for the GTS
    /// instance (content-addressed, so it changes only when the file does).
    pub sha: String,
    /// `true` for a directory (tree), `false` for a file (blob).
    pub is_dir: bool,
    /// Size in bytes for blobs, when the provider reports it.
    pub size: Option<i64>,
}

/// A repository's files as the provider listed them, and whether that is all
/// of them.
///
/// The flag is what lets a sync forget a file the repository no longer has. A
/// listing the provider cut short looks exactly like a repository that lost
/// its tail, and forgetting on it would delete files that are still there, so
/// a reader has to be able to tell the two apart.
#[derive(Debug, Clone, Default)]
pub struct RemoteFileList {
    pub files: Vec<RemoteFile>,
    /// Whether the provider truncated the tree for a very large repository.
    pub truncated: bool,
}

/// The result of writing one file into a repository.
///
/// Reported back so the caller can link to what it just published and can tell
/// a first publish from a subsequent one without asking the provider again.
#[derive(Debug, Clone)]
pub struct WrittenFile {
    /// Repo-relative path actually written.
    pub path: String,
    /// Branch the commit landed on, as the provider resolved it (the
    /// repository default when the caller named none).
    pub branch: Option<String>,
    /// Blob sha after the write.
    pub sha: String,
    /// The commit the write produced, when the provider reports it.
    pub commit: Option<String>,
    /// Browser URL for the file, when the provider gives one.
    pub url: Option<String>,
    /// False when the file did not exist before this call.
    pub updated: bool,
}

/// One text file read at a ref, and the blob it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFileText {
    pub text: String,
    /// Blob sha, when the provider reports it.
    pub sha: Option<String>,
}

/// A repository created through a connection.
#[derive(Debug, Clone)]
pub struct CreatedRepository {
    /// `owner/name`.
    pub full_name: String,
    pub html_url: String,
    pub default_branch: String,
}

/// One pull/merge request as the provider describes it.
#[derive(Debug, Clone, Default)]
pub struct RemotePullRequest {
    pub id: String,
    pub number: i64,
    pub title: String,
    /// `open` | `closed` | `merged`, normalized by the driver.
    pub state: String,
    pub author: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    pub source_branch: Option<String>,
    pub target_branch: Option<String>,
    pub merged: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    /// Whether the author marked it as not ready for review, or `None` when
    /// the provider does not say.
    pub draft: Option<bool>,
    /// Logins asked to review it and not yet answered. GitHub drops a login
    /// from this list when its review arrives and puts it back when review is
    /// asked for again, so the list is "still owed", not "ever asked".
    pub requested_reviewers: Vec<String>,
    /// Teams asked to review it, by name, for the same reason: a team is
    /// owed a review until one of its members gives it.
    pub requested_teams: Vec<String>,
    /// Logins it is assigned to.
    pub assignees: Vec<String>,
    /// The commit at the head of its source branch.
    pub head_sha: Option<String>,
    /// The commit its merge made on the target branch; `None` until merged.
    pub merge_sha: Option<String>,
}

/// One CI run on a repository: one run of one workflow, on one commit
/// (ADR-0045). Keyed by the provider's run id; a re-run is the same run with
/// a higher `attempt`.
#[derive(Debug, Clone, Default)]
pub struct RemoteWorkflowRun {
    pub id: i64,
    /// The workflow's name (`Studio Delivery`).
    pub workflow: String,
    /// The workflow's file (`.github/workflows/studio-delivery.yml`).
    pub workflow_path: Option<String>,
    /// What the run shows as its title: the commit subject, a PR title.
    pub title: Option<String>,
    /// What started it: `push`, `pull_request`, `workflow_dispatch`, …
    pub event: Option<String>,
    pub branch: Option<String>,
    pub sha: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: Option<String>,
    /// For a completed run: `success`, `failure`, `cancelled`, `skipped`, …
    pub conclusion: Option<String>,
    /// Who started it.
    pub actor: Option<String>,
    pub url: Option<String>,
    pub run_number: Option<i64>,
    pub attempt: Option<i64>,
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub updated_at: Option<String>,
}

/// A file a CI run uploaded and kept: a build's output, retained by the
/// provider until `expires_at`. The bytes stay with the provider.
#[derive(Debug, Clone, Default)]
pub struct RemoteBuildArtifact {
    pub id: i64,
    pub name: String,
    pub size_in_bytes: Option<i64>,
    /// The provider dropped it: listed, no longer downloadable.
    pub expired: bool,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
    /// The run that uploaded it ([`RemoteWorkflowRun::id`]).
    pub run_id: Option<i64>,
    pub branch: Option<String>,
    pub sha: Option<String>,
}

/// What a download link is asked for: a CI run's artifact or a release's
/// asset, by the provider's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadTarget {
    BuildArtifact(i64),
    ReleaseAsset(i64),
}

/// Why a provider gives no download link for a file it does have: it serves
/// the file itself rather than through a signed link (a GitLab with its
/// artifacts on local storage). The caller then fetches it with
/// [`GitHostDriver::download`], on the connection's credential, and
/// streams it on: the credential never reaches the browser.
#[derive(Debug, Clone)]
pub struct DownloadNeedsProxy {
    pub provider: &'static str,
}

impl std::fmt::Display for DownloadNeedsProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} serves this file itself rather than through a signed link; Studio \
             downloads it on the caller's behalf",
            self.provider
        )
    }
}

impl std::error::Error for DownloadNeedsProxy {}

/// One job of a CI run's latest attempt (`build-backend`, `test-prototype`):
/// what a run's single result does not say — which part of it failed, and at
/// which step.
#[derive(Debug, Clone, Default)]
pub struct RemoteWorkflowJob {
    pub id: i64,
    pub name: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: Option<String>,
    /// For a completed job: `success`, `failure`, `skipped`, …
    pub conclusion: Option<String>,
    /// The first step that failed, when one did.
    pub failed_step: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub url: Option<String>,
}

/// A repository tree read at a ref, for the knowledge-graph sync.
#[derive(Debug, Clone)]
pub struct RepoTree {
    /// The ref the tree was actually read at (default branch when none asked).
    pub git_ref: String,
    /// Every entry (files and directories) in the tree.
    pub entries: Vec<RepoTreeEntry>,
    /// Whether the provider truncated the tree for a very large repository.
    pub truncated: bool,
}

/// One entry of a [`RepoTree`].
#[derive(Debug, Clone)]
pub struct RepoTreeEntry {
    /// Repo-relative path.
    pub path: String,
    /// `true` for a directory (tree), `false` for a file (blob).
    pub is_dir: bool,
}

/* ── A source host's driver ── */

/// A kit's driver of a source host: a [`ProviderDriver`] that also reaches
/// repositories. What studio-connector asks of it beside the test; each
/// method's default is the one the core gives its own drivers.
#[async_trait]
pub trait GitHostDriver: ProviderDriver {
    /// Repositories the credential can reach. `search` narrows server-side
    /// where the provider supports it; `limit` caps one page.
    ///
    /// Defaulted so a model-provider driver does not have to implement a
    /// concept it has no notion of; the REST layer turns this into a 400
    /// rather than pretending the listing is empty.
    async fn list_repositories(
        &self,
        auth: &ConnectionAuth,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteRepo>> {
        let _ = (auth, search, limit);
        Err(anyhow::anyhow!(
            "{} is not a source host — it has no repositories to list",
            self.display_name()
        ))
    }

    /// Issues in one repository. `since` (RFC 3339) narrows to items updated at
    /// or after that instant for incremental sync; `page` is 1-based and
    /// `per_page` caps one page — the caller pages until an empty page comes
    /// back. Defaulted so a non-source driver stays a small, local job.
    ///
    /// Ordered newest *created* first -- as are pull requests and the
    /// repository-wide comments, and commits newest first. A sync out of time
    /// stops at a page and the next attempt asks for that page again
    /// (`artifact_ingest::listing_cursor`); that holds only while a page
    /// boundary stays put as the repository changes, which an order by last
    /// update does not give.
    async fn list_issues(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteIssue>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Err(anyhow::anyhow!(
            "{} does not expose issues",
            self.display_name()
        ))
    }

    /// Pull/merge requests in one repository. Same paging and `since` contract
    /// as [`Self::list_issues`].
    async fn list_pull_requests(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemotePullRequest>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Err(anyhow::anyhow!(
            "{} does not expose pull requests",
            self.display_name()
        ))
    }

    /// Files in one repository as a flat, recursive tree of the given ref (or
    /// the repo's default branch when `git_ref` is `None`). There is no paging
    /// contract — providers return the whole tree in one response, which they
    /// may truncate for very large repos; the driver logs when that happens and
    /// says so in [`RemoteFileList::truncated`]. Defaulted so a non-source
    /// driver stays a small, local job.
    async fn list_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RemoteFileList> {
        let _ = (auth, repo_full_path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose files",
            self.display_name()
        ))
    }

    /// Plain HTTPS clone URL (no credentials) for `repo_full_path` under this
    /// installation. `base_url` is the API root the connection uses; the driver
    /// maps it to the git host (e.g. `api.github.com` → `github.com`).
    /// Defaulted to an error for non-source drivers.
    fn clone_url(&self, base_url: &str, repo_full_path: &str) -> anyhow::Result<String> {
        let _ = (base_url, repo_full_path);
        Err(anyhow::anyhow!(
            "{} is not a source host — nothing to clone",
            self.display_name()
        ))
    }

    /// Username/password pair to authenticate a clone with the given token.
    /// Fed to git through a credential helper so the token never lands in the
    /// URL, the process arguments, or any log line. Defaulted to the common
    /// "token as password" shape; providers override the username.
    fn clone_credentials<'a>(&self, token: &'a str) -> (&'static str, &'a str) {
        ("x-access-token", token)
    }

    /// The full recursive tree of a repository at `git_ref` (the default branch
    /// when `None`), for the knowledge-graph sync. Defaulted to an error for a
    /// non-source driver.
    async fn repo_tree(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RepoTree> {
        let _ = (auth, repo_full_path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose a repository tree",
            self.display_name()
        ))
    }

    /// One text file at `git_ref` (the default branch when `None`), or `None`
    /// when the repository has no such file. Defaulted to an error for a
    /// non-source driver.
    async fn read_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<RemoteFileText>> {
        let _ = (auth, repo_full_path, path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose file contents",
            self.display_name()
        ))
    }

    /// One file's bytes at `git_ref` (the default branch when `None`), text or
    /// not, or `None` when the repository has no such file: a kit's built
    /// bundle (fonts, images, wasm) as well as its scripts. Defaulted to an
    /// error for a driver that cannot.
    async fn read_file_bytes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let _ = (auth, repo_full_path, path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose file bytes",
            self.display_name()
        ))
    }

    /// One page of the repository's tag names, in the provider's order.
    /// Defaulted to empty.
    async fn list_tags(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<String>> {
        let _ = (auth, repo_full_path, page, per_page);
        Ok(Vec::new())
    }

    /// The repository's default branch — what a caller means when it names no
    /// branch at all. Defaulted to an error for a driver with no write path.
    async fn default_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path);
        Err(anyhow::anyhow!(
            "{} cannot resolve a default branch through this connection",
            self.display_name()
        ))
    }

    /// The commit sha a branch points at, or `None` when the branch does not
    /// exist. The absence is a normal answer here — it is how a caller decides
    /// whether to create the branch — so it is not an error.
    async fn branch_head(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
    ) -> anyhow::Result<Option<String>> {
        let _ = (auth, repo_full_path, branch);
        Err(anyhow::anyhow!(
            "{} cannot look up branches through this connection",
            self.display_name()
        ))
    }

    /// The branches whose names start with `prefix` (`product/`), each with
    /// the commit it points at.
    async fn branches_with_prefix(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        prefix: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let _ = (auth, repo_full_path, prefix);
        Err(anyhow::anyhow!(
            "{} cannot list branches through this connection",
            self.display_name()
        ))
    }

    /// Create a repository: under organization `owner` when `is_org`,
    /// otherwise under the connection's own account, with a first commit so a
    /// base branch exists. Defaulted to an error.
    async fn create_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        let _ = (auth, owner, is_org, name, private);
        Err(anyhow::anyhow!(
            "{} cannot create repositories through this connection",
            self.display_name()
        ))
    }

    /// CI runs in one repository, newest first: `page` of `per_page`
    /// (1-based), of one workflow when `workflow` names its id, else of all.
    /// Defaulted to empty so a driver without CI contributes no runs.
    async fn list_workflow_runs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: Option<i64>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteWorkflowRun>> {
        let _ = (auth, repo_full_path, workflow, page, per_page);
        Ok(Vec::new())
    }

    /// The jobs of one CI run's latest attempt, by the provider's run id.
    /// Defaulted to empty so a driver without CI contributes no jobs.
    async fn list_workflow_jobs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        run_id: i64,
    ) -> anyhow::Result<Vec<RemoteWorkflowJob>> {
        let _ = (auth, repo_full_path, run_id);
        Ok(Vec::new())
    }

    async fn workflow_job_log(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        job_id: i64,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path, job_id);
        Err(anyhow::anyhow!(
            "{} cannot read CI job logs through this connection",
            self.display_name()
        ))
    }

    /// The files CI runs kept in one repository, newest first: `page` of
    /// `per_page` (1-based). Defaulted to empty so a driver without CI
    /// contributes none.
    async fn list_build_artifacts(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteBuildArtifact>> {
        let _ = (auth, repo_full_path, page, per_page);
        Ok(Vec::new())
    }

    /// A short-lived link that downloads `target` without any credential:
    /// the provider signs it, so the bytes go from the provider to the
    /// browser and never through Studio. Defaulted to an error.
    async fn download_link(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path, target);
        Err(anyhow::anyhow!(
            "{} cannot hand out download links through this connection",
            self.display_name()
        ))
    }

    /// The file `target` names, as a response to read or stream: what a
    /// server-side reader (a pipeline's manifest) and Studio's own download
    /// route use, for a provider whose [`Self::download_link`] may answer
    /// [`DownloadNeedsProxy`]. Defaulted to fetching the signed link, with no
    /// credential, as it is meant to be fetched.
    async fn download(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<reqwest::Response> {
        let url = self.download_link(auth, repo_full_path, target).await?;
        Ok(reqwest::get(&url).await?.error_for_status()?)
    }

    /// Create or replace one file on a branch, as a single commit.
    ///
    /// The write is a whole-file replacement, not a patch: the caller owns the
    /// content and the provider records one commit for it. `branch` is the
    /// repository's default when `None`. Existing content at `path` is
    /// overwritten — the caller decides whether that is what it wants.
    ///
    /// Defaulted to an error: writing is the one capability a connection may
    /// legitimately lack (a read-only token, a provider whose driver has not
    /// grown a write path yet), and the REST layer turns this into a clear 400
    /// rather than pretending the publish happened.
    async fn put_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: Option<&str>,
        path: &str,
        content: &str,
        message: &str,
    ) -> anyhow::Result<WrittenFile> {
        let _ = (auth, repo_full_path, branch, path, content, message);
        Err(anyhow::anyhow!(
            "{} cannot write files through this connection",
            self.display_name()
        ))
    }

    /// Start a run of `workflow` (its file name, `build.yml`, or its id) on
    /// `git_ref` (ADR-0045 phase 3). The provider queues it; the run arrives
    /// in the next sync like any other. Defaulted to an error: only a CI host
    /// has workflows, and a token may lack the right to start them.
    async fn dispatch_workflow(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: &str,
        git_ref: &str,
    ) -> anyhow::Result<()> {
        let _ = (auth, repo_full_path, workflow, git_ref);
        Err(anyhow::anyhow!(
            "{} cannot start CI workflows through this connection",
            self.display_name()
        ))
    }

    /// [`Self::create_repository`] with no first commit: an empty repository
    /// whose first push names its branches, for content that must arrive as
    /// the repository's own first commit (a vendor snapshot). Defaulted to
    /// [`Self::create_repository`]: a provider that cannot make an empty one
    /// answers a repository with a first commit, which the caller builds on.
    async fn create_empty_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        self.create_repository(auth, owner, is_org, name, private)
            .await
    }
}

/// How the core registers a kit's Git-host driver, submitted once, by the
/// core: `inventory::submit! { GitHostRegistrar { register } }`.
pub struct GitHostRegistrar {
    /// Publish the plugin's instance document and the driver under
    /// `instance_id`, for the `vendor` studio-connector selects drivers by.
    pub register:
        for<'a> fn(&'a GearCtx, &'a str, &'a str, i16, Arc<dyn GitHostDriver>) -> Registering<'a>,
}

inventory::collect!(GitHostRegistrar);

/// Register a kit's Git-host driver under its plugin's instance id, as the
/// core's own source hosts are. A build that links no core registers
/// nothing.
pub async fn register_git_host(
    ctx: &GearCtx,
    instance_id: &str,
    vendor: &str,
    priority: i16,
    driver: Arc<dyn GitHostDriver>,
) -> anyhow::Result<()> {
    match inventory::iter::<GitHostRegistrar>.into_iter().next() {
        Some(core) => (core.register)(ctx, instance_id, vendor, priority, driver).await,
        None => {
            tracing::warn!(
                instance_id,
                "no connector core in this build: Git-host driver not registered"
            );
            Ok(())
        }
    }
}
