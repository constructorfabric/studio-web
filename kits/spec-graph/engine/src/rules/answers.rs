//! Findings as Studio shows and stores them, and as review threads.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde::Serialize;

use super::{Decision, Finding, Gate, Location, Registry, Replacement};
use crate::text::{captures, first_chars, regex};

const DETECTOR: &str = "spec_graph";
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
    pub source: String,
    pub suggestion: Option<Replacement>,
    /// `None` for one read from the graph, which does not keep it.
    pub group: Option<String>,
    /// The commit a model found it at, for one kept from an earlier run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judged_at: Option<String>,
    /// What people decided about it ([`super::Decided::marked`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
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
        let title = registry.title(&f.rule).to_owned();
        let (id, rule) = (f.fingerprint.clone(), f.rule.clone());
        Self {
            anchor: first.map(Anchor::at).unwrap_or_default(),
            related: rest.into_iter().flatten().map(related).collect(),
            suggestion: f.suggestion.clone(),
            group: Some(f.group.clone()),
            ..Self::stored(
                id,
                rule,
                f.gate,
                title,
                f.message.clone(),
                f.source().to_owned(),
            )
        }
    }

    /// What the graph keeps of a finding, without its places.
    pub(crate) fn stored(
        id: String,
        rule: String,
        gate: Gate,
        title: String,
        message: String,
        source: String,
    ) -> Self {
        let advice = gate == Gate::Advise;
        Self {
            id,
            rule,
            detector: DETECTOR,
            severity: if advice { "medium" } else { "high" },
            gate,
            title,
            anchor: Anchor::default(),
            related: Vec::new(),
            evidence: Some(message.clone())
                .filter(|m| advice && !m.is_empty())
                .into_iter()
                .collect(),
            message,
            confidence: None,
            source,
            suggestion: None,
            group: None,
            judged_at: None,
            decision: None,
        }
    }
}

/// Findings by the document of their first place, in the order first met.
#[must_use]
pub fn by_document(findings: &[&Finding], registry: &Registry) -> Vec<DocumentFindings> {
    DocumentFindings::group(findings.iter().map(|f| {
        let finding = SpecFinding::of(f, registry);
        (f.locations.first().map(|l| l.path.clone()), finding)
    }))
}

impl DocumentFindings {
    /// Findings by document, in the order first met.
    pub fn group(findings: impl Iterator<Item = (Option<String>, SpecFinding)>) -> Vec<Self> {
        let mut out: Vec<Self> = Vec::new();
        let mut at: BTreeMap<Option<String>, usize> = BTreeMap::new();
        for (path, finding) in findings {
            let i = *at.entry(path.clone()).or_insert_with(|| {
                out.push(Self {
                    path,
                    detector: DETECTOR,
                    findings: Vec::new(),
                });
                out.len() - 1
            });
            out[i].findings.push(finding);
        }
        out
    }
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

/// Whether a rule's findings are of two passages that disagree.
pub(crate) fn of_two_sides(rule: &str) -> bool {
    rule.starts_with("contradiction.") || rule.starts_with("stale.")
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
        let how = match others.first() {
            // which of the two passages is right, only a person knows
            Some(other) if of_two_sides(&group[0].rule) => format!(
                "Either side can change. If `{}:{}` is right, this brings the lines here in line \
                 with it; if this change is meant, correct that passage instead:",
                other.path, other.first_line
            ),
            _ => "This would fix it:".to_owned(),
        };
        let _ = write!(out, "\n\n{how}\n\n```suggestion\n{}\n```", s.text);
    }
    let marks: Vec<String> = group
        .iter()
        .map(|f| format!("`{}`", f.fingerprint))
        .collect();
    let _ = write!(
        out,
        "\n\n<sub>specq · {} · {}</sub>",
        group[0].source(),
        marks.join(", ")
    );
    for f in group {
        let _ = write!(out, "\n<!-- specq:{} -->", f.fingerprint);
    }
    out
}
