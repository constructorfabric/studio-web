//! Revision-bound review operations. The driver supplies an authenticated
//! request for a path relative to the already authorized repository.
use crate::connectors::ConnectionAuth;
use anyhow::{Context, Result, ensure};
use reqwest::{Method, RequestBuilder};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pull,
    Forge,
    MergeRequest,
}

#[async_trait::async_trait]
pub trait ReviewHost: Send + Sync {
    fn format(&self) -> Format;
    fn request_for(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        method: Method,
        path: &str,
    ) -> Result<RequestBuilder>;

    async fn commit_statuses(&self, a: &ConnectionAuth, r: &str, sha: &str) -> Result<Value> {
        validate_sha(sha)?;
        let path = match self.format() {
            Format::MergeRequest => format!("/repository/commits/{sha}/statuses"),
            _ => format!("/commits/{sha}/statuses"),
        };
        let rows = read(self.request_for(a, r, Method::GET, &path)?).await?;
        let mut checks:Vec<_>=array(&rows)?.iter().map(|v|json!({"name":v.get("context").unwrap_or(&v["name"]),"state":v.get("state").unwrap_or(&v["status"]),"url":v["target_url"]})).collect();
        if self.format() == Format::Pull {
            let runs =
                read(self.request_for(a, r, Method::GET, &format!("/commits/{sha}/check-runs"))?)
                    .await?;
            checks.extend(array(&runs["check_runs"])?.iter().map(|v|json!({"name":v["name"],"state":v["conclusion"].as_str().or(v["status"].as_str()),"url":v["html_url"]})));
        }
        Ok(Value::Array(checks))
    }
    async fn pull_request_get(&self, a: &ConnectionAuth, r: &str, n: i64) -> Result<Value> {
        let path = resource(self.format(), n)?;
        let row = read(self.request_for(a, r, Method::GET, &path)?).await?;
        let lab = self.format() == Format::MergeRequest;
        let sha = if lab {
            &row["sha"]
        } else {
            &row["head"]["sha"]
        }
        .as_str()
        .context("missing pull request head")?;
        validate_sha(sha)?;
        Ok(
            json!({"number":n,"sha":sha,"url":if lab{&row["web_url"]}else{&row["html_url"]},"title":row["title"],"author":if lab{&row["author"]["username"]}else{&row["user"]["login"]},"state":if row["merged"]==true || row["merged_at"].is_string(){"merged"}else{row["state"].as_str().unwrap_or_default()},"head":if lab{&row["source_branch"]}else{&row["head"]["ref"]},"base":if lab{&row["target_branch"]}else{&row["base"]["ref"]}}),
        )
    }
    async fn pull_request_reviews(&self, a: &ConnectionAuth, r: &str, n: i64) -> Result<Value> {
        let path = resource(self.format(), n)?;
        let lab = self.format() == Format::MergeRequest;
        let (review, comment) = if lab {
            (format!("{path}/approvals"), format!("{path}/notes"))
        } else {
            (format!("{path}/reviews"), format!("/issues/{n}/comments"))
        };
        let reviews = read(self.request_for(a, r, Method::GET, &review)?).await?;
        let comments = read(self.request_for(a, r, Method::GET, &comment)?).await?;
        let rows = if lab {
            &reviews["approved_by"]
        } else {
            &reviews
        };
        let decisions:Vec<_>=array(rows)?.iter().map(|v|json!({"author":v["user"].get("login").unwrap_or(&v["user"]["username"]),"state":if lab{Some("APPROVED")}else{v["state"].as_str()},"body":v["body"],"sha":v["commit_id"]})).collect();
        let notes:Vec<_>=array(&comments)?.iter().map(|v|json!({"author":v["user"].get("login").unwrap_or(&v["author"]["username"]),"body":v["body"]})).collect();
        Ok(json!({"reviews":decisions,"comments":notes}))
    }
    async fn pull_request_diff(&self, a: &ConnectionAuth, r: &str, n: i64) -> Result<Value> {
        let path = resource(self.format(), n)?;
        let lab = self.format() == Format::MergeRequest;
        let suffix = if lab { "diffs" } else { "files" };
        let mut files = Vec::new();
        let mut truncated = false;
        for page in 1..=4 {
            let rows = read(self.request_for(
                a,
                r,
                Method::GET,
                &format!("{path}/{suffix}?page={page}&per_page=50&limit=50"),
            )?)
            .await?;
            let rows = array(&rows)?;
            if rows.is_empty() {
                break;
            }
            for v in rows {
                if files.len() == 100 {
                    truncated = true;
                    break;
                }
                let count = |prefix: char| {
                    v["diff"]
                        .as_str()
                        .map(|s| s.lines().filter(|line| line.starts_with(prefix)).count())
                };
                files.push(json!({"path":v.get("filename").unwrap_or(&v["new_path"]),"additions":v["additions"].as_u64().or_else(||count('+').map(|n|n as u64)),"deletions":v["deletions"].as_u64().or_else(||count('-').map(|n|n as u64))}));
            }
            if files.len() >= 100 || page == 4 {
                truncated = true;
                break;
            }
        }
        let builder = self.request_for(
            a,
            r,
            Method::GET,
            &if lab {
                format!("{path}/raw_diffs")
            } else {
                format!("{path}.diff")
            },
        )?;
        let mut response = if self.format() == Format::Pull {
            let (client, req) = self.request_for(a, r, Method::GET, &path)?.build_split();
            let mut req = req?;
            req.headers_mut().insert(
                reqwest::header::ACCEPT,
                reqwest::header::HeaderValue::from_static("application/vnd.github.diff"),
            );
            client.execute(req).await?
        } else {
            builder.send().await?
        }
        .error_for_status()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            let take = chunk.len().min(128 * 1024 - bytes.len());
            bytes.extend_from_slice(&chunk[..take]);
            if take < chunk.len() {
                truncated = true;
                break;
            }
        }
        Ok(json!({"files":files,"patch":String::from_utf8_lossy(&bytes),"truncated":truncated}))
    }
    async fn comment(&self, a: &ConnectionAuth, r: &str, n: i64, body: &str) -> Result<()> {
        let path = resource(self.format(), n)?;
        ensure!(!body.trim().is_empty(), "empty comment");
        let url = if self.format() == Format::MergeRequest {
            format!("{path}/notes")
        } else {
            format!("/issues/{n}/comments")
        };
        write(
            self.request_for(a, r, Method::POST, &url)?
                .json(&json!({"body":body})),
        )
        .await?;
        Ok(())
    }
    async fn submit_review(
        &self,
        a: &ConnectionAuth,
        r: &str,
        n: i64,
        sha: &str,
        event: &str,
        body: &str,
    ) -> Result<()> {
        validate_sha(sha)?;
        let path = resource(self.format(), n)?;
        ensure!(
            matches!(event, "approve" | "request_changes" | "comment"),
            "invalid review decision"
        );
        ensure!(
            event == "approve" || !body.trim().is_empty(),
            "review text required"
        );
        if self.format() == Format::MergeRequest {
            if event == "approve" {
                write(
                    self.request_for(a, r, Method::POST, &format!("{path}/approve"))?
                        .json(&json!({"sha":sha})),
                )
                .await?;
                if body.is_empty() {
                    return Ok(());
                }
            }
            let text = if event == "request_changes" {
                format!("Changes requested on {sha}: {body}")
            } else {
                body.to_string()
            };
            return self.comment(a, r, n, &text).await;
        }
        let event = if self.format() == Format::Forge && event == "approve" {
            "APPROVED".into()
        } else {
            event.to_ascii_uppercase()
        };
        write(
            self.request_for(a, r, Method::POST, &format!("{path}/reviews"))?
                .json(&json!({"commit_id":sha,"event":event,"body":body})),
        )
        .await?;
        Ok(())
    }
    async fn merge(
        &self,
        a: &ConnectionAuth,
        r: &str,
        n: i64,
        sha: &str,
        style: &str,
    ) -> Result<()> {
        validate_sha(sha)?;
        ensure!(
            matches!(style, "merge" | "rebase" | "squash"),
            "invalid merge style"
        );
        let path = resource(self.format(), n)?;
        let (method, body) = match self.format() {
            Format::Pull => (Method::PUT, json!({"sha":sha,"merge_method":style})),
            Format::Forge => (
                Method::POST,
                json!({"head_commit_id":sha,"do":style,"force_merge":false}),
            ),
            Format::MergeRequest => {
                ensure!(
                    style != "rebase",
                    "GitLab selects rebase through project settings"
                );
                (Method::PUT, json!({"sha":sha,"squash":style=="squash"}))
            }
        };
        let result = write(
            self.request_for(a, r, method, &format!("{path}/merge"))?
                .json(&body),
        )
        .await?;
        ensure!(
            result["merged"] != false,
            "merge refused: {}",
            result["message"]
        );
        Ok(())
    }
}
fn validate_sha(sha: &str) -> Result<()> {
    ensure!(
        matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid commit SHA"
    );
    Ok(())
}
fn resource(format: Format, n: i64) -> Result<String> {
    ensure!(n > 0, "invalid pull request number");
    Ok(if format == Format::MergeRequest {
        format!("/merge_requests/{n}")
    } else {
        format!("/pulls/{n}")
    })
}
fn array(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().context("expected a list from the host")
}
async fn read(request: RequestBuilder) -> Result<Value> {
    Ok(request.send().await?.error_for_status()?.json().await?)
}
async fn write(request: RequestBuilder) -> Result<Value> {
    let response = request.send().await?;
    let status = response.status();
    let value = response.json::<Value>().await.unwrap_or(Value::Null);
    ensure!(
        status.is_success(),
        "host refused ({status}): {}",
        value.get("message").unwrap_or(&value["error"])
    );
    Ok(value)
}
