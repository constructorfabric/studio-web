//! The kits' sections of the deployment profiles (docs/design/core-names-no-kit.md,
//! wave 5b). A profile, `config/<name>.yaml`, names no kit: each kit keeps
//! its gears' sections for that profile in its own folder,
//! `kits/<slug>/config/<name>.yaml`, which its crate registers
//! (`studio_kit_ports::composition::KitConfig`). Loading `--config
//! config/<name>.yaml` lays, each over the one before:
//!
//! 1. the toolkit's defaults;
//! 2. the linked kits' sections for `<name>`, the profile's file name without
//!    `.yaml`, in the kits' slug order;
//! 3. the profile;
//! 4. its `APP__` variables;
//! 5. each `--overlay` ([`crate::config_overlay`]).
//!
//! A mapping merges into the one below key by key; anything else (a scalar,
//! a list) replaces it. Steps 1, 3 and 4 are the toolkit's loader; this
//! module lays what it loaded over step 2, so the profile and its variables
//! win over a kit's section as they won over the same section in the
//! profile. A gear's section comes from one kit. A kit this build does not
//! link brings none; a switched-off kit's sections are laid all the same, as
//! the profile carried them, and its gears stand down by themselves.
//!
//! **The kits' types** (wave 10). A tenant-metadata type a kit's gear reads
//! is seeded through types-registry's `config.entities`, a list, which a
//! kit's section could only replace. So a kit's file lists its type
//! documents under `types:`, and they are added after the profile's own
//! entities, in the kits' slug order: the profile seeds the core's types
//! only. A `$id` seeded twice, by the profile and a kit or by two kits, stops
//! the load, as types-registry would refuse the second copy. A profile with
//! no `types-registry` section fails to load when a linked kit lists
//! `types:`: such a profile must carry the section.
//!
//! A kit's file is expanded as the profile is (`${VAR}` must be set,
//! `${VAR:-default}` need not be) and read by the YAML reader the toolkit
//! reads the profile with (`serde-saphyr`, a key twice is refused), so a
//! section reads the same in either. It holds `gears:`, `types:` and, for the
//! core's check of the profiles only, `without_database:`: which of the kit's
//! gears that profile leaves without a database, and why (`gts_inventory.rs`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value};
use studio_kit_ports::composition::KitConfig;

/// The name a profile is known by: its file's name without `.yaml` (`k8s`
/// for `config/k8s.yaml`).
pub(crate) fn profile_name(path: &Path) -> Option<&str> {
    path.file_stem()?.to_str()
}

/// The gear the kits' `types:` are seeded through.
const TYPES_REGISTRY: &str = "types-registry";

/// One kit's file for one profile, read.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct KitSections {
    /// The sections it gives its gears.
    pub gears: Map<String, Value>,
    /// The type documents it seeds in types-registry (`config.entities`).
    pub types: Vec<Value>,
    /// The gears it leaves without a database there, each with the reason.
    pub without_database: BTreeMap<String, String>,
}

/// A kit's file, already expanded.
pub(crate) fn parse(text: &str) -> Result<KitSections> {
    let opts = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
    };
    let value: Value =
        serde_saphyr::from_str_with_options(text, opts).context("a kit's configuration is YAML")?;
    let mut top = match value {
        Value::Object(top) => top,
        // A file of comments only.
        Value::Null => Map::new(),
        _ => {
            bail!("a kit's configuration is a mapping: `gears:`, `types:` and `without_database:`")
        }
    };
    let gears = match top.remove("gears") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(gears)) => gears,
        Some(_) => bail!("`gears:` is a mapping of a gear's name to its section"),
    };
    let types = match top.remove("types") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(types)) => types,
        Some(_) => bail!("`types:` is a list of type documents, each with its `$id`"),
    };
    for doc in &types {
        if type_id(doc).is_none() {
            bail!("each document under `types:` has a `$id`");
        }
    }
    let without_database = match top.remove("without_database") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(value) => serde_json::from_value(value)
            .context("`without_database:` is a mapping of a gear's name to the reason")?,
    };
    if let Some(other) = top.keys().next() {
        bail!(
            "a kit's configuration holds `gears:`, `types:` and `without_database:` only, \
             not `{other}`"
        );
    }
    Ok(KitSections {
        gears,
        types,
        without_database,
    })
}

/// A type document's `$id`.
fn type_id(doc: &Value) -> Option<&str> {
    doc.get("$id").and_then(Value::as_str)
}

/// Each kit's file for `profile`, as written, in the kits' slug order.
pub(crate) fn files_for<'a>(
    profile: &str,
    configs: impl IntoIterator<Item = &'a KitConfig>,
) -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&'static str, &'static str)> = configs
        .into_iter()
        .flat_map(|c| {
            c.profiles
                .iter()
                .filter(|(name, _)| *name == profile)
                .map(|(_, text)| (c.kit, *text))
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// What the kits give `profile`, expanded from the environment.
struct KitsSections {
    /// Each gear's section, from the one kit that configures it.
    gears: Map<String, Value>,
    /// The type documents to seed, each with the kit that brings it.
    types: Vec<(&'static str, Value)>,
}

/// The sections the kits give `profile`'s gears, and the types they seed.
fn sections_for<'a>(
    profile: &str,
    configs: impl IntoIterator<Item = &'a KitConfig>,
) -> Result<KitsSections> {
    let mut out = Map::new();
    let mut types = Vec::new();
    let mut owners: HashMap<String, &str> = HashMap::new();
    for (kit, text) in files_for(profile, configs) {
        let file = format!("kits/{kit}/config/{profile}.yaml");
        let expanded = toolkit_utils::var_expand::expand_env_vars(text).map_err(|e| {
            anyhow!(
                "{file}: {e}; every ${{VAR}} in a kit's configuration must be set in the \
                 environment (write ${{VAR:-default}} for an optional one)"
            )
        })?;
        let sections = parse(&expanded).with_context(|| file.clone())?;
        for (gear, section) in sections.gears {
            if let Some(other) = owners.insert(gear.clone(), kit) {
                bail!(
                    "`{gear}` has a section in the {other} kit's and the {kit} kit's \
                     configuration of the {profile} profile; a gear's section comes from one kit"
                );
            }
            out.insert(gear, section);
        }
        types.extend(sections.types.into_iter().map(|doc| (kit, doc)));
    }
    Ok(KitsSections { gears: out, types })
}

/// Lay a loaded profile's gear sections (the profile and its `APP__`
/// variables) over the linked kits' sections for it.
pub(crate) fn lay_under(profile: &Path, gears: &mut HashMap<String, Value>) -> Result<()> {
    let Some(name) = profile_name(profile) else {
        return Ok(());
    };
    lay_under_from(name, studio_kit_ports::composition::kit_configs(), gears)
}

pub(crate) fn lay_under_from<'a>(
    profile: &str,
    configs: impl IntoIterator<Item = &'a KitConfig>,
    gears: &mut HashMap<String, Value>,
) -> Result<()> {
    let kits = sections_for(profile, configs)?;
    for (gear, mut section) in kits.gears {
        if let Some(own) = gears.remove(&gear) {
            crate::config_overlay::merge(&mut section, &own);
        }
        gears.insert(gear, section);
    }
    seed_types(profile, kits.types, gears)
}

/// Add the kits' type documents after the profile's own in types-registry's
/// `config.entities`; a `$id` seeded twice stops the load.
fn seed_types(
    profile: &str,
    types: Vec<(&'static str, Value)>,
    gears: &mut HashMap<String, Value>,
) -> Result<()> {
    if types.is_empty() {
        return Ok(());
    }
    let Some(registry) = gears.get_mut(TYPES_REGISTRY) else {
        let kits: std::collections::BTreeSet<&str> = types.iter().map(|(kit, _)| *kit).collect();
        bail!(
            "the {profile} profile has no `{TYPES_REGISTRY}` section, and the kits {kits:?} \
             seed types through it"
        );
    };
    let Some(section) = registry.as_object_mut() else {
        bail!("`{TYPES_REGISTRY}` of the {profile} profile is not a mapping");
    };
    let config = section
        .entry("config")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(config) = config.as_object_mut() else {
        bail!("`{TYPES_REGISTRY}.config` of the {profile} profile is not a mapping");
    };
    let entities = config
        .entry("entities")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(entities) = entities.as_array_mut() else {
        bail!("`{TYPES_REGISTRY}.config.entities` of the {profile} profile is not a list");
    };
    let mut seeded: HashMap<String, &str> = entities
        .iter()
        .filter_map(type_id)
        .map(|id| (id.to_owned(), "the profile"))
        .collect();
    for (kit, doc) in types {
        let id = type_id(&doc).unwrap_or_default().to_owned();
        if let Some(by) = seeded.insert(id.clone(), kit) {
            let by = if by == "the profile" {
                by.to_owned()
            } else {
                format!("the {by} kit")
            };
            bail!(
                "`{id}` is seeded twice in the {profile} profile: by {by} and by the {kit} kit's \
                 `types:`; a type is seeded once, by the kit whose gear reads it"
            );
        }
        entities.push(doc);
    }
    Ok(())
}

/// A kit's file with every `${…}` in it replaced by `x`, set or not: what it
/// reads as once its deployment's variables are there. For the checks.
#[cfg(any(test, feature = "assembly-tests"))]
pub fn with_placeholders(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            break;
        };
        out.push('x');
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// The gears a kit's file names, under `gears:` or `without_database:`. For
/// the assembly's check that a kit configures only its own gears.
#[cfg(any(test, feature = "assembly-tests"))]
pub fn configured_gears(text: &str) -> Result<std::collections::BTreeSet<String>> {
    let read = parse(&with_placeholders(text))?;
    Ok(read
        .gears
        .into_iter()
        .map(|(gear, _)| gear)
        .chain(read.without_database.into_keys())
        .collect())
}

/// Every kit's files in the tree (`kits/<slug>/config/<profile>.yaml`), as
/// its crate would register them: the core's tests link no kit, so they read
/// the kits from disk. The assembly's tests check that each linked kit
/// registers exactly these.
#[cfg(test)]
pub(crate) fn kits_on_disk() -> Vec<KitConfig> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for dir in crate::kits_layout::kit_dirs(root) {
        let Some(slug) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(dir.join("config")) else {
            continue;
        };
        let mut profiles: Vec<(&'static str, &'static str)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let profile = name.strip_suffix(".yaml")?.to_owned();
                let text = std::fs::read_to_string(e.path()).ok()?;
                Some((
                    &*Box::leak(profile.into_boxed_str()),
                    &*Box::leak(text.into_boxed_str()),
                ))
            })
            .collect();
        profiles.sort_unstable();
        out.push(KitConfig {
            kit: Box::leak(slug.to_owned().into_boxed_str()),
            profiles: Box::leak(profiles.into_boxed_slice()),
        });
    }
    out
}

/// The tenant types the kits' code reads and the core's does not, each with
/// the kit that reads it: the types a kit seeds through its `types:`, never
/// the core's profile. Read from the source on disk, as the core's tests
/// link no kit: every `"gts.cf.core.am.tenant_…v1~cf.studio.…~"` literal in
/// a kit's backend outside its tests, less those the core's own code names
/// (`src/`, `crates/`), which are the core's.
#[cfg(test)]
pub(crate) fn kits_own_tenant_types() -> BTreeMap<String, std::collections::BTreeSet<String>> {
    fn production_rust(dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // A source tree holds no `tests/` folder; its test modules are
            // `*_tests.rs` and `tests.rs` files beside the code.
            if path.is_dir() {
                production_rust(&path, out);
            } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
                out.extend(std::fs::read_to_string(&path).ok());
            }
        }
    }
    fn tenant_types(text: &str) -> Vec<String> {
        const STARTS: [&str; 2] = [
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.",
            "gts.cf.core.am.tenant_type.v1~cf.studio.",
        ];
        let mut out = Vec::new();
        for start in STARTS {
            for (at, _) in text.match_indices(start) {
                let rest = &text[at + start.len()..];
                if let Some(end) = rest.find('~') {
                    let tail = &rest[..end];
                    if !tail.is_empty()
                        && tail.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.'
                        })
                    {
                        out.push(format!("{start}{tail}~"));
                    }
                }
            }
        }
        out
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut core = Vec::new();
    production_rust(&root.join("src"), &mut core);
    production_rust(&root.join("crates"), &mut core);
    let core: std::collections::BTreeSet<String> =
        core.iter().flat_map(|t| tenant_types(t)).collect();
    let mut out: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
    for dir in crate::kits_layout::kit_dirs(root) {
        let Some(slug) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let mut texts = Vec::new();
        production_rust(&dir.join("backend").join("src"), &mut texts);
        for id in texts.iter().flat_map(|t| tenant_types(t)) {
            if !core.contains(&id) {
                out.entry(id).or_default().insert(slug.to_owned());
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "kit_config_tests.rs"]
mod tests;
