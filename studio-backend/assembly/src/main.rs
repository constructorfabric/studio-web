//! The `studio-backend` binary: the core (`cf_studio_backend`) and the kits
//! this build links, under the allocator, then the core's command line
//! ([`cf_studio_backend::run_cli`]).
//!
//! This crate is where Studio names its kits; the core names none (ADR-0079).
//! `build.rs` writes, from this crate's `Cargo.toml`
//! (`build/kit_crates.rs`), one `use <kit> as _;` per kit crate, so the linker
//! keeps each and `inventory` collects what it registers (its `kit.json`, its
//! gears), and the order the kit library lists the kits in.
#![allow(unused_imports)]
#![allow(clippy::single_component_path_imports)]

use mimalloc::MiMalloc;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

include!(concat!(env!("OUT_DIR"), "/linked_kits.rs"));

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cf_studio_backend::run_cli().await
}

// How `build.rs` finds the kit crates, tested here (it runs no tests itself).
#[cfg(test)]
#[path = "../build/kit_crates.rs"]
#[allow(dead_code)]
mod kit_crates;
#[cfg(test)]
#[path = "../build/kit_crates_tests.rs"]
mod kit_crates_tests;

// The core over the kits this binary links: the core's tests link none.
#[cfg(test)]
mod core_over_kits;

// What each linked kit says of the deployment profiles: the core's tests read
// the kits' files from disk, since the core links no kit; here, where the
// kits are linked, each one's crate registers exactly those files, and
// configures its own gears only.
#[cfg(test)]
mod kit_config_tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use studio_kit_ports::composition::{KitGear, kit_configs, linked_kits};

    /// The kits folder of this repository.
    fn kits_root() -> &'static Path {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../kits"))
    }

    /// The slugs of the linked kits whose folder is in this repository.
    fn kits_in_the_tree() -> BTreeSet<String> {
        linked_kits()
            .filter_map(|json| serde_json::from_str::<serde_json::Value>(json).ok())
            .filter_map(|kit| kit["slug"].as_str().map(str::to_owned))
            .filter(|slug| kits_root().join(slug).join("kit.json").is_file())
            .collect()
    }

    /// A file under a kit's `config/` that its crate does not register would
    /// be read by nobody, and its gears would lose their sections unseen.
    #[test]
    fn a_linked_kit_registers_every_file_of_its_config_folder() {
        let kits = kits_in_the_tree();
        assert!(!kits.is_empty(), "the assembly links the repository's kits");
        for slug in kits {
            let dir = kits_root().join(&slug).join("config");
            let on_disk: BTreeMap<String, String> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().into_string().ok()?;
                    let profile = name.strip_suffix(".yaml")?.to_owned();
                    Some((profile, std::fs::read_to_string(e.path()).ok()?))
                })
                .collect();
            let registered: BTreeMap<String, String> = kit_configs()
                .filter(|c| c.kit == slug)
                .flat_map(|c| c.profiles.iter())
                .map(|(profile, text)| ((*profile).to_owned(), (*text).to_owned()))
                .collect();
            assert_eq!(
                on_disk.keys().collect::<Vec<_>>(),
                registered.keys().collect::<Vec<_>>(),
                "kits/{slug}/config/: its files, and the profiles its crate registers"
            );
            for (profile, text) in &registered {
                assert!(
                    on_disk.get(profile) == Some(text),
                    "kits/{slug}/config/{profile}.yaml: its crate registers another file"
                );
            }
        }
    }

    /// A gear another kit registers (`KitGear`) is that kit's to configure.
    #[test]
    fn a_kit_configures_its_own_gears_only() {
        let owners: Vec<&KitGear> = inventory::iter::<KitGear>.into_iter().collect();
        for config in kit_configs() {
            for (profile, text) in config.profiles {
                let gears = cf_studio_backend::assembly_tests::configured_gears(text)
                    .unwrap_or_else(|e| panic!("kits/{}/config/{profile}.yaml: {e:#}", config.kit));
                for gear in gears {
                    let kits: Vec<&str> = owners
                        .iter()
                        .filter(|o| o.gear == gear)
                        .map(|o| o.kit)
                        .collect();
                    assert!(
                        kits.is_empty() || kits.contains(&config.kit),
                        "kits/{}/config/{profile}.yaml configures `{gear}`, a gear of {kits:?}",
                        config.kit
                    );
                }
            }
        }
    }
}
