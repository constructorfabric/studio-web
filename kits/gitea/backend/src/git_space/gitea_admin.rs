//! The few calls of Gitea's API a Git space is made with: organizations,
//! users (admin API), teams and access tokens. Every refusal is an error that
//! starts `Gitea {status}` and quotes Gitea's own message; a 404 on a read is
//! `None`. A token never appears in an error or a log line.
//!
//! Auth: `Authorization: token <t>` with the provisioning token (an
//! administrator's, `write:admin`), except for a user's own access tokens,
//! which Gitea makes only for a caller signed in as that user with a password
//! (`reqBasicOrRevProxyAuth` on `/users/{username}/tokens`; an admin token
//! with `Sudo` is refused there).

use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::driver::instance_root;

/// The scopes of the service user's token: what a project source, a session's
/// clone and push and a vendor snapshot need in its own organization.
/// `write:organization` because Gitea checks that category on
/// `POST /orgs/{org}/repos`; the user is a team member, not an owner, so it
/// cannot change the organization's settings or teams with it.
/// `write:issue` because a preview's address is a comment on its pull request.
pub const SERVICE_TOKEN_SCOPES: [&str; 4] = [
    "write:repository",
    "write:organization",
    "read:user",
    "write:issue",
];

/// The scopes Studio's provisioning token is minted with at boot.
pub const PROVISIONER_TOKEN_SCOPES: [&str; 4] = [
    "write:admin",
    "write:organization",
    "write:repository",
    "read:user",
];

/// An installation's Gitea, as an administrator reaches it.
pub struct GiteaAdmin {
    http: reqwest::Client,
    root: String,
    token: String,
}

#[derive(Debug, Deserialize)]
pub struct GtOrg {
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Deserialize)]
pub struct GtUser {
    /// Gitea's id of the user: what its events name a pusher by.
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub full_name: String,
}

#[derive(Debug, Deserialize)]
pub struct GtTeam {
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Deserialize)]
struct GtToken {
    #[serde(default)]
    sha1: String,
}

/// One of a user's access tokens, as Gitea lists them: never its value.
#[derive(Debug, Deserialize)]
struct GtTokenEntry {
    id: i64,
    #[serde(default)]
    name: String,
}

/// The scopes of a person's session token: clone, fetch and push in the
/// repositories their teams give them, and nothing of the organization's.
pub const PERSON_TOKEN_SCOPES: [&str; 2] = ["write:repository", "read:user"];

/// The prefix of a person's session tokens' names; the rest is the second
/// it was made at, which says when it is stale.
pub const PERSON_TOKEN_PREFIX: &str = "studio-session-";

/// The HTTP client the Git space's calls go through.
pub fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("constructor-studio")
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(60))
        .build()?)
}

/// Gitea's message out of a refusal's body, without echoing anything long.
fn message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_owned))
        .unwrap_or_else(|| body.chars().take(200).collect())
}

/// Percent-encode one path segment.
fn seg(s: &str) -> String {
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

/// What a create answered: made, or refused because the name is taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Created {
    Made,
    Taken,
}

impl GiteaAdmin {
    pub async fn protection(&self, repo: &str, approvals: Option<u32>) -> anyhow::Result<Value> {
        let (org, name) = repo
            .split_once('/')
            .ok_or_else(|| anyhow::anyhow!("expected owner/repository"))?;
        let path = format!("/repos/{}/{}", seg(org), seg(name));
        let repository = self
            .get::<Value>(&path)
            .await?
            .ok_or_else(|| anyhow::anyhow!("repository not found"))?;
        let branch = repository["default_branch"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing default branch"))?;
        let rules = format!("{path}/branch_protections");
        let rule = format!("{rules}/{}", seg(branch));
        let mut current = self.get::<Value>(&rule).await?;
        if let Some(n) = approvals {
            anyhow::ensure!((1..=100).contains(&n), "expected 1 to 100 approvals");
            let mut checks = current
                .as_ref()
                .and_then(|v| v["status_check_contexts"].as_array())
                .cloned()
                .unwrap_or_default();
            if !checks.iter().any(|s| s == "studio/build") {
                checks.push(json!("studio/build"))
            }
            let mut body = json!({"enable_push":false,"enable_push_whitelist":false,"enable_force_push":false,"enable_force_push_allowlist":false,"required_approvals":n,"enable_status_check":true,"status_check_contexts":checks});
            let req = if current.is_some() {
                self.req(Method::PATCH, &rule)
            } else {
                body["rule_name"] = json!(branch);
                body["branch_name"] = json!(branch);
                self.req(Method::POST, &rules)
            };
            req.json(&body).send().await?.error_for_status()?;
            current = self.get::<Value>(&rule).await?;
        }
        let v = current.unwrap_or(Value::Null);
        let required = v["required_approvals"].as_u64().unwrap_or(0);
        let restricted = protected(&v);
        if let Some(n) = approvals {
            anyhow::ensure!(
                restricted && required == u64::from(n),
                "the host did not apply branch protection"
            )
        }
        Ok(
            json!({"branch":branch,"restricted":restricted,"required_approvals":required,"checks":v["status_check_contexts"],"force_push":v["enable_force_push"]}),
        )
    }
    pub fn new(http: reqwest::Client, base_url: &str, token: &str) -> Self {
        Self {
            http,
            root: instance_root(base_url).to_owned(),
            token: token.to_owned(),
        }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{path}", self.root)
    }

    pub(super) fn req(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, self.url(path))
            .header("Authorization", format!("token {}", self.token))
            .header("Accept", "application/json")
    }

    async fn fail(res: reqwest::Response) -> anyhow::Error {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        anyhow::anyhow!("Gitea {status}: {}", message(&body))
    }

    async fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> anyhow::Result<Option<T>> {
        let res = self.req(Method::GET, path).send().await?;
        if res.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !res.status().is_success() {
            return Err(Self::fail(res).await);
        }
        Ok(Some(res.json().await?))
    }

    /// A create: made (2xx), taken (409 or 422: Gitea says a name is in use
    /// with either, and users and organizations share one namespace), or an
    /// error.
    async fn create(&self, path: &str, body: Value) -> anyhow::Result<(Created, Option<Value>)> {
        let res = self.req(Method::POST, path).json(&body).send().await?;
        let status = res.status();
        if status == StatusCode::CONFLICT || status == StatusCode::UNPROCESSABLE_ENTITY {
            return Ok((Created::Taken, None));
        }
        if !status.is_success() {
            return Err(Self::fail(res).await);
        }
        Ok((Created::Made, res.json().await.ok()))
    }

    pub async fn ensure_hook(&self, org: &str, url: &str, secret: &str) -> anyhow::Result<()> {
        let path = format!("/orgs/{}/hooks", seg(org));
        let mut hook = None;
        for page in 1..=100 {
            let hooks = self
                .get::<Vec<Value>>(&format!("{path}?limit=50&page={page}"))
                .await?
                .ok_or_else(|| anyhow::anyhow!("organization hooks unavailable"))?;
            if hooks.is_empty() {
                break;
            }
            if let Some(id) = hooks
                .iter()
                .find(|v| v["config"]["url"] == url)
                .and_then(|v| v["id"].as_i64())
            {
                hook = Some(id);
                break;
            }
            anyhow::ensure!(page < 100, "too many organization hooks");
        }
        let body = serde_json::json!({"type":"gitea","active":true,"config":{"url":url,"content_type":"json","secret":secret},"events":["push","pull_request","pull_request_sync","pull_request_review","pull_request_review_approved","pull_request_review_rejected","pull_request_review_comment","status","workflow_run","workflow_job"]});
        let req = match hook {
            Some(id) => self.req(Method::PATCH, &format!("{path}/{id}")),
            None => self.req(Method::POST, &path),
        };
        let status = req.json(&body).send().await?.status();
        anyhow::ensure!(status.is_success(), "organization hook refused ({status})");
        Ok(())
    }

    pub async fn org(&self, name: &str) -> anyhow::Result<Option<GtOrg>> {
        self.get(&format!("/orgs/{}", seg(name))).await
    }

    /// A private organization, owned by the provisioning administrator.
    pub async fn create_org(
        &self,
        name: &str,
        full_name: &str,
        description: &str,
    ) -> anyhow::Result<Created> {
        let body = json!({
            "username": name,
            "full_name": full_name,
            "description": description,
            "visibility": "private",
            "repo_admin_change_team_access": false,
        });
        Ok(self.create("/orgs", body).await?.0)
    }

    pub async fn user(&self, name: &str) -> anyhow::Result<Option<GtUser>> {
        self.get(&format!("/users/{}", seg(name))).await
    }

    /// A restricted, private user that never has to change its password:
    /// it sees only the organizations and repositories it is a member of.
    pub async fn create_user(
        &self,
        name: &str,
        full_name: &str,
        email: &str,
        password: &str,
    ) -> anyhow::Result<Created> {
        let body = json!({
            "username": name,
            "login_name": name,
            "full_name": full_name,
            "email": email,
            "password": password,
            "must_change_password": false,
            "send_notify": false,
            "restricted": true,
            "visibility": "private",
            "source_id": 0,
        });
        Ok(self.create("/admin/users", body).await?.0)
    }

    /// Give the user a new password (the old one was never kept).
    pub async fn set_password(&self, name: &str, password: &str) -> anyhow::Result<()> {
        let body = json!({
            "login_name": name,
            "source_id": 0,
            "password": password,
            "must_change_password": false,
        });
        let res = self
            .req(Method::PATCH, &format!("/admin/users/{}", seg(name)))
            .json(&body)
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(Self::fail(res).await);
        }
        Ok(())
    }

    /// The organization's team named `name`, if it has one.
    pub async fn team_named(&self, org: &str, name: &str) -> anyhow::Result<Option<GtTeam>> {
        let teams: Vec<GtTeam> = self
            .get(&format!("/orgs/{}/teams?limit=50", seg(org)))
            .await?
            .unwrap_or_default();
        Ok(teams.into_iter().find(|t| t.name == name))
    }

    pub async fn team(&self, id: i64) -> anyhow::Result<Option<GtTeam>> {
        self.get(&format!("/teams/{id}")).await
    }

    /// A team with write on every repository of the organization, whose
    /// members may create repositories in it.
    pub async fn create_team(&self, org: &str, name: &str) -> anyhow::Result<GtTeam> {
        let body = team_body(name);
        match self
            .create(&format!("/orgs/{}/teams", seg(org)), body)
            .await?
        {
            (Created::Made, Some(v)) => serde_json::from_value(v)
                .map_err(|e| anyhow::anyhow!("Gitea answered a team it cannot describe: {e}")),
            (Created::Made, None) => {
                Err(anyhow::anyhow!("Gitea made a team and did not say which"))
            }
            (Created::Taken, _) => self.team_named(org, name).await?.ok_or_else(|| {
                anyhow::anyhow!("Gitea says the team `{name}` exists but lists none")
            }),
        }
    }

    /// A project's team (#1330): write on the repositories it is given
    /// ([`Self::add_team_repo`]) and no other, no repository of its own to
    /// make. Made on first need.
    pub async fn project_team(&self, org: &str, name: &str) -> anyhow::Result<GtTeam> {
        if let Some(team) = self.team_named(org, name).await? {
            return Ok(team);
        }
        let mut body = team_body(name);
        body["description"] = Value::from("A Studio project's people: write on its repositories");
        body["includes_all_repositories"] = Value::from(false);
        body["can_create_org_repo"] = Value::from(false);
        match self
            .create(&format!("/orgs/{}/teams", seg(org)), body)
            .await?
        {
            (Created::Made, Some(v)) => serde_json::from_value(v)
                .map_err(|e| anyhow::anyhow!("Gitea answered a team it cannot describe: {e}")),
            _ => self.team_named(org, name).await?.ok_or_else(|| {
                anyhow::anyhow!("Gitea did not make the team `{name}` and lists none")
            }),
        }
    }

    /// Give team `id` repository `repo` of `org`; giving it twice changes
    /// nothing.
    pub async fn add_team_repo(&self, team: i64, org: &str, repo: &str) -> anyhow::Result<()> {
        let res = self
            .req(
                Method::PUT,
                &format!("/teams/{team}/repos/{}/{}", seg(org), seg(repo)),
            )
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(Self::fail(res).await);
        }
        Ok(())
    }

    /// Add `user` to team `id`; adding a member twice changes nothing.
    pub async fn add_member(&self, team: i64, user: &str) -> anyhow::Result<()> {
        let res = self
            .req(Method::PUT, &format!("/teams/{team}/members/{}", seg(user)))
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(Self::fail(res).await);
        }
        Ok(())
    }

    /// Take `user` out of team `id`; one who is not a member changes nothing.
    pub async fn remove_member(&self, team: i64, user: &str) -> anyhow::Result<()> {
        let res = self
            .req(
                Method::DELETE,
                &format!("/teams/{team}/members/{}", seg(user)),
            )
            .send()
            .await?;
        if !res.status().is_success() && res.status() != StatusCode::NOT_FOUND {
            return Err(Self::fail(res).await);
        }
        Ok(())
    }

    /// Delete `user`'s session tokens ([`PERSON_TOKEN_PREFIX`]) for which
    /// `stale` says yes, given the second each was made at and the session
    /// tag its name ends in; made as that user (basic auth with a password
    /// set just before). Gitea's tokens do not expire on their own, so this
    /// is what keeps a person's tokens short-lived.
    pub async fn drop_person_tokens(
        &self,
        user: &str,
        password: &str,
        stale: impl Fn(u64, &str) -> bool,
    ) -> anyhow::Result<()> {
        let tokens = format!("/users/{}/tokens", seg(user));
        let res = self
            .http
            .get(self.url(&format!("{tokens}?limit=50")))
            .basic_auth(user, Some(password))
            .header("Accept", "application/json")
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(Self::fail(res).await);
        }
        let listed: Vec<GtTokenEntry> = res.json().await?;
        for token in listed {
            let Some(rest) = token.name.strip_prefix(PERSON_TOKEN_PREFIX) else {
                continue;
            };
            let (made, tag) = rest.split_once('-').unwrap_or((rest, ""));
            if !stale(made.parse().unwrap_or(0), tag) {
                continue;
            }
            let res = self
                .http
                .delete(self.url(&format!("{tokens}/{}", token.id)))
                .basic_auth(user, Some(password))
                .header("Accept", "application/json")
                .send()
                .await?;
            if !res.status().is_success() && res.status() != StatusCode::NOT_FOUND {
                return Err(Self::fail(res).await);
            }
        }
        Ok(())
    }

    /// A new session token of `user` for session `tag`, made at second
    /// `now_secs`, as that user.
    pub async fn new_person_token(
        &self,
        user: &str,
        password: &str,
        now_secs: u64,
        tag: &str,
    ) -> anyhow::Result<String> {
        let tokens = format!("/users/{}/tokens", seg(user));
        let name = format!(
            "{PERSON_TOKEN_PREFIX}{now_secs}-{tag}-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..6]
        );
        let res = self
            .http
            .post(self.url(&tokens))
            .basic_auth(user, Some(password))
            .header("Accept", "application/json")
            .json(&json!({ "name": name, "scopes": PERSON_TOKEN_SCOPES }))
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(Self::fail(res).await);
        }
        let token: GtToken = res.json().await?;
        if token.sha1.is_empty() {
            anyhow::bail!("Gitea made a token and did not hand it over");
        }
        Ok(token.sha1)
    }

    /// A new access token for `user`, made as that user (basic auth): the
    /// one named `name` is deleted first, so asking again replaces it.
    pub async fn issue_token(
        &self,
        user: &str,
        password: &str,
        name: &str,
        scopes: &[&str],
    ) -> anyhow::Result<String> {
        let tokens = format!("/users/{}/tokens", seg(user));
        let res = self
            .http
            .delete(self.url(&format!("{tokens}/{}", seg(name))))
            .basic_auth(user, Some(password))
            .header("Accept", "application/json")
            .send()
            .await?;
        if !res.status().is_success() && res.status() != StatusCode::NOT_FOUND {
            return Err(Self::fail(res).await);
        }
        let res = self
            .http
            .post(self.url(&tokens))
            .basic_auth(user, Some(password))
            .header("Accept", "application/json")
            .json(&json!({ "name": name, "scopes": scopes }))
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(Self::fail(res).await);
        }
        let token: GtToken = res.json().await?;
        if token.sha1.is_empty() {
            anyhow::bail!("Gitea made a token and did not hand it over");
        }
        Ok(token.sha1)
    }
}

/// A random password that is used once, to make a token, and never kept.
pub fn one_time_password() -> String {
    format!(
        "{}{}Aa1!",
        uuid::Uuid::new_v4().simple(),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    )
}

/// The service user's address: under Gitea's own no-reply host for the
/// installation, never delivered to anyone.
pub fn service_email(user: &str, root: &str) -> String {
    let host = reqwest::Url::parse(root)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .filter(|h| h.contains('.'))
        .unwrap_or_else(|| "studio.local".to_owned());
    format!("{user}@noreply.{host}")
}

/// What `create_team` sends. Only `units_map`: Gitea refuses a team that sets
/// both `units` and `units_map` ("only one of units or units_map can be
/// set"), and `units_map` is the one that carries the access per unit.
fn team_body(name: &str) -> Value {
    let units_map: serde_json::Map<String, Value> = [
        "repo.code",
        "repo.issues",
        "repo.pulls",
        "repo.releases",
        "repo.wiki",
    ]
    .iter()
    .map(|u| ((*u).to_owned(), Value::from("write")))
    .collect();
    json!({
        "name": name,
        "description": "Studio's service user: write on every repository",
        "permission": "write",
        "includes_all_repositories": true,
        "can_create_org_repo": true,
        "units_map": units_map,
    })
}

#[cfg(test)]
mod team_body_tests {
    use super::team_body;

    #[test]
    fn a_team_names_its_units_once_as_a_map() {
        let body = team_body("studio");
        assert!(
            body.get("units").is_none(),
            "Gitea refuses units next to units_map"
        );
        let map = body["units_map"].as_object().expect("units_map");
        assert_eq!(map.len(), 5);
        assert!(map.values().all(|v| v == "write"));
        assert_eq!(body["permission"], "write");
    }
}

fn protected(row: &Value) -> bool {
    row["enable_push"] == false
        && row["enable_push_whitelist"] != true
        && row["enable_force_push"] == false
        && row["enable_force_push_allowlist"] != true
        && row["required_approvals"].as_u64().is_some_and(|n| n > 0)
        && row["enable_status_check"] == true
        && row["status_check_contexts"]
            .as_array()
            .is_some_and(|list| list.iter().any(|s| s == "studio/build"))
}
#[test]
fn branch_protection_requires_the_exact_build_and_no_push() {
    let mut row = json!({"enable_push":false,"enable_force_push":false,"required_approvals":2,"enable_status_check":true,"status_check_contexts":["studio/build"]});
    assert!(protected(&row));
    row["enable_force_push"] = json!(true);
    assert!(!protected(&row));
    row["enable_force_push"] = json!(false);
    row["status_check_contexts"] = json!(["studio/preview"]);
    assert!(!protected(&row));
}
