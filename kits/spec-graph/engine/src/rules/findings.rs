//! A failure as people and tools are shown it.

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde::Serialize;
use sha1::{Digest, Sha1};

use super::{Outcome, Verdict};
use crate::text::regex;

static LINE_NUMBER: LazyLock<Regex> = LazyLock::new(|| regex(r":\d+(?:-\d+)?\b"));
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| regex(r"`[^`]*`"));
static DIGITS: LazyLock<Regex> = LazyLock::new(|| regex(r"\d+"));

/// Whether a finding may stop a merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Gate {
    Block,
    Advise,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub first_line: usize,
    pub last_line: usize,
    pub quote: Option<String>,
}

/// Lines as they should read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Replacement {
    pub path: String,
    #[serde(rename = "line_start")]
    pub first_line: usize,
    #[serde(rename = "line_end")]
    pub last_line: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The same for the same finding after its lines move.
    pub fingerprint: String,
    pub rule: String,
    pub gate: Gate,
    pub subject: String,
    pub message: String,
    pub locations: Vec<Location>,
    pub place: Option<String>,
    pub suggestion: Option<Replacement>,
    /// Findings of one cause in one place, which a list shows as one row.
    pub group: String,
    /// The model whose answer it rests on; such a finding is advice.
    pub model: Option<String>,
}

impl Finding {
    /// What it rests on: `deterministic`, or the model.
    #[must_use]
    pub fn source(&self) -> &str {
        self.model.as_deref().unwrap_or("deterministic")
    }

    /// The finding a failure makes.
    pub(super) fn of(v: Verdict) -> Option<Self> {
        if v.outcome != Outcome::Fail {
            return None;
        }
        let mut locations: Vec<Location> = Vec::new();
        for e in v.evidence {
            let Some((first_line, last_line)) = e.lines.filter(|_| !e.path.is_empty()) else {
                continue;
            };
            if !locations
                .iter()
                .any(|l| l.path == e.path && l.first_line == first_line)
            {
                locations.push(Location {
                    path: e.path,
                    first_line,
                    last_line,
                    quote: e.quote,
                });
            }
        }
        let (gate, message) = match v.advice {
            Some(why) => (Gate::Advise, format!("{} (advisory: {why})", v.reason)),
            None if v.model.is_some() => (Gate::Advise, v.reason),
            None => (Gate::Block, v.reason),
        };
        let mut finding = Self::new(v.rule, gate, &v.subject, message, locations, v.place);
        finding.suggestion = v.fix;
        finding.model = v.model;
        finding.group = v.group.unwrap_or(finding.group);
        Some(finding)
    }

    pub(crate) fn new(
        rule: &str,
        gate: Gate,
        subject: &str,
        message: String,
        locations: Vec<Location>,
        place: Option<String>,
    ) -> Self {
        let at = locations.first().map_or(subject, |l| l.path.as_str());
        Self {
            fingerprint: fingerprint(rule, subject),
            rule: rule.to_owned(),
            gate,
            subject: subject.to_owned(),
            group: group(rule, at, &message),
            message,
            locations,
            place,
            suggestion: None,
            model: None,
        }
    }
}

fn fingerprint(rule: &str, subject: &str) -> String {
    short_hash(&format!("{rule}|{}", LINE_NUMBER.replace_all(subject, "")))
}

/// A model's finding by the lines it is about: the model may name one thing
/// differently each time. Numbers are masked, so that a value changed to
/// another wrong one keeps its finding.
pub(crate) fn fingerprint_by_text(
    rule: &str,
    at: &[Location],
    line: impl Fn(&str, usize) -> String,
) -> String {
    let mut places: Vec<String> = at
        .iter()
        .map(|l| {
            let text = line(&l.path, l.first_line).to_lowercase();
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{}|{}", l.path, DIGITS.replace_all(&text, "#"))
        })
        .collect();
    places.sort_unstable();
    short_hash(&format!("{rule}|{}", places.join("||")))
}

fn short_hash(text: &str) -> String {
    let hash = Sha1::digest(text);
    hash.iter().take(8).fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// The rule, the document, and the message without what names one instance.
fn group(rule: &str, at: &str, message: &str) -> String {
    let document = at
        .split(|c: char| c == ':' || c.is_whitespace())
        .next()
        .unwrap_or(at);
    let cause = CODE_SPAN.replace_all(message, "");
    let cause = DIGITS.replace_all(&cause, "#");
    let cause = cause.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{rule}|{document}|{cause}")
}

/// The findings new in `head` and those gone since `base`, by fingerprint:
/// two at head against one at base make one new.
#[must_use]
pub fn delta<'f>(base: &'f [Finding], head: &'f [Finding]) -> (Vec<&'f Finding>, Vec<&'f Finding>) {
    fn beyond<'f>(these: &'f [Finding], those: &[Finding]) -> Vec<&'f Finding> {
        let mut left: HashMap<&str, usize> = HashMap::new();
        for f in those {
            *left.entry(&f.fingerprint).or_default() += 1;
        }
        these
            .iter()
            .filter(|f| match left.get_mut(f.fingerprint.as_str()) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    false
                }
                _ => true,
            })
            .collect()
    }
    (beyond(head, base), beyond(base, head))
}
