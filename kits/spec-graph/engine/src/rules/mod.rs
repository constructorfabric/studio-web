//! The rules a model is not needed for, over one graph.
//!
//! A rule answers with a [`Verdict`] for each thing it looks at. `Unknown` is
//! an answer of its own: the graph does not hold what the rule needs. It is
//! never taken for a pass.

mod answers;
mod check;
pub(crate) mod data;
mod decided;
mod decisions;
mod findings;
mod judged;
mod layers;
mod links;
mod registry;
mod rule;
mod structure;
mod traceability;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use fancy_regex::Regex;

pub(crate) use answers::of_two_sides;
pub use answers::{
    Anchor, DocumentFindings, Outside, Related, SpecFinding, Thread, Threads, by_document,
    shown_lines, threads,
};
pub(crate) use check::read as read_file;
pub use check::{Check, Comparison, Scope, Settings, check, compare, graphs};
pub use decided::{Answer, Decided, Decision, Dismissal, Label, Origin};
pub(crate) use findings::fingerprint_by_text;
pub use findings::{Finding, Gate, Location, Replacement, delta};
pub use judged::Judgment;
pub(crate) use judged::PROMPT as REALIZATION;
pub use layers::Trace;
pub use registry::{Calibration, Registry, Rule, calibration};
pub use rule::problems;

use crate::graph::{Edge, GraphView, Node, Payload, number, text};
use crate::profile::Profile;
use crate::project::{ProjectError, Repository};
use crate::text::{captures, folder, lines};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Unknown,
}

/// A place in a file that shows a verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    pub path: String,
    /// First and last line; `None` for the file as a whole.
    pub lines: Option<(usize, usize)>,
    pub quote: Option<String>,
}

impl Evidence {
    fn at(path: &str, line: usize, quote: Option<&str>) -> Self {
        let quote = quote.map(|q| crate::text::first_chars(q, 300).to_owned());
        Self {
            path: path.to_owned(),
            lines: Some((line, line)),
            quote,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Verdict {
    pub rule: &'static str,
    pub subject: String,
    pub outcome: Outcome,
    pub reason: String,
    pub evidence: Vec<Evidence>,
    /// The gear or the project it is about.
    pub place: Option<String>,
    /// Why a failure here is advice and stops no merge.
    pub advice: Option<String>,
    /// Failures of one cause in one place share it.
    pub group: Option<String>,
    pub fix: Option<Replacement>,
    /// A model could settle it: the design may answer in prose.
    pub for_judge: bool,
    /// The model whose answer this is (`llm:<model>@<question>`).
    pub model: Option<String>,
}

impl Verdict {
    fn new(
        rule: &'static str,
        subject: impl Into<String>,
        outcome: Outcome,
        reason: impl Into<String>,
        evidence: Vec<Evidence>,
        place: &str,
    ) -> Self {
        Self {
            rule,
            subject: subject.into(),
            outcome,
            reason: reason.into(),
            evidence,
            place: (!place.is_empty()).then(|| place.to_owned()),
            advice: None,
            group: None,
            fix: None,
            for_judge: false,
            model: None,
        }
    }
}

/// Edges by the node at one end, then by type.
type ByEnd<'a> = HashMap<&'a str, HashMap<&'a str, Vec<&'a Edge>>>;

/// What the rules stand on: the graph with its edges by their ends, the
/// project's conventions, and the files.
pub(crate) struct Ground<'a> {
    view: &'a GraphView,
    profile: &'a Profile,
    repository: &'a dyn Repository,
    /// The gears or the project the graph covers.
    places: Vec<String>,
    out: ByEnd<'a>,
    into: ByEnd<'a>,
    units: BTreeMap<&'a str, BTreeSet<&'a str>>,
    words: Words,
    texts: RefCell<HashMap<String, Option<Rc<str>>>>,
}

/// The profile's vocabulary as patterns.
struct Words {
    gap_known: Regex,
    drivers: Regex,
    to_be_decided: Regex,
    history: Regex,
    out_of_force: Regex,
}

impl Words {
    fn new(profile: &Profile) -> Result<Self, ProjectError> {
        let any = |name: &str, before: &str, after: &str| {
            let words: Vec<_> = profile
                .words(name)
                .iter()
                .map(|w| fancy_regex::escape(w).into_owned())
                .collect();
            let words = if words.is_empty() {
                "(?!x)x".to_owned()
            } else {
                words.join("|")
            };
            Regex::new(&format!("{before}(?:{words}){after}")).map_err(Box::new)
        };
        Ok(Self {
            gap_known: any("gap_known", r"(?i)\b", r"\b")?,
            drivers: any("drivers", "(?i)", "")?,
            to_be_decided: any("tbd", r"\b", r"\b")?,
            history: any("history", "(?i)", "")?,
            out_of_force: any("out_of_force", "(?i)", "")?,
        })
    }
}

fn says(words: &Regex, text: &str) -> bool {
    captures(words, text).is_some()
}

/// A status, whatever its case: `Superseded` is `superseded`.
fn status(p: &Payload) -> String {
    text(p, "status").trim().to_lowercase()
}

impl<'a> Ground<'a> {
    pub(crate) fn new(
        view: &'a GraphView,
        profile: &'a Profile,
        repository: &'a dyn Repository,
        places: Vec<String>,
    ) -> Result<Self, ProjectError> {
        let mut out = ByEnd::new();
        let mut into = ByEnd::new();
        for e in &view.edges {
            out.entry(&e.src)
                .or_default()
                .entry(&e.edge_type)
                .or_default()
                .push(e);
            into.entry(&e.dst)
                .or_default()
                .entry(&e.edge_type)
                .or_default()
                .push(e);
        }
        let documents = view.nodes.iter().filter(|(_, n)| n.node_type == "document");
        let units = documents
            .map(|(k, n)| {
                let units = n.payload.get("unit").and_then(|u| u.as_array());
                (
                    k.as_str(),
                    units
                        .into_iter()
                        .flatten()
                        .filter_map(|u| u.as_str())
                        .collect(),
                )
            })
            .collect();
        let words = Words::new(profile)?;
        let texts = RefCell::default();
        Ok(Self {
            view,
            profile,
            repository,
            places,
            out,
            into,
            units,
            words,
            texts,
        })
    }

    pub(crate) fn out(&self, key: &str, edge_type: &str) -> &[&'a Edge] {
        self.out
            .get(key)
            .and_then(|t| t.get(edge_type))
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn into(&self, key: &str, edge_type: &str) -> &[&'a Edge] {
        self.into
            .get(key)
            .and_then(|t| t.get(edge_type))
            .map_or(&[], Vec::as_slice)
    }

    fn edges(&self, edge_type: &'a str) -> impl Iterator<Item = &'a Edge> {
        self.view
            .edges
            .iter()
            .filter(move |e| e.edge_type == edge_type)
    }

    pub(crate) fn nodes(&self, node_type: &str) -> impl Iterator<Item = (&'a str, &'a Node)> {
        self.view
            .nodes
            .iter()
            .filter(move |(_, n)| n.node_type == node_type)
            .map(|(k, n)| (k.as_str(), n))
    }

    pub(crate) fn documents(&self) -> impl Iterator<Item = (&'a str, &'a Payload)> {
        self.nodes("document").map(|(k, n)| (k, &n.payload))
    }

    pub(crate) fn payload(&self, key: &str) -> Option<&'a Payload> {
        self.view.nodes.get(key).map(|n| &n.payload)
    }

    fn defined(&self, key: &str) -> bool {
        self.view.nodes.contains_key(key)
    }

    /// A field of a node; empty when there is no such node or field.
    pub(crate) fn field(&self, key: &str, name: &str) -> &'a str {
        self.payload(key).map_or("", |p| text(p, name))
    }

    /// Whether a section holds what the design answers to: its drivers.
    pub(crate) fn is_drivers(&self, title: &str) -> bool {
        says(&self.words.drivers, title)
    }

    /// The other documents of a document's specifications.
    fn with(&self, document: &str) -> Vec<&'a str> {
        let Some(mine) = self.units.get(document) else {
            return Vec::new();
        };
        let shares = |units: &BTreeSet<&str>| units.iter().any(|u| mine.contains(u));
        self.units
            .iter()
            .filter(|(k, units)| **k != document && shares(units))
            .map(|(k, _)| *k)
            .collect()
    }

    /// The gear whose document should define an id no document defines.
    fn owner(&self, id: &str) -> Option<&str> {
        let owns = |place: &&String| {
            let leaf = place.rsplit('/').next().unwrap_or(place);
            id.strip_prefix("cpt-cf-")
                .and_then(|r| r.strip_prefix(leaf))
                .is_some_and(|r| r.starts_with('-'))
        };
        self.places
            .iter()
            .filter(owns)
            .max_by_key(|p| p.len())
            .map(String::as_str)
    }

    /// A file's text; `None` when there is none to read.
    fn text(&self, path: &str) -> Option<Rc<str>> {
        let mut texts = self.texts.borrow_mut();
        if !texts.contains_key(path) {
            let bytes = self.repository.read(path).ok();
            let text = bytes.map(|b| Rc::from(String::from_utf8_lossy(&b)));
            texts.insert(path.to_owned(), text);
        }
        texts.get(path).cloned().flatten()
    }

    fn line(&self, path: &str, line: usize) -> Option<String> {
        let text = self.text(path)?;
        lines(&text).nth(line.checked_sub(1)?).map(str::to_owned)
    }

    fn node_evidence(&self, key: &str) -> Evidence {
        let Some(p) = self.payload(key) else {
            return Evidence::default();
        };
        let quote = Some(text(p, "quote")).filter(|q| !q.is_empty());
        Evidence {
            path: text(p, "path").to_owned(),
            lines: number(p, "line").map(|n| (n, n)),
            quote: quote.map(str::to_owned),
        }
    }

    /// The nearest folder's documents of a kind.
    fn beside(&self, path: &str, kind: &str) -> impl Iterator<Item = (&'a str, &'a Payload)> {
        let at = folder(path).to_owned();
        let kind = kind.to_owned();
        self.documents()
            .filter(move |(_, p)| text(p, "doc_kind") == kind && folder(text(p, "path")) == at)
    }
}

fn edge_evidence(e: &Edge) -> Evidence {
    let p = &e.payload;
    let path = Some(text(p, "path"))
        .filter(|p| !p.is_empty())
        .or_else(|| e.dst.strip_prefix("code:"));
    let listed = p.get("lines").and_then(|l| l.as_array());
    let of = |v: Option<&serde_json::Value>| usize::try_from(v?.as_u64()?).ok();
    let lines = match (number(p, "line_begin"), listed) {
        (Some(first), _) => Some((first, number(p, "line_end").unwrap_or(first))),
        (None, Some(l)) => of(l.first()).zip(of(l.last())),
        (None, None) => number(p, "line").map(|n| (n, n)),
    };
    Evidence {
        path: path.unwrap_or("").to_owned(),
        lines,
        quote: None,
    }
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
