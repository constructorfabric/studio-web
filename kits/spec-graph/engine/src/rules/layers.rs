//! What a repository's documents hold, and so which rules speak of it.
//!
//! A rule for a layer the repository does not use gives one `Unknown` that
//! says so, not a failure for each document.

use super::{Ground, Outcome, Verdict};
use crate::graph::{Payload, flag, number, text};
use crate::text::folder;

#[derive(Debug, Default)]
pub(super) struct Layers {
    pub documents: usize,
    pub definitions: usize,
    /// Code markers of the repository's own items; a vendored plugin's do not count.
    pub own_markers: usize,
    pub links: usize,
    pub anchors: usize,
    pub entries: usize,
    /// The share of the documents in typed folders that declare a type.
    pub typed: f64,
    /// The p1 requirements the design names by id, and all of them.
    pub traced: (usize, usize),
}

/// How a project traces its requirements.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Trace {
    /// `strict`, `mixed` or `none`.
    pub mode: String,
    /// The same, or `auto`.
    pub asked: String,
    /// The share of p1 requirements the design names by id.
    pub share: Option<f64>,
    pub why: String,
}

/// The kind a folder on the path makes its documents declare.
pub(super) fn expected_kind<'g>(g: &Ground<'g>, path: &str) -> Option<&'g str> {
    let kinds = &g.profile.documents.typed_dirs;
    folder(path)
        .split('/')
        .find_map(|f| kinds.get(&f.to_lowercase()))
        .map(String::as_str)
}

#[allow(clippy::cast_precision_loss)]
fn share(part: usize, all: usize) -> Option<f64> {
    (all > 0).then(|| (part as f64 / all as f64 * 100.0).round() / 100.0)
}

impl Layers {
    pub fn of(g: &Ground<'_>) -> Self {
        let typed: Vec<&Payload> = g
            .documents()
            .map(|(_, p)| p)
            .filter(|p| expected_kind(g, text(p, "path")).is_some())
            .collect();
        let declared = typed
            .iter()
            .filter(|p| !text(p, "declared_type").is_empty())
            .count();
        Self {
            documents: g.documents().count(),
            definitions: g
                .view
                .nodes
                .values()
                .filter(|n| n.payload.contains_key("cpt_id"))
                .count(),
            own_markers: g
                .edges("implemented_by")
                .filter(|e| g.defined(&e.src))
                .count(),
            links: g.edges("links_to").count(),
            anchors: g
                .edges("links_to")
                .filter(|e| !text(&e.payload, "anchor").is_empty())
                .count(),
            entries: g.documents().filter(|(_, p)| flag(p, "entry")).count(),
            typed: share(declared, typed.len()).unwrap_or(0.0),
            traced: traced(g),
        }
    }

    /// The mode asked for; for `auto`, the one the repository shows.
    pub fn trace(&self, asked: &str, strict_share: f64) -> Trace {
        let (named, all) = self.traced;
        let share = share(named, all);
        let (mode, why) = if asked != "auto" {
            (asked, "set in the project's settings".to_owned())
        } else if self.definitions == 0 {
            ("none", "the repository defines no CPT ids".to_owned())
        } else if share.is_none() {
            ("strict", "CPT ids, no p1 requirements".to_owned())
        } else if share.is_some_and(|s| s >= strict_share) {
            (
                "strict",
                format!("DESIGN/ADR name {named} of {all} p1 requirements by id"),
            )
        } else {
            (
                "mixed",
                format!("DESIGN/ADR name only {named} of {all} p1 requirements by id"),
            )
        };
        Trace {
            mode: mode.to_owned(),
            asked: asked.to_owned(),
            share,
            why,
        }
    }

    /// The rules of a layer the repository does not use, with that layer.
    fn unused(&self, untraced: bool) -> Vec<(&'static str, &'static str)> {
        let markup = !untraced && self.definitions > 0;
        let layers: [(&str, bool, &[&str]); 7] = [
            (
                "cpt",
                markup,
                &[
                    "coverage.requirement-realized",
                    "orphan.code-marker",
                    "marker.balanced",
                    "marker.malformed",
                    "status.done-consistency",
                    "reference.defined",
                    "stale.superseded",
                    "id.unique",
                ],
            ),
            (
                "cpt code markers",
                !untraced && self.own_markers > 0,
                &["coverage.step-implemented"],
            ),
            (
                "links",
                self.links > 0,
                &["link.resolves", "stale.superseded-link"],
            ),
            ("links", self.anchors > 0, &["anchor.resolves"]),
            ("structure", self.typed >= 0.5, &["type.matches-dir"]),
            (
                "structure",
                self.documents > 0,
                &[
                    "template.unfilled",
                    "status.frontmatter-vs-text",
                    "encoding.utf8",
                    "decision.status-superseded",
                    "decision.status-proposed-built",
                ],
            ),
            ("links+cpt", self.entries > 0, &["document.reachable"]),
        ];
        let unused = layers.into_iter().filter(|(_, used, _)| !used);
        unused
            .flat_map(|(layer, _, rules)| rules.iter().map(move |r| (*r, layer)))
            .collect()
    }

    /// Puts one `Unknown` in place of what the rules of an unused layer say.
    pub fn apply(&self, untraced: bool, project: &str, verdicts: &mut Vec<Verdict>) {
        let unused = self.unused(untraced);
        verdicts.retain(|v| !unused.iter().any(|(rule, _)| *rule == v.rule));
        let subject = format!(
            "<{}>",
            if project.is_empty() {
                "repository"
            } else {
                project
            }
        );
        verdicts.extend(unused.into_iter().map(|(rule, layer)| {
            let why = if untraced && layer.starts_with("cpt") {
                "trace mode none: the project does not trace by CPT ids".to_owned()
            } else {
                format!("the repository does not use the {layer} layer this rule needs")
            };
            Verdict::new(
                rule,
                subject.clone(),
                Outcome::Unknown,
                why,
                Vec::new(),
                project,
            )
        }));
    }
}

/// The p1 requirements a design or a decision names by id, and all of them. A
/// label's use does not count.
fn traced(g: &Ground<'_>) -> (usize, usize) {
    let by_id = |e: &&&crate::graph::Edge| match text(&e.payload, "via") {
        "" => !e
            .discriminator
            .as_deref()
            .unwrap_or("")
            .starts_with("alias:"),
        via => via == "id",
    };
    let mut all = 0;
    let mut named = 0;
    for (id, n) in g.nodes("requirement") {
        let p = &n.payload;
        if !["fr", "nfr"].contains(&text(p, "kind")) || text(p, "priority") != "p1" {
            continue;
        }
        all += 1;
        let related = ["realizes", "addresses"]
            .iter()
            .any(|t| g.into(id, t).iter().any(|e| by_id(&e)));
        let in_design =
            |e: &&&crate::graph::Edge| ["DESIGN", "ADR"].contains(&g.field(&e.src, "doc_kind"));
        if related
            || g.into(id, "references")
                .iter()
                .any(|e| by_id(&e) && in_design(&e))
        {
            named += 1;
        }
    }
    (named, all)
}

/// The first line of a node, or 1.
pub(super) fn line_of(p: &Payload) -> usize {
    number(p, "line").unwrap_or(1)
}
