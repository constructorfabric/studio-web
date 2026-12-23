//! A project's status as the product says it: the core's assembly
//! (`organizations::status`) over the words of the kits this binary links.
//!
//! Ported from the portal's project-path.test.ts and
//! project-overview-model.test.ts at 00828880: the same facts give the same
//! steps, signals and verdict. Since the kits word their own parts
//! (ADR-0079 §4), these run the core's assembly over the words of the kits
//! linked into this build: the same facts still give the same answer. They
//! name no kit: each is found by a part it declares. Here rather than in the
//! core's tests, which link no kit.

use cf_studio_backend::assembly_tests::composition;
use cf_studio_backend::assembly_tests::status::{self, *};
use studio_kit_ports::rollups::{RowPart, RowSignals, SpecSummary};
use studio_kit_ports::status::{FindingFacts, ModelFacts, ProductFacts, SpecQueues};

/// The linked kit that declares step or signal `part` among the parts it
/// owns (`kit_parts.rs`), whichever kit that is.
fn kit_declaring(part: &str) -> &'static str {
    inventory::iter::<studio_kit_ports::project::ProjectKitParts>
        .into_iter()
        .find(|p| p.steps.contains(&part) || p.signals.contains(&part))
        .map(|p| p.kit)
        .unwrap_or_else(|| panic!("no linked kit declares {part}"))
}

/// The kit that reads the pull requests: it declares `stuck`.
fn git_kit() -> &'static str {
    kit_declaring("stuck")
}

/// The kit whose documents are typed: it declares `types`.
fn specs_kit() -> &'static str {
    kit_declaring("types")
}

/// The kit of the project's domain model: it declares `model`.
fn domain_model_kit() -> &'static str {
    kit_declaring("model")
}

/// The kit of the product: it declares `product`.
fn product_kit() -> &'static str {
    kit_declaring("product")
}

/// The kit of the builds: it declares `build`.
fn build_kit() -> &'static str {
    kit_declaring("build")
}

/// The one signal [`specs_kit`] declares, as its parts name it.
fn specs_signal() -> &'static str {
    let kit = specs_kit();
    let parts = inventory::iter::<studio_kit_ports::project::ProjectKitParts>
        .into_iter()
        .find(|p| p.kit == kit && p.steps.contains(&"types"))
        .expect("the kit's parts");
    assert_eq!(parts.signals.len(), 1, "{:?}", parts.signals);
    parts.signals[0]
}

/// The kit whose screen draws a project's path.
fn path_kit() -> &'static str {
    inventory::iter::<studio_kit_ports::project::ProjectPathOwner>
        .into_iter()
        .next()
        .map(|o| o.kit)
        .expect("no linked kit draws a project's path")
}

/// A project's path facts as these tests set them: the shell's own and the
/// kits'.
#[derive(Clone, Debug, Default)]
struct PathFacts {
    repositories: Option<u32>,
    synced: Option<u32>,
    specs: Option<SpecQueues>,
    model: Option<ModelFacts>,
    findings: Option<FindingFacts>,
    product: Option<ProductFacts>,
    build: Option<BuildFacts>,
}

impl PathFacts {
    fn facts(&self) -> status::Facts {
        status::Facts {
            repositories: self.repositories,
            synced: self.synced,
            kits: StatusFacts {
                part: StatusPart {
                    specs: self.specs,
                    model: self.model,
                    findings: self.findings,
                    product: self.product,
                    build: self.build.clone(),
                    ..StatusPart::default()
                },
                ..StatusFacts::default()
            },
        }
    }
}

/// What a project's signals are read from, as these tests set them: its
/// path (`None`: not readable), its row's specs and comment threads, its
/// pull requests and deployments, its line of the organization's health.
#[derive(Clone, Debug, Default)]
struct Facts {
    path: Option<PathFacts>,
    specs: Option<u32>,
    specs_failing: Option<u32>,
    open_comments: Option<u32>,
    pulls: Option<Vec<Pull>>,
    deployments: Option<Vec<Deploy>>,
    health: Option<Health>,
    waiting_on_me: Option<u32>,
}

impl Facts {
    fn facts(&self) -> status::Facts {
        let mut f = self.path.as_ref().map(PathFacts::facts).unwrap_or_default();
        f.kits.part.pulls = self.pulls.clone();
        f.kits.part.deployments = self.deployments.clone();
        f.kits.row = Some(RowPart {
            specs: self.specs_failing.map(|failing| SpecSummary {
                specs: self.specs.unwrap_or_default(),
                failing,
                ..SpecSummary::default()
            }),
            signals: self.open_comments.map(|n| RowSignals {
                open_findings: 0,
                open_comments: Some(n),
                pulls: None,
                last_event: None,
            }),
            ..RowPart::default()
        });
        f.kits.health = self.health.clone();
        f.kits.waiting_on_me = self.waiting_on_me;
        f
    }
}

/// The whole path, every kit installed.
fn project_path(f: &PathFacts) -> Vec<Step> {
    status::project_path_for(&f.facts(), &Kits::All)
}

fn project_path_for(f: &PathFacts, kits: &Kits) -> Vec<Step> {
    status::project_path_for(&f.facts(), kits)
}

/// Every signal, every kit installed.
fn project_signals(f: &Facts) -> Vec<Signal> {
    status::project_signals_for(&f.facts(), &Kits::All)
}

fn project_signals_for(f: &Facts, kits: &Kits) -> Vec<Signal> {
    status::project_signals_for(&f.facts(), kits)
}

fn empty() -> PathFacts {
    PathFacts {
        repositories: Some(0),
        synced: None,
        specs: Some(SpecQueues::default()),
        model: Some(ModelFacts::default()),
        findings: Some(FindingFacts::default()),
        product: Some(ProductFacts::default()),
        build: Some(BuildFacts::Never),
    }
}

fn finished() -> PathFacts {
    PathFacts {
        repositories: Some(2),
        synced: None,
        specs: Some(SpecQueues {
            bound: 75,
            needs_review: 0,
            not_scanned: 0,
            history: 0,
        }),
        model: Some(ModelFacts {
            documents: 75,
            extracted: 75,
            facts: 512,
            running: false,
        }),
        findings: Some(FindingFacts { open: 3, high: 0 }),
        product: Some(ProductFacts {
            gears: 5,
            resolves: Some(true),
            errors: 0,
            written: true,
        }),
        build: Some(BuildFacts::Last {
            status: "passed".into(),
            sha: "abc1234".into(),
        }),
    }
}

fn states(f: &PathFacts) -> Vec<&'static str> {
    project_path(f).iter().map(|s| s.state.as_str()).collect()
}

#[test]
fn a_new_project_starts_at_connecting_a_repository() {
    let steps = project_path(&empty());
    let ids: Vec<&str> = steps.iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        ["repos", "types", "model", "findings", "product", "build"]
    );
    assert_eq!(
        states(&empty()),
        ["current", "todo", "todo", "done", "todo", "todo"]
    );
    assert_eq!(
        steps[0].status,
        "No repository yet. Attach one so Studio can read its documents."
    );
}

#[test]
fn every_step_is_done_on_a_project_whose_build_passed() {
    assert_eq!(states(&finished()), ["done"; 6]);
    let status: Vec<String> = project_path(&finished())
        .into_iter()
        .map(|s| s.status)
        .collect();
    assert_eq!(
        status,
        [
            "2 repositories attached.",
            "75 of 75 documents typed.",
            "75 of 75 documents read, 512 facts.",
            "3 open findings, none high.",
            "5 gears, resolves, saved to the repository.",
            "Last build passed at abc1234.",
        ]
    );
}

#[test]
fn the_steps_word_what_is_left() {
    let mut f = finished();
    f.specs = Some(SpecQueues {
        bound: 74,
        needs_review: 1,
        not_scanned: 0,
        history: 0,
    });
    let s = &project_path(&f)[1];
    assert_eq!(
        (s.state, s.status.as_str(), s.kit),
        (
            StepState::Current,
            "74 of 75 documents typed (1 need review).",
            Some(specs_kit())
        )
    );

    // History (an OpenSpec archive) is told apart and is not a document to type.
    let mut f = finished();
    f.specs = Some(SpecQueues {
        bound: 75,
        needs_review: 0,
        not_scanned: 0,
        history: 140,
    });
    let s = &project_path(&f)[1];
    assert_eq!(
        (s.state, s.status.as_str()),
        (
            StepState::Done,
            "75 of 75 documents typed. 140 kept as history."
        )
    );

    // Only history: nothing current to type, and the history is still named.
    let mut f = finished();
    f.specs = Some(SpecQueues {
        bound: 0,
        needs_review: 0,
        not_scanned: 0,
        history: 3,
    });
    let s = &project_path(&f)[1];
    assert_eq!(
        s.status.as_str(),
        "No current documents yet, only 3 kept as history. Sync a repository or write one."
    );
    assert_ne!(s.state, StepState::Done);

    let mut f = finished();
    f.findings = Some(FindingFacts { open: 2, high: 1 });
    let s = &project_path(&f)[3];
    assert_eq!(
        (s.state, s.status.as_str()),
        (StepState::Current, "2 open findings, 1 high.")
    );

    let mut f = finished();
    f.model = Some(ModelFacts {
        documents: 10,
        extracted: 4,
        facts: 20,
        running: true,
    });
    assert_eq!(
        project_path(&f)[2].status,
        "Building: 4 of 10 documents read."
    );

    let mut f = finished();
    f.product = Some(ProductFacts {
        gears: 3,
        resolves: Some(false),
        errors: 2,
        written: false,
    });
    assert_eq!(
        project_path(&f)[4].status,
        "3 gears as configured, does not resolve (2 errors)."
    );
    f.product = Some(ProductFacts {
        gears: 1,
        resolves: None,
        errors: 0,
        written: false,
    });
    let s = &project_path(&f)[4];
    assert_eq!(
        (s.state, s.status.as_str()),
        (StepState::Current, "1 gear picked, not previewed yet.")
    );

    let mut f = finished();
    f.build = Some(BuildFacts::Last {
        status: "failed".into(),
        sha: "def5678".into(),
    });
    let s = &project_path(&f)[5];
    assert_eq!(
        (s.state, s.status.as_str()),
        (StepState::Current, "Last build failed at def5678.")
    );
}

#[test]
fn a_failed_read_is_unknown_and_never_current() {
    let mut f = empty();
    f.repositories = None;
    f.specs = None;
    assert_eq!(
        states(&f),
        ["unknown", "unknown", "current", "done", "todo", "todo"]
    );
    assert_eq!(
        project_path(&f)[0].status,
        "Could not read the project's sources."
    );
}

#[test]
fn the_repositories_step_says_how_many_a_sync_read() {
    let status = |synced| {
        let mut f = finished();
        f.synced = synced;
        project_path(&f)[0].status.clone()
    };
    assert_eq!(status(Some(2)), "2 repositories attached, all synced.");
    assert_eq!(status(Some(1)), "2 repositories attached, 1 synced.");
    assert_eq!(status(None), "2 repositories attached.");
}

// ── the verdict ─────────────────────────────────────────────────────────────

fn path() -> PathFacts {
    PathFacts {
        repositories: Some(1),
        synced: Some(1),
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
        findings: Some(FindingFacts { open: 0, high: 0 }),
        product: Some(ProductFacts {
            gears: 4,
            resolves: Some(true),
            errors: 0,
            written: true,
        }),
        build: Some(BuildFacts::Last {
            status: "passed".into(),
            sha: "abc1234".into(),
        }),
    }
}

fn facts() -> Facts {
    Facts {
        path: Some(path()),
        specs: Some(20),
        specs_failing: Some(0),
        open_comments: None,
        pulls: Some(Vec::new()),
        deployments: Some(Vec::new()),
        health: None,
        waiting_on_me: None,
    }
}

fn verdict_of(f: &Facts) -> Verdict {
    let steps = f.path.as_ref().map(project_path);
    project_verdict(&project_signals(f), steps.as_deref())
}

fn dep(state: &str, at: &str, env: &str) -> Deploy {
    Deploy {
        state: state.into(),
        at: at.into(),
        environment_name: env.into(),
        ..Deploy::default()
    }
}

fn pr(days: u32) -> Pull {
    Pull {
        waiting: "review".into(),
        days_since_update: Some(days),
        ..Pull::default()
    }
}

#[test]
fn on_track_with_the_path_complete_when_nothing_is_wrong() {
    let v = verdict_of(&facts());
    assert_eq!(
        (v.state, v.label, v.reason.as_str(), v.more),
        ("on_track", "On track", "path complete", 0)
    );
}

#[test]
fn on_track_names_the_next_step() {
    let mut f = facts();
    f.path.as_mut().unwrap().product = Some(ProductFacts::default());
    let v = verdict_of(&f);
    assert_eq!(
        (v.state, v.reason.as_str()),
        ("on_track", "next: compose the product")
    );
}

#[test]
fn blocked_by_a_failed_build_deploy_product_or_high_finding() {
    let mut f = facts();
    f.path.as_mut().unwrap().build = Some(BuildFacts::Last {
        status: "failed".into(),
        sha: "x".into(),
    });
    let v = verdict_of(&f);
    assert_eq!(
        (v.state, v.reason.as_str()),
        ("blocked", "last build failed")
    );

    let mut f = facts();
    f.deployments = Some(vec![
        dep("succeeded", "2026-11-01T10:00:00Z", "dev"),
        dep("failed", "2026-11-02T00:00:00Z", "test"),
    ]);
    assert_eq!(verdict_of(&f).reason, "last deploy to test failed");

    let mut f = facts();
    f.path.as_mut().unwrap().product = Some(ProductFacts {
        gears: 3,
        resolves: Some(false),
        errors: 2,
        written: false,
    });
    assert_eq!(verdict_of(&f).reason, "product does not resolve");

    let mut f = facts();
    f.path.as_mut().unwrap().findings = Some(FindingFacts { open: 3, high: 2 });
    assert_eq!(verdict_of(&f).reason, "2 high findings open");
}

#[test]
fn a_refused_connection_blocks_first_and_the_others_are_counted() {
    let mut f = facts();
    f.health = Some(Health {
        refused: true,
        ..Health::default()
    });
    f.specs_failing = Some(4);
    f.path.as_mut().unwrap().build = Some(BuildFacts::Last {
        status: "failed".into(),
        sha: String::new(),
    });
    let v = verdict_of(&f);
    assert_eq!(
        (v.state, v.reason.as_str(), v.more),
        ("blocked", "repository connection refused", 2)
    );
}

#[test]
fn at_risk_for_failing_specs_or_stuck_pulls_not_a_fresh_one() {
    let mut f = facts();
    f.specs_failing = Some(1);
    let v = verdict_of(&f);
    assert_eq!(
        (v.state, v.reason.as_str()),
        ("at_risk", "1 spec fails its checks")
    );

    let mut f = facts();
    f.pulls = Some(vec![pr(2)]);
    assert_eq!(verdict_of(&f).state, "on_track");

    let mut f = facts();
    let mut stuck = pr(9);
    stuck.waiting_on = vec!["Ann".into()];
    f.pulls = Some(vec![stuck]);
    let signals = project_signals(&f);
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0].key, "stuck");
    assert_eq!(signals[0].level, Level::Risk);
    assert_eq!(signals[0].phrase, "1 pull request stuck over 7 days");
    assert_eq!(signals[0].detail.as_deref(), Some("waiting on Ann"));

    let mut f = facts();
    let mut draft = pr(30);
    draft.draft = true;
    draft.waiting = "draft".into();
    f.pulls = Some(vec![draft]);
    assert_eq!(verdict_of(&f).state, "on_track");
}

#[test]
fn unread_sources_and_info_signals_do_not_move_it() {
    let mut f = facts();
    f.specs_failing = None;
    f.pulls = None;
    f.deployments = None;
    assert_eq!(verdict_of(&f).state, "on_track");
    let mut f = facts();
    f.waiting_on_me = Some(3);
    assert_eq!(verdict_of(&f).state, "on_track");
    let s = &project_signals(&f)[0];
    assert_eq!(
        (s.level, s.phrase.as_str()),
        (Level::Info, "3 comment threads wait on you")
    );
}

#[test]
fn an_unreadable_path_says_no_step_blocks_it() {
    let mut f = facts();
    f.path = None;
    assert_eq!(verdict_of(&f).reason, "no step blocks the path");
    f.specs_failing = Some(2);
    assert_eq!(verdict_of(&f).state, "at_risk");
}

#[test]
fn the_strip_marks_failures_warnings_and_unknowns() {
    let mut f = path();
    f.build = Some(BuildFacts::Last {
        status: "failed".into(),
        sha: String::new(),
    });
    f.findings = Some(FindingFacts { open: 1, high: 1 });
    f.model = None;
    let steps = project_path(&f);
    let by: std::collections::BTreeMap<&str, &str> =
        steps.iter().map(|s| (s.id, flow_state(s))).collect();
    assert_eq!(by["build"], "failed");
    assert_eq!(by["findings"], "warn");
    assert_eq!(by["model"], "later");
    assert_eq!(by["repos"], "done");
    let mut done = path();
    done.build = Some(BuildFacts::Never);
    assert_eq!(next_step(&project_path(&done)).map(|s| s.id), Some("build"));
    assert!(next_step(&project_path(&path())).is_none());
}

// ── the kits (ADR-0070 §7) ──────────────────────────────────────────────────

fn only(kits: &[&str]) -> Kits {
    Kits::Only(kits.iter().map(|k| (*k).to_string()).collect())
}

/// A project with every kind of signal at once.
fn troubled() -> Facts {
    let mut f = facts();
    f.health = Some(Health {
        refused: true,
        quiet_days: Some(20),
        ..Health::default()
    });
    f.specs_failing = Some(2);
    f.open_comments = Some(3);
    f.path.as_mut().unwrap().findings = Some(FindingFacts { open: 1, high: 1 });
    f.path.as_mut().unwrap().build = Some(BuildFacts::Last {
        status: "failed".into(),
        sha: String::new(),
    });
    let mut nobody = pr(1);
    nobody.waiting = "nobody".into();
    f.pulls = Some(vec![pr(9), nobody]);
    f
}

#[test]
fn every_signal_and_step_names_the_kit_whose_tab_it_opens() {
    let kit_of: Vec<(&str, Option<&str>)> = project_signals(&troubled())
        .iter()
        .map(|s| (s.key, s.kit))
        .collect();
    assert_eq!(
        kit_of,
        [
            ("refused", None),
            ("build", Some(build_kit())),
            ("findings", Some(domain_model_kit())),
            (specs_signal(), Some(specs_kit())),
            ("stuck", Some(git_kit())),
            ("nobody", Some(git_kit())),
            ("threads", Some(git_kit())),
            ("quiet", Some(git_kit())),
        ]
    );
    let steps: Vec<(&str, Option<&str>)> = project_path(&path())
        .iter()
        .map(|s| (s.id, s.kit))
        .collect();
    assert_eq!(
        steps,
        [
            ("repos", None),
            ("types", Some(specs_kit())),
            ("model", Some(domain_model_kit())),
            ("findings", Some(domain_model_kit())),
            ("product", Some(product_kit())),
            ("build", Some(build_kit())),
        ]
    );
}

#[test]
fn a_signal_of_a_kit_not_installed_is_left_out_and_the_verdict_is_the_rest_s() {
    let f = troubled();
    // Every kit: as before.
    assert_eq!(
        project_signals_for(&f, &Kits::All),
        project_signals(&f),
        "kits that cannot be told hide nothing"
    );
    // Without the kit that reads the pull requests they say nothing; at risk
    // only for the specs once the blocking ones' kits are gone too.
    let no_git = project_signals_for(
        &f,
        &only(&[specs_kit(), domain_model_kit(), product_kit(), build_kit()]),
    );
    assert!(no_git.iter().all(|s| s.kit != Some(git_kit())));
    let mut calm = f.clone();
    calm.health.as_mut().unwrap().refused = false;
    let kits = only(&[specs_kit()]);
    let signals = project_signals_for(&calm, &kits);
    let keys: Vec<&str> = signals.iter().map(|s| s.key).collect();
    assert_eq!(keys, [specs_signal()]);
    let steps = project_path_for(&calm.path.clone().unwrap(), &kits);
    let v = project_verdict(&signals, Some(&steps));
    assert_eq!(
        (v.state, v.reason.as_str(), v.more),
        ("at_risk", "2 specs fail their checks", 0)
    );
    // An organization without any kit: only the shell's own signal, and the
    // path is the repository alone.
    let none = only(&[]);
    let signals = project_signals_for(&f, &none);
    assert_eq!(
        signals.iter().map(|s| s.key).collect::<Vec<_>>(),
        ["refused"]
    );
    let steps = project_path_for(&f.path.clone().unwrap(), &none);
    assert_eq!(steps.iter().map(|s| s.id).collect::<Vec<_>>(), ["repos"]);
    let mut fine = f.clone();
    fine.health = None;
    let signals = project_signals_for(&fine, &none);
    assert!(signals.is_empty());
    let v = project_verdict(&signals, Some(&steps));
    assert_eq!((v.state, v.reason.as_str()), ("on_track", "path complete"));
}

/// The kits this binary knows, but for `off`, switched on.
fn deployment_without(off: &[&str]) -> composition::Composition {
    composition::Composition::Only(
        composition::known_kits()
            .into_iter()
            .filter(|k| !off.contains(&k.as_str()))
            .collect(),
    )
}

#[test]
fn a_minimal_studio_has_no_path_and_its_verdict_never_speaks_of_one() {
    use composition::{Composition, with};
    // STUDIO_KITS_ENABLED=none: no kit runs, so nothing draws a path.
    with(Composition::Only(Default::default()), || {
        let mut f = facts();
        let steps = project_path_for(f.path.as_ref().unwrap(), &Kits::All);
        assert!(
            steps.is_empty(),
            "no step without the kit that draws the path"
        );
        let signals = project_signals_for(&f, &Kits::All);
        assert!(signals.is_empty());
        let v = project_verdict(&signals, Some(&steps));
        assert_eq!(
            (v.state, v.reason.as_str()),
            ("on_track", "nothing needs attention")
        );
        assert_eq!(
            project_verdict(&signals, None).reason,
            "nothing needs attention"
        );
        // The signals still decide: a refused connection is the shell's own.
        f.health = Some(Health {
            refused: true,
            ..Health::default()
        });
        let signals = project_signals_for(&f, &Kits::All);
        let v = project_verdict(&signals, Some(&steps));
        assert_eq!(v.state, "blocked");
        assert!(!v.reason.contains("path"), "{}", v.reason);
    });
    // Only the kit that draws the path off: still no path, whatever runs.
    with(deployment_without(&[path_kit()]), || {
        let f = finished();
        assert!(project_path_for(&f, &Kits::All).is_empty());
    });
    // The kit that draws it on: the path is there, the verdict as before.
    with(deployment_without(&[specs_kit()]), || {
        let f = finished();
        let steps = project_path_for(&f, &Kits::All);
        assert!(steps.iter().any(|s| s.id == "repos"));
        assert_eq!(project_verdict(&[], Some(&steps)).reason, "path complete");
    });
}

#[test]
fn a_step_of_a_kit_not_installed_is_never_current() {
    // Specs is where a new project stands; without the kit, the next step
    // is the product.
    let mut f = path();
    f.specs = Some(SpecQueues::default());
    f.product = Some(ProductFacts::default());
    assert_eq!(next_step(&project_path(&f)).map(|s| s.id), Some("types"));
    let kits = only(&[domain_model_kit(), product_kit(), build_kit()]);
    let steps = project_path_for(&f, &kits);
    assert!(steps.iter().all(|s| s.id != "types"));
    assert_eq!(next_step(&steps).map(|s| s.id), Some("product"));
}

// ── the sources that could not be read ──────────────────────────────────────

#[test]
fn the_unread_sources_stand_in_their_order_and_name_no_kit_off() {
    let f = Facts::default().facts();
    // Every source, in the order the wire has always listed them.
    assert_eq!(
        unread_for(&f, &Kits::All).join(", "),
        "repositories, specs, project domain model, findings, product, builds, \
         pull requests, deployments, organization health, releases"
    );
    // A kit that does not apply is not read, and not named.
    assert_eq!(
        unread_for(&f, &only(&[git_kit()])).join(", "),
        "repositories, pull requests, organization health"
    );
    // Switched off in this deployment: the same.
    composition::with(deployment_without(&[build_kit(), product_kit()]), || {
        assert_eq!(
            unread_for(&f, &Kits::All).join(", "),
            "repositories, specs, project domain model, findings, pull requests, \
             organization health"
        );
    });
}

#[test]
fn a_switched_off_kit_says_no_step_and_no_signal() {
    let f = troubled();
    composition::with(deployment_without(&[build_kit(), specs_kit()]), || {
        let keys: Vec<&str> = project_signals(&f).iter().map(|s| s.key).collect();
        assert_eq!(
            keys,
            ["refused", "findings", "stuck", "nobody", "threads", "quiet"]
        );
        let steps: Vec<&str> = project_path(f.path.as_ref().unwrap())
            .iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(steps, ["repos", "model", "findings", "product"]);
    });
}
