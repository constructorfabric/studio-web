//! The one path: the same stages, numbers and words whichever gear asks,
//! assembled from what the kits linked into this build declare and decide.
//! How each kit decides its own stages is tested in its crate.

use serde_json::json;
use uuid::Uuid;

use super::DeliveryState as D;
use super::*;
use crate::organizations::status::{
    BuildFacts, FindingFacts, ModelFacts, ProductFacts, SpecQueues, StatusFacts, StatusPart,
};

// The kits as they declare the stages they own.
const PRODUCT_KIT: &str = "project-product";
const DELIVERY_KIT: &str = "delivery";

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

fn action(kind: &str, label: &str) -> Option<StageAction> {
    Some(StageAction::new(kind, label))
}

fn gears(n: u32) -> ProductFacts {
    ProductFacts {
        gears: n,
        resolves: Some(true),
        errors: 0,
        written: false,
    }
}

fn ids(stages: &[Stage]) -> Vec<&'static str> {
    stages.iter().map(|s| s.id).collect()
}

#[test]
fn every_stage_has_its_one_number() {
    assert_eq!(
        stage_ids(),
        [
            "sources",
            "documents",
            "model",
            "findings",
            "product",
            "build",
            "images",
            "environment",
            "deploy"
        ]
    );
    let numbers: Vec<u32> = stage_ids().iter().map(|id| number_of(id)).collect();
    assert_eq!(numbers, (1..=9).collect::<Vec<u32>>());
    assert_eq!(Stage::new("product", StageState::Todo, "").number, 5);
    assert_eq!(Stage::new("deploy", StageState::Todo, "").tab, "releases");
    assert_eq!(Stage::new("findings", StageState::Todo, "").tab, "issues");
    assert_eq!(number_of("kind"), 0);
}

#[test]
fn the_kept_check_is_the_newest_of_any_profile() {
    let record = json!({"checks": {
        "dev": {"ok": false, "errors": 2, "revision": 3, "checked_at": "2026-11-20T10:00:00Z"},
        "prod": {"ok": true, "errors": 0, "revision": 4, "checked_at": "2026-11-21T10:00:00Z"},
        "old": {"note": "no verdict"}
    }});
    assert_eq!(
        check_facts(&record),
        Some(CheckFacts {
            ok: true,
            errors: 0,
            revision: Some(4)
        })
    );
    assert_eq!(check_facts(&json!({})), None);
}

#[test]
fn the_delivery_stages_say_what_releases_says() {
    let env = Uuid::from_u128(5);
    let deployed = Uuid::from_u128(6);
    let mut build = step("build", D::Done, "Build b-1 passed.");
    build.build_id = Some("b-1".into());
    let image = step("image", D::Done, "0.1.0 is published with 2 images.");
    let mut environment = step(
        "environment",
        D::Blocked,
        "1 thing is missing before a deploy to dev.",
    );
    environment.environment_id = Some(env);
    environment.action = action("provide_secret", "Provide it");
    let mut running = step("running", D::Later, "Waits for the steps before it.");
    running.deployment_id = None;
    running.environment_id = Some(deployed);
    let path = vec![
        step("product", D::Done, "The product is described (revision 2)."),
        build,
        image,
        environment,
        running,
    ];
    let stages = delivery_stages(&DeliveryFacts {
        product: Some(&gears(2)),
        revision: Some(2),
        check: None,
        ci: None,
        path: Some(&path),
    });
    assert_eq!(
        ids(&stages),
        ["product", "build", "images", "environment", "deploy"]
    );
    let numbers: Vec<u32> = stages.iter().map(|s| s.number).collect();
    assert_eq!(numbers, [5, 6, 7, 8, 9]);
    let env_stage = &stages[3];
    assert_eq!(env_stage.state, StageState::Blocked);
    assert!(env_stage.focus);
    assert_eq!(env_stage.object, Some(env.to_string()));
    assert_eq!(
        env_stage.action.as_ref().map(|a| a.kind.as_str()),
        Some("provide_secret")
    );
    assert_eq!(stages[4].state, StageState::Todo);
    assert_eq!(stages.iter().filter(|s| s.focus).count(), 1);
}

#[test]
fn without_the_delivery_path_the_stages_after_the_build_are_not_known() {
    let passed = BuildFacts::Last {
        status: "passed".into(),
        sha: "abc1234".into(),
    };
    let stages = delivery_stages(&DeliveryFacts {
        product: Some(&gears(1)),
        revision: Some(1),
        check: None,
        ci: Some(&passed),
        path: None,
    });
    let states: Vec<StageState> = stages.iter().map(|s| s.state).collect();
    assert_eq!(
        states,
        [
            StageState::Done,
            StageState::Done,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown
        ]
    );
    // Nothing known to do: no focus rather than a made-up one.
    assert!(stages.iter().all(|s| !s.focus));
}

fn status_facts() -> status::Facts {
    status::Facts {
        repositories: Some(1),
        synced: Some(1),
        kits: StatusFacts {
            part: StatusPart {
                specs: Some(SpecQueues {
                    bound: 10,
                    needs_review: 0,
                    not_scanned: 0,
                    history: 0,
                }),
                model: Some(ModelFacts {
                    documents: 10,
                    extracted: 10,
                    facts: 40,
                    running: false,
                }),
                findings: Some(FindingFacts { open: 2, high: 1 }),
                product: Some(gears(2)),
                build: Some(BuildFacts::Never),
                ..StatusPart::default()
            },
            ..StatusFacts::default()
        },
    }
}

#[test]
fn the_whole_path_is_the_status_then_the_delivery_with_one_focus() {
    let facts = status_facts();
    let steps = status::project_path_for(&facts, &Kits::All);
    let up = upstream(&steps);
    assert_eq!(ids(&up), ["sources", "documents", "model", "findings"]);
    // A high finding blocks.
    assert_eq!(up[3].state, StageState::Blocked);
    let down = delivery_stages(&DeliveryFacts {
        product: facts.kits.part.product.as_ref(),
        revision: None,
        check: None,
        ci: facts.kits.part.build.as_ref(),
        path: None,
    });
    let all = join(up, down, &Kits::All);
    assert_eq!(all.len(), 9);
    let focus: Vec<&str> = all.iter().filter(|s| s.focus).map(|s| s.id).collect();
    assert_eq!(focus, ["findings"]);
    // The product waits to be saved: to do, not current, as the focus is earlier.
    let product = all.iter().find(|s| s.id == "product").expect("product");
    assert_eq!(product.state, StageState::Todo);
}

#[test]
fn a_deployment_without_the_kit_that_draws_the_path_has_no_stages() {
    use crate::composition::{Composition, with};
    let facts = status_facts();
    let down = || {
        delivery_stages(&DeliveryFacts {
            product: facts.kits.part.product.as_ref(),
            revision: None,
            check: None,
            ci: facts.kits.part.build.as_ref(),
            path: None,
        })
    };
    // STUDIO_KITS_ENABLED=none: not even Sources, the shell's own stage.
    with(Composition::Only(Default::default()), || {
        let steps = status::project_path_for(&facts, &Kits::All);
        assert!(join(upstream(&steps), down(), &Kits::All).is_empty());
    });
    // Every kit but the one that draws the path: still none.
    let others = crate::composition::known_kits()
        .into_iter()
        .filter(|k| k != "project-git")
        .collect();
    with(Composition::Only(others), || {
        let steps = status::project_path_for(&facts, &Kits::All);
        assert!(join(upstream(&steps), down(), &Kits::All).is_empty());
    });
}

#[test]
fn a_kit_that_does_not_apply_leaves_its_stages_out_and_the_numbers_stay() {
    let mut facts = status_facts();
    facts.kits.part.findings = Some(FindingFacts { open: 0, high: 0 });
    let kits = Kits::Only(vec![PRODUCT_KIT.to_owned(), DELIVERY_KIT.to_owned()]);
    let steps = status::project_path_for(&facts, &kits);
    let up = upstream(&steps);
    let down = delivery_stages(&DeliveryFacts {
        product: facts.kits.part.product.as_ref(),
        revision: None,
        check: None,
        ci: facts.kits.part.build.as_ref(),
        path: None,
    });
    let all = join(up, down, &kits);
    assert_eq!(
        ids(&all),
        [
            "sources",
            "product",
            "build",
            "images",
            "environment",
            "deploy"
        ]
    );
    assert_eq!(all[1].number, 5);
    // Sources is done; the product, to be saved, is what to do now.
    assert_eq!(all[1].state, StageState::Current);
    assert!(all[1].focus);
}

#[test]
fn a_switched_off_kit_decides_none_of_its_stages_and_the_numbers_stay() {
    use crate::composition::{Composition, with};
    let facts = status_facts();
    let without = |kit: &str| {
        Composition::Only(
            crate::composition::known_kits()
                .into_iter()
                .filter(|k| k != kit)
                .collect(),
        )
    };
    let down = || {
        delivery_stages(&DeliveryFacts {
            product: facts.kits.part.product.as_ref(),
            ci: facts.kits.part.build.as_ref(),
            ..DeliveryFacts::default()
        })
    };
    with(without(DELIVERY_KIT), || {
        assert_eq!(ids(&down()), ["product"]);
    });
    with(without(PRODUCT_KIT), || {
        let steps = status::project_path_for(&facts, &Kits::All);
        let all = join(upstream(&steps), down(), &Kits::All);
        assert_eq!(
            ids(&all),
            [
                "sources",
                "documents",
                "model",
                "findings",
                "build",
                "images",
                "environment",
                "deploy"
            ]
        );
        assert_eq!(all[4].number, 6);
    });
}

#[test]
fn the_wire_carries_every_stage_as_it_is() {
    let mut s = Stage::new("deploy", StageState::Running, "Deploying to dev.");
    s.focus = true;
    s.object = Some("d-1".into());
    let v = serde_json::to_value(ProjectStageDto::from(&s)).expect("json");
    assert_eq!(v["id"], "deploy");
    assert_eq!(v["number"], 9);
    assert_eq!(v["title"], "Deploy");
    assert_eq!(v["state"], "running");
    assert_eq!(v["cause"], "Deploying to dev.");
    assert_eq!(v["tab"], "releases");
    assert_eq!(v["object"], "d-1");
    assert_eq!(v["kit"], DELIVERY_KIT);
    assert_eq!(v["focus"], true);
}

// ── A project with its own build (ADR-0054 §7) ──────────────────────────────
//
// The Overview's stages 5-9 are the delivery path's (path.rs) as Releases
// draws them: an own build built by a Job in its environment's cluster is
// counted there, with no CI run and no profile bound (TEST, 2026-12-02).

mod own_build {
    use super::*;
    use delivery_kit::path::{self, PathEnvironment, SignInState};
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

    /// The environment as `project_path` hands it over for an own build:
    /// bound by itself (`bound: own_build || ...`), no profile to bind.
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

    /// Stages 5-9 as `project_path` decides them, with no CI run at all.
    fn stages(f: &path::PathFacts) -> Vec<Stage> {
        let steps: Vec<DeliveryStep> = path::project_path(f).steps.iter().map(Into::into).collect();
        delivery_stages(&DeliveryFacts {
            product: Some(&gears(0)),
            revision: f.product_revision,
            check: None,
            ci: Some(&BuildFacts::Never),
            path: Some(&steps),
        })
    }

    fn stage<'s>(stages: &'s [Stage], id: &str) -> &'s Stage {
        stages.iter().find(|s| s.id == id).expect("the stage")
    }

    #[test]
    fn a_passed_cluster_build_is_built_and_imaged_and_a_ready_environment_is_done() {
        let all = stages(&facts(vec![cluster_build("b-7", "passed")], &[]));
        assert_eq!(stage(&all, "product").state, StageState::Done);
        let build = stage(&all, "build");
        assert_eq!(build.state, StageState::Done, "{}", build.cause);
        assert_eq!(build.object.as_deref(), Some("b-7"));
        assert_eq!(stage(&all, "images").state, StageState::Done);
        let env = stage(&all, "environment");
        assert_eq!(env.state, StageState::Done, "{}", env.cause);
        assert_eq!(env.object, Some(ENV.to_string()));
        // No profile to bind for an own build: nothing asks for one.
        assert!(env.action.as_ref().is_none_or(|a| a.kind != "bind_profile"));
        // What is left is the deploy, as Releases says.
        let deploy = stage(&all, "deploy");
        assert_eq!(deploy.state, StageState::Current);
        assert!(deploy.focus);
        assert_eq!(all.iter().filter(|s| s.focus).count(), 1);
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

        // Nothing built yet: to do now, not unknown.
        let none = stages(&facts(Vec::new(), &[]));
        assert_eq!(stage(&none, "build").state, StageState::Current);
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
        assert!(env.focus);
        assert_eq!(
            env.action.as_ref().map(|a| a.kind.as_str()),
            Some("provide_secret")
        );
    }
}

/// A build older than the branch's tip is `stale` on the one path, and the
/// focus: a new release starts there, with the tip's commit on its button.
#[test]
fn a_stale_build_is_the_focus_with_the_tips_commit() {
    let mut build = step("build", D::Stale, "3 new commits on main since build b1.");
    build.build_id = Some("b1".into());
    build.action = Some(StageAction {
        commit: Some("abc1234".into()),
        ..StageAction::new("build", "Build a new release (abc1234)")
    });
    let steps = vec![
        build,
        step("image", D::Stale, "Held."),
        step("environment", D::Done, "Ready."),
        step("running", D::Stale, "Runs."),
    ];
    let stages = delivery_stages(&DeliveryFacts {
        product: Some(&gears(0)),
        revision: Some(0),
        path: Some(&steps),
        ..DeliveryFacts::default()
    });
    let b = stages.iter().find(|s| s.id == "build").unwrap();
    assert_eq!(b.state, StageState::Stale);
    assert!(b.focus);
    assert_eq!(StageState::Stale.as_str(), "stale");
    let dto = ProjectStageDto::from(b);
    assert_eq!(dto.action.unwrap().commit.as_deref(), Some("abc1234"));
    let deploy = stages.iter().find(|s| s.id == "deploy").unwrap();
    assert_eq!(deploy.state, StageState::Stale);
}
