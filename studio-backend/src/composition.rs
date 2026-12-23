//! Which kits run in this deployment (ADR-0079 §5): the composition switch.
//!
//! Our own kits are linked into the binary; the deployment's configuration
//! says which of them start. A kit's gear says which kit it belongs to in its
//! own module:
//!
//! ```ignore
//! inventory::submit! {
//!     crate::composition::KitGear { gear: "studio-reports", kit: "org-reports" }
//! }
//! ```
//!
//! and asks [`gear_on`] at `init`, `register_rest` and `migrations`: a gear
//! whose kit is switched off starts nothing, keeps no tables and mounts no
//! route. The core's ports ask the same question of every contribution
//! ([`contributes`], by the gear that registered it), so a switched-off kit
//! brings no MCP tool, Overview block, status part, inbox source, access rule,
//! schedule or cost meter either. A gear no kit claims is the core's: it
//! always runs.
//!
//! The setting is `vendor.studio.kits` in the configuration file:
//!
//! ```yaml
//! vendor:
//!   studio:
//!     kits:
//!       edition: studio     # `studio` (the default) or `glasshouse`
//!       enabled: all        # `all` (the default), `none`, or a list of slugs
//!       disabled: []        # slugs taken out of `enabled`
//! ```
//!
//! An **edition** is a set of kits, and its file is the single source of it
//! (`studio-backend/editions/<edition>.json`, [`editions`], #1222): each
//! built-in kit of the edition on one level, `required`, `default` or
//! `optional`. A built-in kit the file does not list is not part of the
//! edition and does not run. `all` means every kit of the deployment's
//! edition; `none` no kit (only possible where the edition requires none); a
//! list narrows the edition to those kits, and a slug outside the edition
//! fails the start (add it to the edition's file instead). `disabled` takes a
//! `default` or `optional` kit out; a `required` one fails the start.
//!
//! Which kits are linked is the build's: each kit crate the assembly's
//! `Cargo.toml` (`studio-backend/assembly/`) depends on (a path under
//! `kits/`, or a git dependency pinned to a tag, #1200), linked by its
//! `build.rs`. A linked kit whose `kit.json`
//! `studio` range does not admit this Studio does not run, whatever the
//! setting says.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::Value;

/// A kit's gear, as the kit's module registers it: the gear starts only
/// while its kit is switched on. Defined in `studio_kit_ports::composition`,
/// so a kit's own crate submits the same type this module collects.
pub use studio_kit_ports::composition::KitGear;

/// The `vendor` section this module reads.
const VENDOR: &str = "studio";

/// The edition every deployment runs unless it names another, and the one a
/// kit that names no edition belongs to.
pub const EDITION_STUDIO: &str = "studio";
/// The Glasshouse edition: a vendor opens its code to partner companies
/// (`docs/glasshouse-plan.md`).
pub const EDITION_GLASSHOUSE: &str = "glasshouse";
/// Every edition this binary knows.
pub const EDITIONS: [&str; 2] = [EDITION_STUDIO, EDITION_GLASSHOUSE];

// Each edition's kit set (#1222): `editions/<edition>.json`.
#[path = "composition_editions.rs"]
mod editions;
#[cfg(test)]
pub use editions::{EditionManifest, edition_kits, kit_editions, required_kits_for_test};
pub use editions::{
    KitLevel, edition_manifest, guaranteed, is_opt_in, legacy_kit_fields, required_by_edition,
    required_kit, required_kits_of,
};

/// Which kits run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Composition {
    /// Every kit: the default, and what a deployment without the setting gets.
    All,
    /// Only these kits.
    Only(BTreeSet<String>),
}

impl Composition {
    /// Whether kit `slug` runs. A kit this binary does not link (an official
    /// kit, an organization's own, loaded at run time) is not the switch's to
    /// govern: it runs wherever it is installed, whatever the edition.
    pub fn kit_on(&self, slug: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(kits) => kits.contains(slug) || !linked_kits().contains(slug),
        }
    }

    /// The kits known to this binary that do not run, sorted.
    pub fn off(&self) -> Vec<String> {
        known_kits()
            .into_iter()
            .filter(|k| !self.kit_on(k))
            .collect()
    }
}

/// `vendor.studio.kits`, as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct KitsSetting {
    #[serde(default)]
    edition: Option<String>,
    #[serde(default)]
    enabled: Option<Slugs>,
    #[serde(default)]
    disabled: Option<Slugs>,
}

/// A list of slugs, written as a YAML list or one comma-separated string.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Slugs {
    List(Vec<String>),
    Text(String),
}

impl Slugs {
    fn items(&self) -> Vec<String> {
        let raw: Vec<&str> = match self {
            Self::List(l) => l.iter().map(String::as_str).collect(),
            Self::Text(t) => t.split(',').collect(),
        };
        raw.into_iter()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

/// Every kit gear registered, `(gear, kit)`: each [`KitGear`] the build
/// links, or a test's fake kits' (`kit_registry::testing::fake_kits`).
fn kit_gears() -> impl Iterator<Item = (&'static str, &'static str)> {
    #[cfg(test)]
    let fake = crate::kit_registry::testing::kit_set().map(|set| set.gears.as_slice());
    #[cfg(not(test))]
    let fake: Option<&'static [(&'static str, &'static str)]> = None;
    let linked = fake.is_none().then(|| {
        inventory::iter::<KitGear>
            .into_iter()
            .map(|g| (g.gear, g.kit))
    });
    fake.into_iter()
        .flatten()
        .copied()
        .chain(linked.into_iter().flatten())
}

/// Every kit this binary knows: the built-in kits' slugs and every kit a gear
/// registered for.
pub fn known_kits() -> BTreeSet<String> {
    crate::kit_registry::service::builtin_catalogue()
        .into_iter()
        .map(|k| k.slug)
        .chain(kit_gears().map(|(_, kit)| kit.to_owned()))
        .collect()
}

/// [`known_kits`], read once: the set is fixed when the binary is built.
fn linked_kits() -> &'static BTreeSet<String> {
    // A test's fake kits (`kit_registry::testing::fake_kits`).
    #[cfg(test)]
    if let Some(set) = crate::kit_registry::testing::kit_set() {
        return set.known.get_or_init(known_kits);
    }
    static LINKED: OnceLock<BTreeSet<String>> = OnceLock::new();
    LINKED.get_or_init(known_kits)
}

/// `vendor.studio.kits`, read; no section is the default setting.
fn setting_of(section: Option<&Value>) -> Result<KitsSetting> {
    match section.and_then(|s| s.get("kits")) {
        None | Some(Value::Null) => Ok(KitsSetting::default()),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| {
            anyhow::anyhow!("vendor.{VENDOR}.kits: {e}; write `edition`, `enabled` and `disabled`")
        }),
    }
}

/// The edition a setting names: `studio` when it names none (or an empty
/// string, as an unset environment variable renders).
fn edition_in(setting: &KitsSetting) -> Result<String> {
    let edition = setting
        .edition
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .unwrap_or(EDITION_STUDIO);
    if !EDITIONS.contains(&edition) {
        bail!("vendor.{VENDOR}.kits.edition is `{edition}`; the editions are {EDITIONS:?}");
    }
    Ok(edition.to_owned())
}

/// The edition `vendor.studio` (the section, if any) names.
pub fn edition_from_vendor(section: Option<&Value>) -> Result<String> {
    edition_in(&setting_of(section)?)
}

/// The composition `vendor.studio` (the section, if any) asks for.
pub fn from_vendor(section: Option<&Value>) -> Result<Composition> {
    from_vendor_outside(
        section,
        &crate::kit_registry::builtin_outside_studio_range(),
    )
}

/// [`from_vendor`], with `outside` the linked kits built for other Studio
/// versions: they do not run.
fn from_vendor_outside(section: Option<&Value>, outside: &[String]) -> Result<Composition> {
    let setting = setting_of(section)?;
    let edition = edition_in(&setting)?;
    let known = known_kits();
    let check = |field: &str, slugs: &[String]| -> Result<()> {
        let unknown: Vec<&String> = slugs.iter().filter(|s| !known.contains(*s)).collect();
        if !unknown.is_empty() {
            bail!(
                "vendor.{VENDOR}.kits.{field} names kits this build does not have: {unknown:?}; \
                 the kits are {known:?}"
            );
        }
        Ok(())
    };
    // The edition's file is read and checked before anything is chosen.
    let manifest = editions::edition_manifest(&edition).map_err(|e| anyhow::anyhow!(e))?;
    let of_edition = manifest.slugs();
    let enabled: BTreeSet<String> = match setting.enabled.as_ref().map(Slugs::items) {
        None => of_edition.clone(),
        Some(items) if items.is_empty() => of_edition.clone(),
        Some(items) if items.len() == 1 && items[0] == "all" => of_edition.clone(),
        Some(items) if items.len() == 1 && items[0] == "none" => BTreeSet::new(),
        Some(items) => {
            check("enabled", &items)?;
            // The edition decides which kits it has; a deployment only
            // narrows it (#1222).
            let foreign: Vec<&String> = items.iter().filter(|k| !of_edition.contains(*k)).collect();
            if !foreign.is_empty() {
                bail!(
                    "vendor.{VENDOR}.kits.enabled names kits the {edition} edition does not have: \
                     {foreign:?}; a deployment narrows its edition's kit set, it does not add to \
                     it (editions/{edition}.json lists the kits: {of_edition:?})"
                );
            }
            items.into_iter().collect()
        }
    };
    let disabled = setting
        .disabled
        .as_ref()
        .map(Slugs::items)
        .unwrap_or_default();
    check("disabled", &disabled)?;
    let required_off: Vec<&String> = disabled
        .iter()
        .filter(|k| manifest.level_of(k) == Some(KitLevel::Required))
        .collect();
    if !required_off.is_empty() {
        bail!(
            "vendor.{VENDOR}.kits.disabled names kits the {edition} edition requires: \
             {required_off:?} (editions/{edition}.json); a required kit cannot be switched off: \
             deploy another edition"
        );
    }
    // A linked kit built for other Studio versions (its `kit.json` `studio`,
    // #1200) does not run, whatever the setting names: it stays dormant.
    let on: BTreeSet<String> = enabled
        .into_iter()
        .filter(|k| !disabled.contains(k) && !outside.contains(k))
        .collect();
    // An edition does not start without the kits it requires (#1222): a
    // Glasshouse with its protection switched off must not run quietly.
    let missing: Vec<String> = required_kits_of(&edition)
        .map_err(|e| anyhow::anyhow!(e))?
        .into_iter()
        .map(|r| r.slug)
        .filter(|k| !on.contains(k))
        .collect();
    if !missing.is_empty() {
        bail!(
            "the {edition} edition requires the kits {missing:?} (editions/{edition}.json), which \
             vendor.{VENDOR}.kits switches off or which are built for another Studio; switch \
             them on, or deploy another edition"
        );
    }
    Ok(if on == known {
        Composition::All
    } else {
        Composition::Only(on)
    })
}

static CHOSEN: OnceLock<Composition> = OnceLock::new();
static CHOSEN_EDITION: OnceLock<String> = OnceLock::new();

/// Fix the composition for this process from its configuration, before any
/// gear starts. A second call keeps the first answer.
pub fn configure(config: &toolkit::bootstrap::AppConfig) -> Result<()> {
    let section = config.vendor.get(VENDOR);
    let edition = edition_from_vendor(section)?;
    let composition = from_vendor(section)?;
    let off = composition.off();
    for (kit, fields) in legacy_kit_fields() {
        tracing::warn!(
            kit,
            fields = ?fields,
            "kits: a built-in kit's kit.json says `editions` or `opt_in`, which no longer \
             count: the edition's file (editions/<edition>.json) owns the kit set; drop them from \
             the kit"
        );
    }
    let outside = crate::kit_registry::builtin_outside_studio_range();
    if !outside.is_empty() {
        tracing::warn!(
            kits = ?outside,
            studio = crate::kit_registry::STUDIO_VERSION,
            "kits: built for other Studio versions (`studio` in their kit.json); they do not run \
             until a version built for this Studio is linked"
        );
    }
    if off.is_empty() {
        tracing::info!(edition, "kits: every kit is switched on");
    } else {
        tracing::info!(edition, off = ?off, "kits: switched off by vendor.{VENDOR}.kits");
    }
    let _ = CHOSEN.set(composition);
    let _ = CHOSEN_EDITION.set(edition);
    Ok(())
}

// The switch a test sets for its thread: the core's tests', and the
// assembly's (`assembly-tests`), which run the core over the linked kits.
#[cfg(any(test, feature = "assembly-tests"))]
thread_local! {
    static OVERRIDE: std::cell::RefCell<Option<Composition>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` with `composition` in place of the process's, on this thread.
#[cfg(any(test, feature = "assembly-tests"))]
pub fn with<T>(composition: Composition, f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            OVERRIDE.with(|o| *o.borrow_mut() = None);
        }
    }
    OVERRIDE.with(|o| *o.borrow_mut() = Some(composition));
    let _reset = Reset;
    f()
}

fn current_kit_on(slug: &str) -> bool {
    #[cfg(any(test, feature = "assembly-tests"))]
    if let Some(on) = OVERRIDE.with(|o| o.borrow().as_ref().map(|c| c.kit_on(slug))) {
        return on;
    }
    CHOSEN.get().is_none_or(|c| c.kit_on(slug))
}

#[cfg(test)]
thread_local! {
    static EDITION_OVERRIDE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Puts the process's edition back on this thread when dropped.
#[cfg(test)]
pub struct EditionReset;

#[cfg(test)]
impl Drop for EditionReset {
    fn drop(&mut self) {
        EDITION_OVERRIDE.with(|o| *o.borrow_mut() = None);
    }
}

/// Use `edition` in place of the process's on this thread until the answer
/// is dropped: across the awaits of a current-thread test runtime too.
#[cfg(test)]
pub fn edition_for_test(edition: &str) -> EditionReset {
    EDITION_OVERRIDE.with(|o| *o.borrow_mut() = Some(edition.to_owned()));
    EditionReset
}

/// The edition this deployment runs: `studio` until [`configure`] names
/// another.
pub fn edition() -> String {
    #[cfg(test)]
    if let Some(e) = EDITION_OVERRIDE.with(|o| o.borrow().clone()) {
        return e;
    }
    CHOSEN_EDITION
        .get()
        .cloned()
        .unwrap_or_else(|| EDITION_STUDIO.to_owned())
}

/// Whether a kit loaded at run time (a shelf kit) that declares `editions`
/// belongs in this deployment: one that declares none runs in every edition,
/// so an organization's kit written before editions is offered as before.
/// A built-in kit is governed by [`kit_on`] instead.
pub fn edition_admits(editions: &[String]) -> bool {
    editions.is_empty() || editions.contains(&edition())
}

/// Whether kit `slug` runs in this deployment.
pub fn kit_on(slug: &str) -> bool {
    current_kit_on(slug)
}

/// Whether kit `slug` is available in this deployment, as the portal is told
/// (`available_in_deployment`): a kit this build links runs only while it is
/// switched on; any other kit (an official kit or an organization's own,
/// loaded at run time) is not the switch's to govern, so it is available.
pub fn kit_available(slug: &str) -> bool {
    kit_on(slug) || !linked_kits().contains(slug)
}

/// The kits gear `gear` belongs to, sorted; empty for a core gear.
pub fn kits_of(gear: &str) -> Vec<&'static str> {
    let mut kits: Vec<&'static str> = kit_gears()
        .filter(|(g, _)| *g == gear)
        .map(|(_, kit)| kit)
        .collect();
    kits.sort_unstable();
    kits.dedup();
    kits
}

#[cfg(test)]
/// A kit gear `gear` belongs to, when it is a kit's: the first by slug when
/// several kits bring it ([`kits_of`]).
pub fn kit_of(gear: &str) -> Option<&'static str> {
    kits_of(gear).into_iter().next()
}

/// Whether gear `gear` starts: a core gear always, a kit's gear while any
/// kit that brings it is switched on.
pub fn gear_on(gear: &str) -> bool {
    let kits = kits_of(gear);
    kits.is_empty() || kits.into_iter().any(kit_on)
}

/// The kits' gears this deployment does not run, by name, sorted: those no
/// switched-on kit brings. A gear an on kit shares with an off kit runs, so
/// what it holds is written here.
pub fn gears_off() -> Vec<&'static str> {
    let mut off: Vec<&'static str> = kit_gears()
        .map(|(gear, _)| gear)
        .filter(|g| !gear_on(g))
        .collect();
    off.sort_unstable();
    off.dedup();
    off
}

/// What a kit's gear asks first at `init`: `true`, and said in the log, when
/// its kit is switched off and the gear starts nothing.
pub fn stands_down(gear: &str) -> bool {
    if gear_on(gear) {
        return false;
    }
    tracing::info!(
        gear,
        kits = ?kits_of(gear),
        "kits: no kit that brings the gear runs in this deployment; the gear does not start"
    );
    true
}

// A kit's own crate asks through its port (`studio_kit_ports::composition`),
// and this module answers it: the same answer, a test's override included.
inventory::submit! {
    studio_kit_ports::composition::Composition { gear_on, stands_down, kit_on, guaranteed }
}

/// Whether a contribution to a core port registered by `gear` counts.
pub fn contributes(gear: &str) -> bool {
    gear_on(gear)
}

#[cfg(test)]
#[path = "composition_tests.rs"]
mod tests;
