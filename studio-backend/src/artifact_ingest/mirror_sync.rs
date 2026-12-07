use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::tasks::sdk::SyncReporter;

const POLL_EVERY: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) enum MirrorSync {
    Complete,
    Refused(String),
    NotYet(String),
    StillRunning(String),
}

#[derive(Deserialize)]
struct Accepted {
    session_id: String,
}

#[derive(Deserialize)]
struct Session {
    status: String,
    #[serde(default)]
    progress_percent: i32,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct MirrorRecord {
    mirror_session: String,
}

enum EarlierAttempt {
    None,
    MirrorDone,
    MirrorSession(String),
}

fn earlier_attempt(recorded: Option<&Value>) -> EarlierAttempt {
    match recorded {
        Some(detail @ Value::Object(_)) => {
            match serde_json::from_value::<MirrorRecord>(detail.clone()) {
                Ok(record) => EarlierAttempt::MirrorSession(record.mirror_session),
                Err(_) => EarlierAttempt::MirrorDone,
            }
        }
        _ => EarlierAttempt::None,
    }
}

pub(super) fn mirror_already_synced(recorded: Option<&Value>) -> bool {
    matches!(earlier_attempt(recorded), EarlierAttempt::MirrorDone)
}

async fn session(http: &reqwest::Client, url: &str, platform_token: &str) -> Option<Session> {
    match http.get(url).bearer_auth(platform_token).send().await {
        Ok(response) if response.status().is_success() => response.json::<Session>().await.ok(),
        _ => None,
    }
}

async fn start_sync(
    http: &reqwest::Client,
    base: &str,
    platform_token: &str,
    credential_key: &str,
    repo_full_path: &str,
) -> Result<String, MirrorSync> {
    let mut start = http
        .post(format!(
            "{base}/github-mirror/v1/repos/{repo_full_path}/sync"
        ))
        .bearer_auth(platform_token);
    if !credential_key.trim().is_empty() {
        start = start.query(&[("credential_key", credential_key)]);
    }
    match start.send().await {
        Ok(response) if response.status().is_success() => response
            .json::<Accepted>()
            .await
            .map(|accepted| accepted.session_id)
            .map_err(|e| {
                MirrorSync::NotYet(format!(
                    "the GitHub mirror accepted the sync of {repo_full_path} but its answer was unreadable: {e}"
                ))
            }),
        Ok(response) => {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            let why =
                format!("the GitHub mirror refused to sync {repo_full_path} ({status}): {body}");
            let passes = matches!(
                status,
                reqwest::StatusCode::CONFLICT | reqwest::StatusCode::TOO_MANY_REQUESTS
            );
            Err(if status.is_client_error() && !passes {
                MirrorSync::Refused(why)
            } else {
                MirrorSync::NotYet(why)
            })
        }
        Err(e) => Err(MirrorSync::NotYet(format!(
            "the GitHub mirror could not be reached to sync {repo_full_path}: {e}"
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn sync_mirror(
    mirror_base_url: &str,
    platform_token: &str,
    credential_key: &str,
    repo_full_path: &str,
    recorded: Option<&Value>,
    deadline: Instant,
    cancel: &CancellationToken,
    progress: &SyncReporter,
) -> MirrorSync {
    let earlier = match earlier_attempt(recorded) {
        EarlierAttempt::MirrorDone => return MirrorSync::Complete,
        EarlierAttempt::MirrorSession(id) => Some(id),
        EarlierAttempt::None => None,
    };
    let http = match reqwest::Client::builder().timeout(REQUEST_TIMEOUT).build() {
        Ok(http) => http,
        Err(e) => {
            return MirrorSync::NotYet(format!("the GitHub mirror client could not be built: {e}"));
        }
    };
    let base = mirror_base_url.trim_end_matches('/');
    let session_url = |id: &str| format!("{base}/github-mirror/v1/sessions/{id}");

    let mut reusable = None;
    if let Some(id) = earlier {
        if let Some(found) = session(&http, &session_url(&id), platform_token).await
            && !matches!(found.status.as_str(), "failed" | "interrupted")
        {
            reusable = Some(id);
        }
    }
    let session_id = match reusable {
        Some(id) => id,
        None => {
            progress.set(format!(
                "asking the GitHub mirror to sync {repo_full_path}…"
            ));
            match start_sync(&http, base, platform_token, credential_key, repo_full_path).await {
                Ok(id) => id,
                Err(outcome) => return outcome,
            }
        }
    };
    let record = serde_json::to_value(MirrorRecord {
        mirror_session: session_id.clone(),
    })
    .unwrap_or_default();
    progress.set_with(
        format!("the GitHub mirror is syncing {repo_full_path}…"),
        record.clone(),
    );

    let url = session_url(&session_id);
    loop {
        if let Some(found) = session(&http, &url, platform_token).await {
            match found.status.as_str() {
                "complete" => return MirrorSync::Complete,
                "failed" | "interrupted" => {
                    return MirrorSync::NotYet(format!(
                        "the GitHub mirror's sync {session_id} of {repo_full_path} ended {}: {}",
                        found.status,
                        found.error.unwrap_or_default()
                    ));
                }
                _ => progress.set_with(
                    format!(
                        "the GitHub mirror is syncing {repo_full_path}: {}%",
                        found.progress_percent
                    ),
                    record.clone(),
                ),
            }
        }
        if Instant::now() + POLL_EVERY >= deadline || cancel.is_cancelled() {
            return MirrorSync::StillRunning(format!(
                "the GitHub mirror is still syncing {repo_full_path} (session {session_id}); the next attempt waits for it"
            ));
        }
        tokio::select! {
            () = tokio::time::sleep(POLL_EVERY) => {}
            () = cancel.cancelled() => {}
        }
    }
}
