//! The kits' vocabulary, read from the kits themselves, and where the core's
//! files name it: what the core-to-kit ratchet (`core_kit_tests.rs`) holds
//! against its allowlists (ADR-0079, `docs/design/core-names-no-kit.md`).
//!
//! The vocabulary is read, not written down: from every kit's `kit.json`
//! (its slug, the gears and REST domains its routes and permissions name, its
//! MCP tools, inbox sources and screens) and from every kit crate (its crate
//! name, the gears it declares, the API domains, task types, privileges and
//! driver instance ids it declares as constants), and the slugs of the
//! official shelf Studio ships (`shelves/official.json`). A kit added
//! tomorrow is looked for tomorrow.
//!
//! Each name is looked for in the form that cannot be an ordinary word
//! ([`Form`]): a one-word slug only as a whole string, a gear name or a task
//! type as a token inside a string, a type namespace by its prefix, a crate
//! by its identifier in code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::rust_code::{bare_paths, crate_paths, declared_gear_names, production_code};

/// How a name is looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    /// A whole string literal (`"delivery"`): a one-word name, too common a
    /// word to look for inside text.
    Exact,
    /// A token inside a string literal, not inside a longer name
    /// (`"/studio-llm/v1/…"`; `studio-llm` is not in `studio-llm-proxy`, and
    /// `catalog.sync` is not in `catalog.sync.later`).
    Token,
    /// Text that ends in its own separator, inside a string literal, not
    /// after a longer name: a type namespace (`gts.cf.studio.kit_mna.…`), a
    /// kit's folder (`kits/ide/…`).
    Prefix,
    /// A screen route at a literal's start (`"/space"`, `"/space/…"`).
    Route,
    /// A privilege on a kit's resource, as a whole literal (`"cost.view"`).
    /// The needle's text is `cost.*`.
    Privilege,
    /// An identifier in code, outside strings and comments (`ide_kit`).
    Ident,
    /// A path into a kit gear's module from the core (`crate::<module>::…`;
    /// in the crate root, a bare `<module>::…`). The needle's text is
    /// `crate::<module>`.
    ModulePath,
}

/// One name of one kit.
#[derive(Clone, Debug)]
pub(super) struct Needle {
    pub text: String,
    pub form: Form,
    /// The kit it is a name of (its slug, or its gear's module under `src/`).
    pub kit: String,
    /// What the name is, for the reader: `slug`, `gear`, `task type`, ….
    pub what: &'static str,
}

/// Every kit's names, one needle per text (the first kit that has it).
#[derive(Debug, Default)]
pub(super) struct Vocabulary {
    pub needles: Vec<Needle>,
}

/// A route's first segment the shell itself uses for levels and placements:
/// never a kit's tab.
const SHELL_WORDS: &[&str] = &[
    "platform",
    "organization",
    "workspace",
    "project",
    "projects",
    "product",
    "main",
    "settings",
    "hidden",
];

impl Vocabulary {
    fn add(&mut self, text: impl Into<String>, form: Form, kit: &str, what: &'static str) {
        let text = text.into();
        if text.len() < 3 || self.needles.iter().any(|n| n.text == text) {
            return;
        }
        self.needles.push(Needle {
            text,
            form,
            kit: kit.to_owned(),
            what,
        });
    }

    /// A one-word name as a whole literal; a longer one (`project-git`,
    /// `deploy_request`) also inside text.
    fn add_name(&mut self, text: &str, kit: &str, what: &'static str) {
        let form = if text.contains(['-', '_', '.']) {
            Form::Token
        } else {
            Form::Exact
        };
        self.add(text, form, kit, what);
    }

    /// The kits' vocabulary, read from the repository: `crate_root` is
    /// studio-backend's (`CARGO_MANIFEST_DIR`), and `kit_gears` the modules
    /// under `src/` that are still a kit's gear.
    pub fn read(crate_root: &Path, kit_gears: &[&str]) -> Self {
        let src = crate_root.join("src");
        let core = core_names(&src, kit_gears);
        let shell_tabs = shell_tabs(crate_root);
        let mut v = Self::default();

        let mut manifests: Vec<PathBuf> = crate::kits_layout::kit_dirs(crate_root)
            .into_iter()
            .map(|k| k.join("kit.json"))
            .collect();
        manifests.extend(files_in(&src.join("kit_registry").join("builtin")));
        let mut kit_gear_names: Vec<(String, String)> = Vec::new();
        let mut privileges: Vec<(String, String)> = Vec::new();
        let mut slugs: Vec<String> = Vec::new();

        for file in &manifests {
            let text =
                std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            let kit: Value =
                serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            let slug = kit["slug"]
                .as_str()
                .unwrap_or_else(|| panic!("{}: no slug", file.display()))
                .to_owned();
            slugs.push(slug.clone());
            v.add_name(&slug, &slug, "slug");
            if !slug.contains('-') {
                // A one-word slug's folder and file names: `kits/ide/`,
                // `mna.kit.gdl`.
                v.add(format!("kits/{slug}/"), Form::Prefix, &slug, "kit folder");
                v.add(format!("{slug}.kit."), Form::Prefix, &slug, "kit file");
            }
            let snake = slug.replace('-', "_");
            v.add(
                format!("cf.studio.{snake}."),
                Form::Prefix,
                &slug,
                "type namespace",
            );
            v.add(
                format!("cf.studio.kit_{snake}."),
                Form::Prefix,
                &slug,
                "type namespace",
            );

            let gears = kit["gears"].as_array().cloned().unwrap_or_default();
            let mut rest_paths: Vec<String> = Vec::new();
            for gear in &gears {
                if let Some(name) = gear["gear"].as_str() {
                    kit_gear_names.push((name.to_owned(), slug.clone()));
                }
                rest_paths.extend(strings(&gear["routes"]));
                for tool in strings(&gear["mcp_tools"]) {
                    v.add_name(&tool, &slug, "MCP tool");
                }
            }
            for side in ["reads", "writes"] {
                rest_paths.extend(strings(&kit["permissions"][side]));
            }
            for tool in kit["mcp_tools"].as_array().into_iter().flatten() {
                if let Some(name) = tool["name"].as_str() {
                    v.add_name(name, &slug, "MCP tool");
                }
            }
            for source in kit["inbox"].as_array().into_iter().flatten() {
                if let Some(id) = source["id"].as_str() {
                    v.add_name(id, &slug, "inbox source");
                }
                if let Some(path) = source["path"].as_str() {
                    rest_paths.push(path.to_owned());
                }
            }
            for route in rest_paths {
                // `GET /studio-llm/v1/…` or `/studio-llm/v1/…`: the domain.
                let path = route.split_whitespace().last().unwrap_or_default();
                let Some(path) = path.strip_prefix('/') else {
                    continue;
                };
                if let Some(domain) = path.split('/').next().filter(|d| !d.is_empty()) {
                    kit_gear_names.push((domain.to_owned(), slug.clone()));
                }
            }
            for screen in kit["screens"].as_array().into_iter().flatten() {
                if let Some(mfe) = screen["mfe"].as_str() {
                    v.add_name(mfe, &slug, "screen package");
                }
                if let Some(route) = screen["route"].as_str() {
                    v.add(route, Form::Route, &slug, "screen route");
                    let tab = route.rsplit('/').next().unwrap_or_default();
                    if !SHELL_WORDS.contains(&tab) && !shell_tabs.contains(tab) {
                        v.add(tab, Form::Exact, &slug, "screen tab");
                    }
                }
            }

            // The kit's crate, when its backend is one.
            let backend = file.with_file_name("backend");
            if crate::kits_layout::is_kit_crate(&backend) {
                let crate_name = package_name(&backend.join("Cargo.toml"))
                    .unwrap_or_else(|| panic!("{}: no package name", backend.display()));
                v.add(
                    crate_name.replace('-', "_"),
                    Form::Ident,
                    &slug,
                    "kit crate",
                );
                v.add_name(&crate_name, &slug, "kit crate");
                v.add_name(&crate_name.replace('-', "_"), &slug, "kit crate");
                let declared = declarations(&rust_files_in(&backend.join("src")));
                for name in declared.gears {
                    kit_gear_names.push((name, slug.clone()));
                }
                for task in declared.task_types {
                    v.add_name(&task, &slug, "task type");
                }
                for id in declared.instance_ids {
                    v.add(id, Form::Prefix, &slug, "driver instance id");
                }
                for p in declared.privileges {
                    privileges.push((p, slug.clone()));
                }
            }
        }

        // The official shelf Studio ships (`shelves/official.json`): kits in
        // their own repositories, which only that file names. Each slug is
        // looked for as a built-in kit's is, with its folder and file names.
        let shelf = crate_root.join("shelves").join("official.json");
        let text =
            std::fs::read_to_string(&shelf).unwrap_or_else(|e| panic!("{}: {e}", shelf.display()));
        let official: Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", shelf.display()));
        for kit in official.as_array().into_iter().flatten() {
            let Some(slug) = kit["slug"].as_str() else {
                continue;
            };
            v.add_name(slug, slug, "official kit");
            if !slug.contains('-') {
                v.add(format!("kits/{slug}/"), Form::Prefix, slug, "kit folder");
                v.add(format!("{slug}.kit."), Form::Prefix, slug, "kit file");
            }
        }

        // A kit's gear still under `src/`: its declarations, and the paths
        // into its module.
        for module in kit_gears {
            let declared = declarations(&rust_files_in(&src.join(module)));
            for name in declared.gears {
                kit_gear_names.push((name, (*module).to_owned()));
            }
            for task in declared.task_types {
                v.add_name(&task, module, "task type");
            }
            for p in declared.privileges {
                privileges.push((p, (*module).to_owned()));
            }
            v.add(
                format!("crate::{module}"),
                Form::ModulePath,
                module,
                "kit gear module",
            );
        }

        // Gears and REST domains: a kit's, unless the core has it (a kit's
        // routes name core domains too: `/studio-tasks/v1/…`).
        for (name, kit) in &kit_gear_names {
            if core.gears.contains(name) {
                continue;
            }
            v.add(name, Form::Token, kit, "gear or REST domain");
            if let Some(rest) = name.strip_prefix("studio-") {
                let ns = format!("cf.studio.{}.", rest.replace('-', "_"));
                if !core.namespaces.contains(&ns) {
                    v.add(ns, Form::Prefix, kit, "type namespace");
                }
            }
        }

        // A privilege is a kit's when its resource is a word of that kit's
        // names and of no core gear's (`cost.view`: `org-costs`;
        // `document.edit`: `studio-documents`; not `session.open`).
        let kit_words: BTreeSet<String> = kit_gear_names
            .iter()
            .map(|(n, _)| n.as_str())
            .chain(slugs.iter().map(String::as_str))
            .flat_map(|n| n.split('-'))
            .map(str::to_owned)
            .collect();
        for (privilege, kit) in privileges {
            let Some((resource, _)) = privilege.split_once('.') else {
                continue;
            };
            let plural = format!("{resource}s");
            let words = [resource, plural.as_str()];
            if words.iter().any(|w| kit_words.contains(*w))
                && !words.iter().any(|w| core.words.contains(*w))
            {
                v.add(format!("{resource}.*"), Form::Privilege, &kit, "privilege");
            }
        }
        v
    }

    /// How often each needle is in a file's code and string literals, by its
    /// text. `root` is the crate root (`lib.rs`, `main.rs`), where a bare
    /// `<module>::…` path means `crate::<module>::…`.
    pub fn count(&self, code: &str, literals: &[String], root: bool) -> BTreeMap<String, u32> {
        let mut out: BTreeMap<String, u32> = BTreeMap::new();
        for literal in literals {
            for needle in &self.needles {
                let n = needle.in_literal(literal);
                if n > 0 {
                    *out.entry(needle.text.clone()).or_default() += n;
                }
            }
        }
        let mut modules: Vec<String> = crate_paths(code).into_iter().map(|(m, _)| m).collect();
        modules.extend(grouped_crate_modules(code));
        if root {
            modules.extend(bare_paths(code));
        }
        for needle in &self.needles {
            let n = match needle.form {
                Form::Ident => tokens(code, &needle.text, |c| {
                    c.is_ascii_alphanumeric() || c == '_'
                }),
                Form::ModulePath => {
                    let module = needle.text.trim_start_matches("crate::");
                    count_u32(modules.iter().filter(|m| *m == module).count())
                }
                _ => 0,
            };
            if n > 0 {
                *out.entry(needle.text.clone()).or_default() += n;
            }
        }
        out
    }
}

impl Needle {
    /// How often this needle is in one string literal.
    pub fn in_literal(&self, literal: &str) -> u32 {
        let name_part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        match self.form {
            Form::Exact => u32::from(literal == self.text),
            Form::Token if self.text.contains('.') => {
                tokens(literal, &self.text, |c| name_part(c) || c == '.')
            }
            Form::Token => tokens(literal, &self.text, name_part),
            Form::Prefix => count_u32(
                literal
                    .match_indices(self.text.as_str())
                    .filter(|(at, _)| {
                        literal[..*at]
                            .chars()
                            .next_back()
                            .is_none_or(|c| !name_part(c))
                    })
                    .count(),
            ),
            Form::Route => {
                let rest = literal.strip_prefix(self.text.as_str());
                u32::from(rest.is_some_and(|r| r.is_empty() || r.starts_with(['/', '?', '#'])))
            }
            Form::Privilege => {
                let resource = self.text.trim_end_matches(".*");
                u32::from(
                    literal
                        .strip_prefix(resource)
                        .and_then(|r| r.strip_prefix('.'))
                        .is_some_and(|action| {
                            !action.is_empty()
                                && action
                                    .chars()
                                    .all(|c| c.is_ascii_lowercase() || c == '_' || c == '*')
                        }),
                )
            }
            Form::Ident | Form::ModulePath => 0,
        }
    }
}

/// The modules a grouped `use crate::{a::x, b::{y, z}};` names (`a`, `b`),
/// which `crate_paths` does not read.
fn grouped_crate_modules(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in code.match_indices("crate::{") {
        let before_ok = code[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
        if !before_ok {
            continue;
        }
        let group = &code[at + "crate::{".len()..];
        let (mut depth, mut member) = (0usize, String::new());
        for c in group.chars() {
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => break,
                '}' => depth -= 1,
                ',' if depth == 0 => member.clear(),
                _ => {}
            }
            if depth == 0 && c != ',' && c != '}' {
                member.push(c);
                // A member that is a path (`a::…`) names module `a`.
                if let Some(module) = member.trim_start().strip_suffix("::")
                    && !module.is_empty()
                    && !module.contains(':')
                {
                    out.push(module.to_owned());
                }
            }
        }
    }
    out
}

fn count_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// How often `needle` is in `text` with no `part` character on either side.
fn tokens(text: &str, needle: &str, part: impl Fn(char) -> bool) -> u32 {
    count_u32(
        text.match_indices(needle)
            .filter(|(at, _)| {
                text[..*at].chars().next_back().is_none_or(|c| !part(c))
                    && text[at + needle.len()..]
                        .chars()
                        .next()
                        .is_none_or(|c| !part(c))
            })
            .count(),
    )
}

/// The strings of a JSON array (none for anything else).
fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// `[package] name` of a `Cargo.toml`.
fn package_name(cargo_toml: &Path) -> Option<String> {
    let text = std::fs::read_to_string(cargo_toml).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(value) = line.strip_prefix("name") {
            let value = value
                .trim_start()
                .strip_prefix('=')?
                .trim()
                .trim_matches('"');
            return Some(value.to_owned());
        }
    }
    None
}

/// The files of a folder, sorted (none when it is not there).
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out
}

/// Every file under a folder, sorted.
pub(super) fn walk(dir: &Path) -> Vec<PathBuf> {
    fn go(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                go(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    go(dir, &mut out);
    out.sort();
    out
}

/// A test file by its name: `*tests.rs`, `*_test.rs`.
pub(super) fn is_test_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.ends_with("tests.rs") || name.ends_with("_test.rs")
}

/// The production `.rs` files under a folder.
fn rust_files_in(dir: &Path) -> Vec<PathBuf> {
    walk(dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "rs") && !is_test_file(p))
        .collect()
}

/// What a kit's code declares as data, in its production code.
#[derive(Default)]
struct Declared {
    /// `#[toolkit::gear(name = "…")]` and `ApiDomain("…")`.
    gears: Vec<String>,
    /// `const …TASK_TYPE: &str = "…"` and `task_type: "…"`.
    task_types: Vec<String>,
    /// `const …PRIVILEGE…: &str = "…"`.
    privileges: Vec<String>,
    /// `const …INSTANCE_ID: &str = "…"`, as the prefix of its last part
    /// (`cf.studio._.gitea_connector.`).
    instance_ids: Vec<String>,
}

fn declarations(files: &[PathBuf]) -> Declared {
    let mut out = Declared::default();
    let texts: Vec<String> = files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .collect();
    let mut consts: BTreeMap<String, String> = BTreeMap::new();
    let mut domain_args: Vec<String> = Vec::new();
    for text in &texts {
        out.gears.extend(declared_gear_names(text));
        let masked = production_code(text).masked;
        for (name, value) in str_consts(text, &masked) {
            consts.insert(name, value);
        }
        for arg in call_args(text, &masked, "ApiDomain(") {
            domain_args.push(arg);
        }
        for value in field_literals(text, &masked, "task_type:") {
            out.task_types.push(value);
        }
    }
    for arg in domain_args {
        // `ApiDomain("studio-x")`, or `ApiDomain(GEAR)` with the constant's value.
        match arg.strip_prefix('"').and_then(|a| a.strip_suffix('"')) {
            Some(lit) => out.gears.push(lit.to_owned()),
            None => out.gears.extend(consts.get(arg.as_str()).cloned()),
        }
    }
    for (name, value) in consts {
        if name.ends_with("TASK_TYPE") {
            out.task_types.push(value);
        } else if name.contains("PRIVILEGE") {
            out.privileges.push(value);
        } else if name.ends_with("INSTANCE_ID") {
            let last = value
                .trim_end_matches('~')
                .rsplit('~')
                .next()
                .unwrap_or_default();
            // `cf.studio._.gitea_connector.v1` → `cf.studio._.gitea_connector.`
            if let Some((stem, _version)) = last.rsplit_once('.')
                && stem.starts_with("cf.")
            {
                out.instance_ids.push(format!("{stem}."));
            }
        }
    }
    out
}

/// `const NAME: &str = "value";` in production code.
fn str_consts(text: &str, masked: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (at, _) in masked.match_indices("const ") {
        let rest = &masked[at + 6..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let after = rest[name.len()..].trim_start();
        let Some(after) = after.strip_prefix(':') else {
            continue;
        };
        let after = after.trim_start();
        if !after.starts_with("&str") && !after.starts_with("&'static str") {
            continue;
        }
        let Some(eq) = after.find('=') else { continue };
        let value_at = masked.len() - after.len() + eq + 1;
        if let Some(value) = literal_at(text, masked, value_at) {
            out.push((name, value));
        }
    }
    out
}

/// The string literal that starts after whitespace at `from`, read from the
/// text (`masked` blanks its insides but keeps its quotes).
fn literal_at(text: &str, masked: &str, from: usize) -> Option<String> {
    let rest = &masked[from..];
    let open = from + (rest.len() - rest.trim_start().len());
    if masked.as_bytes().get(open) != Some(&b'"') {
        return None;
    }
    let close = open + 1 + masked[open + 1..].find('"')?;
    Some(text[open + 1..close].to_owned())
}

/// The first argument of every call `name` in production code: a string
/// literal with its quotes, or an identifier.
fn call_args(text: &str, masked: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in masked.match_indices(name) {
        let from = at + name.len();
        if let Some(lit) = literal_at(text, masked, from) {
            out.push(format!("\"{lit}\""));
        } else {
            let ident: String = masked[from..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !ident.is_empty() {
                out.push(ident);
            }
        }
    }
    out
}

/// The string literal after every `field` (`task_type:`) in production code.
fn field_literals(text: &str, masked: &str, field: &str) -> Vec<String> {
    masked
        .match_indices(field)
        .filter_map(|(at, _)| literal_at(text, masked, at + field.len()))
        .collect()
}

/// What the core has of its own, which a kit's routes may name too.
struct CoreNames {
    /// Its gears' names and API domains.
    gears: BTreeSet<String>,
    /// The words of those (`studio-session`: `session`).
    words: BTreeSet<String>,
    /// `cf.studio.<gear>.` of each.
    namespaces: BTreeSet<String>,
}

fn core_names(src: &Path, kit_gears: &[&str]) -> CoreNames {
    let mut gears: BTreeSet<String> = crate::api_contract::DOMAINS
        .iter()
        .map(|d| (*d).to_owned())
        .collect();
    for file in rust_files_in(src) {
        let in_kit_gear = kit_gears.iter().any(|m| file.starts_with(src.join(m)));
        if in_kit_gear {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&file) {
            gears.extend(declared_gear_names(&text));
        }
    }
    let words = gears
        .iter()
        .flat_map(|g| g.split('-'))
        .map(str::to_owned)
        .collect();
    let namespaces = gears
        .iter()
        .filter_map(|g| g.strip_prefix("studio-"))
        .map(|g| format!("cf.studio.{}.", g.replace('-', "_")))
        .collect();
    CoreNames {
        gears,
        words,
        namespaces,
    }
}

/// The last route segment of every screen the shell draws itself: a
/// presentation without a `kit` in a portal package's `mfe.json`.
fn shell_tabs(crate_root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (_, dir) in crate::kits_layout::portal_mfe_packages(crate_root) {
        let Ok(text) = std::fs::read_to_string(dir.join("mfe.json")) else {
            continue;
        };
        let Ok(mfe) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        for ext in mfe["extensions"].as_array().into_iter().flatten() {
            let presentation = &ext["presentation"];
            if presentation["kit"].is_string() {
                continue;
            }
            if let Some(route) = presentation["route"].as_str() {
                out.insert(route.rsplit('/').next().unwrap_or_default().to_owned());
            }
        }
    }
    out
}

/// One file's code and literals, production and test apart. A Rust file is
/// read by [`production_code`]; a data file (`.json`, `.toml`, `.gdl`,
/// `.txt`) has no code, and its literals are its quoted strings and, for a
/// `.txt`, the words of its lines that are not comments.
pub(super) struct FileParts {
    pub code: String,
    pub literals: Vec<String>,
    pub test_code: String,
    pub test_literals: Vec<String>,
}

pub(super) fn rust_parts(path: &Path, text: &str) -> FileParts {
    let parts = production_code(text);
    if is_test_file(path) {
        // A test file is test code whole.
        let mut literals = parts.literals;
        literals.extend(parts.test_literals);
        return FileParts {
            code: String::new(),
            literals: Vec::new(),
            test_code: format!("{}\n{}", parts.masked, parts.test_masked),
            test_literals: literals,
        };
    }
    FileParts {
        code: parts.masked,
        literals: parts.literals,
        test_code: parts.test_masked,
        test_literals: parts.test_literals,
    }
}

/// A data file's literals (see [`FileParts`]).
pub(super) fn data_literals(path: &Path, text: &str) -> Vec<String> {
    if path.extension().is_some_and(|e| e == "txt") {
        return text
            .lines()
            .map(|line| line.split('#').next().unwrap_or(""))
            .flat_map(str::split_whitespace)
            .map(str::to_owned)
            .collect();
    }
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        // A quoted string ends on its line; a lone quote opens nothing.
        let mut rest = line;
        while let Some(open) = rest.find('"') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('"') else { break };
            out.push(after[..close].to_owned());
            rest = &after[close + 1..];
        }
    }
    out
}
