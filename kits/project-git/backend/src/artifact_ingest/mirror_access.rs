//! The GitHub mirror's resources are the artifact sync's alone (#1094).
//!
//! The github-mirror gear, which this kit links (its `github-mirror`
//! feature), reads GitHub with the platform's credential, so what it holds is
//! no one person's to read or to refresh: only the artifact sync, as the OAuth
//! client studio-artifact-ingest is configured with, reaches it. This kit
//! says so to the core's PDP through the access-rules port
//! ([`ServiceOnlyResources`], ADR-0079 §4); the PDP names neither the mirror
//! nor the sync. Registered whether or not the mirror is linked or the kit
//! runs here: with the kit off nobody is the sync, and the mirror is refused
//! to everybody.

use std::future::Future;
use std::pin::Pin;

use studio_kit_ports::access::ServiceOnlyResources;
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

/// The prefix of every resource type the github-mirror gear authorizes
/// (`cf-gears-github-mirror`, `domain/service.rs`): `github_mirror.sync`,
/// `.sync_session`, `.repo_sync_status`, `.repo`, and one per mirrored entity
/// (`.issue`, `.pull_request`, `.commit`, …). Matched as a family, so a type a
/// later mirror adds is refused to people from the start.
const MIRROR_RESOURCE_PREFIX: &str = "github_mirror.";

/// The mirror's actions (`domain::service::actions`). An action outside this
/// list is refused to everybody, the sync included, until it is looked at.
const MIRROR_ACTIONS: [&str; 4] = ["list", "get", "upsert", "sync"];

/// Who the artifact sync is when it reads through the GitHub mirror.
///
/// studio-artifact-ingest registers it in the ClientHub as
/// `dyn MirrorSyncSubject` once its client is configured; the PDP asks it per
/// request, through [`sync_subject`]. No registration, or `None`, means nobody
/// is the sync and every mirror request is refused.
#[async_trait::async_trait]
pub(crate) trait MirrorSyncSubject: Send + Sync {
    /// The subject the sync's client-credentials token carries.
    async fn subject_id(&self) -> Option<Uuid>;
}

/// The subject of the gear registered as the artifact sync; `None` when none
/// is.
fn sync_subject(hub: &ClientHub) -> Pin<Box<dyn Future<Output = Option<Uuid>> + Send + '_>> {
    Box::pin(async move {
        let identity = hub.get::<dyn MirrorSyncSubject>().ok()?;
        identity.subject_id().await
    })
}

inventory::submit! {
    ServiceOnlyResources {
        kit: "project-git",
        what: "the GitHub mirror",
        prefix: MIRROR_RESOURCE_PREFIX,
        actions: &MIRROR_ACTIONS,
        subject: sync_subject,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// Every resource type `cf-gears-github-mirror` authorizes.
    const MIRROR_RESOURCES: [&str; 30] = [
        "github_mirror.sync",
        "github_mirror.sync_session",
        "github_mirror.repo_sync_status",
        "github_mirror.repo",
        "github_mirror.issue",
        "github_mirror.pull_request",
        "github_mirror.commit",
        "github_mirror.comment",
        "github_mirror.review_comment",
        "github_mirror.review",
        "github_mirror.label",
        "github_mirror.milestone",
        "github_mirror.release",
        "github_mirror.branch",
        "github_mirror.contributor",
        "github_mirror.workflow_run",
        "github_mirror.workflow_job",
        "github_mirror.pull_request_file",
        "github_mirror.pull_request_commit",
        "github_mirror.tag",
        "github_mirror.commit_file",
        "github_mirror.commit_comment",
        "github_mirror.commit_status",
        "github_mirror.check_run",
        "github_mirror.review_thread",
        "github_mirror.issue_event",
        "github_mirror.issue_reaction",
        "github_mirror.issue_timeline",
        "github_mirror.deployment",
        "github_mirror.artifact",
    ];

    fn the_mirrors() -> &'static ServiceOnlyResources {
        let mut found = inventory::iter::<ServiceOnlyResources>
            .into_iter()
            .filter(|r| r.kit == "project-git");
        let mirror = found.next().expect("the mirror's resources are reserved");
        assert!(found.next().is_none(), "registered once");
        mirror
    }

    /// The PDP is told the mirror's whole family and its actions, and no
    /// Studio type that only mentions the mirror.
    #[test]
    fn the_mirrors_family_and_actions_are_registered() {
        let mirror = the_mirrors();
        assert_eq!(mirror.actions, MIRROR_ACTIONS);
        for resource_type in MIRROR_RESOURCES {
            assert!(resource_type.starts_with(mirror.prefix), "{resource_type}");
        }
        assert!(!"gts.cf.studio.github_mirror.v1~".starts_with(mirror.prefix));
    }

    struct FixedSync(Uuid);

    #[async_trait::async_trait]
    impl MirrorSyncSubject for FixedSync {
        async fn subject_id(&self) -> Option<Uuid> {
            Some(self.0)
        }
    }

    /// The sync is whoever registered as it: nobody before a registration,
    /// the registered subject after.
    #[tokio::test]
    async fn the_registered_sync_subject_is_consulted() {
        let mirror = the_mirrors();
        let hub = ClientHub::new();
        assert_eq!((mirror.subject)(&hub).await, None);
        let sync = Uuid::from_u128(0x5e_c0de);
        hub.register::<dyn MirrorSyncSubject>(Arc::new(FixedSync(sync)));
        assert_eq!((mirror.subject)(&hub).await, Some(sync));
    }
}
