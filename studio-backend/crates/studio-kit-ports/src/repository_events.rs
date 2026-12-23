//! The repository-event port: what a kit queues when a repository of an
//! organization's Git space moves.
//!
//! The installation's Git tells Studio, signed, that something happened to a
//! repository of an organization's Git space: a push, a pull request, a
//! review, a check, a CI run. The core receives the event, checks its
//! signature and that the repository is the organization's, and finds the
//! projects whose sources name it (studio-connector's Git space events). What
//! the event is worth to a project is a kit's business: a kit's gear
//! registers the run it queues for one project's source here, and the core
//! queues it on its own proof of the organization (ADR-0079 Amendment 3), so
//! the core names neither the kit nor its task.
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::repository_events::RepositoryEventWork {
//!         gear: "studio-acme",
//!         task_type: "acme.refresh",
//!         events: &["push"],
//!         key: "acme-hook",
//!         run: refresh_run,
//!     }
//! }
//! ```
//!
//! A registration of a gear the deployment does not run queues nothing.

use serde_json::Value;
use uuid::Uuid;

/// The connection a project's source reaches its repository through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventConnection<'a> {
    pub id: Uuid,
    /// The connection's provider (`gitea`, `github`, ...).
    pub provider: &'a str,
    /// Its base URL, as the connection keeps it (empty for a provider's own).
    pub base_url: &'a str,
    /// Where its credential is kept.
    pub secret_ref: &'a str,
}

/// One signed event of an organization's Git space, as it reaches one
/// project whose source names the repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepositoryEvent<'a> {
    pub organization: Uuid,
    pub project: Uuid,
    /// The project's workspace.
    pub workspace: Uuid,
    /// What happened, in the host's words (`push`, `pull_request`, `status`,
    /// `workflow_run`, ...).
    pub event: &'a str,
    /// `owner/repo`, as the project's source names it.
    pub repo: &'a str,
    pub connection: EventConnection<'a>,
}

/// The run a registration asks for one event of one project's source.
#[derive(Clone, Debug, PartialEq)]
pub struct RepositoryEventRun {
    /// The run's payload, as the registration's task handler reads it.
    pub payload: Value,
    /// The run's partition: runs that must not race share one.
    pub partition_key: String,
}

/// Work a kit's gear queues when a repository of a project moves.
pub struct RepositoryEventWork {
    /// The gear that registered it: a gear the deployment does not run
    /// queues nothing.
    pub gear: &'static str,
    /// The task type the run is queued as.
    pub task_type: &'static str,
    /// The events it acts on, in the host's words.
    pub events: &'static [&'static str],
    /// The first part of each run's idempotency key: the core keys a run
    /// `<key>:<project>:<signature>`, so the same delivery replayed queues
    /// nothing new.
    pub key: &'static str,
    /// The run for one project's source.
    pub run: fn(&RepositoryEvent<'_>) -> RepositoryEventRun,
}

inventory::collect!(RepositoryEventWork);

/// Every registration, as submitted (the core filters them by gear and
/// event).
pub fn works() -> impl Iterator<Item = &'static RepositoryEventWork> {
    inventory::iter::<RepositoryEventWork>.into_iter()
}

impl RepositoryEventWork {
    /// Whether it acts on `event`.
    pub fn acts_on(&self, event: &str) -> bool {
        self.events.contains(&event)
    }

    /// The run's idempotency key for the delivery `signature` reached
    /// `project` with.
    pub fn idempotency_key(&self, project: Uuid, signature: &str) -> String {
        format!("{}:{project}:{signature}", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refresh(event: &RepositoryEvent<'_>) -> RepositoryEventRun {
        RepositoryEventRun {
            payload: serde_json::json!({ "repo": event.repo }),
            partition_key: format!("{}:{}", event.project, event.repo),
        }
    }

    const WORK: RepositoryEventWork = RepositoryEventWork {
        gear: "studio-test-refresh",
        task_type: "test.refresh",
        events: &["push", "status"],
        key: "test-hook",
        run: refresh,
    };

    #[test]
    fn a_registration_acts_on_its_events_only() {
        assert!(WORK.acts_on("push"));
        assert!(WORK.acts_on("status"));
        assert!(!WORK.acts_on("issues"));
        assert!(!WORK.acts_on(""));
    }

    #[test]
    fn a_run_is_keyed_by_project_and_the_delivery_signature() {
        let project = Uuid::nil();
        assert_eq!(
            WORK.idempotency_key(project, "abc"),
            format!("test-hook:{project}:abc")
        );
    }

    #[test]
    fn the_run_is_the_registrations_own() {
        let event = RepositoryEvent {
            organization: Uuid::nil(),
            project: Uuid::nil(),
            workspace: Uuid::nil(),
            event: "push",
            repo: "acme/web",
            connection: EventConnection {
                id: Uuid::nil(),
                provider: "gitea",
                base_url: "",
                secret_ref: "ref",
            },
        };
        let run = (WORK.run)(&event);
        assert_eq!(run.payload["repo"], "acme/web");
        assert_eq!(run.partition_key, format!("{}:acme/web", Uuid::nil()));
    }
}
