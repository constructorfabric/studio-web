//! The delivery kit's words: the build step, a failed build or deploy, and
//! the stages from the build to running.

use studio_kit_ports::path::StageAction;
use uuid::Uuid;

use super::*;
use DeliveryState as D;

fn step(id: &'static str, state: D, reason: &str) -> DeliveryStep {
    DeliveryStep {
        id,
        state,
        reason: reason.to_owned(),
        action: None,
        build_id: None,
        environment_id: None,
        deployment_id: None,
    }
}

fn dep(state: &str, at: &str, env: &str) -> Deploy {
    Deploy {
        state: state.into(),
        at: at.into(),
        environment_name: env.into(),
        ..Deploy::default()
    }
}

#[test]
fn a_studio_build_record_comes_first_then_the_ci_run() {
    let mut record = step(
        "build",
        D::Failed,
        "Build b-7 failed: the gear api did not build.",
    );
    record.build_id = Some("b-7".into());
    record.action = Some(StageAction::new("open_gear", "Open the gear"));
    let passed = BuildFacts::Last {
        status: "passed".into(),
        sha: "abc1234".into(),
    };
    let s = build_stage(Some(&record), Some(&passed));
    assert_eq!(s.state, StageState::Failed);
    assert_eq!(s.object.as_deref(), Some("b-7"));
    assert_eq!(
        s.action.as_ref().map(|a| a.kind.as_str()),
        Some("open_gear")
    );

    // No record in Studio: the CI run on the main branch says it.
    let nothing = step("build", D::Next, "Nothing is built yet.");
    let s = build_stage(Some(&nothing), Some(&passed));
    assert_eq!(s.state, StageState::Done);
    assert_eq!(
        s.cause,
        "The last CI build on the main branch passed at abc1234."
    );
    let failed = BuildFacts::Last {
        status: "failed".into(),
        sha: String::new(),
    };
    assert_eq!(
        build_stage(Some(&nothing), Some(&failed)).state,
        StageState::Failed
    );
    // Neither: the delivery path's own word.
    let s = build_stage(Some(&nothing), Some(&BuildFacts::Never));
    assert_eq!(
        (s.state, s.cause.as_str()),
        (StageState::Todo, "Nothing is built yet.")
    );
    assert_eq!(build_stage(None, None).state, StageState::Unknown);
}

#[test]
fn the_stages_after_the_build_are_the_steps_or_not_known() {
    let env = Uuid::from_u128(5);
    let mut environment = step(
        "environment",
        D::Blocked,
        "1 thing is missing before a deploy to dev.",
    );
    environment.environment_id = Some(env);
    let steps = [environment];
    let stages = DeliveryWords.delivery_stages(&DeliveryFacts {
        path: Some(&steps),
        ..DeliveryFacts::default()
    });
    let ids: Vec<&str> = stages.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["build", "images", "environment", "deploy"]);
    assert_eq!(stages[2].state, StageState::Blocked);
    assert_eq!(stages[2].object, Some(env.to_string()));
    assert_eq!(stages[3].state, StageState::Unknown);
    assert_eq!(stages[3].cause, "Could not read the releases.");
}

#[test]
fn a_failed_build_or_deploy_blocks() {
    let mut f = StatusFacts::default();
    let unread: Vec<&str> = DeliveryWords.unread(&f).iter().map(|u| u.name).collect();
    assert_eq!(unread, ["builds", "deployments", "releases"]);
    f.part.build = Some(BuildFacts::Last {
        status: "failed".into(),
        sha: "def5678".into(),
    });
    f.part.deployments = Some(vec![
        dep("succeeded", "2026-11-01T10:00:00Z", "dev"),
        dep("failed", "2026-11-02T00:00:00Z", "test"),
    ]);
    let step = &DeliveryWords.steps(&f)[0];
    assert_eq!(
        (step.done, step.status.as_str(), step.flow),
        (Some(false), "Last build failed at def5678.", Some("failed"))
    );
    let phrases: Vec<String> = DeliveryWords
        .signals(&f)
        .into_iter()
        .map(|s| s.phrase)
        .collect();
    assert_eq!(phrases, ["last build failed", "last deploy to test failed"]);
}

#[test]
fn the_last_deploy_is_the_newest_that_ran_installs_only() {
    let a = dep("succeeded", "2026-11-01T00:00:00Z", "dev");
    let b = dep("failed", "2026-11-03T00:00:00Z", "dev");
    let mut c = dep("succeeded", "2026-11-04T00:00:00Z", "dev");
    c.action = Some("uninstall".into());
    let d = dep("queued", "2026-11-05T00:00:00Z", "dev");
    let all = [a, b.clone(), c, d];
    assert_eq!(last_deploy(&all), Some(&b));
    assert_eq!(last_deploy(&[]), None);
}
