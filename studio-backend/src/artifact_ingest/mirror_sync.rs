use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use crate::tasks::sdk::SyncReporter;

const POLL_EVERY: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) enum MirrorSync {
    Complete,
    Refused(String),
    NotYet(String),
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

pub(super) async fn sync_mirror(
    mirror_base_url: &str,
    platform_token: &str,
    credential_key: &str,
    repo_full_path: &str,
    deadline: Instant,
    cancel: &CancellationToken,
    progress: &SyncReporter,
) -> MirrorSync {
    let http = match reqwest::Client::builder().timeout(REQUEST_TIMEOUT).build() {
        Ok(http) => http,
        Err(e) => {
            return MirrorSync::NotYet(format!("the GitHub mirror client could not be built: {e}"));
        }
    };
    let base = mirror_base_url.trim_end_matches('/');

    let mut start = http
        .post(format!(
            "{base}/github-mirror/v1/repos/{repo_full_path}/sync"
        ))
        .bearer_auth(platform_token);
    if !credential_key.trim().is_empty() {
        start = start.query(&[("credential_key", credential_key)]);
    }
    progress.set(format!(
        "asking the GitHub mirror to sync {repo_full_path}…"
    ));
    let session_id = match start.send().await {
        Ok(response) if response.status().is_success() => match response.json::<Accepted>().await {
            Ok(accepted) => accepted.session_id,
            Err(e) => {
                return MirrorSync::NotYet(format!(
                    "the GitHub mirror accepted the sync of {repo_full_path} but its answer was unreadable: {e}"
                ));
            }
        },
        Ok(response) => {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            let why =
                format!("the GitHub mirror refused to sync {repo_full_path} ({status}): {body}");
            return if status.is_client_error() && status != reqwest::StatusCode::TOO_MANY_REQUESTS {
                MirrorSync::Refused(why)
            } else {
                MirrorSync::NotYet(why)
            };
        }
        Err(e) => {
            return MirrorSync::NotYet(format!(
                "the GitHub mirror could not be reached to sync {repo_full_path}: {e}"
            ));
        }
    };

    let session_url = format!("{base}/github-mirror/v1/sessions/{session_id}");
    loop {
        let session = match http
            .get(&session_url)
            .bearer_auth(platform_token)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => response.json::<Session>().await.ok(),
            _ => None,
        };
        if let Some(session) = session {
            match session.status.as_str() {
                "complete" => return MirrorSync::Complete,
                "failed" | "interrupted" => {
                    return MirrorSync::NotYet(format!(
                        "the GitHub mirror's sync {session_id} of {repo_full_path} ended {}: {}",
                        session.status,
                        session.error.unwrap_or_default()
                    ));
                }
                _ => progress.set(format!(
                    "the GitHub mirror is syncing {repo_full_path}: {}%",
                    session.progress_percent
                )),
            }
        }
        if Instant::now() + POLL_EVERY >= deadline || cancel.is_cancelled() {
            return MirrorSync::NotYet(format!(
                "the GitHub mirror is still syncing {repo_full_path} (session {session_id}); the next attempt waits for it"
            ));
        }
        tokio::select! {
            () = tokio::time::sleep(POLL_EVERY) => {}
            () = cancel.cancelled() => {}
        }
    }
}
