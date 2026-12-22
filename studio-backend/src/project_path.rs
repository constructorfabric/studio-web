//! A project's ONE path, from its sources to its running product: the stages
//! Overview, Product and Releases all draw, numbered and worded the same.
//!
//! Before this, three paths were drawn: Overview's (studio-organizations
//! `status.rs`: a repository, typed documents, the project domain model, its
//! findings, the product, a build), Product's (the portal: configure, save to
//! product.gdl, build, deploy) and Releases' (the delivering kit's path:
//! product, build, image, environment, running). They said different things
//! about the same project. Now there is one, and the core names no kit in
//! it (ADR-0079 §4):
//!
//! - **Its stages are the kits'.** Each stage but Sources, the shell's own
//!   and the first, is declared by the kit whose tab holds it, with its
//!   place on the path (`studio_kit_ports::project::PathStage`): Documents
//!   2, Domain model 3, Findings 4, Product 5, Build 6, Images 7,
//!   Environment 8, Deploy 9 while every kit runs. A stage's number is the
//!   same on every tab and with any kit off.
//! - **Stages 1-4 are the status path's steps re-said** ([`upstream`]): a
//!   step that says its stage (`status::Step::stage`) gives it its state and
//!   cause.
//! - **Stages 5-9 are decided by the kits** ([`delivery_stages`]): each kit's
//!   words (`StatusWords::delivery_stages`) over the product record, the
//!   newest CI run and the delivering kit's steps
//!   (`studio_kit_ports::path::DeliveryFacts`). The delivering kit asks for
//!   them for `GET /project-path` through the core's port, and hands them to
//!   studio-organizations for `GET /project-status` -- so the Releases tab
//!   and the Overview say the same thing about a build, in the same words.
//!
//! A stage is `done`, `current` (the one to do now), `blocked` (something is
//! missing before it can go on), `todo`, `running`, `failed`, `stale` (done,
//! but the code moved on since: Build, Images, Deploy), or `unknown`
//! (its read failed: never counted as not done). The FOCUS is the first stage
//! that is neither done nor unknown -- the one to look at; when it is merely
//! to do, it is `current`.

use crate::organizations::kit_parts;
use crate::organizations::status::{self, Kits, Step};

// What the delivering kit and the core both name of the path: a delivery
// step in the kit's words, an action, a stage on the wire, a stage as a kit
// decides it and what it decides it from. The ports' (moved there for the
// kits' crates, #1201).
pub use studio_kit_ports::path::{
    DeliveryFacts, KitStage, ProjectStageActionDto, ProjectStageDto, StageAction, StageState,
};
#[cfg(test)]
pub use studio_kit_ports::path::{DeliveryState, DeliveryStep};

/// Sources: the shell's own stage, the first of the path.
const SOURCES: &str = "sources";

/// The stages, in the order a project goes through them: Sources, then the
/// stages the kits linked into this build declare, by their places.
pub fn stage_ids() -> Vec<&'static str> {
    std::iter::once(SOURCES)
        .chain(kit_parts::stages().into_iter().map(|(_, id)| id))
        .collect()
}

/// One stage of the path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stage {
    /// One of [`stage_ids`].
    pub id: &'static str,
    /// Its place on the path, from 1.
    pub number: u32,
    pub title: &'static str,
    pub state: StageState,
    /// Why it is where it is, in one line.
    pub cause: String,
    /// The project tab that holds the evidence: `sources`, or the tab of the
    /// kit that declares the stage.
    pub tab: &'static str,
    /// The object on that tab the cause is about: a build id, a deploy or an
    /// environment id.
    pub object: Option<String>,
    /// What moves it on; none for a stage that is done.
    pub action: Option<StageAction>,
    /// The kit whose tab that is; `None` for Sources, the shell's own.
    pub kit: Option<&'static str>,
    /// The stage to look at now: the first neither done nor unknown.
    pub focus: bool,
}

/// A stage's title, tab and kit: Sources is the shell's own, every other
/// stage is declared by the kit whose tab holds it
/// (`organizations/kit_parts.rs`, ADR-0079).
fn shape(id: &str) -> (&'static str, &'static str, Option<&'static str>) {
    if id == SOURCES {
        return ("Sources", "sources", None);
    }
    match kit_parts::stage(id) {
        Some(s) => (s.title, s.tab, Some(s.kit)),
        None => ("", "", None),
    }
}

/// A stage's place on the path, from 1; 0 for an id that is not one.
pub fn number_of(id: &str) -> u32 {
    if id == SOURCES {
        return 1;
    }
    kit_parts::stage(id).map_or(0, |s| s.number)
}

impl Stage {
    pub fn new(id: &'static str, state: StageState, cause: impl Into<String>) -> Self {
        let number = number_of(id);
        let (title, tab, kit) = shape(id);
        Self {
            id,
            number,
            title,
            state,
            cause: cause.into(),
            tab,
            object: None,
            action: None,
            kit,
            focus: false,
        }
    }

    fn with_action(mut self, kind: &str, label: &str) -> Self {
        self.action = Some(StageAction::new(kind, label));
        self
    }
}

impl From<KitStage> for Stage {
    /// A stage as its kit decided it, with its place, title, tab and kit as
    /// the kit declares them.
    fn from(k: KitStage) -> Self {
        let mut stage = Stage::new(k.id, k.state, k.cause);
        stage.object = k.object;
        stage.action = k.action;
        stage
    }
}

// ── Stages 1-4: the project's status path ───────────────────────────────────

/// Stages 1-4 from the status path (`status::project_path_for`): every step
/// that says its stage, as decided there: a step done is done, unknown is
/// unknown, a step its kit draws failed fails, one drawn as a warning
/// blocks, the rest is to do. The kits that do not apply are already left
/// out.
pub fn upstream(steps: &[Step]) -> Vec<Stage> {
    steps
        .iter()
        .filter_map(|s| {
            let id = s.stage?;
            let state = match (s.state, status::flow_state(s)) {
                (status::StepState::Unknown, _) => StageState::Unknown,
                (status::StepState::Done, _) => StageState::Done,
                (_, "failed") => StageState::Failed,
                (_, "warn") => StageState::Blocked,
                _ => StageState::Todo,
            };
            let stage = Stage::new(id, state, s.status.clone());
            Some(if state == StageState::Done {
                stage
            } else {
                stage.with_action("open", s.action)
            })
        })
        .collect()
}

// ── Stages 5-9: from the product to running ─────────────────────────────────

// The engine's last verdict kept on the product record (`checks.<profile>`,
// product-tab-speed), and its reading: the project status port's
// (`studio_kit_ports::status`), moved there for the product kit's crate
// (#1201).
#[cfg(test)]
pub use studio_kit_ports::status::{CheckFacts, check_facts};

/// Stages 5-9 as the kits that run decide them from `f`, the focus among
/// them marked. A switched-off kit decides none: its stages are not on the
/// path.
pub fn delivery_stages(f: &DeliveryFacts) -> Vec<Stage> {
    let mut out: Vec<Stage> = kit_parts::speaking(&Kits::All)
        .into_iter()
        .flat_map(|(_, words)| words.delivery_stages(f))
        .map(Stage::from)
        .collect();
    out.sort_by_key(|s| s.number);
    focus(out)
}

// ── The whole path ──────────────────────────────────────────────────────────

/// Mark the focus: the first stage neither done nor unknown; `current` when
/// it is merely to do. Any other `current` goes back to `todo`.
pub fn focus(mut stages: Vec<Stage>) -> Vec<Stage> {
    for s in &mut stages {
        s.focus = false;
        if s.state == StageState::Current {
            s.state = StageState::Todo;
        }
    }
    if let Some(s) = stages
        .iter_mut()
        .find(|s| !matches!(s.state, StageState::Done | StageState::Unknown))
    {
        s.focus = true;
        if s.state == StageState::Todo {
            s.state = StageState::Current;
        }
    }
    stages
}

/// The whole path: stages 1-4 and 5-9 in order, a stage of a kit that does
/// not apply to the project left out, the focus marked across all of them.
/// None in a deployment without the kit that draws the path
/// (`organizations::port::path_on`): a minimal Studio has no path to rank.
pub fn join(upstream: Vec<Stage>, delivery: Vec<Stage>, kits: &Kits) -> Vec<Stage> {
    if !crate::organizations::port::path_on() {
        return Vec::new();
    }
    let mut all: Vec<Stage> = upstream
        .into_iter()
        .chain(delivery)
        .filter(|s| kits.has(s.kit))
        .collect();
    all.sort_by_key(|s| s.number);
    focus(all)
}

// ── On the wire ─────────────────────────────────────────────────────────────

impl From<&Stage> for ProjectStageDto {
    fn from(s: &Stage) -> Self {
        Self {
            id: s.id.to_owned(),
            number: s.number,
            title: s.title.to_owned(),
            state: s.state.as_str().to_owned(),
            cause: s.cause.clone(),
            tab: s.tab.to_owned(),
            object: s.object.clone(),
            action: s.action.as_ref().map(|a| ProjectStageActionDto {
                kind: a.kind.clone(),
                label: a.label.clone(),
                commit: a.commit.clone(),
            }),
            kit: s.kit.map(str::to_owned),
            focus: s.focus,
        }
    }
}

/// The stages as the wire carries them.
pub fn stages_dto(stages: &[Stage]) -> Vec<ProjectStageDto> {
    stages.iter().map(ProjectStageDto::from).collect()
}

/// A stage the wire carried back (the delivering kit's stages 5-9, through
/// `studio_kit_ports::path::ProjectDeliveryStages`): `None` for an id that is
/// not one of [`stage_ids`]. Its place, title, tab and kit are said here
/// again, as [`Stage::new`] says them.
pub fn stage_of(dto: &ProjectStageDto) -> Option<Stage> {
    let id = stage_ids().into_iter().find(|s| *s == dto.id)?;
    let state = match dto.state.as_str() {
        "done" => StageState::Done,
        "current" => StageState::Current,
        "blocked" => StageState::Blocked,
        "todo" => StageState::Todo,
        "running" => StageState::Running,
        "failed" => StageState::Failed,
        "stale" => StageState::Stale,
        _ => StageState::Unknown,
    };
    let mut stage = Stage::new(id, state, dto.cause.clone());
    stage.object = dto.object.clone();
    stage.action = dto.action.as_ref().map(|a| StageAction {
        kind: a.kind.clone(),
        label: a.label.clone(),
        commit: a.commit.clone(),
    });
    stage.focus = dto.focus;
    Some(stage)
}

#[cfg(test)]
#[path = "project_path_tests.rs"]
mod tests;
