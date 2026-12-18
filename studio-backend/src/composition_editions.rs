//! An edition's manifest: the kits it cannot run without (#1222,
//! `docs/design/studio-kits.md` §3.25).
//!
//! Each edition of [`super::EDITIONS`] has `studio-backend/editions/<edition>.json`,
//! compiled in:
//!
//! ```json
//! { "edition": "glasshouse",
//!   "required_kits": [ { "slug": "…", "version": "^0.1", "reason": "…" } ] }
//! ```
//!
//! A required kit is a built-in kit of that edition and a base kit by default
//! (not `opt_in`). While the deployment runs the edition, the installer
//! refuses removing it (`KIT_REQUIRED_BY_EDITION`), the catalogue and the
//! installed list say so (`required_by_edition`), and the composition refuses
//! to start when it does not run ([`super::from_vendor`]). The slugs are data:
//! the core names no kit.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use serde::Deserialize;

use super::{EDITION_GLASSHOUSE, EDITION_STUDIO, EDITIONS};

/// Every edition's manifest as written, by edition.
const EDITION_MANIFESTS: [(&str, &str); 2] = [
    (EDITION_STUDIO, include_str!("../editions/studio.json")),
    (
        EDITION_GLASSHOUSE,
        include_str!("../editions/glasshouse.json"),
    ),
];

/// `editions/<edition>.json`, as written.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditionManifest {
    pub edition: String,
    #[serde(default)]
    pub required_kits: Vec<RequiredKit>,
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

/// What a check needs of a built-in kit: its editions, whether it is opt-in,
/// its version. `None` for a slug no built-in kit has.
pub(crate) struct KitFacts {
    pub editions: Vec<String>,
    pub opt_in: bool,
    pub version: Option<String>,
}

fn builtin_facts(slug: &str) -> Option<KitFacts> {
    crate::kit_registry::builtin_manifest(slug).map(|m| KitFacts {
        editions: m.editions(),
        opt_in: m.opt_in,
        version: m.version.clone(),
    })
}

/// Read `body`, the manifest of `edition`, and check it against the built-in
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
    let mut seen = BTreeSet::new();
    for r in &m.required_kits {
        let slug = r.slug.as_str();
        if !seen.insert(slug) {
            return Err(format!("{file}: `{slug}` is required twice"));
        }
        let Some(facts) = kit(slug) else {
            return Err(format!(
                "{file}: `{slug}` is no built-in kit; an edition requires built-in kits only"
            ));
        };
        if !facts.editions.iter().any(|e| e == edition) {
            return Err(format!(
                "{file}: `{slug}` does not run in {edition} (its kit.json `editions` are {:?})",
                facts.editions
            ));
        }
        if facts.opt_in {
            return Err(format!(
                "{file}: `{slug}` is opt-in; a required kit is a base kit by default"
            ));
        }
        if let Some(range) = r.version.as_deref() {
            let req = semver::VersionReq::parse(range.trim()).map_err(|e| {
                format!("{file}: `{slug}` `version` `{range}` is not a semver range: {e}")
            })?;
            let admitted = facts
                .version
                .as_deref()
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| req.matches(&v));
            if !admitted {
                return Err(format!(
                    "{file}: `{slug}` is at {}, outside the required `{range}`",
                    facts.version.as_deref().unwrap_or("no version")
                ));
            }
        }
    }
    Ok(m)
}

/// Every edition's manifest, read and checked once.
pub fn edition_manifests() -> Result<&'static [EditionManifest], String> {
    static READ: OnceLock<Result<Vec<EditionManifest>, String>> = OnceLock::new();
    READ.get_or_init(|| {
        EDITIONS
            .iter()
            .map(|edition| {
                let body = EDITION_MANIFESTS
                    .iter()
                    .find(|(e, _)| e == edition)
                    .map(|(_, b)| *b)
                    .ok_or_else(|| {
                        format!("the edition {edition} has no editions/{edition}.json")
                    })?;
                read_edition_manifest(edition, body, &builtin_facts)
            })
            .collect()
    })
    .as_deref()
    .map_err(Clone::clone)
}

/// The kits `edition` requires, from its manifest.
pub fn required_kits_of(edition: &str) -> Result<Vec<RequiredKit>, String> {
    Ok(edition_manifests()?
        .iter()
        .find(|m| m.edition == edition)
        .map(|m| m.required_kits.clone())
        .unwrap_or_default())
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

#[cfg(test)]
#[path = "composition_editions_tests.rs"]
mod tests;
