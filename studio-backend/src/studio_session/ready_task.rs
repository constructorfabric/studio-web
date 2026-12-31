//! `session.await_ready` — the wait for an IDE session to answer.
//!
//! ## Why the browser could not keep doing this
//!
//! Kubernetes returns a session record before its Pod is scheduled, and a Pod
//! is `Running` well before Theia binds its port. Whether the IDE is answering
//! yet is therefore something only a probe can tell, and the probe lives in
//! [`SessionService::get`] — which means **the read is what advances the
//! state**. The portal's poll loop was not observing the transition, it was
//! causing it.
//!
//! That is a strange contract to hand a browser. Close the tab during a launch
//! and nothing probes; the session sits `starting` until somebody else asks.
//! And the wait was invisible: no record that a session took ninety seconds to
//! come up, or never did.
//!
//! So the probing read is a run. The portal follows it on `studio-events` like
//! any other background work, and a session comes up whether or not anyone is
//! watching.
//!
//! ## What the result deliberately does not carry
//!
//! The session URL. It embeds a one-shot gate token, and a run's `result` is
//! broadcast to every subscriber in the tenant — so publishing it there would
//! hand one person's IDE credential to everybody. The result says which
//! session reached which state; the caller re-reads the session record, with
//! its own token, to get the URL.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::driver::{LaunchStage, StartWait};
use super::service::SessionService;
use crate::tasks::DEFAULT_MAX_ATTEMPTS;
use crate::tasks::sdk::{TaskContext, TaskHandler, TaskOutcome};

/// Task type. A wire contract: stored on every queued run.
pub const TASK_TYPE: &str = "session.await_ready";

/// How long one attempt watches before handing the wait back to the queue.
///
/// The portal's own loop allowed two minutes and that was the number people
/// complained about on a cold image pull. Three here, and running out is a
/// retry rather than a failure — the session is still coming up, and the next
/// attempt picks the probe back up.
const ATTEMPT_DEADLINE: Duration = Duration::from_secs(3 * 60);

/// How often the session is probed. The same second the browser used: this is
/// a TCP connect against a port that is about to open.
const PROBE_EVERY: Duration = Duration::from_secs(1);

/// Attempts this run may take. A container session keeps the queue's default
/// ([`DEFAULT_MAX_ATTEMPTS`] of [`ATTEMPT_DEADLINE`], ~15 minutes: see
/// [`attempts_spent`]); a session whose runtime asks for longer
/// ([`StartWait`]: a VM booting from a volume made from a large image, up to
/// 30 minutes) gets enough attempts to outlast it, and its own wait, counted
/// from the launch, ends the run ([`out_of_time`]).
const LONG_WAIT_ATTEMPTS: i16 = 12;

/// The run's phase while its session starts: the driver's stage
/// (`scheduling`, `attaching_volume`, `creating_disk`, `booting`,
/// `starting_editor`), or `starting` when the driver cannot say. A wire
/// contract: the portal words each one.
fn starting_phase(stage: Option<LaunchStage>) -> &'static str {
    stage.map_or("starting", LaunchStage::as_str)
}

/// Why a session whose runtime asked for a longer wait has run out of it,
/// `age_secs` after its launch; `None` while it still has time.
fn out_of_time(session: Uuid, age_secs: u64, wait: &StartWait) -> Option<String> {
    (age_secs > wait.within.as_secs()).then(|| {
        format!(
            "session {session} did not start within {} minutes ({})",
            wait.within.as_secs().div_ceil(60),
            wait.why
        )
    })
}

/// Whether an attempt that ran out of time is the run's last: a session with
/// no wait of its own stops where the queue's default would have stopped it.
/// A longer wait normally ends on its own deadline first; its last attempt
/// still says so here rather than retrying into the queue's cap, where the run
/// would fail without this task ending the launch.
fn attempts_spent(attempt: i16, long_wait: bool) -> bool {
    attempt
        >= if long_wait {
            LONG_WAIT_ATTEMPTS
        } else {
            DEFAULT_MAX_ATTEMPTS
        }
}

fn epoch_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Which session this run is waiting for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadyPayload {
    pub session_id: Uuid,
}

/// Probes one starting session until it answers.
pub struct SessionReadyTask {
    service: Arc<SessionService>,
}

impl SessionReadyTask {
    pub fn new(service: Arc<SessionService>) -> Self {
        Self { service }
    }

    /// The run's last word on a launch that will not come up: the launch is
    /// ended first ([`SessionService::abandon_launch`]), so a VM that missed
    /// its wait does not keep its server and boot volume after the run says
    /// it failed. A runtime that refuses is logged and the run still fails
    /// with its own reason: the person needs that one.
    async fn give_up(&self, session: Uuid, handle: &str, reason: String) -> TaskOutcome {
        match self.service.abandon_launch(session, handle).await {
            Ok(true) => tracing::info!(
                %session,
                %handle,
                "studio-session: ended a launch that did not come up: {reason}"
            ),
            Ok(false) => {}
            Err(e) => tracing::warn!(
                %session,
                %handle,
                "studio-session: could not end a launch that did not come up: {e:#}"
            ),
        }
        TaskOutcome::Failed(reason)
    }
}

#[async_trait]
impl TaskHandler for SessionReadyTask {
    fn task_type(&self) -> &'static str {
        TASK_TYPE
    }

    fn max_attempts(&self) -> i16 {
        LONG_WAIT_ATTEMPTS
    }

    async fn run(&self, ctx: &TaskContext) -> TaskOutcome {
        let payload: ReadyPayload = match serde_json::from_value(ctx.payload.clone()) {
            Ok(p) => p,
            Err(e) => return TaskOutcome::Failed(format!("unreadable await_ready payload: {e}")),
        };

        let started = Instant::now();
        let mut announced: Option<&'static str> = None;
        // A runtime that needs longer than the default (a VM booting from a
        // volume made from its image) says so; asked once per attempt.
        let wait = self.service.start_wait(payload.session_id).await;

        loop {
            if ctx.cancelled() {
                return TaskOutcome::Failed(format!(
                    "cancelled while waiting for session {} — the session itself is untouched",
                    payload.session_id
                ));
            }

            // This read IS the probe: it connects to the session port and
            // promotes `starting` to `running` when the IDE answers. It makes
            // no access decision and needs none -- a TaskContext is not a
            // SecurityContext, and this run exists because `create` already
            // authorized the launch it is waiting for.
            let Some(session) = self.service.probe(payload.session_id).await else {
                // Destroyed while we waited, or never ours. Either way there is
                // nothing left to wait for, and retrying cannot bring it back.
                return TaskOutcome::Failed(format!(
                    "session {} is gone (stopped, or never existed in this tenant)",
                    payload.session_id
                ));
            };

            match session.state.as_str() {
                "running" => {
                    return TaskOutcome::done_with(
                        format!("session ready in {}s", started.elapsed().as_secs().max(1)),
                        json!({
                            "session_id": payload.session_id,
                            "workspace_id": session.workspace_id,
                            "state": "running",
                        }),
                    );
                }
                "starting" => {
                    // The step the portal's loader shows: how far the Pod has
                    // come, where the driver can tell, else plain `starting`.
                    // Written only when it changes — one UPDATE and one event each.
                    if let Some(reason) = self.service.launch_fault(payload.session_id).await {
                        return self
                            .give_up(payload.session_id, &session.handle, reason)
                            .await;
                    }
                    let phase = starting_phase(self.service.launch_stage(payload.session_id).await);
                    if announced != Some(phase) {
                        announced = Some(phase);
                        ctx.progress(phase).await;
                    }
                    if let Some((wait, launched)) = &wait
                        && let Some(reason) = out_of_time(
                            payload.session_id,
                            epoch_now().saturating_sub(*launched),
                            wait,
                        )
                    {
                        return self
                            .give_up(payload.session_id, &session.handle, reason)
                            .await;
                    }
                }
                // Stopped, or a state a newer driver reports: either way the
                // session is not coming up, and saying which state it reached
                // beats a generic timeout.
                other => {
                    return TaskOutcome::Failed(format!(
                        "session {} stopped before it became ready (state: {other})",
                        payload.session_id
                    ));
                }
            }

            if started.elapsed() > ATTEMPT_DEADLINE {
                let reason = format!(
                    "session {} still starting after {} minutes",
                    payload.session_id,
                    ATTEMPT_DEADLINE.as_secs() / 60
                );
                if attempts_spent(ctx.attempt, wait.is_some()) {
                    return self
                        .give_up(payload.session_id, &session.handle, reason)
                        .await;
                }
                return TaskOutcome::Retry(reason);
            }

            tokio::select! {
                () = tokio::time::sleep(PROBE_EVERY) => {}
                // A Stop should not wait out the probe interval.
                () = ctx.cancel.cancelled() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use uuid::Uuid;

    use super::{
        ATTEMPT_DEADLINE, DEFAULT_MAX_ATTEMPTS, LONG_WAIT_ATTEMPTS, LaunchStage, StartWait,
        attempts_spent, out_of_time, starting_phase,
    };

    /// A VM booting from a volume made from a 16 GiB image: 13 minutes.
    fn vm_wait(minutes: u64) -> StartWait {
        StartWait {
            within: Duration::from_secs(minutes * 60),
            why: "boot volume from a 16 GiB image".into(),
        }
    }

    #[test]
    fn a_session_with_a_longer_wait_fails_only_past_it() {
        let id = Uuid::nil();
        let wait = vm_wait(13);
        assert_eq!(out_of_time(id, 12 * 60, &wait), None);
        assert_eq!(out_of_time(id, 13 * 60, &wait), None);
        let reason = out_of_time(id, 13 * 60 + 1, &wait).unwrap();
        assert!(
            reason.ends_with("did not start within 13 minutes (boot volume from a 16 GiB image)"),
            "{reason}"
        );
        // The cap a VM may ask for (30 minutes) fits in the attempts.
        let attempts = u64::try_from(LONG_WAIT_ATTEMPTS).unwrap();
        assert!(attempts * ATTEMPT_DEADLINE.as_secs() > 30 * 60);
        assert_eq!(out_of_time(id, 29 * 60, &vm_wait(30)), None);
    }

    #[test]
    fn a_container_session_stops_where_it_always_did() {
        // No wait of its own: the queue's default number of attempts.
        assert!(!attempts_spent(DEFAULT_MAX_ATTEMPTS - 1, false));
        assert!(attempts_spent(DEFAULT_MAX_ATTEMPTS, false));
        // A longer wait keeps retrying; its own deadline ends it.
        assert!(!attempts_spent(DEFAULT_MAX_ATTEMPTS, true));
        assert!(!attempts_spent(LONG_WAIT_ATTEMPTS - 1, true));
        // ...up to its last attempt, which fails here (and ends the launch)
        // instead of being dropped by the queue.
        assert!(attempts_spent(LONG_WAIT_ATTEMPTS, true));
    }

    /// The portal words these six; renaming one silently drops its step.
    #[test]
    fn the_phase_is_the_drivers_stage_or_plain_starting() {
        assert_eq!(starting_phase(Some(LaunchStage::Booting)), "booting");
        assert_eq!(
            starting_phase(Some(LaunchStage::CreatingDisk)),
            "creating_disk"
        );
        assert_eq!(starting_phase(None), "starting");
        assert_eq!(starting_phase(Some(LaunchStage::Scheduling)), "scheduling");
        assert_eq!(
            starting_phase(Some(LaunchStage::AttachingVolume)),
            "attaching_volume"
        );
        assert_eq!(
            starting_phase(Some(LaunchStage::StartingEditor)),
            "starting_editor"
        );
    }
}
