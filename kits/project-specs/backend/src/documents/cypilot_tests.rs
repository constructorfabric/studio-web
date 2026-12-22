use super::*;
use crate::documents::classify::classify_in;
use crate::documents::model::{DetectionSource, builtin_types};

/// A registry shaped as a CyPilot project writes one: a system with its own
/// artifacts, a child system with its own, and the sections around them that
/// name no document.
const MANIFEST: &str = r#"
# Cypilot artifacts registry

[[ignore]]
reason = "Third-party code"
patterns = ["node_modules/*"]

[[systems]]
name = "Shop"
slug = "shop"
kit = "sdlc"
artifacts_dir = "docs/architecture"

[[systems.artifacts]]
name = "Shop PRD"
path = "docs/architecture/PRD.md"
kind = "PRD"
traceability = "DOCS-ONLY"

[[systems.artifacts]]
path = "docs/architecture/DECOMPOSITION.md"
kind = "DECOMPOSITION"

[[systems.artifacts]]
name = "Cart Checkout"
path = "docs/architecture/features/cart-checkout.md"
kind = "FEATURE"

[[systems.artifacts]]
name = "Something the catalogue lacks"
path = "docs/architecture/UPSTREAM.md"
kind = "UPSTREAM_REQS"

[[systems.children]]
name = "Storefront"
slug = "storefront"
artifacts_dir = "docs/architecture/storefront"

[[systems.children.artifacts]]
name = "Storefront Design"
path = "docs/architecture/storefront/DESIGN.md"
kind = "DESIGN"

[[systems.children.codebase]]
name = "Storefront App"
path = "apps/storefront/src"
extensions = [".ts", ".vue"]
"#;

/// A feature spec that scores as nothing in particular: only the registry
/// can say what it is.
const PLAIN: &str = "# Checkout\n\nSome words about paying for a cart.\n";

#[test]
fn a_manifest_is_the_tool_directorys_artifacts_toml_at_any_depth() {
    for path in [
        ".cypilot/config/artifacts.toml",
        "UI/.cypilot/config/artifacts.toml",
        ".cf-studio/config/artifacts.toml",
        ".CyPilot\\config\\Artifacts.toml",
    ] {
        assert!(is_manifest(path), "{path}");
    }
    for path in [
        ".cypilot/config/core.toml",
        ".cypilot/artifacts.toml",
        "config/artifacts.toml",
        "docs/.cypilot.md",
        "artifacts.toml",
    ] {
        assert!(!is_manifest(path), "{path}");
    }
}

#[test]
fn every_artifacts_entry_is_read_child_systems_included() {
    let r = Registry::from_files([(".cypilot/config/artifacts.toml", MANIFEST)]);
    let kind = |p: &str| r.entry(p).map(|e| e.kind.as_str());
    assert_eq!(kind("docs/architecture/PRD.md"), Some("PRD"));
    assert_eq!(
        kind("docs/architecture/DECOMPOSITION.md"),
        Some("DECOMPOSITION")
    );
    assert_eq!(
        kind("docs/architecture/features/cart-checkout.md"),
        Some("FEATURE")
    );
    assert_eq!(
        kind("docs/architecture/storefront/DESIGN.md"),
        Some("DESIGN")
    );
    // A codebase entry and an ignore pattern are not documents.
    assert!(!r.names("apps/storefront/src"));
    assert!(!r.names("node_modules/*"));
    // Paths compare as paths, not as spellings.
    assert!(r.names("./docs/architecture/prd.md"));
    assert_eq!(
        r.entry("docs/architecture/features/cart-checkout.md")
            .and_then(|e| e.name.as_deref()),
        Some("Cart Checkout")
    );
}

#[test]
fn a_packages_manifest_names_paths_under_its_package() {
    let r = Registry::from_files([("UI/.cypilot/config/artifacts.toml", MANIFEST)]);
    assert!(r.names("UI/docs/architecture/PRD.md"));
    assert!(!r.names("docs/architecture/PRD.md"));
}

#[test]
fn a_manifest_that_does_not_parse_names_nothing() {
    let r = Registry::from_files([
        (
            ".cypilot/config/artifacts.toml",
            "[[systems.artifacts]\npath = ",
        ),
        ("docs/notes.md", MANIFEST),
    ]);
    assert!(!r.names("docs/architecture/PRD.md"));
}

/// The registry types a file as written, whatever its text scores; a kind
/// the catalogue lacks is left to scoring.
#[test]
fn the_classifier_takes_the_registry_at_its_word() {
    let types = builtin_types();
    let r = Registry::from_files([(".cypilot/config/artifacts.toml", MANIFEST)]);
    for (path, want) in [
        ("docs/architecture/PRD.md", "prd"),
        ("docs/architecture/DECOMPOSITION.md", "decomposition"),
        ("docs/architecture/features/cart-checkout.md", "feature"),
        ("docs/architecture/storefront/DESIGN.md", "design"),
    ] {
        let c = classify_in(path, PLAIN, &types, &r);
        assert_eq!(c.type_key.as_deref(), Some(want), "{path}");
        assert!(c.by_convention, "{path}");
        assert_eq!(c.source, DetectionSource::Heuristic);
        assert!(c.candidates[0].why.contains("CyPilot registry"), "{path}");
    }
    let lacking = classify_in("docs/architecture/UPSTREAM.md", PLAIN, &types, &r);
    assert!(!lacking.by_convention);
    let unnamed = classify_in("docs/architecture/notes.md", PLAIN, &types, &r);
    assert!(!unnamed.by_convention);
}

/// The file's own front matter still outranks the registry.
#[test]
fn front_matter_outranks_the_registry() {
    let types = builtin_types();
    let r = Registry::from_files([(".cypilot/config/artifacts.toml", MANIFEST)]);
    let text = format!("---\ntype: adr\n---\n{PLAIN}");
    let c = classify_in("docs/architecture/PRD.md", &text, &types, &r);
    assert_eq!(c.type_key.as_deref(), Some("adr"));
    assert_eq!(c.source, DetectionSource::FrontMatter);
}
