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
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::connectors::{ConnectionAuth, ConnectorCategory, NotOwned, ProviderDriver, Registering};
use crate::references::ReferenceSyntax;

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

/// One reviewer's standing on a pull request: the last thing they said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteReview {
    pub login: String,
    /// `approved`, `changes_requested` or `commented`. An approval or a
    /// request for changes outweighs a later comment from the same person,
    /// as it does on the provider's own page.
    pub state: String,
}

/// Unresolved review conversations on one open pull request.
///
/// A review thread is not a comment: it is a chain somebody has to either
/// answer or mark resolved. A pull request with forty comments and nothing
/// unresolved is waiting on no one, and a pull request with one open thread
/// is blocked — which is why this is counted separately from
/// [`RemoteComment`] rather than derived from it.
///
/// The reviews ride on the same query: they are read for the same open pull
/// requests, and a second walk of them would double the calls for nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestThreads {
    /// The pull request's number in its repository.
    pub number: i64,
    /// Threads nobody has resolved yet.
    pub open: usize,
    /// Every thread on the pull request, resolved or not.
    pub total: usize,
    /// Each reviewer's last word, one entry per login. Empty when nobody has
    /// reviewed it.
    pub reviews: Vec<RemoteReview>,
}

/// One comment on an issue or pull request. GitHub returns comments for both
/// from a single repo-wide endpoint; `target_number` is the issue/PR number the
/// comment belongs to, so the ingest can link it to that node.
#[derive(Debug, Clone)]
pub struct RemoteComment {
    /// Provider-native id, stringified — the stable key for the GTS instance.
    pub id: String,
    /// Number of the issue/PR this comment is on.
    pub target_number: i64,
    /// Whether it is on a pull request (`Some(true)`) or an issue
    /// (`Some(false)`), for a provider that numbers the two separately
    /// (GitLab: issue 5 and merge request 5 are different items). `None`
    /// where one sequence of numbers covers both, as on GitHub.
    pub target_is_pull_request: Option<bool>,
    pub author: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// A commit status to set: what a check says on a pull request's head.
#[derive(Debug, Clone)]
pub struct CommitStatus {
    pub state: String,
    pub context: String,
    pub description: String,
    pub target_url: Option<String>,
}

/// One commit in a repository.
#[derive(Debug, Clone)]
pub struct RemoteCommit {
    /// Full commit sha — the stable key (content-addressed).
    pub sha: String,
    pub message: Option<String>,
    /// Author login, when the provider maps the commit to an account.
    pub author: Option<String>,
    /// Author display name from the commit metadata.
    pub author_name: Option<String>,
    pub url: Option<String>,
    /// Authored-at RFC 3339 timestamp from the commit metadata.
    pub created_at: Option<String>,
    /// Committed-at RFC 3339 timestamp: when the commit landed, which a
    /// rebase or a squash moves and the authored date does not.
    pub committed_at: Option<String>,
}

/// A release of a repository: a tag with notes and the files attached to it.
#[derive(Debug, Clone, Default)]
pub struct RemoteRelease {
    pub id: i64,
    pub tag: String,
    pub name: Option<String>,
    pub draft: bool,
    pub prerelease: bool,
    pub url: Option<String>,
    pub created_at: Option<String>,
    pub published_at: Option<String>,
    pub assets: Vec<RemoteReleaseAsset>,
}

/// A file attached to a [`RemoteRelease`].
#[derive(Debug, Clone, Default)]
pub struct RemoteReleaseAsset {
    pub id: i64,
    pub name: String,
    pub size: Option<i64>,
    pub content_type: Option<String>,
    pub download_count: Option<i64>,
}

/// One CI workflow of a repository: what the sync reads its runs by. Its
/// name comes with every run.
#[derive(Debug, Clone, Default)]
pub struct RemoteWorkflow {
    pub id: i64,
    /// `active`, or why it does not run (`disabled_manually`, …).
    pub state: Option<String>,
}

/* ── A source host's driver ── */

/// A kit's driver of a source host: a [`ProviderDriver`] that also reaches
/// repositories. What studio-connector asks of it beside the test; each
/// method's default is the one the core gives its own drivers.
#[async_trait]
pub trait GitHostDriver: ProviderDriver {
    fn review_host(&self) -> Option<&dyn crate::pull::ReviewHost> {
        None
    }

    fn supports_pull_requests(&self) -> bool {
        false
    }

    /// Whether [`Self::read_file`] and [`Self::read_file_bytes`] do
    /// anything but refuse: a repository's files can be read through it (a
    /// kit's shelf, a passport). Asked before offering the host for such a
    /// read.
    fn reads_files(&self) -> bool {
        false
    }
    async fn open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<crate::repositories::OpenedPullRequest> {
        let _ = (auth, repo, head, base, title, body);
        anyhow::bail!("operation unsupported by this Git host")
    }
    async fn find_open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<crate::repositories::OpenedPullRequest>> {
        let _ = (auth, repo, head, base);
        Ok(None)
    }
    async fn create_issue(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<crate::repositories::CreatedIssue> {
        let _ = (auth, repo, title, body, assignees);
        anyhow::bail!("operation unsupported by this Git host")
    }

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

    /* What a sync of a project's repositories reads (#1201): the sync moved
    into the Project Git kit's crate, and reads every source host, the core's
    own and a kit's, through this trait. Each default is the driver
    contract's. */

    /// How this provider's text names a work item or a change request, for
    /// the one resolver of references (ADR-0047 §3). Every git host Studio
    /// knows writes `#42`, `group/repo#42` and links.
    fn reference_syntax(&self) -> ReferenceSyntax {
        match self.category() {
            ConnectorCategory::SourceCode => ReferenceSyntax::Numbered,
            _ => ReferenceSyntax::None,
        }
    }

    /// One page of [`Self::list_issues`], and whether the provider had
    /// anything on that page at all: GitHub's issue listing holds pull
    /// requests too, which the driver drops, so a page of nothing but pull
    /// requests answers no issues although the listing goes on.
    async fn list_issue_page(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<(Vec<RemoteIssue>, bool)> {
        let issues = self
            .list_issues(auth, repo_full_path, since, page, per_page)
            .await?;
        let more = !issues.is_empty();
        Ok((issues, more))
    }

    /// The file paths one pull/merge request changed. Defaulted to empty
    /// (not an error): a driver that cannot answer leaves those links unbuilt.
    async fn pull_request_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        number: i64,
    ) -> anyhow::Result<Vec<String>> {
        let _ = (auth, repo_full_path, number);
        Ok(Vec::new())
    }

    /// How many reads about single items of one repository a sync may keep
    /// in flight at once. One by default.
    fn item_read_concurrency(&self) -> usize {
        1
    }

    /// Whether this provider's comments are read item by item
    /// ([`Self::list_item_comments`]) rather than as one repository-wide
    /// listing ([`Self::list_comments`]).
    fn comments_per_item(&self) -> bool {
        false
    }

    /// The comments on one issue (`is_pull_request` false) or pull request,
    /// for a driver whose [`Self::comments_per_item`] is true. Defaulted to
    /// none.
    async fn list_item_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        is_pull_request: bool,
        number: i64,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        let _ = (auth, repo_full_path, since, is_pull_request, number);
        Ok(Vec::new())
    }

    /// Comments on issues and pull requests in one repository, `since` (RFC
    /// 3339) on, one 1-based `page` of `per_page`. Defaulted to empty.
    async fn list_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Ok(Vec::new())
    }

    /// Commits in one repository, paged as [`Self::list_issues`]. Defaulted
    /// to empty.
    async fn list_commits(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteCommit>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Ok(Vec::new())
    }

    /// The CI workflows of one repository. Defaulted to empty.
    async fn list_workflows(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<RemoteWorkflow>> {
        let _ = (auth, repo_full_path);
        Ok(Vec::new())
    }

    /// One repository's releases with their assets, newest first, one
    /// 1-based `page` of `per_page`. Defaulted to empty.
    async fn list_releases(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteRelease>> {
        let _ = (auth, repo_full_path, page, per_page);
        Ok(Vec::new())
    }

    /// The unresolved review threads of up to `max_pulls` open pull
    /// requests. `None` when the provider cannot say (the default).
    async fn open_review_threads(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        max_pulls: u32,
    ) -> anyhow::Result<Option<Vec<PullRequestThreads>>> {
        let _ = (auth, repo_full_path, max_pulls);
        Ok(None)
    }

    /* What the documents gear asks of a host (#1201): a document's review
    threads and a pull request's documents, read in one request, and its
    check said on the pull request. */

    /// One GraphQL request, answered as the provider sent it. The reply's
    /// `errors` are the caller's to read: GraphQL answers 200 with them, and
    /// only the caller knows which ones mean "ask another way". Defaulted to
    /// an error for a provider without GraphQL.
    async fn graphql(
        &self,
        auth: &ConnectionAuth,
        body: &serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        let _ = (auth, body);
        Err(anyhow::anyhow!(
            "{} has no GraphQL API",
            self.display_name()
        ))
    }

    /// Set a commit status on `sha`: `state` is `success`, `failure`,
    /// `pending` or `error`; `context` names the check, `description` is at
    /// most 140 characters. Defaulted to an error: not every host has
    /// statuses, and not every connection may write them.
    async fn set_commit_status(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        sha: &str,
        status: &CommitStatus,
    ) -> anyhow::Result<()> {
        let _ = (auth, repo_full_path, sha, status);
        Err(anyhow::anyhow!(
            "{} cannot set commit statuses through this connection",
            self.display_name()
        ))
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

/* ── The source hosts a sync reads through ── */

/// Every source host's driver and the connections a sync reads through, as
/// the core's studio-connector keeps them: published on the ClientHub by the
/// core, read by the sync in the Project Git kit's crate (#1201). Each
/// driver is the core's own or a kit's ([`register_git_host`]), the same to
/// a reader.
#[async_trait]
pub trait SourceHosts: Send + Sync + 'static {
    /// Every source host's driver this build links, resolved when asked.
    fn drivers(&self) -> Vec<Arc<dyn GitHostDriver>>;

    /// Whether `scope` may use the `provider` connection `connection_id`
    /// names (or the default one when it names none), found from `tenant`:
    /// only one held by `scope`'s organization, one of its workspaces or one
    /// of its projects.
    async fn ensure_owned(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Result<(), NotOwned>;

    /// The same rule for a use that names a token rather than a connection:
    /// `caller` may act for `tenant`, and the connection holding
    /// `secret_ref`, found from `tenant`, is held within `tenant`'s
    /// organization. `Ok(None)` when no connection reachable from `tenant`
    /// holds that reference.
    async fn ensure_secret_owned(
        &self,
        ctx: &SecurityContext,
        caller: Uuid,
        tenant: Uuid,
        secret_ref: &str,
    ) -> Result<Option<Uuid>, NotOwned>;

    /// Whether the connection holding `secret_ref`, found from `tenant`,
    /// reads with the platform's own token (its `platform_auth` option)
    /// rather than the one it keeps.
    async fn platform_auth(&self, ctx: &SecurityContext, tenant: Uuid, secret_ref: &str) -> bool;

    /// The `provider` connection `connection_id` names, else the tenant's
    /// default one, read as `ctx` from `tenant`: its driver and credential,
    /// or why it cannot be used.
    async fn open(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> anyhow::Result<(Arc<dyn GitHostDriver>, ConnectionAuth)>;
}
