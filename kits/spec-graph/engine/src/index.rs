//! Writing a repository's graph and its findings to the storage.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::graph::{GraphView, Node, Payload, number, text};
use crate::ontology::{ANY_NODE, PHANTOM, name, ontology};
use crate::project::{EXTRACTOR, fields};
use crate::rules::{Finding, Registry};
use crate::storage::{Batch, Direction, Link, NewEdge, Replace, Row, Storage, StorageError, Walk};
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
    let parts = divided(&format!("{PLACE}{place}"), graph);
    // all the nodes before any edge: one may end in another part. The parts then
    // have nothing to embed.
    for (_, part) in &parts {
        put_nodes(storage, part).await?;
    }
    for (scope, part) in parts {
        write(storage, scope, part, generation).await?;
    }
    Ok(())
}

/// Nodes and edges written as one: the storage gives a request ten seconds, takes
/// so many at once, and writes a scope whole or not at all.
const PART: usize = 1000;
const PART_EDGES: usize = 4000;

/// A graph in the parts it is written in, each with its scope: `<scope>`, or
/// `<scope>#<part>/<parts>`.
pub(crate) fn divided(scope: &str, graph: GraphView) -> Vec<(String, GraphView)> {
    let scopes = parts(scope, &graph);
    let part = |key: &str| part_of(key, scopes.len());
    let mut each: Vec<GraphView> = scopes.iter().map(|_| GraphView::default()).collect();
    for (key, mut node) in graph.nodes {
        let at = part(&key);
        node.payload.insert("scope".to_owned(), json!(scopes[at]));
        each[at].nodes.insert(key, node);
    }
    for edge in graph.edges {
        each[part(&edge.src)].edges.push(edge);
    }
    scopes.into_iter().zip(each).collect()
}

fn parts(scope: &str, graph: &GraphView) -> Vec<String> {
    let (nodes, edges) = (graph.nodes.len(), graph.edges.len());
    // powers of two, so that a graph that grows is rarely divided anew
    let of = nodes.div_ceil(PART).max(edges.div_ceil(PART_EDGES));
    let of = of.next_power_of_two();
    let part = |i| match of {
        1 => scope.to_owned(),
        _ => format!("{scope}#{i}/{of}"),
    };
    (0..of).map(part).collect()
}

/// The part a node is in, with the edges from it. Only the key decides: the
/// storage does not let an edge pass from one scope to another.
fn part_of(key: &str, of: usize) -> usize {
    let digest = Sha1::digest(key);
    // `of` is a power of two far below 2^16
    usize::from(u16::from_be_bytes([digest[0], digest[1]])) % of
}

const PLACE: &str = "gear:";

/// The scopes that hold the graphs of these places.
fn scopes_of(places: &[(String, GraphView)]) -> Vec<String> {
    places
        .iter()
        .flat_map(|(place, graph)| parts(&format!("{PLACE}{place}"), graph))
        .collect()
}

/// Writes a graph's nodes alone, by chunks.
pub(crate) async fn put_nodes<S: Storage>(
    storage: &S,
    graph: &GraphView,
) -> Result<(), StorageError> {
    let nodes = graph.nodes.iter();
    let nodes: Vec<Row> = nodes.map(|(k, n)| row(k.clone(), n.clone())).collect();
    in_chunks(storage, &nodes, |_| Vec::new()).await
}

fn row(key: String, node: Node) -> Row {
    Row {
        key,
        type_id: ontology().node(&node.node_type).to_owned(),
        name: node.name,
        payload: node.payload,
    }
}

/// Replaces what the storage holds of a scope, its nodes already there.
pub(crate) async fn write<S: Storage>(
    storage: &S,
    scope: String,
    graph: GraphView,
    generation: i64,
) -> Result<(), StorageError> {
    let edges = graph.edges.into_iter().map(|e| NewEdge {
        type_id: ontology().edge(&e.edge_type).to_owned(),
        src: e.src,
        dst: e.dst,
        discriminator: e.discriminator,
        payload: e.payload,
    });
    let batch = Batch {
        nodes: graph.nodes.into_iter().map(|(k, n)| row(k, n)).collect(),
        edges: edges.collect(),
        replace: Some(Replace { scope, generation }),
    };
    storage.write(batch).await
}

/// Where nodes go to be removed.
const LEAVING: &str = "leaving";

/// Before the places of a project are written: takes away what the storage would
/// refuse them for. It does not let an edge pass from one place to another, a
/// node change its type, nor an edge end at a type it is not for: an id a work
/// item covers as a requirement may get defined by a design, or lose its
/// definition. Gives the scopes the places are written in, for [`clear_others`].
///
/// # Errors
/// The storage's.
pub async fn make_way<S: Storage>(
    storage: &S,
    places: &[(String, GraphView)],
    generation: i64,
) -> Result<Vec<String>, StorageError> {
    let kept = scopes_of(places);
    clear_others(storage, &kept, generation).await?;

    let types = ontology();
    let (mut defined, mut named) = (HashMap::new(), HashSet::new());
    let mut stays = HashSet::new();
    for (_, graph) in places {
        for (key, node) in &graph.nodes {
            defined.insert(key.as_str(), types.node(&node.node_type));
        }
        for e in &graph.edges {
            let (src, dst) = (e.src.as_str(), e.dst.as_str());
            named.extend([src, dst]);
            stays.insert((types.edge(&e.edge_type), src, dst));
        }
    }
    let (mut undefined, mut leaving) = (Vec::new(), Vec::new());
    for mut row in storage.nodes(ANY_NODE).await? {
        let now = defined.get(row.key.as_str());
        if name(&row.type_id) == PHANTOM {
            undefined.extend(now.map(|_| row.key));
        } else if text(&row.payload, "scope").starts_with(PLACE)
            && now.map_or(named.contains(row.key.as_str()), |t| *t != row.type_id)
        {
            row.payload.insert("scope".to_owned(), json!(LEAVING));
            leaving.push(row);
        }
    }

    for link in links_at(storage, &undefined).await? {
        // the models' conclusions stay: they are analysis edges
        let stated = link.type_id.contains("static_edge");
        let key = (link.type_id.as_str(), link.src.as_str(), link.dst.as_str());
        if stated && !stays.contains(&key) {
            storage.delete_edge(&link.key).await?;
        }
    }
    if leaving.is_empty() {
        return Ok(kept);
    }
    // but for what they say of a node that is no more: it would hold the node
    let keys: Vec<String> = leaving.iter().map(|r| r.key.clone()).collect();
    for link in links_at(storage, &keys).await? {
        storage.delete_edge(&link.key).await?;
    }
    in_chunks(storage, &leaving, |_| Vec::new()).await?;
    write(
        storage,
        LEAVING.to_owned(),
        GraphView::default(),
        generation,
    )
    .await?;
    Ok(kept)
}

/// This graph's edges at nodes, each once.
async fn links_at<S: Storage>(storage: &S, keys: &[String]) -> Result<Vec<Link>, StorageError> {
    let ours: Vec<String> = ontology().edges.values().map(|t| t.id.clone()).collect();
    let mut out = BTreeMap::new();
    for seeds in keys.chunks(SEEDS) {
        let walk = Walk {
            seeds: seeds.to_vec(),
            depth: 1,
            edge_types: ours.clone(),
            max_nodes: 5000,
            ..Walk::default()
        };
        let found = storage.walk(walk).await?.edges;
        out.extend(found.into_iter().map(|l| (l.key.clone(), l)));
    }
    Ok(out.into_values().collect())
}

/// Empties the scopes of places that are not `kept`: a project may have been
/// indexed with other documents before, or in fewer parts. A node a finding is
/// about stays, so this goes again once the findings are replaced.
///
/// # Errors
/// The storage's.
pub async fn clear_others<S: Storage>(
    storage: &S,
    kept: &[String],
    generation: i64,
) -> Result<(), StorageError> {
    let mut rows = storage.nodes(ANY_NODE).await?;
    rows.retain(|r| text(&r.payload, "scope").starts_with(PLACE));
    clear(storage, &rows, kept, generation).await
}

/// Empties the scopes these nodes are in, but for those `kept`.
pub(crate) async fn clear<S: Storage>(
    storage: &S,
    rows: &[Row],
    kept: &[String],
    generation: i64,
) -> Result<(), StorageError> {
    let mut others = BTreeSet::new();
    for row in rows {
        let scope = text(&row.payload, "scope");
        if scope.is_empty() || kept.iter().any(|k| k == scope) {
            continue;
        }
        // a part may hold edges only, so its nodes do not tell of it
        match scope.rsplit_once('#').zip(scope.rsplit_once('/')) {
            Some(((whole, _), (_, of))) if of.parse::<usize>().is_ok() => {
                let of = of.parse().unwrap_or(0);
                others.extend((0..of).map(|i: usize| format!("{whole}#{i}/{of}")));
            }
            _ => _ = others.insert(scope.to_owned()),
        }
    }
    for scope in others {
        write(storage, scope, GraphView::default(), generation).await?;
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
