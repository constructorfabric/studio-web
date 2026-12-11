//! Gitea driver: the installation's own Git (Glasshouse, where a vendor's
//! snapshots land and the company works -- docs/glasshouse-plan.md "Decision:
//! Studio does not host Git").
//!
//! What a project source and a vendor snapshot need, and no more: whose the
//! token is, the repositories it reaches, a clone over http(s) with the token,
//! an empty repository made in an organization, the tree, a file, branches and
//! tags. Issues and pull requests are not read yet: a sync of a Gitea source
//! lists none rather than failing (the files come from its clone), and
//! comments, commits and CI runs are refused in the provider's words, which
//! the sync logs and goes on past.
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

use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::driver::{
    ConnectionAuth, ConnectorCategory, ConnectorDriver, CreatedRepository, DriverIdentity,
    RemoteFile, RemoteFileList, RemoteFileText, RemoteIssue, RemotePullRequest, RemoteRepo,
    RepoTree, RepoTreeEntry,
};
use super::url_guard::HostRule;

/// Entries per page of a tree; Gitea caps a page at its own maximum anyway.
const TREE_PAGE: u32 = 1000;
/// Pages of one tree before the listing says it was cut short.
const TREE_PAGES: u32 = 200;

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

#[async_trait]
impl ConnectorDriver for GiteaDriver {
    fn provider(&self) -> &'static str {
        "gitea"
    }

    fn display_name(&self) -> &'static str {
        "Gitea"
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

    /// Not read from Gitea yet: none, so a sync goes on with the files.
    async fn list_issues(
        &self,
        _auth: &ConnectionAuth,
        repo_full_path: &str,
        _since: Option<&str>,
        page: u32,
        _per_page: u32,
    ) -> anyhow::Result<Vec<RemoteIssue>> {
        if page <= 1 {
            tracing::info!(
                repo = repo_full_path,
                "studio-connector: issues are not supported for Gitea yet; none are read"
            );
        }
        Ok(Vec::new())
    }

    /// Not read from Gitea yet: none, so a sync goes on with the files.
    async fn list_pull_requests(
        &self,
        _auth: &ConnectionAuth,
        repo_full_path: &str,
        _since: Option<&str>,
        page: u32,
        _per_page: u32,
    ) -> anyhow::Result<Vec<RemotePullRequest>> {
        if page <= 1 {
            tracing::info!(
                repo = repo_full_path,
                "studio-connector: pull requests are not supported for Gitea yet; none are read"
            );
        }
        Ok(Vec::new())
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
#[path = "gitea_tests.rs"]
mod tests;
