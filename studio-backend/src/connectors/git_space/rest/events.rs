//! Git space events supply a repository name only. Resolve the connection,
//! tenant, projects, and credential references from Studio's own records.
use super::*;
use crate::connectors::{rest::Connectors, service::gear_context};
use aws_lc_rs::hmac;
use axum::{body::Bytes, http::HeaderMap};
use serde_json::{Value, json};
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
    match header("x-gitea-event") {
        "push"
        | "pull_request"
        | "pull_request_sync"
        | "pull_request_review"
        | "pull_request_review_approved"
        | "pull_request_review_rejected"
        | "pull_request_review_comment"
        | "status"
        | "workflow_run"
        | "workflow_job" => (),
        _ => return ack(0),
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
    let reached = crate::tasks::core_reached(&ctx, org).map_err(unavailable)?;
    let connection = svc
        .own_connections_of(org)
        .await
        .map_err(unavailable)?
        .into_iter()
        .find(|c| c.id == space.connection_id && c.provider == provider.provider())
        .ok_or_else(refused)?;
    if matches!(header("x-gitea-event"), "workflow_run" | "workflow_job") {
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
        let payload = json!({"provider":connection.provider,"base_url":connection.base_url,"secret_ref":connection.secret_ref,"repo_full_path":source.full_path,"project_id":project.id,"workspace_id":project.workspace_id,"organization_id":org});
        let partition = format!(
            "{}:{}:{}:{}",
            connection.provider, connection.secret_ref, project.id, source.full_path
        );
        // Bind idempotency to authenticated bytes. Delivery headers alone can be replayed with a different ID.
        let key = format!("git-hook:{}:{signature}", project.id);
        queue
            .enqueue(
                &reached,
                NewRun {
                    tenant: org,
                    task_type: "artifact.ingest",
                    payload,
                    partition_key: Some(&partition),
                    idempotency_key: Some(&key),
                    coalesce_queued: true,
                    notify_workspace_id: Some(project.id),
                },
            )
            .await
            .map_err(unavailable)?;
        queued += 1;
        if matches!(
            header("x-gitea-event"),
            "pull_request" | "pull_request_sync"
        ) && let Some(number) = data["pull_request"]["number"]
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
