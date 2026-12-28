//! The requires check's logic on the fake kits of `kit_registry::testing`.
//! The check over the kits Studio links, and their allowlist, are the
//! assembly's (`core_over_kits::kit_registry`): the core links no kit.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use studio_kit_ports::composition::KitGear;

use super::*;
use crate::kit_registry::testing::{
    BOARD, BOARD_GEAR, NOTES, NOTES_GEAR, SHARED, TOOLS, fake_kits,
};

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
    let _kits = fake_kits();
    assert_eq!(cycles(), Vec::<String>::new());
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

/// The ratchet on the fake kits: an unlisted pair is reported, a listed one
/// is not; a listed pair that is declared is stale; a pair naming a kit this
/// build does not place is passed over.
#[test]
fn the_allowlist_holds_the_undeclared_pairs_and_only_them() {
    let _kits = fake_kits();
    let found = format!("{SHARED} -> {NOTES}");
    let new = unlisted("");
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(new[0].starts_with(&format!("{found}: ")), "{new:?}");
    let listed = format!("# header\n\n{found}  # only enriches\n");
    assert!(unlisted(&listed).is_empty());
    assert!(stale(&listed).is_empty());
    assert_eq!(judged_count(&listed), 1);
    let declared = format!("{TOOLS} -> {NOTES}  # declared through requires");
    assert_eq!(stale(&declared), [format!("{TOOLS} -> {NOTES}")]);
    let elsewhere = format!("{SHARED} -> fx-not-linked  # its kit is not linked here");
    assert!(stale(&elsewhere).is_empty());
    assert_eq!(judged_count(&elsewhere), 0);
}

#[test]
#[should_panic(expected = "gives no reason")]
fn an_allowlist_line_without_a_reason_is_refused() {
    allowlist("a -> b");
}

#[test]
#[should_panic(expected = "is listed twice")]
fn an_allowlist_pair_listed_twice_is_refused() {
    allowlist("a -> b  # one\na -> b  # two");
}

#[test]
fn the_scan_sees_reads_and_claims() {
    let _kits = fake_kits();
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
    assert!(!undeclared().is_empty());
}
