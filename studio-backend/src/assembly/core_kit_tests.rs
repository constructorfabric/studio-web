//! The core knows no kit (ADR-0079): ratchets on the references that are
//! still there (`docs/design/core-names-no-kit.md`).
//!
//! The main one reads the kits' vocabulary from the kits themselves
//! (`core_kit_names.rs`: every `kit.json`, every kit crate's declarations,
//! the official shelf's file) and counts, file by file, where the core's files under `src/` name it: in
//! string literals, as identifiers (`ide_kit`), as paths into a kit gear's
//! module. Production code and test code are counted apart, each against its
//! own allowlist, one `file token count` line per pair:
//!
//! * `core_kit_allowlist.txt` — production code (outside `#[cfg(test)]`
//!   items and test files), and the data files it compiles in;
//! * `core_kit_allowlist_tests.txt` — test code, and its data files
//!   (`tools_order.txt`, the golden files).
//!
//! A count above the list's fails (a new reference), and so does one below
//! it or a listed pair the code no longer has (a stale line): the lists only
//! shrink. When other work moved the counts without adding a reference,
//! rewrite both lists from the code, keeping each line's reason:
//!
//! ```text
//! UPDATE_KIT_ALLOWLIST=1 cargo test --lib assembly::core_kit
//! ```
//!
//! Three tables read from the code at build time (`build.rs`) back the
//! older, narrower checks below: `MODULE_REFS` (which module names which as
//! `crate::<module>::…`), `MODULE_NAME_REFS` (a gear's name or REST path in a
//! string) and `MODULE_SLUG_REFS` (a built-in kit's slug as a string), and
//! the kit registry's own stricter rule ([`the_kit_registry_names_no_kit`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use super::manifest::{KIT_REGISTRY_SLUG_REFS, MODULE_NAME_REFS, MODULE_REFS, MODULE_SLUG_REFS};

// The lexer `build.rs` reads the crate with, shared by `#[path]`.
#[path = "../../build/rust_code.rs"]
#[allow(dead_code)]
mod rust_code;

#[path = "core_kit_names.rs"]
mod core_kit_names;

use core_kit_names::{Form, Vocabulary};

/// The kit registry: held to its own, stricter rule
/// ([`the_kit_registry_names_no_kit`]) instead of the allowlist.
const REGISTRY: &str = "kit_registry";

/// What the kit registry may still name a built-in kit by, file by file: the
/// retired slugs' alias table names the kits they resolve to until step 7
/// of ADR-0071 removes it (#1089). Everything else the registry knows of a
/// built-in kit it reads from that kit's `kit.json`, which the kit's crate
/// registers (`studio_kit_ports::composition::LinkedKit`).
const REGISTRY_MAY_NAME: &[(&str, &str)] = &[
    ("aliases.rs", "delivery"),
    ("aliases.rs", "project-domain-model"),
    ("aliases.rs", "project-git"),
    ("aliases.rs", "project-lifecycle"),
    ("aliases.rs", "project-product"),
    // Not the kit: `delivery` is also one of the library's sections a kit
    // files itself under (`KIT_CATEGORIES`, wave 6d).
    ("manifest.rs", "delivery"),
];

/// The folders under `src/` that are kits' gears (ADR-0079 §7). The built-in
/// kits' functions on the kit-runtime port and the kits moved out of
/// `src/` are crates of their own (`kits/mna/backend/`,
/// `kits/project-lifecycle/backend/`, `kits/constructor-research/backend/`,
/// `kits/assistant/backend/`, `kits/gears-matcher/backend/`,
/// `kits/insight/backend/`, `kits/project-specs/backend/`,
/// `kits/org-costs/backend/`, `kits/ide/backend/`, `kits/project-git/backend/`,
/// `kits/gitea/backend/`, `kits/org-reports/backend/`,
/// `kits/delivery/backend/`, `kits/spec-mapping/backend/`,
/// `kits/project-product/backend/`, `kits/components/backend/`, #1201; the Specs kit's crate holds
/// studio-documents too), the Limits kit's (`kits/quotas/backend/`,
/// ADR-0085), and the Audit kit's from its start
/// (`kits/audit/backend/`, ADR-0092).
const KIT_GEARS: &[&str] = &[];

/// The kits' gear folders moved to the kit's own folder,
/// `kits/<slug>/backend/<module>/` (`crate::kits_layout`), by module. A kit
/// whose backend is a crate of its own has none: it is not this crate's.
fn moved_kit_gears() -> Vec<(String, std::path::PathBuf)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for backend in crate::kits_layout::rust_source_roots(root)
        .into_iter()
        .skip(1)
        .filter(|b| !crate::kits_layout::is_kit_crate(b))
    {
        for entry in std::fs::read_dir(&backend).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                out.push((
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                ));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_kit_gear_folder_exists() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let moved = moved_kit_gears();
    for kit in KIT_GEARS {
        assert!(
            src.join(kit).is_dir() || moved.iter().any(|(m, _)| m == kit),
            "neither src/{kit} nor kits/<slug>/backend/{kit} exists: take it out of KIT_GEARS"
        );
    }
}

/// A kit whose backend is a crate of its own reaches the core only through
/// `studio-kit-ports` (issue #1158): its manifest does not name this crate,
/// and its code does not name this library.
#[test]
fn a_kit_crate_names_only_the_ports() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates: Vec<std::path::PathBuf> = crate::kits_layout::rust_source_roots(root)
        .into_iter()
        .skip(1)
        .filter(|b| crate::kits_layout::is_kit_crate(b))
        .collect();
    for kit in [
        "vendor-code",
        "spec-graph",
        "mna",
        "dependency-map",
        "project-lifecycle",
        "constructor-research",
        "assistant",
        "gears-matcher",
        "insight",
        "project-specs",
        "org-costs",
        "ide",
        "project-git",
        "gitea",
        "delivery",
        "spec-mapping",
        "audit",
        "quotas",
    ] {
        assert!(
            crates.iter().any(|b| b.ends_with(format!("{kit}/backend"))),
            "kits/{kit}/backend is a crate of its own"
        );
    }
    for backend in crates {
        let manifest = std::fs::read_to_string(backend.join("Cargo.toml")).unwrap();
        // Its manifest without comments: what it depends on.
        let manifest: String = manifest
            .lines()
            .map(|l| l.split('#').next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !manifest.contains("cf-studio-backend") && manifest.contains("studio-kit-ports"),
            "{}: a kit's crate depends on studio-kit-ports, never on cf-studio-backend",
            backend.display()
        );
        let mut files = Vec::new();
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        walk(&backend.join("src"), &mut files);
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(
                !text.contains("cf_studio_backend"),
                "{} names the core's library; use studio_kit_ports",
                file.display()
            );
        }
    }
}

/// A crate the kits share (`kits/shared/<crate>`, the catalogue graph's
/// vocabulary among them) is held to a kit crate's rule: it reaches the core
/// only through `studio-kit-ports`. The core does not depend on one: what it
/// needs of one it reads through a port's registrations.
#[test]
fn a_crate_the_kits_share_names_only_the_ports_and_the_core_names_none() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let without_comments = |text: &str| -> String {
        text.lines()
            .map(|l| l.split('#').next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        !manifest_dependencies(
            root,
            &["dependencies", "dev-dependencies", "build-dependencies"]
        )
        .iter()
        .any(|(_, path)| path.contains("kits/shared/")),
        "the core depends on no crate the kits share"
    );
    let shared = root.join("../kits/shared");
    let crates: Vec<std::path::PathBuf> = std::fs::read_dir(&shared)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("Cargo.toml").is_file())
        .collect();
    assert!(
        crates.iter().any(|c| c.ends_with("catalog-graph")),
        "kits/shared/catalog-graph is a crate the kits share"
    );
    for krate in crates {
        let manifest = std::fs::read_to_string(krate.join("Cargo.toml")).unwrap();
        let manifest = without_comments(&manifest);
        assert!(
            !manifest.contains("cf-studio-backend")
                && !manifest.contains("/backend\"")
                && manifest.contains("studio-kit-ports"),
            "{}: a crate the kits share depends on studio-kit-ports, never on \
             cf-studio-backend nor a kit's crate",
            krate.display()
        );
    }
}

/// The dependencies the `Cargo.toml` in `dir` names in the tables `kinds`
/// (`dependencies`, `dev-dependencies`, `build-dependencies`), the same under
/// each `[target.<cfg>]` after them: each with its package name and its
/// `path`, in the file's order.
fn manifest_dependencies(dir: &std::path::Path, kinds: &[&str]) -> Vec<(String, String)> {
    let manifest: toml_edit::DocumentMut = std::fs::read_to_string(dir.join("Cargo.toml"))
        .unwrap()
        .parse()
        .expect("a Cargo.toml reads");
    let mut tables: Vec<&toml_edit::Table> = kinds
        .iter()
        .filter_map(|k| manifest.get(k).and_then(|t| t.as_table()))
        .collect();
    if let Some(targets) = manifest.get("target").and_then(|t| t.as_table()) {
        for (_, target) in targets.iter() {
            tables.extend(
                kinds
                    .iter()
                    .filter_map(|k| target.get(k).and_then(|t| t.as_table())),
            );
        }
    }
    let mut out = Vec::new();
    for table in tables {
        for (name, dep) in table.iter() {
            let package = dep.get("package").and_then(|p| p.as_str()).unwrap_or(name);
            let path = dep.get("path").and_then(|p| p.as_str()).unwrap_or("");
            out.push((package.to_owned(), path.to_owned()));
        }
    }
    out
}

/// The core depends on no kit's crate (ADR-0079): the kits are the
/// assembly's dependencies (`assembly/Cargo.toml`), so no build of the core
/// links a kit. A test of a kit's code against the core's is the assembly's
/// (`assembly/tests/`).
#[test]
fn the_core_depends_on_no_kit_crate() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let deps = manifest_dependencies(root, &["dependencies", "build-dependencies"]);
    assert!(
        deps.iter().any(|(name, _)| name == "studio-kit-ports"),
        "the core's dependencies are read: {deps:?}"
    );
    for (name, path) in &deps {
        assert!(
            !name.ends_with("-kit") && !path.contains("kits/"),
            "the core depends on `{name}` ({path}): a kit's crate, or a crate under \
             kits/, is the assembly's dependency (assembly/Cargo.toml)"
        );
    }
}

/// The core's own tests link no kit either (`docs/design/core-names-no-kit.md`
/// §3.1): they run on fake kits (`kit_registry::testing`) or read the kits'
/// files from disk, so `cargo test -p cf-studio-backend` passes with no kit
/// linked. A test of the core over the kits the binary links is the
/// assembly's (`assembly/src/core_over_kits/`, `assembly/tests/`).
#[test]
fn the_core_tests_link_no_kit() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let deps = manifest_dependencies(root, &["dev-dependencies"]);
    assert!(
        deps.iter().any(|(name, _)| name == "studio-kit-ports"),
        "the core's dev-dependencies are read: {deps:?}"
    );
    for (name, path) in &deps {
        assert!(
            !name.ends_with("-kit") && !path.contains("kits/"),
            "the core's tests link `{name}` ({path}): a kit's crate, or a crate under kits/; \
             a test that needs the kits the binary links is the assembly's"
        );
    }
}

/// A folder in a kit's `backend/` is a kit's gear: listed in [`KIT_GEARS`],
/// and declared once, in `lib.rs`, by its path.
#[test]
fn a_kit_folder_holds_only_kit_gears() {
    let lib = include_str!("../lib.rs").replace("\r\n", "\n");
    for (module, dir) in moved_kit_gears() {
        assert!(
            KIT_GEARS.contains(&module.as_str()),
            "{} is in a kit's folder but not in KIT_GEARS",
            dir.display()
        );
        let rel = crate::kits_layout::relative_to_crate(
            &dir.join("mod.rs"),
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
        );
        // lib.rs is under src/: `../` + the path from the crate's root.
        let attr = format!("#[path = \"../{rel}\"]\nmod {module};");
        assert!(
            lib.contains(&attr),
            "lib.rs does not declare {module} from its kit's folder: expected `{attr}`"
        );
    }
}

/// The core does not reach into a kit's folder (`kits/`): only the crate
/// root declares a kit's gear folders (`#[path]`) and `kits_layout` says
/// where they are. A kit's `kit.json` is its crate's to register. Test files
/// may read a kit's files, as they read the frontend's.
#[test]
fn the_core_reaches_into_no_kit_folder() {
    const MAY: &[&str] = &["lib.rs", "kits_layout.rs"];
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&src, &mut files);
    let mut stray = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if MAY.contains(&rel.as_str()) || name.ends_with("tests.rs") || name.ends_with("_test.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // Production code only: the file up to its first `#[cfg(test)]`.
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        if code.contains("../kits/") {
            stray.push(rel);
        }
    }
    assert!(
        stray.is_empty(),
        "core files reach into a kit's folder (`../kits/`): {stray:?}. The core knows no kit \
         (ADR-0079): contribute through a core port."
    );
}

// ── The core names no kit: the vocabulary ratchet ──────────────────────────

/// The ratchet's own files, which name what they look for.
const RATCHET_FILES: &[&str] = &[
    "assembly/core_kit_tests.rs",
    "assembly/core_kit_names.rs",
    PRODUCTION_ALLOWLIST,
    TESTS_ALLOWLIST,
];

/// Under `src/`.
const PRODUCTION_ALLOWLIST: &str = "assembly/core_kit_allowlist.txt";
const TESTS_ALLOWLIST: &str = "assembly/core_kit_allowlist_tests.txt";

/// The data files read, besides `.rs`: a data file counts as production when
/// production code names it (`include_str!("ontology.studio.json")`) or
/// it is a gear's descriptor (`gear.gdl`), else as a test's.
const DATA_FILES: &[&str] = &["json", "toml", "gdl", "txt"];

/// `(file under src/, token) → count`.
type Hits = BTreeMap<(String, String), u32>;

struct Scan {
    vocabulary: Vocabulary,
    production: Hits,
    tests: Hits,
    /// How many files under `src/` were read.
    files: usize,
}

fn crate_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The vocabulary and where the core names it, read once for every test.
fn scan() -> &'static Scan {
    static SCAN: OnceLock<Scan> = OnceLock::new();
    SCAN.get_or_init(|| {
        let vocabulary = Vocabulary::read(crate_root(), KIT_GEARS);
        let src = crate_root().join("src");
        let rel = |p: &Path| {
            p.strip_prefix(&src)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/")
        };
        let mut production = Hits::new();
        let mut tests = Hits::new();
        let add = |hits: &mut Hits, file: &str, found: BTreeMap<String, u32>| {
            for (token, n) in found {
                *hits.entry((file.to_owned(), token)).or_default() += n;
            }
        };
        let files: Vec<_> = core_kit_names::walk(&src)
            .into_iter()
            .filter(|p| !RATCHET_FILES.contains(&rel(p).as_str()))
            .collect();
        // Rust first: what production code names decides a data file's side.
        let mut named_by_production: BTreeSet<String> = BTreeSet::new();
        for path in files
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        {
            let file = rel(path);
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let parts = core_kit_names::rust_parts(path, &text);
            let root = file == "lib.rs" || file == "main.rs";
            for literal in &parts.literals {
                named_by_production.insert(literal.rsplit('/').next().unwrap_or("").to_owned());
            }
            add(
                &mut production,
                &file,
                vocabulary.count(&parts.code, &parts.literals, root),
            );
            add(
                &mut tests,
                &file,
                vocabulary.count(&parts.test_code, &parts.test_literals, root),
            );
        }
        for path in &files {
            let is_data = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| DATA_FILES.contains(&e));
            if !is_data {
                continue;
            }
            let file = rel(path);
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let found = vocabulary.count("", &core_kit_names::data_literals(path, &text), false);
            if name == "gear.gdl" || named_by_production.contains(name) {
                add(&mut production, &file, found);
            } else {
                add(&mut tests, &file, found);
            }
        }
        Scan {
            vocabulary,
            production,
            tests,
            files: files.len(),
        }
    })
}

/// One allowlist: the comment block it starts with, and its lines.
struct Allowlist {
    header: Vec<String>,
    /// `(file, token) → (count, reason)`.
    lines: BTreeMap<(String, String), (u32, String)>,
}

fn read_allowlist(file: &str) -> Allowlist {
    let path = crate_root().join("src").join(file);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    let mut header = Vec::new();
    let mut lines = BTreeMap::new();
    for line in text.lines() {
        let (entry, reason) = line.split_once('#').unwrap_or((line, ""));
        let fields: Vec<&str> = entry.split_whitespace().collect();
        if fields.is_empty() {
            if lines.is_empty() {
                header.push(line.to_owned());
            }
            continue;
        }
        let [file, token, count] = fields[..] else {
            panic!("src/{file}: `{line}` is not `file token count  # reason`");
        };
        let count: u32 = count
            .parse()
            .unwrap_or_else(|_| panic!("src/{file}: `{line}`: the count is not a number"));
        lines.insert(
            (file.to_owned(), token.to_owned()),
            (count, reason.trim().to_owned()),
        );
    }
    while header.last().is_some_and(|l| l.trim().is_empty()) {
        header.pop();
    }
    Allowlist { header, lines }
}

/// A new line's reason: a kit's gear still under `src/` is a kit's code.
fn default_reason(file: &str) -> String {
    match KIT_GEARS
        .iter()
        .find(|m| file.starts_with(&format!("{m}/")))
    {
        Some(m) => format!("A: the {m} kit's gear, still under src/ (wave 2a)"),
        None => String::new(),
    }
}

/// The allowlist rewritten from `found`, keeping its header and each line's
/// reason.
fn rewrite_allowlist(file: &str, found: &Hits) {
    let old = read_allowlist(file);
    let mut out = old.header.join("\n");
    out.push_str("\n\n");
    let width = found
        .keys()
        .map(|(f, t)| f.len() + t.len() + 1)
        .max()
        .unwrap_or(0);
    for ((f, t), n) in found {
        let reason = old
            .lines
            .get(&(f.clone(), t.clone()))
            .map(|(_, r)| r.clone())
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| default_reason(f));
        let pair = format!("{f} {t}");
        let line = if reason.is_empty() {
            format!("{pair:width$} {n:>3}")
        } else {
            format!("{pair:width$} {n:>3}  # {reason}")
        };
        out.push_str(line.trim_end());
        out.push('\n');
    }
    std::fs::write(crate_root().join("src").join(file), out)
        .unwrap_or_else(|e| panic!("write src/{file}: {e}"));
}

fn updating() -> bool {
    std::env::var("UPDATE_KIT_ALLOWLIST").is_ok_and(|v| v == "1")
}

/// Hold `found` to the allowlist `file`: equal counts, pair by pair.
fn hold_to_allowlist(found: &Hits, file: &str, side: &str) {
    if updating() {
        rewrite_allowlist(file, found);
        return;
    }
    let allowed = read_allowlist(file).lines;
    let why = |token: &str| {
        scan()
            .vocabulary
            .needles
            .iter()
            .find(|n| n.text == token)
            .map(|n| format!("{} of {}", n.what, n.kit))
            .unwrap_or_default()
    };
    let mut new = Vec::new();
    let mut stale = Vec::new();
    for ((f, t), n) in found {
        let listed = allowed.get(&(f.clone(), t.clone())).map_or(0, |(c, _)| *c);
        if *n > listed {
            new.push(format!("{f} {t}: {n}, listed {listed} ({})", why(t)));
        }
    }
    for ((f, t), (listed, _)) in &allowed {
        let n = found.get(&(f.clone(), t.clone())).copied().unwrap_or(0);
        if n < *listed {
            stale.push(format!("{f} {t}: {n}, listed {listed}"));
        }
    }
    assert!(
        new.is_empty(),
        "the core's {side} names a kit beyond src/{file}:\n  {}\n\
         The core knows no kit (ADR-0079): contribute through a core port instead \
         (docs/design/core-names-no-kit.md). If your change only moved a reference \
         that is listed, rewrite the lists: UPDATE_KIT_ALLOWLIST=1 cargo test --lib \
         assembly::core_kit",
        new.join("\n  ")
    );
    assert!(
        stale.is_empty(),
        "src/{file} lists more than the core's {side} still has:\n  {}\n\
         Lower or remove those lines (UPDATE_KIT_ALLOWLIST=1 cargo test --lib \
         assembly::core_kit rewrites them): the list only shrinks.",
        stale.join("\n  ")
    );
}

/// The core's production code and its tests name no kit beyond their
/// allowlists, over a vocabulary read from the kits.
///
/// One test, not three: the scan reads and tokenizes all of `src/`, and
/// nextest runs every test in a process of its own, so a scan shared by
/// three tests through a `OnceLock` was made three times.
#[test]
fn the_core_and_its_tests_name_no_kit_beyond_their_allowlists() {
    // First, the guard against an empty reading passing everything below.
    the_vocabulary_is_read_from_the_kits();
    hold_to_allowlist(&scan().production, PRODUCTION_ALLOWLIST, "production code");
    hold_to_allowlist(&scan().tests, TESTS_ALLOWLIST, "test code");
}

/// Guard against an empty reading passing the allowlists: the vocabulary
/// has every form, and a kit crate's names, read from the crate.
fn the_vocabulary_is_read_from_the_kits() {
    let v = &scan().vocabulary;
    let has = |text: &str, form: Form| v.needles.iter().any(|n| n.text == text && n.form == form);
    // A kit's slug (kit.json), its crate (Cargo.toml) and the API domain its
    // crate submits (`ApiDomain("studio-llm")`, not its gear's name).
    assert!(has("assistant", Form::Exact), "no slug from kit.json");
    assert!(
        has("project-git", Form::Token),
        "no compound slug from kit.json"
    );
    assert!(
        has("assistant_kit", Form::Ident),
        "no crate name from Cargo.toml"
    );
    assert!(
        has("studio-llm", Form::Token),
        "no ApiDomain from a kit crate"
    );
    assert!(
        has("studio-llm-proxy", Form::Token),
        "no gear name from a kit crate"
    );
    // A task type, an inbox source, an MCP tool, a route, a tab, a privilege,
    // a type namespace, a driver's instance id, a kit gear's module.
    assert!(
        has("catalog.sync", Form::Token),
        "no task type from a kit crate"
    );
    assert!(
        has("review-requests", Form::Token),
        "no inbox source from kit.json"
    );
    assert!(
        has("deploy_request", Form::Token),
        "no MCP tool from kit.json"
    );
    assert!(has("/space", Form::Route), "no screen route from kit.json");
    assert!(has("specs", Form::Exact), "no screen tab from kit.json");
    assert!(
        v.needles.iter().any(|n| n.what == "official kit"),
        "no slug from the official shelf's file"
    );
    assert!(
        has("cost.*", Form::Privilege),
        "no privilege from a kit crate"
    );
    assert!(
        !has("session.*", Form::Privilege),
        "a core privilege read as a kit's"
    );
    assert!(has("cf.studio.kit_mna.", Form::Prefix), "no type namespace");
    assert!(
        has("cf.studio._.gitea_connector.", Form::Prefix),
        "no driver instance id from a kit crate"
    );
    // A kit's gear still under `src/` is named by its module path; none is
    // left (`KIT_GEARS`), so this holds for the next one.
    for module in KIT_GEARS {
        assert!(
            has(&format!("crate::{module}"), Form::ModulePath),
            "no kit gear module"
        );
    }
    // Core gears and domains a kit's routes name are not a kit's.
    for core in ["studio-tasks", "studio-organizations", "studio-kits"] {
        assert!(
            !has(core, Form::Token),
            "{core} is the core's, read as a kit's"
        );
    }
    // And the core's files are read, Rust and data alike.
    assert!(
        scan().files > 300,
        "the scan read {} files under src/",
        scan().files
    );
}

/// Each form is looked for where it cannot be an ordinary word, with a
/// vocabulary of names no kit has.
#[test]
fn each_form_is_looked_for_where_it_names_a_kit() {
    let needle = |text: &str, form: Form| core_kit_names::Needle {
        text: text.to_owned(),
        form,
        kit: "fake".to_owned(),
        what: "test",
    };
    let count = |n: &core_kit_names::Needle, literal: &str| n.in_literal(literal);
    let exact = needle("widget", Form::Exact);
    assert_eq!(count(&exact, "widget"), 1);
    assert_eq!(
        count(&exact, "a widget here"),
        0,
        "a one-word name inside text"
    );
    let token = needle("studio-fake", Form::Token);
    assert_eq!(count(&token, "/studio-fake/v1/x and /studio-fake/v2"), 2);
    assert_eq!(
        count(&token, "/studio-fake-proxy/v1"),
        0,
        "inside a longer name"
    );
    assert_eq!(count(&token, "my-studio-fake"), 0);
    let dotted = needle("fake.sync", Form::Token);
    assert_eq!(count(&dotted, "fake.sync"), 1);
    assert_eq!(
        count(&dotted, "fake.sync.later"),
        0,
        "inside a longer dotted name"
    );
    let prefix = needle("cf.studio.kit_fake.", Form::Prefix);
    assert_eq!(count(&prefix, "gts.cf.studio.kit_fake.deal.v1~"), 1);
    assert_eq!(count(&prefix, "gts.cf.studio.kit_fakes.deal.v1~"), 0);
    let route = needle("/fake", Form::Route);
    assert_eq!(count(&route, "/fake"), 1);
    assert_eq!(count(&route, "/fake/x?y"), 1);
    assert_eq!(count(&route, "/fakes"), 0);
    assert_eq!(count(&route, "/v1/fake"), 0, "not at the literal's start");
    let privilege = needle("fake.*", Form::Privilege);
    assert_eq!(count(&privilege, "fake.view"), 1);
    assert_eq!(count(&privilege, "fake.view and more"), 0);
    // Identifiers and module paths are read from code, not literals.
    let v = Vocabulary {
        needles: vec![
            needle("fake_kit", Form::Ident),
            needle("crate::fake", Form::ModulePath),
        ],
    };
    let code = "use fake_kit as _; fake_kits(); crate::fake::x(); crate::{fake::y, z};";
    let found = v.count(code, &["fake_kit".to_owned()], false);
    assert_eq!(found.get("fake_kit"), Some(&1));
    assert_eq!(found.get("crate::fake"), Some(&2));
    // And the lexer tells production code from test code.
    let parts = core_kit_names::rust_parts(
        Path::new("x.rs"),
        "const A: &str = \"one\"; // \"two\"\n#[cfg(test)]\nmod tests { const B: &str = \"three\"; }\n",
    );
    assert_eq!(parts.literals, ["one"]);
    assert_eq!(parts.test_literals, ["three"]);
}

#[test]
fn the_scanner_sees_references_between_modules() {
    // Guard against empty tables passing every check above, and pin down each
    // blind spot the scanner once had.
    let has = |table: &[(&str, &str)], from: &str, to: &str| {
        table.iter().any(|(f, t)| *f == from && *t == to)
    };
    assert!(
        has(MODULE_REFS, "organizations", "tasks"),
        "build.rs read no module references"
    );
    // A path after the file's first `#[cfg(test)]` that is not test code.
    assert!(
        has(MODULE_REFS, "gts_inventory", "connectors"),
        "build.rs stopped at the first #[cfg(test)] instead of skipping its item"
    );
    // The crate root's bare paths.
    assert!(
        has(MODULE_REFS, "lib", "gts_audit"),
        "build.rs did not read lib.rs"
    );
    // A gear's REST path in a string (a kit's gear naming a core gear's).
    assert!(
        has(MODULE_NAME_REFS, "notify", "tasks"),
        "build.rs read no gear names in strings"
    );
    // A kit's slug in a string.
    assert!(
        has(MODULE_SLUG_REFS, "kit_registry", "project-git"),
        "build.rs read no kit slugs in strings"
    );
}

/// The kit registry knows no particular kit (epic #1197): a built-in kit's
/// name, description, levels, icon, whether it is opt-in or removable by an
/// organization, and what it brings come from its `kit.json`, and a gear
/// that asks for a kit names it itself. Outside test code, no file of
/// `kit_registry` has a built-in kit's slug as a string literal, except the
/// pairs of [`REGISTRY_MAY_NAME`], and a listed pair the code no longer has
/// fails too, so the list only shrinks.
#[test]
fn the_kit_registry_names_no_kit() {
    let found: BTreeSet<(String, String)> = KIT_REGISTRY_SLUG_REFS
        .iter()
        .map(|(f, s)| ((*f).to_owned(), (*s).to_owned()))
        .collect();
    let allowed: BTreeSet<(String, String)> = REGISTRY_MAY_NAME
        .iter()
        .map(|(f, s)| ((*f).to_owned(), (*s).to_owned()))
        .collect();
    let new: Vec<String> = found
        .difference(&allowed)
        .map(|(f, s)| format!("kit_registry/{f} -> {s}"))
        .collect();
    assert!(
        new.is_empty(),
        "kit_registry names a built-in kit by its slug: {new:?}. Say it in the kit's kit.json \
         (a manifest field the registry reads), or name the kit in the gear that asks for it."
    );
    let gone: Vec<String> = allowed
        .difference(&found)
        .map(|(f, s)| format!("kit_registry/{f} -> {s}"))
        .collect();
    assert!(
        gone.is_empty(),
        "REGISTRY_MAY_NAME lists slugs the registry no longer names: {gone:?}. Remove them."
    );
    // The scanner reads the registry: the alias table is there until #1089.
    assert!(
        MODULE_SLUG_REFS.iter().any(|(from, _)| *from == REGISTRY)
            == !KIT_REGISTRY_SLUG_REFS.is_empty()
    );
}
