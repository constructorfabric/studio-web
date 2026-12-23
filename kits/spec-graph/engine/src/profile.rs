//! A project's profile: how its repository maps onto the canonical model.
//!
//! The rules say what a requirement, a decision record or a link mean. A
//! profile says how one repository writes them: where the documents are and
//! how their kind is known, the grammar of ids and labels, the words for a
//! status, how decision records replace one another, where code markers are.
//!
//! It is a preset (`profiles/<name>.json`) with overrides, the later winning:
//! the `profile` section of the repository's `.spec-quality.json`, then what
//! the project keeps in Studio. Objects merge key by key; a list or a value
//! replaces the one below. An override that breaks the profile is reported
//! and left out.

use std::collections::{BTreeMap, BTreeSet};

use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::graph::{DOCUMENT_KINDS, SPEC_ITEMS};

const PRESETS: [(&str, &str); 2] = [
    ("cf-gears", include_str!("../profiles/cf-gears.json")),
    ("cf-sdlc", include_str!("../profiles/cf-sdlc.json")),
];
const SECTIONS: [&str; 10] = [
    "preset",
    "description",
    "documents",
    "ids",
    "vocabulary",
    "records",
    "code",
    "anchors",
    "thresholds",
    "trace",
];
const ANCHORS: [&str; 2] = ["github", "no-underscore"];
const TRACE: [&str; 4] = ["auto", "mixed", "none", "strict"];
const UNITS: [&str; 4] = ["explicit", "folder-of", "gear", "links-to"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub preset: String,
    #[serde(default)]
    pub description: String,
    pub documents: Documents,
    pub ids: Ids,
    #[serde(default)]
    pub vocabulary: BTreeMap<String, Vec<String>>,
    pub records: Records,
    pub code: Code,
    pub anchors: String,
    pub thresholds: Thresholds,
    pub trace: String,
    /// The keys each override set (`code.markers`), by where it came from.
    #[serde(default)]
    pub sources: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Documents {
    /// In the order they are tried.
    #[serde(default)]
    pub kinds: Vec<DocumentKind>,
    /// Front matter `type` to a kind, for a document no pattern names.
    #[serde(default)]
    pub front_matter_types: BTreeMap<String, String>,
    /// The first folder under the documents' root to a kind, after that.
    #[serde(default)]
    pub folder_kinds: BTreeMap<String, String>,
    #[serde(default)]
    pub typed_dirs: BTreeMap<String, String>,
    /// File names a reader starts from.
    #[serde(default)]
    pub entries: Vec<String>,
    /// The same outside the documents' root.
    #[serde(default)]
    pub outside_entries: Vec<String>,
    pub units: Units,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentKind {
    /// The project's name for it.
    pub kind: String,
    /// What the rules read it as; its name when left out.
    #[serde(rename = "as", skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(rename = "match")]
    pub globs: Vec<String>,
}

impl DocumentKind {
    #[must_use]
    pub fn role(&self) -> &str {
        self.role.as_deref().unwrap_or(&self.kind)
    }
}

/// Which documents make one specification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Units {
    pub by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default)]
    pub units: BTreeMap<String, Vec<String>>,
    /// The kinds that join a unit by linking to the document that names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ids {
    pub pattern: String,
    /// An id's kind token to the type of node it makes.
    #[serde(default)]
    pub kinds: BTreeMap<String, String>,
    pub labels: String,
}

/// How decision records are written.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Records {
    pub folders: Vec<String>,
    /// A record's file, with a group around its number.
    pub file: String,
    pub prefix: Vec<String>,
    pub replaces: Vec<String>,
    pub denied: Vec<String>,
    pub partial: Vec<String>,
    pub built: Vec<String>,
    pub stays_open: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Code {
    pub markers: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Folders that open with a dot count too.
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub comments: Vec<String>,
    #[serde(default)]
    pub tests: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thresholds {
    pub strict_share: f64,
    /// A design element that names more requirements than this is an index.
    pub hub_fanout: usize,
}

impl Profile {
    /// The preset a layout chooses: one documents' root, or a folder per gear.
    #[must_use]
    pub fn preset(documents_root: Option<&str>) -> Self {
        Self::resolve(None, documents_root, None).0
    }

    /// The profile in force and the problems found. `repository`: the text of
    /// `.spec-quality.json`; `project`: the overrides the project keeps.
    #[must_use]
    pub fn resolve(
        repository: Option<&str>,
        documents_root: Option<&str>,
        project: Option<&Value>,
    ) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let layers = [
            ("repository", in_repository(repository, &mut problems)),
            (
                "service",
                project
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
            ),
        ];
        let mut name = if documents_root.is_some() {
            "cf-sdlc"
        } else {
            "cf-gears"
        };
        for (from, layer) in &layers {
            let Some(asked) = layer.get("preset").filter(|p| !p.is_null()) else {
                continue;
            };
            match PRESETS
                .iter()
                .find(|(known, _)| asked.as_str() == Some(*known))
            {
                Some((known, _)) => name = known,
                None => problems.push(format!(
                    "{from} profile.preset: no preset `{}`; known: {}",
                    asked
                        .as_str()
                        .map_or_else(|| asked.to_string(), str::to_owned),
                    PRESETS.map(|(known, _)| known).join(", ")
                )),
            }
        }
        let mut value = preset(name);
        let mut profile = typed(&value).unwrap_or_else(|e| panic!("preset {name}: {e}"));
        let mut sources = BTreeMap::new();
        for (from, mut layer) in layers {
            layer.remove("preset");
            if layer.is_empty() {
                continue;
            }
            let mut candidate = value.clone();
            merge(&mut candidate, &layer);
            let mut found = check(&candidate);
            if found.is_empty() {
                match typed(&candidate) {
                    Ok(p) => profile = p,
                    Err(e) => found.push(e.to_string()),
                }
            }
            if found.is_empty() {
                value = candidate;
                let mut keys = Vec::new();
                leaves(&layer, "", &mut keys);
                keys.sort();
                sources.insert(from.to_owned(), keys);
            }
            problems.extend(found.into_iter().map(|p| format!("{from} profile: {p}")));
        }
        name.clone_into(&mut profile.preset);
        profile.sources = sources;
        (profile, problems)
    }

    #[must_use]
    pub fn words(&self, name: &str) -> &[String] {
        self.vocabulary.get(name).map_or(&[], Vec::as_slice)
    }
}

fn preset(name: &str) -> Map<String, Value> {
    let text = PRESETS
        .iter()
        .find(|(known, _)| *known == name)
        .map_or("{}", |(_, text)| text);
    serde_json::from_str(text).unwrap_or_else(|e| panic!("preset {name}: {e}"))
}

fn typed(profile: &Map<String, Value>) -> Result<Profile, serde_json::Error> {
    serde_json::from_value(Value::Object(profile.clone()))
}

fn in_repository(config: Option<&str>, problems: &mut Vec<String>) -> Map<String, Value> {
    let Some(config) = config.filter(|c| !c.is_empty()) else {
        return Map::new();
    };
    match serde_json::from_str::<Map<String, Value>>(config).map(|mut c| c.remove("profile")) {
        Err(e) => problems.push(format!(".spec-quality.json: not valid JSON ({e})")),
        Ok(None | Some(Value::Null)) => {}
        Ok(Some(Value::Object(profile))) => return profile,
        Ok(Some(_)) => problems.push(".spec-quality.json profile: an object".to_owned()),
    }
    Map::new()
}

pub(crate) fn merge(base: &mut Map<String, Value>, over: &Map<String, Value>) {
    for (key, value) in over {
        match (base.get_mut(key), value) {
            (Some(Value::Object(below)), Value::Object(above)) => merge(below, above),
            _ => {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

fn leaves(over: &Map<String, Value>, prefix: &str, out: &mut Vec<String>) {
    for (key, value) in over {
        let key = format!("{prefix}{key}");
        match value {
            Value::Object(inner) if !inner.is_empty() => leaves(inner, &format!("{key}."), out),
            _ => out.push(key),
        }
    }
}

/// What a merged profile says that no rule could read.
fn check(p: &Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    let at = |path: &[&str]| -> Option<&Value> {
        let (first, rest) = path.split_first()?;
        rest.iter().try_fold(p.get(*first)?, |v, key| v.get(key))
    };
    let unknown: BTreeSet<&str> = p
        .keys()
        .map(String::as_str)
        .filter(|k| !SECTIONS.contains(k))
        .collect();
    if !unknown.is_empty() {
        let unknown = unknown.into_iter().collect::<Vec<_>>().join(", ");
        out.push(format!("unknown section(s): {unknown}"));
    }
    for (path, known) in [
        (&["anchors"][..], &ANCHORS[..]),
        (&["trace"], &TRACE),
        (&["documents", "units", "by"], &UNITS),
    ] {
        if !at(path)
            .and_then(Value::as_str)
            .is_some_and(|v| known.contains(&v))
        {
            out.push(format!("{}: one of {}", path.join("."), known.join(", ")));
        }
    }
    let kinds = at(&["documents", "kinds"]).and_then(Value::as_array);
    for (i, k) in kinds.into_iter().flatten().enumerate() {
        let name = k
            .get("kind")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty());
        let Some(name) = name.filter(|_| k.get("match").is_some_and(Value::is_array)) else {
            out.push(format!(
                "documents.kinds[{i}]: needs `kind` and a `match` list"
            ));
            continue;
        };
        let role = k.get("as").map_or(Some(name), Value::as_str);
        if !role.is_some_and(|r| DOCUMENT_KINDS.contains(&r)) {
            out.push(format!(
                "documents.kinds[{i}]: `{name}` is the project's own kind: say which the rules read it \
                 as with `as` (one of {})",
                DOCUMENT_KINDS.join(", ")
            ));
        }
    }
    let mut pattern = |key: &str, text: &str, named: &str| match Regex::new(text) {
        Ok(r) => Some(r),
        Err(e) => {
            out.push(format!("{key}: {named}not a regular expression ({e})"));
            None
        }
    };
    let text = |path: &[&str], default| at(path).and_then(Value::as_str).unwrap_or(default);
    let id = pattern("ids.pattern", text(&["ids", "pattern"], ""), "");
    let label = pattern("ids.labels", text(&["ids", "labels"], ""), "");
    for key in ["denied", "partial", "built", "stays_open"] {
        let list = at(&["records", key]).and_then(Value::as_array);
        for x in list.into_iter().flatten().filter_map(Value::as_str) {
            pattern(&format!("records.{key}"), x, &format!("`{x}` is "));
        }
    }
    let file = pattern("records.file", text(&["records", "file"], "(x)"), "");
    if id.is_some_and(|r| r.capture_names().flatten().next().is_some()) {
        out.push(
            "ids.pattern: no named groups (the scanner embeds it in its own patterns)".to_owned(),
        );
    }
    if label.is_some_and(|r| !r.capture_names().flatten().any(|n| n == "label")) {
        out.push("ids.labels: needs a `label` group".to_owned());
    }
    if file.is_some_and(|r| r.captures_len() < 2) {
        out.push("records.file: needs a group around the record's number".to_owned());
    }
    for (kind, node) in at(&["ids", "kinds"])
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let token = kind.starts_with(|c: char| c.is_ascii_lowercase())
            && kind
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !token {
            out.push(format!(
                "ids.kinds: `{kind}` is not a kind token (lower-case letters, digits, `_`)"
            ));
        }
        if !node.as_str().is_some_and(|n| SPEC_ITEMS.contains(&n)) {
            let node = node
                .as_str()
                .map_or_else(|| node.to_string(), str::to_owned);
            let known = SPEC_ITEMS.join(", ");
            out.push(format!(
                "ids.kinds: {kind}->{node}: the node type is one of {known}"
            ));
        }
    }
    out
}

/// Path patterns: `*` and `?` stay within a folder, `**/` is any number of
/// folders, none included, and a last `**` is anything below.
#[derive(Debug)]
pub struct Globs(Vec<Regex>);

impl Globs {
    #[must_use]
    pub fn new(patterns: &[String]) -> Self {
        Self(
            patterns
                .iter()
                .map(|p| crate::text::regex(&glob(p)))
                .collect(),
        )
    }

    #[must_use]
    pub fn matches(&self, path: &str) -> bool {
        self.0.iter().any(|r| r.is_match(path).unwrap_or(false))
    }
}

fn glob(pattern: &str) -> String {
    let mut out = String::from("^(?s:");
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        let (says, used) = if rest.starts_with("**/") {
            ("(?:[^/]+/)*".to_owned(), 3)
        } else if rest.starts_with("**") {
            (".*".to_owned(), 2)
        } else if c == '*' {
            ("[^/]*".to_owned(), 1)
        } else if c == '?' {
            ("[^/]".to_owned(), 1)
        } else {
            (
                fancy_regex::escape(&rest[..c.len_utf8()]).into_owned(),
                c.len_utf8(),
            )
        };
        out.push_str(&says);
        rest = &rest[used..];
    }
    out + r")\z"
}
