use super::*;
use studio_kit_ports::git_host::RemoteComment;
use studio_kit_ports::repositories::{CreatedIssue, OpenedPullRequest};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Deserialize)]
struct Login {
    login: String,
}
#[derive(Deserialize)]
struct Named {
    name: String,
}
#[derive(Deserialize)]
struct Branch {
    #[serde(rename = "ref")]
    name: String,
    sha: Option<String>,
    repo: Option<RepoName>,
}
#[derive(Deserialize)]
struct RepoName {
    full_name: String,
}
#[derive(Deserialize)]
struct Item {
    id: i64,
    number: i64,
    title: String,
    state: String,
    user: Option<Login>,
    body: Option<String>,
    html_url: Option<String>,
    created_at: Option<String>,
    updated_at: Option<String>,
    labels: Option<Vec<Named>>,
    milestone: Option<NamedTitle>,
    head: Option<Branch>,
    base: Option<Branch>,
    merged: Option<bool>,
    merge_commit_sha: Option<String>,
    draft: Option<bool>,
    requested_reviewers: Option<Vec<Login>>,
    requested_reviewers_teams: Option<Vec<Named>>,
    assignees: Option<Vec<Login>>,
}
#[derive(Deserialize)]
struct NamedTitle {
    title: String,
}
#[derive(Deserialize)]
struct Note {
    id: i64,
    user: Option<Login>,
    body: Option<String>,
    html_url: Option<String>,
    created_at: Option<String>,
    updated_at: Option<String>,
    submitted_at: Option<String>,
    state: Option<String>,
}
#[derive(Deserialize)]
struct ChangedFile {
    filename: String,
}
#[derive(Deserialize)]
struct Created {
    number: i64,
    html_url: Option<String>,
}

fn recent(date: Option<&str>, since: Option<&str>) -> bool {
    let parse = |s: &str| OffsetDateTime::parse(s, &Rfc3339).ok();
    match (date.and_then(parse), since.and_then(parse)) {
        (Some(d), Some(s)) => d >= s,
        _ => true,
    }
}
fn logins(users: Option<Vec<Login>>) -> Vec<String> {
    users
        .unwrap_or_default()
        .into_iter()
        .map(|u| u.login)
        .collect()
}
impl Item {
    fn pull(self) -> RemotePullRequest {
        let merged = self.merged.unwrap_or(false);
        RemotePullRequest {
            id: self.id.to_string(),
            number: self.number,
            title: self.title,
            state: if merged { "merged".into() } else { self.state },
            author: self.user.map(|u| u.login),
            body: self.body,
            url: self.html_url,
            head_sha: self.head.as_ref().and_then(|b| b.sha.clone()),
            source_branch: self.head.map(|b| b.name),
            target_branch: self.base.map(|b| b.name),
            merged,
            created_at: self.created_at,
            updated_at: self.updated_at,
            draft: self.draft,
            requested_reviewers: logins(self.requested_reviewers),
            requested_teams: self
                .requested_reviewers_teams
                .unwrap_or_default()
                .into_iter()
                .map(|t| t.name)
                .collect(),
            assignees: logins(self.assignees),
            merge_sha: self.merge_commit_sha,
        }
    }
    fn issue(self) -> RemoteIssue {
        RemoteIssue {
            id: self.id.to_string(),
            number: self.number,
            title: self.title,
            state: self.state,
            author: self.user.map(|u| u.login),
            body: self.body,
            url: self.html_url,
            created_at: self.created_at,
            updated_at: self.updated_at,
            labels: self
                .labels
                .unwrap_or_default()
                .into_iter()
                .map(|l| l.name)
                .collect(),
            parent: None,
            iteration: self.milestone.map(|m| m.title),
        }
    }
}

impl GiteaDriver {
    async fn page_items<T: DeserializeOwned>(
        &self,
        a: &ConnectionAuth,
        path: &str,
        page: u32,
        limit: u32,
    ) -> anyhow::Result<Vec<T>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        self.get_json(
            a,
            &format!(
                "{path}{sep}page={}&limit={}",
                page.max(1),
                limit.clamp(1, 100)
            ),
        )
        .await?
        .ok_or_else(|| anyhow::anyhow!("Gitea collection not found"))
    }
    async fn all_items<T: DeserializeOwned>(
        &self,
        a: &ConnectionAuth,
        path: &str,
    ) -> anyhow::Result<Vec<T>> {
        let mut out = Vec::new();
        for page in 1..=200 {
            let batch = self.page_items::<T>(a, path, page, 50).await?;
            if batch.is_empty() {
                return Ok(out);
            }
            out.extend(batch);
        }
        anyhow::bail!("Gitea collection exceeds the page limit")
    }
    pub(super) async fn issues(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        since: Option<&str>,
        page: u32,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteIssue>> {
        let mut path = format!("/repos/{}/issues?type=issues&state=all", repo_path(repo)?);
        if let Some(s) = since {
            path.push_str(&format!("&since={}", encode(s)))
        }
        Ok(self
            .page_items::<Item>(a, &path, page, limit)
            .await?
            .into_iter()
            .map(Item::issue)
            .collect())
    }
    pub(super) async fn pulls(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        since: Option<&str>,
        page: u32,
        limit: u32,
    ) -> anyhow::Result<Vec<RemotePullRequest>> {
        let path = format!(
            "/repos/{}/pulls?state=all&sort=recentupdate",
            repo_path(repo)?
        );
        Ok(self
            .page_items::<Item>(a, &path, page, limit)
            .await?
            .into_iter()
            .filter(|i| recent(i.updated_at.as_deref(), since))
            .map(Item::pull)
            .collect())
    }
    pub(super) async fn changed_files(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        n: i64,
    ) -> anyhow::Result<Vec<String>> {
        Ok(self
            .all_items::<ChangedFile>(a, &format!("/repos/{}/pulls/{n}/files", repo_path(repo)?))
            .await?
            .into_iter()
            .map(|f| f.filename)
            .collect())
    }
    pub(super) async fn notes(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        since: Option<&str>,
        pr: bool,
        n: i64,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        let path = repo_path(repo)?;
        let mut out = Vec::new();
        for review in [false, true] {
            if review && !pr {
                break;
            }
            let route = if review {
                format!("/repos/{path}/pulls/{n}/reviews")
            } else {
                format!("/repos/{path}/issues/{n}/comments")
            };
            for note in self.all_items::<Note>(a, &route).await? {
                let created_at = note.created_at.or(note.submitted_at);
                let updated_at = note.updated_at.or_else(|| created_at.clone());
                if !recent(updated_at.as_deref(), since) {
                    continue;
                }
                let (id, body) = if review {
                    (
                        format!("review-{}", note.id),
                        Some(format!(
                            "{}: {}",
                            note.state.unwrap_or_default(),
                            note.body.unwrap_or_default()
                        )),
                    )
                } else {
                    (note.id.to_string(), note.body)
                };
                out.push(RemoteComment {
                    id,
                    target_number: n,
                    target_is_pull_request: Some(pr),
                    author: note.user.map(|u| u.login),
                    body,
                    url: note.html_url,
                    created_at,
                    updated_at,
                })
            }
        }
        Ok(out)
    }
    pub(super) async fn find_pull(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<OpenedPullRequest>> {
        let path = format!("/repos/{}/pulls?state=open", repo_path(repo)?);
        for page in 1..=200 {
            let batch = self.page_items::<Item>(a, &path, page, 50).await?;
            if batch.is_empty() {
                return Ok(None);
            }
            for i in batch {
                if i.head.as_ref().is_some_and(|b| {
                    b.name == head
                        && b.repo
                            .as_ref()
                            .is_some_and(|r| r.full_name.eq_ignore_ascii_case(repo))
                }) && i.base.is_some_and(|b| b.name == base)
                {
                    return Ok(Some(OpenedPullRequest {
                        number: i.number,
                        url: i.html_url,
                        created: false,
                    }));
                }
            }
        }
        anyhow::bail!("too many open pull requests")
    }
    pub(super) async fn open_pull(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<OpenedPullRequest> {
        if let Some(p) = self.find_pull(a, repo, head, base).await? {
            return Ok(p);
        }
        let url = Self::api(a, &format!("/repos/{}/pulls", repo_path(repo)?));
        let r=self.request(reqwest::Method::POST,a,&url).json(&serde_json::json!({"head":head,"base":base,"title":title,"body":body.unwrap_or_default()})).send().await?;
        if matches!(
            r.status(),
            StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY
        ) && let Some(p) = self.find_pull(a, repo, head, base).await?
        {
            return Ok(p);
        }
        let p = r.error_for_status()?.json::<Created>().await?;
        Ok(OpenedPullRequest {
            number: p.number,
            url: p.html_url,
            created: true,
        })
    }
    pub(super) async fn new_issue(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<CreatedIssue> {
        let url = Self::api(a, &format!("/repos/{}/issues", repo_path(repo)?));
        let i = self
            .send_ok(
                self.request(reqwest::Method::POST, a, &url)
                    .json(&serde_json::json!({"title":title,"body":body,"assignees":assignees})),
                "opening issue",
            )
            .await?
            .json::<Created>()
            .await?;
        Ok(CreatedIssue {
            number: i.number,
            url: i.html_url,
        })
    }
}
