//! The delivery kit's parts of a project's status and path (the project
//! status port, ADR-0079 §4). Stages 5-9 as Releases says them, and the
//! project's deployments, are read into the status by the core's
//! studio-organizations through this kit's ports on the ClientHub
//! (`studio_kit_ports::path::{ProjectDeliveryStages, ProjectDeployments}`,
//! registered in `init`). How they are worded is this kit's
//! ([`DeliveryWords`]): the step of building and deploying, a failed build or
//! deploy as a reason the project is blocked, and the stages from the build
//! to running. The core assembles them and names no kit.

use studio_kit_ports::path::{DeliveryFacts, DeliveryState, DeliveryStep, KitStage, StageState};
use studio_kit_ports::project::{PathStage, ProjectKitParts};
use studio_kit_ports::status::{
    BuildFacts, Deploy, Level, PathStep, StatusFacts, StatusSignal, StatusWords, Unread,
};

// The parts of a project's status and path the delivery kit owns.
inventory::submit! {
    ProjectKitParts {
        kit: "delivery",
        steps: &["build"],
        signals: &["build", "deploy"],
        stages: &[
            PathStage {
                id: "build",
                number: 6,
                title: "Build",
                tab: "releases",
            },
            PathStage {
                id: "images",
                number: 7,
                title: "Images",
                tab: "releases",
            },
            PathStage {
                id: "environment",
                number: 8,
                title: "Environment",
                tab: "releases",
            },
            PathStage {
                id: "deploy",
                number: 9,
                title: "Deploy",
                tab: "releases",
            },
        ],
        opens: &[],
        words: Some(&DeliveryWords),
    }
}

/// The delivery kit's words.
pub struct DeliveryWords;

impl StatusWords for DeliveryWords {
    fn steps(&self, f: &StatusFacts) -> Vec<PathStep> {
        vec![build_step(f.part.build.as_ref())]
    }

    fn signals(&self, f: &StatusFacts) -> Vec<StatusSignal> {
        let mut out = Vec::new();
        if let Some(BuildFacts::Last { status, sha }) = f.part.build.as_ref()
            && status == "failed"
        {
            out.push(StatusSignal {
                key: "build",
                level: Level::Blocked,
                order: 30,
                phrase: "last build failed".into(),
                detail: (!sha.is_empty()).then(|| format!("at {sha}")),
                action_label: "Open Releases",
                action_target: "releases",
            });
        }
        if let Some(d) = f.part.deployments.as_deref().and_then(last_deploy)
            && d.state == "failed"
        {
            let detail = d
                .reason
                .clone()
                .filter(|r| !r.is_empty())
                .or_else(|| d.outcome.clone().filter(|o| !o.is_empty()));
            out.push(StatusSignal {
                key: "deploy",
                level: Level::Blocked,
                order: 40,
                phrase: format!("last deploy to {} failed", d.environment_name),
                detail,
                action_label: "Open Releases",
                action_target: "releases",
            });
        }
        out
    }

    fn unread(&self, f: &StatusFacts) -> Vec<Unread> {
        let mut out = Vec::new();
        for (missing, order, name) in [
            (f.part.build.is_none(), 50, "builds"),
            (f.part.deployments.is_none(), 70, "deployments"),
            (f.part.delivery.is_none(), 90, "releases"),
        ] {
            if missing {
                out.push(Unread { order, name });
            }
        }
        out
    }

    fn delivery_stages(&self, f: &DeliveryFacts<'_>) -> Vec<KitStage> {
        let step = |id: &str| f.path.and_then(|p| p.iter().find(|s| s.id == id));
        let mut out = vec![build_stage(step("build"), f.ci)];
        for (from, id) in [
            ("image", "images"),
            ("environment", "environment"),
            ("running", "deploy"),
        ] {
            out.push(match step(from) {
                Some(s) => from_delivery(id, s),
                None => KitStage::new(id, StageState::Unknown, "Could not read the releases."),
            });
        }
        out
    }
}

/// The step of building and deploying, from the newest CI run on the main
/// branch: done once it passed, drawn failed on the strip when it failed.
fn build_step(build: Option<&BuildFacts>) -> PathStep {
    let flow = matches!(build, Some(BuildFacts::Last { status, .. }) if status == "failed")
        .then_some("failed");
    let d = |done, status: String| PathStep {
        id: "build",
        stage: "build",
        says_stage: false,
        title: "Build and deploy",
        done,
        status,
        tab: "releases",
        action: "Open Releases",
        flow,
    };
    match build {
        None => d(None, "Could not read the CI runs.".into()),
        Some(BuildFacts::Never) => d(Some(false), "No CI run seen yet.".into()),
        Some(BuildFacts::Last { status, sha }) => {
            let at = if sha.is_empty() {
                String::new()
            } else {
                format!(" at {sha}")
            };
            d(
                Some(status == "passed"),
                format!("Last build {status}{at}."),
            )
        }
    }
}

/// The newest deploy that ran (succeeded or failed), installs only.
pub fn last_deploy(deployments: &[Deploy]) -> Option<&Deploy> {
    deployments
        .iter()
        .filter(|d| {
            d.action.as_deref().unwrap_or("install") == "install"
                && !d.preview
                && (d.state == "succeeded" || d.state == "failed")
        })
        .fold(None, |a: Option<&Deploy>, d| match a {
            Some(a) if d.at <= a.at => Some(a),
            _ => Some(d),
        })
}

/// A delivery step (`path.rs`) as the stage `id`.
fn from_delivery(id: &'static str, s: &DeliveryStep) -> KitStage {
    let state = match s.state {
        DeliveryState::Done => StageState::Done,
        DeliveryState::Active => StageState::Running,
        DeliveryState::Failed => StageState::Failed,
        DeliveryState::Blocked => StageState::Blocked,
        DeliveryState::Next | DeliveryState::Later => StageState::Todo,
        DeliveryState::Stale => StageState::Stale,
    };
    let mut stage = KitStage::new(id, state, s.reason.clone());
    stage.object = s
        .deployment_id
        .map(|d| d.to_string())
        .or_else(|| s.build_id.clone())
        .or_else(|| s.environment_id.map(|e| e.to_string()));
    stage.action = s.action.clone();
    stage
}

/// Stage 6: Studio's newest build record when there is one (or what runs
/// was built elsewhere), else the newest finished CI run on the main branch,
/// else what the delivery path says.
pub fn build_stage(step: Option<&DeliveryStep>, ci: Option<&BuildFacts>) -> KitStage {
    if let Some(s) = step
        && (s.build_id.is_some() || s.state == DeliveryState::Done)
    {
        return from_delivery("build", s);
    }
    if let Some(BuildFacts::Last { status, sha }) = ci {
        let at = if sha.is_empty() {
            String::new()
        } else {
            format!(" at {sha}")
        };
        let said = format!("The last CI build on the main branch {status}{at}.");
        return match status.as_str() {
            "passed" => KitStage::new("build", StageState::Done, said),
            "failed" => KitStage::new("build", StageState::Failed, said)
                .with_action("open", "Open Releases"),
            _ => KitStage::new("build", StageState::Todo, said).with_action("build", "Build"),
        };
    }
    match (step, ci) {
        (Some(s), _) => from_delivery("build", s),
        (None, Some(BuildFacts::Never)) => {
            KitStage::new("build", StageState::Todo, "Nothing is built yet.")
                .with_action("build", "Build")
        }
        _ => KitStage::new("build", StageState::Unknown, "Could not read the builds."),
    }
}

#[cfg(test)]
#[path = "status_part_tests.rs"]
mod tests;
