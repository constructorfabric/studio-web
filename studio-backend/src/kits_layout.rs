//! Where a kit lives in the tree: `kits/<slug>/` at the repository root.
//!
//! * `kits/<slug>/kit.json` -- the kit's manifest, compiled in and
//!   registered by the kit's crate (`studio_kit_ports::composition::LinkedKit`),
//!   which `kit_registry::manifest` reads;
//! * `kits/<slug>/backend/<module>/` -- its gear folders, modules of this one
//!   crate that `lib.rs` declares by `#[path]`; or, once the kit's backend is
//!   a crate of its own, `kits/<slug>/backend/{Cargo.toml,src/}`, which
//!   Studio's assembly (`studio-backend/assembly`) links and which names the
//!   core only through `studio-kit-ports` ([`is_kit_crate`], issue #1158);
//! * `kits/<slug>/mfe/` -- its micro-frontend, a workspace of the portal
//!   (`studio-frontend`), built into the one portal image; a kit that came
//!   with two whole packages keeps the second beside it as
//!   `kits/<slug>/mfe-<part>/` (`kits/delivery/mfe-releases`), so each keeps
//!   its package name and GTS ids.
//!
//! The core stays under `src/`. What reads the crate's sources from disk (the
//! API contract scan, the source ratchets) reads [`rust_source_roots`], so a
//! kit's folder counts as the crate's own. The kits not moved yet are still
//! under `src/` and `src-app/mfe_packages/`.

use std::path::{Path, PathBuf};

/// The kits' folder, from the crate's root (`CARGO_MANIFEST_DIR`).
pub(crate) fn kits_root(crate_root: &Path) -> PathBuf {
    crate_root.join("../kits")
}

/// Every kit folder that has a `kit.json`, sorted: `kits/<slug>/`.
pub(crate) fn kit_dirs(crate_root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(kits_root(crate_root)) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("kit.json").is_file())
        .collect();
    out.sort();
    out
}

/// The folders whose Rust files are this crate's: `src/`, then each kit's
/// `backend/`.
pub(crate) fn rust_source_roots(crate_root: &Path) -> Vec<PathBuf> {
    let mut out = vec![crate_root.join("src")];
    out.extend(
        kit_dirs(crate_root)
            .into_iter()
            .map(|k| k.join("backend"))
            .filter(|b| b.is_dir()),
    );
    out
}

/// Whether a kit's `backend/` is a crate of its own (it has a `Cargo.toml`)
/// rather than gear folders this crate declares by `#[path]`. Its sources
/// are still read with this crate's ([`rust_source_roots`]): its routes are
/// in the API contract like any gear's.
#[cfg(test)]
pub(crate) fn is_kit_crate(backend: &Path) -> bool {
    backend.join("Cargo.toml").is_file()
}

/// A source file's path as the API contract records it: relative to the
/// crate's root, `src/x/rest.rs`, or `../kits/<slug>/backend/x/rest.rs` for a
/// kit's, with `/` on every platform.
pub(crate) fn relative_to_crate(file: &Path, crate_root: &Path) -> String {
    let relative = match file.strip_prefix(crate_root) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => match crate_root
            .parent()
            .and_then(|repo| file.strip_prefix(repo).ok())
        {
            Some(rel) => Path::new("..").join(rel),
            None => file.to_path_buf(),
        },
    };
    relative.to_string_lossy().replace('\\', "/")
}

/// The portal's micro-frontend packages, as `(package, folder)`: each
/// `studio-frontend/src-app/mfe_packages/<package>/` (a core MFE, or a kit's
/// not moved yet), and each `kits/<slug>/mfe/` and `kits/<slug>/mfe-<part>/`,
/// named by its `package.json` without the scope
/// (`@constructor-studio/spec-graph-mfe` is `spec-graph-mfe`), which is what a
/// `kit.json` screen's `mfe` names.
#[cfg(test)]
pub(crate) fn portal_mfe_packages(crate_root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(dirs) = std::fs::read_dir(crate_root.join("../studio-frontend/src-app/mfe_packages"))
    {
        for dir in dirs.flatten() {
            if dir.path().is_dir() {
                out.push((dir.file_name().to_string_lossy().into_owned(), dir.path()));
            }
        }
    }
    for kit in kit_dirs(crate_root) {
        let Ok(parts) = std::fs::read_dir(&kit) else {
            continue;
        };
        for part in parts.flatten() {
            let folder = part.file_name().to_string_lossy().into_owned();
            if !is_kit_mfe_folder(&folder) {
                continue;
            }
            let mfe = part.path();
            let Ok(body) = std::fs::read_to_string(mfe.join("package.json")) else {
                continue;
            };
            let doc: serde_json::Value = serde_json::from_str(&body)
                .unwrap_or_else(|e| panic!("{}: {e}", mfe.join("package.json").display()));
            let name = doc["name"].as_str().unwrap_or_default();
            let short = name.rsplit('/').next().unwrap_or(name).to_owned();
            out.push((short, mfe));
        }
    }
    out.sort();
    out
}

/// A kit's micro-frontend folder: `mfe`, or `mfe-<part>` for a further
/// package (lowercase letters, digits and `-`), as
/// `studio-frontend/scripts/lib/kits-layout.mjs` reads them.
#[cfg(test)]
fn is_kit_mfe_folder(name: &str) -> bool {
    match name.strip_prefix("mfe") {
        Some("") => true,
        Some(rest) => rest.strip_prefix('-').is_some_and(|part| {
            part.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        }),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    }

    #[test]
    fn a_kit_s_files_are_named_from_the_crate_s_root() {
        let file = root().join("../kits/fx-notes/backend/src/rest.rs");
        assert_eq!(
            relative_to_crate(&file, root()),
            "../kits/fx-notes/backend/src/rest.rs"
        );
        assert_eq!(
            relative_to_crate(&root().join("src/lib.rs"), root()),
            "src/lib.rs"
        );
    }

    #[test]
    fn a_kit_s_mfe_folders_are_mfe_and_mfe_dash_part() {
        assert!(is_kit_mfe_folder("mfe"));
        assert!(is_kit_mfe_folder("mfe-releases"));
        assert!(is_kit_mfe_folder("mfe-2"));
        assert!(!is_kit_mfe_folder("mfe-"));
        assert!(!is_kit_mfe_folder("mfe_releases"));
        assert!(!is_kit_mfe_folder("mfes"));
        assert!(!is_kit_mfe_folder("mfe-Releases"));
        assert!(!is_kit_mfe_folder("backend"));
    }

    /// The kits in the tree are found, whichever they are: each folder with a
    /// `kit.json`, its `backend/` among the crate's source roots, and its
    /// `mfe/` among the portal's packages, named by its `package.json`
    /// without the scope.
    #[test]
    fn the_moved_kits_are_found() {
        let kits = kit_dirs(root());
        assert!(
            !kits.is_empty(),
            "no kits/<slug>/kit.json under {}",
            kits_root(root()).display()
        );
        assert!(kits.iter().all(|k| k.join("kit.json").is_file()));
        let roots = rust_source_roots(root());
        assert!(roots.len() > 1, "no kit's backend/ is a source root");
        for backend in roots.iter().skip(1) {
            assert!(kits.iter().any(|k| *backend == k.join("backend")));
        }
        let packages = portal_mfe_packages(root());
        let of_kits: Vec<&(String, PathBuf)> = packages
            .iter()
            .filter(|(_, dir)| kits.iter().any(|k| dir.starts_with(k)))
            .collect();
        assert!(
            of_kits.iter().any(|(_, dir)| dir.ends_with("mfe")),
            "no kits/<slug>/mfe/ among the portal's packages"
        );
        for (name, dir) in of_kits {
            let body = std::fs::read_to_string(dir.join("package.json")).unwrap();
            let doc: serde_json::Value = serde_json::from_str(&body).unwrap();
            let full = doc["name"].as_str().unwrap_or_default();
            assert!(!name.contains('/'), "{name}: named with its scope");
            assert!(
                full.ends_with(&format!("/{name}")) || full == name,
                "{full}"
            );
        }
    }
}
