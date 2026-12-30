//! The scope of a project's spec graph: which folders its documents are in, and
//! the ones proposed when nobody names them.
//!
//! They are read off the repository's files ([`Found`]): every folder named as
//! documentation is (`docs`, `architecture`, `adr`), at the root or inside a
//! part of the repository. A CyPilot registry adds what such names do not tell.
//! It is in `.cypilot/config/artifacts.toml` (`.cf-studio/config/` for Studio's
//! own fork of the tool), the same registry the documents gear types them by
//! (the core's `documents::cypilot`): a system's `artifacts_dir` is the folder of
//! its documents, a registered document may be in a folder of any name, and the
//! first system's `slug` (else its name, lower-cased with dashes) names the graph.
//!
//! All is read from the server's checkout of the source, at the commit the last
//! sync read; a source never synced proposes `docs`.

use std::collections::BTreeMap;

use spec_graph_engine::rules::Scope;

/// How requirements may be asked to be traced.
const TRACE: [&str; 4] = ["auto", "strict", "mixed", "none"];

/// A scope as the engine reads it: folders of documents (`--docs-root docs
/// --docs-root architecture --name LABEL`), parts of the repository with a
/// `docs/` of their own (`gears/a gears/b`), or both, and `--trace MODE`.
#[derive(Debug, Clone)]
pub struct Reading {
    pub scope: Scope,
    /// `None`: as the profile says.
    pub trace: Option<String>,
}

impl Reading {
    /// # Errors
    /// What is wrong with the text.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (mut root, mut name, mut trace) = (None, None, None);
        let (mut gears, mut folders) = (Vec::new(), Vec::new());
        let mut words = text.split_whitespace();
        while let Some(word) = words.next() {
            let option = match word {
                "--docs-root" => &mut root,
                "--name" => &mut name,
                "--trace" => &mut trace,
                _ if word.starts_with('-') => return Err(format!("no option `{word}`")),
                // the root, as the scope of one folder used to end
                "." => continue,
                _ => {
                    gears.push(word.trim_end_matches('/').to_owned());
                    continue;
                }
            };
            let value = words.next().map(|v| v.trim_matches(['"', '\'']));
            let value = value.filter(|v| !v.is_empty() && !v.starts_with('-'));
            *option = Some(
                value
                    .ok_or_else(|| format!("{word}: needs a value"))?
                    .to_owned(),
            );
            if let Some(root) = root.take() {
                let folder = root.trim_matches('/').to_owned();
                if folder.is_empty() || folder == "." {
                    return Err("--docs-root: a folder of the repository".to_owned());
                }
                folders.push(folder);
            }
        }
        if let Some(mode) = trace.as_deref().filter(|m| !TRACE.contains(m)) {
            return Err(format!("--trace {mode}: one of {}", TRACE.join(", ")));
        }
        let scope = if let Some(first) = folders.first() {
            Scope::Documents {
                project: name.unwrap_or_else(|| first.clone()),
                folders,
                gears,
            }
        } else if gears.is_empty() {
            return Err(
                "the gears to read (`gears/a gears/b`) or `--docs-root docs --name LABEL .`"
                    .to_owned(),
            );
        } else {
            Scope::Gears(gears)
        };
        Ok(Self { scope, trace })
    }

    /// The first folder of documents; `None` where only gears have them.
    pub fn root(&self) -> Option<&str> {
        match &self.scope {
            Scope::Documents { folders, .. } => folders.first().map(String::as_str),
            Scope::Gears(_) => None,
        }
    }
}

/// The registries a repository's root may keep, the first found wins.
pub const MANIFESTS: [&str; 2] = [
    ".cypilot/config/artifacts.toml",
    ".cf-studio/config/artifacts.toml",
];

/// What a folder of documents is named.
const DOCUMENTS: [&str; 6] = [
    "docs",
    "doc",
    "documentation",
    "architecture",
    "specs",
    "spec",
];
/// Folders whose documents are not the repository's own: what tests read, what
/// others wrote, what a tool gives out.
const OTHERS: [&str; 17] = [
    "build",
    "dist",
    "examples",
    "fixtures",
    "golden",
    "node_modules",
    "skills",
    "snapshots",
    "target",
    "templates",
    "test",
    "testdata",
    "testing",
    "tests",
    "third_party",
    "third-party",
    "vendor",
];
/// Files and folders that hold specifications.
const SPECS: [&str; 9] = [
    "adr",
    "adrs",
    "decisions",
    "decomposition",
    "design",
    "feature",
    "features",
    "prd",
    "upstream_reqs",
];

/// A folder of documents a repository has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: String,
    pub documents: u32,
    /// The PRDs, designs, features and decisions among them.
    pub specs: u32,
    /// It is proposed: at the root, or with specifications in it.
    pub chosen: bool,
}

/// Where a repository's documents are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Those at the root first, then by path.
    pub folders: Vec<Folder>,
    /// What to call the graph: the registry's first system, else the source.
    pub name: String,
}

impl Found {
    /// `files`: every path of the repository. `registry`: the text of its
    /// [`MANIFESTS`]. `source`: the source's name.
    pub fn read(files: &[String], registry: Option<&str>, source: &str) -> Self {
        let registry = registry.map(Registry::read).unwrap_or_default();
        let documents: Vec<&str> = files
            .iter()
            .map(String::as_str)
            .filter(|f| f.ends_with(".md"))
            .collect();
        let named = |path: &str| registry.dirs.iter().find(|d| holds(d, path));
        let mut folders: BTreeMap<String, (u32, u32)> = BTreeMap::new();
        let mut rest = Vec::new();
        for path in documents {
            let Some(folder) = named(path).cloned().or_else(|| folder_of(path)) else {
                if registry.documents.iter().any(|d| d == path) {
                    rest.push(path);
                }
                continue;
            };
            let (all, specs) = folders.entry(folder).or_default();
            *all += 1;
            *specs += u32::from(is_spec(path));
        }
        // registered, in folders no name tells of: one for each at the root
        let mut others: BTreeMap<&str, Vec<Vec<String>>> = BTreeMap::new();
        for path in rest {
            if let Some((top, _)) = path.split_once('/') {
                let mut dir = segments(path);
                dir.pop();
                others.entry(top).or_default().push(dir);
            }
        }
        for dirs in others.values() {
            if let Some(folder) = common_parent(dirs) {
                let within = files
                    .iter()
                    .filter(|f| f.ends_with(".md") && holds(&folder, f));
                let all = u32::try_from(within.count()).unwrap_or(u32::MAX);
                let specs = u32::try_from(dirs.len()).unwrap_or(u32::MAX);
                folders.insert(folder, (all, specs));
            }
        }
        let mut folders: Vec<Folder> = folders
            .into_iter()
            .map(|(path, (documents, specs))| Folder {
                chosen: registry.dirs.contains(&path) || !path.contains('/') || specs > 0,
                path,
                documents,
                specs,
            })
            .collect();
        // a system said where its documents are: the rest around them is not
        // proposed
        for f in &mut folders {
            if registry
                .dirs
                .iter()
                .any(|d| *d != f.path && holds(&f.path, d))
            {
                f.chosen = false;
            }
        }
        folders.sort_by_key(|f| f.path.contains('/'));
        let name = registry.name.or_else(|| slug(source));
        Self {
            folders,
            name: name.unwrap_or_else(|| "docs".to_owned()),
        }
    }

    /// The proposed scope, as the project's settings hold it.
    pub fn scope(&self) -> String {
        let (mut folders, mut gears) = (Vec::new(), Vec::new());
        for f in self.folders.iter().filter(|f| f.chosen) {
            match f.path.strip_suffix("/docs") {
                Some(gear) => gears.push(gear.to_owned()),
                None => folders.push(format!("--docs-root {}", f.path)),
            }
        }
        if folders.is_empty() && gears.is_empty() {
            folders.push("--docs-root docs".to_owned());
        }
        if !folders.is_empty() {
            folders.push(format!("--name {}", self.name));
        }
        folders.extend(gears);
        folders.join(" ")
    }
}

fn holds(folder: &str, path: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|below| below.starts_with('/'))
}

/// The folder of documents a file is in: the outermost named as one is.
fn folder_of(path: &str) -> Option<String> {
    let dirs = path.rsplit_once('/')?.0;
    let mut end = 0;
    for part in dirs.split('/') {
        end += part.len() + usize::from(end > 0);
        // a scope is words
        if part.starts_with('.') || OTHERS.contains(&part) || part.contains(char::is_whitespace) {
            return None;
        }
        // deeper, `adr` is as likely a folder of code
        if DOCUMENTS.contains(&part) || (part == "adr" && end == part.len()) {
            return Some(dirs[..end].to_owned());
        }
    }
    None
}

fn is_spec(path: &str) -> bool {
    let path = path.to_lowercase();
    let (dirs, file) = path.rsplit_once('/').unwrap_or(("", &path));
    let word = file
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    SPECS.contains(&word) || dirs.split('/').any(|d| SPECS.contains(&d))
}

/// What a CyPilot registry says.
#[derive(Debug, Default)]
struct Registry {
    name: Option<String>,
    /// The systems' `artifacts_dir`, the outermost only.
    dirs: Vec<String>,
    documents: Vec<String>,
}

impl Registry {
    /// Nothing from a text that is not one.
    fn read(text: &str) -> Self {
        let mut out = Self::default();
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            return out;
        };
        let systems = doc.get("systems").and_then(|s| s.as_array_of_tables());
        for system in systems.into_iter().flatten() {
            out.name = out.name.or_else(|| label(system));
            out.system(system);
        }
        let all = out.dirs.clone();
        out.dirs.retain(|d| !all.iter().any(|o| holds(o, d)));
        out
    }

    /// A system and its children, at any depth.
    fn system(&mut self, system: &toml_edit::Table) {
        let text = |t: &toml_edit::Table, k: &str| {
            let path = t.get(k).and_then(toml_edit::Item::as_str)?;
            Some(segments(path).join("/")).filter(|p| !p.is_empty())
        };
        let tables = |k: &str| {
            let tables = system.get(k).and_then(|t| t.as_array_of_tables());
            tables.into_iter().flatten()
        };
        self.dirs.extend(text(system, "artifacts_dir"));
        self.documents
            .extend(tables("artifacts").filter_map(|a| text(a, "path")));
        for child in tables("children") {
            self.system(child);
        }
    }
}

fn label(system: &toml_edit::Table) -> Option<String> {
    let text = |k: &str| {
        system
            .get(k)
            .and_then(toml_edit::Item::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    if let Some(slug) = text("slug") {
        return Some(slug.to_owned());
    }
    slug(text("name")?)
}

/// A name as a scope takes it: one word.
fn slug(name: &str) -> Option<String> {
    let slug: String = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("-");
    (!slug.is_empty()).then_some(slug)
}

fn segments(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .map(str::to_owned)
        .collect()
}

/// The longest leading run of segments every directory shares, `None` when
/// that is the repository's root (or there is nothing to share).
fn common_parent(dirs: &[Vec<String>]) -> Option<String> {
    let first = dirs.first()?;
    let mut len = first.len();
    for d in &dirs[1..] {
        len = len.min(first.iter().zip(d).take_while(|(a, b)| a == b).count());
    }
    (len > 0).then(|| first[..len].join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped as Constructor Learn's: a root system, two child systems, every
    /// document under `documentation/architecture`.
    const LEARN: &str = r#"
[[ignore]]
reason = "Third-party code"
patterns = ["node_modules/*"]

[[systems]]
name = "Constructor Learn"
slug = "learn"
kit = "sdlc"
artifacts_dir = "documentation/architecture"

[[systems.artifacts]]
path = "documentation/architecture/PRD.md"
kind = "PRD"

[[systems.artifacts]]
path = "documentation/architecture/features/terms-crud.md"
kind = "FEATURE"

[[systems.children]]
name = "Learner"
slug = "learner"

[[systems.children.artifacts]]
path = "documentation/architecture/learner/DESIGN.md"
kind = "DESIGN"

[[systems.children]]
name = "Instructor"
slug = "instructor"

[[systems.children.artifacts]]
path = "documentation/architecture/instructor/DESIGN.md"
kind = "DESIGN"
"#;

    fn found(files: &[&str], registry: Option<&str>) -> Found {
        let files: Vec<String> = files.iter().map(ToString::to_string).collect();
        Found::read(&files, registry, "Shop_Front")
    }

    fn listed(found: &Found) -> Vec<(&str, u32, u32, bool)> {
        let each = found.folders.iter();
        each.map(|f| (f.path.as_str(), f.documents, f.specs, f.chosen))
            .collect()
    }

    #[test]
    fn documents_are_found_by_the_names_of_their_folders() {
        let found = found(
            &[
                "README.md",
                "docs/README.md",
                "docs/feature/pay.md",
                "docs/specs/api.md",
                "docs/logo.png",
                "architecture/DESIGN.md",
                "gears/pay/docs/PRD.md",
                "gears/pay/docs/ADR/0001-price.md",
                "gears/pay/src/lib.rs",
                "gears/pay/plugins/card/docs/DESIGN-card.md",
                "web/docs/how-to-run.md",
                ".tool/docs/PRD.md",
                "gears/pay/tests/docs/PRD.md",
                "examples/shop/docs/PRD.md",
                "node_modules/x/docs/PRD.md",
                "adr/0001.md",
                "pay/src/adr/prompt.md",
            ],
            None,
        );
        assert_eq!(
            listed(&found),
            [
                ("adr", 1, 1, true),
                ("architecture", 1, 1, true),
                ("docs", 3, 1, true),
                ("gears/pay/docs", 2, 2, true),
                ("gears/pay/plugins/card/docs", 1, 1, true),
                ("web/docs", 1, 0, false),
            ]
        );
        let scope = found.scope();
        assert_eq!(
            scope,
            "--docs-root adr --docs-root architecture --docs-root docs --name shop-front gears/pay \
             gears/pay/plugins/card"
        );
        let Scope::Documents { folders, gears, .. } = Reading::parse(&scope).unwrap().scope else {
            panic!("{scope}");
        };
        assert_eq!((folders.len(), gears.len()), (3, 2));
    }

    #[test]
    fn learns_registry_proposes_its_architecture_directory() {
        let found = found(
            &[
                "documentation/architecture/PRD.md",
                "documentation/architecture/learner/DESIGN.md",
                "documentation/guides/start.md",
            ],
            Some(LEARN),
        );
        assert_eq!(
            found.scope(),
            "--docs-root documentation/architecture --name learn"
        );
        // the rest is there to be chosen
        assert_eq!(listed(&found)[0], ("documentation", 1, 0, false));
    }

    #[test]
    fn a_registered_document_may_be_in_a_folder_of_any_name() {
        let registry = "[[systems]]\nname = \"Shop Front\"\n\n[[systems.artifacts]]\n\
             path = \"plans/shop/a.md\"\n\n[[systems.artifacts]]\npath = \"plans/shop/b/c.md\"\n\n\
             [[systems.artifacts]]\npath = \"PRD.md\"\n\n[[systems.artifacts]]\npath = \"docs/PRD.md\"\n";
        let found = found(
            &[
                "PRD.md",
                "docs/PRD.md",
                "docs/notes.md",
                "plans/shop/a.md",
                "plans/shop/b/c.md",
                "plans/shop/d.md",
            ],
            Some(registry),
        );
        assert_eq!(
            listed(&found),
            [("docs", 2, 1, true), ("plans/shop", 3, 2, true)]
        );
        assert_eq!(found.name, "shop-front", "no slug: the name, dashed");
    }

    #[test]
    fn a_scope_is_a_folder_of_documents_or_gears() {
        let read = |text: &str| Reading::parse(text).map(|r| (format!("{:?}", r.scope), r.trace));
        assert_eq!(
            read("--docs-root docs/ --name 'shop' . --trace mixed"),
            Ok((
                "Documents { project: \"shop\", folders: [\"docs\"], gears: [] }".to_owned(),
                Some("mixed".to_owned())
            ))
        );
        assert_eq!(
            read("--docs-root docs").map(|r| r.0),
            Ok("Documents { project: \"docs\", folders: [\"docs\"], gears: [] }".to_owned())
        );
        assert_eq!(
            read("--docs-root docs --docs-root specs/ --name x gears/a").map(|r| r.0),
            Ok("Documents { project: \"x\", folders: [\"docs\", \"specs\"], gears: [\"gears/a\"] }".to_owned())
        );
        assert_eq!(
            read("gears/a/ gears/b"),
            Ok(("Gears([\"gears/a\", \"gears/b\"])".to_owned(), None))
        );
        for (text, problem) in [
            ("", "the gears to read"),
            ("--trace strict", "the gears to read"),
            ("gears/a --trace often", "--trace often: one of auto"),
            ("--docs-root . --name x", "--docs-root: a folder"),
            ("--docs-root --name x", "--docs-root: needs a value"),
            ("gears/a --depth 2", "no option `--depth`"),
        ] {
            let said = Reading::parse(text).unwrap_err();
            assert!(said.starts_with(problem), "{text:?}: {said}");
        }
    }

    #[test]
    fn a_repository_without_documents_proposes_docs() {
        for registry in [None, Some(""), Some("not = [toml"), Some("[[ignore]]\n")] {
            let scope = found(&["README.md"], registry).scope();
            assert_eq!(scope, "--docs-root docs --name shop-front", "{registry:?}");
        }
    }
}
