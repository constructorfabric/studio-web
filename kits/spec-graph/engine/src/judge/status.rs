//! Is what the design answers a requirement with built? The design says so in
//! notes; an answer other than yes must quote one.

use serde::Deserialize;

use super::design::{Design, STATUS_NOTE, distinct};
use super::realization::named_in_designs;
use super::{JobError, Model, Question, Texts, ask, each, unmarked};
use crate::graph::{flag, text};
use crate::project::Repository;
use crate::rules::{Check, Ground, Scope};
use crate::text::{captures, first_chars};

pub(super) const VERSION: &str = "status-judge/1";
const SYSTEM: &str = include_str!("prompts/status.txt");
const SHOWN: usize = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Built {
    Yes,
    Partial,
    No,
}

impl Built {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::Partial => "partial",
            Self::No => "no",
        }
    }
}

/// What the design says of one requirement's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildStatus {
    pub requirement: String,
    pub built: Built,
    /// The requirement is ticked done.
    pub done: bool,
    pub quote: String,
    pub model: String,
    pub path: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Statuses {
    pub found: Vec<BuildStatus>,
    pub asked: Vec<String>,
}

struct Candidate {
    requirement: String,
    done: bool,
    path: String,
    lines: Vec<String>,
    shown: String,
    question: Question,
}

/// Asks about each requirement whose design has notes on what is built.
///
/// # Errors
/// The job was stopped, or a file cannot be read.
pub async fn status<M: Model>(
    m: &M,
    repository: &dyn Repository,
    scope: &Scope,
    check: &Check,
) -> Result<Statuses, JobError> {
    let texts = Texts::of(repository);
    let names = scope.places().into_iter().map(|p| p.name).collect();
    let g = Ground::new(&check.graph, &check.profile, repository, names)?;
    let mut candidates = Vec::new();
    for (key, n) in g.nodes("requirement") {
        if ["fr", "nfr"].contains(&text(&n.payload, "kind")) {
            candidates.extend(candidate(&texts, &g, key)?);
        }
    }
    let asked = candidates.iter().map(|c| c.requirement.clone()).collect();
    let found = each(m, "judging", candidates, |c| async move {
        let answer = ask(m, &c.question, |a| checked(&c, a)).await?;
        Ok::<_, JobError>(answer.map(|a| BuildStatus {
            requirement: c.requirement,
            built: a.says.0,
            done: c.done,
            quote: a.says.1,
            model: a.model,
            path: c.path,
            lines: c.lines,
        }))
    })
    .await?;
    Ok(Statuses {
        found: found.into_iter().flatten().collect(),
        asked,
    })
}

fn candidate(
    texts: &Texts<'_>,
    g: &Ground<'_>,
    requirement: &str,
) -> Result<Option<Candidate>, JobError> {
    let Some(p) = g.payload(requirement) else {
        return Ok(None);
    };
    let gear = text(p, "gear");
    let leaf = gear.rsplit('/').next().unwrap_or(gear);
    let short = requirement.strip_prefix(&format!("cpt-cf-{leaf}-"));
    let ids = [requirement, short.unwrap_or(requirement)];
    let sources = named_in_designs(g, requirement);
    let (mut says, mut notes) = (Vec::new(), Vec::new());
    for (path, lines) in &sources {
        let text = texts.read(path)?;
        let design = Design::read(&text);
        says.extend(design.rows(lines));
        notes.extend(design.status_notes(lines, &ids));
    }
    let Some((path, _)) = sources.first().filter(|_| !notes.is_empty()) else {
        return Ok(None);
    };
    let shown = format!(
        "DESIGN RESPONSE\n{}\n\nSTATUS NOTES\n{}",
        distinct(says).join("\n"),
        distinct(notes).join("\n")
    );
    let shown = first_chars(&shown, SHOWN);
    let prompt = format!(
        "REQUIREMENT\n{requirement} — {}\n{}\n\n{shown}",
        text(p, "title"),
        first_chars(text(p, "text"), 1500).trim()
    );
    let own = sources.iter().filter(|(p, _)| p == path);
    Ok(Some(Candidate {
        requirement: requirement.to_owned(),
        done: flag(p, "done"),
        path: path.clone(),
        lines: own.flat_map(|(_, l)| l).map(ToString::to_string).collect(),
        shown: unmarked(shown),
        question: Question {
            system: SYSTEM.to_owned(),
            prompt,
            max_tokens: 900,
        },
    }))
}

#[derive(Deserialize)]
struct Says {
    built: String,
    #[serde(default)]
    quote: String,
}

fn checked(c: &Candidate, a: Says) -> Result<(Built, String), String> {
    let built = match a.built.as_str() {
        "yes" => Built::Yes,
        "partial" => Built::Partial,
        "no" => Built::No,
        other => return Err(format!("`built` is \"{other}\"")),
    };
    let quote = unmarked(&a.quote);
    if quote.chars().count() < 15 || !c.shown.contains(&quote) {
        return Err("`quote` is not at least 15 characters copied from the design".to_owned());
    }
    if built != Built::Yes && captures(&STATUS_NOTE, &a.quote).is_none() {
        return Err("`quote` must be the note that says what is not built".to_owned());
    }
    Ok((built, a.quote))
}
