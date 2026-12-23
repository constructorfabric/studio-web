//! The core's tests read the kits from this repository's files
//! (`kit_registry::testing::repository_kits`): the `kit.json` of each kit
//! this crate's `Cargo.toml` names by path, in its order. Here, where the
//! kits are linked, each of those kits' crates registers exactly that file,
//! and the build links no other kit of the repository.

use std::collections::BTreeMap;
use std::path::Path;

use studio_kit_ports::composition::linked_kits;

/// A `kit.json`'s slug.
fn slug_of(kit_json: &str) -> String {
    let kit: serde_json::Value = serde_json::from_str(kit_json).expect("a kit.json");
    kit["slug"].as_str().expect("its slug").to_owned()
}

#[test]
fn every_kit_the_manifest_names_registers_its_folders_kit_json() {
    let assembly = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(assembly.join("Cargo.toml")).expect("Cargo.toml");
    let on_disk: BTreeMap<String, String> = crate::kit_crates::kit_crate_paths(&manifest)
        .into_iter()
        .filter_map(|(_, path)| path)
        .map(|path| {
            let file = assembly.join(path).join("..").join("kit.json");
            let text = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            (slug_of(&text), text)
        })
        .collect();
    assert!(
        !on_disk.is_empty(),
        "the assembly names the repository's kits"
    );
    let linked: BTreeMap<String, &str> = linked_kits().map(|json| (slug_of(json), json)).collect();
    assert_eq!(linked.len(), linked_kits().count(), "one kit.json per slug");
    assert_eq!(
        on_disk.keys().collect::<Vec<_>>(),
        linked.keys().collect::<Vec<_>>(),
        "the kits the manifest names by path, and the kits the build links"
    );
    for (slug, text) in &on_disk {
        assert!(
            linked.get(slug) == Some(&text.as_str()),
            "kits/{slug}/kit.json: its crate registers another file"
        );
    }
}
