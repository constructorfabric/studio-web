//! Which of the assembly's dependencies are kit crates (#1200), read from
//! its `Cargo.toml` by `build.rs`, which links each one and writes the order
//! the kit library lists them in (`src/main.rs` includes what it writes).
//! The core's tests read it too, for the kits' files as the repository has
//! them (`kit_registry::testing::repository_kits`): the core links no kit,
//! its tests included.
//!
//! A kit crate is a dependency whose name ends in `-kit` (or `_kit`): a path
//! under `kits/` (`mna-kit = { path = "../../kits/mna/backend" }`), or a kit
//! in its own repository taken as a git dependency pinned to a tag
//! (`partner-kit = { git = "https://…", tag = "partner-kit-v1.2.0" }`). So
//! adding a kit to the build is one line in `Cargo.toml` (and its lock
//! entry); `vendor.studio.kits` then switches it like any other.
//!
//! The kits are listed in the library in the order `Cargo.toml` names them:
//! a kit by path has its `kit.json` beside its crate (`kits/<slug>/kit.json`
//! for `kits/<slug>/backend`), so its slug is known here. A kit at a git tag
//! comes after them, by slug.
//!
//! An optional dependency is left out: a feature that turns it on names it
//! where it is used. Shared with the crate's tests through `#[path]`, so it
//! uses nothing but `std`.

/// The kit crates `cargo_toml` depends on under `[dependencies]` (an inline
/// entry, or a `[dependencies.<name>]` table), as Rust names them (`-` as
/// `_`), in the file's order.
pub fn kit_crates(cargo_toml: &str) -> Vec<String> {
    kit_crate_paths(cargo_toml)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// [`kit_crates`], each with its `path` when it is a path dependency.
pub fn kit_crate_paths(cargo_toml: &str) -> Vec<(String, Option<String>)> {
    kit_crate_paths_in(cargo_toml, "dependencies")
}

/// [`kit_crate_paths`] of table `table` (`dependencies`, `dev-dependencies`).
pub fn kit_crate_paths_in(cargo_toml: &str, table_name: &str) -> Vec<(String, Option<String>)> {
    fn is_kit(name: &str) -> bool {
        name.ends_with("-kit") || name.ends_with("_kit")
    }
    fn optional(value: &str) -> bool {
        let value: String = value.chars().filter(|c| !c.is_whitespace()).collect();
        value.contains("optional=true")
    }
    /// The line without its comment: a `#` outside a string.
    fn code(line: &str) -> &str {
        let mut quoted = false;
        for (i, c) in line.char_indices() {
            match c {
                '"' => quoted = !quoted,
                '#' if !quoted => return &line[..i],
                _ => {}
            }
        }
        line
    }
    /// The string `path = "…"` gives in `value`: an inline table's key, or a
    /// table's line.
    fn path_of(value: &str) -> Option<String> {
        value.match_indices("path").find_map(|(at, key)| {
            let before = value[..at].chars().next_back();
            if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                return None;
            }
            let rest = value[at + key.len()..].trim_start().strip_prefix('=')?;
            let rest = rest.trim_start().strip_prefix('"')?;
            let end = rest.find('"')?;
            Some(rest[..end].to_owned())
        })
    }

    /// A `[dependencies.<kit>]` table being read: its name, its path, and
    /// whether it said `optional = true`.
    struct Table {
        name: String,
        path: Option<String>,
        optional: bool,
    }
    fn flush(table: &mut Option<Table>, out: &mut Vec<(String, Option<String>)>) {
        if let Some(t) = table.take()
            && !t.optional
        {
            out.push((t.name.replace('-', "_"), t.path));
        }
    }

    let mut out = Vec::new();
    let mut section = String::new();
    let mut table: Option<Table> = None;
    for line in cargo_toml.lines() {
        let line = code(line).trim();
        if line.starts_with('[') {
            flush(&mut table, &mut out);
            section = line
                .trim_matches(|c: char| c == '[' || c == ']')
                .trim()
                .to_owned();
            if let Some(name) = section
                .strip_prefix(table_name)
                .and_then(|rest| rest.strip_prefix('.'))
            {
                let name = name.trim().trim_matches('"');
                if is_kit(name) {
                    table = Some(Table {
                        name: name.to_owned(),
                        path: None,
                        optional: false,
                    });
                }
            }
            continue;
        }
        if let Some(t) = table.as_mut() {
            if optional(line) {
                t.optional = true;
            }
            if t.path.is_none() {
                t.path = path_of(line);
            }
            continue;
        }
        if section != table_name {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim().trim_matches('"');
        if is_kit(name) && !optional(value) {
            out.push((name.replace('-', "_"), path_of(value)));
        }
    }
    flush(&mut table, &mut out);
    out
}

/// What a `build.rs` writes for the kit crates of table `table` of the
/// `Cargo.toml` in `dir`: [`linked_kits_rs`], the order being the kits'
/// by path, each read from the `kit.json` beside its crate
/// (`kits/<slug>/kit.json` for `kits/<slug>/backend`). Tells cargo to run the
/// script again when the manifest or one of those files changes, and warns
/// of a kit whose `kit.json` gives no slug (the library lists it after the
/// others).
pub fn linked_kits_of(dir: &std::path::Path, table: &str, library_order: &str) -> String {
    let cargo_toml = dir.join("Cargo.toml");
    println!("cargo::rerun-if-changed={}", cargo_toml.display());
    let manifest = std::fs::read_to_string(&cargo_toml).expect("read Cargo.toml");
    let crates = kit_crate_paths_in(&manifest, table);
    let mut order = Vec::new();
    for (name, path) in &crates {
        let Some(path) = path else {
            continue;
        };
        let kit_json = dir.join(path).join("../kit.json");
        println!("cargo::rerun-if-changed={}", kit_json.display());
        match std::fs::read_to_string(&kit_json)
            .ok()
            .as_deref()
            .and_then(manifest_slug)
        {
            Some(slug) => order.push(slug.to_owned()),
            None => println!(
                "cargo::warning={name}: no kit.json with a slug at {}; the library lists it after the others",
                kit_json.display()
            ),
        }
    }
    let names: Vec<String> = crates.into_iter().map(|(name, _)| name).collect();
    linked_kits_rs(&names, &order, library_order)
}

/// The value of the first `"slug"` key of a `kit.json`, whatever the
/// whitespace around its colon. The manifest's own slug comes first in every
/// `kit.json`; a slug is plain ASCII, so it needs no unescaping.
pub fn manifest_slug(text: &str) -> Option<&str> {
    text.match_indices("\"slug\"").find_map(|(at, key)| {
        let rest = text[at + key.len()..].trim_start().strip_prefix(':')?;
        let rest = rest.trim_start().strip_prefix('"')?;
        let end = rest.find('"')?;
        Some(&rest[..end]).filter(|s| !s.is_empty())
    })
}

/// What `build.rs` writes for `crates` and `order`: one `use <crate> as _;`
/// each, so the linker keeps the crate and `inventory` collects what it
/// registers, then the order the library lists the kits in, by slug, as
/// `library_order` (`cf_studio_backend::LibraryOrder` from the assembly).
pub fn linked_kits_rs(crates: &[String], order: &[String], library_order: &str) -> String {
    let mut out = String::from(
        "// Generated by build.rs from Cargo.toml: the kit crates linked (#1200),\n\
         // and the order the kit library lists them in.\n",
    );
    for name in crates {
        out.push_str("use ");
        out.push_str(name);
        out.push_str(" as _;\n");
    }
    out.push_str("inventory::submit! {\n    ");
    out.push_str(library_order);
    out.push_str("(&[\n");
    for slug in order {
        out.push_str("        \"");
        out.push_str(slug);
        out.push_str("\",\n");
    }
    out.push_str("    ])\n}\n");
    out
}
