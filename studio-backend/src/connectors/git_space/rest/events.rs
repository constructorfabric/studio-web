//! Git space events supply a repository name only. Resolve the connection,
//! tenant, projects, and credential references from Studio's own records.
//!
//! What an event is worth to a project is the kits': each run a kit queues
//! for a project's source is its registration on the repository-event port
//! (`studio_kit_ports::repository_events`), queued here on the core's proof
//! of the organization. The core's own part is a CI run's wake and a pull
//! request's preview, each through its own port (`studio_kit_ports::ci`).
use super::*;
use crate::connectors::{rest::Connectors, service::gear_context};
use aws_lc_rs::hmac;
use axum::{body::Bytes, http::HeaderMap};
use serde_json::Value;
use studio_kit_ports::repository_events::{
    EventConnection, RepositoryEvent, RepositoryEventWork, works,
};
use studio_kit_ports::tasks::{NewRun, TASK_QUEUE_INSTANCE_ID, TaskQueue};
use toolkit::client_hub::ClientScope;

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GitSpaceEventReceipt {
    pub queued: usize,
}

fn verified(secret: &str, signature: &str, body: &[u8]) -> bool {
    let Ok(bytes) = hex::decode(signature) else {
        return false;
    };
    !secret.is_empty()
        && hmac::verify(
            &hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
            body,
            &bytes,
        )
        .is_ok()
}

/// A push to a repository of the installation's Git (#1330), as the
/// organization's audit keeps it: every push the Git space's hook reports,
/// whoever made it (a session, or anybody else with access), since the hook
/// cannot tell. The person is the Studio person the providing kit linked to
/// the Gitea account that pushed (a session of one person pushes with that
/// person's own account), and the event is theirs then; a push with the
/// space's service account names no person.
const PUSHED: &str = "repository.pushed";

inventory::submit! {
    crate::audit::AuditAction {
        gear: "studio-connector",
        action: PUSHED,
        gate: crate::audit::Gate::Noted,
        routes: &[],
        detail: &["ref", "before", "after", "commits", "forced", "pusher_id", "person"],
        summary: "A push to a repository of the installation's Git, as its hook reported it.",
    }
}

/// The Gitea id of the account a push `data` names.
fn pusher_id(data: &Value) -> Option<i64> {
    data["pusher"]["id"].as_i64().filter(|id| *id > 0)
}

/// The audit event of a push `data` reported to repository `repo` of
/// organization `org`, by `person` when the pusher is linked to one, or
/// `None` when the payload is not a push's.
fn push_event(
    ctx: &SecurityContext,
    org: uuid::Uuid,
    repo: &str,
    data: &Value,
    person: Option<uuid::Uuid>,
) -> Option<crate::audit::AuditEvent> {
    let text = |v: &Value, max: usize| v.as_str().map(|s| s.chars().take(max).collect::<String>());
    let git_ref = text(&data["ref"], 256)?;
    let before = text(&data["before"], 64)?;
    let after = text(&data["after"], 64)?;
    let commits = data["total_commits"]
        .as_u64()
        .or_else(|| data["commits"].as_array().map(|c| c.len() as u64))
        .unwrap_or(0);
    let event = match person {
        Some(person) => {
            crate::audit::AuditEvent::by_subject(person, org, "studio-connector", PUSHED)
        }
        None => crate::audit::AuditEvent::new(ctx, org, "studio-connector", PUSHED),
    };
    Some(event.on(repo).with(serde_json::json!({
        "ref": git_ref,
        "before": before,
        "after": after,
        "commits": commits,
        "forced": data["forced"].as_bool().unwrap_or(false),
        "pusher_id": pusher_id(data),
        "person": person,
    })))
}

/// The events the core acts on itself: a CI run's event wakes whoever waits on CI,
/// and a pull request's queues its preview where a kit handles previews.
const CI_EVENTS: &[&str] = &["workflow_run", "workflow_job"];
const PULL_EVENTS: &[&str] = &["pull_request", "pull_request_sync"];

/// The registrations that act on `event`, of the gears this deployment runs.
fn works_on(event: &str) -> Vec<&'static RepositoryEventWork> {
    works()
        .filter(|w| crate::composition::contributes(w.gear) && w.acts_on(event))
        .collect()
}

fn refused() -> CanonicalError {
    GitSpaceError::permission_denied()
        .with_reason("GIT_SPACE_EVENT_REFUSED")
        .create()
}
fn unavailable(_: impl std::fmt::Display) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail("Git space refresh unavailable")
        .create()
}

pub(super) async fn receive(
    Extension(spaces): Extension<GitSpaces>,
    Extension(connectors): Extension<Connectors>,
    Query(q): Query<OrgQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<JsonBody<GitSpaceEventReceipt>> {
    let org = org_of(q.organization_id.as_deref())?;
    let svc = connectors.0.ok_or_else(refused)?;
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    };
    let signature = header("x-gitea-signature");
    if signature.len() != 64 {
        return Err(refused());
    }
    let secret = svc
        .platform_secret(&format!("studio-git-hook-{org}"))
        .await
        .map_err(unavailable)?
        .ok_or_else(refused)?;
    if !verified(&secret, signature, &body) {
        return Err(refused());
    }
    let ack = |queued| Ok(Json(GitSpaceEventReceipt { queued }));
    let event = header("x-gitea-event");
    let event_works = works_on(event);
    let pushed = event == "push";
    if event_works.is_empty()
        && !pushed
        && !CI_EVENTS.contains(&event)
        && !PULL_EVENTS.contains(&event)
    {
        return ack(0);
    }
    let provider = spaces.get()?;
    let space = provider
        .space_of(org)
        .await
        .map_err(unavailable)?
        .ok_or_else(refused)?;
    let data: Value = serde_json::from_slice(&body).map_err(|_| refused())?;
    let repo = data["repository"]["full_name"]
        .as_str()
        .ok_or_else(refused)?;
    let (owner, name) = repo.split_once('/').ok_or_else(refused)?;
    if !owner.eq_ignore_ascii_case(&space.owner) || name.is_empty() || name.contains('/') {
        return Err(refused());
    }
    let ctx = gear_context(org).map_err(unavailable)?;
    if !spaces.applies(&ctx, org, provider.kit()).await {
        return Err(refused());
    }
    if pushed {
        let person = match pusher_id(&data) {
            Some(id) => provider.person_of(org, id).await.unwrap_or_else(|error| {
                tracing::warn!(%org, "studio-connector: a push's pusher could not be read back: {error:#}");
                None
            }),
            None => None,
        };
        if let Some(audited) = push_event(&ctx, org, repo, &data, person) {
            crate::audit::Audit::new(Arc::clone(&spaces.0))
                .note(&ctx, audited)
                .await;
        }
        if event_works.is_empty() {
            return ack(0);
        }
    }
    let reached = crate::tasks::core_reached(&ctx, org).map_err(unavailable)?;
    let connection = svc
        .own_connections_of(org)
        .await
        .map_err(unavailable)?
        .into_iter()
        .find(|c| c.id == space.connection_id && c.provider == provider.provider())
        .ok_or_else(refused)?;
    if CI_EVENTS.contains(&event) {
        studio_kit_ports::ci::WAKE.notify_waiters();
    }
    let queue = spaces
        .0
        .get_scoped::<dyn TaskQueue>(&ClientScope::gts_id(TASK_QUEUE_INSTANCE_ID))
        .map_err(unavailable)?;
    let am = svc.account_management().as_ref();
    // The organizations gear walks its tree; this gear asks it (its port).
    let projects = spaces
        .0
        .get::<dyn crate::organizations::port::ProjectsOf>()
        .map_err(unavailable)?
        .projects_of(&ctx, org)
        .await
        .map_err(unavailable)?;
    let mut queued = 0;
    for project in projects {
        let Some(sources) = crate::project_sources::read(am, &ctx, project.id).await else {
            continue;
        };
        let Some(source) = sources.iter().find(|s| {
            s.connection_id == Some(connection.id) && s.full_path.eq_ignore_ascii_case(repo)
        }) else {
            continue;
        };
        let on = RepositoryEvent {
            organization: org,
            project: project.id,
            workspace: project.workspace_id,
            event,
            repo: &source.full_path,
            connection: EventConnection {
                id: connection.id,
                provider: &connection.provider,
                base_url: &connection.base_url,
                secret_ref: &connection.secret_ref,
            },
        };
        for work in &event_works {
            let run = (work.run)(&on);
            // Bind idempotency to authenticated bytes. Delivery headers alone can be replayed with a different ID.
            let key = work.idempotency_key(project.id, signature);
            queue
                .enqueue(
                    &reached,
                    NewRun {
                        tenant: org,
                        task_type: work.task_type,
                        payload: run.payload,
                        partition_key: Some(&run.partition_key),
                        idempotency_key: Some(&key),
                        coalesce_queued: true,
                        notify_workspace_id: Some(project.id),
                    },
                )
                .await
                .map_err(unavailable)?;
            queued += 1;
        }
        if PULL_EVENTS.contains(&event)
            && let Some(number) = data["pull_request"]["number"]
                .as_i64()
                .or_else(|| data["number"].as_i64())
                .filter(|n| *n > 0)
            && studio_kit_ports::tasks::handler(studio_kit_ports::ci::PREVIEW_TASK).is_some()
        {
            queue
                .enqueue(
                    &reached,
                    NewRun {
                        tenant: org,
                        task_type: studio_kit_ports::ci::PREVIEW_TASK,
                        payload: serde_json::to_value(studio_kit_ports::ci::PreviewEvent {
                            org,
                            project: project.id,
                            connection: connection.id,
                            repo: source.full_path.clone(),
                            number,
                        })
                        .map_err(unavailable)?,
                        partition_key: Some(&format!(
                            "review-preview:{}:{}:{number}",
                            project.id, source.full_path
                        )),
                        idempotency_key: Some(&format!("preview:{}:{signature}", project.id)),
                        coalesce_queued: true,
                        notify_workspace_id: Some(project.id),
                    },
                )
                .await
                .map_err(unavailable)?;
            queued += 1;
        }
    }
    ack(queued)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hook_signature_binds_org_secret_and_exact_bytes() {
        let body = br#"{"action":"opened"}"#;
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"synthetic");
        let sig = hex::encode(hmac::sign(&key, body).as_ref());
        assert!(verified("synthetic", &sig, body));
        assert!(!verified("other", &sig, body));
        assert!(!verified("synthetic", &sig, b"{}"));
        assert!(!verified("synthetic", "bad", body));
    }
}
