//! The core knows no kit (ADR-0079): a ratchet on the references that are
//! still there.
//!
//! Three tables are read from the code at build time (`build.rs`), outside
//! tests and comments, for every top-level module under `src/` and the crate
//! root (`lib`, `main`):
//!
//! * `MODULE_REFS`: which module names which as `crate::<module>::…` (in the
//!   crate root, also as a bare `<module>::…`);
//! * `MODULE_NAME_REFS`: which module's string literals name a gear another
//!   module declares, by its name or in its REST path
//!   (`"/studio-documents/v1/…"`);
//! * `MODULE_SLUG_REFS`: which module has a built-in kit's slug as a string
//!   literal (`"project-git"`), listed as `kit:<slug>`.
//!
//! Every module that is not a kit gear is core-side. A core-side module naming
//! a kit gear or a kit's slug fails here unless the pair is in
//! `core_kit_allowlist.txt`, and a listed pair the code no longer has fails
//! too, so the list only shrinks.

use std::collections::BTreeSet;

use super::manifest::{KIT_REGISTRY_SLUG_REFS, MODULE_NAME_REFS, MODULE_REFS, MODULE_SLUG_REFS};

/// The kit registry: held to its own, stricter rule
/// ([`the_kit_registry_names_no_kit`]) instead of the allowlist.
const REGISTRY: &str = "kit_registry";

/// What the kit registry may still name a built-in kit by, file by file: the
/// retired slugs' alias table names the kits they resolve to until step 7
/// of ADR-0071 removes it (#1089). Everything else the registry knows of a
/// built-in kit it reads from that kit's `kit.json`
/// (`kit_registry::manifest::BUILTIN_MANIFESTS`, compiled in by path).
const REGISTRY_MAY_NAME: &[(&str, &str)] = &[
    ("aliases.rs", "delivery"),
    ("aliases.rs", "project-domain-model"),
    ("aliases.rs", "project-git"),
    ("aliases.rs", "project-lifecycle"),
    ("aliases.rs", "project-product"),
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
/// studio-documents too), and the Audit kit's from its start
/// (`kits/audit/backend/`, ADR-0092).
const KIT_GEARS: &[&str] = &["quotas"];

const ALLOWLIST: &str = include_str!("core_kit_allowlist.txt");

/// `from -> to  # why`, one pair per line; the reason is for the reader.
fn allowlist() -> BTreeSet<(String, String)> {
    ALLOWLIST
        .lines()
        .map(|l| l.split_once('#').map_or(l, |(pair, _)| pair).trim())
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (from, to) = l
                .split_once("->")
                .unwrap_or_else(|| panic!("core_kit_allowlist.txt: `{l}` is not `from -> to`"));
            (from.trim().to_owned(), to.trim().to_owned())
        })
        .collect()
}

/// The core-side modules that name a kit gear, as the code has them now.
fn core_to_kit() -> BTreeSet<(String, String)> {
    MODULE_REFS
        .iter()
        .chain(MODULE_NAME_REFS)
        .filter(|(from, to)| !KIT_GEARS.contains(from) && KIT_GEARS.contains(to))
        .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
        .chain(
            MODULE_SLUG_REFS
                .iter()
                .filter(|(from, _)| !KIT_GEARS.contains(from) && *from != REGISTRY)
                .map(|(from, slug)| ((*from).to_owned(), format!("kit:{slug}"))),
        )
        .collect()
}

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
/// root declares a kit's gear folders (`#[path]`), the registry compiles a
/// kit's `kit.json` in, and `kits_layout` says where they are. Test files may
/// read a kit's files, as they read the frontend's.
#[test]
fn the_core_reaches_into_no_kit_folder() {
    const MAY: &[&str] = &["lib.rs", "kit_registry/manifest.rs", "kits_layout.rs"];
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

#[test]
fn the_core_names_no_kit_gear_beyond_the_allowlist() {
    let allowed = allowlist();
    let found = core_to_kit();
    let new: Vec<String> = found
        .difference(&allowed)
        .map(|(f, t)| format!("{f} -> {t}"))
        .collect();
    assert!(
        new.is_empty(),
        "core-side modules name a kit's gear: {new:?}. The core knows no kit (ADR-0079): \
         contribute through a core port instead of naming the kit's gear (its module, its \
         gear name or its REST path) from the core."
    );
}

#[test]
fn the_allowlist_only_lists_references_that_still_exist() {
    let found = core_to_kit();
    let gone: Vec<String> = allowlist()
        .difference(&found)
        .map(|(f, t)| format!("{f} -> {t}"))
        .collect();
    assert!(
        gone.is_empty(),
        "core_kit_allowlist.txt lists references the code no longer has: {gone:?}. \
         Remove those lines."
    );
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
