//! Gitea driver: the installation's own Git (Glasshouse, where a vendor's
//! snapshots land and the company works -- docs/glasshouse-plan.md "Decision:
//! Studio does not host Git").
//!
//! What a project source and a vendor snapshot need: whose the token is, the
//! repositories it reaches, a clone over http(s) with the token, an empty
//! repository made in an organization, the tree, a file, branches and tags.
//! Issue and pull request sync and sharing use the repository API (#1136).
//!
//! The CI half (ADR-0090 §4, phase 1): Gitea Actions' runs, a run's jobs, a
//! job's log, the artifacts runs kept and their download, a workflow started
//! by its file name, and a file written as one commit. Gitea 28's Actions API
//! copies GitHub's paths and shapes, with three differences the code below
//! keeps to:
//!
//! - a workflow's id is its file name (`build.yml`), not a number, so the
//!   contract's numeric `list_workflows` lists none and the
//!   sync reads runs repository-wide, as for any driver that lists no
//!   workflows; a run names its workflow as `build.yml@refs/heads/main`;
//! - the artifacts list has no pages: it is all on page 1;
//! - an artifact's download is a 302 to Gitea's own signed address, which no
//!   person may reach in a Glasshouse instance, so there is no download link
//!   for a browser ([`DownloadNeedsProxy`]) and Studio fetches the zip itself.
//!
//! The connection's address is the installation's root (`https://git.corp`,
//! or `http://glasshouse-gitea:3000` on a local stand, where
//! `STUDIO_PLAIN_HTTP_GIT_HOSTS` allows exactly that over plain http,
//! `url_guard`); `/api/v1` typed after it is tolerated. Clone URLs are built
//! from that address, never from the one Gitea advertises: its `ROOT_URL` is
//! what a browser uses, which the backend may not reach.
//!
//! Auth: `Authorization: token <t>` on the API. Over git, Gitea takes the
//! token as the password under any user name; `oauth2` is what the session's
//! credential helper and Studio's git proxy send already.

mod ci;
mod items;
use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use studio_kit_ports::git_host::RemoteComment;
use studio_kit_ports::repositories::{CreatedIssue, OpenedPullRequest};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use studio_kit_ports::connectors::{
    ConnectionAuth, ConnectorCategory, DriverIdentity, HostRule, ProviderDriver,
};
use studio_kit_ports::git_host::{
    CreatedRepository, DownloadNeedsProxy, DownloadTarget, GitHostDriver, RemoteBuildArtifact,
    RemoteFile, RemoteFileList, RemoteFileText, RemoteIssue, RemotePullRequest, RemoteRepo,
    RemoteWorkflowJob, RemoteWorkflowRun, RepoTree, RepoTreeEntry, WrittenFile,
};

/// Entries per page of a tree; Gitea caps a page at its own maximum anyway.
const TREE_PAGE: u32 = 1000;
/// Pages of one tree before the listing says it was cut short.
const TREE_PAGES: u32 = 200;
/// Gitea's own most entries per page of a list (`MAX_RESPONSE_ITEMS`).
const LIST_PAGE: u32 = 50;

pub struct GiteaDriver {
    http: reqwest::Client,
}

impl GiteaDriver {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }
}

/// The installation's root from a connection's address: without trailing
/// slashes and without an `/api/v1` typed after it.
pub(crate) fn instance_root(base_url: &str) -> &str {
    let root = base_url.trim().trim_end_matches('/');
    root.strip_suffix("/api/v1").unwrap_or(root)
}

/// `owner/name`, each segment checked and percent-encoded for a path.
fn repo_path(repo_full_path: &str) -> anyhow::Result<String> {
    let trimmed = repo_full_path.trim().trim_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    match trimmed.split_once('/') {
        Some((owner, name)) if !owner.is_empty() && !name.is_empty() && !name.contains('/') => {
            Ok(format!("{}/{}", encode(owner), encode(name)))
        }
        _ => anyhow::bail!("a Gitea repository is `owner/name`, not `{repo_full_path}`"),
    }
}

/// A file's path inside a repository, each segment encoded; no way out of it.
fn file_path(path: &str) -> anyhow::Result<String> {
    let trimmed = path.trim().trim_matches('/');
    if trimmed.is_empty()
        || trimmed
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        anyhow::bail!("`{path}` is not a file path in a repository");
    }
    Ok(trimmed.split('/').map(encode).collect::<Vec<_>>().join("/"))
}

/// Percent-encode one path segment or query value.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Deserialize)]
struct GtUser {
    login: String,
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    avatar_url: Option<String>,
}

#[derive(Deserialize)]
struct GtRepo {
    id: i64,
    name: String,
    full_name: String,
    #[serde(default)]
    default_branch: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    internal: bool,
    #[serde(default)]
    html_url: Option<String>,
}

#[derive(Default, Deserialize)]
struct GtSearch {
    #[serde(default)]
    data: Vec<GtRepo>,
}

#[derive(Deserialize)]
struct GtTree {
    #[serde(default)]
    tree: Option<Vec<GtTreeEntry>>,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    total_count: Option<usize>,
}

#[derive(Deserialize)]
struct GtTreeEntry {
    path: String,
    #[serde(rename = "type")]
    kind: String,
    sha: String,
    #[serde(default)]
    size: Option<i64>,
}

#[derive(Deserialize)]
struct GtBranch {
    name: String,
    commit: GtCommitRef,
}

#[derive(Deserialize)]
struct GtCommitRef {
    id: String,
}

#[derive(Deserialize)]
struct GtTag {
    name: String,
}

/// `GET /repos/{o}/{r}/actions/runs`.
#[derive(Default, Deserialize)]
struct GtRuns {
    #[serde(default)]
    workflow_runs: Vec<GtRun>,
}

/// One `ActionWorkflowRun` (Gitea 28).
#[derive(Deserialize)]
struct GtRun {
    id: i64,
    /// `<workflow file>@<ref>`: `build.yml@refs/heads/main`.
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    display_title: Option<String>,
    #[serde(default)]
    event: Option<String>,
    #[serde(default)]
    head_branch: Option<String>,
    #[serde(default)]
    head_sha: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    actor: Option<GtUser>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    run_number: Option<i64>,
    #[serde(default)]
    run_attempt: Option<i64>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

impl From<GtRun> for RemoteWorkflowRun {
    fn from(r: GtRun) -> Self {
        // `build.yml@refs/heads/main`: the workflow is its file.
        let file = r
            .path
            .as_deref()
            .map(|p| p.split_once('@').map_or(p, |(file, _)| file).trim())
            .filter(|f| !f.is_empty())
            .map(str::to_owned);
        RemoteWorkflowRun {
            id: r.id,
            workflow: file.clone().unwrap_or_default(),
            workflow_path: file,
            title: some(r.display_title),
            event: some(r.event),
            branch: some(r.head_branch),
            sha: r.head_sha.unwrap_or_default(),
            status: some(r.status),
            conclusion: some(r.conclusion),
            actor: r.actor.map(|u| u.login),
            url: some(r.html_url),
            run_number: r.run_number,
            attempt: r.run_attempt.filter(|a| *a > 0),
            created_at: time(r.created_at),
            started_at: time(r.started_at),
            updated_at: time(r.updated_at),
        }
    }
}

/// `GET /repos/{o}/{r}/actions/runs/{run}/jobs`.
#[derive(Default, Deserialize)]
struct GtJobs {
    #[serde(default)]
    jobs: Vec<GtJob>,
}

/// One `ActionWorkflowJob` (Gitea 28).
#[derive(Deserialize)]
struct GtJob {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    #[serde(default)]
    steps: Option<Vec<GtStep>>,
}

#[derive(Deserialize)]
struct GtStep {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    number: i64,
    #[serde(default)]
    conclusion: Option<String>,
}

impl From<GtJob> for RemoteWorkflowJob {
    fn from(j: GtJob) -> Self {
        let mut steps = j.steps.unwrap_or_default();
        steps.sort_by_key(|s| s.number);
        let failed_step = steps
            .into_iter()
            .find(|s| s.conclusion.as_deref() == Some("failure"))
            .and_then(|s| some(s.name));
        RemoteWorkflowJob {
            id: j.id,
            name: j.name.unwrap_or_default(),
            status: some(j.status),
            conclusion: some(j.conclusion),
            failed_step,
            started_at: time(j.started_at),
            completed_at: time(j.completed_at),
            url: some(j.html_url),
        }
    }
}

/// `GET /repos/{o}/{r}/actions/artifacts`.
#[derive(Default, Deserialize)]
struct GtArtifacts {
    #[serde(default)]
    artifacts: Vec<GtArtifact>,
}

/// One `ActionArtifact` (Gitea 28). Its run carries only the id and commit.
#[derive(Deserialize)]
struct GtArtifact {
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
    workflow_run: Option<GtArtifactRun>,
}

#[derive(Deserialize)]
struct GtArtifactRun {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    head_branch: Option<String>,
    #[serde(default)]
    head_sha: Option<String>,
}

impl From<GtArtifact> for RemoteBuildArtifact {
    fn from(a: GtArtifact) -> Self {
        let run = a.workflow_run;
        RemoteBuildArtifact {
            id: a.id,
            name: a.name,
            size_in_bytes: a.size_in_bytes,
            expired: a.expired,
            created_at: time(a.created_at),
            expires_at: time(a.expires_at),
            run_id: run.as_ref().and_then(|r| r.id).filter(|id| *id > 0),
            branch: run.as_ref().and_then(|r| some(r.head_branch.clone())),
            sha: run.and_then(|r| some(r.head_sha)),
        }
    }
}

/// `POST …/dispatches?return_run_details=true`: the run it started.
#[derive(Deserialize)]
struct GtRunDetails {
    #[serde(default)]
    workflow_run_id: Option<i64>,
}

/// A file's `ContentsResponse`, as much as a write needs.
#[derive(Deserialize)]
struct GtContent {
    #[serde(default)]
    sha: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
}

/// `PUT`/`POST /repos/{o}/{r}/contents/{path}`.
#[derive(Deserialize)]
struct GtFileWrite {
    #[serde(default)]
    content: Option<GtContent>,
    #[serde(default)]
    commit: Option<GtCommitSha>,
}

#[derive(Deserialize)]
struct GtCommitSha {
    #[serde(default)]
    sha: Option<String>,
}

/// A value Gitea sent, or none when it sent an empty one.
fn some(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.trim().is_empty())
}

/// A time Gitea sent, or none for its zero time (`0001-01-01T00:00:00Z`, a
/// run that has not started or stopped yet).
fn time(v: Option<String>) -> Option<String> {
    some(v).filter(|t| !t.starts_with("0001-01-01"))
}

impl GiteaDriver {
    fn api(auth: &ConnectionAuth, path: &str) -> String {
        format!("{}/api/v1{path}", instance_root(&auth.base_url))
    }

    fn request(
        &self,
        method: reqwest::Method,
        auth: &ConnectionAuth,
        url: &str,
    ) -> reqwest::RequestBuilder {
        self.http
            .request(method, url)
            .header("Authorization", format!("token {}", auth.token))
            .header("Accept", "application/json")
    }

    /// The reply of a GET, or `None` on 404. Any other refusal is an error
    /// that starts `Gitea {status}` and quotes Gitea's own message.
    async fn send(
        &self,
        req: reqwest::RequestBuilder,
    ) -> anyhow::Result<Option<reqwest::Response>> {
        let res = req.send().await?;
        let status = res.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!("Gitea {status}: {}", refusal_text(status, &body));
        }
        Ok(Some(res))
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        auth: &ConnectionAuth,
        path: &str,
    ) -> anyhow::Result<Option<T>> {
        let url = Self::api(auth, path);
        match self
            .send(self.request(reqwest::Method::GET, auth, &url))
            .await?
        {
            Some(res) => Ok(Some(res.json().await?)),
            None => Ok(None),
        }
    }

    async fn repo(&self, auth: &ConnectionAuth, repo_full_path: &str) -> anyhow::Result<GtRepo> {
        let path = repo_path(repo_full_path)?;
        self.get_json(auth, &format!("/repos/{path}"))
            .await?
            .ok_or_else(|| {
                anyhow::anyhow!("Gitea 404: no repository {repo_full_path} through this connection")
            })
    }

    /// `git_ref`, or the repository's default branch when none is named.
    async fn resolve_ref(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<String> {
        match git_ref.map(str::trim).filter(|r| !r.is_empty()) {
            Some(r) => Ok(r.to_owned()),
            None => self.default_branch(auth, repo_full_path).await,
        }
    }

    /// The whole tree at `git_ref`, page by page, and whether it was cut short.
    /// An empty repository has no tree: none, not an error.
    async fn tree(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: &str,
    ) -> anyhow::Result<(Vec<GtTreeEntry>, bool)> {
        let path = repo_path(repo_full_path)?;
        let mut entries = Vec::new();
        for page in 1..=TREE_PAGES {
            let url = Self::api(
                auth,
                &format!(
                    "/repos/{path}/git/trees/{}?recursive=true&per_page={TREE_PAGE}&page={page}",
                    encode(git_ref)
                ),
            );
            let res = self
                .request(reqwest::Method::GET, auth, &url)
                .send()
                .await?;
            let status = res.status();
            if status == StatusCode::NOT_FOUND || status == StatusCode::BAD_REQUEST {
                // 400 "sha not found" is how Gitea answers for a ref an empty
                // repository does not have yet.
                let body = res.text().await.unwrap_or_default();
                if page == 1 && (status == StatusCode::NOT_FOUND || body.contains("not found")) {
                    return Ok((Vec::new(), false));
                }
                anyhow::bail!("Gitea {status}: {}", refusal_text(status, &body));
            }
            if !status.is_success() {
                let body = res.text().await.unwrap_or_default();
                anyhow::bail!("Gitea {status}: {}", refusal_text(status, &body));
            }
            let reply: GtTree = res.json().await?;
            let batch = reply.tree.unwrap_or_default();
            let got = batch.len();
            entries.extend(batch);
            let total = reply.total_count.unwrap_or(entries.len());
            if !reply.truncated || got == 0 || entries.len() >= total {
                return Ok((entries, false));
            }
        }
        tracing::warn!(
            repo = repo_full_path,
            entries = entries.len(),
            "studio-connector: Gitea's tree is longer than the driver reads; the listing is cut short"
        );
        Ok((entries, true))
    }

    /// The body of a request that must succeed, as text; any refusal, 404
    /// included, is an error that starts `Gitea {status}`.
    async fn send_ok(
        &self,
        req: reqwest::RequestBuilder,
        what: &str,
    ) -> anyhow::Result<reqwest::Response> {
        let res = req.send().await?;
        let status = res.status();
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!("Gitea {status} {what}: {}", refusal_text(status, &body));
        }
        Ok(res)
    }

    async fn raw(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<(Option<String>, Vec<u8>)>> {
        let repo = repo_path(repo_full_path)?;
        let file = file_path(path)?;
        let mut url = Self::api(auth, &format!("/repos/{repo}/raw/{file}"));
        if let Some(r) = git_ref.map(str::trim).filter(|r| !r.is_empty()) {
            url.push_str("?ref=");
            url.push_str(&encode(r));
        }
        let Some(res) = self
            .send(self.request(reqwest::Method::GET, auth, &url))
            .await?
        else {
            return Ok(None);
        };
        // The ETag of a raw file is its blob sha.
        let sha = res
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|v| {
                v.trim()
                    .trim_start_matches("W/")
                    .trim_matches('"')
                    .to_owned()
            })
            .filter(|v| !v.is_empty());
        Ok(Some((sha, res.bytes().await?.to_vec())))
    }

    /// Create a repository: under organization `owner` when `is_org`, else
    /// the token's own account. `init` gives it a first commit on `main`.
    async fn make_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
        init: bool,
    ) -> anyhow::Result<CreatedRepository> {
        let name = name.trim();
        if name.is_empty() || name.contains('/') {
            anyhow::bail!("`{name}` is not a repository name");
        }
        let path = match owner.map(str::trim).filter(|o| !o.is_empty()) {
            Some(o) if is_org => format!("/orgs/{}/repos", encode(o)),
            _ => "/user/repos".to_owned(),
        };
        let mut body = serde_json::json!({ "name": name, "private": private, "auto_init": init });
        if init {
            body["default_branch"] = "main".into();
            body["readme"] = "Default".into();
        }
        let url = Self::api(auth, &path);
        let res = self
            .request(reqwest::Method::POST, auth, &url)
            .json(&body)
            .send()
            .await?;
        let status = res.status();
        if !status.is_success() {
            let text = res.text().await.unwrap_or_default();
            anyhow::bail!("Gitea {status}: {}", refusal_text(status, &text));
        }
        let repo: GtRepo = res.json().await?;
        let html_url = repo
            .html_url
            .clone()
            .unwrap_or_else(|| format!("{}/{}", instance_root(&auth.base_url), repo.full_name));
        Ok(CreatedRepository {
            full_name: repo.full_name,
            html_url,
            default_branch: repo.default_branch.unwrap_or_else(|| "main".to_owned()),
        })
    }
}

/// Gitea's own message from a refusal's body, or the body's start; and on a
/// 401/403 the scopes Studio's connection needs.
fn refusal_text(status: StatusCode, body: &str) -> String {
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_owned))
        .unwrap_or_else(|| body.chars().take(200).collect());
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => format!(
            "{message} -- the access token needs the scopes write:repository, \
             write:organization and read:user"
        ),
        _ => message,
    }
}

/// Gitea's mark beside its name: a cup of tea, drawn in `currentColor`. The
/// kit's own art, served with the provider ([`ProviderDriver::icon`]).
const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 9h12v6a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z"/><path d="M16 11h1.5a2.5 2.5 0 0 1 0 5H16"/><path d="M8 3c-.7 1 .7 2 0 3M12 3c-.7 1 .7 2 0 3"/></svg>"#;

#[async_trait]
impl ProviderDriver for GiteaDriver {
    fn provider(&self) -> &'static str {
        "gitea"
    }

    fn display_name(&self) -> &'static str {
        "Gitea"
    }

    fn icon(&self) -> Option<&'static str> {
        Some(ICON)
    }

    fn default_base_url(&self) -> &'static str {
        "https://gitea.com"
    }

    /// Self-hosted is the normal case; a local stand's own Gitea over plain
    /// http only where `STUDIO_PLAIN_HTTP_GIT_HOSTS` lists it.
    fn base_url_rule(&self) -> HostRule {
        HostRule::GitHost
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::SourceCode
    }

    fn credential_hint(&self) -> &'static str {
        "access token (write:repository, write:organization, read:user)"
    }

    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        let user: GtUser = self.get_json(auth, "/user").await?.ok_or_else(|| {
            anyhow::anyhow!("Gitea 404: no /api/v1/user here -- is this a Gitea?")
        })?;
        Ok(DriverIdentity {
            account: user.login,
            display_name: user.full_name.filter(|n| !n.trim().is_empty()),
            avatar_url: user.avatar_url,
            checks: Vec::new(),
        })
    }
}

#[async_trait]
impl studio_kit_ports::pull::ReviewHost for GiteaDriver {
    fn format(&self) -> studio_kit_ports::pull::Format {
        studio_kit_ports::pull::Format::Forge
    }
    fn request_for(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        method: reqwest::Method,
        path: &str,
    ) -> anyhow::Result<reqwest::RequestBuilder> {
        Ok(self.request(
            method,
            auth,
            &Self::api(auth, &format!("/repos/{}{path}", repo_path(repo)?)),
        ))
    }
}

#[async_trait::async_trait]
impl GitHostDriver for GiteaDriver {
    fn review_host(&self) -> Option<&dyn studio_kit_ports::pull::ReviewHost> {
        Some(self)
    }

    async fn list_repositories(
        &self,
        auth: &ConnectionAuth,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteRepo>> {
        // Signed in, the search covers every repository the token can see,
        // private ones and its organizations' included.
        let mut path = format!(
            "/repos/search?limit={}&page=1&sort=updated&order=desc",
            limit.clamp(1, 50)
        );
        if let Some(q) = search.map(str::trim).filter(|q| !q.is_empty()) {
            path.push_str("&q=");
            path.push_str(&encode(q));
        }
        let reply: GtSearch = self.get_json(auth, &path).await?.unwrap_or_default();
        let root = instance_root(&auth.base_url);
        Ok(reply
            .data
            .into_iter()
            .map(|r| RemoteRepo {
                id: r.id.to_string(),
                clone_url: format!("{root}/{}.git", r.full_name),
                name: r.name,
                full_path: r.full_name,
                default_branch: r.default_branch.filter(|b| !b.is_empty()),
                description: r.description.filter(|d| !d.is_empty()),
                visibility: Some(
                    if r.private {
                        "private"
                    } else if r.internal {
                        "internal"
                    } else {
                        "public"
                    }
                    .to_owned(),
                ),
            })
            .collect())
    }

    async fn list_issues(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        since: Option<&str>,
        page: u32,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteIssue>> {
        self.issues(a, repo, since, page, limit).await
    }
    async fn list_pull_requests(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        since: Option<&str>,
        page: u32,
        limit: u32,
    ) -> anyhow::Result<Vec<RemotePullRequest>> {
        self.pulls(a, repo, since, page, limit).await
    }
    async fn pull_request_files(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        n: i64,
    ) -> anyhow::Result<Vec<String>> {
        self.changed_files(a, repo, n).await
    }
    fn comments_per_item(&self) -> bool {
        true
    }
    async fn list_item_comments(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        since: Option<&str>,
        pr: bool,
        n: i64,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        self.notes(a, repo, since, pr, n).await
    }
    fn supports_pull_requests(&self) -> bool {
        true
    }

    fn reads_files(&self) -> bool {
        true
    }
    async fn open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<OpenedPullRequest> {
        self.open_pull(auth, repo, head, base, title, body).await
    }
    async fn find_open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<OpenedPullRequest>> {
        self.find_pull(auth, repo, head, base).await
    }
    async fn create_issue(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<CreatedIssue> {
        self.new_issue(auth, repo, title, body, assignees).await
    }

    async fn list_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RemoteFileList> {
        let git_ref = self.resolve_ref(auth, repo_full_path, git_ref).await?;
        let (entries, truncated) = self.tree(auth, repo_full_path, &git_ref).await?;
        Ok(RemoteFileList {
            files: entries
                .into_iter()
                .filter(|e| e.kind == "blob" || e.kind == "tree")
                .map(|e| RemoteFile {
                    is_dir: e.kind == "tree",
                    path: e.path,
                    sha: e.sha,
                    size: e.size,
                })
                .collect(),
            truncated,
        })
    }

    fn clone_url(&self, base_url: &str, repo_full_path: &str) -> anyhow::Result<String> {
        repo_path(repo_full_path)?;
        let path = repo_full_path.trim().trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        Ok(format!("{}/{path}.git", instance_root(base_url)))
    }

    /// Gitea takes an access token as the password under any user name.
    fn clone_credentials<'a>(&self, token: &'a str) -> (&'static str, &'a str) {
        ("oauth2", token)
    }

    async fn repo_tree(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RepoTree> {
        let git_ref = self.resolve_ref(auth, repo_full_path, git_ref).await?;
        let (entries, truncated) = self.tree(auth, repo_full_path, &git_ref).await?;
        Ok(RepoTree {
            git_ref,
            entries: entries
                .into_iter()
                .filter(|e| e.kind == "blob" || e.kind == "tree")
                .map(|e| RepoTreeEntry {
                    is_dir: e.kind == "tree",
                    path: e.path,
                })
                .collect(),
            truncated,
        })
    }

    async fn read_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<RemoteFileText>> {
        let Some((sha, bytes)) = self.raw(auth, repo_full_path, path, git_ref).await? else {
            return Ok(None);
        };
        let text =
            String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("{path} is not a text file"))?;
        Ok(Some(RemoteFileText { text, sha }))
    }

    async fn read_file_bytes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self
            .raw(auth, repo_full_path, path, git_ref)
            .await?
            .map(|(_, bytes)| bytes))
    }

    async fn list_tags(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<String>> {
        let path = repo_path(repo_full_path)?;
        let tags: Option<Vec<GtTag>> = self
            .get_json(
                auth,
                &format!(
                    "/repos/{path}/tags?page={}&limit={}",
                    page.max(1),
                    per_page.clamp(1, 50)
                ),
            )
            .await?;
        Ok(tags
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.name)
            .collect())
    }

    async fn default_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<String> {
        Ok(self
            .repo(auth, repo_full_path)
            .await?
            .default_branch
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "main".to_owned()))
    }

    async fn branch_head(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
    ) -> anyhow::Result<Option<String>> {
        let path = repo_path(repo_full_path)?;
        // `product/learn` stays two segments: Gitea's route takes the rest
        // of the path as the branch.
        let branch = branch
            .trim()
            .split('/')
            .map(encode)
            .collect::<Vec<_>>()
            .join("/");
        let found: Option<GtBranch> = self
            .get_json(auth, &format!("/repos/{path}/branches/{branch}"))
            .await?;
        Ok(found.map(|b| b.commit.id))
    }

    async fn branches_with_prefix(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        prefix: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let path = repo_path(repo_full_path)?;
        let mut out = Vec::new();
        for page in 1..=100u32 {
            // An empty repository answers `null`, not `[]`.
            let batch: Option<Option<Vec<GtBranch>>> = self
                .get_json(
                    auth,
                    &format!("/repos/{path}/branches?page={page}&limit=50"),
                )
                .await?;
            let batch = batch.flatten().unwrap_or_default();
            let got = batch.len();
            out.extend(
                batch
                    .into_iter()
                    .filter(|b| b.name.starts_with(prefix))
                    .map(|b| (b.name, b.commit.id)),
            );
            if got < 50 {
                break;
            }
        }
        Ok(out)
    }

    async fn create_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        self.make_repository(auth, owner, is_org, name, private, true)
            .await
    }

    async fn list_workflow_runs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: Option<i64>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteWorkflowRun>> {
        // A Gitea workflow's id is its file name, never a number: the sync
        // asks repository-wide (`list_workflows` lists none), and a number
        // asked anyway reads the same.
        let _ = workflow;
        let path = repo_path(repo_full_path)?;
        let runs: Option<GtRuns> = self
            .get_json(
                auth,
                &format!(
                    "/repos/{path}/actions/runs?page={}&limit={}",
                    page.max(1),
                    per_page.clamp(1, LIST_PAGE)
                ),
            )
            .await?;
        Ok(runs
            .unwrap_or_default()
            .workflow_runs
            .into_iter()
            .map(RemoteWorkflowRun::from)
            .collect())
    }

    async fn list_workflow_jobs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        run_id: i64,
    ) -> anyhow::Result<Vec<RemoteWorkflowJob>> {
        let path = repo_path(repo_full_path)?;
        let mut all = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for page in 1..=200 {
            let jobs: Option<GtJobs> = self
                .get_json(
                    auth,
                    &format!(
                        "/repos/{path}/actions/runs/{run_id}/jobs?page={page}&limit={LIST_PAGE}"
                    ),
                )
                .await?;
            let batch = jobs.unwrap_or_default().jobs;
            let last = batch.len() < LIST_PAGE as usize;
            let before = seen.len();
            all.extend(
                batch
                    .into_iter()
                    .filter(|j| seen.insert(j.id))
                    .map(RemoteWorkflowJob::from),
            );
            if last {
                return Ok(all);
            }
            anyhow::ensure!(seen.len() > before, "repeated job page for run {run_id}");
        }
        anyhow::bail!("too many job pages for run {run_id}")
    }

    async fn workflow_job_log(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        job_id: i64,
    ) -> anyhow::Result<String> {
        let path = repo_path(repo_full_path)?;
        let url = Self::api(auth, &format!("/repos/{path}/actions/jobs/{job_id}/logs"));
        let res = self
            .send_ok(
                self.request(reqwest::Method::GET, auth, &url),
                &format!("reading the log of job {job_id} of {repo_full_path}"),
            )
            .await?;
        let bytes = res.bytes().await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn list_build_artifacts(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteBuildArtifact>> {
        // Gitea's list has no pages: all of it is page 1.
        let _ = per_page;
        if page > 1 {
            return Ok(Vec::new());
        }
        let path = repo_path(repo_full_path)?;
        let listed: Option<GtArtifacts> = self
            .get_json(auth, &format!("/repos/{path}/actions/artifacts"))
            .await?;
        Ok(listed
            .unwrap_or_default()
            .artifacts
            .into_iter()
            .map(RemoteBuildArtifact::from)
            .collect())
    }

    /// No link a browser could follow: Gitea's signed address is its own,
    /// which nobody but Studio reaches in a Glasshouse instance.
    async fn download_link(
        &self,
        _auth: &ConnectionAuth,
        _repo_full_path: &str,
        _target: DownloadTarget,
    ) -> anyhow::Result<String> {
        Err(DownloadNeedsProxy { provider: "Gitea" }.into())
    }

    /// An artifact's zip, fetched by Studio: `…/artifacts/{id}/zip` answers
    /// a 302 to a signed address. One on the connection's own host gets the
    /// token again; one elsewhere is fetched as anyone would, without it.
    async fn download(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<reqwest::Response> {
        let DownloadTarget::BuildArtifact(id) = target else {
            anyhow::bail!("Gitea releases are not read through this connection yet");
        };
        let path = repo_path(repo_full_path)?;
        let url = Self::api(auth, &format!("/repos/{path}/actions/artifacts/{id}/zip"));
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let res = client
            .get(&url)
            .header("Authorization", format!("token {}", auth.token))
            .send()
            .await?;
        let status = res.status();
        if !status.is_redirection() {
            if !status.is_success() {
                let body = res.text().await.unwrap_or_default();
                anyhow::bail!(
                    "Gitea {status} downloading artifact {id} of {repo_full_path}: {}",
                    refusal_text(status, &body)
                );
            }
            return Ok(res);
        }
        let location = res
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| anyhow::anyhow!("Gitea redirected the download nowhere"))?;
        let root = reqwest::Url::parse(&format!("{}/", instance_root(&auth.base_url)))?;
        let target = root.join(location)?;
        let mut get = self.http.get(target.clone());
        if target.origin() == root.origin() {
            get = get.header("Authorization", format!("token {}", auth.token));
        }
        Ok(get.send().await?.error_for_status()?)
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
        let repo = repo_path(repo_full_path)?;
        let encoded = file_path(path)?;
        let written_path = path.trim().trim_matches('/').to_owned();
        let branch = branch.map(str::trim).filter(|b| !b.is_empty());
        let url = Self::api(auth, &format!("/repos/{repo}/contents/{encoded}"));
        // Gitea replaces a file only when told the blob it replaces, and
        // creates one only with POST: read first.
        let mut probe = url.clone();
        if let Some(b) = branch {
            probe.push_str("?ref=");
            probe.push_str(&encode(b));
        }
        let prior: Option<String> = match self
            .send(self.request(reqwest::Method::GET, auth, &probe))
            .await?
        {
            None => None,
            Some(res) => {
                let found: serde_json::Value = res.json().await?;
                if !found.is_object() {
                    anyhow::bail!("{written_path} is a directory in {repo_full_path}");
                }
                Some(
                    found
                        .get("sha")
                        .and_then(|s| s.as_str())
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| anyhow::anyhow!("Gitea named no blob for {written_path}"))?
                        .to_owned(),
                )
            }
        };
        let mut body = serde_json::json!({
            "message": message,
            "content": BASE64.encode(content.as_bytes()),
        });
        if let Some(b) = branch {
            body["branch"] = b.into();
        }
        let method = match &prior {
            Some(sha) => {
                body["sha"] = sha.as_str().into();
                reqwest::Method::PUT
            }
            None => reqwest::Method::POST,
        };
        let res = self
            .send_ok(
                self.request(method, auth, &url).json(&body),
                &format!("writing {written_path} in {repo_full_path}"),
            )
            .await?;
        let written: GtFileWrite = res.json().await?;
        let file = written
            .content
            .ok_or_else(|| anyhow::anyhow!("Gitea accepted the write but reported no file"))?;
        Ok(WrittenFile {
            path: written_path,
            branch: branch.map(str::to_owned),
            sha: file.sha.unwrap_or_default(),
            commit: written.commit.and_then(|c| some(c.sha)),
            url: some(file.html_url),
            updated: prior.is_some(),
        })
    }

    /// `workflow` is the workflow's file name (`build.yml`), which is what a
    /// Gitea workflow's id is. Gitea answers the run it started; it is
    /// logged, and arrives in the next sync like any other.
    async fn dispatch_workflow(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: &str,
        git_ref: &str,
    ) -> anyhow::Result<()> {
        self.dispatch_run(auth, repo_full_path, workflow, git_ref)
            .await
            .map(|_| ())
    }

    async fn create_empty_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        self.make_repository(auth, owner, is_org, name, private, false)
            .await
    }
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;

impl GiteaDriver {
    async fn dispatch_run(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: &str,
        git_ref: &str,
    ) -> anyhow::Result<Option<i64>> {
        let path = repo_path(repo_full_path)?;
        let workflow = workflow.trim();
        if workflow.is_empty() || workflow.contains('/') {
            anyhow::bail!("a Gitea workflow is its file name (`build.yml`), not `{workflow}`");
        }
        let url = Self::api(
            auth,
            &format!(
                "/repos/{path}/actions/workflows/{}/dispatches?return_run_details=true",
                encode(workflow)
            ),
        );
        let res = self
            .send_ok(
                self.request(reqwest::Method::POST, auth, &url)
                    .json(&serde_json::json!({ "ref": git_ref })),
                &format!("starting {workflow} on {repo_full_path}@{git_ref}"),
            )
            .await?;
        if res.status() == StatusCode::OK
            && let Ok(details) = res.json::<GtRunDetails>().await
            && let Some(run) = details.workflow_run_id
        {
            tracing::info!(
                repo = repo_full_path,
                workflow,
                run,
                "studio-connector: Gitea started a workflow run"
            );
            return Ok(Some(run));
        }
        Ok(None)
    }
}
