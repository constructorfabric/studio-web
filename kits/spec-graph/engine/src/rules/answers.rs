//! Findings as Studio shows and stores them, and as review threads.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde::Serialize;

use super::{Finding, Gate, Location, Registry, Replacement};
use crate::text::{captures, first_chars, regex};

const DETECTOR: &str = "spec_graph";
/// What a finding rests on; no rule here asks a model.
const SOURCE: &str = "deterministic";
static HUNK: LazyLock<Regex> = LazyLock::new(|| regex(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@"));

/// A document's findings: one `spec_finding` node (`docs/spec-findings.md`).
#[derive(Debug, Clone, Serialize)]
pub struct DocumentFindings {
    /// `None` for findings about the documents as a whole.
    pub path: Option<String>,
    pub detector: &'static str,
    pub findings: Vec<SpecFinding>,
}

/// One entry of a `spec_finding` node.
#[derive(Debug, Clone, Serialize)]
pub struct SpecFinding {
    /// The fingerprint.
    pub id: String,
    pub rule: String,
    pub detector: &'static str,
    pub severity: &'static str,
    pub gate: Gate,
    pub title: String,
    pub message: String,
    pub anchor: Anchor,
    pub related: Vec<Related>,
    pub evidence: Vec<String>,
    pub confidence: Option<f64>,
    pub source: &'static str,
    pub suggestion: Option<Replacement>,
    pub group: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Anchor {
    pub section: Option<String>,
    pub line_start: Option<usize>,
    pub line_end: Option<usize>,
    pub quote: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Related {
    pub path: String,
    pub anchor: Anchor,
}

impl Anchor {
    fn at(l: &Location) -> Self {
        Self {
            section: None,
            line_start: Some(l.first_line),
            line_end: Some(l.last_line),
            quote: l.quote.clone(),
        }
    }
}

impl SpecFinding {
    #[must_use]
    pub fn of(f: &Finding, registry: &Registry) -> Self {
        let (first, rest) = f.locations.split_first().unzip();
        let related = |l: &Location| Related {
            path: l.path.clone(),
            anchor: Anchor::at(l),
        };
        let advice = f.gate == Gate::Advise;
        Self {
            id: f.fingerprint.clone(),
            rule: f.rule.clone(),
            detector: DETECTOR,
            severity: if advice { "medium" } else { "high" },
            gate: f.gate,
            title: registry.title(&f.rule).to_owned(),
            message: f.message.clone(),
            anchor: first.map(Anchor::at).unwrap_or_default(),
            related: rest.into_iter().flatten().map(related).collect(),
            evidence: advice.then(|| f.message.clone()).into_iter().collect(),
            confidence: None,
            source: SOURCE,
            suggestion: f.suggestion.clone(),
            group: f.group.clone(),
        }
    }
}

/// Findings by the document of their first place, in the order first met.
#[must_use]
pub fn by_document(findings: &[&Finding], registry: &Registry) -> Vec<DocumentFindings> {
    let mut out: Vec<DocumentFindings> = Vec::new();
    let mut at: BTreeMap<Option<&str>, usize> = BTreeMap::new();
    for f in findings {
        let path = f.locations.first().map(|l| l.path.as_str());
        let i = *at.entry(path).or_insert_with(|| {
            let path = path.map(str::to_owned);
            out.push(DocumentFindings {
                path,
                detector: DETECTOR,
                findings: Vec::new(),
            });
            out.len() - 1
        });
        out[i].findings.push(SpecFinding::of(f, registry));
    }
    out
}

/// The lines of the new file a review comment may stand on: those a patch adds
/// or shows around them.
#[must_use]
pub fn shown_lines(patch: &str) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let mut at = None;
    for line in patch.split('\n') {
        if let Some(m) = captures(&HUNK, line) {
            at = m[1].parse().ok();
        } else if let Some(n) = at.as_mut().filter(|_| line.starts_with(['+', ' '])) {
            out.insert(*n);
            *n += 1;
        }
    }
    out
}

/// A comment to post on a pull request.
#[derive(Debug, Clone, Serialize)]
pub struct Thread {
    pub path: String,
    /// The first line, when there are several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<usize>,
    pub line: usize,
    pub side: &'static str,
    pub rule: String,
    pub gate: Gate,
    pub fingerprints: Vec<String>,
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outside {
    pub path: Option<String>,
    #[serde(flatten)]
    pub finding: SpecFinding,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Threads {
    pub threads: Vec<Thread>,
    /// Findings on lines the pull request does not show.
    pub outside_diff: Vec<Outside>,
    /// All of them: an open thread whose finding is not here can be resolved.
    pub fingerprints: Vec<String>,
}

/// A file, and a first and a last line in it.
type Place = (String, usize, usize);

/// One thread for the findings of a rule on the same lines. `shown`: the lines
/// a comment may stand on, by file ([`shown_lines`]).
#[must_use]
pub fn threads(
    new: &[&Finding],
    shown: &BTreeMap<String, BTreeSet<usize>>,
    registry: &Registry,
) -> Threads {
    let place = |f: &Finding| {
        f.locations.iter().find_map(|l| {
            let shown = shown.get(&l.path).filter(|s| s.contains(&l.first_line))?;
            let last = (l.first_line..=l.last_line)
                .rev()
                .find(|n| shown.contains(n));
            Some((l.path.clone(), l.first_line, last.unwrap_or(l.first_line)))
        })
    };
    let mut out = Threads::default();
    let mut groups: Vec<(Place, Vec<&Finding>)> = Vec::new();
    for f in new {
        out.fingerprints.push(f.fingerprint.clone());
        let Some(at) = place(f) else {
            out.outside_diff.push(Outside {
                path: f.locations.first().map(|l| l.path.clone()),
                finding: SpecFinding::of(f, registry),
            });
            continue;
        };
        match groups
            .iter_mut()
            .find(|(there, fs)| *there == at && fs[0].rule == f.rule)
        {
            Some((_, group)) => group.push(f),
            None => groups.push((at, vec![f])),
        }
    }
    for ((path, first, last), group) in groups {
        out.threads.push(Thread {
            start_line: (last > first).then_some(first),
            line: last,
            side: "RIGHT",
            rule: group[0].rule.clone(),
            gate: group[0].gate,
            fingerprints: group.iter().map(|f| f.fingerprint.clone()).collect(),
            body: body(&group, registry.title(&group[0].rule), &path, first),
            path,
        });
    }
    out
}

/// The `specq` marks are how a caller finds its earlier threads.
fn body(group: &[&Finding], title: &str, path: &str, line: usize) -> String {
    let kind = match group[0].gate {
        Gate::Block => "**Blocking**",
        Gate::Advise => "**Advisory** · does not block",
    };
    let mut out = format!(
        "{kind} · **{title}** (`{}`)\n\n{}",
        group[0].rule, group[0].message
    );
    let mut others: Vec<&Location> = Vec::new();
    for l in group.iter().flat_map(|f| &f.locations) {
        let same = |o: &Location| o.path == l.path && o.first_line == l.first_line;
        if (l.path != path || l.first_line != line) && !others.iter().any(|o| same(o)) {
            others.push(l);
        }
    }
    for l in others.iter().take(5) {
        let _ = write!(out, "\n- `{}:{}`", l.path, l.first_line);
        if let Some(quote) = l.quote.as_ref().filter(|q| !q.is_empty()) {
            let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
            let _ = write!(out, " — {}", first_chars(&quote, 300));
        }
    }
    let here = |s: &&Replacement| s.path == path && s.first_line == line;
    if let Some(s) = group
        .iter()
        .filter_map(|f| f.suggestion.as_ref())
        .find(here)
    {
        let _ = write!(
            out,
            "\n\nThis would fix it:\n\n```suggestion\n{}\n```",
            s.text
        );
    }
    let marks: Vec<String> = group
        .iter()
        .map(|f| format!("`{}`", f.fingerprint))
        .collect();
    let _ = write!(
        out,
        "\n\n<sub>specq · {SOURCE} · {}</sub>",
        marks.join(", ")
    );
    for f in group {
        let _ = write!(out, "\n<!-- specq:{} -->", f.fingerprint);
    }
    out
}
