//! The scope a project's spec graph is proposed with when nobody names one:
//! read off the repository's CyPilot registry when it keeps one, else `docs`.
//!
//! A CyPilot repository says where its documents are in
//! `.cypilot/config/artifacts.toml` (`.cf-studio/config/` for Studio's own
//! fork of the tool), the same registry the documents gear types them by
//! (the core's `documents::cypilot`). Every `[[systems]]` entry names its
//! documents (`[[systems.artifacts]]`, a child system's under
//! `[[systems.children.artifacts]]`); the proposed docs root is the deepest
//! directory holding all of them, and the label is the first system's `slug`
//! (else its name, lower-cased with dashes). Constructor Learn's registry
//! proposes `--docs-root documentation/architecture --name learn .`.
//!
//! The registry is read from the server's checkout of the source
//! (`ProjectCheckout`), at the commit the last sync read; a source never
//! synced proposes the default.

use spec_graph_engine::rules::Scope;

/// How requirements may be asked to be traced.
const TRACE: [&str; 4] = ["auto", "strict", "mixed", "none"];

/// A scope as the engine reads it: `gears/a gears/b`, or `--docs-root docs
/// --name LABEL .`, with `--trace MODE` in either.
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
        let mut gears = Vec::new();
        let mut words = text.split_whitespace();
        while let Some(word) = words.next() {
            let option = match word {
                "--docs-root" => &mut root,
                "--name" => &mut name,
                "--trace" => &mut trace,
                _ if word.starts_with('-') => return Err(format!("no option `{word}`")),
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
        }
        if let Some(mode) = trace.as_deref().filter(|m| !TRACE.contains(m)) {
            return Err(format!("--trace {mode}: one of {}", TRACE.join(", ")));
        }
        let scope = if let Some(root) = root {
            let folder = root.trim_matches('/').to_owned();
            if folder.is_empty() || folder == "." {
                return Err("--docs-root: a folder of the repository".to_owned());
            }
            let project = name.unwrap_or_else(|| folder.clone());
            Scope::Documents { project, folder }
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

    /// The documents' folder; `None` for gears.
    pub fn root(&self) -> Option<&str> {
        match &self.scope {
            Scope::Documents { folder, .. } => Some(folder),
            Scope::Gears(_) => None,
        }
    }
}

/// What the setup proposes when the repository says nothing.
pub const DEFAULT_SCOPE: &str = "--docs-root docs --name docs .";

/// The registries a repository's root may keep, the first found wins.
pub const MANIFESTS: &[&str] = &[
    ".cypilot/config/artifacts.toml",
    ".cf-studio/config/artifacts.toml",
];

/// A scope read off a registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// The deepest directory holding every registered document.
    pub docs_root: String,
    /// The graph's label: the first system's slug.
    pub name: String,
}

impl Proposal {
    /// The scope as the spec-graph service takes it.
    pub fn scope(&self) -> String {
        format!("--docs-root {} --name {} .", self.docs_root, self.name)
    }
}

/// The scope a registry's text proposes; `None` when it does not parse,
/// names no system, or its documents share no directory below the root.
pub fn propose(manifest: &str) -> Option<Proposal> {
    let doc = manifest.parse::<toml_edit::DocumentMut>().ok()?;
    let systems = doc.get("systems")?.as_array_of_tables()?;
    let mut name = None;
    let mut dirs: Vec<Vec<String>> = Vec::new();
    for system in systems.iter() {
        if name.is_none() {
            name = label(system);
        }
        collect_dirs(system, &mut dirs);
    }
    let docs_root = common_parent(&dirs)?;
    let name = name.unwrap_or_else(|| {
        docs_root
            .rsplit('/')
            .next()
            .unwrap_or("docs")
            .to_lowercase()
    });
    Some(Proposal { docs_root, name })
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
    let name = text("name")?;
    let slug: String = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("-");
    (!slug.is_empty()).then_some(slug)
}

/// The directory of every artifact of `system` and of its children, at any
/// depth, as path segments; a system with no artifacts counts its
/// `artifacts_dir`.
fn collect_dirs(system: &toml_edit::Table, out: &mut Vec<Vec<String>>) {
    let before = out.len();
    if let Some(artifacts) = system.get("artifacts").and_then(|a| a.as_array_of_tables()) {
        for artifact in artifacts.iter() {
            if let Some(path) = artifact.get("path").and_then(toml_edit::Item::as_str) {
                let mut dir = segments(path);
                dir.pop(); // the file
                out.push(dir);
            }
        }
    }
    if let Some(children) = system.get("children").and_then(|c| c.as_array_of_tables()) {
        for child in children.iter() {
            collect_dirs(child, out);
        }
    }
    if out.len() == before
        && let Some(dir) = system
            .get("artifacts_dir")
            .and_then(toml_edit::Item::as_str)
    {
        out.push(segments(dir));
    }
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

    #[test]
    fn learns_registry_proposes_its_architecture_directory() {
        let p = propose(LEARN).expect("a proposal");
        assert_eq!(p.docs_root, "documentation/architecture");
        assert_eq!(p.name, "learn");
        assert_eq!(
            p.scope(),
            "--docs-root documentation/architecture --name learn ."
        );
    }

    #[test]
    fn the_root_is_the_deepest_directory_holding_every_document() {
        let p = propose(
            "[[systems]]\nname = \"Shop Front\"\n\n[[systems.artifacts]]\n\
             path = \"specs/shop/features/a.md\"\nkind = \"FEATURE\"\n\n\
             [[systems.artifacts]]\npath = \"specs/shop/features/b.md\"\nkind = \"FEATURE\"\n",
        )
        .expect("a proposal");
        assert_eq!(p.docs_root, "specs/shop/features");
        assert_eq!(p.name, "shop-front", "no slug: the name, dashed");
    }

    #[test]
    fn two_systems_share_their_common_parent_and_the_first_names_it() {
        let p = propose(
            "[[systems]]\nslug = \"api\"\n[[systems.artifacts]]\npath = \"docs/api/PRD.md\"\nkind = \"PRD\"\n\
             [[systems]]\nslug = \"ui\"\n[[systems.artifacts]]\npath = \"docs/ui/PRD.md\"\nkind = \"PRD\"\n",
        )
        .expect("a proposal");
        assert_eq!(p.scope(), "--docs-root docs --name api .");
    }

    #[test]
    fn a_system_without_artifacts_counts_its_artifacts_dir() {
        let p = propose("[[systems]]\nslug = \"x\"\nartifacts_dir = \"architecture/\"\n")
            .expect("a proposal");
        assert_eq!(p.docs_root, "architecture");
    }

    #[test]
    fn a_scope_is_a_folder_of_documents_or_gears() {
        let read = |text: &str| Reading::parse(text).map(|r| (format!("{:?}", r.scope), r.trace));
        assert_eq!(
            read("--docs-root docs/ --name 'shop' . --trace mixed"),
            Ok((
                "Documents { project: \"shop\", folder: \"docs\" }".to_owned(),
                Some("mixed".to_owned())
            ))
        );
        assert_eq!(
            read("--docs-root docs").map(|r| r.0),
            Ok("Documents { project: \"docs\", folder: \"docs\" }".to_owned())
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
        assert!(Reading::parse(DEFAULT_SCOPE).is_ok());
    }

    #[test]
    fn nothing_to_propose_falls_to_the_default() {
        for text in [
            "",
            "not = [toml",
            "[[ignore]]\npatterns = []\n",
            // Documents at the root share no directory below it.
            "[[systems]]\nslug = \"x\"\n[[systems.artifacts]]\npath = \"PRD.md\"\nkind = \"PRD\"\n\
             [[systems.artifacts]]\npath = \"docs/DESIGN.md\"\nkind = \"DESIGN\"\n",
        ] {
            assert_eq!(propose(text), None, "{text:?}");
        }
        assert_eq!(DEFAULT_SCOPE, "--docs-root docs --name docs .");
    }
}
