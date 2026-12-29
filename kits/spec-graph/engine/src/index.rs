//! Writing a repository's graph and its findings to the storage.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use crate::graph::{GraphView, Payload, number, text};
use crate::ontology::{ANY_NODE, ontology};
use crate::project::{EXTRACTOR, fields};
use crate::rules::{Finding, Registry};
use crate::storage::{Batch, Direction, NewEdge, Replace, Row, Storage, StorageError, Walk};
use crate::text::first_chars;

/// Nodes in a batch: the storage embeds what a batch brings before it answers.
const CHUNK: usize = 100;
const SMALLEST_CHUNK: usize = 10;
/// Keys to start one walk from.
pub(crate) const SEEDS: usize = 50;

/// Replaces what the storage holds of one place with its graph
/// ([`crate::rules::graphs`]). The models' conclusions stay. `generation` grows
/// with each index, such as the time in milliseconds.
///
/// # Errors
/// The storage's.
pub async fn index<S: Storage>(
    storage: &S,
    place: &str,
    graph: GraphView,
    generation: i64,
) -> Result<(), StorageError> {
    replace(storage, format!("gear:{place}"), graph, generation).await
}

/// Replaces what the storage holds of a scope.
pub(crate) async fn replace<S: Storage>(
    storage: &S,
    scope: String,
    graph: GraphView,
    generation: i64,
) -> Result<(), StorageError> {
    let types = ontology();
    let nodes: Vec<Row> = graph
        .nodes
        .into_iter()
        .map(|(key, n)| Row {
            key,
            type_id: types.node(&n.node_type).to_owned(),
            name: n.name,
            payload: n.payload,
        })
        .collect();
    let edges = graph
        .edges
        .into_iter()
        .map(|e| NewEdge {
            type_id: types.edge(&e.edge_type).to_owned(),
            src: e.src,
            dst: e.dst,
            discriminator: e.discriminator,
            payload: e.payload,
        })
        .collect();
    // The nodes go in first, by parts: the whole batch then has nothing to embed.
    in_chunks(storage, &nodes, |_| Vec::new()).await?;
    let replace = Some(Replace { scope, generation });
    storage
        .write(Batch {
            nodes,
            edges,
            replace,
        })
        .await
}

/// Empties what the storage holds of every other place than `kept`: a project
/// may have been indexed with other documents before.
///
/// # Errors
/// The storage's.
pub async fn clear_others<S: Storage>(
    storage: &S,
    kept: &[&str],
    generation: i64,
) -> Result<(), StorageError> {
    let rows = storage.nodes(ANY_NODE).await?;
    let places: BTreeSet<&str> = rows
        .iter()
        .filter_map(|r| text(&r.payload, "scope").strip_prefix("gear:"))
        .filter(|p| !kept.contains(p))
        .collect();
    for place in places {
        index(storage, place, GraphView::default(), generation).await?;
    }
    Ok(())
}

/// Writes nodes with the edges `edges` gives them, in batches the storage has
/// the time for.
async fn in_chunks<S: Storage>(
    storage: &S,
    nodes: &[Row],
    edges: impl Fn(&Row) -> Vec<NewEdge>,
) -> Result<(), StorageError> {
    let (mut chunk, mut rest) = (CHUNK, nodes);
    while !rest.is_empty() {
        let (part, after) = rest.split_at(chunk.min(rest.len()));
        let batch = Batch {
            nodes: part.to_vec(),
            edges: part.iter().flat_map(&edges).collect(),
            replace: None,
        };
        match storage.write(batch).await {
            Ok(()) => rest = after,
            Err(StorageError::OutOfTime) if chunk > SMALLEST_CHUNK => {
                chunk = (chunk / 2).max(SMALLEST_CHUNK);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// A run's findings, to be kept in the graph.
#[derive(Debug, Clone, Copy)]
pub struct Found<'f> {
    pub findings: &'f [Finding],
    /// Whose they are: `<project>/rules`. The next run of the label replaces them.
    pub label: &'f str,
    pub revision: &'f str,
    /// When the run was: `2026-12-23T09:00:00Z`.
    pub at: &'f str,
}

/// Replaces the findings of a label. `view`: the graph they were found in,
/// already indexed.
///
/// # Errors
/// The storage's. What it had written stays, and the next run replaces it.
pub async fn keep_findings<S: Storage>(
    storage: &S,
    found: Found<'_>,
    view: &GraphView,
    registry: &Registry,
) -> Result<(), StorageError> {
    let finding = ontology().node("finding");
    let scope = format!("findings:{}", found.label);
    let mut old = storage.nodes(finding).await?;
    old.retain(|r| text(&r.payload, "scope") == scope);

    let (nodes, edges) = rows(found, &scope, &Sections::of(view), registry);
    in_chunks(storage, &nodes, |n| {
        edges.get(&n.key).cloned().unwrap_or_default()
    })
    .await?;

    let kept: HashSet<&str> = nodes.iter().map(|n| n.key.as_str()).collect();
    let gone: Vec<String> = old
        .into_iter()
        .map(|r| r.key)
        .filter(|k| !kept.contains(k.as_str()))
        .collect();
    for seeds in gone.chunks(SEEDS) {
        let walk = Walk {
            seeds: seeds.to_vec(),
            depth: 1,
            direction: Direction::Out,
            edge_types: vec![ontology().edge("finding_cites").to_owned()],
            max_nodes: 1000,
            ..Walk::default()
        };
        for edge in storage.walk(walk).await?.edges {
            storage.delete_edge(&edge.key).await?;
        }
    }
    for key in &gone {
        storage.delete_node(key).await?;
    }
    Ok(())
}

/// Who concluded something, when and how, as the storage asks of a conclusion.
pub(crate) fn provenance(at: &str, method: &str, model: Option<&str>) -> Value {
    let mut out = json!({
        "produced_by": {"subject_id": EXTRACTOR, "subject_type": "automation"},
        "produced_at": at,
        "method": method,
    });
    if let Some(model) = model {
        out["model"] = json!(model);
    }
    out
}

/// A run's name in the keys it writes: a deleted key cannot be written again.
pub(crate) fn run_of(at: &str) -> String {
    at.replace(['-', ':'], "")
}

type Edges = HashMap<String, Vec<NewEdge>>;

fn rows(found: Found, scope: &str, sections: &Sections, registry: &Registry) -> (Vec<Row>, Edges) {
    let run = run_of(found.at);
    let (mut nodes, mut edges) = (Vec::new(), Edges::new());
    for f in found.findings {
        let key = format!("finding:{}:{run}", f.fingerprint);
        let method = match f.model {
            Some(_) => format!("llm-judge:{}", f.rule),
            None => "deterministic".to_owned(),
        };
        let provenance = provenance(found.at, &method, f.model.as_deref());
        let payload = fields(json!({
            "scope": scope,
            "gear": f.place.as_deref().filter(|p| !p.is_empty()).unwrap_or(found.label),
            "revision": found.revision,
            "rule": f.rule,
            "verdict": "FAIL",
            "subject": first_chars(&f.subject, 1000),
            "explanation": first_chars(&f.message, 4000),
            "fingerprint": f.fingerprint,
            "gate": f.gate,
            "title": registry.title(&f.rule),
            "source": f.source(),
            "provenance": provenance,
        }));
        for (i, l) in f.locations.iter().enumerate() {
            let role = match u8::try_from(i) {
                _ if f.locations.len() == 1 => "at".to_owned(),
                Ok(i @ 0..26) => format!("side_{}", char::from(b'a' + i)),
                _ => format!("side_{}", i + 1),
            };
            edges.entry(key.clone()).or_default().push(NewEdge {
                type_id: ontology().edge("finding_cites").to_owned(),
                src: key.clone(),
                dst: sections.at(&l.path, l.first_line),
                // one section may hold several of the places
                discriminator: Some(format!("{run}:{role}")),
                payload: fields(json!({
                    "role": role,
                    "path": l.path,
                    "lines": format!("{}-{}", l.first_line, l.last_line),
                    "quote": first_chars(l.quote.as_deref().unwrap_or(""), 1000),
                    "revision": found.revision,
                    "provenance": provenance,
                })),
            });
        }
        nodes.push(Row {
            key,
            type_id: ontology().node("finding").to_owned(),
            name: Some(first_chars(&format!("{}: {}", f.rule, f.subject), 1024).to_owned()),
            payload,
        });
    }
    (nodes, edges)
}

/// Each document's sections by their first line, and the files of code.
pub(crate) struct Sections<'v> {
    of: HashMap<&'v str, BTreeMap<usize, &'v str>>,
    code: HashMap<&'v str, &'v str>,
}

impl<'v> Sections<'v> {
    pub fn of(view: &'v GraphView) -> Self {
        let mut out: HashMap<_, BTreeMap<_, _>> = HashMap::new();
        for (key, node) in view.nodes.iter().filter(|(_, n)| n.node_type == "section") {
            let p: &Payload = &node.payload;
            let line = number(p, "line").unwrap_or(0);
            out.entry(text(p, "path"))
                .or_default()
                .insert(line, key.as_str());
        }
        let code = view
            .nodes
            .iter()
            .filter(|(_, n)| n.node_type == "code_file");
        Self {
            of: out,
            code: code
                .map(|(k, n)| (text(&n.payload, "path"), k.as_str()))
                .collect(),
        }
    }

    /// The section a line stands in, or the document or the file of code.
    pub fn at(&self, path: &str, line: usize) -> String {
        if let Some(key) = self.code.get(path) {
            return (*key).to_owned();
        }
        let sections = self.of.get(path);
        let held = sections.and_then(|s| s.range(..=line).next_back());
        held.map_or_else(|| format!("doc:{path}"), |(_, key)| (*key).to_owned())
    }
}
