//! Which installed kits bring their model into an organization's: those this
//! deployment runs (ADR-0079 §5).

use std::collections::BTreeSet;

use super::running_here;
use crate::composition::{Composition, with};
use crate::kit_registry::installed::{InstalledKit, KIND_BASE};
use crate::kit_registry::testing::{BOARD, NOTES, fake_kits};

fn installed(slug: &str) -> InstalledKit {
    InstalledKit {
        kit_slug: slug.into(),
        version: "1".into(),
        shelf: "builtin".into(),
        kind: KIND_BASE,
        installed_by: None,
        installed_at: None,
        by_default: true,
        retired: false,
    }
}

fn slugs(kits: Vec<InstalledKit>) -> Vec<String> {
    kits.into_iter().map(|k| k.kit_slug).collect()
}

/// A switched-off kit stays installed but brings no model, and so no tab;
/// a kit this build does not link (an organization's own) is not the
/// switch's to govern.
#[test]
fn a_switched_off_kit_brings_no_model() {
    let _kits = fake_kits();
    let kits = || {
        vec![
            installed(BOARD),
            installed(NOTES),
            installed("someone-elses-kit"),
        ]
    };
    let only_notes = Composition::Only(BTreeSet::from([NOTES.to_owned()]));
    assert_eq!(
        with(only_notes, || slugs(running_here(kits()))),
        [NOTES, "someone-elses-kit"]
    );
    assert_eq!(
        with(Composition::Only(BTreeSet::new()), || slugs(running_here(
            kits()
        ))),
        ["someone-elses-kit"]
    );
    assert_eq!(
        with(Composition::All, || slugs(running_here(kits()))),
        [BOARD, NOTES, "someone-elses-kit"]
    );
}
