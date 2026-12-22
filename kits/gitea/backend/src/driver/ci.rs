//! The provider's authenticated API is the only source of build evidence.
use super::*;
use anyhow::{Context, ensure};
use serde_json::Value;
use studio_kit_ports::ci::{CiHost, Run};

fn proof(row: &Value, run: &Run) -> anyhow::Result<Option<bool>> {
    let path = row["path"]
        .as_str()
        .context("workflow path missing")?
        .split('@')
        .next()
        .unwrap_or_default();
    let expected = &run.proposal.path;
    ensure!(
        row["id"] == run.id
            && row["head_sha"] == run.sha
            && (path == expected || Some(path) == expected.strip_prefix(".gitea/workflows/")),
        "CI did not prove the expected workflow and commit"
    );
    ensure!(
        (row["event"] == "workflow_dispatch"
            || (row["event"] == "push" && run.proposal.runner_prefix.is_none()))
            && row["head_repository"]["fork"] != true,
        "untrusted CI event"
    );
    if let Some(name) = row["head_repository"]["full_name"].as_str() {
        ensure!(
            name.eq_ignore_ascii_case(&run.proposal.repo),
            "fork builds are disabled"
        )
    }
    if row["status"] != "completed" {
        return Ok(None);
    }
    Ok(Some(row["conclusion"] == "success"))
}
#[async_trait]
impl CiHost for GiteaDriver {
    async fn pull(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        number: i64,
    ) -> anyhow::Result<studio_kit_ports::ci::PullHead> {
        let row: Value = self
            .get_json(a, &format!("/repos/{}/pulls/{number}", repo_path(repo)?))
            .await?
            .context("pull request missing")?;
        let head = &row["head"];
        Ok(studio_kit_ports::ci::PullHead {
            open: row["state"] == "open" && row["merged"] != true,
            local: head["repo"]["full_name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(repo)),
            branch: head["ref"].as_str().unwrap_or_default().to_owned(),
            sha: head["sha"].as_str().unwrap_or_default().to_owned(),
        })
    }
    async fn status(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        sha: &str,
        state: &str,
        preview_url: Option<&str>,
    ) -> anyhow::Result<()> {
        let path = format!("/repos/{}/statuses/{}", repo_path(repo)?, encode(sha));
        let context = if preview_url.is_some() {
            "studio/preview"
        } else {
            "studio/build"
        };
        self.request(reqwest::Method::POST,a,&Self::api(a,&path)).json(&serde_json::json!({"state":state,"context":context,"target_url":preview_url.unwrap_or_default(),"description":format!("{context} {state}")})).send().await?.error_for_status()?;
        Ok(())
    }
    async fn link(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        number: i64,
        url: &str,
    ) -> anyhow::Result<()> {
        let path = repo_path(repo)?;
        let list = format!("/repos/{path}/issues/{number}/comments");
        let me: Value = self
            .get_json(a, "/user")
            .await?
            .context("account missing")?;
        let actor = me["id"].as_i64().context("account id missing")?;
        let marker = "<!-- studio-preview -->";
        let body = format!("{marker}\n[Open preview]({url})");
        for page in 1..=20 {
            let comments: Vec<Value> = self
                .get_json(a, &format!("{list}?limit=50&page={page}"))
                .await?
                .context("comments unavailable")?;
            if let Some(comment) = comments.iter().find(|c| {
                c["user"]["id"] == actor
                    && c["body"].as_str().is_some_and(|s| s.starts_with(marker))
            }) {
                let id = comment["id"].as_i64().context("missing comment id")?;
                if comment["body"] != body {
                    self.request(
                        reqwest::Method::PATCH,
                        a,
                        &Self::api(a, &format!("/repos/{path}/issues/comments/{id}")),
                    )
                    .json(&serde_json::json!({"body":body}))
                    .send()
                    .await?
                    .error_for_status()?;
                }
                return Ok(());
            }
            if comments.len() < 50 {
                self.request(reqwest::Method::POST, a, &Self::api(a, &list))
                    .json(&serde_json::json!({"body":body}))
                    .send()
                    .await?
                    .error_for_status()?;
                return Ok(());
            }
        }
        anyhow::bail!("preview comment listing incomplete")
    }
    async fn file(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        path: &str,
        revision: &str,
    ) -> anyhow::Result<(String, String)> {
        let row: Value = self
            .get_json(
                a,
                &format!(
                    "/repos/{}/contents/{}?ref={}",
                    repo_path(repo)?,
                    file_path(path)?,
                    encode(revision)
                ),
            )
            .await?
            .context("CI file missing at this revision")?;
        ensure!(
            row["type"] == "file" && row["encoding"] == "base64",
            "expected an ordinary repository file"
        );
        let contents = row["content"].as_str().context("file content missing")?;
        ensure!(contents.len() < 2_000_000, "CI input is too large");
        Ok((
            row["sha"].as_str().context("blob SHA missing")?.to_owned(),
            String::from_utf8(BASE64.decode(contents.replace(['\n', '\r'], ""))?)?,
        ))
    }
    async fn resolve(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        revision: &str,
    ) -> anyhow::Result<String> {
        let row: Value = self
            .get_json(
                a,
                &format!(
                    "/repos/{}/git/commits/{}",
                    repo_path(repo)?,
                    encode(revision)
                ),
            )
            .await?
            .context("unknown revision")?;
        let sha = row["sha"].as_str().context("commit SHA missing")?;
        ensure!(
            matches!(sha.len(), 40 | 64) && sha.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid commit SHA"
        );
        Ok(sha.into())
    }
    async fn dispatch(
        &self,
        a: &ConnectionAuth,
        repo: &str,
        path: &str,
        revision: &str,
    ) -> anyhow::Result<i64> {
        let name = path
            .strip_prefix(".gitea/workflows/")
            .filter(|s| !s.contains('/'))
            .context("invalid workflow path")?;
        if matches!(revision.len(), 40 | 64) && revision.bytes().all(|c| c.is_ascii_hexdigit()) {
            let runs = self.list_workflow_runs(a, repo, None, 1, 50).await?;
            let matching = runs.iter().filter(|r| {
                r.event.as_deref() == Some("push")
                    && r.sha == revision
                    && (r.workflow == name || r.workflow == path)
            });
            return matching
                .max_by_key(|r| r.id)
                .map(|r| r.id)
                .context("no push run for this exact workflow and commit; dispatch by branch");
        }
        self.dispatch_run(a, repo, name, revision)
            .await?
            .context("Gitea did not return the dispatched run id")
    }
    async fn verified(&self, a: &ConnectionAuth, run: &Run) -> anyhow::Result<Option<bool>> {
        let row: Value = self
            .get_json(
                a,
                &format!(
                    "/repos/{}/actions/runs/{}",
                    repo_path(&run.proposal.repo)?,
                    run.id
                ),
            )
            .await?
            .context("CI run not found")?;
        let status = proof(&row, run)?;
        if status == Some(true) {
            let (blob, _) = self
                .file(a, &run.proposal.repo, &run.proposal.path, &run.sha)
                .await?;
            ensure!(
                blob == run.proposal.blob,
                "workflow was changed: this commit is not proven"
            );
        }
        Ok(status)
    }
    async fn manifest(&self, a: &ConnectionAuth, run: &Run) -> anyhow::Result<Value> {
        use std::io::Read;
        let repo = &run.proposal.repo;
        let artifacts = self.list_build_artifacts(a, repo, 1, 50).await?;
        let mut matches = artifacts.iter().filter(|item| {
            item.run_id == Some(run.id) && item.name == "studio-build" && !item.expired
        });
        let item = matches.next().context("missing build manifest")?;
        ensure!(
            matches.next().is_none() && item.sha.as_ref().is_none_or(|s| s == &run.sha),
            "ambiguous build manifest"
        );
        let mut res = self
            .download(a, repo, DownloadTarget::BuildArtifact(item.id))
            .await?
            .error_for_status()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = res.chunk().await? {
            ensure!(
                bytes.len() + chunk.len() <= 1_048_576,
                "build manifest archive too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        ensure!(archive.len() == 1, "expected one build manifest");
        let mut text = String::new();
        archive
            .by_name("studio-build.json")?
            .take(1_048_577)
            .read_to_string(&mut text)?;
        ensure!(text.len() <= 1_048_576, "manifest too large");
        Ok(serde_json::from_str(&text)?)
    }
    async fn logs(
        &self,
        a: &ConnectionAuth,
        run: &Run,
    ) -> anyhow::Result<Vec<(RemoteWorkflowJob, String)>> {
        let repo = &run.proposal.repo;
        let mut steps = Vec::new();
        for job in self.list_workflow_jobs(a, repo, run.id).await? {
            let text = self
                .workflow_job_log(a, repo, job.id)
                .await
                .unwrap_or_default();
            steps.push((
                job,
                text.chars()
                    .rev()
                    .take(32000)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect(),
            ));
        }
        Ok(steps)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn ci_proof_rejects_forks_changed_paths_and_stale_heads() {
        let run = Run {
            proposal: studio_kit_ports::ci::Proposal {
                repo: "a/b".into(),
                path: ".gitea/workflows/build.yml".into(),
                blob: "blob".into(),
                product: "app".into(),
                runner_prefix: None,
            },
            id: 12,
            sha: "sha".into(),
            build: "id".into(),
            tenant: uuid::Uuid::nil(),
            connection: uuid::Uuid::nil(),
        };
        let ok = json!({"id":12,"head_sha":"sha","path":"build.yml@refs/heads/main","event":"workflow_dispatch","status":"completed","conclusion":"success"});
        assert_eq!(proof(&ok, &run).unwrap(), Some(true));
        for (k, v) in [
            ("id", json!(14)),
            ("head_sha", json!("stale")),
            ("path", json!("other.yml")),
            ("head_repository", json!({"fork":true})),
            ("event", json!("pull_request")),
        ] {
            let mut bad = ok.clone();
            bad[k] = v;
            assert!(proof(&bad, &run).is_err())
        }
    }
}
