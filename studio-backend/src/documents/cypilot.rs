//! CyPilot's artifact registry: the file in which a CyPilot project says
//! which of its documents is which.
//!
//! A repository set up with CyPilot keeps `.cypilot/config/artifacts.toml`
//! (Studio's own tooling, a CyPilot fork, keeps the same file under
//! `.cf-studio/config/`). Every `[[systems.artifacts]]` entry, a child
//! system's included, names one document and its kind:
//!
//! ```toml
//! [[systems.artifacts]]
//! name = "Terms CRUD"
//! path = "documentation/architecture/features/terms-crud.md"
//! kind = "FEATURE"
//! ```
//!
//! That is the project's own declaration of its documents' types, as explicit
//! as a front matter and written once for all of them, so the classifier
//! takes it at its word ([`super::classify::classify_in`]) and nobody edits a
//! spec to say what it is. The documents are read as written; the registry is
//! read as written too, and an entry the file holds no longer is not
//! remembered.
//!
//! A kind is matched to the catalogue by its key, ignoring case (`FEATURE` is
//! `feature`), so the same rows serve the SDLC kit's PRD, DESIGN,
//! DECOMPOSITION, FEATURE and ADR and any type an organization adds with a
//! kind's name. A kind the catalogue lacks is left to scoring.
//!
//! Pure: the caller hands in the manifest's text (a sync reads it beside the
//! documents, see [`is_manifest`]).

use std::collections::BTreeMap;

/// The tool directories that keep a CyPilot registry, at any depth.
const TOOL_DIRS: &[&str] = &[".cypilot", ".cf-studio"];

/// True when `path` is a CyPilot artifact registry:
/// `<root>/.cypilot/config/artifacts.toml`, the root being the repository's
/// or a package's (`UI/.cypilot/…`).
pub fn is_manifest(path: &str) -> bool {
    manifest_root(path).is_some()
}

/// The directory a manifest's paths are relative to: the one holding the tool
/// directory, `""` for the repository's root, `UI/` for a package's.
fn manifest_root(path: &str) -> Option<String> {
    let segments: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let n = segments.len();
    if n < 3
        || !segments[n - 1].eq_ignore_ascii_case("artifacts.toml")
        || !segments[n - 2].eq_ignore_ascii_case("config")
        || !TOOL_DIRS
            .iter()
            .any(|d| segments[n - 3].eq_ignore_ascii_case(d))
    {
        return None;
    }
    Some(
        segments[..n - 3]
            .iter()
            .map(|s| format!("{s}/"))
            .collect::<String>(),
    )
}

/// One document a registry names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The kind as written (`FEATURE`).
    pub kind: String,
    /// The entry's `name`, when it has one.
    pub name: Option<String>,
    /// The manifest that names it, for the binding's reason.
    pub manifest: String,
}

/// Every document the repository's registries name, by repo-relative path.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    /// Keyed on the path folded to lower case with `/` separators.
    entries: BTreeMap<String, Entry>,
}

fn fold(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/").to_lowercase()
}

impl Registry {
    /// The registries among `files` (path, text), read together. A manifest
    /// that does not parse names nothing; the rest still count.
    pub fn from_files<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut out = Self::default();
        for (path, text) in files {
            if let Some(root) = manifest_root(path) {
                out.read(path, &root, text);
            }
        }
        out
    }

    /// The entry naming `path`, if any.
    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.get(&fold(path))
    }

    /// Whether a registry names `path`.
    pub fn names(&self, path: &str) -> bool {
        self.entry(path).is_some()
    }

    fn read(&mut self, manifest: &str, root: &str, text: &str) {
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            tracing::warn!(
                manifest,
                "CyPilot registry does not parse; its entries are not read"
            );
            return;
        };
        let mut found = Vec::new();
        collect(doc.as_item(), false, &mut found);
        for (path, kind, name) in found {
            // The first entry naming a file wins, as the first rule does.
            self.entries
                .entry(fold(&format!("{root}{path}")))
                .or_insert(Entry {
                    kind,
                    name,
                    manifest: manifest.to_owned(),
                });
        }
    }
}

/// Every `{path, kind}` table under an `artifacts` array of tables, at any
/// depth: `systems.artifacts`, `systems.children.artifacts`, and deeper.
fn collect(
    item: &toml_edit::Item,
    in_artifacts: bool,
    out: &mut Vec<(String, String, Option<String>)>,
) {
    let visit_table = |t: &dyn toml_edit::TableLike, out: &mut Vec<_>| {
        if in_artifacts {
            let s = |k: &str| {
                t.get(k)
                    .and_then(toml_edit::Item::as_str)
                    .map(str::to_owned)
            };
            if let (Some(path), Some(kind)) = (s("path"), s("kind")) {
                out.push((path, kind, s("name")));
            }
        }
        for (key, child) in t.iter() {
            collect(child, key == "artifacts", out);
        }
    };
    match item {
        toml_edit::Item::Table(t) => visit_table(t, out),
        toml_edit::Item::ArrayOfTables(a) => {
            for t in a.iter() {
                visit_table(t, out);
            }
        }
        toml_edit::Item::Value(toml_edit::Value::InlineTable(t)) => visit_table(t, out),
        toml_edit::Item::Value(toml_edit::Value::Array(a)) => {
            for v in a.iter() {
                if let toml_edit::Value::InlineTable(t) = v {
                    visit_table(t, out);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "cypilot_tests.rs"]
mod tests;
