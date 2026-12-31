//! Decision records whose own status no longer says what is true of them.
//!
//! - `decision.status-superseded`: another record says it replaces this one,
//!   and this one's status does not say so;
//! - `decision.status-proposed-built`: the record is still `proposed`, and its
//!   own text says the decision is built.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{Evidence, Ground, Outcome, Verdict, base_name, says};
use crate::graph::text;
use crate::project::ProjectError;
use crate::project::records::{Grammar, Supersession};
use crate::text::{captures, group, is_fence, lines, regex};

static OPEN: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^\s*(proposed|draft)\b"));
static FRONT: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^\s*status\s*:"));
/// `**Status:** Superseded by ADR-0011`, `- **Status**: draft`.
static SAID: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^[>\-*_\s]*status[*_\s]*:[*_\s]*(?P<value>\S.*)$"));

pub(super) fn verdicts(g: &Ground<'_>) -> Result<Vec<Verdict>, ProjectError> {
    let grammar = Grammar::new(&g.profile.records)?;
    let records: BTreeMap<&str, _> = g
        .documents()
        .map(|(_, p)| (text(p, "path"), p))
        .filter(|(path, _)| grammar.number(path).is_some())
        .filter_map(|(path, p)| Some((path, (p, g.text(path)?))))
        .collect();
    let texts: Vec<(&str, &str)> = records.iter().map(|(path, (_, t))| (*path, &**t)).collect();
    let mut replaced: BTreeMap<String, Supersession> = BTreeMap::new();
    for s in grammar.read(&texts) {
        if s.scope == "whole" && s.new.is_some() && s.how != "front-matter" {
            replaced.entry(s.old.clone()).or_insert(s);
        }
    }
    let mut out = Vec::new();
    for (path, (p, source)) in &records {
        let lines: Vec<&str> = lines(source).collect();
        let (status, stated) = own_status(path, text(p, "status").trim(), &lines);
        let place = text(p, "gear");
        if let Some((s, new)) = replaced
            .get(*path)
            .and_then(|s| Some((s, s.new.as_deref()?)))
        {
            let evidence = vec![
                Evidence::at(&s.path, s.line, Some(&s.quote)),
                stated.clone(),
            ];
            let (by, this) = (base_name(new), base_name(path));
            let (outcome, reason) = if says(&g.words.out_of_force, &status) {
                (
                    Outcome::Pass,
                    format!("replaced by {by} and marked `{status}`"),
                )
            } else if status.is_empty() {
                (
                    Outcome::Fail,
                    format!("{by} states it replaces {this}, which states no status"),
                )
            } else {
                let why =
                    format!("{by} states it replaces {this}, whose status still says `{status}`");
                (Outcome::Fail, why)
            };
            out.push(Verdict::new(
                "decision.status-superseded",
                *path,
                outcome,
                reason,
                evidence,
                place,
            ));
        }
        if captures(&OPEN, &status).is_some() {
            let first = |r: &Regex| {
                let at = lines.iter().position(|l| captures(r, l).is_some())?;
                Some(Evidence::at(path, at + 1, Some(lines[at].trim())))
            };
            let mut evidence = vec![stated];
            let (outcome, reason) = match (first(&grammar.built), first(&grammar.stays_open)) {
                (None, _) => (
                    Outcome::Pass,
                    "open, and its text marks nothing built".to_owned(),
                ),
                (Some(_), Some(stays)) => {
                    evidence.push(stays);
                    (
                        Outcome::Pass,
                        "built, and the record says it stays open on purpose".to_owned(),
                    )
                }
                (Some(built), None) => {
                    evidence.push(built);
                    let why = "its own text marks the decision, or a phase of it, built; its status still says";
                    (Outcome::Fail, format!("{why} `{status}`"))
                }
            };
            out.push(Verdict::new(
                "decision.status-proposed-built",
                *path,
                outcome,
                reason,
                evidence,
                place,
            ));
        }
    }
    Ok(out)
}

/// The record's status and where it stands: its front matter's, else the first
/// status line before the first section.
fn own_status(path: &str, front: &str, lines: &[&str]) -> (String, Evidence) {
    if !front.is_empty() {
        let at = lines
            .iter()
            .take(40)
            .position(|l| captures(&FRONT, l).is_some())
            .unwrap_or(1);
        let quote = lines.get(at).map_or("", |l| l.trim());
        return (front.to_owned(), Evidence::at(path, at + 1, Some(quote)));
    }
    let mut fenced = false;
    for (i, line) in lines.iter().enumerate() {
        if is_fence(line) {
            fenced = !fenced;
        }
        if fenced {
            continue;
        }
        if line.starts_with("## ") {
            break;
        }
        if let Some(m) = captures(&SAID, line) {
            let value = group(&m, "value")
                .unwrap_or("")
                .trim_matches([' ', '*', '_', '`']);
            return (
                value.to_owned(),
                Evidence::at(path, i + 1, Some(line.trim())),
            );
        }
    }
    (
        String::new(),
        Evidence::at(path, 1, Some("(the record states no status)")),
    )
}
