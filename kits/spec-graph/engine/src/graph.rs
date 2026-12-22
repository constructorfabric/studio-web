//! A read-only view of the spec graph, which the rules run against.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

#[derive(Debug, Clone, Default)]
pub struct Node {
    /// The ontology's name of the type (`document`, `requirement`).
    pub node_type: String,
    pub name: Option<String>,
    pub payload: Map<String, Value>,
}

#[derive(Debug, Clone)]
pub struct Edge {
    pub edge_type: String,
    pub src: String,
    pub dst: String,
    pub payload: Map<String, Value>,
}

/// An edge may end at a key no node has: a reference to something undefined.
#[derive(Debug, Clone, Default)]
pub struct GraphView {
    pub nodes: BTreeMap<String, Node>,
    pub edges: Vec<Edge>,
}

impl GraphView {
    /// The document a node or an edge's end belongs to, as its key (`doc:<path>`).
    pub fn document_of(&self, key: &str) -> Option<String> {
        if let Some(rest) = key
            .strip_prefix("doc:")
            .or_else(|| key.strip_prefix("sec:"))
        {
            let path = rest.split('#').next().unwrap_or(rest);
            return Some(format!("doc:{path}"));
        }
        let path = self.nodes.get(key)?.payload.get("path")?.as_str()?;
        (!path.is_empty()).then(|| format!("doc:{path}"))
    }
}
