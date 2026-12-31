//! A repository at one commit as a graph: its documents, their sections and
//! links, the items the traceability markup defines and how they relate, and
//! the code that carries their markers.
//!
//! The same commit and profile give the same graph.

pub(crate) mod records;
mod units;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde_json::{Value, json};

use crate::graph::{DOCUMENT_KINDS, Edge, GraphView, Node, Payload, document_path};
use crate::profile::{Globs, Profile};
use crate::text::document::{Document, Heading, files_in_code, resolve};
use crate::text::ids::{Definition, DocumentIds, IdGrammar};
use crate::text::labels::{labels, linked_documents, uses};
use crate::text::{beside, captures, first_chars, folder, group, lines, regex};

/// Written into each node's provenance.
pub(crate) const EXTRACTOR: &str = concat!("spec-graph-engine/", env!("CARGO_PKG_VERSION"));
/// Characters of an item's text kept.
const ITEM_TEXT: usize = 1500;

static DEPENDS_ON: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\*\*Depends On\*\*"));
static MARKUP: LazyLock<Regex> = LazyLock::new(|| regex(r"`|\*\*|\[[x ]\]"));
static NUMBERING: LazyLock<Regex> = LazyLock::new(|| regex(r"^[\d.]+\s+"));

/// A repository at one commit.
pub trait Repository {
    /// The commit's hash.
    fn revision(&self) -> &str;
    /// When it was made: `2026-12-23T09:00:00Z`.
    fn time(&self) -> &str;
    /// Every file, as a path from the root.
    fn files(&self) -> Vec<String>;
    /// A file's bytes.
    ///
    /// # Errors
    /// It cannot be read.
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>>;
}

/// The part of a repository one graph is of.
#[derive(Debug, Clone)]
pub struct Place {
    /// What its nodes are filed under: a gear (`system/oagw`) or a project.
    pub name: String,
    /// Its code: a folder, or empty for the whole repository.
    pub folder: String,
    /// The folders of its documents.
    pub documents: Vec<String>,
    /// Folders in it that are places of their own.
    pub others: Vec<String>,
}

impl Place {
    /// A gear's folder, with its documents in `docs/`.
    #[must_use]
    pub fn gear(folder: &str) -> Self {
        Self {
            name: folder.strip_prefix("gears/").unwrap_or(folder).to_owned(),
            folder: folder.to_owned(),
            documents: vec![format!("{folder}/docs")],
            others: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum ProjectError {
    /// The profile was not checked: [`Profile::resolve`] reports these.
    Pattern(Box<fancy_regex::Error>),
    Read {
        path: String,
        error: std::io::Error,
    },
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pattern(e) => write!(f, "the profile's pattern cannot be read: {e}"),
            Self::Read { path, error } => write!(f, "{path}: {error}"),
        }
    }
}

impl std::error::Error for ProjectError {}

impl From<Box<fancy_regex::Error>> for ProjectError {
    fn from(e: Box<fancy_regex::Error>) -> Self {
        Self::Pattern(e)
    }
}

#[derive(Debug, Default)]
pub struct Projection {
    pub nodes: BTreeMap<String, Node>,
    edges: BTreeMap<EdgeKey, Payload>,
    /// What the markup says that the graph could not take, with its place.
    pub warnings: Vec<String>,
}

/// Type, ends, discriminator.
type EdgeKey = (String, String, String, Option<String>);

impl Projection {
    /// The view over several places of one repository.
    #[must_use]
    pub fn view(parts: Vec<Self>) -> GraphView {
        let mut view = GraphView::default();
        for part in parts {
            view.nodes.extend(part.nodes);
            view.edges.extend(part.edges.into_iter().map(
                |((edge_type, src, dst, discriminator), payload)| Edge {
                    edge_type,
                    src,
                    dst,
                    discriminator,
                    payload,
                },
            ));
        }
        let key = |e: &Edge| {
            (
                e.edge_type.clone(),
                e.src.clone(),
                e.dst.clone(),
                e.discriminator.clone(),
            )
        };
        view.edges.sort_by_cached_key(key);
        view
    }

    /// False if the key is taken: the first node of a key stays.
    fn node(&mut self, key: &str, node_type: &str, name: &str, payload: Payload) -> bool {
        if self.nodes.contains_key(key) {
            return false;
        }
        let name = if name.is_empty() { key } else { name };
        let node = Node {
            node_type: node_type.to_owned(),
            name: Some(first_chars(name, 1024).to_owned()),
            payload,
        };
        self.nodes.insert(key.to_owned(), node);
        true
    }

    fn edge(&mut self, edge_type: &str, src: &str, dst: &str, payload: Value) {
        self.edge_at(edge_type, src, dst, None, payload);
    }

    /// Of repeated edges the first stays, and takes the others' lines and ticks.
    fn edge_at(
        &mut self,
        edge_type: &str,
        src: &str,
        dst: &str,
        at: Option<String>,
        payload: Value,
    ) {
        let payload = fields(payload);
        let key = (edge_type.to_owned(), src.to_owned(), dst.to_owned(), at);
        let Some(known) = self.edges.get_mut(&key) else {
            self.edges.insert(key, payload);
            return;
        };
        if let Some(new) = payload.get("lines").and_then(Value::as_array) {
            let old = known.get("lines").and_then(Value::as_array);
            let all: BTreeSet<u64> = old
                .into_iter()
                .flatten()
                .chain(new)
                .filter_map(Value::as_u64)
                .collect();
            known.insert("lines".to_owned(), json!(all));
        }
        for flag in ["checked", "task"] {
            if payload.get(flag) == Some(&Value::Bool(true)) {
                known.insert(flag.to_owned(), Value::Bool(true));
            }
        }
    }
}

pub(crate) fn fields(v: Value) -> Payload {
    match v {
        Value::Object(fields) => fields,
        _ => Payload::new(),
    }
}

/// The relation an item states by naming another in its block, by their
/// types; `true` where it runs from the named one.
fn relation(owner: &str, named: &str) -> Option<(&'static str, bool)> {
    Some(match (owner, named) {
        ("design_element", "requirement") => ("realizes", false),
        ("requirement", "design_element") => ("realizes", true),
        ("requirement", "actor") => ("involves", false),
        ("decision", "design_element") => ("materialized_by", false),
        ("design_element", "decision") => ("materialized_by", true),
        ("decision", "requirement") => ("addresses", false),
        ("requirement", "decision") => ("addresses", true),
        ("work_item" | "behavior", "requirement") => ("covers", false),
        _ => return None,
    })
}

/// The graphs of several places that may name each other's ids.
///
/// # Errors
/// See [`project`].
pub fn project_all(
    repository: &dyn Repository,
    places: &[Place],
    profile: &Profile,
    markup: bool,
) -> Result<Vec<Projection>, ProjectError> {
    let mut known = HashMap::new();
    if places.len() > 1 && markup {
        for place in places {
            for (key, node) in project(repository, place, profile, markup, &HashMap::new())?.nodes {
                if node.payload.contains_key("cpt_id") {
                    known.insert(key, node.node_type);
                }
            }
        }
    }
    places
        .iter()
        .map(|p| project(repository, p, profile, markup, &known))
        .collect()
}

/// The graph of one place.
///
/// `markup`: read the traceability markup too; without it, documents, sections
/// and links only. `elsewhere`: the types of the ids other places define, so a
/// relation to one of them is of the right type.
///
/// # Errors
/// A file cannot be read, or the profile holds an unreadable pattern.
pub fn project(
    repository: &dyn Repository,
    place: &Place,
    profile: &Profile,
    markup: bool,
    elsewhere: &HashMap<String, String>,
) -> Result<Projection, ProjectError> {
    let all: BTreeSet<String> = repository.files().into_iter().collect();
    let under = |folder: &String| format!("{}/", folder.trim_end_matches('/'));
    let roots: Vec<String> = place.documents.iter().map(under).collect();
    let others: Vec<String> = place.others.iter().map(under).collect();
    let documented = |f: &str| roots.iter().any(|r| f.starts_with(r));
    let code_root = match place.folder.trim_end_matches('/') {
        "" | "." => String::new(),
        folder => format!("{folder}/"),
    };
    let files: Vec<&str> = all
        .iter()
        .map(String::as_str)
        .filter(|f| {
            let own = f.starts_with(&code_root) && !others.iter().any(|o| f.starts_with(o));
            own || documented(f)
        })
        .collect();
    let mut folders = HashSet::new();
    for file in &all {
        let mut at = folder(file);
        while !at.is_empty() && folders.insert(at) {
            at = folder(at);
        }
    }
    let documents: BTreeSet<&str> = files
        .iter()
        .copied()
        .filter(|f| documented(f) && is_markdown(f))
        .collect();
    let mut texts = BTreeMap::new();
    for path in &documents {
        texts.insert(*path, read(repository, path)?);
    }
    let projector = Projector {
        repository,
        place,
        profile,
        markup,
        roots: &roots,
        code_root: &code_root,
        all: &all,
        folders,
        documents,
        ids: IdGrammar::new(&profile.ids.pattern)?,
        kinds: profile
            .documents
            .kinds
            .iter()
            .map(|k| (Globs::new(&k.globs), k))
            .collect(),
        withdrawn: StatusWords::new(profile.words("withdrawn"))?,
        deferred: StatusWords::new(profile.words("deferred"))?,
        types: elsewhere.clone(),
        out: Projection::default(),
    };
    projector.run(&files, &texts)
}

/// A file's text; what is not UTF-8 in it is replaced.
fn read(repository: &dyn Repository, path: &str) -> Result<String, ProjectError> {
    match repository.read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) => Err(ProjectError::Read {
            path: path.to_owned(),
            error,
        }),
    }
}

fn is_markdown(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e == "md")
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A requirement's status in its own words: `(superseded)` at the end of its
/// heading, or a block that opens with `> **Withdrawn.** …`.
struct StatusWords {
    in_heading: Regex,
    in_text: Regex,
}

impl StatusWords {
    fn new(words: &[String]) -> Result<Self, ProjectError> {
        let words: Vec<_> = words
            .iter()
            .map(|w| fancy_regex::escape(w).into_owned())
            .collect();
        let words = if words.is_empty() {
            "(?!x)x".to_owned()
        } else {
            words.join("|")
        };
        let compile = |p: String| Regex::new(&p).map_err(Box::new);
        Ok(Self {
            in_heading: compile(format!(r"(?i)\((?P<word>{words})\b[^)]*\)\s*$"))?,
            in_text: compile(format!(r"(?i)^[>\s]*(?P<word>{words})\b\s*[.:(—-]"))?,
        })
    }

    fn said(&self, heading: &str, text: &str) -> Option<String> {
        let m = captures(&self.in_heading, heading).or_else(|| captures(&self.in_text, text))?;
        group(&m, "word").map(str::to_lowercase)
    }
}

/// A document whose markup is read.
struct Marked<'t> {
    path: &'t str,
    kind: String,
    text: &'t str,
    ids: DocumentIds,
}

struct Projector<'a> {
    repository: &'a dyn Repository,
    place: &'a Place,
    profile: &'a Profile,
    markup: bool,
    /// The folders of the documents, each with its `/`.
    roots: &'a [String],
    code_root: &'a str,
    all: &'a BTreeSet<String>,
    folders: HashSet<&'a str>,
    documents: BTreeSet<&'a str>,
    ids: IdGrammar,
    kinds: Vec<(Globs, &'a crate::profile::DocumentKind)>,
    withdrawn: StatusWords,
    deferred: StatusWords,
    /// The type of every id defined here or elsewhere.
    types: HashMap<String, String>,
    out: Projection,
}

impl Projector<'_> {
    fn run(
        mut self,
        files: &[&str],
        texts: &BTreeMap<&str, String>,
    ) -> Result<Projection, ProjectError> {
        self.outside_entries(files)?;
        let mut marked = Vec::new();
        for (path, text) in texts {
            marked.extend(self.document(path, text));
        }
        for m in &marked {
            self.steps(m);
            self.references(m);
        }
        self.labels(&marked)?;
        self.demote_indexes();
        self.supersessions(texts)?;
        if self.markup {
            self.code(files)?;
        }
        self.place_documents();
        Ok(self.out)
    }

    /// A node's fields: `says`, and where it comes from.
    fn payload(&self, says: Value) -> Payload {
        let mut p = fields(json!({
            "scope": format!("gear:{}", self.place.name),
            "gear": self.place.name,
            "revision": self.repository.revision(),
            "provenance": {
                "produced_by": {"subject_id": EXTRACTOR, "subject_type": "automation"},
                "produced_at": self.repository.time(),
                "method": "deterministic",
            },
        }));
        p.extend(fields(says));
        p
    }

    // -- documents --------------------------------------------------------------------

    /// A document's path in its folder of documents; `None` outside them.
    fn below<'p>(&self, path: &'p str) -> Option<&'p str> {
        self.roots.iter().find_map(|r| path.strip_prefix(r))
    }

    /// A README outside the documents that links into them is where a reader
    /// starts: it is kept with those links and its headings.
    fn outside_entries(&mut self, files: &[&str]) -> Result<(), ProjectError> {
        let names = &self.profile.documents.outside_entries;
        for path in files {
            let name = base_name(path).to_lowercase();
            if self.below(path).is_some() || !names.iter().any(|n| n.to_lowercase() == name) {
                continue;
            }
            let text = read(self.repository, path)?;
            let mut doc = Document::read(&text);
            doc.links.retain(|l| {
                resolve(path, &l.target).is_some_and(|(to, _)| self.documents.contains(to.as_str()))
            });
            if doc.links.is_empty() {
                continue;
            }
            let payload = self.document_payload(path, "OTHER", &doc);
            let title = payload
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(path)
                .to_owned();
            self.out
                .node(&format!("doc:{path}"), "document", &title, payload);
            self.sections(path, "OTHER", &doc);
            self.links(path, &text, &doc);
        }
        Ok(())
    }

    /// Adds a document, and gives back its markup where the rules read it.
    fn document<'t>(&mut self, path: &'t str, text: &'t str) -> Option<Marked<'t>> {
        let doc = Document::read(text);
        let below = self.below(path).unwrap_or(path);
        let named = self
            .kinds
            .iter()
            .find(|(globs, _)| globs.matches(below))
            .map(|(_, k)| *k);
        let declared = doc.front_matter.get("type").map(|t| t.to_uppercase());
        let kind = named
            .map(|k| k.role().to_owned())
            .or(declared)
            .filter(|k| k != "OTHER" && DOCUMENT_KINDS.contains(&k.as_str()));
        let shown = match (&kind, named) {
            (Some(kind), _) => kind.clone(),
            (None, Some(_)) => "OTHER".to_owned(),
            (None, None) => self.kind_by_folder(below, &doc),
        };
        let mut payload = self.document_payload(path, &shown, &doc);
        if let Some(k) = named.filter(|k| k.kind != k.role()) {
            payload.insert("kind_name".to_owned(), json!(k.kind));
        }
        self.sections(path, &shown, &doc);
        self.links(path, text, &doc);
        self.files_in_code(path, text, &doc);
        let title = payload
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(base_name(path))
            .to_owned();
        let key = format!("doc:{path}");
        let Some(kind) = kind.filter(|_| self.markup) else {
            self.out.node(&key, "document", &title, payload);
            return None;
        };
        let ids = self.ids.read_document(text);
        if let Some(title) = &ids.title {
            payload.insert("title".to_owned(), json!(title));
        }
        let status = doc.front_matter.get("status").filter(|s| !s.is_empty());
        if let Some(status) = status.filter(|_| kind == "ADR") {
            payload.insert("status".to_owned(), json!(status));
        }
        let title = ids.title.as_deref().unwrap_or(base_name(path));
        self.out.node(&key, "document", title, payload);
        for (id, line) in &ids.linked_definitions {
            self.out.warnings.push(format!(
                "{path}:{line}: definition in link form (`cfs` reports it): {id}"
            ));
        }
        for d in &ids.definitions {
            self.definition(path, &kind, d, &doc);
        }
        Some(Marked {
            path,
            kind,
            text,
            ids,
        })
    }

    /// The kind of a document no pattern names.
    fn kind_by_folder(&self, below: &str, doc: &Document) -> String {
        let docs = &self.profile.documents;
        let declared = doc.front_matter.get("type").map(|t| t.to_lowercase());
        let first = below.split('/').next().unwrap_or("").to_lowercase();
        declared
            .and_then(|t| docs.front_matter_types.get(&t))
            .or_else(|| docs.folder_kinds.get(&first))
            .map_or_else(|| "OTHER".to_owned(), Clone::clone)
    }

    fn document_payload(&self, path: &str, kind: &str, doc: &Document) -> Payload {
        let mut p = self.payload(json!({"doc_kind": kind, "path": path}));
        let front = |key: &str| doc.front_matter.get(key).filter(|v| !v.is_empty());
        let title = doc.headings.iter().find(|h| h.level == 1);
        for (field, value) in [
            (
                "title",
                title.map(|h| first_chars(&h.title, 300).to_owned()),
            ),
            ("declared_type", front("type").map(|t| t.to_lowercase())),
            ("status", front("status").map(|s| s.to_lowercase())),
            ("status_line", doc.status.clone()),
            ("superseded_by", front("superseded_by").cloned()),
        ] {
            if let Some(value) = value {
                p.insert(field.to_owned(), Value::String(value));
            }
        }
        p
    }

    fn sections(&mut self, path: &str, kind: &str, doc: &Document) {
        for h in &doc.headings {
            let key = section(path, h);
            let title = NUMBERING.replace(&h.title, "");
            let mut p = self.payload(json!({
                "path": path, "line": h.line, "doc_kind": kind, "level": h.level,
                "title": first_chars(title.trim(), 300), "anchor": h.anchor,
            }));
            if !h.text.is_empty() {
                p.insert("text".to_owned(), json!(h.text));
            }
            self.out
                .node(&key, "section", first_chars(&h.title, 200), p);
            self.out.edge(
                "has_section",
                &format!("doc:{path}"),
                &key,
                json!({"path": path, "line": h.line}),
            );
        }
        for anchor in &doc.anchors {
            let p = self.payload(json!({
                "path": path, "line": 0, "doc_kind": kind, "level": 0, "title": anchor, "anchor": anchor,
            }));
            self.out
                .node(&format!("sec:{path}#{anchor}"), "section", anchor, p);
        }
    }

    /// A link's `exists` tells one to a document outside this place from one to nothing.
    fn links(&mut self, path: &str, text: &str, doc: &Document) {
        let lines: Vec<&str> = lines(text).collect();
        for link in &doc.links {
            let Some((to, anchor)) = resolve(path, &link.target) else {
                continue;
            };
            let is_folder = self.folders.contains(to.as_str());
            let exists = is_folder || self.all.contains(&to);
            let dst = if !is_markdown(&to) {
                format!("path:{to}")
            } else if anchor.is_empty() {
                format!("doc:{to}")
            } else {
                format!("sec:{to}#{}", anchor.to_lowercase())
            };
            if exists && !is_markdown(&to) {
                let p = self.payload(json!({"path": to, "is_dir": is_folder}));
                self.out.node(&dst, "repo_path", &to, p);
            }
            let at = format!("L{}:{}", link.line, first_chars(&link.target, 80));
            let says = json!({
                "path": path, "line": link.line, "text": first_chars(&link.text, 200),
                "target": first_chars(&link.target, 300), "anchor": anchor, "exists": exists,
                "line_text": first_chars(lines[link.line - 1].trim(), 300),
            });
            self.out.edge_at(
                "links_to",
                &standing(path, doc, link.line),
                &dst,
                Some(at),
                says,
            );
        }
    }

    fn files_in_code(&mut self, path: &str, text: &str, doc: &Document) {
        let lines: Vec<&str> = lines(text).collect();
        for (line, name) in files_in_code(text) {
            // as a link would lead, else from the repository's root
            let from_root = beside("", &name);
            let Some(to) = [beside(path, &name), from_root]
                .into_iter()
                .find(|to| self.documents.contains(to.as_str()))
                .filter(|to| to != path)
            else {
                continue;
            };
            let at = format!("L{line}:{}", first_chars(&name, 80));
            let says = json!({
                "path": path, "line": line, "text": first_chars(&name, 200),
                "line_text": first_chars(lines[line - 1].trim(), 300),
            });
            let dst = format!("doc:{to}");
            self.out.edge_at(
                "names_document",
                &standing(path, doc, line),
                &dst,
                Some(at),
                says,
            );
        }
    }

    // -- the markup -------------------------------------------------------------------

    /// The kind token of an id: after its gear's prefix, else after the system's.
    fn kind_of<'i>(&self, id: &'i str, own: bool) -> Option<&'i str> {
        let known = |t: &str| t == "interface" || self.profile.ids.kinds.contains_key(t);
        let leaf = base_name(&self.place.name);
        let after_gear = id
            .strip_prefix("cpt-cf-")
            .and_then(|r| r.strip_prefix(leaf)?.strip_prefix('-'))
            .and_then(|r| r.split('-').next())
            .filter(|t| own && known(t));
        after_gear.or_else(|| {
            let tokens: Vec<&str> = id.split('-').skip(2).collect();
            // `cpt-cf-<gear>-<kind>-…`, then `cpt-<system>-<kind>-…`
            tokens
                .iter()
                .skip(1)
                .chain(tokens.first())
                .find(|t| known(t))
                .copied()
        })
    }

    /// The type of an id, defined or not.
    fn type_of(&self, id: &str) -> Option<String> {
        self.types
            .get(id)
            .cloned()
            .or_else(|| match self.kind_of(id, false)? {
                "interface" => Some("requirement".to_owned()),
                kind => self.profile.ids.kinds.get(kind).cloned(),
            })
    }

    fn definition(&mut self, path: &str, document_kind: &str, d: &Definition, doc: &Document) {
        let Some(kind) = self.kind_of(&d.id, true) else {
            self.out
                .warnings
                .push(format!("{path}:{}: unknown id kind: {}", d.line, d.id));
            return;
        };
        let node_type = match (kind, document_kind) {
            ("interface", "DESIGN") => "design_element",
            ("interface", _) => "requirement",
            _ => self.profile.ids.kinds.get(kind).map_or("", String::as_str),
        }
        .to_owned();
        let mut p = self.payload(json!({
            "cpt_id": d.id, "kind": kind, "path": path, "line": d.line, "quote": d.quote,
            "task": d.task, "done": d.done,
        }));
        let block = d.block.join(" ");
        let text = MARKUP
            .replace_all(&block, "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let text = first_chars(&text, ITEM_TEXT);
        let heading = d.heading.as_deref().unwrap_or("");
        let mut set = |field: &str, value: &str| {
            if !value.is_empty() {
                p.insert(field.to_owned(), json!(value));
            }
        };
        set("priority", d.priority.as_deref().unwrap_or(""));
        set("title", heading);
        set("text", text);
        if node_type == "decision" {
            set(
                "status",
                doc.front_matter.get("status").map_or("", String::as_str),
            );
        }
        if node_type == "requirement" {
            let said = |words: &StatusWords, status| Some((status, words.said(heading, text)?));
            let said =
                said(&self.withdrawn, "withdrawn").or_else(|| said(&self.deferred, "deferred"));
            set(
                "status",
                said.as_ref().map_or("in_force", |(status, _)| status),
            );
            set("status_word", said.as_ref().map_or("", |(_, word)| word));
        }
        let (document, at) = (format!("doc:{path}"), json!({"path": path, "line": d.line}));
        let name = if heading.is_empty() { &d.id } else { heading };
        if !self.out.node(&d.id, &node_type, name, p) {
            self.out.warnings.push(format!(
                "{path}:{}: duplicate definition of {}",
                d.line, d.id
            ));
            // kept as a second edge, so a rule can report it
            self.out.edge_at(
                "defines",
                &document,
                &d.id,
                Some(format!("dup:L{}", d.line)),
                at,
            );
            return;
        }
        self.types.insert(d.id.clone(), node_type);
        self.out.edge("defines", &document, &d.id, at.clone());
        if let Some(h) = doc.heading_at(d.line) {
            self.out.edge("defined_in", &d.id, &section(path, h), at);
        }
    }

    fn is(&self, id: &str, node_type: &str) -> bool {
        self.types.get(id).is_some_and(|t| t == node_type)
    }

    fn steps(&mut self, m: &Marked<'_>) {
        let (path, document) = (m.path, format!("doc:{}", m.path));
        if m.kind == "FEATURE" {
            let work_item = m
                .ids
                .definitions
                .iter()
                .find(|d| self.is(&d.id, "work_item"));
            for d in &m.ids.definitions {
                if let Some(w) = work_item.filter(|_| self.is(&d.id, "behavior")) {
                    self.out.edge(
                        "specifies",
                        &w.id,
                        &d.id,
                        json!({"path": path, "line": d.line}),
                    );
                }
            }
        }
        let mut order: HashMap<&str, usize> = HashMap::new();
        for s in &m.ids.steps {
            let Some(parent) = s.parent.as_deref().filter(|p| self.is(p, "behavior")) else {
                continue;
            };
            let order = order.entry(parent).or_default();
            *order += 1;
            let key = format!("{parent}#inst-{}", s.inst);
            let p = self.payload(json!({
                "parent_id": parent, "inst": s.inst, "order": *order, "phase": s.phase, "done": s.done,
                "text": first_chars(&s.text, ITEM_TEXT), "path": path, "line": s.line, "quote": s.quote,
            }));
            if self.out.node(&key, "step", first_chars(&s.text, 200), p) {
                self.out.edge(
                    "defines",
                    &document,
                    &key,
                    json!({"path": path, "line": s.line}),
                );
                self.out
                    .edge("has_step", parent, &key, json!({"order": *order}));
            }
        }
    }

    fn references(&mut self, m: &Marked<'_>) {
        let document = format!("doc:{}", m.path);
        for r in &m.ids.references {
            let Some(named) = self.type_of(&r.id) else {
                continue;
            };
            self.out.edge("references", &document, &r.id, json!({
                "path": m.path, "lines": [r.line], "task": r.task, "checked": r.done, "via": "id",
            }));
            let Some(owner) = r.owner.as_ref().filter(|o| **o != r.id) else {
                continue;
            };
            let Some(owner_type) = self.types.get(owner) else {
                continue;
            };
            let depends = (owner_type.as_str(), named.as_str()) == ("work_item", "work_item")
                && captures(&DEPENDS_ON, &r.text).is_some();
            let relation = if depends {
                Some(("depends_on", false))
            } else {
                relation(owner_type, &named)
            };
            let at = json!({"path": m.path, "lines": [r.line]});
            match relation {
                Some((name, false)) => self.out.edge(name, owner, &r.id, at),
                Some((name, true)) => self.out.edge(name, &r.id, owner, at),
                None => {
                    let context = format!("{owner_type}->{named}");
                    let says = json!({"path": m.path, "lines": [r.line], "context": context});
                    self.out.edge("relates_to", owner, &r.id, says);
                }
            }
        }
    }

    /// `FR-3` in a document beside a PRD, or linking to it, is the id that PRD
    /// gives the label to, when only one such PRD gives it.
    fn labels(&mut self, marked: &[Marked<'_>]) -> Result<(), ProjectError> {
        let pattern = Regex::new(&self.profile.ids.labels).map_err(Box::new)?;
        let by_prd: BTreeMap<&str, BTreeMap<&str, &str>> = marked
            .iter()
            .filter(|m| m.kind == "PRD")
            .map(|m| {
                (
                    m.path,
                    labels(
                        &m.ids.definitions,
                        |id| self.is(id, "requirement"),
                        &pattern,
                    ),
                )
            })
            .filter(|(_, labels)| !labels.is_empty())
            .collect();
        for (label, id) in by_prd.values().flatten() {
            if let Some(node) = self.out.nodes.get_mut(*id) {
                node.payload.insert("label".to_owned(), json!(label));
            }
        }
        for m in marked.iter().filter(|m| !by_prd.contains_key(m.path)) {
            let linked = linked_documents(m.path, m.text);
            let mut known: HashMap<&str, Option<&str>> = HashMap::new();
            for (prd, labels) in &by_prd {
                if folder(prd) != folder(m.path) && !linked.contains(*prd) {
                    continue;
                }
                for (label, id) in labels {
                    known
                        .entry(*label)
                        .and_modify(|k| *k = k.filter(|k| k == id))
                        .or_insert(Some(*id));
                }
            }
            let known = known
                .into_iter()
                .filter_map(|(label, id)| Some((label, id?)))
                .collect();
            for u in uses(m.text, &known, &self.ids) {
                self.label_use(m, &u);
            }
        }
        Ok(())
    }

    fn label_use(&mut self, m: &Marked<'_>, u: &crate::text::labels::Use) {
        let at = Some(format!("alias:L{}", u.line));
        self.out.edge_at(
            "references",
            &format!("doc:{}", m.path),
            &u.id,
            at.clone(),
            json!({
                "path": m.path, "lines": [u.line], "task": false, "checked": false, "via": "label",
            }),
        );
        // said by the ids in its table row, else by the item whose block it is in
        let mut said_by: Vec<&str> = u
            .row
            .iter()
            .map(String::as_str)
            .filter(|i| *i != u.id)
            .collect();
        said_by.retain(|i| self.types.contains_key(*i));
        if said_by.is_empty() {
            said_by.extend(m.ids.owner_of(u.line).map(|d| d.id.as_str()));
        }
        for src in said_by {
            let relation = self.types.get(src).and_then(|t| relation(t, "requirement"));
            if let Some((name, false)) = relation {
                let says = json!({"path": m.path, "lines": [u.line]});
                self.out.edge_at(name, src, &u.id, at.clone(), says);
            }
        }
    }

    /// A design element that names many requirements is an index of them, not
    /// what realizes each.
    fn demote_indexes(&mut self) {
        let realizes = |k: &EdgeKey| k.0 == "realizes";
        let mut named: HashMap<String, usize> = HashMap::new();
        for key in self.out.edges.keys().filter(|k| realizes(k)) {
            *named.entry(key.1.clone()).or_default() += 1;
        }
        let most = self.profile.thresholds.hub_fanout;
        let index = |k: &EdgeKey| realizes(k) && named.get(&k.1).is_some_and(|n| *n > most);
        let demoted: Vec<EdgeKey> = self
            .out
            .edges
            .keys()
            .filter(|k| index(k))
            .cloned()
            .collect();
        for key in demoted {
            let mut p = self.out.edges.remove(&key).unwrap_or_default();
            p.insert(
                "context".to_owned(),
                json!("hub:design_element->requirement"),
            );
            self.out
                .edge("relates_to", &key.1, &key.2, Value::Object(p));
        }
    }

    fn supersessions(&mut self, texts: &BTreeMap<&str, String>) -> Result<(), ProjectError> {
        let grammar = records::Grammar::new(&self.profile.records)?;
        let texts: Vec<(&str, &str)> = texts.iter().map(|(p, t)| (*p, t.as_str())).collect();
        for s in grammar.read(&texts) {
            let Some(new) = s.new else { continue };
            let says = json!({
                "path": s.path, "line": s.line, "how": s.how, "quote": first_chars(&s.quote, 300),
                "scope": s.scope,
            });
            let (new, old) = (format!("doc:{new}"), format!("doc:{}", s.old));
            self.out
                .edge_at("supersedes", &new, &old, Some(s.scope.to_owned()), says);
        }
        Ok(())
    }

    // -- code -------------------------------------------------------------------------

    fn code(&mut self, files: &[&str]) -> Result<(), ProjectError> {
        let code = &self.profile.code;
        let (markers, exclude) = (Globs::new(&code.markers), Globs::new(&code.exclude));
        let tests = Globs::new(&code.tests);
        let comments: Vec<&str> = code.comments.iter().map(String::as_str).collect();
        let head = literal_head(&self.profile.ids.pattern);
        let hidden = |f: &str| folder(f).split('/').any(|part| part.starts_with('.'));
        for path in files {
            if self.below(path).is_some()
                || !markers.matches(path)
                || exclude.matches(path)
                || (!code.hidden && hidden(path))
            {
                continue;
            }
            let text = read(self.repository, path)?;
            // a NUL marks a binary file, as git has it
            if !text.contains(head) || text.bytes().take(8000).any(|b| b == 0) {
                continue;
            }
            let ids = self.ids.read_code(&text, &comments);
            if ids.markers.is_empty() && ids.mentions.is_empty() && ids.malformed.is_empty() {
                continue;
            }
            let below = path.strip_prefix(self.code_root).unwrap_or(path);
            let role = if tests.matches(below) {
                "test"
            } else if format!("/{below}").contains("/src/") {
                "src"
            } else {
                "other"
            };
            let part = below
                .split_once('/')
                .map_or(base_name(&self.place.name), |(first, _)| first);
            let key = format!("code:{path}");
            let p = self.payload(json!({"path": path, "crate": part, "role": role}));
            self.out.node(&key, "code_file", below, p);
            for m in &ids.markers {
                let (src, at) = if let Some(inst) = &m.inst {
                    (
                        format!("{}#inst-{inst}", m.id),
                        format!("L{}-{}", m.first_line, m.last_line),
                    )
                } else if self.type_of(&m.id).as_deref() == Some("behavior") {
                    (m.id.clone(), format!("scope:L{}", m.first_line))
                } else {
                    let line = m.first_line;
                    let warning =
                        format!("{path}:{line}: scope marker on non-behavior id {}", m.id);
                    self.out.warnings.push(warning);
                    continue;
                };
                let marker = if m.inst.is_some() { "block" } else { "scope" };
                self.out.edge_at(
                    "implemented_by",
                    &src,
                    &key,
                    Some(at),
                    json!({
                        "marker": marker, "marker_kind": m.kind, "phase": m.phase,
                        "line_begin": m.first_line, "line_end": m.last_line, "balanced": m.balanced,
                    }),
                );
            }
            for (id, lines) in &ids.mentions {
                if self.type_of(id).is_some() {
                    self.out
                        .edge("mentions", &key, id, json!({"path": path, "lines": lines}));
                }
            }
        }
        Ok(())
    }

    // -- the documents' places --------------------------------------------------------

    /// Each document's specifications, and whether a reader starts from it.
    fn place_documents(&mut self) {
        let documents: BTreeMap<&str, &Payload> = self
            .out
            .nodes
            .iter()
            .filter(|(_, n)| n.node_type == "document")
            .map(|(k, n)| (k.as_str(), &n.payload))
            .collect();
        let links = self.out.edges.keys().filter(|k| k.0 == "links_to");
        let links = links.map(|k| (k.1.as_str(), k.2.as_str()));
        let units = units::units(&documents, links, &self.profile.documents.units);
        let entries: Vec<String> = self
            .profile
            .documents
            .entries
            .iter()
            .map(|e| e.to_lowercase())
            .collect();
        for (key, units) in units {
            if let Some(node) = self.out.nodes.get_mut(&key) {
                node.payload.insert("unit".to_owned(), json!(units));
                let entry =
                    entries.contains(&base_name(document_path(&key).unwrap_or("")).to_lowercase());
                node.payload.insert("entry".to_owned(), json!(entry));
            }
        }
    }
}

fn section(path: &str, h: &Heading) -> String {
    format!("sec:{path}#{}", h.anchor)
}

/// The section a line stands in, or its document above the first heading.
fn standing(path: &str, doc: &Document, line: usize) -> String {
    doc.heading_at(line)
        .map_or_else(|| format!("doc:{path}"), |h| section(path, h))
}

/// The text every id opens with, to pass over files without it. Empty when
/// the pattern does not say.
fn literal_head(pattern: &str) -> &str {
    if pattern.contains('|') {
        return "";
    }
    let end = pattern
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(pattern.len());
    let optional = pattern[end..].starts_with(['?', '*', '{']);
    &pattern[..end - usize::from(optional && end > 0)]
}
