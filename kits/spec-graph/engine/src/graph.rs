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
