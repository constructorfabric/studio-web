//! The `vendor_code.snapshot` task: publish one vendor snapshot into a
//! company's repository ([`super::snapshot`]), making the repository when it
//! is not there. Its result is the snapshot's record.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use studio_kit_ports::git::GitConnections;
use studio_kit_ports::org::acting_in_org;
use studio_kit_ports::tasks::{TaskContext, TaskHandler, TaskOutcome};

use super::snapshot::{self, Remote, Request};

/// Task type. A wire contract: stored on every queued run.
pub const TASK_TYPE: &str = "vendor_code.snapshot";

/// One side of a snapshot: a repository through a connection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Side {
    /// The tenant the connection is looked up from.
    pub tenant: Uuid,
    pub connection_id: Uuid,
    /// `group/subgroup/name` on GitLab, `owner/name` on GitHub.
    pub repository: String,
}

/// What the route puts on the queue.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotPayload {
    pub source: Side,
    /// A branch, tag or commit of the source.
    pub git_ref: String,
    pub target: Side,
    /// The product's name in the commit's subject ("Learn").
    pub label: String,
    /// A target made by this run is private unless this says otherwise.
    #[serde(default = "yes")]
    pub private: bool,
    /// The company the snapshot is for, as the record says.
    #[serde(default)]
    pub company: Option<String>,
    /// The vendor's Vendor product project the snapshot was published from,
    /// when it was: its "Shared with" tab lists the project's snapshots by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
}

fn yes() -> bool {
    true
}

/// `glasshouse/acme/learn` → (`Some("glasshouse/acme")`, `learn`).
pub fn owner_and_name(repository: &str) -> (Option<&str>, &str) {
    let r = repository.trim().trim_matches('/');
    match r.rsplit_once('/') {
        Some((owner, name)) => (Some(owner), name),
        None => (None, r),
    }
}

pub struct SnapshotTask {
    hub: Arc<ClientHub>,
}

impl SnapshotTask {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self { hub }
    }
}

/// Removes the scratch directory however the run ends.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[async_trait]
impl TaskHandler for SnapshotTask {
    fn task_type(&self) -> &'static str {
        TASK_TYPE
    }

    async fn run(&self, ctx: &TaskContext) -> TaskOutcome {
        let p: SnapshotPayload = match serde_json::from_value(ctx.payload.clone()) {
            Ok(p) => p,
            Err(e) => {
                return TaskOutcome::Failed(format!(
                    "studio-vendor-code: this run's payload is not a snapshot ({e})"
                ));
            }
        };
        let Ok(connections) = self.hub.get::<dyn GitConnections>() else {
            return TaskOutcome::Retry("connections are not available yet".into());
        };

        ctx.progress("reading the connections").await;
        let src = match connections
            .open(
                &acting_in_org(&ctx.security, p.source.tenant)
                    .unwrap_or_else(|_| ctx.security.clone()),
                p.source.tenant,
                p.source.connection_id,
            )
            .await
        {
            Ok(x) => x,
            Err(e) => {
                return TaskOutcome::Failed(format!(
                    "the vendor's connection cannot be used: {e:#}"
                ));
            }
        };
        let dst = match connections
            .open(
                &acting_in_org(&ctx.security, p.target.tenant)
                    .unwrap_or_else(|_| ctx.security.clone()),
                p.target.tenant,
                p.target.connection_id,
            )
            .await
        {
            Ok(x) => x,
            Err(e) => {
                return TaskOutcome::Failed(format!(
                    "the company Git's connection cannot be used: {e:#}"
                ));
            }
        };
        let src_url = match src.clone_url(&p.source.repository) {
            Ok(u) => u,
            Err(e) => return TaskOutcome::Failed(format!("{e:#}")),
        };
        let dst_url = match dst.clone_url(&p.target.repository) {
            Ok(u) => u,
            Err(e) => return TaskOutcome::Failed(format!("{e:#}")),
        };
        let (src_user, src_token) = src.clone_credentials();
        let (dst_user, dst_token) = dst.clone_credentials();

        let scratch =
            Scratch(std::env::temp_dir().join(format!("studio-vendor-snapshot-{}", ctx.run_id)));
        let _ = std::fs::remove_dir_all(&scratch.0);

        // The company's repository: there, or made now, empty.
        ctx.progress("looking for the company's repository").await;
        let probe = {
            let (dir, url, user, token) = (
                scratch.0.join("probe"),
                dst_url.clone(),
                dst_user.clone(),
                dst_token.clone(),
            );
            tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&dir)?;
                snapshot::remote_heads(
                    &dir,
                    &Remote {
                        url: &url,
                        username: &user,
                        token: &token,
                    },
                )
            })
            .await
        };
        let created = match probe {
            Ok(Ok(_)) => false,
            Ok(Err(not_there)) => {
                ctx.progress(format!("making {}", p.target.repository))
                    .await;
                let (owner, name) = owner_and_name(&p.target.repository);
                match dst
                    .create_empty_repository(owner, owner.is_some(), name, p.private)
                    .await
                {
                    Ok(full_name) => {
                        tracing::info!(repo = %full_name, "studio-vendor-code: the company's repository was made");
                        true
                    }
                    Err(e) => {
                        return TaskOutcome::Failed(format!(
                            "{} could not be read ({not_there:#}) nor made ({e:#})",
                            p.target.repository
                        ));
                    }
                }
            }
            Err(e) => return TaskOutcome::Retry(format!("the probe did not finish: {e}")),
        };

        ctx.progress(format!(
            "publishing {} {} into {}",
            p.source.repository, p.git_ref, p.target.repository
        ))
        .await;
        let work = scratch.0.join("work");
        let (label, git_ref, source_repository) = (
            p.label.clone(),
            p.git_ref.clone(),
            p.source.repository.clone(),
        );
        let published = tokio::task::spawn_blocking(move || {
            snapshot::publish(
                &work,
                &Request {
                    source: Remote {
                        url: &src_url,
                        username: &src_user,
                        token: &src_token,
                    },
                    source_repository: &source_repository,
                    git_ref: &git_ref,
                    target: Remote {
                        url: &dst_url,
                        username: &dst_user,
                        token: &dst_token,
                    },
                    label: &label,
                    created,
                },
            )
        })
        .await;
        let published = match published {
            Ok(Ok(p)) => p,
            Ok(Err(e)) => return TaskOutcome::Failed(format!("{e:#}")),
            Err(e) => return TaskOutcome::Retry(format!("the snapshot did not finish: {e}")),
        };
        drop(scratch);

        let summary = if published.already {
            format!(
                "{} already holds {} at {}",
                p.target.repository,
                p.source.repository,
                &published.source_commit[..published.source_commit.len().min(12)]
            )
        } else {
            format!(
                "{} {} → {} {}",
                p.source.repository, p.git_ref, p.target.repository, published.branch
            )
        };
        TaskOutcome::done_with(
            summary,
            json!({
                "source_repository": p.source.repository,
                "source_connection_id": p.source.connection_id,
                "ref": p.git_ref,
                "source_commit": published.source_commit,
                "target_repository": p.target.repository,
                "target_connection_id": p.target.connection_id,
                "branch": published.branch,
                "commit": published.commit,
                "created_repository": created,
                "already_published": published.already,
                "company": p.company,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nested_group_is_the_owner_and_the_last_segment_the_name() {
        assert_eq!(
            owner_and_name("glasshouse/acme/learn"),
            (Some("glasshouse/acme"), "learn")
        );
        assert_eq!(owner_and_name("/acme/learn/"), (Some("acme"), "learn"));
        assert_eq!(owner_and_name("learn"), (None, "learn"));
    }

    #[test]
    fn a_payload_without_private_makes_a_private_repository() {
        let p: SnapshotPayload = serde_json::from_value(json!({
            "source": { "tenant": Uuid::nil(), "connection_id": Uuid::nil(), "repository": "frontend/learn" },
            "git_ref": "v1",
            "target": { "tenant": Uuid::nil(), "connection_id": Uuid::nil(), "repository": "g/acme/learn" },
            "label": "Learn"
        }))
        .unwrap();
        assert!(p.private);
        assert_eq!(p.company, None);
    }
}
