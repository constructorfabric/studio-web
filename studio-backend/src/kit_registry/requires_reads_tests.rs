//! A kit declares the kits it reads (ADR-0071 §5, ADR-0079 §5): when a kit's
//! screens read another kit's gear, or the kit claims part of another kit's
//! gear, that other kit is in its `requires`, directly or through a kit it
//! requires. Once a switched-off kit's gear does not start (ADR-0079 §5), an
//! undeclared read is a screen that breaks with nobody told.
//!
//! **Who owns a gear.** Several kits claim one gear, so a claim does not say
//! whose gear it is. The owner is the kit the gear starts and stops with
//! (ADR-0079 §7), as this build registers it, so the test names no kit
//! ([`owner`]):
//!
//! - a domain of the core's ([`crate::api_contract::DOMAINS`]) is nobody's:
//!   any kit may read it;
//! - a kit gear ([`KitGear`]) is its kit's; a gear two kits bring is its
//!   namesake's (`studio-<slug>`), whose function it serves, and one that is
//!   none's namesake fails the test: place it;
//! - a kit gear's API domain that is not the gear's name ([`ApiDomain`]) is
//!   the gear's whose name it begins (`studio-x` of `studio-x-proxy`);
//! - a gear only a `kit.json` places (its kit claims its namesake gear) is
//!   that kit's;
//! - any other is no gear of this build: its kit is not linked here, and
//!   what reads it is checked where it is.
//!
//! **What counts.** Every `permissions.reads` route (`METHOD /studio-<gear>/…`;
//! a route outside a gear, such as a document at the root, is the shell's)
//! and every `gears[]` claim. A claim stands for the gear's types, tools or
//! routes, so the gear has to run.
//!
//! **The ratchet.** A pair `kit -> other-kit` not covered by `requires` fails
//! unless `requires_allowlist.txt` lists it; a listed pair that is covered or
//! gone fails too, so the list only shrinks. A pair stays listed where a
//! `requires` would be wrong today: it would close a cycle, forbid removing a
//! kit an organization may remove (ADR-0074), or name a kit the read only
//! enriches; those reads move to the model's `/query` (ADR-0079). The list
//! is this check's own data, the reviewed exceptions over the kits of this
//! repository; a listed pair this build cannot judge (its kit is not built
//! in, or the other kit places no gear here) is passed over.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use studio_kit_ports::composition::{ApiDomain, KitGear};

use crate::kit_registry::claims::builtin_manifests;
use crate::kit_registry::manifest::KitManifest;
use crate::kit_registry::testing::{
    BOARD, BOARD_GEAR, NOTES, NOTES_GEAR, SHARED, TOOLS, fake_kits,
};

const ALLOWLIST: &str = include_str!("requires_allowlist.txt");

/// `(kit, other kit)` as listed, each with its reason.
fn allowlist() -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    for line in ALLOWLIST.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (pair, reason) = line.split_once('#').unwrap_or((line, ""));
        let (kit, other) = pair
            .split_once("->")
            .unwrap_or_else(|| panic!("requires_allowlist.txt: `{line}` is not `kit -> kit`"));
        assert!(
            !reason.trim().is_empty(),
            "requires_allowlist.txt: `{line}` gives no reason"
        );
        let key = (kit.trim().to_owned(), other.trim().to_owned());
        assert!(
            out.insert(key, reason.trim().to_owned()).is_none(),
            "requires_allowlist.txt: `{line}` is listed twice"
        );
    }
    out
}

/// The gear a read route belongs to: `studio-x` of `GET /studio-x/v1/…`.
fn gear_of_route(route: &str) -> Option<&str> {
    let path = route.split_whitespace().nth(1)?;
    let gear = path.strip_prefix('/')?.split('/').next()?;
    gear.starts_with("studio-").then_some(gear)
}

/// Whose a gear a kit reads or claims is.
#[derive(Debug, PartialEq, Eq)]
enum Owner {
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
fn owner(gear: &str) -> Owner {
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
    if let Some((_, kit)) = crate::kit_registry::namesake_gears().find(|(g, _)| *g == gear) {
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
    kits.extend(crate::kit_registry::namesake_gears().map(|(_, kit)| kit));
    kits
}

/// `kit` and every kit it requires, transitively.
fn closure(by_slug: &BTreeMap<String, KitManifest>, kit: &str) -> BTreeSet<String> {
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

fn by_slug() -> BTreeMap<String, KitManifest> {
    builtin_manifests()
        .into_iter()
        .map(|m| (m.slug.clone(), m))
        .collect()
}

/// Every `(kit, other kit)` whose gear the kit reads or claims while its
/// `requires` does not reach the other kit, with what showed it.
fn undeclared() -> BTreeMap<(String, String), Vec<String>> {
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

/// Each kit gear is a built-in kit's, and none is a domain of the core's:
/// here the fake kits' gears, as their crates would register them; the kits
/// this binary links are the assembly's to check (`core_over_kits`).
#[test]
fn every_kit_gear_is_a_built_in_kit_s_and_none_is_the_core_s() {
    let _kits = fake_kits();
    let kits = by_slug();
    for g in inventory::iter::<KitGear> {
        assert!(
            kits.contains_key(g.kit),
            "`{}`'s kit `{}` is no built-in kit",
            g.gear,
            g.kit
        );
        assert!(
            !crate::api_contract::DOMAINS.contains(&g.gear),
            "`{}` is both the core's and `{}`'s",
            g.gear,
            g.kit
        );
    }
}

#[test]
fn requires_has_no_cycle() {
    let kits = by_slug();
    for (slug, m) in &kits {
        for r in &m.requires {
            assert!(
                !closure(&kits, r).contains(slug),
                "`{slug}` requires `{r}`, which requires `{slug}` back"
            );
        }
    }
}

#[test]
fn a_kit_requires_every_kit_whose_gear_it_reads_or_claims() {
    let allowed = allowlist();
    let new: Vec<String> = undeclared()
        .into_iter()
        .filter(|(pair, _)| !allowed.contains_key(pair))
        .map(|((kit, other), why)| format!("{kit} -> {other}: {}", why.join(", ")))
        .collect();
    assert!(
        new.is_empty(),
        "kits read or claim another kit's gear without requiring that kit: {new:#?}. \
         Add the kit to `requires` (ADR-0071 §5), or read it through the model's `/query`."
    );
}

#[test]
fn the_requires_allowlist_only_lists_pairs_still_undeclared() {
    let found = undeclared();
    let (kits, placing) = (by_slug(), placing_kits());
    let gone: Vec<String> = allowlist()
        .into_keys()
        .filter(|pair| judged(&kits, &placing, pair) && !found.contains_key(pair))
        .map(|(kit, other)| format!("{kit} -> {other}"))
        .collect();
    assert!(
        gone.is_empty(),
        "requires_allowlist.txt lists pairs that are declared or no longer read: {gone:?}. \
         Remove those lines."
    );
}

/// The check on the fake kits: a kit that claims a tool of a gear another
/// kit brings, without requiring it, is found; a kit that reads another's
/// gear and requires it is not; a gear two kits bring is its namesake's.
#[test]
fn a_kit_that_claims_another_kit_s_gear_without_requiring_it_is_found() {
    let _kits = fake_kits();
    assert_eq!(owner(NOTES_GEAR), Owner::Kit(NOTES));
    assert_eq!(owner(BOARD_GEAR), Owner::Kit(BOARD));
    assert_eq!(owner("studio-kits"), Owner::Core);
    assert_eq!(owner("studio-fx-nowhere"), Owner::Absent);
    // `requires` reaches through a kit it requires.
    assert!(closure(&by_slug(), TOOLS).contains(NOTES));
    let pairs: Vec<(String, String)> = undeclared().into_keys().collect();
    assert_eq!(pairs, [(SHARED.to_owned(), NOTES.to_owned())]);
}

#[test]
fn the_scan_sees_reads_and_claims() {
    // Guard against an empty scan passing every check above.
    assert_eq!(
        gear_of_route("GET /studio-fx-notes/v1/notes"),
        Some("studio-fx-notes")
    );
    assert_eq!(gear_of_route("GET /fx-docs.json"), None);
    let kits = by_slug();
    for (slug, m) in &kits {
        let reach = closure(&kits, slug);
        assert!(m.requires.iter().all(|r| reach.contains(r)), "{slug}");
    }
    // Every kit gear of this build is placed.
    for g in inventory::iter::<KitGear> {
        if g.gear.starts_with("studio-") {
            assert!(matches!(owner(g.gear), Owner::Kit(_)), "{}", g.gear);
        }
    }
    let placing = placing_kits();
    assert!(
        !undeclared().is_empty() || !allowlist().keys().any(|pair| judged(&kits, &placing, pair))
    );
}
