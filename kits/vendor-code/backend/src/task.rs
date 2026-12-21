//! The `vendor_code.snapshot` task: publish one vendor snapshot into a
//! company's repository ([`super::snapshot`]), making the repository when it
//! is not there. Its result is the snapshot's record.
//!
//! A project share's version (ADR-0086) copies each repository part with
//! one such run: its payload names the share's version and part
//! ([`ShareLink`]), and the run records what it copied on the version,
//! which settles once every part is copied. Its target is then the company
//! organization's Git space, opened as Studio
//! (`studio_kit_ports::git::GitSpaces`): the vendor who publishes does not
//! reach the company's organization.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use studio_kit_ports::git::{GitConnections, GitSpaces};
use studio_kit_ports::project::ProjectCreation;
use studio_kit_ports::reach::{NotReached, Reached, RunReach};
use studio_kit_ports::records::KitRecords;
use studio_kit_ports::tasks::{EndedByQueue, TaskContext, TaskHandler, TaskOutcome};

use super::share::{CopiedPart, PartState};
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
    /// The vendor's project the snapshot was published from, when it was:
    /// its "Shared with" tab lists the project's snapshots by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// The share version and part this snapshot copies, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<ShareLink>,
    /// The target is the company organization's Git space, opened as Studio
    /// rather than as the caller.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub target_in_git_space: bool,
}

/// The share version and part a snapshot run copies.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShareLink {
    pub share_id: Uuid,
    /// Where the share is kept.
    pub vendor_organization_id: Uuid,
    pub version: u32,
    /// The part's key on the version (`repository:<path>`).
    pub part: String,
    /// Its place in the selection.
    pub index: usize,
}

/// What a snapshot's outcome records on its share version's part; `None`
/// for an outcome that is not the last word (a retry).
pub fn copied_of(outcome: &TaskOutcome) -> Option<CopiedPart> {
    match outcome {
        TaskOutcome::Done { result, .. } => {
            let r = result.clone().unwrap_or(serde_json::Value::Null);
            let text = |k: &str| {
                r.get(k)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            };
            Some(CopiedPart {
                state: Some(PartState::Copied),
                source_commit: text("source_commit"),
                target_repository: text("target_repository"),
                branch: text("branch"),
                commit: text("commit"),
                clone_url: text("clone_url"),
                ..CopiedPart::default()
            })
        }
        TaskOutcome::Failed(why) => Some(CopiedPart {
            state: Some(PartState::Failed),
            error: Some(why.clone()),
            ..CopiedPart::default()
        }),
        TaskOutcome::Retry(_) => None,
    }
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

/// Is the payload the run's own: its source, and the share it copies for,
/// in the tenant the run was queued in?
///
/// Both routes queue a snapshot in the vendor's organization, the source's
/// (`NewRun { tenant: source.tenant }`), after checking the caller may act
/// there and on the target; a share's run is queued in the organization that
/// keeps the share. The worker acts as Studio, so the run's tenant is the one
/// thing a route vouched for: a payload naming another source, or another
/// organization's share, is refused rather than acted on.
fn within_the_run(run_tenant: Uuid, p: &SnapshotPayload) -> Result<(), String> {
    if p.source.tenant != run_tenant {
        return Err(format!(
            "studio-vendor-code: this run's source is in {}, not in the run's tenant {run_tenant}",
            p.source.tenant
        ));
    }
    if let Some(link) = &p.share
        && link.vendor_organization_id != run_tenant
    {
        return Err(format!(
            "studio-vendor-code: this run's share is kept by {}, not by the run's tenant \
             {run_tenant}",
            link.vendor_organization_id
        ));
    }
    Ok(())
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
        // Before anything is opened or recorded: a payload outside the run's
        // own tenant is refused, and its share is not written to.
        if let Err(why) = within_the_run(ctx.tenant, &p) {
            return TaskOutcome::Failed(why);
        }
        // The core's proof of the run's tenant (the vendor's), made as it
        // dispatched the run.
        let Some(run) = &ctx.reach else {
            return TaskOutcome::Failed(
                "studio-vendor-code: this run carries no proof of its tenant".to_owned(),
            );
        };
        let outcome = self.snapshot(ctx, run, &p).await;
        if let (Some(link), Some(copied)) = (&p.share, copied_of(&outcome)) {
            if let Err(e) = self.report(run.home(), link, copied).await {
                return TaskOutcome::Retry(format!(
                    "the share version could not record the snapshot: {e}"
                ));
            }
            // The last part of a version settles it: once published and
            // accepted, the company's project is made or extended.
            self.link(run.home(), link).await;
        }
        outcome
    }

    async fn ended_by_queue(&self, ended: &EndedByQueue<'_>) {
        let Ok(p) = serde_json::from_value::<SnapshotPayload>(ended.payload.clone()) else {
            return;
        };
        if within_the_run(ended.tenant, &p).is_err() {
            return;
        }
        let Some(link) = &p.share else {
            return;
        };
        let copied = CopiedPart {
            state: Some(PartState::Failed),
            error: Some(ended.reason.to_owned()),
            ..CopiedPart::default()
        };
        // The run's tenant, as its worker reaches it: the vendor's.
        let Some(home) = ended.reach else {
            return;
        };
        if let Err(e) = self.report(home, link, copied).await {
            tracing::warn!(share = %link.share_id, version = link.version, "studio-vendor-code: an ended snapshot was not recorded on its share version: {e}");
        }
    }
}

impl SnapshotTask {
    /// Make or extend the company's project of the share, when its newest
    /// published version is not in it yet, under the run's proof of the
    /// vendor. Its failure is logged, not the run's: the next version, or
    /// the acceptance, asks again.
    async fn link(&self, vendor: &Reached, link: &ShareLink) {
        let (Ok(records), Ok(creation)) = (
            self.hub.get::<dyn KitRecords>(),
            self.hub.get::<dyn ProjectCreation>(),
        ) else {
            return;
        };
        if let Err(e) = super::service::ensure_linked(
            records.as_ref(),
            creation.as_ref(),
            vendor,
            link.vendor_organization_id,
            link.share_id,
        )
        .await
        {
            tracing::warn!(share = %link.share_id, version = link.version, "studio-vendor-code: the company's project was not made: {e:?}");
        }
    }

    /// Record a snapshot's outcome on its share version. A version settled
    /// already (a retry of a run whose outcome was recorded) is left as it is.
    /// On the run's proof of its tenant, the vendor's (`within`).
    async fn report(
        &self,
        within: &Reached,
        link: &ShareLink,
        copied: CopiedPart,
    ) -> Result<(), String> {
        let records = self
            .hub
            .get::<dyn KitRecords>()
            .map_err(|_| "the kits' records are not available yet".to_owned())?;
        match super::service::record_part(
            records.as_ref(),
            within,
            link.vendor_organization_id,
            link.share_id,
            link.version,
            &link.part,
            copied,
        )
        .await
        {
            Ok(()) => Ok(()),
            Err(super::service::Denied::State { .. } | super::service::Denied::NotFound(_)) => {
                Ok(())
            }
            Err(e) => Err(format!("{e:?}")),
        }
    }

    async fn snapshot(
        &self,
        ctx: &TaskContext,
        run: &RunReach,
        p: &SnapshotPayload,
    ) -> TaskOutcome {
        let Ok(connections) = self.hub.get::<dyn GitConnections>() else {
            return TaskOutcome::Retry("connections are not available yet".into());
        };

        ctx.progress("reading the connections").await;
        // The source is the run's own tenant (`within_the_run`).
        let src = match connections
            .open(run.home().acting(), p.source.tenant, p.source.connection_id)
            .await
        {
            Ok(x) => x,
            Err(e) => {
                return TaskOutcome::Failed(format!(
                    "the vendor's connection cannot be used: {e:#}"
                ));
            }
        };
        let opened = if p.target_in_git_space {
            // The company's Git space, opened as Studio under the vendor's
            // proof: the share's rules decided before the run was queued.
            match self.hub.get::<dyn GitSpaces>() {
                Ok(spaces) => spaces.open_space(run.home(), p.target.tenant).await,
                Err(_) => return TaskOutcome::Retry("Git spaces are not available yet".into()),
            }
        } else {
            // A repository the snapshot names: only in a tenant the person
            // who asked for the run reaches, as the core checks it now.
            match studio_kit_ports::reach::reach_for_run(&self.hub, run, p.target.tenant).await {
                Ok(target) => {
                    connections
                        .open(target.acting(), p.target.tenant, p.target.connection_id)
                        .await
                }
                Err(NotReached::Unavailable(why)) => return TaskOutcome::Retry(why),
                Err(e @ NotReached::Refused(_)) => {
                    return TaskOutcome::Failed(format!(
                        "the company Git's connection cannot be used: {e}"
                    ));
                }
            }
        };
        let dst = match opened {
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
        let strict = p.share.is_some();
        let clone_url = dst_url.clone();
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
                    // A share's snapshot never takes over a repository that
                    // holds something else (ADR-0086 Amendment 1).
                    strict,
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
                "clone_url": clone_url,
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

    fn payload(source: Uuid, target: Uuid, share_kept_by: Option<Uuid>) -> SnapshotPayload {
        SnapshotPayload {
            source: Side {
                tenant: source,
                connection_id: Uuid::from_u128(0xc1),
                repository: "team/app".to_owned(),
            },
            git_ref: "v1".to_owned(),
            target: Side {
                tenant: target,
                connection_id: Uuid::from_u128(0xc2),
                repository: "company/app".to_owned(),
            },
            label: "App".to_owned(),
            private: true,
            company: None,
            project_id: None,
            share: share_kept_by.map(|vendor| ShareLink {
                share_id: Uuid::from_u128(0x5a),
                vendor_organization_id: vendor,
                version: 1,
                part: "repository:team/app".to_owned(),
                index: 0,
            }),
            target_in_git_space: share_kept_by.is_some(),
        }
    }

    /// The routes queue a snapshot in its source's organization, and a
    /// share's in the organization that keeps it; the company's target is
    /// another organization, as it always is.
    #[test]
    fn a_run_acts_only_on_a_source_and_a_share_of_its_own_tenant() {
        let (vendor, company, other) = (
            Uuid::from_u128(0xa),
            Uuid::from_u128(0xb),
            Uuid::from_u128(0xc),
        );
        assert!(within_the_run(vendor, &payload(vendor, company, None)).is_ok());
        assert!(within_the_run(vendor, &payload(vendor, company, Some(vendor))).is_ok());
        assert!(within_the_run(vendor, &payload(other, company, None)).is_err());
        assert!(within_the_run(vendor, &payload(vendor, company, Some(other))).is_err());
        // The platform tenant is not every organization's.
        let root = Uuid::from_u128(1);
        assert!(within_the_run(root, &payload(vendor, company, None)).is_err());
        assert!(within_the_run(root, &payload(vendor, company, Some(vendor))).is_err());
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
