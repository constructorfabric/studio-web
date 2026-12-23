//! What a push through the proxy asks of the server (ADR-0027 §3, phase 2).
//!
//! The backend learns about a desktop's code when it is pushed, not before. So
//! when a push has gone through, the server's copy follows it: every project
//! that was seeded from the pushed repository gets the same `artifact.ingest`
//! run its Re-sync button would queue, under the same partition key, so the two
//! never race on one checkout.
//!
//! The run is built from the project's record of its repositories, with the
//! connection by id, exactly as the portal builds it (the core reads both:
//! `studio_kit_ports::git::ProjectRemotes`). A push to a repository through a
//! connection the member cannot see refreshes nothing. The push itself has
//! already succeeded.

use uuid::Uuid;

use studio_kit_ports::git::PushedSource;
pub use studio_kit_ports::git::SyncUpstream as Upstream;

use crate::artifact_ingest::IngestPayload;

/// The syncs a push asks for: one per source of the project that names the
/// pushed repository through a connection the member can see and the
/// organization owns ([`studio_kit_ports::git::ProjectRemotes::pushed_sources`])
/// -- the same payload the portal's Re-sync sends for it.
pub fn runs_for_push(
    project_id: Uuid,
    workspace_id: Option<Uuid>,
    pushed: &[PushedSource],
) -> Vec<IngestPayload> {
    pushed
        .iter()
        .filter_map(|source| {
            let upstream = source.upstream.as_ref()?;
            Some(run_for(
                project_id,
                workspace_id,
                &source.full_path,
                upstream,
            ))
        })
        .collect()
}

/// Whether an upstream answer is the report of a push that went through.
///
/// Only the `git-receive-pack` POST is: a push first asks for
/// `info/refs?service=git-receive-pack`, which names the same service but
/// moves nothing, and a sync queued on it would read the tree from before.
pub fn reports_a_push(protocol_path: &str, status: u16) -> bool {
    protocol_path == "git-receive-pack" && (200..300).contains(&status)
}

/// The sync the portal's Re-sync queues for one repository of a project.
pub fn run_for(
    project_id: Uuid,
    workspace_id: Option<Uuid>,
    repo_full_path: &str,
    upstream: &Upstream,
) -> IngestPayload {
    IngestPayload {
        provider: upstream.provider.clone(),
        base_url: Some(upstream.base_url.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        secret_ref: upstream.secret_ref.clone(),
        repo_full_path: repo_full_path.to_owned(),
        since: None,
        workspace_id: workspace_id.map(|id| id.to_string()),
        project_id: Some(project_id.to_string()),
        repo_dir: None,
        organization_id: None,
        requested_in: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upstream() -> Upstream {
        Upstream {
            provider: "github".into(),
            base_url: String::new(),
            secret_ref: "studio/github-token".into(),
        }
    }

    fn pushed(full_path: &str, upstream: Option<Upstream>) -> PushedSource {
        PushedSource {
            full_path: full_path.into(),
            upstream,
        }
    }

    #[test]
    fn only_the_pack_a_push_uploads_reports_one() {
        assert!(reports_a_push("git-receive-pack", 200));
        // The advertisement `git push` asks for first moves nothing.
        assert!(!reports_a_push("info/refs", 200));
        assert!(!reports_a_push("git-upload-pack", 200));
        assert!(!reports_a_push("git-receive-pack", 500));
    }

    #[test]
    fn a_push_syncs_the_source_it_went_to_as_the_portal_would() {
        let project = Uuid::new_v4();
        let workspace = Uuid::new_v4();
        let runs = runs_for_push(
            project,
            Some(workspace),
            &[pushed("acme/web", Some(upstream()))],
        );
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert_eq!(run.provider, "github");
        assert_eq!(run.base_url, None);
        assert_eq!(run.secret_ref, "studio/github-token");
        assert_eq!(run.repo_full_path, "acme/web");
        assert_eq!(
            run.project_id.as_deref(),
            Some(project.to_string().as_str())
        );
        assert_eq!(
            run.workspace_id.as_deref(),
            Some(workspace.to_string().as_str())
        );
        // The key the portal's Re-sync of the same source queues under.
        assert_eq!(
            run.partition_key(),
            format!("github:studio/github-token:{project}:acme/web")
        );
    }

    #[test]
    fn a_source_without_a_connection_it_may_sync_through_syncs_nothing() {
        let project = Uuid::new_v4();
        assert!(runs_for_push(project, None, &[]).is_empty());
        assert!(runs_for_push(project, None, &[pushed("acme/api", None)]).is_empty());
    }
}
