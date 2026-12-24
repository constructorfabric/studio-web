//! Does the design realize a requirement it answers only in words?
//!
//! The rules leave these to a model: a requirement the design names without
//! an element, or may answer in its drivers. An answer needs a quote of the
//! design and, for a yes, elements the model was shown.

use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

use super::design::{Design, SECTION, distinct};
use super::{Answer, JobError, Model, Question, Texts, ask, each, unmarked};
use crate::graph::{number, text};
use crate::ontology::ontology;
use crate::project::{ProjectError, Repository};
use crate::rules::{Check, Ground, Judgment, REALIZATION, Scope};
use crate::storage::{Storage, StorageError};
use crate::text::{first_chars, folder};

const SYSTEM: &str = include_str!("prompts/realization.txt");
/// Characters of the design shown.
const DESIGN: usize = 12_000;
/// Sections of the design found by the requirement's words, of the hits read.
const FOUND: usize = 3;
const HITS: u32 = 100;
/// Documents whose sections are searched, and the shortest section worth showing.
const SEARCHED: [&str; 2] = ["DESIGN", "ADR"];
const SHORTEST: usize = 80;

#[derive(Debug, Default)]
pub struct Realized {
    pub judgments: Vec<Judgment>,
    /// Requirements asked about.
    pub asked: Vec<String>,
}

impl Realized {
    /// Those without an answer that could be checked.
    #[must_use]
    pub fn unanswered(&self) -> Vec<&str> {
        let answered: HashSet<&str> = self
            .judgments
            .iter()
            .map(|j| j.requirement.as_str())
            .collect();
        let asked = self.asked.iter().map(String::as_str);
        asked.filter(|r| !answered.contains(r)).collect()
    }
}

struct Candidate {
    requirement: String,
    /// The design, and the lines in it, that the answer is about.
    path: String,
    lines: Vec<String>,
    design: String,
    /// The elements that may realize it, by id.
    elements: BTreeMap<String, String>,
    question: Question,
}

/// Asks about each requirement the rules left to a model. `check`: of the same
/// commit, without earlier answers.
///
/// # Errors
/// The job was stopped, a file cannot be read, or the storage's.
pub async fn realization<M: Model, S: Storage>(
    m: &M,
    storage: &S,
    repository: &dyn Repository,
    scope: &Scope,
    check: &Check,
) -> Result<Realized, JobError> {
    let texts = Texts::of(repository);
    let names = scope.places().into_iter().map(|p| p.name).collect();
    let g = Ground::new(&check.graph, &check.profile, repository, names)?;
    let asks = check
        .verdicts
        .iter()
        .filter(|v| v.rule == "coverage.requirement-realized" && v.for_judge);
    let mut candidates = Vec::new();
    for v in asks {
        candidates.extend(candidate(storage, &texts, &g, &v.subject).await?);
    }
    let asked = candidates.iter().map(|c| c.requirement.clone()).collect();
    let judged = each(m, "judging", candidates, |c| async move {
        let answer = ask(m, &c.question, |a| checked(&c, a)).await?;
        Ok::<_, JobError>(answer.map(|a| judgment(c, a)))
    })
    .await?;
    Ok(Realized {
        judgments: judged.into_iter().flatten().collect(),
        asked,
    })
}

async fn candidate<S: Storage>(
    storage: &S,
    texts: &Texts<'_>,
    g: &Ground<'_>,
    requirement: &str,
) -> Result<Option<Candidate>, JobError> {
    let Some(p) = g.payload(requirement) else {
        return Ok(None);
    };
    let (gear, path) = (text(p, "gear"), text(p, "path"));
    // a gear's documents are its own; elsewhere those beside the requirement's are
    let by_gear = path.starts_with(&format!("gears/{gear}/"));
    let beside = folder(path);
    let (mut shown, mut sources) = in_design(texts, g, requirement)?;
    if shown.is_empty() {
        for (path, line, section) in drivers(g, beside) {
            shown.push(section);
            sources.push((path, vec![line]));
        }
    }
    let within = if by_gear {
        format!("sec:gears/{gear}/docs/")
    } else if beside.is_empty() {
        "sec:".to_owned()
    } else {
        format!("sec:{beside}/")
    };
    let query = format!(
        "{}. {}",
        text(p, "title"),
        first_chars(text(p, "text"), 600)
    );
    shown.extend(near(storage, g, &query, &within, &shown).await?);
    let elements: BTreeMap<String, String> = g
        .nodes("design_element")
        .filter(|(_, n)| {
            let p = &n.payload;
            let at = text(p, "path");
            text(p, "gear") == gear
                && (by_gear || beside.is_empty() || at.starts_with(&format!("{beside}/")))
        })
        .map(|(key, n)| {
            let says = [
                text(&n.payload, "title"),
                first_chars(text(&n.payload, "text"), 160),
            ];
            let says: Vec<&str> = says.into_iter().filter(|s| !s.is_empty()).collect();
            (key.to_owned(), says.join(": "))
        })
        .collect();
    let design = first_chars(&distinct(shown).join("\n"), DESIGN).to_owned();
    // with nothing to read, or nothing that could realize it, a model cannot say yes
    let Some((path, _)) = sources.first().cloned() else {
        return Ok(None);
    };
    if design.is_empty() || elements.is_empty() {
        return Ok(None);
    }
    let lines: BTreeMap<usize, ()> = sources
        .iter()
        .filter(|(p, _)| *p == path)
        .flat_map(|(_, lines)| lines.iter().map(|n| (*n, ())))
        .collect();
    let listed: String = elements
        .iter()
        .map(|(id, says)| format!("\n- {id}: {says}"))
        .collect();
    let prompt = format!(
        "REQUIREMENT\n{requirement} — {}\n{}\n\nDESIGN EXCERPT\n{design}\n\nDESIGN ELEMENTS OF THE \
         GEAR{listed}",
        text(p, "title"),
        text(p, "text").trim()
    );
    Ok(Some(Candidate {
        requirement: requirement.to_owned(),
        path,
        lines: lines.into_keys().map(|n| n.to_string()).collect(),
        design: unmarked(&design),
        elements,
        question: Question {
            system: SYSTEM.to_owned(),
            prompt,
            max_tokens: 900,
        },
    }))
}

/// A document, and lines in it.
type Source = (String, Vec<usize>);

/// Where the designs name a requirement: what they say there, and the lines.
fn in_design(
    texts: &Texts<'_>,
    g: &Ground<'_>,
    requirement: &str,
) -> Result<(Vec<String>, Vec<Source>), ProjectError> {
    let (mut shown, mut sources) = (Vec::new(), Vec::new());
    for (path, lines) in named_in_designs(g, requirement) {
        shown.extend(Design::read(&texts.read(&path)?).around(&lines));
        sources.push((path, lines));
    }
    Ok((shown, sources))
}

/// The designs that name a requirement, with the lines.
pub(super) fn named_in_designs(g: &Ground<'_>, requirement: &str) -> Vec<Source> {
    let named = g.into(requirement, "references").iter();
    let named = named.filter(|e| g.field(&e.src, "doc_kind") == "DESIGN");
    named
        .map(|e| {
            let lines = e.payload.get("lines").and_then(|l| l.as_array());
            let numbers = lines.into_iter().flatten().filter_map(|n| n.as_u64());
            let numbers = numbers.filter_map(|n| usize::try_from(n).ok());
            (text(&e.payload, "path").to_owned(), numbers.collect())
        })
        .collect()
}

/// The sections on drivers of the designs in a folder, where a design answers
/// requirements in words.
fn drivers(g: &Ground<'_>, beside: &str) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    for (key, p) in g.documents() {
        let path = text(p, "path");
        if text(p, "doc_kind") != "DESIGN" || folder(path) != beside {
            continue;
        }
        for e in g.out(key, "has_section") {
            let (title, says) = (g.field(&e.dst, "title"), g.field(&e.dst, "text"));
            if g.is_drivers(title) && !says.is_empty() {
                let line = g.payload(&e.dst).and_then(|p| number(p, "line"));
                let shown = format!("## {title}\n{}", first_chars(says, SECTION));
                out.push((path.to_owned(), line.unwrap_or(1), shown));
            }
        }
    }
    out.sort();
    out
}

/// The sections closest to a requirement's words, but for those shown already.
async fn near<S: Storage>(
    storage: &S,
    g: &Ground<'_>,
    query: &str,
    within: &str,
    shown: &[String],
) -> Result<Vec<String>, StorageError> {
    let title = |s: &String| {
        let first = s.lines().next().filter(|l| l.starts_with('#'));
        first.map(|l| l.trim_start_matches('#').trim().to_lowercase())
    };
    let mut seen: HashSet<String> = shown.iter().filter_map(title).collect();
    let types = [ontology().node("section").to_owned()];
    let mut out = Vec::new();
    for hit in storage.search(query, &types, HITS).await? {
        let Some(p) = g.payload(&hit.key).filter(|_| hit.key.starts_with(within)) else {
            continue;
        };
        let (title, says) = (text(p, "title"), text(p, "text"));
        let worth = SEARCHED.contains(&text(p, "doc_kind")) && says.chars().count() >= SHORTEST;
        if worth && seen.insert(title.to_lowercase()) {
            out.push(format!("## {title}\n{}", first_chars(says, SECTION)));
            if out.len() == FOUND {
                break;
            }
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
struct Says {
    realized: String,
    #[serde(default)]
    design_elements: Vec<String>,
    #[serde(default)]
    quote: String,
}

fn checked(c: &Candidate, a: Says) -> Result<Says, String> {
    let quote = unmarked(&a.quote);
    if !["yes", "no"].contains(&a.realized.as_str()) {
        return Err(format!(
            "`realized` is \"{}\"; decide yes or no",
            a.realized
        ));
    }
    if quote.chars().count() < 20 || !c.design.contains(&quote) {
        return Err("`quote` is not at least 20 characters copied from the design".to_owned());
    }
    if let Some(e) = a
        .design_elements
        .iter()
        .find(|e| !c.elements.contains_key(*e))
    {
        return Err(format!("`{e}` is not in the list of design elements"));
    }
    match (a.realized.as_str(), a.design_elements.is_empty()) {
        ("yes", true) => Err("a yes needs its design elements".to_owned()),
        ("no", false) => Err("a no has no design elements".to_owned()),
        _ => Ok(a),
    }
}

fn judgment(c: Candidate, a: Answer<Says>) -> Judgment {
    Judgment {
        requirement: c.requirement,
        realized: a.says.realized == "yes",
        elements: a.says.design_elements,
        quote: Some(a.says.quote),
        model: a.model,
        path: c.path,
        lines: c.lines,
    }
}

/// The question's version, as what is kept names it.
pub(super) const VERSION: &str = REALIZATION;
