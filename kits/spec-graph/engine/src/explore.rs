//! The stored graph as the Graph and Ontology screens and an assistant read it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use futures_util::{StreamExt, stream};
use serde::Serialize;
use serde_json::Value;

use crate::graph::{Payload, document_path, number, text};
use crate::index::SEEDS;
use crate::ontology::{self, ANY_NODE, Map, Undefined, ontology};
use crate::storage::{Direction, Link, Row, Storage, StorageError, Walk};
use crate::text::first_chars;

/// Nodes a picture of everything has at most, and one around a node.
const OVERVIEW: usize = 4000;
const SUBGRAPH: u32 = 1000;
/// Walks of the overview going at once, each a connection of the storage's.
const WALKS: usize = 4;
/// Edges listed over the whole graph.
const LINKS: usize = 1000;
/// Edges listed at a node.
const NEIGHBORS: usize = 300;
const FACTS: usize = 200;
/// Facts one walk starts at: each has a single edge to follow.
const STATED: usize = 500;
/// Most of a graph: the overview shows them only when asked to.
const LEFT_OUT: [&str; 3] = ["section", "fact", "concept"];
/// The storage's type of a node that edges name and nothing defines.
const PHANTOM: &str = "phantom_node";
/// What a node tells of its payload, besides its text.
const SHOWN: [&str; 25] = [
    "cpt_id",
    "kind",
    "gear",
    "path",
    "line",
    "line_start",
    "title",
    "quote",
    "priority",
    "task",
    "done",
    "doc_kind",
    "status",
    "rule",
    "verdict",
    "subject",
    "aspect",
    "value",
    "explanation",
    "level",
    "status_word",
    "label",
    "unit",
    "entry",
    "kind_name",
];
/// What an edge tells of a model's conclusion.
const JUDGED: [&str; 5] = ["realized", "role", "quote", "path", "lines"];

type Answer<T> = Result<T, StorageError>;

/// The ontology with how many nodes of each type the graph holds, and what its
/// phantoms are.
///
/// # Errors
/// The storage's.
pub async fn ontology_with_counts<S: Storage>(storage: &S) -> Answer<Map> {
    let (rows, phantoms) = ours(storage).await?;
    let mut counts = BTreeMap::new();
    let mut undefined = Undefined::default();
    for row in rows {
        let node_type = type_of(&row);
        if node_type == PHANTOM {
            *match row.key.split_once(':').map(|(kind, _)| kind) {
                _ if phantoms.marked.contains(&row.key) => &mut undefined.markers,
                Some("sec") => &mut undefined.headings,
                Some("doc" | "path" | "code") => &mut undefined.files,
                _ => &mut undefined.ids,
            } += 1;
        }
        *counts.entry(node_type).or_default() += 1;
    }
    Ok(Map {
        counts: Some(counts),
        undefined: Some(undefined),
        ..ontology::map()
    })
}

/// The nodes of this graph. The storage keeps a phantom when the last edge at
/// it is gone (its key could not be used again): such a one stands for nothing
/// and is left out.
async fn ours<S: Storage>(storage: &S) -> Answer<(Vec<Row>, Phantoms)> {
    let mut rows = storage.nodes(ANY_NODE).await?;
    rows.retain(|r| is_ours(&type_of(r)));
    let of_phantoms = rows.iter().filter(|r| type_of(r) == PHANTOM);
    let keys: Vec<String> = of_phantoms.map(|r| r.key.clone()).collect();
    let phantoms = Phantoms::read(storage, &keys).await?;
    rows.retain(|r| type_of(r) != PHANTOM || phantoms.named.contains(&r.key));
    Ok((rows, phantoms))
}

#[derive(Default)]
struct Phantoms {
    /// Those an edge ends at.
    named: HashSet<String>,
    /// Those a marker in code names.
    marked: HashSet<String>,
}

impl Phantoms {
    async fn read<S: Storage>(storage: &S, keys: &[String]) -> Answer<Self> {
        let mut out = Self::default();
        for seeds in keys.chunks(SEEDS) {
            let walk = Walk {
                seeds: seeds.to_vec(),
                depth: 1,
                max_nodes: 5000,
                ..Walk::default()
            };
            let found = storage.walk(walk).await?;
            if found.truncated {
                // not all of its edges were read: none is known to be without one
                out.named.extend(seeds.iter().cloned());
            }
            for link in found.edges {
                if ontology::name(&link.type_id) == "implemented_by" {
                    out.marked.insert(link.src.clone());
                }
                out.named.extend([link.src, link.dst]);
            }
        }
        Ok(out)
    }
}

/// Whether a type is of this graph: a project's storage holds what others
/// write of it too, such as Studio's own domain model. A phantom, an id that
/// is cited and defined nowhere, is the storage's own type.
fn is_ours(node_type: &str) -> bool {
    node_type == PHANTOM || ontology().nodes.contains_key(node_type)
}

fn type_of(row: &Row) -> String {
    ontology::name(&row.type_id).to_owned()
}

#[derive(Debug, Clone, Serialize)]
pub struct Hits {
    pub hits: Vec<Hit>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub key: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `types`: names of the types to look among; every type of the ontology when
/// empty.
///
/// # Errors
/// The storage's.
pub async fn search<S: Storage>(
    storage: &S,
    query: &str,
    types: &[String],
    limit: u32,
) -> Answer<Hits> {
    let among = if types.is_empty() {
        ontology().nodes.values().map(|t| t.id.clone()).collect()
    } else {
        ids(types)
    };
    let found = storage.search(query, &among, limit.clamp(1, 50)).await?;
    let hit = |r: Row| Hit {
        path: document_path(&r.key).map(str::to_owned),
        node_type: type_of(&r),
        name: r.name,
        key: r.key,
    };
    Ok(Hits {
        hits: found.into_iter().map(hit).collect(),
    })
}

/// Ids of the types the ontology knows among `names`.
fn ids(names: &[String]) -> Vec<String> {
    let known = names.iter().filter_map(|n| ontology().nodes.get(n));
    known.map(|t| t.id.clone()).collect()
}

fn edge_ids(names: &[String]) -> Vec<String> {
    let known = names.iter().filter_map(|n| ontology().edges.get(n));
    known.map(|t| t.id.clone()).collect()
}

/// The first of these names that is no edge type.
pub fn unknown_edge(names: &[String]) -> Option<&String> {
    names.iter().find(|n| !ontology().edges.contains_key(*n))
}

#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    pub key: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub name: Option<String>,
    pub payload: Payload,
}

/// One node.
///
/// # Errors
/// The storage's; [`StorageError::Missing`] for a key it does not have.
pub async fn node<S: Storage>(storage: &S, key: &str) -> Answer<Shown> {
    let row = storage.node(key).await?;
    let mut payload = only(&row.payload, &SHOWN);
    if let Some(text) = row.payload.get("text").and_then(Value::as_str)
        && !text.is_empty()
    {
        payload.insert("text".to_owned(), first_chars(text, 1500).into());
    }
    Ok(Shown {
        key: key.to_owned(),
        node_type: type_of(&row),
        name: row.name,
        payload,
    })
}

fn only(payload: &Payload, fields: &[&str]) -> Payload {
    let mut out = payload.clone();
    out.retain(|field, _| fields.contains(&field.as_str()));
    out
}

/// The edges at a node: the keys at their other ends, by the edge's type.
#[derive(Debug, Clone, Serialize)]
pub struct Neighbors {
    pub key: String,
    #[serde(rename = "in")]
    pub incoming: BTreeMap<String, Vec<String>>,
    #[serde(rename = "out")]
    pub outgoing: BTreeMap<String, Vec<String>>,
    pub judged: Vec<Judged>,
    pub truncated: bool,
}

/// What a model concluded, and which.
#[derive(Debug, Clone, Serialize)]
pub struct Judged {
    pub edge: String,
    pub from: String,
    pub to: String,
    #[serde(flatten)]
    pub says: Payload,
    pub by: By,
}

#[derive(Debug, Clone, Serialize)]
pub struct By {
    pub method: Option<Value>,
    pub model: Option<Value>,
    pub at: Option<Value>,
}

/// `edges`: names of the edge types to follow; all when empty.
///
/// # Errors
/// The storage's.
pub async fn neighbors<S: Storage>(
    storage: &S,
    key: &str,
    direction: Direction,
    edges: &[String],
) -> Answer<Neighbors> {
    let walk = Walk {
        seeds: vec![key.to_owned()],
        depth: 1,
        direction,
        edge_types: edge_ids(edges),
        max_nodes: 1000,
        ..Walk::default()
    };
    let found = storage.walk(walk).await?;
    let mut out = Neighbors {
        key: key.to_owned(),
        incoming: BTreeMap::new(),
        outgoing: BTreeMap::new(),
        judged: Vec::new(),
        truncated: found.truncated || found.edges.len() > NEIGHBORS,
    };
    for link in found.edges.into_iter().take(NEIGHBORS) {
        let edge = ontology::name(&link.type_id).to_owned();
        let (side, other) = if link.src == key {
            (&mut out.outgoing, &link.dst)
        } else {
            (&mut out.incoming, &link.src)
        };
        side.entry(edge.clone()).or_default().push(other.clone());
        if analysis(&link) {
            let payload = storage.edge(&link.key).await?;
            let provenance = |field: &str| payload.get("provenance")?.get(field).cloned();
            out.judged.push(Judged {
                edge,
                from: link.src,
                to: link.dst,
                says: only(&payload, &JUDGED),
                by: By {
                    method: provenance("method"),
                    model: provenance("model"),
                    at: provenance("produced_at"),
                },
            });
        }
    }
    Ok(out)
}

fn analysis(link: &Link) -> bool {
    let edge = ontology().edges.get(ontology::name(&link.type_id));
    edge.is_some_and(|t| t.analysis)
}

/// What the documents state about a concept, or what a section states.
#[derive(Debug, Clone, Serialize)]
pub struct Facts {
    pub key: String,
    pub name: Option<String>,
    /// By document and line.
    pub facts: Vec<Stated>,
    /// The sections whose headings name the concept.
    pub named_in: Vec<Dot>,
    /// There are more than are shown.
    pub truncated: bool,
}

/// One fact, with the place it is quoted from.
#[derive(Debug, Clone, Serialize)]
pub struct Stated {
    pub key: String,
    /// The concept's key.
    pub concept: String,
    pub subject: String,
    pub aspect: String,
    pub value: String,
    pub status: String,
    pub quote: String,
    pub path: String,
    pub line: Option<usize>,
    pub line_end: Option<usize>,
    /// Its section's key; the document's for a line above every heading.
    pub section: Option<String>,
}

/// The facts about a concept, or those stated in a section or a document; the
/// first 200 of them.
///
/// # Errors
/// The storage's; [`StorageError::Missing`] for a key it does not have.
pub async fn facts<S: Storage>(storage: &S, key: &str) -> Answer<Facts> {
    let edge = |name: &str| ontology().edge(name).to_owned();
    let walk = Walk {
        seeds: vec![key.to_owned()],
        depth: 1,
        direction: Direction::In,
        edge_types: vec![edge("about"), edge("stated_in"), edge("names")],
        max_nodes: 1000,
        ..Walk::default()
    };
    let found = storage.walk(walk).await?;
    let name = match found.nodes.iter().find(|n| n.key == key) {
        Some(n) => n.name.clone(),
        None => storage.node(key).await?.name,
    };
    let place = |r: &Row, line: &str| {
        (
            text(&r.payload, "path").to_owned(),
            number(&r.payload, line),
        )
    };
    let (mut facts, mut sections) = (Vec::new(), Vec::new());
    for row in found.nodes.into_iter().filter(|n| n.key != key) {
        match type_of(&row).as_str() {
            "fact" => facts.push(row),
            "section" => sections.push(row),
            _ => {}
        }
    }
    facts.sort_by_cached_key(|r| (place(r, "line_start"), r.key.clone()));
    sections.sort_by_cached_key(|r| (place(r, "line"), r.key.clone()));
    let truncated = found.truncated || facts.len() > FACTS;
    facts.truncate(FACTS);
    Ok(Facts {
        key: key.to_owned(),
        name,
        facts: stated(storage, facts.into_iter().map(|r| r.key).collect()).await?,
        named_in: sections.into_iter().map(Dot::from).collect(),
        truncated,
    })
}

/// The facts that answer a question.
#[derive(Debug, Clone, Serialize)]
pub struct Matching {
    pub query: String,
    /// The nearest first.
    pub facts: Vec<Stated>,
}

/// The facts nearest to a question in words; at most 50.
///
/// # Errors
/// The storage's.
pub async fn matching_facts<S: Storage>(storage: &S, query: &str, limit: u32) -> Answer<Matching> {
    let fact = [ontology().node("fact").to_owned()];
    let found = storage.search(query, &fact, limit.clamp(1, 50)).await?;
    Ok(Matching {
        query: query.to_owned(),
        facts: stated(storage, found.into_iter().map(|r| r.key).collect()).await?,
    })
}

/// The facts of these keys, in their order, each with its section.
async fn stated<S: Storage>(storage: &S, keys: Vec<String>) -> Answer<Vec<Stated>> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let walk = Walk {
        seeds: keys.clone(),
        depth: 1,
        direction: Direction::Out,
        edge_types: vec![ontology().edge("stated_in").to_owned()],
        max_nodes: 1000,
        ..Walk::default()
    };
    let found = storage.walk(walk).await?;
    let mut stated_in: HashMap<String, String> =
        found.edges.into_iter().map(|l| (l.src, l.dst)).collect();
    let mut rows: HashMap<String, Row> = found
        .nodes
        .into_iter()
        .map(|r| (r.key.clone(), r))
        .collect();
    let shown = |r: Row| {
        let says = |field: &str| text(&r.payload, field).to_owned();
        Stated {
            concept: says("concept"),
            subject: says("subject"),
            aspect: says("aspect"),
            value: says("value"),
            status: says("status"),
            quote: says("quote"),
            path: says("path"),
            line: number(&r.payload, "line_start"),
            line_end: number(&r.payload, "line_end"),
            section: stated_in.remove(&r.key),
            key: r.key,
        }
    };
    let rows = keys.iter().filter_map(|key| rows.remove(key));
    Ok(rows.map(shown).collect())
}

/// Every fact of the graph with what it is linked to, to be drawn.
#[derive(Debug, Clone, Serialize)]
pub struct FactMap {
    pub facts: Vec<FactDot>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FactDot {
    pub key: String,
    pub subject: String,
    pub aspect: String,
    /// Its first 120 characters.
    pub value: String,
    pub status: String,
    pub path: String,
    pub line: Option<usize>,
    /// `about`: the concept's key.
    pub concept: String,
    /// `stated_in`: its section's key; the document's for a line above every
    /// heading.
    pub section: Option<String>,
}

/// # Errors
/// The storage's.
pub async fn fact_map<S: Storage>(storage: &S) -> Answer<FactMap> {
    let rows = storage.nodes(ontology().node("fact")).await?;
    let walks: Vec<_> = rows
        .chunks(STATED)
        .map(|part| Walk {
            seeds: part.iter().map(|r| r.key.clone()).collect(),
            depth: 1,
            direction: Direction::Out,
            edge_types: vec![ontology().edge("stated_in").to_owned()],
            max_nodes: 5000,
            ..Walk::default()
        })
        .collect();
    let mut stated_in: HashMap<String, String> = HashMap::new();
    let mut found = stream::iter(walks.into_iter().map(|w| storage.walk(w))).buffered(WALKS);
    while let Some(found) = found.next().await {
        stated_in.extend(found?.edges.into_iter().map(|l| (l.src, l.dst)));
    }
    let dot = |r: Row| {
        let says = |field: &str| text(&r.payload, field).to_owned();
        FactDot {
            subject: says("subject"),
            aspect: says("aspect"),
            value: first_chars(text(&r.payload, "value"), 120).to_owned(),
            status: says("status"),
            path: says("path"),
            line: number(&r.payload, "line_start"),
            concept: says("concept"),
            section: stated_in.remove(&r.key),
            key: r.key,
        }
    };
    let mut facts: Vec<FactDot> = rows.into_iter().map(dot).collect();
    facts.sort_by(|a, b| (&a.path, a.line, &a.key).cmp(&(&b.path, b.line, &b.key)));
    Ok(FactMap { facts })
}

/// The concepts that more than one document states something of.
#[derive(Debug, Clone, Serialize)]
pub struct Shared {
    /// By how many documents, the most first.
    pub concepts: Vec<SharedConcept>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharedConcept {
    pub key: String,
    pub name: Option<String>,
    pub facts: usize,
    /// The documents' paths.
    pub documents: BTreeSet<String>,
}

/// # Errors
/// The storage's.
pub async fn shared_concepts<S: Storage>(storage: &S) -> Answer<Shared> {
    let mut of: BTreeMap<String, (usize, BTreeSet<String>)> = BTreeMap::new();
    for fact in storage.nodes(ontology().node("fact")).await? {
        let (facts, documents) = of
            .entry(text(&fact.payload, "concept").to_owned())
            .or_default();
        *facts += 1;
        documents.insert(text(&fact.payload, "path").to_owned());
    }
    let mut concepts = Vec::new();
    for row in storage.nodes(ontology().node("concept")).await? {
        if let Some((facts, documents)) = of.remove(&row.key).filter(|(_, d)| d.len() > 1) {
            concepts.push(SharedConcept {
                key: row.key,
                name: row.name,
                facts,
                documents,
            });
        }
    }
    concepts.sort_by(|a, b| {
        let most = |c: &SharedConcept| (c.documents.len(), c.facts);
        most(b).cmp(&most(a)).then_with(|| a.key.cmp(&b.key))
    });
    Ok(Shared { concepts })
}

/// Nodes and the edges between them, to be drawn.
#[derive(Debug, Clone, Serialize)]
pub struct Picture {
    pub nodes: Vec<Dot>,
    pub edges: Vec<Line>,
    /// There is more than is shown.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Dot {
    pub key: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    pub from: String,
    pub to: String,
    #[serde(rename = "type")]
    pub edge_type: String,
    /// `static`, or `analysis` for a conclusion.
    pub kind: &'static str,
}

impl From<Row> for Dot {
    fn from(r: Row) -> Self {
        let path = r.payload.get("path").and_then(Value::as_str);
        let path = path
            .filter(|p| !p.is_empty())
            .or_else(|| document_path(&r.key));
        Self {
            path: path.map(str::to_owned),
            line: number(&r.payload, "line"),
            node_type: type_of(&r),
            name: r.name,
            key: r.key,
        }
    }
}

impl From<Link> for Line {
    fn from(l: Link) -> Self {
        Self {
            edge_type: ontology::name(&l.type_id).to_owned(),
            kind: if analysis(&l) { "analysis" } else { "static" },
            from: l.src,
            to: l.dst,
        }
    }
}

/// Every edge of some types, with its ends.
#[derive(Debug, Clone, Serialize)]
pub struct Links {
    /// How many edges of each type the graph holds, shown or not.
    pub counts: BTreeMap<String, usize>,
    #[serde(flatten)]
    pub picture: Picture,
}

/// The edges of these types over the whole graph, at most `limit` of them (1000)
/// by type and end. The storage lists edges only at nodes: those looked at are of
/// the types such an edge may run from.
///
/// # Errors
/// The storage's.
pub async fn links<S: Storage>(storage: &S, edges: &[String], limit: usize) -> Answer<Links> {
    let limit = limit.clamp(1, LINKS);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut from: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (name, edge) in edges
        .iter()
        .filter_map(|n| ontology().edges.get_key_value(n))
    {
        counts.insert(name.clone(), 0);
        for node in &edge.from {
            from.entry(node).or_default().push(edge.id.clone());
        }
    }
    let mut lines = BTreeMap::new();
    let mut dots: HashMap<String, Dot> = HashMap::new();
    let mut truncated = false;
    for (node, edge_types) in from {
        let rows = storage.nodes(ontology().node(node)).await?;
        // a fact has one edge of a type, a document hundreds
        let chunk = if node == "fact" { STATED } else { SEEDS };
        let walks: Vec<_> = rows
            .chunks(chunk)
            .map(|part| Walk {
                seeds: part.iter().map(|r| r.key.clone()).collect(),
                depth: 1,
                direction: Direction::Out,
                edge_types: edge_types.clone(),
                max_nodes: 5000,
                ..Walk::default()
            })
            .collect();
        let mut found = stream::iter(walks.into_iter().map(|w| storage.walk(w))).buffered(WALKS);
        while let Some(found) = found.next().await {
            let found = found?;
            truncated |= found.truncated;
            let ends: HashSet<&str> = found
                .edges
                .iter()
                .flat_map(|l| [l.src.as_str(), l.dst.as_str()])
                .collect();
            let shown = found.nodes.into_iter();
            let shown = shown.filter(|r| ends.contains(r.key.as_str()));
            dots.extend(shown.map(|r| (r.key.clone(), Dot::from(r))));
            for link in found.edges {
                let key = link.key.clone();
                let line = Line::from(link);
                let place = (
                    line.edge_type.clone(),
                    line.from.clone(),
                    line.to.clone(),
                    key,
                );
                lines.insert(place, line);
            }
        }
    }
    for line in lines.values() {
        *counts.entry(line.edge_type.clone()).or_default() += 1;
    }
    truncated |= lines.len() > limit;
    let edges: Vec<Line> = lines.into_values().take(limit).collect();
    let ends: BTreeSet<&String> = edges.iter().flat_map(|l| [&l.from, &l.to]).collect();
    let nodes = ends.into_iter().filter_map(|k| dots.remove(k)).collect();
    Ok(Links {
        counts,
        picture: Picture {
            nodes,
            edges,
            truncated,
        },
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Subgraph {
    pub key: String,
    pub depth: u8,
    #[serde(flatten)]
    pub picture: Picture,
}

/// What is within `depth` edges of a node: its nodes of `types` (all when
/// empty) and the edges between them. `edges`: names of the edge types to
/// follow; all when empty. At most 4 edges away and 1000 nodes.
///
/// # Errors
/// The storage's; [`StorageError::Missing`] for a key it does not have.
pub async fn subgraph<S: Storage>(
    storage: &S,
    key: &str,
    depth: u8,
    types: &[String],
    edges: &[String],
    limit: u32,
) -> Answer<Subgraph> {
    let (depth, limit) = (depth.clamp(1, 4), limit.clamp(1, SUBGRAPH));
    let walk = Walk {
        seeds: vec![key.to_owned()],
        depth,
        edge_types: edge_ids(edges),
        node_types: ids(types),
        max_nodes: limit,
        ..Walk::default()
    };
    let found = storage.walk(walk).await?;
    if !found.nodes.iter().any(|n| n.key == key) {
        // says so when there is no such node
        storage.node(key).await?;
    }
    let truncated = found.truncated || found.nodes.len() >= limit as usize;
    let have: HashSet<&str> = found.nodes.iter().map(|n| n.key.as_str()).collect();
    let mut edges = found.edges;
    edges.retain(|e| have.contains(e.src.as_str()) && have.contains(e.dst.as_str()));
    Ok(Subgraph {
        key: key.to_owned(),
        depth,
        picture: Picture {
            edges: edges.into_iter().map(Line::from).collect(),
            nodes: found.nodes.into_iter().map(Dot::from).collect(),
            truncated,
        },
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub types: BTreeSet<String>,
    /// How many nodes of each type the graph holds, shown or not.
    pub counts: BTreeMap<String, usize>,
    #[serde(flatten)]
    pub picture: Picture,
}

/// The whole graph, or its nodes of `types`. Without them, no sections and
/// facts: most of the nodes are those. At most 4000 nodes.
///
/// # Errors
/// The storage's.
pub async fn overview<S: Storage>(storage: &S, types: &[String], limit: usize) -> Answer<Overview> {
    let mut wanted: BTreeSet<String> = types.iter().cloned().collect();
    if wanted.is_empty() {
        wanted.extend(ontology().nodes.keys().cloned());
        wanted.retain(|t| !LEFT_OUT.contains(&t.as_str()));
    }
    let limit = limit.clamp(1, OVERVIEW);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut nodes = Vec::new();
    let mut truncated = false;
    let (rows, _) = ours(storage).await?;
    for dot in rows.into_iter().map(Dot::from) {
        *counts.entry(dot.node_type.clone()).or_default() += 1;
        if wanted.contains(&dot.node_type) {
            if nodes.len() < limit {
                nodes.push(dot);
            } else {
                truncated = true;
            }
        }
    }
    let have: HashSet<&str> = nodes.iter().map(|n| n.key.as_str()).collect();
    let mut seen = HashSet::new();
    let mut edges = Vec::new();
    let walks: Vec<_> = nodes
        .chunks(SEEDS)
        .map(|part| Walk {
            seeds: part.iter().map(|n| n.key.clone()).collect(),
            depth: 1,
            direction: Direction::Out,
            max_nodes: 5000,
            ..Walk::default()
        })
        .collect();
    let mut found = stream::iter(walks.into_iter().map(|w| storage.walk(w))).buffered(WALKS);
    while let Some(found) = found.next().await {
        let found = found?;
        truncated |= found.truncated;
        for link in found.edges {
            let shown = have.contains(link.src.as_str()) && have.contains(link.dst.as_str());
            if shown && seen.insert(link.key.clone()) {
                edges.push(Line::from(link));
            }
        }
    }
    Ok(Overview {
        types: wanted,
        counts,
        picture: Picture {
            nodes,
            edges,
            truncated,
        },
    })
}
