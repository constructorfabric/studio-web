//! What the models found, as nodes and edges of the graph.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use super::facts::{self, EXTRACTION, Fact};
use super::pairs::folded;
use super::realization::{self, Realized};
use super::{JobError, Model, Texts, step};
use crate::graph::{Edge, GraphView, Node, number, text};
use crate::index::{Sections, clear, divided, provenance, put_nodes, run_of, write};
use crate::ontology::ontology;
use crate::project::{Repository, fields};
use crate::rules::Scope;
use crate::storage::{Batch, Direction, NewEdge, Storage, StorageError};
use crate::stored::links;
use crate::text::first_chars;

const EDGES: usize = 200;

/// What an extraction read and kept.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extraction {
    pub documents: usize,
    pub pieces: usize,
    pub facts: usize,
    /// Facts dropped: their words are not in the text.
    pub dropped: usize,
    /// Pieces the model gave no readable answer about.
    pub unread: usize,
}

impl Extraction {
    fn add(&mut self, e: &facts::Extracted) {
        self.documents += e.documents;
        self.pieces += e.pieces;
        self.facts += e.facts.len();
        self.dropped += e.dropped;
        self.unread += e.unread;
    }
}

/// Extracts the facts of a scope's documents and puts them in the storage in
/// place of those it holds. `graph`: the documents' own, already indexed.
///
/// # Errors
/// The job was stopped, a file cannot be read, or the storage's.
pub async fn index_facts<M: Model, S: Storage>(
    m: &M,
    storage: &S,
    repository: &dyn Repository,
    scope: &Scope,
    graph: &GraphView,
    generation: i64,
) -> Result<Extraction, JobError> {
    let texts = Texts::of(repository);
    let mut out = Extraction::default();
    let mut parts = Vec::new();
    for place in scope.places() {
        let found = facts::extract(m, &texts, &place).await?;
        out.add(&found);
        let layer = layer(&found.facts, &place.name, graph, repository, &found.model);
        // `concepts:` sorts before `facts:`: a fact ends at a concept already there
        for (scope, part) in by_scope(layer, &place.name) {
            parts.extend(divided(&scope, part));
        }
    }
    // a project may have been read with other documents before, or in other parts;
    // they go first, as an edge is one scope's and its nodes tell of it
    let mut rows = storage.nodes(ontology().node("fact")).await?;
    rows.extend(storage.nodes(ontology().node("concept")).await?);
    let kept: Vec<String> = parts.iter().map(|(scope, _)| scope.clone()).collect();
    clear(storage, &rows, &kept, generation).await?;
    // each part twice: its nodes, then the whole with nothing left to embed
    let (n, of) = (parts.len(), 2 * parts.len());
    for (i, (_, part)) in parts.iter().enumerate() {
        step(m, "graph", i, of).await?;
        put_nodes(storage, part).await?;
    }
    for (i, (scope, part)) in parts.into_iter().enumerate() {
        step(m, "graph", n + i, of).await?;
        write(storage, scope, part, generation).await?;
    }
    Ok(out)
}

/// A layer by its scopes: its concepts, and the facts of each document.
fn by_scope(layer: GraphView, place: &str) -> BTreeMap<String, GraphView> {
    let concepts = format!("concepts:{place}");
    let mut scopes = HashMap::new();
    let mut out: BTreeMap<String, GraphView> = BTreeMap::new();
    for (key, node) in layer.nodes {
        let scope = if node.node_type == "fact" {
            format!("facts:{place}:{}", text(&node.payload, "path"))
        } else {
            concepts.clone()
        };
        scopes.insert(key.clone(), scope.clone());
        out.entry(scope).or_default().nodes.insert(key, node);
    }
    for edge in layer.edges {
        let scope = scopes.get(&edge.src).unwrap_or(&concepts).clone();
        out.entry(scope).or_default().edges.push(edge);
    }
    out
}

/// Extracts and embeds the facts of a scope's documents, so that a review
/// asks only about what its change touched.
///
/// # Errors
/// The job was stopped, or a file cannot be read.
pub async fn prepare<M: Model>(
    m: &M,
    repository: &dyn Repository,
    scope: &Scope,
) -> Result<Extraction, JobError> {
    let texts = Texts::of(repository);
    let mut out = Extraction::default();
    for place in scope.places() {
        let found = facts::extract(m, &texts, &place).await?;
        out.add(&found);
        step(m, "embeddings", 0, 0).await?;
        m.vectors(super::pairs::texts_of(&found.facts)).await?;
    }
    Ok(out)
}

struct Concept<'f> {
    name: &'f str,
    facts: usize,
    aspects: BTreeMap<String, usize>,
}

/// The facts of a place as a graph: each fact stated in its section and about
/// a concept, and the sections whose headings name one.
pub(super) fn layer(
    facts: &[Fact],
    place: &str,
    graph: &GraphView,
    repository: &dyn Repository,
    model: &str,
) -> GraphView {
    let sections = Sections::of(graph);
    let mut provenance = provenance(repository.time(), "llm-extract", Some(model));
    provenance["produced_by"]["subject_id"] = json!(format!("spec-graph/{EXTRACTION}"));
    let base = fields(json!({
        "scope": format!("facts:{place}"), "gear": place, "revision": repository.revision(),
        "provenance": provenance,
    }));
    let node = |kind: &str, name: String, says: Value| {
        let mut payload = base.clone();
        payload.extend(fields(says));
        Node {
            node_type: kind.to_owned(),
            name: Some(name),
            payload,
        }
    };
    let edge = |kind: &str, src: &str, dst: &str, says: Value| Edge {
        edge_type: kind.to_owned(),
        src: src.to_owned(),
        dst: dst.to_owned(),
        discriminator: None,
        payload: fields(says),
    };
    let mut out = GraphView::default();
    let mut concepts: BTreeMap<String, Concept<'_>> = BTreeMap::new();
    for f in facts {
        let key = key(f);
        if out.nodes.contains_key(&key) {
            continue;
        }
        let (subject, aspect) = (folded(&f.subject), folded(&f.aspect));
        let concept = format!("concept:{place}:{subject}");
        let lines = json!({"path": f.path, "line_start": f.first_line, "line_end": f.last_line});
        let at = sections.at(&f.path, f.first_line);
        out.edges.push(edge("stated_in", &key, &at, lines));
        let about = json!({"aspect": first_chars(&f.aspect, 300)});
        out.edges.push(edge("about", &key, &concept, about));
        let name = format!("{} / {}", f.subject, f.aspect);
        let says = json!({
            "path": f.path, "line_start": f.first_line, "line_end": f.last_line, "kind": f.kind,
            "subject": first_chars(&f.subject, 300), "aspect": first_chars(&f.aspect, 300),
            "value": first_chars(&f.value, 500), "status": f.status,
            "quote": first_chars(&f.quote, 600), "slot": format!("{subject} / {aspect}"),
            "concept": concept,
        });
        out.nodes
            .insert(key, node("fact", first_chars(&name, 200).to_owned(), says));
        let c = concepts.entry(subject).or_insert_with(|| Concept {
            name: &f.subject,
            facts: 0,
            aspects: BTreeMap::new(),
        });
        c.facts += 1;
        *c.aspects.entry(aspect).or_default() += 1;
    }
    let paths: HashSet<&str> = facts.iter().map(|f| f.path.as_str()).collect();
    let headings = graph.nodes.iter().filter(|(_, n)| n.node_type == "section");
    for (key, n) in headings {
        let (path, title) = (text(&n.payload, "path"), text(&n.payload, "title"));
        let line = number(&n.payload, "line").filter(|_| paths.contains(path));
        let Some(line) = line else { continue };
        for name in names_in(title, &concepts) {
            let says = json!({"path": path, "line_start": line, "title": first_chars(title, 300)});
            let concept = format!("concept:{place}:{name}");
            out.edges.push(edge("names", key, &concept, says));
        }
    }
    for (subject, c) in concepts {
        let mut aspects: Vec<(String, usize)> = c.aspects.into_iter().collect();
        aspects.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let aspects: Vec<String> = aspects.into_iter().take(20).map(|(a, _)| a).collect();
        let name = first_chars(c.name, 300);
        let says = json!({"name": name, "facts": c.facts, "aspects": aspects});
        let node = node("concept", first_chars(name, 200).to_owned(), says);
        out.nodes.insert(format!("concept:{place}:{subject}"), node);
    }
    out
}

/// The concepts a heading names: any run of its words that is one's name.
fn names_in(title: &str, concepts: &BTreeMap<String, Concept<'_>>) -> HashSet<String> {
    const SHORTEST: usize = 4;
    let title = folded(title);
    let words: Vec<&str> = title.split(' ').collect();
    let runs = (0..words.len()).flat_map(|a| (a..words.len()).map(move |b| (a, b)));
    runs.map(|(a, b)| words[a..=b].join(" "))
        .filter(|name| name.chars().count() >= SHORTEST && concepts.contains_key(name))
        .collect()
}

fn key(f: &Fact) -> String {
    let said = format!("{}|{}|{}|{}", f.subject, f.aspect, f.value, f.status.word());
    let hash = Sha1::digest(said);
    let hash: String = hash.iter().take(5).map(|b| format!("{b:02x}")).collect();
    format!("fact:{}:{}-{}:{hash}", f.path, f.first_line, f.last_line)
}

/// Puts the answers about requirements in the storage in place of the earlier
/// ones; one without an answer this time keeps what it had. `at`: when the run
/// was. `graph`: the one asked about.
///
/// # Errors
/// The storage's.
pub async fn keep_realization<S: Storage>(
    storage: &S,
    found: &Realized,
    graph: &GraphView,
    revision: &str,
    at: &str,
) -> Result<(), StorageError> {
    let mut edges = Vec::new();
    for j in &found.judgments {
        let says = json!({
            "realized": if j.realized { "yes" } else { "no" }, "quote": j.quote, "tier": j.model,
            "prompt": realization::VERSION, "revision": revision, "context": "graph",
            "path": j.path, "lines": j.lines.join(","),
            "provenance": provenance(at, "llm-judge:realization", Some(&j.model)),
        });
        let of_design = [format!("doc:{}", j.path)];
        let from = if j.realized {
            &j.elements[..]
        } else {
            &of_design
        };
        let edge = |src: &String| conclusion("judged_realizes", src, &j.requirement, &says, at);
        edges.extend(from.iter().map(edge));
    }
    let left = found.unanswered().into_iter().collect();
    conclude(storage, "judged_realizes", edges, graph, &left).await
}

fn conclusion(kind: &str, src: &str, dst: &str, says: &Value, at: &str) -> NewEdge {
    NewEdge {
        type_id: ontology().edge(kind).to_owned(),
        src: src.to_owned(),
        dst: dst.to_owned(),
        discriminator: Some(run_of(at)),
        payload: fields(says.clone()),
    }
}

/// Writes a run's conclusions, then removes the earlier ones about the
/// requirements of `graph`, but for those `left` as they were.
async fn conclude<S: Storage>(
    storage: &S,
    kind: &str,
    edges: Vec<NewEdge>,
    graph: &GraphView,
    left: &HashSet<&str>,
) -> Result<(), StorageError> {
    let requirements = graph
        .nodes
        .iter()
        .filter(|(_, n)| n.node_type == "requirement");
    let keys: Vec<String> = requirements
        .map(|(k, _)| k.clone())
        .filter(|k| !left.contains(k.as_str()))
        .collect();
    let earlier = links(storage, &keys, &[kind], Direction::Either).await?;
    for part in edges.chunks(EDGES) {
        let batch = Batch {
            edges: part.to_vec(),
            ..Batch::default()
        };
        storage.write(batch).await?;
    }
    let gone: HashMap<String, ()> = earlier.into_iter().map(|l| (l.key, ())).collect();
    for key in gone.into_keys() {
        storage.delete_edge(&key).await?;
    }
    Ok(())
}
