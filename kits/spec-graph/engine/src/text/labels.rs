//! Requirement labels: the short names a PRD's headings give its requirements
//! (`#### FR-3: Real cost`), and where other documents use them for the id.
//!
//! Every PRD numbers from FR-1, so a label means something only in a document
//! beside that PRD or linking to it. Which documents those are is for the
//! caller to say.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::ids::{Definition, IdGrammar, is_fence};
use super::{all, beside, captures, group, lines, regex};

/// The label a heading opens with, when a project says nothing else.
pub const LABEL: &str = r"^\W*(?P<label>[A-Z][A-Z0-9]{0,7}-\d+)(?![\w-])";

// not a part of a longer name (`REC-IR-02`, `ADR-0003-x`)
static USE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?<![\w-])(?P<label>[A-Z][A-Z0-9]{0,7}-\d+)(?![\w-])"));
static DOCUMENT_LINK: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"\]\(\s*<?([^)\s>#]+\.md)(?:#[^)\s>]*)?>?(?:\s+"[^"]*")?\s*\)"#));

/// The labels of the requirements among `definitions`, with their ids. A label
/// two requirements share names neither. `label`: the project's pattern, with
/// a `label` group.
pub fn labels<'d>(
    definitions: &'d [Definition],
    is_requirement: impl Fn(&str) -> bool,
    label: &Regex,
) -> BTreeMap<&'d str, &'d str> {
    let mut found: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for d in definitions.iter().filter(|d| is_requirement(&d.id)) {
        let heading = d.heading.as_deref().unwrap_or("");
        if let Some(name) = captures(label, heading).and_then(|m| group(&m, "label")) {
            let id = Some(d.id.as_str());
            found
                .entry(name)
                .and_modify(|known| *known = known.filter(|k| Some(*k) == id))
                .or_insert(id);
        }
    }
    found
        .into_iter()
        .filter_map(|(name, id)| Some((name, id?)))
        .collect()
}

/// The Markdown documents a document links to, as repository paths. The Python
/// engine kept the `/` of a link from the root, so it matched no document.
#[must_use]
pub fn linked_documents(path: &str, text: &str) -> BTreeSet<String> {
    all(&DOCUMENT_LINK, text)
        .map(|m| m[1].to_owned())
        .filter(|target| !target.contains("://"))
        .map(|target| beside(path, &target))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub line: usize,
    pub label: String,
    pub id: String,
    /// The ids in the same table row.
    pub row: Vec<String>,
}

/// Where a document uses the labels in `known` (label to id), once a line.
/// Not in code, and not on a line that defines an id.
#[must_use]
pub fn uses(text: &str, known: &HashMap<&str, &str>, ids: &IdGrammar) -> Vec<Use> {
    let mut out = Vec::new();
    let mut fenced = false;
    for (i, raw) in lines(text).enumerate() {
        if is_fence(raw) {
            fenced = !fenced;
            continue;
        }
        if fenced || raw.contains("**ID**") {
            continue;
        }
        let mut seen = BTreeSet::new();
        for label in all(&USE, raw).filter_map(|m| group(&m, "label")) {
            if let Some(id) = known.get(label)
                && seen.insert(label)
            {
                let in_table = raw.trim_start().starts_with('|');
                let row = if in_table {
                    ids.mentions(raw)
                } else {
                    Vec::new()
                };
                out.push(Use {
                    line: i + 1,
                    label: label.to_owned(),
                    id: (*id).to_owned(),
                    row: row.into_iter().map(str::to_owned).collect(),
                });
            }
        }
    }
    out
}
