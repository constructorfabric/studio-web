//! A project's status for its project manager: one verdict, the signals
//! behind it, and the path from an empty tenant to a product that builds.
//!
//! Moved from the portal (`project-overview-model.ts` `projectSignals`,
//! `projectVerdict`, `nextStep`, `stripState`, `lastDeploy`, `stuckPulls`;
//! `project-path.ts` `projectPath`) so an agent reads the verdict a person
//! does. Pure: the route reads the facts, this assembles what they say.
//!
//! **The kits say it; the core assembles it** (ADR-0079 §4). Each step of the
//! path and each signal is worded by the kit whose tab it opens
//! (`studio_kit_ports::status::StatusWords`, registered with the kit's
//! `ProjectKitParts`, `kit_parts.rs`), from the facts every contributor read
//! (`StatusFacts`): the facts are read once per project, and the words read
//! nothing. What is the core's here is the shell's own (the repositories, a
//! refused connection) and the assembly: the steps in their stages' order,
//! the step to do now, the signals worst first, the sources that could not
//! be read, and the verdict. It names no kit.
//!
//! Every fact may be `None`: the read failed or the source is not part of
//! this deployment. A fact that is not known is never a reason — it leaves the
//! verdict to the ones that answered, and its path step says it does not know
//! rather than claiming the step is not done.
//!
//! THE VERDICT is the worst of the signals: `blocked` when one blocks (a
//! refused repository connection, or a kit's: a product that does not
//! resolve, a failed build or deploy, a high finding), `at_risk` when one is
//! a risk (failing specs, stuck pull requests, pull requests nobody was
//! asked to review), else `on_track`, with the path's next step as its reason
//! ("next: compose the product"), or "path complete". A deployment without
//! the kit that draws the path (`kit_parts::path_on`) has no path: no steps,
//! no stages, and the reason is "nothing needs attention".
//!
//! Signals of level `info` (comment threads waiting, a quiet project) are
//! listed and do not move the verdict.
//!
//! A KIT THAT DOES NOT APPLY to the project ([`Kits`]), or is switched off,
//! is not asked: its steps, signals and unread sources are left out, and the
//! verdict is computed from the rest. The repository connection is the
//! shell's own and always stays.

use crate::plural::plural;

use super::kit_parts;

// The facts a kit says about a project (the Specs queues, the project domain
// model, its findings, the product record, the last build, the pull
// requests, the deployments) and the words it says of them: the project
// status port's (`studio_kit_ports::status`).
pub use studio_kit_ports::status::{
    BuildFacts, Deploy, Health, Level, PathStep, Pull, StatusFacts, StatusPart, StatusSignal,
    Unread,
};
#[cfg(test)]
pub use studio_kit_ports::status::{FindingFacts, ModelFacts, ProductFacts, SpecQueues};

/// The kits that apply to a project: `All` where they cannot be told (an
/// assembly without studio-kits, or its answer could not be read), so
/// nothing is hidden for a failed read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kits {
    All,
    Only(Vec<String>),
}

impl Kits {
    /// Whether something owned by `kit` shows; the shell's own (`None`)
    /// always does.
    pub fn has(&self, kit: Option<&str>) -> bool {
        match (self, kit) {
            (_, None) => true,
            // A kit this deployment does not run shows nowhere (ADR-0079 §5).
            (_, Some(k)) if !crate::composition::kit_on(k) => false,
            (Kits::All, _) => true,
            (Kits::Only(kits), Some(k)) => kits.iter().any(|x| x == k),
        }
    }
}

/// What a project's status is read from: the shell's own (its repositories)
/// and what every kit's words read. `None` on any field: that read failed.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// The project's repositories, from its configuration.
    pub repositories: Option<u32>,
    /// How many of them a sync has read.
    pub synced: Option<u32>,
    /// The kits' facts, the project's row and its line of the organization's
    /// health.
    pub kits: StatusFacts,
}

// ── The path ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Done,
    Current,
    Todo,
    Unknown,
}

impl StepState {
    pub fn as_str(self) -> &'static str {
        match self {
            StepState::Done => "done",
            StepState::Current => "current",
            StepState::Todo => "todo",
            StepState::Unknown => "unknown",
        }
    }
}

/// One step of the path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// `repos`, the shell's own, or a kit's step (`types`, `product`).
    pub id: &'static str,
    pub title: &'static str,
    pub state: StepState,
    /// One line from the data, e.g. "74 of 75 documents typed."
    pub status: String,
    /// The project tab where the step is done.
    pub tab: &'static str,
    pub action: &'static str,
    /// The kit whose tab that is; `None` for the shell's own (Sources).
    pub kit: Option<&'static str>,
    /// How the path strip draws it where its state does not say it.
    pub flow: Option<&'static str>,
    /// The stage of the delivery path this step says (Sources, Documents,
    /// Domain model, Findings); `None` where the stage is decided apart.
    pub stage: Option<&'static str>,
}

/// What the shell's own step counts, and its source when it cannot be read.
const REPOSITORIES: &str = "repositories";

/// The shell's own step: a repository attached, and how many a sync read.
fn repos(f: &Facts) -> PathStep {
    let d = |done, status: String| PathStep {
        id: "repos",
        stage: "sources",
        says_stage: true,
        title: "Connect a repository",
        done,
        status,
        tab: "sources",
        action: "Open Sources",
        flow: None,
    };
    let Some(n) = f.repositories else {
        return d(None, "Could not read the project's sources.".into());
    };
    if n == 0 {
        return d(
            Some(false),
            "No repository yet. Attach one so Studio can read its documents.".into(),
        );
    }
    let synced = match f.synced {
        None => String::new(),
        Some(s) if s == n => {
            if s == 1 {
                ", synced".into()
            } else {
                ", all synced".into()
            }
        }
        Some(s) => format!(", {s} synced"),
    };
    d(
        Some(true),
        format!(
            "{} attached{synced}.",
            plural(n, "repository", REPOSITORIES)
        ),
    )
}

/// Where a stage stands on the path, for ordering the steps; a stage no kit
/// declares goes last.
fn place(stage: &str) -> u32 {
    match crate::project_path::number_of(stage) {
        0 => u32::MAX,
        n => n,
    }
}

/// The steps in order. The current one is the first that is known and not
/// done; an unknown step is skipped rather than made current, because a
/// failed read is not where the project stands. Every kit is installed:
/// the server asks [`project_path_for`]; the tests read the whole path.
#[cfg(test)]
pub fn project_path(f: &Facts) -> Vec<Step> {
    project_path_for(f, &Kits::All)
}

/// [`project_path`] of a project with `kits`: the shell's step and the steps
/// of every kit that applies, in their stages' order; a step whose kit does
/// not apply is not on its path, and is never current. A deployment without
/// the kit that draws the path ([`kit_parts::path_on`]) has none: no step.
pub fn project_path_for(f: &Facts, kits: &Kits) -> Vec<Step> {
    if !kit_parts::path_on() {
        return Vec::new();
    }
    let mut said: Vec<(Option<&'static str>, PathStep)> = vec![(None, repos(f))];
    for (kit, words) in kit_parts::speaking(kits) {
        said.extend(words.steps(&f.kits).into_iter().map(|s| (Some(kit), s)));
    }
    said.sort_by_key(|(_, s)| place(s.stage));
    let current = said.iter().position(|(_, s)| s.done == Some(false));
    said.into_iter()
        .enumerate()
        .map(|(i, (kit, s))| Step {
            id: s.id,
            title: s.title,
            state: match s.done {
                None => StepState::Unknown,
                Some(true) => StepState::Done,
                Some(false) if Some(i) == current => StepState::Current,
                Some(false) => StepState::Todo,
            },
            status: s.status,
            tab: kit_parts::opens(s.id).unwrap_or(s.tab),
            action: s.action,
            kit,
            flow: s.flow,
            stage: s.says_stage.then_some(s.stage),
        })
        .collect()
}

/// The step to do next: the current one; `None` when the path is done.
pub fn next_step(steps: &[Step]) -> Option<&Step> {
    steps.iter().find(|s| s.state == StepState::Current)
}

/// A step as the path strip draws it: as its kit says (a failed build or
/// product is `failed`, open high findings `warn`), else an unknown step
/// `later`, else its state.
pub fn flow_state(step: &Step) -> &'static str {
    match step.flow {
        Some(flow) => flow,
        None if step.state == StepState::Unknown => "later",
        None => step.state.as_str(),
    }
}

// ── Signals ─────────────────────────────────────────────────────────────────

/// One reason, with where to act on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub key: &'static str,
    pub level: Level,
    /// The reason in a few words.
    pub phrase: String,
    pub detail: Option<String>,
    pub action_label: &'static str,
    /// A project tab, `pulls` (the pull requests list) or `ide`.
    pub action_target: &'static str,
    /// The kit the signal is read for and whose tab it opens; `None` for the
    /// shell's own (the repository connection).
    pub kit: Option<&'static str>,
}

/// The shell's own signal: the repository connection is refused.
fn refused(f: &Facts) -> Option<StatusSignal> {
    f.kits
        .health
        .as_ref()
        .is_some_and(|h| h.refused)
        .then(|| StatusSignal {
            key: "refused",
            level: Level::Blocked,
            order: 0,
            phrase: "repository connection refused".into(),
            detail: Some("nothing syncs until the connection is fixed".into()),
            action_label: "Open Sources",
            action_target: "sources",
        })
}

/// Everything that waits on the project manager or the team, worst first:
/// the shell's own and every kit's that applies, by level, then by where
/// each kit places its signal. Every kit is installed: the server asks
/// [`project_signals_for`].
#[cfg(test)]
pub fn project_signals(f: &Facts) -> Vec<Signal> {
    project_signals_for(f, &Kits::All)
}

/// [`project_signals`] of a project with `kits`: a kit that does not apply is
/// not asked, so the verdict is the remaining signals'.
pub fn project_signals_for(f: &Facts, kits: &Kits) -> Vec<Signal> {
    let mut said: Vec<(Option<&'static str>, StatusSignal)> =
        refused(f).into_iter().map(|s| (None, s)).collect();
    for (kit, words) in kit_parts::speaking(kits) {
        said.extend(words.signals(&f.kits).into_iter().map(|s| (Some(kit), s)));
    }
    said.sort_by_key(|(_, s)| (s.level, s.order));
    said.into_iter()
        .map(|(kit, s)| Signal {
            key: s.key,
            level: s.level,
            phrase: s.phrase,
            detail: s.detail,
            action_label: s.action_label,
            action_target: kit_parts::opens(s.key).unwrap_or(s.action_target),
            kit,
        })
        .collect()
}

/// Where the organization's health stands among the sources a status could
/// not read: after the kits' facts, before the delivering kit's stages.
const HEALTH_UNREAD: u16 = 80;

/// The sources of a project's status that could not be read: the shell's
/// own (its repositories, the organization's health) and those of every kit
/// that applies, in the order they stand. A kit that does not apply is not
/// read, and not named here.
pub fn unread_for(f: &Facts, kits: &Kits) -> Vec<String> {
    let mut said: Vec<Unread> = Vec::new();
    if f.repositories.is_none() {
        said.push(Unread {
            order: 0,
            name: REPOSITORIES,
        });
    }
    if f.kits.health.is_none() {
        said.push(Unread {
            order: HEALTH_UNREAD,
            name: "organization health",
        });
    }
    for (_, words) in kit_parts::speaking(kits) {
        said.extend(words.unread(&f.kits));
    }
    said.sort_by_key(|u| u.order);
    said.into_iter().map(|u| u.name.to_owned()).collect()
}

// ── Verdict ─────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// `blocked`, `at_risk` or `on_track`.
    pub state: &'static str,
    pub label: &'static str,
    /// The main reason, in one short phrase.
    pub reason: String,
    /// How many more blocking or at-risk reasons there are.
    pub more: u32,
}

/// The worst of the signals; on track, the next step of the path. `steps`
/// is `None` when the path could not be read at all. A deployment without
/// the kit that draws the path ([`kit_parts::path_on`]) has no path to speak
/// of: on track, nothing needs attention.
pub fn project_verdict(signals: &[Signal], steps: Option<&[Step]>) -> Verdict {
    let count = |l: Level| signals.iter().filter(|s| s.level == l).count();
    let (blocked, risk) = (count(Level::Blocked), count(Level::Risk));
    let first = |l: Level| {
        signals
            .iter()
            .find(|s| s.level == l)
            .map(|s| s.phrase.clone())
            .unwrap_or_default()
    };
    let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    if blocked > 0 {
        return Verdict {
            state: "blocked",
            label: "Blocked",
            reason: first(Level::Blocked),
            more: n(blocked + risk - 1),
        };
    }
    if risk > 0 {
        return Verdict {
            state: "at_risk",
            label: "At risk",
            reason: first(Level::Risk),
            more: n(risk - 1),
        };
    }
    let steps = steps.filter(|_| kit_parts::path_on());
    let reason = match steps.and_then(next_step) {
        Some(next) => {
            let mut title = next.title.chars();
            let head: String = title
                .next()
                .map(|c| c.to_lowercase().collect())
                .unwrap_or_default();
            format!("next: {head}{}", title.as_str())
        }
        None if steps
            .is_some_and(|s| !s.is_empty() && s.iter().all(|x| x.state == StepState::Done)) =>
        {
            "path complete".into()
        }
        None if !kit_parts::path_on() => "nothing needs attention".into(),
        None => "no step blocks the path".into(),
    };
    Verdict {
        state: "on_track",
        label: "On track",
        reason,
        more: 0,
    }
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod status_tests;
