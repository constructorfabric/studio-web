//! The tests of `kit_crates.rs`, the assembly's (`src/main.rs` includes
//! both): the core's tests read the kit crates with it too
//! (`kit_registry::testing::repository_kits`), and the last of these reads
//! what the assembly's `build.rs` writes.

use super::kit_crates::*;

/// A kit in its own repository at a tag, beside one under `kits/`: both
/// are linked. What is not a kit, or is optional, is not.
#[test]
fn a_kit_crate_at_a_git_tag_is_linked_like_one_by_path() {
    let toml = r#"
[package]
name = "studio-backend"

[dependencies]
studio-kit-ports = { path = "../crates/studio-kit-ports" }
mna-kit = { path = "../../kits/mna/backend" } # a kit in this repository
# old-kit = { path = "../../kits/old/backend" }
partner-kit = { git = "https://example.com/acme/partner#x", tag = "partner-kit-v1.2.0" }
spare-kit = { git = "https://example.com/acme/spare", tag = "v1", optional = true }
toolkit = { package = "cf-gears-toolkit", version = "=0.16.0" }

[dependencies.table-kit]
git = "https://example.com/acme/table"
tag = "table-kit-v0.1.0"

[dependencies.local-kit]
path = "../../kits/local/backend"

[dependencies.lazy-kit]
git = "https://example.com/acme/lazy"
optional = true

[dev-dependencies]
fixture-kit = { path = "tests/fixture" }
"#;
    assert_eq!(
        kit_crates(toml),
        vec!["mna_kit", "partner_kit", "table_kit", "local_kit"],
        "kit crates under [dependencies], not optional, not commented out"
    );
    assert_eq!(
        kit_crate_paths(toml)
            .into_iter()
            .map(|(_, path)| path)
            .collect::<Vec<_>>(),
        vec![
            Some("../../kits/mna/backend".to_owned()),
            None,
            None,
            Some("../../kits/local/backend".to_owned()),
        ]
    );
    let order = vec!["mna".to_owned(), "local".to_owned()];
    assert_eq!(
        linked_kits_rs(&kit_crates(toml), &order, "cf_studio_backend::LibraryOrder")
            .lines()
            .skip(2)
            .collect::<Vec<_>>(),
        vec![
            "use mna_kit as _;",
            "use partner_kit as _;",
            "use table_kit as _;",
            "use local_kit as _;",
            "inventory::submit! {",
            "    cf_studio_backend::LibraryOrder(&[",
            "        \"mna\",",
            "        \"local\",",
            "    ])",
            "}",
        ]
    );
    assert_eq!(
        kit_crate_paths_in(toml, "dev-dependencies"),
        vec![("fixture_kit".to_owned(), Some("tests/fixture".to_owned()))],
        "another table, read the same way"
    );
}

#[test]
fn a_kit_json_s_own_slug_is_read() {
    assert_eq!(
        manifest_slug(r#"{ "slug" : "mna", "requires": [] }"#),
        Some("mna")
    );
    assert_eq!(manifest_slug(r#"{"name": "x"}"#), None);
}

/// The crate's own `Cargo.toml`: every kit in this repository
/// (`kits/<slug>/kit.json`) is a crate this binary links, as a kit at a
/// git tag would be, and the library lists it.
#[test]
fn this_crate_links_every_kit_in_the_repository() {
    let linked = include_str!(concat!(env!("OUT_DIR"), "/linked_kits.rs"));
    let kits = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kits");
    let mut slugs = Vec::new();
    for entry in std::fs::read_dir(&kits).expect("kits/").flatten() {
        let Ok(text) = std::fs::read_to_string(entry.path().join("kit.json")) else {
            continue;
        };
        let slug = manifest_slug(&text)
            .expect("a kit.json has a slug")
            .to_owned();
        assert!(
            linked.contains(&format!("use {}_kit as _;", slug.replace('-', "_"))),
            "kits/{slug} is not linked: add `{slug}-kit` to studio-backend/assembly/Cargo.toml"
        );
        assert!(
            linked.contains(&format!("\"{slug}\",")),
            "kits/{slug} is not in the library's order: {linked}"
        );
        slugs.push(slug);
    }
    assert!(slugs.len() >= 25, "the kits in this repository: {slugs:?}");
}
