//! An edition's kit set: the single source of which built-in kits an edition
//! has, and on what level (#1222, `docs/design/studio-kits.md` §3.25).
//!
//! Each edition of [`super::EDITIONS`] has `studio-backend/editions/<edition>.json`,
//! compiled in:
//!
//! ```json
//! { "edition": "glasshouse",
//!   "kits": {
//!     "required": [ { "slug": "…", "version": "^0.1", "reason": "…" } ],
//!     "default":  [ "…" ],
//!     "optional": [ "…" ] },
//!   "guarantees": [ "audit" ] }
//! ```
//!
//! - **required**: always on. The composition refuses to start without it
//!   ([`super::from_vendor`]), and the installer refuses removing it
//!   (`KIT_REQUIRED_BY_EDITION`); the catalogue and the installed list say so
//!   (`required_by_edition`).
//! - **default**: on, a base kit of every organization. A deployment may
//!   switch one off (`vendor.studio.kits.disabled`); an organization may
//!   remove one its `kit.json` says is `organization_removable` (ADR-0074).
//! - **optional**: on, but a base kit of no organization until somebody
//!   installs it (ADR-0068 §7; what `opt_in` in a `kit.json` said before).
//!
//! `guarantees` (ADR-0092 D2) names what the core guarantees where the edition
//! runs, in words of the core's ([`GUARANTEES`]), never a kit's slug: `audit`,
//! a gated action whose audit event is not kept is refused, and the start
//! fails with no audit recorder; `model-guard` (#1223), a model request with
//! no guard registered to check it is refused, and the start fails with no
//! guard (`kit_registry::model_guard_boot_check`); `opencode-only`, no agent
//! harness but OpenCode is driven from Studio (ADR-0094 amendment);
//! `session-egress-closed` (#1224), a session launches only on a runtime that
//! confines its egress to the installation's allow-list; `ide-boundary`
//! (#1146), a session whose boundary policy is owed and cannot be read gets
//! the strictest one, never none; `build-protection` (#1306), a build's log
//! is masked before it is shown, an image carrying the project's source or a
//! source map is refused, and so is a deploy that turns on a debugger;
//! `transfers-reviewed` (#1305), the IDE proxy refuses the IDE's own
//! download paths and records its uploads, and a file leaves a session only
//! through a download a reviewer approved.
//! Absent, the edition guarantees nothing.
//!
//! A built-in kit no level of the deployment's edition lists is not part of
//! it: it does not run. The slugs are data: the core names no kit. A kit's own
//! `kit.json` no longer says which editions it runs in, nor whether it is
//! opt-in; a linked kit that still does is warned about and not heeded
//! ([`legacy_kit_fields`]).

use std::collections::BTreeSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use super::{EDITION_GLASSHOUSE, EDITION_STUDIO, EDITIONS};

/// Every edition's file as written, by edition.
const EDITION_MANIFESTS: [(&str, &str); 2] = [
    (EDITION_STUDIO, include_str!("../editions/studio.json")),
    (
        EDITION_GLASSHOUSE,
        include_str!("../editions/glasshouse.json"),
    ),
];

/// The words an edition's `guarantees` may say: what the core guarantees
/// (ADR-0092 D2: the audit; #1223: that no model request leaves unchecked;
/// ADR-0094 amendment: OpenCode only; #1224: closed session egress; #1146: a
/// session never goes without a boundary policy; #1306: a build's code is
/// protected on its way out; #1305: files leave a session only as a reviewer
/// approved).
pub const GUARANTEES: [&str; 7] = [
    studio_kit_ports::audit::GUARANTEE,
    studio_kit_ports::model_guard::GUARANTEE,
    studio_kit_ports::composition::OPENCODE_ONLY,
    studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE,
    studio_kit_ports::composition::IDE_BOUNDARY,
    studio_kit_ports::composition::BUILD_PROTECTION,
    studio_kit_ports::composition::TRANSFERS_REVIEWED,
];

/// `editions/<edition>.json`, as written.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditionManifest {
    pub edition: String,
    pub kits: EditionKits,
    /// What the core guarantees where this edition runs, from
    /// [`GUARANTEES`]; none when absent.
    #[serde(default)]
    pub guarantees: Vec<String>,
}

/// An edition's kits, by level.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditionKits {
    #[serde(default)]
    pub required: Vec<RequiredKit>,
    #[serde(default)]
    pub default: Vec<String>,
    #[serde(default)]
    pub optional: Vec<String>,
}

/// One kit an edition cannot run without.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequiredKit {
    pub slug: String,
    /// A semver range in Cargo's syntax, held against the kit's own `kit.json`
    /// `version`; absent admits any.
    #[serde(default)]
    pub version: Option<String>,
    /// The sentence a refusal and a screen show.
    #[serde(default)]
    pub reason: Option<String>,
}

/// The level an edition lists a kit on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KitLevel {
    Required,
    Default,
    Optional,
}

impl KitLevel {
    /// Every level, strongest first.
    pub const ALL: [KitLevel; 3] = [Self::Required, Self::Default, Self::Optional];

    /// The level as the edition file and the API spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Default => "default",
            Self::Optional => "optional",
        }
    }
}

impl EditionManifest {
    /// Every kit the edition lists, each with its level, strongest level
    /// first and in the file's order within one.
    pub fn levels(&self) -> Vec<(String, KitLevel)> {
        self.kits
            .required
            .iter()
            .map(|r| (r.slug.clone(), KitLevel::Required))
            .chain(
                self.kits
                    .default
                    .iter()
                    .map(|s| (s.clone(), KitLevel::Default)),
            )
            .chain(
                self.kits
                    .optional
                    .iter()
                    .map(|s| (s.clone(), KitLevel::Optional)),
            )
            .collect()
    }

    /// The level the edition lists kit `slug` on, if it lists it.
    pub fn level_of(&self, slug: &str) -> Option<KitLevel> {
        self.levels()
            .into_iter()
            .find(|(s, _)| s == slug)
            .map(|(_, l)| l)
    }

    /// Every kit the edition lists, sorted.
    pub fn slugs(&self) -> BTreeSet<String> {
        self.levels().into_iter().map(|(s, _)| s).collect()
    }
}

/// What a check needs of a built-in kit: its version and the kits it
/// `requires`. `None` for a slug no built-in kit has.
pub(crate) struct KitFacts {
    pub version: Option<String>,
    pub requires: Vec<String>,
}

fn builtin_facts(slug: &str) -> Option<KitFacts> {
    crate::kit_registry::builtin_manifest(slug).map(|m| KitFacts {
        version: m.version.clone(),
        requires: m.requires.clone(),
    })
}

/// Read `body`, the file of `edition`, and check it against the built-in
/// kits `kit` describes.
pub(crate) fn read_edition_manifest(
    edition: &str,
    body: &str,
    kit: &dyn Fn(&str) -> Option<KitFacts>,
) -> Result<EditionManifest, String> {
    let file = format!("editions/{edition}.json");
    let m: EditionManifest =
        serde_json::from_str(body).map_err(|e| format!("{file} does not read: {e}"))?;
    if !EDITIONS.contains(&m.edition.as_str()) {
        return Err(format!(
            "{file}: `edition` is `{}`; the editions are {EDITIONS:?}",
            m.edition
        ));
    }
    if m.edition != edition {
        return Err(format!(
            "{file}: `edition` is `{}`, not the file's `{edition}`",
            m.edition
        ));
    }
    let mut said = BTreeSet::new();
    for word in &m.guarantees {
        if !GUARANTEES.contains(&word.as_str()) {
            return Err(format!(
                "{file}: `{word}` is no guarantee; the guarantees are {GUARANTEES:?}"
            ));
        }
        if !said.insert(word.as_str()) {
            return Err(format!("{file}: the guarantee `{word}` is said twice"));
        }
    }
    let listed = m.levels();
    let mut seen = BTreeSet::new();
    for (slug, _) in &listed {
        if !seen.insert(slug.as_str()) {
            return Err(format!(
                "{file}: `{slug}` is listed twice; a kit has one level"
            ));
        }
        if kit(slug).is_none() {
            return Err(format!(
                "{file}: `{slug}` is no built-in kit; an edition lists built-in kits only"
            ));
        }
    }
    // A kit of the edition whose `requires` names a kit outside it would run
    // there with that kit's gear stopped.
    for (slug, level) in &listed {
        let Some(facts) = kit(slug) else {
            continue;
        };
        for r in &facts.requires {
            if !seen.contains(r.as_str()) {
                return Err(format!(
                    "{file}: `{slug}` requires `{r}`, which the edition does not list"
                ));
            }
            // A required kit cannot stand on a kit a deployment may switch off.
            if *level == KitLevel::Required && m.level_of(r) != Some(KitLevel::Required) {
                return Err(format!(
                    "{file}: the required `{slug}` requires `{r}`, which is not required too"
                ));
            }
        }
    }
    for r in &m.kits.required {
        let slug = r.slug.as_str();
        let Some(range) = r.version.as_deref() else {
            continue;
        };
        let req = semver::VersionReq::parse(range.trim()).map_err(|e| {
            format!("{file}: `{slug}` `version` `{range}` is not a semver range: {e}")
        })?;
        let version = kit(slug).and_then(|f| f.version);
        let admitted = version
            .as_deref()
            .and_then(|v| semver::Version::parse(v).ok())
            .is_some_and(|v| req.matches(&v));
        if !admitted {
            return Err(format!(
                "{file}: `{slug}` is at {}, outside the required `{range}`",
                version.as_deref().unwrap_or("no version")
            ));
        }
    }
    Ok(m)
}

/// Every edition's file, read and checked once.
pub fn edition_manifests() -> Result<&'static [EditionManifest], String> {
    fn read(files: &[(&str, &str)]) -> Result<Vec<EditionManifest>, String> {
        EDITIONS
            .iter()
            .map(|edition| {
                let body = files
                    .iter()
                    .find(|(e, _)| e == edition)
                    .map(|(_, b)| *b)
                    .ok_or_else(|| {
                        format!("the edition {edition} has no editions/{edition}.json")
                    })?;
                read_edition_manifest(edition, body, &builtin_facts)
            })
            .collect()
    }
    // A test's fake kits (`kit_registry::testing::fake_kits`) and their
    // editions.
    #[cfg(test)]
    if let Some(set) = crate::kit_registry::testing::kit_set() {
        return set
            .editions_read
            .get_or_init(|| read(&set.editions))
            .as_deref()
            .map_err(Clone::clone);
    }
    static READ: OnceLock<Result<Vec<EditionManifest>, String>> = OnceLock::new();
    READ.get_or_init(|| read(&EDITION_MANIFESTS))
        .as_deref()
        .map_err(Clone::clone)
}

/// The file of `edition`.
pub fn edition_manifest(edition: &str) -> Result<&'static EditionManifest, String> {
    edition_manifests()?
        .iter()
        .find(|m| m.edition == edition)
        .ok_or_else(|| format!("the edition {edition} has no editions/{edition}.json"))
}

/// The kits `edition` requires, from its file.
pub fn required_kits_of(edition: &str) -> Result<Vec<RequiredKit>, String> {
    Ok(edition_manifest(edition)?.kits.required.clone())
}

/// The kits `edition` lists on any level, sorted: the edition's kit set.
#[cfg(test)]
pub fn edition_kits(edition: &str) -> BTreeSet<String> {
    edition_manifest(edition)
        .map(EditionManifest::slugs)
        .unwrap_or_default()
}

/// The editions that list kit `slug`, in [`EDITIONS`]' order.
#[cfg(test)]
pub fn kit_editions(slug: &str) -> Vec<String> {
    edition_manifests()
        .unwrap_or_default()
        .iter()
        .filter(|m| m.level_of(slug).is_some())
        .map(|m| m.edition.clone())
        .collect()
}

#[cfg(test)]
thread_local! {
    static REQUIRED_OVERRIDE: std::cell::RefCell<Option<Vec<RequiredKit>>> =
        const { std::cell::RefCell::new(None) };
}

/// Puts the edition's own required kits back on this thread when dropped.
#[cfg(test)]
pub struct RequiredReset;

#[cfg(test)]
impl Drop for RequiredReset {
    fn drop(&mut self) {
        REQUIRED_OVERRIDE.with(|o| *o.borrow_mut() = None);
    }
}

/// Use `slugs` as the deployment's edition's required kits on this thread
/// until the answer is dropped (across a current-thread test runtime's
/// awaits too).
#[cfg(test)]
pub fn required_kits_for_test(slugs: &[&str]) -> RequiredReset {
    let kits = slugs
        .iter()
        .map(|s| RequiredKit {
            slug: (*s).to_owned(),
            version: None,
            reason: Some(format!("a test requires {s}")),
        })
        .collect();
    REQUIRED_OVERRIDE.with(|o| *o.borrow_mut() = Some(kits));
    RequiredReset
}

#[cfg(test)]
thread_local! {
    static GUARANTEED_OVERRIDE: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Puts the edition's own guarantees back on this thread when dropped.
#[cfg(test)]
pub struct GuaranteesReset;

#[cfg(test)]
impl Drop for GuaranteesReset {
    fn drop(&mut self) {
        GUARANTEED_OVERRIDE.with(|o| *o.borrow_mut() = None);
    }
}

/// Use `words` as the deployment's edition's guarantees on this thread until
/// the answer is dropped (across a current-thread test runtime's awaits too).
#[cfg(test)]
pub fn guarantees_for_test(words: &[&str]) -> GuaranteesReset {
    let words = words.iter().map(|w| (*w).to_owned()).collect();
    GUARANTEED_OVERRIDE.with(|o| *o.borrow_mut() = Some(words));
    GuaranteesReset
}

/// What this deployment's edition guarantees, from its file.
pub fn guarantees() -> Vec<String> {
    #[cfg(test)]
    if let Some(words) = GUARANTEED_OVERRIDE.with(|o| o.borrow().clone()) {
        return words;
    }
    edition_manifest(&super::edition())
        .map(|m| m.guarantees.clone())
        .unwrap_or_default()
}

/// Whether this deployment's edition guarantees `word`: what
/// `studio_kit_ports::composition::guaranteed` answers.
pub fn guaranteed(word: &str) -> bool {
    guarantees().iter().any(|w| w == word)
}

/// What this deployment's edition says of kit `slug`, when it requires it.
pub fn required_kit(slug: &str) -> Option<RequiredKit> {
    #[cfg(test)]
    if let Some(kits) = REQUIRED_OVERRIDE.with(|o| o.borrow().clone()) {
        return kits.into_iter().find(|k| k.slug == slug);
    }
    required_kits_of(&super::edition())
        .ok()?
        .into_iter()
        .find(|k| k.slug == slug)
}

/// The edition that requires kit `slug` in this deployment, if one does: what
/// the catalogue and the installed list carry as `required_by_edition`.
pub fn required_by_edition(slug: &str) -> Option<String> {
    required_kit(slug).map(|_| super::edition())
}

/// The level this deployment's edition lists kit `slug` on, if it lists it.
pub fn kit_level(slug: &str) -> Option<KitLevel> {
    if required_kit(slug).is_some() {
        return Some(KitLevel::Required);
    }
    edition_manifest(&super::edition())
        .ok()?
        .level_of(slug)
        .filter(|l| *l != KitLevel::Required)
}

/// Whether built-in kit `slug` is a base kit of no organization until
/// somebody installs it (ADR-0068 §7): the deployment's edition lists it as
/// `optional`. A kit outside the deployment's edition (it does not run) keeps
/// what the editions that list it say: opt-in unless one lists it as
/// `default`, so its installation records read as they did while it was its
/// `kit.json`'s `opt_in`. Another edition's `required` does not carry: it is
/// that edition's guarantee (Glasshouse requires vendor-code for its model
/// guard, #1223), and a kit that does not run here is no base kit here, nor
/// does it hold the kits it needs installed.
pub fn is_opt_in(slug: &str) -> bool {
    match kit_level(slug) {
        Some(level) => level == KitLevel::Optional,
        None => !edition_manifests()
            .unwrap_or_default()
            .iter()
            .any(|m| m.level_of(slug) == Some(KitLevel::Default)),
    }
}

/// The built-in kits whose `kit.json` still says `editions` or `opt_in`,
/// each with the fields it says: a kit crate linked at a tag built before the
/// edition file owned the kit set. Neither is heeded for a built-in kit; the
/// start warns about each.
pub fn legacy_kit_fields() -> Vec<(String, Vec<&'static str>)> {
    crate::kit_registry::builtin_manifests_ref()
        .iter()
        .filter_map(|m| {
            let mut fields = Vec::new();
            if !m.editions.is_empty() {
                fields.push("editions");
            }
            if m.opt_in {
                fields.push("opt_in");
            }
            (!fields.is_empty()).then(|| (m.slug.clone(), fields))
        })
        .collect()
}

#[cfg(test)]
#[path = "composition_editions_tests.rs"]
mod tests;
