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

// ── A project with its own build (ADR-0054 §7) ──────────────────────────────
//
// Stages 6-9 are the delivery path's (path.rs) as Releases draws them: an
// own build built by a Job in its environment's cluster is counted there,
// with no CI run and no profile bound (TEST, 2026-12-02). The core marks the
// focus, the first stage neither done nor unknown, and numbers the stages.

mod own_build {
    use super::*;
    use crate::path::{self, PathEnvironment, SignInState};
    use serde_json::json;
    use studio_kit_ports::builds::BuildRecord;

    const ENV: Uuid = Uuid::from_u128(0xe1);

    fn cluster_build(id: &str, status: &str) -> BuildRecord {
        BuildRecord::of(&json!({
            "build_id": id,
            "where": "studio",
            "status": status,
            "images": [{"app": "web", "image": "registry.example/acme/learn/web:1"}],
            "chart": {"reference": "oci://registry.example/acme/learn/chart", "version": "0.1.0"},
        }))
    }

    /// The environment as the project's status hands it over for an own
    /// build: bound by itself (`bound: own_build || ...`), no profile to bind.
    fn environment(missing: &[&str]) -> PathEnvironment {
        PathEnvironment {
            env: serde_json::from_value(json!({
                "id": ENV,
                "name": "test",
                "kind": "kubernetes",
                "connection_id": Uuid::from_u128(9),
                "registry": "registry.example/acme",
                "updated_by": "admin",
                "updated_at": "2026-11-01T00:00:00Z",
            }))
            .expect("an environment"),
            bound: true,
            missing_secrets: missing.iter().map(|k| (*k).to_owned()).collect(),
        }
    }

    fn facts(builds: Vec<BuildRecord>, missing: &[&str]) -> path::PathFacts {
        path::PathFacts {
            // An own build's product is its repository.
            product_revision: Some(0),
            builds,
            environments: vec![environment(missing)],
            deployments: Vec::new(),
            research_kit: false,
            // Read as a gear: the project's status.
            sign_in: SignInState::NotAsked,
            tip: None,
        }
    }

    /// The path's steps, as the project's status reads them.
    fn steps(f: &path::PathFacts) -> Vec<DeliveryStep> {
        path::project_path(f).steps.iter().map(Into::into).collect()
    }

    /// Stages 6-9 as the kit decides them from the path, with no CI run at
    /// all.
    fn stages(f: &path::PathFacts) -> Vec<KitStage> {
        let steps = steps(f);
        DeliveryWords.delivery_stages(&DeliveryFacts {
            revision: f.product_revision,
            ci: Some(&BuildFacts::Never),
            path: Some(&steps),
            ..DeliveryFacts::default()
        })
    }

    fn stage<'s>(stages: &'s [KitStage], id: &str) -> &'s KitStage {
        stages.iter().find(|s| s.id == id).expect("the stage")
    }

    #[test]
    fn a_passed_cluster_build_is_built_and_imaged_and_a_ready_environment_is_done() {
        let f = facts(vec![cluster_build("b-7", "passed")], &[]);
        let product = steps(&f).into_iter().find(|s| s.id == "product");
        assert_eq!(product.map(|s| s.state), Some(DeliveryState::Done));
        let all = stages(&f);
        let build = stage(&all, "build");
        assert_eq!(build.state, StageState::Done, "{}", build.cause);
        assert_eq!(build.object.as_deref(), Some("b-7"));
        assert_eq!(stage(&all, "images").state, StageState::Done);
        let env = stage(&all, "environment");
        assert_eq!(env.state, StageState::Done, "{}", env.cause);
        assert_eq!(env.object, Some(ENV.to_string()));
        // No profile to bind for an own build: nothing asks for one.
        assert!(env.action.as_ref().is_none_or(|a| a.kind != "bind_profile"));
        // What is left is the deploy, as Releases says: the only stage not
        // done, so the focus.
        assert_eq!(stage(&all, "deploy").state, StageState::Todo);
        assert_eq!(
            all.iter()
                .filter(|s| s.state != StageState::Done)
                .map(|s| s.id)
                .collect::<Vec<_>>(),
            ["deploy"]
        );
    }

    #[test]
    fn the_cluster_build_counts_where_there_is_no_ci_run() {
        // The newest build runs; the one before passed and made the images.
        let all = stages(&facts(
            vec![
                cluster_build("b-8", "running"),
                cluster_build("b-7", "passed"),
            ],
            &[],
        ));
        assert_eq!(stage(&all, "build").state, StageState::Running);
        assert_eq!(stage(&all, "images").state, StageState::Done);

        // Nothing built yet: to do, not unknown, and the first stage of
        // the kit's not done.
        let none = stages(&facts(Vec::new(), &[]));
        assert_eq!(stage(&none, "build").state, StageState::Todo);
        assert_eq!(stage(&none, "images").state, StageState::Todo);
    }

    #[test]
    fn a_missing_secret_blocks_the_environment_and_says_what_to_do() {
        let all = stages(&facts(
            vec![cluster_build("b-7", "passed")],
            &["DB_PASSWORD"],
        ));
        assert_eq!(stage(&all, "build").state, StageState::Done);
        assert_eq!(stage(&all, "images").state, StageState::Done);
        let env = stage(&all, "environment");
        assert_eq!(env.state, StageState::Blocked);
        assert_eq!(
            env.action.as_ref().map(|a| a.kind.as_str()),
            Some("provide_secret")
        );
    }
}
