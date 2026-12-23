//! The spec graph: what the rules run against.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// What a document can be to the rules. `OTHER`: none of them reads it.
pub const DOCUMENT_KINDS: [&str; 7] = [
    "PRD",
    "DESIGN",
    "ADR",
    "DECOMPOSITION",
    "FEATURE",
    "UPSTREAM_REQS",
    "OTHER",
];
/// The types of node an id's definition makes.
pub const SPEC_ITEMS: [&str; 6] = [
    "requirement",
    "actor",
    "design_element",
    "decision",
    "work_item",
    "behavior",
];

/// Every type of node, the models' among them.
pub const NODES: [&str; 14] = [
    "document",
    "requirement",
    "actor",
    "design_element",
    "decision",
    "work_item",
    "behavior",
    "step",
    "section",
    "repo_path",
    "code_file",
    "finding",
    "fact",
    "concept",
];

const SPEC: &[&str] = &SPEC_ITEMS;

/// Every type of edge, with the types of node it runs from and to.
pub const EDGES: [(&str, &[&str], &[&str]); 24] = [
    (
        "defines",
        &["document"],
        &[
            "requirement",
            "actor",
            "design_element",
            "decision",
            "work_item",
            "behavior",
            "step",
        ],
    ),
    ("references", &["document"], SPEC),
    ("has_section", &["document"], &["section"]),
    ("specifies", &["work_item"], &["behavior"]),
    ("has_step", &["behavior"], &["step"]),
    ("implemented_by", &["behavior", "step"], &["code_file"]),
    ("mentions", &["code_file"], SPEC),
    ("realizes", &["design_element"], &["requirement"]),
    ("involves", &["requirement"], &["actor"]),
    ("materialized_by", &["decision"], &["design_element"]),
    ("addresses", &["decision"], &["requirement"]),
    ("covers", &["work_item", "behavior"], &["requirement"]),
    ("depends_on", &["work_item"], &["work_item"]),
    (
        "links_to",
        &["document", "section"],
        &["document", "section", "repo_path"],
    ),
    ("names_document", &["document", "section"], &["document"]),
    ("supersedes", &["document"], &["document"]),
    ("defined_in", SPEC, &["section"]),
    ("relates_to", SPEC, SPEC),
    ("stated_in", &["fact"], &["section", "document"]),
    ("about", &["fact"], &["concept"]),
    ("names", &["section"], &["concept"]),
    (
        "judged_realizes",
        &["design_element", "section", "document"],
        &["requirement"],
    ),
    ("judged_built", &["requirement"], &["document"]),
    ("finding_cites", &["finding"], &["document", "section"]),
];

pub type Payload = Map<String, Value>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Node {
    /// The ontology's name of the type (`document`, `requirement`).
    pub node_type: String,
    pub name: Option<String>,
    pub payload: Payload,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub edge_type: String,
    pub src: String,
    pub dst: String,
    /// Tells apart edges of one type between the same ends.
    pub discriminator: Option<String>,
    pub payload: Payload,
}

/// A read-only view. An edge may end at a key no node has: a reference to
/// something undefined.
#[derive(Debug, Clone, Default)]
pub struct GraphView {
    pub nodes: BTreeMap<String, Node>,
    pub edges: Vec<Edge>,
}

impl GraphView {
    /// The document a node or an edge's end belongs to, as its key (`doc:<path>`).
    #[must_use]
    pub fn document_of(&self, key: &str) -> Option<String> {
        if let Some(path) = document_path(key) {
            return Some(format!("doc:{path}"));
        }
        let path = self.nodes.get(key)?.payload.get("path")?.as_str()?;
        (!path.is_empty()).then(|| format!("doc:{path}"))
    }
}

/// The path in a document's or a section's key.
pub(crate) fn document_path(key: &str) -> Option<&str> {
    let rest = key
        .strip_prefix("doc:")
        .or_else(|| key.strip_prefix("sec:"))?;
    rest.split('#').next()
}

/// A payload's text field; empty when it has none.
pub(crate) fn text<'p>(payload: &'p Payload, field: &str) -> &'p str {
    payload.get(field).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn flag(payload: &Payload, field: &str) -> bool {
    payload.get(field).and_then(Value::as_bool).unwrap_or(false)
}

/// A payload's line or count; `None` for 0 too.
pub(crate) fn number(payload: &Payload, field: &str) -> Option<usize> {
    let n = payload.get(field)?.as_u64()?;
    usize::try_from(n).ok().filter(|n| *n > 0)
}
