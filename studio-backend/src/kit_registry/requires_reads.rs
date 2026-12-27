//! A kit declares the kits it reads (ADR-0071 §5, ADR-0079 §5): when a kit's
//! screens read another kit's gear, or the kit claims part of another kit's
//! gear, that other kit is in its `requires`, directly or through a kit it
//! requires. Once a switched-off kit's gear does not start (ADR-0079 §5), an
//! undeclared read is a screen that breaks with nobody told.
//!
//! This is the check's logic. The core's tests run it on fake kits
//! (`requires_reads_tests.rs`); the assembly's run it on the kits it links,
//! with the reviewed exceptions of this repository's kits
//! (`studio-backend/assembly/src/core_over_kits/requires_allowlist.txt`),
//! since the core links no kit and names none.
//!
//! **Who owns a gear.** Several kits claim one gear, so a claim does not say
//! whose gear it is. The owner is the kit the gear starts and stops with
//! (ADR-0079 §7), as this build registers it, so the check names no kit
//! ([`owner`]):
//!
//! - a domain of the core's ([`crate::api_contract::DOMAINS`]) is nobody's:
//!   any kit may read it;
//! - a kit gear ([`KitGear`]) is its kit's; a gear two kits bring is its
//!   namesake's (`studio-<slug>`), whose function it serves, and one that is
//!   none's namesake fails the check: place it;
//! - a kit gear's API domain that is not the gear's name ([`ApiDomain`]) is
//!   the gear's whose name it begins (`studio-x` of `studio-x-proxy`);
//! - a gear only a `kit.json` places (its kit claims its namesake gear) is
//!   that kit's;
//! - any other is no gear of this build: its kit is not linked here.
//!
//! **What counts.** Every `permissions.reads` route (`METHOD /studio-<gear>/…`;
//! a route outside a gear, such as a document at the root, is the shell's)
//! and every `gears[]` claim. A claim stands for the gear's types, tools or
//! routes, so the gear has to run.
//!
//! **The ratchet.** A pair `kit -> other-kit` not covered by `requires` fails
//! unless the allowlist lists it ([`unlisted`]); a listed pair that is
//! covered or gone fails too ([`stale`]), so the list only shrinks. A listed
//! pair this build cannot judge (its kit is not built in, or the other kit
//! places no gear here) is passed over.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use studio_kit_ports::composition::{ApiDomain, KitGear};

use super::claims::builtin_manifests;
use super::manifest::KitManifest;

/// `(kit, other kit)` as an allowlist lists them, each with its reason:
/// `kit -> other-kit  # reason` a line, `#` comments and blank lines skipped.
/// A line that is not a pair, gives no reason or repeats one panics.
pub fn allowlist(text: &str) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (pair, reason) = line.split_once('#').unwrap_or((line, ""));
        let (kit, other) = pair
            .split_once("->")
            .unwrap_or_else(|| panic!("requires allowlist: `{line}` is not `kit -> kit`"));
        assert!(
            !reason.trim().is_empty(),
            "requires allowlist: `{line}` gives no reason"
        );
        let key = (kit.trim().to_owned(), other.trim().to_owned());
        assert!(
            out.insert(key, reason.trim().to_owned()).is_none(),
            "requires allowlist: `{line}` is listed twice"
        );
    }
    out
}

/// The gear a read route belongs to: `studio-x` of `GET /studio-x/v1/…`.
pub(crate) fn gear_of_route(route: &str) -> Option<&str> {
    let path = route.split_whitespace().nth(1)?;
    let gear = path.strip_prefix('/')?.split('/').next()?;
    gear.starts_with("studio-").then_some(gear)
}

/// Whose a gear a kit reads or claims is.
#[derive(Debug, PartialEq, Eq)]
pub enum Owner {
    /// The core's: any kit may read it.
    Core,
    /// A kit's, by slug.
    Kit(&'static str),
    /// No gear of this build: its kit is not linked.
    Absent,
}

/// The kit that brings gear `gear` ([`KitGear`]): the one kit, or of
/// several the namesake (`studio-<slug>`).
fn kit_gear_owner(gear: &str) -> Option<&'static str> {
    let kits = crate::composition::kits_of(gear);
    match kits.as_slice() {
        [] => None,
        [kit] => Some(*kit),
        several => Some(
            several
                .iter()
                .copied()
                .find(|k| gear.strip_prefix("studio-") == Some(*k))
                .unwrap_or_else(|| {
                    panic!(
                        "`{gear}` is brought by {several:?} and is none's namesake: place it \
                         (ADR-0079 §7)"
                    )
                }),
        ),
    }
}

/// Whose gear `gear` is, as this build registers it (the module's list).
pub fn owner(gear: &str) -> Owner {
    if crate::api_contract::DOMAINS.contains(&gear) {
        return Owner::Core;
    }
    if let Some(kit) = kit_gear_owner(gear) {
        return Owner::Kit(kit);
    }
    if inventory::iter::<ApiDomain>
        .into_iter()
        .any(|d| d.0 == gear)
    {
        let prefix = format!("{gear}-");
        let named: BTreeSet<&'static str> = inventory::iter::<KitGear>
            .into_iter()
            .map(|g| g.gear)
            .filter(|g| g.starts_with(&prefix))
            .collect();
        let named: Vec<&'static str> = named.into_iter().collect();
        let [gear_named] = named.as_slice() else {
            panic!("the API domain `{gear}` begins the names of the kit gears {named:?}: place it");
        };
        return Owner::Kit(kit_gear_owner(gear_named).expect("a kit gear's kit"));
    }
    if let Some((_, kit)) = super::namesake_gears().find(|(g, _)| *g == gear) {
        return Owner::Kit(kit);
    }
    Owner::Absent
}

/// The kits that own a gear this build places: the kits [`owner`] can
/// answer.
fn placing_kits() -> BTreeSet<&'static str> {
    let mut kits: BTreeSet<&'static str> = inventory::iter::<KitGear>
        .into_iter()
        .filter_map(|g| kit_gear_owner(g.gear))
        .collect();
    kits.extend(super::namesake_gears().map(|(_, kit)| kit));
    kits
}

/// `kit` and every kit it requires, transitively.
pub(crate) fn closure(by_slug: &BTreeMap<String, KitManifest>, kit: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::from([kit.to_owned()]);
    let mut stack = vec![kit.to_owned()];
    while let Some(k) = stack.pop() {
        for r in by_slug
            .get(&k)
            .map(|m| m.requires.clone())
            .unwrap_or_default()
        {
            if seen.insert(r.clone()) {
                stack.push(r);
            }
        }
    }
    seen
}

/// The built-in kits' manifests by slug.
pub(crate) fn by_slug() -> BTreeMap<String, KitManifest> {
    builtin_manifests()
        .into_iter()
        .map(|m| (m.slug.clone(), m))
        .collect()
}

/// Every `(kit, other kit)` whose gear the kit reads or claims while its
/// `requires` does not reach the other kit, with what showed it.
pub fn undeclared() -> BTreeMap<(String, String), Vec<String>> {
    let kits = by_slug();
    let mut out: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (slug, m) in &kits {
        let reach = closure(&kits, slug);
        let reads = m
            .permissions
            .reads
            .iter()
            .filter_map(|r| gear_of_route(r).map(|g| (g.to_owned(), format!("reads `{r}`"))));
        let claims = m
            .gears
            .iter()
            .map(|c| (c.gear.to_ascii_lowercase(), format!("claims `{}`", c.gear)));
        for (gear, why) in reads.chain(claims) {
            if let Owner::Kit(other) = owner(&gear)
                && !reach.contains(other)
            {
                out.entry((slug.clone(), other.to_owned()))
                    .or_default()
                    .push(why);
            }
        }
    }
    out
}

/// Whether this build can judge a listed pair: its kit is built in, and the
/// other kit places a gear here.
fn judged(
    kits: &BTreeMap<String, KitManifest>,
    placing: &BTreeSet<&'static str>,
    (kit, other): &(String, String),
) -> bool {
    kits.contains_key(kit) && placing.contains(other.as_str())
}

/// The undeclared pairs the allowlist `text` does not list, as
/// `kit -> other: what showed it`.
pub fn unlisted(text: &str) -> Vec<String> {
    let allowed = allowlist(text);
    undeclared()
        .into_iter()
        .filter(|(pair, _)| !allowed.contains_key(pair))
        .map(|((kit, other), why)| format!("{kit} -> {other}: {}", why.join(", ")))
        .collect()
}

/// The pairs the allowlist `text` lists that this build judges and finds
/// declared or no longer read, as `kit -> other`.
pub fn stale(text: &str) -> Vec<String> {
    let found = undeclared();
    let (kits, placing) = (by_slug(), placing_kits());
    allowlist(text)
        .into_keys()
        .filter(|pair| judged(&kits, &placing, pair) && !found.contains_key(pair))
        .map(|(kit, other)| format!("{kit} -> {other}"))
        .collect()
}

/// How many pairs of the allowlist `text` this build judges: none means the
/// check saw nothing to hold the list to.
pub fn judged_count(text: &str) -> usize {
    let (kits, placing) = (by_slug(), placing_kits());
    allowlist(text)
        .keys()
        .filter(|pair| judged(&kits, &placing, pair))
        .count()
}

/// Every `kit requires other` whose `other` requires `kit` back, directly
/// or through the kits it requires, as `kit -> other`.
pub fn cycles() -> Vec<String> {
    let kits = by_slug();
    kits.iter()
        .flat_map(|(slug, m)| {
            m.requires
                .iter()
                .filter(|r| closure(&kits, r).contains(slug))
                .map(move |r| format!("{slug} -> {r}"))
        })
        .collect()
}

#[cfg(test)]
#[path = "requires_reads_tests.rs"]
mod tests;
