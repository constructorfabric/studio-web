//! GitHub driver (github.com and GitHub Enterprise Server).

use async_trait::async_trait;
use serde::Deserialize;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use super::references::NumberRef;

use super::driver::{
    ConnectionAuth, ConnectorCategory, ConnectorDriver, Contributor, CreatedRepository,
    DownloadTarget, DriverIdentity, FileToWrite, OpenedPullRequest, PullRequestThreads,
    RemoteBuildArtifact, RemoteComment, RemoteCommit, RemoteFile, RemoteFileList, RemoteFileText,
    RemoteIssue, RemotePullRequest, RemoteRelease, RemoteReleaseAsset, RemoteRepo, RemoteReview,
    RemoteWorkflow, RemoteWorkflowJob, RemoteWorkflowRun, RepoTree, RepoTreeEntry, WrittenFile,
};

pub struct GitHubDriver {
    http: reqwest::Client,
}

impl GitHubDriver {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    /// The HTTP client, for the write path in `github_write.rs`.
    pub(super) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// GitHub rejects requests without a User-Agent, and pins the response
    /// shape to the Accept header.
    fn request(&self, url: &str, auth: &ConnectionAuth) -> reqwest::RequestBuilder {
        self.headers(self.http.get(url), auth)
    }

    /// The same headers on any method — the write path needs PUT.
    pub(super) fn headers(
        &self,
        rb: reqwest::RequestBuilder,
        auth: &ConnectionAuth,
    ) -> reqwest::RequestBuilder {
        let rb = rb
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "constructor-studio");
        // A public gear repository (ADR-0046) is read with no token: GitHub
        // answers an empty bearer with 401, and an anonymous request with the
        // repository.
        if auth.token.trim().is_empty() {
            rb
        } else {
            rb.header("Authorization", format!("Bearer {}", auth.token))
        }
    }
}

/// `GET/PUT /repos/{path}/contents/{path}` — the file's metadata after a write
/// (and, on the read before it, the sha the update must reference).
#[derive(Deserialize)]
struct GitHubContent {
    sha: String,
    #[serde(default)]
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct GitHubContentWrite {
    #[serde(default)]
    content: Option<GitHubContent>,
    #[serde(default)]
    commit: Option<GitHubCommitRef>,
}

#[derive(Deserialize)]
struct GitHubCommitRef {
    sha: String,
}

/// `GET /repos/{path}/git/ref/heads/{branch}` — the commit a branch points at.
#[derive(Deserialize)]
struct GitHubGitRef {
    object: GitHubCommitRef,
}

/// The slice of a pull request the publish flow reports back.
#[derive(Deserialize)]
struct GitHubPullRef {
    number: i64,
    html_url: String,
}

#[derive(Deserialize)]
struct GitHubUser {
    login: String,
    name: Option<String>,
}

#[derive(Deserialize)]
struct GitHubRepo {
    id: i64,
    name: String,
    full_name: String,
    clone_url: String,
    default_branch: Option<String>,
    description: Option<String>,
    private: bool,
}

#[derive(Deserialize)]
struct GitHubLabel {
    name: String,
}

/// `head`/`base` on a pull request carry the branch under `ref` — a Rust
/// keyword, so it is renamed on the way in.
#[derive(Deserialize)]
struct GitHubRef {
    #[serde(rename = "ref")]
    ref_name: String,
    #[serde(default)]
    sha: Option<String>,
}

#[derive(Deserialize)]
struct GitHubMilestone {
    title: String,
}

#[derive(Deserialize)]
struct GitHubIssue {
    id: i64,
    number: i64,
    title: String,
    state: String,
    #[serde(default)]
    user: Option<GitHubUser>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    labels: Vec<GitHubLabel>,
    #[serde(default)]
    milestone: Option<GitHubMilestone>,
    /// `…/repos/{owner}/{repo}/issues/{n}` of its parent, for a sub-issue.
    #[serde(default)]
    parent_issue_url: Option<String>,
    /// Present only when this "issue" is actually a pull request — GitHub's
    /// `/issues` endpoint returns both, and we drop the PRs here.
    #[serde(default)]
    pull_request: Option<serde_json::Value>,
}

/// One entry of a recursive git tree (`GET /repos/{path}/git/trees/{ref}`).
#[derive(Deserialize)]
struct GitHubTreeEntry {
    path: String,
    /// `blob` (file), `tree` (directory) or `commit` (submodule).
    #[serde(rename = "type")]
    entry_type: String,
    sha: String,
    #[serde(default)]
    size: Option<i64>,
}

#[derive(Deserialize)]
struct GitHubTree {
    #[serde(default)]
    tree: Vec<GitHubTreeEntry>,
    /// GitHub caps the tree response; when set, some entries were dropped.
    #[serde(default)]
    truncated: bool,
}

/// One row of `/repos/{path}/contributors`.
#[derive(Deserialize)]
struct GitHubContributor {
    #[serde(default)]
    login: String,
    #[serde(default)]
    contributions: i64,
}

/// One comment from `/repos/{path}/issues/{number}/comments` (an issue's, or
/// a pull request's conversation).
#[derive(Deserialize)]
struct GitHubComment {
    id: i64,
    #[serde(default)]
    user: Option<GitHubUser>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

/// The nested `commit` object inside a `/repos/{path}/commits` row.
#[derive(Deserialize)]
struct GitHubCommitAuthor {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

#[derive(Deserialize)]
struct GitHubCommitMeta {
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    author: Option<GitHubCommitAuthor>,
    #[serde(default)]
    committer: Option<GitHubCommitAuthor>,
}

impl From<GitHubCommit> for RemoteCommit {
    fn from(c: GitHubCommit) -> Self {
        let author_name = c.commit.author.as_ref().and_then(|a| a.name.clone());
        let created_at = c.commit.author.as_ref().and_then(|a| a.date.clone());
        let committed_at = c.commit.committer.as_ref().and_then(|a| a.date.clone());
        RemoteCommit {
            sha: c.sha,
            message: c.commit.message,
            author: c.author.map(|u| u.login),
            author_name,
            url: Some(c.html_url),
            created_at,
            committed_at,
        }
    }
}

/// `/repos/{path}/actions/workflows`.
#[derive(Deserialize)]
struct GitHubWorkflows {
    #[serde(default)]
    workflows: Vec<GitHubWorkflow>,
}

#[derive(Deserialize)]
struct GitHubWorkflow {
    id: i64,
    #[serde(default)]
    state: Option<String>,
}

/// `/repos/{path}/actions/runs`.
#[derive(Deserialize)]
struct GitHubRuns {
    #[serde(default)]
    workflow_runs: Vec<GitHubRun>,
}

#[derive(Deserialize)]
struct GitHubRun {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    display_title: Option<String>,
    #[serde(default)]
    event: Option<String>,
    #[serde(default)]
    head_branch: Option<String>,
    head_sha: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    actor: Option<GitHubUser>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    run_number: Option<i64>,
    #[serde(default)]
    run_attempt: Option<i64>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    run_started_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

impl From<GitHubRun> for RemoteWorkflowRun {
    fn from(r: GitHubRun) -> Self {
        RemoteWorkflowRun {
            id: r.id,
            workflow: r.name.unwrap_or_default(),
            workflow_path: r.path,
            title: r.display_title,
            event: r.event,
            branch: r.head_branch,
            sha: r.head_sha,
            status: r.status,
            conclusion: r.conclusion,
            actor: r.actor.map(|u| u.login),
            url: r.html_url,
            run_number: r.run_number,
            attempt: r.run_attempt,
            created_at: r.created_at,
            started_at: r.run_started_at,
            updated_at: r.updated_at,
        }
    }
}

/// `/repos/{path}/actions/artifacts`.
#[derive(Deserialize)]
struct GitHubArtifacts {
    #[serde(default)]
    artifacts: Vec<GitHubArtifact>,
}

#[derive(Deserialize)]
struct GitHubArtifact {
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size_in_bytes: Option<i64>,
    #[serde(default)]
    expired: bool,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    workflow_run: Option<GitHubArtifactRun>,
}

#[derive(Deserialize)]
struct GitHubArtifactRun {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    head_branch: Option<String>,
    #[serde(default)]
    head_sha: Option<String>,
}

impl From<GitHubArtifact> for RemoteBuildArtifact {
    fn from(a: GitHubArtifact) -> Self {
        let run = a.workflow_run;
        RemoteBuildArtifact {
            id: a.id,
            name: a.name,
            size_in_bytes: a.size_in_bytes,
            expired: a.expired,
            created_at: a.created_at,
            expires_at: a.expires_at,
            run_id: run.as_ref().and_then(|r| r.id),
            branch: run.as_ref().and_then(|r| r.head_branch.clone()),
            sha: run.and_then(|r| r.head_sha),
        }
    }
}

/// `/repos/{path}/releases`.
#[derive(Deserialize)]
struct GitHubRelease {
    id: i64,
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

#[derive(Deserialize)]
struct GitHubReleaseAsset {
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: Option<i64>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    download_count: Option<i64>,
}

impl From<GitHubRelease> for RemoteRelease {
    fn from(r: GitHubRelease) -> Self {
        RemoteRelease {
            id: r.id,
            tag: r.tag_name,
            name: r.name.filter(|n| !n.trim().is_empty()),
            draft: r.draft,
            prerelease: r.prerelease,
            url: r.html_url,
            created_at: r.created_at,
            published_at: r.published_at,
            assets: r
                .assets
                .into_iter()
                .map(|a| RemoteReleaseAsset {
                    id: a.id,
                    name: a.name,
                    size: a.size,
                    content_type: a.content_type,
                    download_count: a.download_count,
                })
                .collect(),
        }
    }
}

/// The API path that answers a download of `target` with a redirect to a
/// signed link. A release asset redirects only when asked for its bytes
/// (`Accept: application/octet-stream`); otherwise it answers its metadata.
fn download_path(target: DownloadTarget) -> (String, &'static str) {
    match target {
        DownloadTarget::BuildArtifact(id) => (
            format!("actions/artifacts/{id}/zip"),
            "application/vnd.github+json",
        ),
        DownloadTarget::ReleaseAsset(id) => {
            (format!("releases/assets/{id}"), "application/octet-stream")
        }
    }
}

/// `/repos/{path}/actions/runs/{id}/jobs`: the latest attempt's jobs.
#[derive(Deserialize)]
struct GitHubJobs {
    #[serde(default)]
    jobs: Vec<GitHubJob>,
}

#[derive(Deserialize)]
struct GitHubJob {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    steps: Vec<GitHubStep>,
}

#[derive(Deserialize)]
struct GitHubStep {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    number: Option<i64>,
}

impl From<GitHubJob> for RemoteWorkflowJob {
    fn from(j: GitHubJob) -> Self {
        let mut steps = j.steps;
        steps.sort_by_key(|s| s.number);
        let failed_step = steps
            .into_iter()
            .find(|s| s.conclusion.as_deref() == Some("failure"))
            .and_then(|s| s.name);
        RemoteWorkflowJob {
            id: j.id,
            name: j.name.unwrap_or_default(),
            status: j.status,
            conclusion: j.conclusion,
            failed_step,
            started_at: j.started_at,
            completed_at: j.completed_at,
            url: j.html_url,
        }
    }
}

/// One row of `/repos/{path}/tags`.
#[derive(Deserialize)]
struct GitHubTag {
    name: String,
}

/// `GET /repos/{path}/contents/{file}` for a file: the body base64-encoded,
/// unless the file is over 1 MB, when `content` is empty and the raw media
/// type has to be asked for.
#[derive(Deserialize)]
struct GitHubFileContent {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    encoding: Option<String>,
    #[serde(default)]
    sha: Option<String>,
}

/// The text of a contents-API answer, or `None` when it carries no inline
/// body (a file over 1 MB). A directory, or a body that is not UTF-8 text, is
/// an error.
pub(super) fn decode_file_content(
    body: &serde_json::Value,
) -> anyhow::Result<Option<RemoteFileText>> {
    if body.is_array() {
        anyhow::bail!("that path is a directory, not a file");
    }
    let file: GitHubFileContent = serde_json::from_value(body.clone())?;
    if file.kind.as_deref().is_some_and(|k| k != "file") {
        anyhow::bail!("that path is not a file");
    }
    let Some(encoded) = file.content.filter(|c| !c.is_empty()) else {
        return Ok(None);
    };
    if file.encoding.as_deref().unwrap_or("base64") != "base64" {
        return Ok(None);
    }
    // GitHub wraps base64 at 60 columns.
    let compact: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = BASE64
        .decode(compact)
        .map_err(|e| anyhow::anyhow!("the file's content is not base64: {e}"))?;
    let text =
        String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("the file is not UTF-8 text"))?;
    Ok(Some(RemoteFileText {
        text,
        sha: file.sha,
    }))
}

/// One row of `/repos/{path}/commits`.
#[derive(Deserialize)]
struct GitHubCommit {
    sha: String,
    html_url: String,
    commit: GitHubCommitMeta,
    /// The account GitHub matched the commit to (may be null for unmatched).
    #[serde(default)]
    author: Option<GitHubUser>,
}

#[derive(Deserialize)]
struct GitHubPull {
    id: i64,
    number: i64,
    title: String,
    state: String,
    #[serde(default)]
    user: Option<GitHubUser>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    head: Option<GitHubRef>,
    #[serde(default)]
    base: Option<GitHubRef>,
    #[serde(default)]
    merged_at: Option<String>,
    /// For an open pull request, GitHub's trial merge; the merge itself only
    /// once `merged_at` is set.
    #[serde(default)]
    merge_commit_sha: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    draft: Option<bool>,
    /// Who still owes a review. The listing carries it, so it costs no call.
    #[serde(default)]
    requested_reviewers: Vec<GitHubUser>,
    #[serde(default)]
    requested_teams: Vec<GitHubTeam>,
    #[serde(default)]
    assignees: Vec<GitHubUser>,
}

/// A team asked to review a pull request.
#[derive(Deserialize)]
struct GitHubTeam {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
}

/// How many open pull requests one GraphQL page asks about.
///
/// The query's cost is roughly `pulls × threads`, so a page of 100 pull
/// requests each asking for 100 threads is 10,000 nodes in one request —
/// under GitHub's limit, but a lot to lose to one timeout. Fifty keeps a page
/// cheap enough to retry and still walks a busy repository in a few calls.
const THREAD_PAGE: u32 = 50;

/// Unresolved review threads on the open pull requests of one repository,
/// and where each reviewer stands.
///
/// `$after` pages; `reviewThreads` is capped at 100 per pull request, and
/// `totalCount` is asked for alongside so the caller can tell a pull request
/// whose threads were all read from one whose tail was cut off.
///
/// The reviews are two lists because neither says everything.
/// `latestOpinionatedReviews` is each person's last approval or request for
/// changes, and survives a later comment from them; `latestReviews` is each
/// person's last review of any kind, which is the only place a reviewer who
/// only ever commented appears. The REST API has neither: it would be one
/// more call per pull request.
const OPEN_THREADS_QUERY: &str = r"
query($owner:String!,$name:String!,$pulls:Int!,$after:String){
  repository(owner:$owner,name:$name){
    pullRequests(states:OPEN,first:$pulls,after:$after,orderBy:{field:UPDATED_AT,direction:DESC}){
      pageInfo{hasNextPage endCursor}
      nodes{
        number
        author{login}
        reviewThreads(first:100){totalCount nodes{isResolved}}
        latestOpinionatedReviews(first:50){nodes{author{login} state}}
        latestReviews(first:50){nodes{author{login} state}}
      }
    }
  }
}";

/// The GraphQL endpoint for an installation, given its REST root.
///
/// github.com serves the two side by side (`https://api.github.com/graphql`).
/// Enterprise Server puts REST under `/api/v3` and GraphQL *beside* it at
/// `/api/graphql` — not under it — so the version segment is dropped rather
/// than appended to.
pub(crate) fn graphql_url(root: &str) -> String {
    match root.strip_suffix("/api/v3") {
        Some(host) => format!("{host}/api/graphql"),
        None => format!("{root}/graphql"),
    }
}

/// GraphQL answers 200 with an `errors` array, so the HTTP status alone never
/// says whether a query worked.
#[derive(Deserialize)]
// `#[serde(default)]` on `data` would otherwise make the derive demand
// `T: Default`, which the payload types have no reason to implement.
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct GraphQlReply<T> {
    #[serde(default = "Option::default")]
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphQlError>,
}

#[derive(Deserialize)]
struct GraphQlError {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct ThreadsData {
    #[serde(default)]
    repository: Option<ThreadsRepo>,
}

#[derive(Deserialize)]
struct ThreadsRepo {
    #[serde(rename = "pullRequests")]
    pull_requests: ThreadsPage,
}

#[derive(Deserialize)]
struct ThreadsPage {
    #[serde(rename = "pageInfo")]
    page_info: ThreadsPageInfo,
    #[serde(default)]
    nodes: Vec<ThreadsPull>,
}

#[derive(Deserialize)]
struct ThreadsPageInfo {
    #[serde(rename = "hasNextPage", default)]
    has_next_page: bool,
    #[serde(rename = "endCursor", default)]
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
struct ThreadsPull {
    number: i64,
    #[serde(default)]
    author: Option<GraphQlActor>,
    #[serde(rename = "reviewThreads")]
    review_threads: ReviewThreads,
    #[serde(rename = "latestOpinionatedReviews", default)]
    opinionated: Option<ReviewList>,
    #[serde(rename = "latestReviews", default)]
    latest: Option<ReviewList>,
}

/// An author as GraphQL gives it: `null` for an account that was deleted.
#[derive(Deserialize)]
struct GraphQlActor {
    login: String,
}

#[derive(Deserialize, Default)]
struct ReviewList {
    #[serde(default)]
    nodes: Vec<ReviewNode>,
}

#[derive(Deserialize)]
struct ReviewNode {
    #[serde(default)]
    author: Option<GraphQlActor>,
    #[serde(default)]
    state: String,
}

/// Each reviewer's last word on one pull request, from the two review lists
/// [`OPEN_THREADS_QUERY`] reads.
///
/// An approval or a request for changes is what a reviewer last *decided*,
/// and a comment after it does not undo it — GitHub's own page reads it the
/// same way. A dismissed review decided nothing any more, so it falls through
/// to whatever else that person said. A pending review is a draft only its
/// writer can see. The author's own reviews are left out: answering your own
/// pull request is not reviewing it.
fn fold_reviews(
    author: Option<&str>,
    opinionated: &[ReviewNode],
    latest: &[ReviewNode],
) -> Vec<RemoteReview> {
    let mut by_login: std::collections::BTreeMap<String, &'static str> =
        std::collections::BTreeMap::new();
    let login_of = |node: &ReviewNode| {
        node.author
            .as_ref()
            .map(|a| a.login.trim().to_owned())
            .filter(|login| !login.is_empty())
            .filter(|login| author.is_none_or(|a| !a.eq_ignore_ascii_case(login)))
    };
    for node in opinionated {
        let state = match node.state.as_str() {
            "APPROVED" => "approved",
            "CHANGES_REQUESTED" => "changes_requested",
            _ => continue,
        };
        if let Some(login) = login_of(node) {
            by_login.insert(login, state);
        }
    }
    for node in latest {
        if !matches!(node.state.as_str(), "COMMENTED" | "DISMISSED") {
            continue;
        }
        if let Some(login) = login_of(node) {
            by_login.entry(login).or_insert("commented");
        }
    }
    by_login
        .into_iter()
        .map(|(login, state)| RemoteReview {
            login,
            state: state.to_owned(),
        })
        .collect()
}

#[derive(Deserialize)]
struct ReviewThreads {
    #[serde(rename = "totalCount", default)]
    total_count: usize,
    #[serde(default)]
    nodes: Vec<ReviewThread>,
}

#[derive(Deserialize)]
struct ReviewThread {
    #[serde(rename = "isResolved", default)]
    is_resolved: bool,
}

fn check_platform_auth_option(
    options: &std::collections::BTreeMap<String, String>,
) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
    options
        .iter()
        .map(|(k, v)| match (k.as_str(), v.as_str()) {
            (super::driver::OPTION_PLATFORM_AUTH, "true" | "false") => Ok((k.clone(), v.clone())),
            _ => Err(anyhow::anyhow!(
                "a GitHub connection takes only `{}`: true | false (`{k}` = `{v}` was given)",
                super::driver::OPTION_PLATFORM_AUTH
            )),
        })
        .collect()
}

#[async_trait]
impl studio_kit_ports::pull::ReviewHost for GitHubDriver {
    fn format(&self) -> studio_kit_ports::pull::Format {
        studio_kit_ports::pull::Format::Pull
    }
    fn request_for(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        method: reqwest::Method,
        path: &str,
    ) -> anyhow::Result<reqwest::RequestBuilder> {
        anyhow::ensure!(
            repo.split('/').count() == 2
                && repo.split('/').all(|s| !s.is_empty()
                    && s != "."
                    && s != ".."
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))),
            "invalid repository"
        );
        Ok(self.headers(
            self.http
                .request(method, format!("{}/repos/{repo}{path}", auth.root())),
            auth,
        ))
    }
}

#[async_trait::async_trait]
impl ConnectorDriver for GitHubDriver {
    fn review_host(&self) -> Option<&dyn studio_kit_ports::pull::ReviewHost> {
        Some(self)
    }

    fn provider(&self) -> &'static str {
        "github"
    }

    fn display_name(&self) -> &'static str {
        "GitHub"
    }

    fn default_base_url(&self) -> &'static str {
        "https://api.github.com"
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::SourceCode
    }

    fn credential_hint(&self) -> &'static str {
        "ghp_…"
    }

    fn check_options(
        &self,
        _base_url: &str,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        check_platform_auth_option(options)
    }

    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        let url = format!("{}/user", auth.root());
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let user: GitHubUser = res.json().await?;
        Ok(DriverIdentity {
            avatar_url: None,
            checks: Vec::new(),
            account: user.login,
            display_name: user.name,
        })
    }

    async fn list_repositories(
        &self,
        auth: &ConnectionAuth,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteRepo>> {
        // `/user/repos` has no server-side repo search, so we page through the
        // account's repositories (100 per request, GitHub's max) and filter
        // locally. With a search we must scan every page; without one the
        // `sort=updated` order means the first `limit` rows are already the
        // answer, so we stop as soon as we hold them. `MAX_PAGES` bounds the
        // walk for accounts with very many repos (we log and return what we got).
        const PER_PAGE: u32 = 100;
        const MAX_PAGES: u32 = 20;
        let needle = search
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        let want = limit.max(1) as usize;
        let mut out: Vec<RemoteRepo> = Vec::new();
        for page in 1..=MAX_PAGES {
            let url = format!(
                "{}/user/repos?sort=updated&per_page={PER_PAGE}&page={page}",
                auth.root(),
            );
            let res = self.request(&url, auth).send().await?;
            let status = res.status();
            if !status.is_success() {
                let body = res.text().await.unwrap_or_default();
                anyhow::bail!(
                    "GitHub {status}: {}",
                    body.chars().take(200).collect::<String>()
                );
            }
            let repos: Vec<GitHubRepo> = res.json().await?;
            let full_page = repos.len() == PER_PAGE as usize;
            out.extend(
                repos
                    .into_iter()
                    .filter(|r| {
                        needle
                            .as_ref()
                            .is_none_or(|n| r.full_name.to_lowercase().contains(n))
                    })
                    .map(|r| RemoteRepo {
                        id: r.id.to_string(),
                        name: r.name,
                        full_path: r.full_name,
                        clone_url: r.clone_url,
                        default_branch: r.default_branch,
                        description: r.description,
                        visibility: Some(if r.private { "private" } else { "public" }.to_string()),
                    }),
            );
            // Stop at the last page, or (no search) once we already hold the
            // most-recent `limit` repositories.
            if !full_page || (needle.is_none() && out.len() >= want) {
                break;
            }
            if page == MAX_PAGES {
                tracing::warn!(
                    max_pages = MAX_PAGES,
                    "github: repository listing hit the {}-repo scan cap; returning what was scanned",
                    MAX_PAGES * PER_PAGE
                );
            }
        }
        out.truncate(want);
        Ok(out)
    }

    async fn list_issues(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteIssue>> {
        Ok(self
            .list_issue_page(auth, repo_full_path, since, page, per_page)
            .await?
            .0)
    }

    async fn list_issue_page(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<(Vec<RemoteIssue>, bool)> {
        // /issues returns both issues and PRs; a PR carries a `pull_request`
        // object, which we drop so this endpoint means issues only. Whether
        // the page held anything is answered apart: a page of nothing but
        // PRs is not the end of the listing. Newest created first: a
        // creation time never moves, so a page boundary stays put while a
        // sync walks the listing and a stopped walk goes on from its page
        // (`artifact_ingest::listing_cursor`).
        let mut url = format!(
            "{}/repos/{repo_full_path}/issues?state=all&sort=created&direction=desc&per_page={}&page={}",
            auth.root(),
            per_page.clamp(1, 100),
            page.max(1),
        );
        if let Some(since) = since.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&since=");
            url.push_str(since);
        }
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let issues: Vec<GitHubIssue> = res.json().await?;
        let more = !issues.is_empty();
        let issues = issues
            .into_iter()
            .filter(|i| i.pull_request.is_none())
            .map(|i| RemoteIssue {
                id: i.id.to_string(),
                number: i.number,
                title: i.title,
                state: i.state,
                author: i.user.map(|u| u.login),
                body: i.body,
                url: Some(i.html_url),
                created_at: i.created_at,
                updated_at: i.updated_at,
                labels: i.labels.into_iter().map(|l| l.name).collect(),
                parent: i.parent_issue_url.as_deref().and_then(api_issue_ref),
                iteration: i.milestone.map(|m| m.title),
            })
            .collect();
        Ok((issues, more))
    }

    async fn list_pull_requests(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemotePullRequest>> {
        // /pulls has no `since` filter: every pull request is listed. Newest
        // created first, as the issues: a page boundary stays put while a
        // sync walks it (`artifact_ingest::listing_cursor`).
        let _ = since;
        let url = format!(
            "{}/repos/{repo_full_path}/pulls?state=all&sort=created&direction=desc&per_page={}&page={}",
            auth.root(),
            per_page.clamp(1, 100),
            page.max(1),
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let pulls: Vec<GitHubPull> = res.json().await?;
        Ok(pulls
            .into_iter()
            .map(|p| {
                let merged = p.merged_at.is_some();
                let head_sha = p.head.as_ref().and_then(|r| r.sha.clone());
                RemotePullRequest {
                    id: p.id.to_string(),
                    number: p.number,
                    title: p.title,
                    state: if merged {
                        "merged".to_string()
                    } else {
                        p.state
                    },
                    author: p.user.map(|u| u.login),
                    body: p.body,
                    url: Some(p.html_url),
                    source_branch: p.head.map(|r| r.ref_name),
                    target_branch: p.base.map(|r| r.ref_name),
                    merged,
                    created_at: p.created_at,
                    updated_at: p.updated_at,
                    draft: p.draft,
                    requested_reviewers: p
                        .requested_reviewers
                        .into_iter()
                        .map(|u| u.login)
                        .collect(),
                    requested_teams: p
                        .requested_teams
                        .into_iter()
                        .filter_map(|t| t.name.or(t.slug))
                        .collect(),
                    assignees: p.assignees.into_iter().map(|u| u.login).collect(),
                    head_sha,
                    merge_sha: p.merge_commit_sha.filter(|_| merged),
                }
            })
            .collect())
    }

    async fn pull_request_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        number: i64,
    ) -> anyhow::Result<Vec<String>> {
        #[derive(serde::Deserialize)]
        struct PrFile {
            filename: String,
        }
        // Best-effort and paged: a non-2xx (e.g. a huge diff GitHub declines to
        // list) just stops the walk, so the sync keeps whatever links it got.
        // Thirty pages is GitHub's own end: this listing stops at 3,000 files
        // whatever is asked, so a page past it would only come back empty.
        let mut out: Vec<String> = Vec::new();
        for page in 1..=30u32 {
            let url = format!(
                "{}/repos/{repo_full_path}/pulls/{number}/files?per_page=100&page={page}",
                auth.root()
            );
            let res = self.request(&url, auth).send().await?;
            if !res.status().is_success() {
                break;
            }
            let files: Vec<PrFile> = res.json().await?;
            let n = files.len();
            out.extend(files.into_iter().map(|f| f.filename));
            if n < 100 {
                break;
            }
        }
        Ok(out)
    }

    fn comments_per_item(&self) -> bool {
        // Read per item, as GitLab's are, so a sync carries the items whose
        // comments it read at their current state and reads only the ones
        // that moved (`artifact_ingest::item_comments`). The repository-wide
        // `/issues/comments` listing had no such cursor: a sync without
        // `since` walked every comment of the repository again.
        true
    }

    async fn list_item_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        is_pull_request: bool,
        number: i64,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        // A pull request is an issue to this endpoint: its conversation
        // comments are listed here too. Every page, oldest first; nothing
        // caps it. An item GitHub no longer has (404, 410) reads as none.
        const PER_PAGE: usize = 100;
        let since = since.map(str::trim).filter(|s| !s.is_empty());
        let mut out: Vec<RemoteComment> = Vec::new();
        let mut last_first: Option<i64> = None;
        for page in 1u32.. {
            let mut url = format!(
                "{}/repos/{repo_full_path}/issues/{number}/comments?per_page={PER_PAGE}&page={page}",
                auth.root(),
            );
            if let Some(s) = since {
                url.push_str("&since=");
                url.push_str(s);
            }
            let res = self.request(&url, auth).send().await?;
            let status = res.status();
            if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
                return Ok(Vec::new());
            }
            if !status.is_success() {
                let body = res.text().await.unwrap_or_default();
                anyhow::bail!(
                    "GitHub {status}: {}",
                    body.chars().take(200).collect::<String>()
                );
            }
            let comments: Vec<GitHubComment> = res.json().await?;
            let n = comments.len();
            // A host answering the same page again would never end.
            let first = comments.first().map(|c| c.id);
            if first.is_some() && first == last_first {
                tracing::error!(
                    repo = repo_full_path,
                    number,
                    page,
                    "github: comment pages repeat -- this item's comments are partial"
                );
                break;
            }
            last_first = first;
            out.extend(comments.into_iter().map(|c| RemoteComment {
                id: c.id.to_string(),
                target_number: number,
                target_is_pull_request: Some(is_pull_request),
                author: c.user.map(|u| u.login),
                body: c.body,
                url: Some(c.html_url),
                created_at: c.created_at,
                updated_at: c.updated_at,
            }));
            if n < PER_PAGE {
                break;
            }
        }
        Ok(out)
    }

    async fn list_commits(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteCommit>> {
        let mut url = format!(
            "{}/repos/{repo_full_path}/commits?per_page={}&page={}",
            auth.root(),
            per_page.clamp(1, 100),
            page.max(1),
        );
        if let Some(s) = since.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&since=");
            url.push_str(s);
        }
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let commits: Vec<GitHubCommit> = res.json().await?;
        Ok(commits.into_iter().map(RemoteCommit::from).collect())
    }

    async fn list_workflows(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<RemoteWorkflow>> {
        let url = format!(
            "{}/repos/{repo_full_path}/actions/workflows?per_page=100",
            auth.root()
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let listed: GitHubWorkflows = res.json().await?;
        Ok(listed
            .workflows
            .into_iter()
            .map(|w| RemoteWorkflow {
                id: w.id,
                state: w.state,
            })
            .collect())
    }

    async fn list_workflow_runs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: Option<i64>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteWorkflowRun>> {
        let runs = match workflow {
            Some(id) => format!("actions/workflows/{id}/runs"),
            None => "actions/runs".to_owned(),
        };
        let url = format!(
            "{}/repos/{repo_full_path}/{runs}?per_page={}&page={}",
            auth.root(),
            per_page.clamp(1, 100),
            page.max(1),
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let runs: GitHubRuns = res.json().await?;
        Ok(runs
            .workflow_runs
            .into_iter()
            .map(RemoteWorkflowRun::from)
            .collect())
    }

    async fn list_build_artifacts(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteBuildArtifact>> {
        let url = format!(
            "{}/repos/{repo_full_path}/actions/artifacts?per_page={}&page={}",
            auth.root(),
            per_page.clamp(1, 100),
            page.max(1),
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let listed: GitHubArtifacts = res.json().await?;
        Ok(listed
            .artifacts
            .into_iter()
            .map(RemoteBuildArtifact::from)
            .collect())
    }

    async fn list_releases(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteRelease>> {
        let url = format!(
            "{}/repos/{repo_full_path}/releases?per_page={}&page={}",
            auth.root(),
            per_page.clamp(1, 100),
            page.max(1),
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let listed: Vec<GitHubRelease> = res.json().await?;
        Ok(listed.into_iter().map(RemoteRelease::from).collect())
    }

    /// GitHub answers both downloads with a 302 to a signed link that lives
    /// about a minute. The request goes out on a client that does not follow
    /// it -- following would pull the file through this pod -- and the
    /// `Location` is the answer.
    async fn download_link(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<String> {
        let (path, accept) = download_path(target);
        let url = format!("{}/repos/{repo_full_path}/{path}", auth.root());
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        // Not `headers()`: a request builder appends headers, and a second
        // Accept beside the JSON one makes GitHub answer an asset's metadata.
        let mut rb = client
            .get(&url)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "constructor-studio");
        if !auth.token.trim().is_empty() {
            rb = rb.header("Authorization", format!("Bearer {}", auth.token));
        }
        let res = rb.send().await?;
        let status = res.status();
        if status.is_redirection()
            && let Some(location) = res
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
        {
            return Ok(location.to_owned());
        }
        let body = res.text().await.unwrap_or_default();
        anyhow::bail!(
            "GitHub {status} for a download link to {repo_full_path}/{path}: {}",
            body.chars().take(200).collect::<String>()
        )
    }

    async fn list_workflow_jobs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        run_id: i64,
    ) -> anyhow::Result<Vec<RemoteWorkflowJob>> {
        // One page of 100: a workflow with more jobs than that is a matrix
        // nobody reads job by job.
        let url = format!(
            "{}/repos/{repo_full_path}/actions/runs/{run_id}/jobs?per_page=100",
            auth.root(),
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let jobs: GitHubJobs = res.json().await?;
        Ok(jobs.jobs.into_iter().map(RemoteWorkflowJob::from).collect())
    }

    async fn read_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<RemoteFileText>> {
        let path = normalize_repo_path(path)?;
        let url = format!(
            "{}/repos/{repo_full_path}/contents/{}",
            auth.root(),
            encode_path(&path)
        );
        let git_ref = git_ref.map(str::trim).filter(|r| !r.is_empty());
        let with_ref = |rb: reqwest::RequestBuilder| match git_ref {
            Some(r) => rb.query(&[("ref", r)]),
            None => rb,
        };
        let res = with_ref(self.request(&url, auth)).send().await?;
        let status = res.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status} reading {path}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let body: serde_json::Value = res.json().await?;
        if let Some(file) = decode_file_content(&body)? {
            return Ok(Some(file));
        }
        // Over 1 MB: the JSON names the blob but carries no body.
        let sha = body
            .get("sha")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let res = with_ref(self.request(&url, auth))
            .header("Accept", "application/vnd.github.raw")
            .send()
            .await?;
        let status = res.status();
        if !status.is_success() {
            anyhow::bail!("GitHub {status} reading {path} raw");
        }
        Ok(Some(RemoteFileText {
            text: res.text().await?,
            sha,
        }))
    }

    async fn read_file_bytes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let path = normalize_repo_path(path)?;
        let url = format!(
            "{}/repos/{repo_full_path}/contents/{}",
            auth.root(),
            encode_path(&path)
        );
        let mut rb = self
            .request(&url, auth)
            .header("Accept", "application/vnd.github.raw");
        if let Some(r) = git_ref.map(str::trim).filter(|r| !r.is_empty()) {
            rb = rb.query(&[("ref", r)]);
        }
        let res = rb.send().await?;
        let status = res.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            anyhow::bail!("GitHub {status} reading {path} raw");
        }
        Ok(Some(res.bytes().await?.to_vec()))
    }

    async fn path_history(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteCommit>> {
        let url = format!("{}/repos/{repo_full_path}/commits", auth.root());
        let per_page = limit.clamp(1, 100).to_string();
        let mut rb = self
            .request(&url, auth)
            .query(&[("path", path), ("per_page", per_page.as_str())]);
        if let Some(r) = git_ref.map(str::trim).filter(|r| !r.is_empty()) {
            rb = rb.query(&[("sha", r)]);
        }
        let res = rb.send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let commits: Vec<GitHubCommit> = res.json().await?;
        Ok(commits.into_iter().map(RemoteCommit::from).collect())
    }

    async fn list_tags(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<String>> {
        let url = format!(
            "{}/repos/{repo_full_path}/tags?per_page={}&page={}",
            auth.root(),
            per_page.clamp(1, 100),
            page.max(1),
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let tags: Vec<GitHubTag> = res.json().await?;
        Ok(tags.into_iter().map(|t| t.name).collect())
    }

    async fn graphql(
        &self,
        auth: &ConnectionAuth,
        body: &serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        let url = graphql_url(auth.root());
        let res = self
            .headers(self.http.post(&url), auth)
            .json(body)
            .send()
            .await?;
        let status = res.status();
        if !status.is_success() {
            let text = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub GraphQL {status}: {}",
                text.chars().take(200).collect::<String>()
            );
        }
        Ok(res.json().await?)
    }

    async fn set_commit_status(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        sha: &str,
        status: &super::driver::CommitStatus,
    ) -> anyhow::Result<()> {
        super::github_write::set_commit_status(self, auth, repo_full_path, sha, status).await
    }

    async fn commit_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        message: &str,
    ) -> anyhow::Result<String> {
        super::github_write::commit_files(
            self,
            auth,
            repo_full_path,
            base_branch,
            branch,
            files,
            message,
        )
        .await
    }

    async fn commit_replacing_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        message: &str,
    ) -> anyhow::Result<String> {
        super::github_write::commit_replacing_branch(
            self,
            auth,
            repo_full_path,
            base_branch,
            branch,
            files,
            message,
        )
        .await
    }

    async fn branches_with_prefix(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        prefix: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        super::github_write::branches_with_prefix(self, auth, repo_full_path, prefix).await
    }

    async fn commit_changes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        deleted: &[String],
        message: &str,
    ) -> anyhow::Result<String> {
        super::github_write::commit_changes(
            self,
            auth,
            repo_full_path,
            base_branch,
            branch,
            files,
            deleted,
            message,
        )
        .await
    }

    async fn create_tag(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        tag: &str,
        sha: &str,
    ) -> anyhow::Result<()> {
        super::github_write::create_tag(self, auth, repo_full_path, tag, sha).await
    }

    async fn create_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        super::github_write::create_repository(self, auth, owner, is_org, name, private).await
    }

    async fn list_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RemoteFileList> {
        // Resolve the ref: the caller's, or the repo's default branch (one
        // extra call, only when no ref was given).
        let git_ref = match git_ref.map(str::trim).filter(|s| !s.is_empty()) {
            Some(r) => r.to_string(),
            None => {
                let url = format!("{}/repos/{repo_full_path}", auth.root());
                let res = self.request(&url, auth).send().await?;
                let status = res.status();
                if !status.is_success() {
                    let body = res.text().await.unwrap_or_default();
                    anyhow::bail!(
                        "GitHub {status}: {}",
                        body.chars().take(200).collect::<String>()
                    );
                }
                let repo: GitHubRepo = res.json().await?;
                repo.default_branch.unwrap_or_else(|| "main".to_string())
            }
        };

        // One recursive call returns the whole tree; GitHub may truncate it for
        // very large repos (we log, and take what we got).
        let url = format!(
            "{}/repos/{repo_full_path}/git/trees/{git_ref}?recursive=1",
            auth.root()
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let tree: GitHubTree = res.json().await?;
        if tree.truncated {
            tracing::warn!(
                repo = repo_full_path,
                git_ref = git_ref,
                "GitHub truncated the recursive tree — file listing is partial"
            );
        }
        let files = tree
            .tree
            .into_iter()
            .filter(|e| e.entry_type == "blob" || e.entry_type == "tree")
            .map(|e| RemoteFile {
                is_dir: e.entry_type == "tree",
                path: e.path,
                sha: e.sha,
                size: e.size,
            })
            .collect();
        Ok(RemoteFileList {
            files,
            truncated: tree.truncated,
        })
    }

    fn clone_url(&self, base_url: &str, repo_full_path: &str) -> anyhow::Result<String> {
        // The API root differs from the git host: github.com serves its API at
        // api.github.com, and GitHub Enterprise Server serves it at
        // `<host>/api/v3`. Map both back to the git host.
        let root = base_url.trim_end_matches('/');
        let host = if root.contains("api.github.com") {
            "https://github.com".to_string()
        } else {
            root.trim_end_matches("/api/v3").to_string()
        };
        Ok(format!("{host}/{repo_full_path}.git"))
    }

    async fn repo_tree(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RepoTree> {
        // Resolve the ref: the caller's, or the repo's default branch.
        let git_ref = match git_ref.map(str::trim).filter(|s| !s.is_empty()) {
            Some(r) => r.to_string(),
            None => {
                let url = format!("{}/repos/{repo_full_path}", auth.root());
                let res = self.request(&url, auth).send().await?;
                let status = res.status();
                if !status.is_success() {
                    let body = res.text().await.unwrap_or_default();
                    anyhow::bail!(
                        "GitHub {status}: {}",
                        body.chars().take(200).collect::<String>()
                    );
                }
                let repo: GitHubRepo = res.json().await?;
                repo.default_branch.unwrap_or_else(|| "main".to_string())
            }
        };

        let url = format!(
            "{}/repos/{repo_full_path}/git/trees/{git_ref}?recursive=1",
            auth.root()
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let tree: GitHubTree = res.json().await?;
        let entries = tree
            .tree
            .into_iter()
            .filter(|e| e.entry_type == "blob" || e.entry_type == "tree")
            .map(|e| RepoTreeEntry {
                is_dir: e.entry_type == "tree",
                path: e.path,
            })
            .collect();
        Ok(RepoTree {
            git_ref,
            entries,
            truncated: tree.truncated,
        })
    }

    async fn put_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: Option<&str>,
        path: &str,
        content: &str,
        message: &str,
    ) -> anyhow::Result<WrittenFile> {
        let path = normalize_repo_path(path)?;
        let url = format!(
            "{}/repos/{repo_full_path}/contents/{}",
            auth.root(),
            encode_path(&path)
        );

        // GitHub refuses to overwrite a file unless the request names the blob
        // it is replacing, so read first. A 404 means "create", and anything
        // else is a real failure we must not paper over by attempting a create
        // that would then fail more confusingly.
        let mut probe = self.request(&url, auth);
        if let Some(b) = branch {
            probe = probe.query(&[("ref", b)]);
        }
        let existing = probe.send().await?;
        let prior_sha = match existing.status() {
            s if s.is_success() => Some(existing.json::<GitHubContent>().await?.sha),
            reqwest::StatusCode::NOT_FOUND => None,
            status => {
                let body = existing.text().await.unwrap_or_default();
                anyhow::bail!(
                    "GitHub {status} reading {path}: {}",
                    body.chars().take(200).collect::<String>()
                );
            }
        };

        let mut payload = serde_json::json!({
            "message": message,
            "content": BASE64.encode(content.as_bytes()),
        });
        if let Some(b) = branch {
            payload["branch"] = serde_json::Value::String(b.to_string());
        }
        if let Some(sha) = &prior_sha {
            payload["sha"] = serde_json::Value::String(sha.clone());
        }

        let res = self
            .headers(self.http.put(&url), auth)
            .json(&payload)
            .send()
            .await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status} writing {path}: {}",
                body.chars().take(300).collect::<String>()
            );
        }
        let written: GitHubContentWrite = res.json().await?;
        let file = written
            .content
            .ok_or_else(|| anyhow::anyhow!("GitHub accepted the write but reported no file"))?;
        Ok(WrittenFile {
            path,
            branch: branch.map(str::to_string),
            sha: file.sha,
            commit: written.commit.map(|c| c.sha),
            url: file.html_url,
            updated: prior_sha.is_some(),
        })
    }

    async fn dispatch_workflow(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: &str,
        git_ref: &str,
    ) -> anyhow::Result<()> {
        let url = format!(
            "{}/repos/{repo_full_path}/actions/workflows/{workflow}/dispatches",
            auth.root()
        );
        let res = self
            .headers(self.http.post(&url), auth)
            .json(&serde_json::json!({ "ref": git_ref }))
            .send()
            .await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status} starting {workflow} on {repo_full_path}@{git_ref}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        Ok(())
    }

    async fn default_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<String> {
        let url = format!("{}/repos/{repo_full_path}", auth.root());
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status} reading {repo_full_path}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let repo: GitHubRepo = res.json().await?;
        repo.default_branch.ok_or_else(|| {
            anyhow::anyhow!("{repo_full_path} reports no default branch (is it empty?)")
        })
    }

    async fn branch_head(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
    ) -> anyhow::Result<Option<String>> {
        // `git/ref/heads/{branch}` takes the branch name with its slashes
        // intact (`docs/prd`), so only the other characters are escaped.
        let url = format!(
            "{}/repos/{repo_full_path}/git/ref/heads/{}",
            auth.root(),
            encode_path(branch)
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status} reading branch {branch}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let git_ref: GitHubGitRef = res.json().await?;
        Ok(Some(git_ref.object.sha))
    }

    async fn create_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
        from_sha: &str,
    ) -> anyhow::Result<()> {
        let url = format!("{}/repos/{repo_full_path}/git/refs", auth.root());
        let res = self
            .headers(self.http.post(&url), auth)
            .json(&serde_json::json!({
                "ref": format!("refs/heads/{branch}"),
                "sha": from_sha,
            }))
            .send()
            .await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status} creating branch {branch}: {}",
                body.chars().take(300).collect::<String>()
            );
        }
        Ok(())
    }

    async fn open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<OpenedPullRequest> {
        let url = format!("{}/repos/{repo_full_path}/pulls", auth.root());
        let mut payload = serde_json::json!({ "title": title, "head": head, "base": base });
        if let Some(text) = body {
            payload["body"] = serde_json::Value::String(text.to_string());
        }
        let res = self
            .headers(self.http.post(&url), auth)
            .json(&payload)
            .send()
            .await?;
        let status = res.status();
        if status.is_success() {
            let pr: GitHubPullRef = res.json().await?;
            return Ok(OpenedPullRequest {
                number: pr.number,
                url: Some(pr.html_url),
                created: true,
            });
        }

        // 422 is how GitHub says "a pull request for this head and base is
        // already open" — among other things, so we look rather than assume.
        // Finding it turns a second publish into an update of the open
        // request, which is what the person meant.
        if status == reqwest::StatusCode::UNPROCESSABLE_ENTITY
            && let Some(existing) = self
                .find_open_pull_request(auth, repo_full_path, head, base)
                .await?
        {
            return Ok(existing);
        }
        let body = res.text().await.unwrap_or_default();
        anyhow::bail!(
            "GitHub {status} opening a pull request {head} → {base}: {}",
            body.chars().take(300).collect::<String>()
        );
    }

    fn supports_pull_requests(&self) -> bool {
        true
    }

    fn reads_files(&self) -> bool {
        true
    }

    async fn create_issue(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<super::driver::CreatedIssue> {
        let url = format!("{}/repos/{repo_full_path}/issues", auth.root());
        let payload = serde_json::json!({ "title": title, "body": body, "assignees": assignees });
        let res = self
            .headers(self.http.post(&url), auth)
            .json(&payload)
            .send()
            .await?;
        let status = res.status();
        if status.is_success() {
            let issue: GitHubPullRef = res.json().await?;
            return Ok(super::driver::CreatedIssue {
                number: issue.number,
                url: Some(issue.html_url),
            });
        }
        let text = res.text().await.unwrap_or_default();
        anyhow::bail!(
            "GitHub {status} opening an issue in {repo_full_path}: {}",
            text.chars().take(300).collect::<String>()
        );
    }

    /// GitHub wants `head` qualified by the owner of the fork it lives on;
    /// within one repository that is the repository's own owner.
    async fn find_open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<OpenedPullRequest>> {
        let owner = repo_full_path.split('/').next().unwrap_or_default();
        let url = format!("{}/repos/{repo_full_path}/pulls", auth.root());
        let res = self
            .request(&url, auth)
            .query(&[
                ("state", "open"),
                ("head", &format!("{owner}:{head}")),
                ("base", base),
            ])
            .send()
            .await?;
        if !res.status().is_success() {
            return Ok(None);
        }
        let pulls: Vec<GitHubPullRef> = res.json().await?;
        Ok(pulls.into_iter().next().map(|pr| OpenedPullRequest {
            number: pr.number,
            url: Some(pr.html_url),
            created: false,
        }))
    }

    /// Unresolved review threads, per open pull request, from the GraphQL API.
    ///
    /// REST has no answer here at all: `/pulls/{n}/comments` returns review
    /// comments and their reply chains, but not whether anyone resolved the
    /// conversation, so counting them would report a settled pull request as
    /// blocked. GraphQL's `reviewThreads.isResolved` is the only place the
    /// state exists.
    ///
    /// Two caps, both visible in the result rather than hidden: `max_pulls`
    /// stops the walk, and `reviewThreads(first:100)` means a pull request
    /// with more than a hundred threads has only its first hundred read —
    /// `total` comes from `totalCount`, so a reader can see `open` was
    /// computed over a prefix.
    async fn open_review_threads(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        max_pulls: u32,
    ) -> anyhow::Result<Option<Vec<PullRequestThreads>>> {
        let Some((owner, name)) = repo_full_path.split_once('/') else {
            anyhow::bail!("expected owner/repo, got {repo_full_path}");
        };
        let url = graphql_url(auth.root());
        let mut out: Vec<PullRequestThreads> = Vec::new();
        let mut after: Option<String> = None;
        while (out.len() as u32) < max_pulls {
            let want = THREAD_PAGE.min(max_pulls - out.len() as u32);
            let body = serde_json::json!({
                "query": OPEN_THREADS_QUERY,
                "variables": { "owner": owner, "name": name, "pulls": want, "after": after },
            });
            let res = self
                .headers(self.http.post(&url), auth)
                .json(&body)
                .send()
                .await?;
            let status = res.status();
            if !status.is_success() {
                let text = res.text().await.unwrap_or_default();
                anyhow::bail!(
                    "GitHub GraphQL {status}: {}",
                    text.chars().take(200).collect::<String>()
                );
            }
            let reply: GraphQlReply<ThreadsData> = res.json().await?;
            if let Some(first) = reply.errors.first() {
                anyhow::bail!("GitHub GraphQL: {}", first.message);
            }
            // A repository the token cannot see comes back as `data.repository:
            // null` with no error. Nothing to count, and nothing to complain
            // about either — the sync that asked has already logged what it
            // could reach.
            let Some(page) = reply
                .data
                .and_then(|d| d.repository)
                .map(|r| r.pull_requests)
            else {
                return Ok(Some(out));
            };
            for pull in page.nodes {
                let reviews = fold_reviews(
                    pull.author.as_ref().map(|a| a.login.as_str()),
                    &pull.opinionated.unwrap_or_default().nodes,
                    &pull.latest.unwrap_or_default().nodes,
                );
                out.push(PullRequestThreads {
                    number: pull.number,
                    reviews,
                    open: pull
                        .review_threads
                        .nodes
                        .iter()
                        .filter(|t| !t.is_resolved)
                        .count(),
                    total: pull.review_threads.total_count,
                });
            }
            match page.page_info {
                ThreadsPageInfo {
                    has_next_page: true,
                    end_cursor: Some(cursor),
                } => after = Some(cursor),
                _ => break,
            }
        }
        Ok(Some(out))
    }

    async fn contributors(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        max: u32,
    ) -> anyhow::Result<Vec<Contributor>> {
        let per_page = max.clamp(1, 100);
        let url = format!(
            "{}/repos/{repo_full_path}/contributors?per_page={per_page}",
            auth.root()
        );
        let res = self.request(&url, auth).send().await?;
        let status = res.status();
        // GitHub answers 204 (no body) for a repository with no contributor
        // history — an empty list, not an error.
        if status == reqwest::StatusCode::NO_CONTENT {
            return Ok(Vec::new());
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "GitHub {status}: {}",
                body.chars().take(200).collect::<String>()
            );
        }
        let list: Vec<GitHubContributor> = res.json().await?;
        Ok(list
            .into_iter()
            .take(max as usize)
            .map(|c| Contributor {
                login: c.login,
                display_name: None,
                contributions: c.contributions.max(0) as u64,
            })
            .collect())
    }
}

/// The issue an API url names: `…/repos/{owner}/{repo}/issues/{n}`, as
/// GitHub gives a sub-issue's parent.
fn api_issue_ref(url: &str) -> Option<NumberRef> {
    let (_, path) = url.split_once("/repos/")?;
    let (repo, number) = path.rsplit_once("/issues/")?;
    Some(NumberRef {
        repo: Some(repo.to_string()),
        number: number.parse().ok()?,
        ..Default::default()
    })
}

/// A repo-relative path we are willing to write to.
///
/// Rejects what could let a caller write outside the tree it named — a `..` or
/// empty segment — and normalizes the harmless variations away: a leading or
/// trailing slash, a Windows separator. Checked here, closest to the write,
/// rather than trusting every caller to have checked.
fn normalize_repo_path(path: &str) -> anyhow::Result<String> {
    let cleaned = path.trim().replace('\\', "/");
    let cleaned = cleaned.trim_matches('/');
    if cleaned.is_empty() {
        anyhow::bail!("a file path is required");
    }
    if cleaned.len() > 512 {
        anyhow::bail!("file path is too long");
    }
    for segment in cleaned.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            anyhow::bail!("file path must not contain empty or relative segments: {path}");
        }
    }
    Ok(cleaned.to_string())
}

/// Percent-encode each path segment, keeping the separators. GitHub takes the
/// path in the URL, so a space or a non-ASCII character has to be escaped —
/// but escaping the slashes too would name one file with slashes in it.
fn encode_path(path: &str) -> String {
    path.split('/')
        .map(|segment| {
            segment
                .bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (b as char).to_string()
                    }
                    other => format!("%{other:02X}"),
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path as AxumPath, RawQuery, State};
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_sub_issue_names_its_parent_by_repository_and_number() {
        assert_eq!(
            api_issue_ref("https://api.github.com/repos/constructorfabric/studio-web/issues/643"),
            Some(NumberRef {
                repo: Some("constructorfabric/studio-web".into()),
                number: 643,
                ..Default::default()
            })
        );
        assert_eq!(
            api_issue_ref("https://ghe.example/api/v3/repos/o/r/issues/7"),
            Some(NumberRef {
                repo: Some("o/r".into()),
                number: 7,
                ..Default::default()
            })
        );
        assert_eq!(
            api_issue_ref("https://api.github.com/repos/o/r/pulls/7"),
            None
        );
    }

    /// What the repository looks like to the driver under test.
    struct Fixture {
        /// Blob sha of the file being written, or `None` when it is new.
        existing_file: Option<&'static str>,
        /// Branches that exist, name → head sha.
        branches: Vec<(&'static str, &'static str)>,
        default_branch: &'static str,
        /// Whether `POST /pulls` answers 422 — GitHub's "already open".
        pull_conflict: bool,
        /// What `GET /pulls` lists when the test is about the listing itself.
        pull_listing: Option<Value>,
    }

    impl Default for Fixture {
        fn default() -> Self {
            Self {
                existing_file: None,
                branches: vec![("main", "sha-main")],
                default_branch: "main",
                pull_conflict: false,
                pull_listing: None,
            }
        }
    }

    /// What the fake GitHub saw, so a test can assert on the request sent and
    /// not only on the reply that came back.
    #[derive(Default)]
    struct Seen {
        graphql_bodies: Vec<Value>,
        put_body: Option<Value>,
        probe_query: Option<String>,
        ref_body: Option<Value>,
        pull_body: Option<Value>,
        pull_query: Option<String>,
    }

    type FakeState = (Arc<Mutex<Seen>>, Arc<Fixture>);

    /// A GitHub stand-in serving exactly the calls the write path makes.
    ///
    /// Worth the lines: this half is the wire format — which URL, which verb,
    /// which JSON shape — and the only alternative way to check it is pushing
    /// to a real repository with someone's real token.
    async fn fake_github(fixture: Fixture) -> (String, Arc<Mutex<Seen>>) {
        let seen = Arc::new(Mutex::new(Seen::default()));

        async fn repo(State((_, fx)): State<FakeState>) -> Json<Value> {
            Json(json!({
                "id": 1,
                "name": "handbook",
                "full_name": "acme/handbook",
                "clone_url": "https://example.test/acme/handbook.git",
                "default_branch": fx.default_branch,
                "private": true,
            }))
        }

        async fn read_ref(
            State((_, fx)): State<FakeState>,
            AxumPath((_owner, _repo, branch)): AxumPath<(String, String, String)>,
        ) -> Response {
            match fx.branches.iter().find(|(n, _)| *n == branch) {
                Some((_, sha)) => Json(json!({ "object": { "sha": sha } })).into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "message": "Not Found" })),
                )
                    .into_response(),
            }
        }

        async fn create_ref(
            State((seen, _)): State<FakeState>,
            AxumPath((_owner, _repo)): AxumPath<(String, String)>,
            Json(body): Json<Value>,
        ) -> (StatusCode, Json<Value>) {
            seen.lock().unwrap().ref_body = Some(body);
            (StatusCode::CREATED, Json(json!({})))
        }

        async fn create_pull(
            State((seen, fx)): State<FakeState>,
            AxumPath((_owner, _repo)): AxumPath<(String, String)>,
            Json(body): Json<Value>,
        ) -> Response {
            seen.lock().unwrap().pull_body = Some(body);
            if fx.pull_conflict {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "message": "A pull request already exists" })),
                )
                    .into_response();
            }
            (
                StatusCode::CREATED,
                Json(json!({ "number": 42, "html_url": "https://example.test/pull/42" })),
            )
                .into_response()
        }

        async fn list_pulls(
            State((seen, fx)): State<FakeState>,
            AxumPath((_owner, _repo)): AxumPath<(String, String)>,
            RawQuery(query): RawQuery,
        ) -> Json<Value> {
            seen.lock().unwrap().pull_query = query;
            if let Some(listing) = fx.pull_listing.clone() {
                return Json(listing);
            }
            if fx.pull_conflict {
                Json(json!([{ "number": 9, "html_url": "https://example.test/pull/9" }]))
            } else {
                Json(json!([]))
            }
        }

        async fn probe(
            State((seen, fx)): State<FakeState>,
            AxumPath((_owner, _repo, _path)): AxumPath<(String, String, String)>,
            RawQuery(query): RawQuery,
        ) -> Response {
            seen.lock().unwrap().probe_query = query;
            match fx.existing_file {
                Some(sha) => Json(json!({ "sha": sha })).into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "message": "Not Found" })),
                )
                    .into_response(),
            }
        }

        async fn write(
            State((seen, _)): State<FakeState>,
            AxumPath((_owner, _repo, _path)): AxumPath<(String, String, String)>,
            Json(body): Json<Value>,
        ) -> Json<Value> {
            seen.lock().unwrap().put_body = Some(body);
            Json(json!({
                "content": { "sha": "blob-after", "html_url": "https://example.test/file" },
                "commit": { "sha": "commit-after" },
            }))
        }

        /// Two pages of open pull requests, so the test proves the walk
        /// follows `endCursor` instead of stopping at the first page.
        async fn graphql(
            State((seen, _)): State<FakeState>,
            Json(body): Json<Value>,
        ) -> Json<Value> {
            let after = body["variables"]["after"].as_str().map(str::to_owned);
            seen.lock().unwrap().graphql_bodies.push(body);
            let (nodes, has_next, cursor) = match after.as_deref() {
                None => (
                    json!([
                        { "number": 7, "author": { "login": "alice" },
                          "reviewThreads": { "totalCount": 3, "nodes": [
                            { "isResolved": false }, { "isResolved": true }, { "isResolved": false }
                          ] },
                          "latestOpinionatedReviews": { "nodes": [
                            { "author": { "login": "bob" }, "state": "APPROVED" },
                            { "author": { "login": "carol" }, "state": "CHANGES_REQUESTED" },
                            { "author": null, "state": "APPROVED" }
                          ] },
                          "latestReviews": { "nodes": [
                            { "author": { "login": "bob" }, "state": "COMMENTED" },
                            { "author": { "login": "dave" }, "state": "COMMENTED" },
                            { "author": { "login": "alice" }, "state": "COMMENTED" },
                            { "author": { "login": "erin" }, "state": "PENDING" }
                          ] } },
                        { "number": 9, "reviewThreads": { "totalCount": 1, "nodes": [
                            { "isResolved": true }
                        ] } }
                    ]),
                    true,
                    "cursor-1",
                ),
                Some(_) => (
                    json!([
                        { "number": 11, "reviewThreads": { "totalCount": 2, "nodes": [
                            { "isResolved": false }, { "isResolved": false }
                        ] } }
                    ]),
                    false,
                    "cursor-2",
                ),
            };
            Json(json!({ "data": { "repository": { "pullRequests": {
                "pageInfo": { "hasNextPage": has_next, "endCursor": cursor },
                "nodes": nodes,
            } } } }))
        }

        let app = Router::new()
            .route("/graphql", post(graphql))
            .route(
                "/repos/{owner}/{repo}/pulls/8/merge",
                axum::routing::put(|Json(body): Json<Value>| async move {
                    assert_eq!(body["merge_method"], "squash");
                    assert_eq!(body["sha"], "a".repeat(40));
                    Json(json!({"merged":true}))
                }),
            )
            .route("/repos/{owner}/{repo}", get(repo))
            .route(
                "/repos/{owner}/{repo}/git/ref/heads/{*branch}",
                get(read_ref),
            )
            .route("/repos/{owner}/{repo}/git/refs", post(create_ref))
            .route(
                "/repos/{owner}/{repo}/pulls",
                get(list_pulls).post(create_pull),
            )
            .route(
                "/repos/{owner}/{repo}/contents/{*path}",
                get(probe).put(write),
            )
            .with_state((Arc::clone(&seen), Arc::new(fixture)));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), seen)
    }

    fn driver_and_auth(base_url: String) -> (GitHubDriver, ConnectionAuth) {
        (
            GitHubDriver::new(reqwest::Client::new()),
            ConnectionAuth {
                base_url,
                token: "test-token".to_string(),
            },
        )
    }

    #[tokio::test]
    async fn review_host_conditional_merge() {
        let (url, _) = fake_github(Fixture::default()).await;
        let (d, a) = driver_and_auth(url);
        use studio_kit_ports::pull::ReviewHost;
        d.merge(&a, "org/repo", 8, &"a".repeat(40), "squash")
            .await
            .unwrap();
    }
    fn decoded_content(body: &Value) -> String {
        let encoded = body["content"].as_str().expect("content is a string");
        String::from_utf8(BASE64.decode(encoded).expect("valid base64")).unwrap()
    }

    /// A file that is not there yet is created — and GitHub must not be told to
    /// replace a blob that does not exist.
    #[tokio::test]
    async fn a_new_file_is_created_without_a_prior_sha() {
        let (base, seen) = fake_github(Fixture::default()).await;
        let (driver, auth) = driver_and_auth(base);

        let written = driver
            .put_file(
                &auth,
                "acme/handbook",
                None,
                "docs/prd.md",
                "# PRD\n",
                "docs: publish",
            )
            .await
            .unwrap();

        assert!(!written.updated);
        assert_eq!(written.sha, "blob-after");
        assert_eq!(written.commit.as_deref(), Some("commit-after"));

        let body = seen
            .lock()
            .unwrap()
            .put_body
            .clone()
            .expect("a PUT arrived");
        assert!(body.get("sha").is_none(), "{body}");
        assert!(body.get("branch").is_none(), "{body}");
        assert_eq!(decoded_content(&body), "# PRD\n");
        assert_eq!(body["message"], "docs: publish");
    }

    /// A file that is already there is replaced, and GitHub is told which blob
    /// is being replaced — without that it refuses the write.
    #[tokio::test]
    async fn an_existing_file_is_replaced_on_the_named_branch() {
        let (base, seen) = fake_github(Fixture {
            existing_file: Some("blob-before"),
            ..Fixture::default()
        })
        .await;
        let (driver, auth) = driver_and_auth(base);

        let written = driver
            .put_file(
                &auth,
                "acme/handbook",
                Some("main"),
                "docs/prd.md",
                "# PRD v2\n",
                "docs: update",
            )
            .await
            .unwrap();

        assert!(written.updated);
        assert_eq!(written.branch.as_deref(), Some("main"));
        assert_eq!(written.url.as_deref(), Some("https://example.test/file"));

        let seen = seen.lock().unwrap();
        assert_eq!(seen.probe_query.as_deref(), Some("ref=main"));
        let body = seen.put_body.clone().expect("a PUT arrived");
        assert_eq!(body["sha"], "blob-before");
        assert_eq!(body["branch"], "main");
        assert_eq!(decoded_content(&body), "# PRD v2\n");
    }

    #[tokio::test]
    async fn the_default_branch_comes_from_the_repository() {
        let (base, _) = fake_github(Fixture {
            default_branch: "trunk",
            ..Fixture::default()
        })
        .await;
        let (driver, auth) = driver_and_auth(base);
        assert_eq!(
            driver.default_branch(&auth, "acme/handbook").await.unwrap(),
            "trunk"
        );
    }

    /// A branch that is not there is a `None`, not an error — that absence is
    /// how the publish flow decides to cut it.
    #[tokio::test]
    async fn a_missing_branch_reads_as_absent_rather_than_failing() {
        let (base, _) = fake_github(Fixture::default()).await;
        let (driver, auth) = driver_and_auth(base);

        assert_eq!(
            driver
                .branch_head(&auth, "acme/handbook", "main")
                .await
                .unwrap()
                .as_deref(),
            Some("sha-main")
        );
        assert!(
            driver
                .branch_head(&auth, "acme/handbook", "docs/prd")
                .await
                .unwrap()
                .is_none()
        );
    }

    /// Git wants the fully-qualified ref, not the bare branch name.
    #[tokio::test]
    async fn creating_a_branch_sends_a_fully_qualified_ref() {
        let (base, seen) = fake_github(Fixture::default()).await;
        let (driver, auth) = driver_and_auth(base);

        driver
            .create_branch(&auth, "acme/handbook", "docs/prd", "sha-main")
            .await
            .unwrap();

        let body = seen
            .lock()
            .unwrap()
            .ref_body
            .clone()
            .expect("a POST arrived");
        assert_eq!(body["ref"], "refs/heads/docs/prd");
        assert_eq!(body["sha"], "sha-main");
    }

    #[tokio::test]
    async fn opening_a_pull_request_reports_its_number_and_url() {
        let (base, seen) = fake_github(Fixture::default()).await;
        let (driver, auth) = driver_and_auth(base);

        let pr = driver
            .open_pull_request(
                &auth,
                "acme/handbook",
                "docs/prd",
                "main",
                "Publish the PRD",
                Some("From Studio."),
            )
            .await
            .unwrap();

        assert!(pr.created);
        assert_eq!(pr.number, 42);
        assert_eq!(pr.url.as_deref(), Some("https://example.test/pull/42"));

        let body = seen
            .lock()
            .unwrap()
            .pull_body
            .clone()
            .expect("a POST arrived");
        assert_eq!(body["head"], "docs/prd");
        assert_eq!(body["base"], "main");
        assert_eq!(body["title"], "Publish the PRD");
        assert_eq!(body["body"], "From Studio.");
    }

    /// Publishing a second revision must land on the request already open, not
    /// collide with it — GitHub says so with a 422, and we go and look.
    #[tokio::test]
    async fn an_already_open_pull_request_is_reused_rather_than_failing() {
        let (base, seen) = fake_github(Fixture {
            pull_conflict: true,
            ..Fixture::default()
        })
        .await;
        let (driver, auth) = driver_and_auth(base);

        let pr = driver
            .open_pull_request(&auth, "acme/handbook", "docs/prd", "main", "Publish", None)
            .await
            .unwrap();

        assert!(!pr.created);
        assert_eq!(pr.number, 9);

        // The lookup must be qualified by the repository owner, or GitHub
        // silently matches nothing and we would report a failure instead.
        let query = seen
            .lock()
            .unwrap()
            .pull_query
            .clone()
            .expect("a GET arrived");
        assert!(query.contains("head=acme%3Adocs%2Fprd"), "{query}");
        assert!(query.contains("base=main"), "{query}");
        assert!(query.contains("state=open"), "{query}");
    }

    #[test]
    fn a_path_may_not_escape_the_repository() {
        for bad in [
            "../etc/passwd",
            "docs/../../secrets.md",
            "docs//empty.md",
            "docs\\..\\win.md",
            "   ",
        ] {
            assert!(normalize_repo_path(bad).is_err(), "{bad} should be refused");
        }
    }

    /// A leading slash is how people write "from the repository root", and it
    /// cannot reach outside the repository — so it is normalized away, not
    /// refused. `..` is the segment that could escape, and that one is.
    #[test]
    fn ordinary_paths_are_normalized_not_refused() {
        assert_eq!(
            normalize_repo_path("docs/adr/0001.md").unwrap(),
            "docs/adr/0001.md"
        );
        assert_eq!(normalize_repo_path("/docs/prd.md/").unwrap(), "docs/prd.md");
        assert_eq!(normalize_repo_path(r"docs\prd.md").unwrap(), "docs/prd.md");
    }

    #[test]
    fn separators_survive_encoding_and_the_rest_is_escaped() {
        assert_eq!(encode_path("docs/my file.md"), "docs/my%20file.md");
        assert_eq!(encode_path("docs/adr/0001-a_b.md"), "docs/adr/0001-a_b.md");
    }

    /// github.com serves GraphQL next to REST; Enterprise Server puts REST
    /// under `/api/v3` and GraphQL beside it, which is the case a naive
    /// concatenation gets wrong.
    #[test]
    fn the_graphql_endpoint_sits_beside_rest_not_under_it() {
        assert_eq!(
            graphql_url("https://api.github.com"),
            "https://api.github.com/graphql"
        );
        assert_eq!(
            graphql_url("https://ghe.example.test/api/v3"),
            "https://ghe.example.test/api/graphql"
        );
    }

    /// The count is of UNRESOLVED threads, paged to the end, and `total` keeps
    /// the provider's own count so a truncated thread list stays visible.
    #[tokio::test]
    async fn open_review_threads_counts_only_the_unresolved_ones() {
        let (base, seen) = fake_github(Fixture::default()).await;
        let (driver, auth) = driver_and_auth(base);

        let got = driver
            .open_review_threads(&auth, "acme/handbook", 200)
            .await
            .expect("the query succeeds")
            .expect("GitHub reports threads");

        assert_eq!(
            got,
            vec![
                PullRequestThreads {
                    number: 7,
                    open: 2,
                    total: 3,
                    reviews: vec![
                        RemoteReview {
                            login: "bob".into(),
                            state: "approved".into()
                        },
                        RemoteReview {
                            login: "carol".into(),
                            state: "changes_requested".into()
                        },
                        RemoteReview {
                            login: "dave".into(),
                            state: "commented".into()
                        },
                    ],
                },
                PullRequestThreads {
                    number: 9,
                    open: 0,
                    total: 1,
                    reviews: vec![],
                },
                PullRequestThreads {
                    number: 11,
                    open: 2,
                    total: 2,
                    reviews: vec![],
                },
            ]
        );

        let seen = seen.lock().unwrap();
        assert_eq!(seen.graphql_bodies.len(), 2, "the second page was fetched");
        assert_eq!(seen.graphql_bodies[0]["variables"]["after"], Value::Null);
        assert_eq!(seen.graphql_bodies[1]["variables"]["after"], "cursor-1");
        assert_eq!(seen.graphql_bodies[0]["variables"]["owner"], "acme");
        assert_eq!(seen.graphql_bodies[0]["variables"]["name"], "handbook");
    }

    /// The listing already says who owes a review, who it is assigned to and
    /// whether it is a draft, so none of that costs a call of its own.
    #[tokio::test]
    async fn the_pull_listing_carries_reviewers_assignees_and_draft() {
        let (base, _) = fake_github(Fixture {
            pull_listing: Some(json!([{
                "id": 70, "number": 7, "title": "Add the thing", "state": "open",
                "user": { "login": "alice" },
                "html_url": "https://example.test/pull/7",
                "draft": true,
                "requested_reviewers": [{ "login": "bob" }, { "login": "carol" }],
                "requested_teams": [{ "name": "Backend", "slug": "backend" }, { "slug": "docs" }],
                "assignees": [{ "login": "alice" }],
                "merged_at": null
            }, {
                "id": 80, "number": 8, "title": "Old one", "state": "closed",
                "html_url": "https://example.test/pull/8",
                "merged_at": "2026-01-01T00:00:00Z"
            }])),
            ..Fixture::default()
        })
        .await;
        let (driver, auth) = driver_and_auth(base);

        let got = driver
            .list_pull_requests(&auth, "acme/handbook", None, 1, 100)
            .await
            .unwrap();

        assert_eq!(got.len(), 2);
        assert_eq!(got[0].draft, Some(true));
        assert_eq!(got[0].requested_reviewers, vec!["bob", "carol"]);
        assert_eq!(got[0].requested_teams, vec!["Backend", "docs"]);
        assert_eq!(got[0].assignees, vec!["alice"]);
        // A listing that says nothing about them says nothing, not "none".
        assert_eq!(got[1].draft, None);
        assert!(got[1].requested_reviewers.is_empty());
        assert_eq!(got[1].state, "merged");
    }

    /// `max_pulls` stops the walk rather than being a hint — one page only,
    /// and the cursor is never followed.
    #[tokio::test]
    async fn the_pull_request_cap_stops_the_walk() {
        let (base, seen) = fake_github(Fixture::default()).await;
        let (driver, auth) = driver_and_auth(base);

        let got = driver
            .open_review_threads(&auth, "acme/handbook", 2)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(got.len(), 2);
        assert_eq!(seen.lock().unwrap().graphql_bodies.len(), 1);
    }

    /// A GraphQL error arrives with HTTP 200, so the status alone would report
    /// a failed query as an empty one.
    #[tokio::test]
    async fn a_graphql_error_is_an_error_even_though_the_status_is_200() {
        async fn errors() -> Json<Value> {
            Json(json!({ "data": null, "errors": [{ "message": "Bad credentials" }] }))
        }
        let app = Router::new().route("/graphql", post(errors));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let (driver, auth) = driver_and_auth(format!("http://{addr}"));

        let err = driver
            .open_review_threads(&auth, "acme/handbook", 10)
            .await
            .expect_err("a GraphQL error is not a successful read");
        assert!(err.to_string().contains("Bad credentials"), "{err}");
    }

    #[test]
    fn a_file_is_its_decoded_content() {
        let encoded = BASE64.encode(
            "board: o/48
",
        );
        // As GitHub sends it: wrapped.
        let wrapped = format!(
            "{}
{}",
            &encoded[..8],
            &encoded[8..]
        );
        let body = serde_json::json!({ "type": "file", "encoding": "base64", "content": wrapped, "sha": "abc" });
        assert_eq!(
            decode_file_content(&body).expect("decoded"),
            Some(RemoteFileText {
                text: "board: o/48
"
                .into(),
                sha: Some("abc".into())
            })
        );
    }

    #[test]
    fn a_directory_or_a_body_that_is_not_text_is_refused_and_a_big_file_asks_for_raw() {
        use serde_json::json;
        assert!(
            decode_file_content(&json!([{ "name": "a" }]))
                .unwrap_err()
                .to_string()
                .contains("directory")
        );
        assert!(
            decode_file_content(&json!({ "type": "dir" }))
                .unwrap_err()
                .to_string()
                .contains("not a file")
        );
        assert!(decode_file_content(&json!({ "type": "file", "content": "!!!" })).is_err());
        let latin = BASE64.encode([0xff, 0xfe]);
        assert!(
            decode_file_content(&json!({ "type": "file", "content": latin }))
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
        // Over 1 MB: no inline body, read raw instead.
        assert_eq!(
            decode_file_content(&json!({ "type": "file" })).expect("no body"),
            None
        );
        assert_eq!(
            decode_file_content(&json!({ "type": "file", "encoding": "none", "content": "" }))
                .expect("no body"),
            None
        );
    }

    #[test]
    fn a_workflow_run_keeps_what_a_build_record_needs() {
        let body = json!({
            "total_count": 1,
            "workflow_runs": [{
                "id": 38527017145_i64,
                "name": "Studio Delivery",
                "path": ".github/workflows/studio-delivery.yml",
                "display_title": "feat(environments): …",
                "event": "push",
                "head_branch": "main",
                "head_sha": "420057a1bcd",
                "status": "completed",
                "conclusion": "success",
                "actor": { "login": "AndrejK666" },
                "html_url": "https://github.com/o/r/actions/runs/38527017145",
                "run_number": 812,
                "run_attempt": 2,
                "created_at": "2026-10-14T07:14:14Z",
                "run_started_at": "2026-10-14T07:20:00Z",
                "updated_at": "2026-10-14T07:40:00Z",
                "something_new": true
            }, { "id": 2, "head_sha": "x" }]
        });
        let runs: GitHubRuns = serde_json::from_value(body).unwrap();
        let mut runs: Vec<RemoteWorkflowRun> =
            runs.workflow_runs.into_iter().map(Into::into).collect();
        let r = runs.remove(0);
        assert_eq!(r.id, 38527017145);
        assert_eq!(r.workflow, "Studio Delivery");
        assert_eq!(r.branch.as_deref(), Some("main"));
        assert_eq!(r.conclusion.as_deref(), Some("success"));
        assert_eq!(r.actor.as_deref(), Some("AndrejK666"));
        assert_eq!(r.attempt, Some(2));
        assert_eq!(r.started_at.as_deref(), Some("2026-10-14T07:20:00Z"));
        assert_eq!(
            runs[0].workflow, "",
            "a run with almost nothing still reads"
        );
    }

    #[test]
    fn a_build_artifact_names_the_run_that_kept_it() {
        let body = json!({
            "total_count": 2,
            "artifacts": [{
                "id": 4402,
                "name": "studio-backend",
                "size_in_bytes": 88_080_384_i64,
                "expired": false,
                "created_at": "2026-10-19T06:50:00Z",
                "expires_at": "2027-01-17T06:50:00Z",
                "workflow_run": { "id": 39211473339_i64, "head_branch": "main", "head_sha": "01be2b55" }
            }, { "id": 7, "expired": true }]
        });
        let listed: GitHubArtifacts = serde_json::from_value(body).unwrap();
        let mut got: Vec<RemoteBuildArtifact> =
            listed.artifacts.into_iter().map(Into::into).collect();
        let a = got.remove(0);
        assert_eq!(a.name, "studio-backend");
        assert_eq!(a.run_id, Some(39211473339));
        assert_eq!(a.branch.as_deref(), Some("main"));
        assert_eq!(a.sha.as_deref(), Some("01be2b55"));
        assert_eq!(a.size_in_bytes, Some(88_080_384));
        assert!(got[0].expired && got[0].run_id.is_none());
    }

    #[test]
    fn a_release_keeps_its_assets_and_drops_an_empty_name() {
        let body = json!([{
            "id": 1,
            "tag_name": "v0.9.0",
            "name": " ",
            "prerelease": true,
            "html_url": "https://github.com/o/r/releases/tag/v0.9.0",
            "published_at": "2026-10-18T10:00:00Z",
            "assets": [{ "id": 11, "name": "studio.dmg", "size": 1024, "download_count": 3 }]
        }]);
        let listed: Vec<GitHubRelease> = serde_json::from_value(body).unwrap();
        let r = RemoteRelease::from(listed.into_iter().next().unwrap());
        assert_eq!(r.tag, "v0.9.0");
        assert_eq!(r.name, None);
        assert!(r.prerelease && !r.draft);
        assert_eq!(r.assets.len(), 1);
        assert_eq!(r.assets[0].name, "studio.dmg");
        assert_eq!(r.assets[0].download_count, Some(3));
    }

    /// The signed link is read off the redirect, never followed: the host it
    /// points at does not even resolve, so following it would fail the call.
    #[tokio::test]
    async fn a_download_link_is_the_redirect_github_answers_not_the_file() {
        use axum::http::HeaderMap;
        async fn artifact_zip(headers: HeaderMap) -> Response {
            assert_eq!(
                headers.get("authorization").and_then(|v| v.to_str().ok()),
                Some("Bearer test-token")
            );
            (
                StatusCode::FOUND,
                [("location", "https://signed.invalid/zip?sig=a")],
            )
                .into_response()
        }
        async fn asset(headers: HeaderMap) -> Response {
            let accept = headers.get("accept").and_then(|v| v.to_str().ok());
            if accept == Some("application/octet-stream") {
                (
                    StatusCode::FOUND,
                    [("location", "https://signed.invalid/asset?sig=b")],
                )
                    .into_response()
            } else {
                Json(json!({ "id": 9, "name": "metadata, not bytes" })).into_response()
            }
        }
        async fn gone() -> Response {
            (StatusCode::GONE, "Artifact has expired").into_response()
        }
        let app = Router::new()
            .route(
                "/repos/{owner}/{repo}/actions/artifacts/5/zip",
                get(artifact_zip),
            )
            .route("/repos/{owner}/{repo}/actions/artifacts/6/zip", get(gone))
            .route("/repos/{owner}/{repo}/releases/assets/{id}", get(asset));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let (driver, auth) = driver_and_auth(format!("http://{addr}"));

        let zip = driver
            .download_link(&auth, "o/r", DownloadTarget::BuildArtifact(5))
            .await
            .unwrap();
        assert_eq!(zip, "https://signed.invalid/zip?sig=a");
        let bytes = driver
            .download_link(&auth, "o/r", DownloadTarget::ReleaseAsset(9))
            .await
            .unwrap();
        assert_eq!(bytes, "https://signed.invalid/asset?sig=b");
        let expired = driver
            .download_link(&auth, "o/r", DownloadTarget::BuildArtifact(6))
            .await
            .unwrap_err();
        assert!(format!("{expired:#}").contains("410"), "{expired:#}");
    }

    #[test]
    fn a_release_asset_is_asked_for_its_bytes_and_an_artifact_for_its_zip() {
        assert_eq!(
            download_path(DownloadTarget::BuildArtifact(5)),
            (
                "actions/artifacts/5/zip".to_owned(),
                "application/vnd.github+json"
            )
        );
        assert_eq!(
            download_path(DownloadTarget::ReleaseAsset(9)),
            ("releases/assets/9".to_owned(), "application/octet-stream")
        );
    }

    #[test]
    fn a_job_names_the_first_step_that_failed() {
        let body = json!({
            "total_count": 2,
            "jobs": [{
                "id": 501,
                "name": "test-backend",
                "status": "completed",
                "conclusion": "failure",
                "started_at": "2026-10-14T07:20:00Z",
                "completed_at": "2026-10-14T07:31:30Z",
                "html_url": "https://github.com/o/r/actions/runs/1/job/501",
                "steps": [
                    { "name": "cargo test", "conclusion": "failure", "number": 4 },
                    { "name": "Set up job", "conclusion": "success", "number": 1 },
                    { "name": "cargo clippy", "conclusion": "failure", "number": 3 },
                    { "name": "Post", "conclusion": "skipped", "number": 5 }
                ]
            }, { "id": 502 }]
        });
        let jobs: GitHubJobs = serde_json::from_value(body).unwrap();
        let mut jobs: Vec<RemoteWorkflowJob> = jobs.jobs.into_iter().map(Into::into).collect();
        let j = jobs.remove(0);
        assert_eq!(j.name, "test-backend");
        assert_eq!(j.conclusion.as_deref(), Some("failure"));
        assert_eq!(
            j.failed_step.as_deref(),
            Some("cargo clippy"),
            "the earliest failed step by number, not by position in the list"
        );
        assert_eq!(j.completed_at.as_deref(), Some("2026-10-14T07:31:30Z"));
        assert_eq!(jobs[0].name, "", "a job with almost nothing still reads");
        assert_eq!(jobs[0].failed_step, None);
    }
}
