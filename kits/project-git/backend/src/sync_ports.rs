//! What the repository sync (studio-artifact-ingest) brings to the core's
//! neutral ports, so the core names neither the sync nor its kit
//! (ADR-0079 §4; docs/design/core-names-no-kit.md §2.5, item 2):
//!
//! - **a Git space's event** (`studio_kit_ports::repository_events`): a
//!   repository of a project moved, so the project's sync of that source
//!   runs again, as the Re-sync button would queue it;
//! - **Search** (`studio_kit_ports::search`): the artifact graph's search,
//!   each node as a hit in the port's words;
//! - **People** (`studio_kit_ports::signals`): a project's open pull requests
//!   and its activity feed, as the person reads them.
//!
//! The last two read the gear's own routes as the person (`Api`), exactly as
//! the core's screens read them before the ports, so nobody is shown more.

use serde_json::{Value, json};
use studio_kit_ports::mcp::{Answer, Api, ToolError};
use studio_kit_ports::repository_events::{
    RepositoryEvent, RepositoryEventRun, RepositoryEventWork,
};
use studio_kit_ports::search::{HitsFuture, SearchHit, SearchProvider, SearchQuery};
use studio_kit_ports::signals::{ProjectSignals, SignalsFuture, WorkSignals, items_of};

use crate::artifact_ingest::{INGEST_TASK_TYPE, gts};

/// The kit the ports' registrations belong to.
const KIT: &str = "project-git";
/// The gear that answers them.
const GEAR: &str = "studio-artifact-ingest";

/* ── A Git space's event ── */

/// The events a project's sync follows: whatever moves what the sync holds
/// of a repository (its tree, its pull requests and reviews, its checks and
/// CI runs).
const SYNCED_EVENTS: &[&str] = &[
    "push",
    "pull_request",
    "pull_request_sync",
    "pull_request_review",
    "pull_request_review_approved",
    "pull_request_review_rejected",
    "pull_request_review_comment",
    "status",
    "workflow_run",
    "workflow_job",
];

/// The sync of the project's source the event names: the payload and the
/// partition the Re-sync button queues it under, so the two never race on
/// one checkout.
fn sync_on_event(event: &RepositoryEvent<'_>) -> RepositoryEventRun {
    let c = event.connection;
    RepositoryEventRun {
        payload: json!({
            "provider": c.provider,
            "base_url": c.base_url,
            "secret_ref": c.secret_ref,
            "repo_full_path": event.repo,
            "project_id": event.project,
            "workspace_id": event.workspace,
            "organization_id": event.organization,
        }),
        partition_key: format!(
            "{}:{}:{}:{}",
            c.provider, c.secret_ref, event.project, event.repo
        ),
    }
}

inventory::submit! {
    RepositoryEventWork {
        gear: GEAR,
        task_type: INGEST_TASK_TYPE,
        events: SYNCED_EVENTS,
        key: "git-hook",
        run: sync_on_event,
    }
}

/* ── Search ── */

const SEARCH_ROUTE: &str = "/studio-artifact-ingest/v1/search";

/// Whether an answer says the gear is not here, or its kit does not apply:
/// nothing to say, not a failure (as the portal read it, `kitAbsent`).
fn absent(answer: &Answer) -> bool {
    matches!(answer.status, 404 | 503)
        || (!answer.ok()
            && answer
                .body
                .to_string()
                .contains(studio_kit_ports::claims::KIT_NOT_INSTALLED))
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str().filter(|s| !s.is_empty())
}

/// One node of the graph as a hit in the port's words.
pub fn hit_of(node: &Value) -> Option<SearchHit> {
    let id = node["instance_id"].as_str()?.to_owned();
    let type_id = node["type_id"].as_str().unwrap_or_default();
    let kind = match type_id {
        gts::REPO_TYPE => "repository",
        gts::FILE_TYPE => "file",
        gts::ISSUE_TYPE => "issue",
        gts::PULL_REQUEST_TYPE => "pull_request",
        gts::COMMIT_TYPE => "commit",
        gts::COMMENT_TYPE => "comment",
        gts::USER_TYPE => "person",
        _ => "other",
    };
    let v = &node["value"];
    let path = text(v, "path");
    let full_path = text(v, "full_path");
    let title = text(v, "title");
    let title = match kind {
        "file" => path
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_owned())
            .unwrap_or_default(),
        "repository" => full_path.unwrap_or_default().to_owned(),
        "person" => text(v, "login").or(title).unwrap_or_default().to_owned(),
        "commit" => format!(
            "{} {}",
            text(v, "short_sha").unwrap_or_default(),
            title.unwrap_or_default()
        )
        .trim()
        .to_owned(),
        _ => match v["number"].as_i64() {
            Some(number) => format!("#{number} {}", title.unwrap_or_default())
                .trim()
                .to_owned(),
            None => title.unwrap_or_default().to_owned(),
        },
    };
    let detail = match kind {
        "file" => path.unwrap_or_default(),
        "repository" => "",
        _ => full_path.unwrap_or_default(),
    };
    Some(SearchHit {
        title: if title.is_empty() { id.clone() } else { title },
        id,
        kind: kind.to_owned(),
        detail: detail.to_owned(),
        url: text(v, "url").map(str::to_owned),
        project_id: text(v, "project_id").map(str::to_owned),
        workspace_id: text(v, "workspace_id").map(str::to_owned),
        path: path.filter(|_| kind == "file").map(str::to_owned),
    })
}

fn search(api: Api, query: SearchQuery) -> HitsFuture {
    Box::pin(async move {
        let body = json!({ "text": query.text.trim(), "limit": query.limit });
        let answer = api.post_answer(SEARCH_ROUTE, &[], &body).await?;
        if absent(&answer) {
            return Ok(Vec::new());
        }
        if !answer.ok() {
            return Err(answer.refusal());
        }
        Ok(answer.body["nodes"]
            .as_array()
            .map(|nodes| nodes.iter().filter_map(hit_of).collect())
            .unwrap_or_default())
    })
}

inventory::submit! {
    SearchProvider {
        id: "artifacts",
        kit: KIT,
        gear: GEAR,
        order: 10,
        search,
    }
}

/* ── People ── */

const OPEN_PULLS_ROUTE: &str = "/studio-artifact-ingest/v1/open-pull-requests";
const ACTIVITY_ROUTE: &str = "/studio-artifact-ingest/v1/activity";

/// One list of a project, as the person reads it: nothing where the gear
/// is not here.
async fn list(api: &Api, route: &str, project: &str) -> Result<Vec<Value>, String> {
    let query = [("project_id".to_owned(), project.to_owned())];
    let answer = api
        .get_answer(route, &query)
        .await
        .map_err(|ToolError(why)| why)?;
    if absent(&answer) {
        return Ok(Vec::new());
    }
    if !answer.ok() {
        return Err(answer.refusal().0);
    }
    Ok(items_of(answer.body))
}

fn signals(api: Api, project: String) -> SignalsFuture {
    Box::pin(async move {
        let (open_pull_requests, events) = tokio::join!(
            list(&api, OPEN_PULLS_ROUTE, &project),
            list(&api, ACTIVITY_ROUTE, &project)
        );
        ProjectSignals {
            open_pull_requests,
            events,
        }
    })
}

inventory::submit! {
    WorkSignals {
        id: "repositories",
        kit: KIT,
        gear: GEAR,
        order: 10,
        read: signals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_kit_ports::repository_events::EventConnection;
    use uuid::Uuid;

    fn node(type_id: &str, value: Value) -> Value {
        json!({ "type_id": type_id, "instance_id": "n1", "value": value })
    }

    #[test]
    fn a_git_space_event_queues_the_sync_the_resync_button_would() {
        let (org, project, workspace) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let event = RepositoryEvent {
            organization: org,
            project,
            workspace,
            event: "push",
            repo: "acme/web",
            connection: EventConnection {
                id: Uuid::new_v4(),
                provider: "gitea",
                base_url: "https://git.example",
                secret_ref: "studio/gitea",
            },
        };
        let run = sync_on_event(&event);
        assert_eq!(
            run.payload,
            json!({
                "provider": "gitea",
                "base_url": "https://git.example",
                "secret_ref": "studio/gitea",
                "repo_full_path": "acme/web",
                "project_id": project,
                "workspace_id": workspace,
                "organization_id": org,
            })
        );
        assert_eq!(
            run.partition_key,
            format!("gitea:studio/gitea:{project}:acme/web")
        );
        // The payload is the sync's own.
        let payload: crate::artifact_ingest::IngestPayload =
            serde_json::from_value(run.payload).expect("the sync reads it");
        assert_eq!(payload.partition_key(), run.partition_key);
    }

    #[test]
    fn the_sync_follows_what_moves_a_repository() {
        let work = studio_kit_ports::repository_events::works()
            .find(|w| w.task_type == INGEST_TASK_TYPE)
            .expect("registered");
        for event in ["push", "pull_request", "status", "workflow_job"] {
            assert!(work.acts_on(event), "{event}");
        }
        assert!(!work.acts_on("issues"));
        assert!(!work.acts_on("create"));
    }

    #[test]
    fn each_node_is_a_hit_in_the_ports_words() {
        let file = hit_of(&node(
            gts::FILE_TYPE,
            json!({ "path": "src/main.rs", "project_id": "p", "workspace_id": "w" }),
        ))
        .unwrap();
        assert_eq!(file.kind, "file");
        assert_eq!(file.title, "main.rs");
        assert_eq!(file.detail, "src/main.rs");
        assert_eq!(file.path.as_deref(), Some("src/main.rs"));
        assert_eq!(file.project_id.as_deref(), Some("p"));

        let repo = hit_of(&node(gts::REPO_TYPE, json!({ "full_path": "acme/web" }))).unwrap();
        assert_eq!(
            (
                repo.kind.as_str(),
                repo.title.as_str(),
                repo.detail.as_str()
            ),
            ("repository", "acme/web", "")
        );

        let pull = hit_of(&node(
            gts::PULL_REQUEST_TYPE,
            json!({ "number": 12, "title": "Fix it", "full_path": "acme/web", "url": "https://x/12" }),
        ))
        .unwrap();
        assert_eq!(pull.kind, "pull_request");
        assert_eq!(pull.title, "#12 Fix it");
        assert_eq!(pull.detail, "acme/web");
        assert_eq!(pull.url.as_deref(), Some("https://x/12"));
        assert_eq!(pull.path, None);

        let commit = hit_of(&node(
            gts::COMMIT_TYPE,
            json!({ "short_sha": "abc123", "title": "Init" }),
        ))
        .unwrap();
        assert_eq!(commit.title, "abc123 Init");

        let person = hit_of(&node(gts::USER_TYPE, json!({ "login": "ann" }))).unwrap();
        assert_eq!(
            (person.kind.as_str(), person.title.as_str()),
            ("person", "ann")
        );

        // Nothing to call it by: its id.
        let other = hit_of(&node("gts.x.other.v1~", json!({}))).unwrap();
        assert_eq!((other.kind.as_str(), other.title.as_str()), ("other", "n1"));
        assert!(hit_of(&json!({ "type_id": gts::FILE_TYPE })).is_none());
    }

    #[test]
    fn a_gear_that_is_not_here_says_nothing() {
        assert!(absent(&Answer::new(404, String::new())));
        assert!(absent(&Answer::new(503, String::new())));
        assert!(absent(&Answer::new(
            400,
            json!({ "violations": [{ "type": "KIT_NOT_INSTALLED" }] }).to_string()
        )));
        assert!(!absent(&Answer::new(500, "boom".into())));
        assert!(!absent(&Answer::new(200, "{}".into())));
    }
}
