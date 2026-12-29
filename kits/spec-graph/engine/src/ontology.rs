//! The types of the graph's nodes and edges, and what an edge may join.
//!
//! `ontology.json` holds each type's schema as graph-storage registers it. An
//! index registers them again, and one registered before is updated in place:
//! its words, the ends of an edge, a new optional field. A change that rows
//! already written may not fit is a type of the next version (`….document.v4~`).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Serialize;
use serde_json::{Value, json};

const SCHEMAS: &str = include_str!("ontology.json");
const NODE: &str = "gts.cf.core.graph.node.v1~";
/// Edges with a model's or a person's conclusion. They outlive the static ones,
/// which each index replaces.
const ANALYSIS: &str = "gts.cf.core.graph.edge.v1~cf.core.graph.analysis_edge.v1~";
/// Matches every type of node.
pub(crate) const ANY_NODE: &str = "gts.cf.core.graph.node.v1~*";
/// The type of a node the storage keeps for a key only edges name.
pub(crate) const PHANTOM: &str = "phantom_node";

#[derive(Debug, Clone)]
pub struct Type {
    pub id: String,
    pub description: String,
    pub schema: Value,
    /// The types an edge runs from and to; empty for a node.
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub analysis: bool,
}

#[derive(Debug, Default)]
pub struct Ontology {
    /// By name: `document`.
    pub nodes: BTreeMap<String, Type>,
    pub edges: BTreeMap<String, Type>,
    /// Ids in the order to register: an edge names its ends' types.
    order: Vec<String>,
}

pub fn ontology() -> &'static Ontology {
    static ONTOLOGY: LazyLock<Ontology> = LazyLock::new(read);
    &ONTOLOGY
}

fn read() -> Ontology {
    let schemas: Vec<Value> =
        serde_json::from_str(SCHEMAS).unwrap_or_else(|e| panic!("the ontology: {e}"));
    let mut out = Ontology::default();
    for schema in schemas {
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        let ends = |side: &str| {
            let ids = schema["x-gts-traits"][side].as_array();
            ids.into_iter()
                .flatten()
                .map(|id| name(id.as_str().unwrap_or("")).to_owned())
                .collect()
        };
        let id = text(&schema["$id"]).trim_start_matches("gts://").to_owned();
        let found = Type {
            description: text(&schema["description"]),
            from: ends("src_types"),
            to: ends("dst_types"),
            analysis: id.starts_with(ANALYSIS),
            schema: schema.clone(),
            id: id.clone(),
        };
        out.order.push(id.clone());
        let types = if id.starts_with(NODE) {
            &mut out.nodes
        } else {
            &mut out.edges
        };
        types.insert(name(&id).to_owned(), found);
    }
    out
}

impl Ontology {
    /// Every type's id and schema, in the order to register them.
    pub fn schemas(&self) -> impl Iterator<Item = (&str, &Value)> {
        let types = self.nodes.values().chain(self.edges.values());
        let by_id: BTreeMap<&str, &Value> = types.map(|t| (t.id.as_str(), &t.schema)).collect();
        self.order
            .iter()
            .filter_map(move |id| Some((id.as_str(), *by_id.get(id.as_str())?)))
    }

    /// The id of a type of node; empty for a name the ontology has not.
    pub(crate) fn node(&self, name: &str) -> &str {
        self.nodes.get(name).map_or("", |t| &t.id)
    }

    pub(crate) fn edge(&self, name: &str) -> &str {
        self.edges.get(name).map_or("", |t| &t.id)
    }
}

/// `….cf.ns.spec.section.v2~` -> `section`; a type of somebody else's too.
#[must_use]
pub fn name(type_id: &str) -> &str {
    let last = type_id
        .trim_end_matches('~')
        .rsplit('~')
        .next()
        .unwrap_or(type_id);
    let mut parts = last.rsplitn(3, '.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(_), Some(name), Some(_)) => name,
        _ => last,
    }
}

pub(crate) fn names(types: &BTreeMap<String, Type>) -> String {
    types
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The ontology as the screens and an assistant read it.
#[derive(Debug, Clone, Serialize)]
pub struct Map {
    pub nodes: BTreeMap<&'static str, &'static str>,
    pub edges: BTreeMap<&'static str, Value>,
    pub keys: &'static str,
    /// How many nodes of each type a graph holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<BTreeMap<String, usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undefined: Option<Undefined>,
}

/// What the graph's phantoms stand for: things its edges name and nothing it
/// has read defines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Undefined {
    /// Items and steps that markers in code name.
    pub markers: usize,
    /// Ids that documents, or comments in code, name.
    pub ids: usize,
    /// Headings that links lead to.
    pub headings: usize,
    /// Documents and files: missing, or not among those read.
    pub files: usize,
}

#[must_use]
pub fn map() -> Map {
    let edge = |t: &Type| {
        let kind = if t.analysis {
            "analysis (a judge's conclusion, with provenance)"
        } else {
            "static (from the documents)"
        };
        json!({"description": t.description, "from": t.from, "to": t.to, "kind": kind})
    };
    let all = ontology();
    Map {
        nodes: all
            .nodes
            .iter()
            .map(|(n, t)| (n.as_str(), t.description.as_str()))
            .collect(),
        edges: all
            .edges
            .iter()
            .map(|(n, t)| (n.as_str(), edge(t)))
            .collect(),
        keys: "Spec items are keyed by their CPT id (cpt-cf-<gear>-<kind>-<slug>); documents by \
               doc:<path>; sections by sec:<path>#<heading anchor>; findings by finding:<rule>:<hash>:<run>; \
               facts by fact:<path>:<lines>:<hash>; concepts by concept:<gear>:<folded subject>.",
        counts: None,
        undefined: None,
    }
}
