//! The core knows no kit (ADR-0079): studio-organizations reaches the kits
//! only through the ports it declares (Overview blocks, project status,
//! project creation, rollup counts, cost metering, repository metrics), so
//! no file of it names a kit's gear outside its tests.

/// How the core's code would name each kit's gears, whichever kits are in
/// the tree: `<crate>::` for a kit whose backend is a crate of its own
/// (its package's name, `_` for `-`), and `crate::<module>::` for each
/// gear folder of its backend (a crate's `src/<module>/`, or a module this
/// crate declares by `#[path]`).
fn kit_paths() -> Vec<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let folders = |dir: std::path::PathBuf| -> Vec<String> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| format!("crate::{}::", e.file_name().to_string_lossy()))
            .collect()
    };
    let mut out = Vec::new();
    for kit in crate::kits_layout::kit_dirs(root) {
        let backend = kit.join("backend");
        if !crate::kits_layout::is_kit_crate(&backend) {
            out.extend(folders(backend));
            continue;
        }
        let manifest = std::fs::read_to_string(backend.join("Cargo.toml"))
            .expect("a kit crate's Cargo.toml is readable");
        let doc: toml_edit::DocumentMut = manifest.parse().expect("a kit crate's Cargo.toml reads");
        let name = doc["package"]["name"]
            .as_str()
            .expect("a kit crate names its package");
        out.push(format!("{}::", name.replace('-', "_")));
        out.extend(folders(backend.join("src")));
    }
    out
}

/// Every `.rs` file of this module that is not a test file, with its code
/// before its inline `mod tests` and without comment lines: stricter than
/// `build.rs`'s ratchet, which stops at the first `#[cfg(test)]`.
fn module_code() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/organizations");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("src/organizations is readable") {
        let path = entry.expect("a directory entry").path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        if !name.ends_with(".rs") || name.ends_with("tests.rs") || name.ends_with("_test.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a source file is readable");
        let code = text
            .lines()
            .take_while(|l| l.trim() != "mod tests {")
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        out.push((name, code));
    }
    out
}

#[test]
fn organizations_names_no_kit_it_reaches_through_a_port() {
    let kits = kit_paths();
    assert!(!kits.is_empty(), "no kit in the tree");
    let mut named = Vec::new();
    for (file, code) in module_code() {
        for kit in &kits {
            if code.contains(kit.as_str()) {
                named.push(format!("{file} -> {kit}"));
            }
        }
    }
    assert!(
        named.is_empty(),
        "studio-organizations names a kit's gear it reaches through a core port: {named:?}"
    );
}
