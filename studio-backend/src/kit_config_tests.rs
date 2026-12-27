//! The kits' sections of the profiles: how they are laid (on fixture kits),
//! and that the kits' files in the tree read, need no variable set, and leave
//! each gear's section in one place. The checks over the tree name no kit.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Value, json};
use studio_kit_ports::composition::KitConfig;

use super::*;

/// The deployment profiles Studio ships, by name.
const PROFILES: [(&str, &str); 6] = [
    ("dev", include_str!("../config/dev.yaml")),
    ("docker", include_str!("../config/docker.yaml")),
    ("k8s", include_str!("../config/k8s.yaml")),
    ("oidc", include_str!("../config/oidc.yaml")),
    ("postgres", include_str!("../config/postgres.yaml")),
    (
        "stand-product",
        include_str!("../config/stand-product.yaml"),
    ),
];

const NOTES: KitConfig = KitConfig {
    kit: "fx-notes",
    profiles: &[
        (
            "p",
            "# a comment\ngears:\n  fx-notes-gear:\n    config:\n      a: 1\n      list: [1, 2]\n      nested: { x: 1, y: 2 }\n  fx-alone:\n    config: { on: true }\n",
        ),
        ("q", "gears:\n  fx-notes-gear:\n    config: { a: 7 }\n"),
    ],
};

const BOARD: KitConfig = KitConfig {
    kit: "fx-board",
    profiles: &[(
        "p",
        "gears:\n  fx-board-gear:\n    database: { server: pg_main }\nwithout_database:\n  fx-board-other: PostgreSQL only\n",
    )],
};

fn gears(value: Value) -> HashMap<String, Value> {
    serde_json::from_value(value).unwrap()
}

#[test]
fn a_profile_is_named_by_its_file() {
    assert_eq!(profile_name(Path::new("config/k8s.yaml")), Some("k8s"));
    assert_eq!(
        profile_name(Path::new("/app/config/stand-product.yaml")),
        Some("stand-product")
    );
}

#[test]
fn the_profile_and_its_variables_lie_over_a_kits_sections() {
    // What the toolkit loaded: the profile's own section of a kit's gear (a
    // deployment's override) and its APP__ variables, and a core gear.
    let mut loaded = gears(json!({
        "fx-notes-gear": { "config": { "a": 2, "list": [9], "nested": { "y": 3 } } },
        "fx-core": { "config": { "c": true } }
    }));
    lay_under_from("p", [&NOTES, &BOARD], &mut loaded).unwrap();
    assert_eq!(
        loaded["fx-notes-gear"],
        json!({ "config": { "a": 2, "list": [9], "nested": { "x": 1, "y": 3 } } }),
        "a mapping merges, a scalar and a list replace"
    );
    assert_eq!(loaded["fx-alone"], json!({ "config": { "on": true } }));
    assert_eq!(
        loaded["fx-board-gear"],
        json!({ "database": { "server": "pg_main" } })
    );
    assert_eq!(loaded["fx-core"], json!({ "config": { "c": true } }));
    assert_eq!(loaded.len(), 4, "without_database is not configuration");
}

#[test]
fn only_the_profiles_own_sections_are_laid() {
    let mut loaded = HashMap::new();
    lay_under_from("q", [&NOTES, &BOARD], &mut loaded).unwrap();
    assert_eq!(
        loaded,
        gears(json!({ "fx-notes-gear": { "config": { "a": 7 } } }))
    );
    let mut none = HashMap::new();
    lay_under_from("other", [&NOTES, &BOARD], &mut none).unwrap();
    assert!(none.is_empty());
}

#[test]
fn a_gears_section_comes_from_one_kit() {
    const TWICE: KitConfig = KitConfig {
        kit: "fx-deal",
        profiles: &[("p", "gears:\n  fx-alone:\n    config: { on: false }\n")],
    };
    let err = lay_under_from("p", [&TWICE, &NOTES], &mut HashMap::new())
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_default();
    assert!(
        err.contains("fx-alone") && err.contains("fx-notes") && err.contains("fx-deal"),
        "{err}"
    );
}

#[test]
fn the_kits_are_read_in_their_slug_order() {
    let files = files_for("p", [&NOTES, &BOARD, &NOTES]);
    let kits: Vec<&str> = files.iter().map(|(kit, _)| *kit).collect();
    assert_eq!(
        kits,
        ["fx-board", "fx-notes"],
        "sorted, a registration twice once"
    );
}

#[test]
fn a_kits_file_holds_gears_and_without_database_only() {
    let read = parse("# only a comment\n").unwrap();
    assert!(read.gears.is_empty() && read.without_database.is_empty());
    let read = parse(BOARD.profiles[0].1).unwrap();
    assert_eq!(read.without_database["fx-board-other"], "PostgreSQL only");
    let refused = |text: &str| parse(text).err().map(|e| format!("{e:#}"));
    assert!(refused("server:\n  home_dir: /x\n").is_some_and(|e| e.contains("`server`")));
    assert!(refused("gears: [a]\n").is_some_and(|e| e.contains("`gears:`")));
    assert!(refused("- a\n").is_some_and(|e| e.contains("mapping")));
    assert!(
        refused("gears:\n  a: {}\n  a: {}\n").is_some(),
        "a key twice is refused, as in a profile"
    );
}

#[test]
fn a_missing_variable_names_the_kits_file() {
    const NEEDS: KitConfig = KitConfig {
        kit: "fx-tools",
        profiles: &[(
            "p",
            "gears:\n  fx-tools-gear:\n    config:\n      url: \"${STUDIO_KIT_CONFIG_TEST_NEVER_SET}\"\n",
        )],
    };
    let _guard = crate::test_env::lock();
    let err = lay_under_from("p", [&NEEDS], &mut HashMap::new())
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_default();
    assert!(
        err.contains("kits/fx-tools/config/p.yaml")
            && err.contains("STUDIO_KIT_CONFIG_TEST_NEVER_SET"),
        "{err}"
    );
}

#[test]
fn a_placeholder_reads_as_a_value() {
    assert_eq!(
        with_placeholders("a: ${A}\nb: \"${B:-x}/y\"\n"),
        "a: x\nb: \"x/y\"\n"
    );
    assert_eq!(
        configured_gears(BOARD.profiles[0].1).unwrap(),
        BTreeSet::from(["fx-board-gear".to_owned(), "fx-board-other".to_owned()])
    );
}

// The kits in the tree. This crate's tests link no kit, so they read each
// kit's files from disk (`kits_on_disk`); the assembly's tests check that a
// linked kit's crate registers exactly those.

#[test]
fn every_kits_file_reads_and_configures_something() {
    let kits = kits_on_disk();
    assert!(
        kits.iter().any(|k| !k.profiles.is_empty()),
        "no kit in the tree has a config/ folder, which cannot be right"
    );
    for kit in &kits {
        for (profile, text) in kit.profiles {
            let file = format!("kits/{}/config/{profile}.yaml", kit.kit);
            assert!(
                PROFILES.iter().any(|(name, _)| name == profile),
                "{file}: Studio ships no `{profile}` profile"
            );
            let expanded = toolkit_utils::var_expand::expand_env_vars(text)
                .unwrap_or_else(|e| panic!("{file}: {e}; a kit's file needs no variable set"));
            assert!(
                !expanded.contains("${"),
                "{file}: a placeholder survived expansion"
            );
            let read = parse(&expanded).unwrap_or_else(|e| panic!("{file}: {e:#}"));
            assert!(
                !read.gears.is_empty()
                    || !read.types.is_empty()
                    || !read.without_database.is_empty(),
                "{file} says nothing"
            );
        }
    }
}

/// A gear's section is in the profile or in one kit's file, not both: two
/// copies drift, and the profile's would quietly win.
#[test]
fn no_profile_carries_a_section_a_kit_gives_it() {
    let kits = kits_on_disk();
    for (profile, text) in PROFILES {
        let own: Value = serde_yaml::from_str(text).unwrap_or_else(|e| panic!("{profile}: {e}"));
        let own: BTreeSet<&str> = own["gears"]
            .as_object()
            .map(|g| g.keys().map(String::as_str).collect())
            .unwrap_or_default();
        for (kit, kit_text) in files_for(profile, &kits) {
            for gear in configured_gears(kit_text).unwrap() {
                assert!(
                    !own.contains(gear.as_str()),
                    "{profile}.yaml carries `{gear}`, which kits/{kit}/config/{profile}.yaml \
                     configures"
                );
            }
        }
    }
}

/// A profile's gear sections as the loader reads them, every `${…}` a value.
fn profile_gears(profile: &str, text: &str) -> HashMap<String, Value> {
    let own: Value =
        serde_yaml::from_str(&with_placeholders(text)).unwrap_or_else(|e| panic!("{profile}: {e}"));
    serde_json::from_value(own["gears"].clone()).unwrap_or_else(|e| panic!("{profile}: {e}"))
}

/// The `$id`s types-registry is seeded with, `gts://` taken off.
fn seeded(gears: &HashMap<String, Value>) -> BTreeSet<String> {
    gears
        .get(TYPES_REGISTRY)
        .and_then(|r| r.pointer("/config/entities"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(type_id)
        .map(|id| id.trim_start_matches("gts://").to_owned())
        .collect()
}

#[test]
fn every_profile_takes_its_kits_sections() {
    let kits = kits_on_disk();
    for (profile, text) in PROFILES {
        let mut gears = profile_gears(profile, text);
        lay_under_from(profile, &kits, &mut gears).unwrap_or_else(|e| panic!("{profile}: {e:#}"));
    }
}

const SEEDS: KitConfig = KitConfig {
    kit: "fx-seeds",
    profiles: &[(
        "p",
        "types:\n  - \"$id\": \"gts://fx.seeds.a.v1~\"\n    description: a\n  - \"$id\": \"gts://fx.seeds.b.v1~\"\n",
    )],
};

fn with_registry(ids: &[&str]) -> HashMap<String, Value> {
    let entities: Vec<Value> = ids.iter().map(|id| json!({ "$id": id })).collect();
    gears(
        json!({ "types-registry": { "database": { "server": "s" }, "config": { "entities": entities, "other": 1 } } }),
    )
}

#[test]
fn a_kits_types_are_added_after_the_profiles_own() {
    let mut loaded = with_registry(&["gts://core.a.v1~"]);
    lay_under_from("p", [&NOTES, &SEEDS], &mut loaded).unwrap();
    assert_eq!(
        loaded["types-registry"],
        json!({ "database": { "server": "s" }, "config": { "other": 1, "entities": [
            { "$id": "gts://core.a.v1~" },
            { "$id": "gts://fx.seeds.a.v1~", "description": "a" },
            { "$id": "gts://fx.seeds.b.v1~" }
        ] } }),
        "the list is added to, not replaced; the rest of the section is the profile's"
    );
    // A profile no kit seeds keeps its list as it was.
    let mut alone = with_registry(&["gts://core.a.v1~"]);
    lay_under_from("q", [&SEEDS], &mut alone).unwrap();
    assert_eq!(seeded(&alone), BTreeSet::from(["core.a.v1~".to_owned()]));
}

#[test]
fn a_type_is_seeded_once() {
    let err = |configs: &[&KitConfig], ids: &[&str]| {
        lay_under_from("p", configs.iter().copied(), &mut with_registry(ids))
            .err()
            .map(|e| format!("{e:#}"))
            .unwrap_or_default()
    };
    let by_profile = err(&[&SEEDS], &["gts://fx.seeds.b.v1~"]);
    assert!(
        by_profile.contains("fx.seeds.b.v1~")
            && by_profile.contains("the profile")
            && by_profile.contains("fx-seeds"),
        "{by_profile}"
    );
    const AGAIN: KitConfig = KitConfig {
        kit: "fx-again",
        profiles: &[("p", "types:\n  - \"$id\": \"gts://fx.seeds.a.v1~\"\n")],
    };
    let by_kits = err(&[&AGAIN, &SEEDS], &[]);
    assert!(
        by_kits.contains("fx.seeds.a.v1~")
            && by_kits.contains("fx-again")
            && by_kits.contains("fx-seeds"),
        "{by_kits}"
    );
}

#[test]
fn a_kits_types_need_the_profiles_types_registry() {
    let err = lay_under_from("p", [&SEEDS], &mut HashMap::new())
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_default();
    assert!(
        err.contains("types-registry") && err.contains("fx-seeds"),
        "{err}"
    );
}

#[test]
fn types_is_a_list_of_documents_with_an_id() {
    assert!(parse("types: { a: 1 }\n").is_err());
    assert!(parse("types:\n  - description: no id\n").is_err());
    assert_eq!(parse("types:\n  - \"$id\": x\n").unwrap().types.len(), 1);
}

/// ADR-0079: the core's profiles seed the core's types only. A tenant type
/// a kit's code reads, and the core's does not, is the kit's to seed under
/// `types:` in `kits/<slug>/config/<profile>.yaml`.
#[test]
fn no_core_profile_seeds_a_kits_type() {
    let kits = kits_own_tenant_types();
    assert!(
        !kits.is_empty(),
        "no kit's code names a tenant type of its own, which cannot be right: \
         teach `kits_own_tenant_types` the form the kits now use"
    );
    for (profile, text) in PROFILES {
        for id in seeded(&profile_gears(profile, text)) {
            if let Some(owners) = kits.get(&id) {
                panic!(
                    "{profile}.yaml seeds `{id}`, which only the {owners:?} kit reads: move it \
                     under `types:` in kits/<slug>/config/{profile}.yaml"
                );
            }
        }
    }
}

/// A kit seeds the tenant types its own code reads, no other.
#[test]
fn a_kit_seeds_only_types_its_code_reads() {
    let kits = kits_own_tenant_types();
    for kit in kits_on_disk() {
        for (profile, text) in kit.profiles {
            let read = parse(&with_placeholders(text)).unwrap();
            for doc in &read.types {
                let id = type_id(doc)
                    .unwrap_or_default()
                    .trim_start_matches("gts://");
                assert!(
                    kits.get(id).is_some_and(|owners| owners.contains(kit.kit)),
                    "kits/{}/config/{profile}.yaml seeds `{id}`, which the kit's code does not \
                     read (or the core's does)",
                    kit.kit
                );
            }
        }
    }
}
