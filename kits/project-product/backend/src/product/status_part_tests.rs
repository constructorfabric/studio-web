//! The product kit's words: the step, the signal and the Product stage, the
//! same on the Overview and on Releases.

use super::*;

fn gears(n: u32) -> ProductFacts {
    ProductFacts {
        gears: n,
        resolves: Some(true),
        errors: 0,
        written: false,
    }
}

#[test]
fn the_product_is_configured_then_saved() {
    let unknown = product_stage(None, None, None);
    assert_eq!(unknown.state, StageState::Unknown);

    let empty = product_stage(Some(&gears(0)), None, None);
    assert_eq!(empty.state, StageState::Todo);
    assert_eq!(
        empty.action.as_ref().map(|a| a.kind.as_str()),
        Some("open_product")
    );

    let picked = product_stage(Some(&gears(3)), None, None);
    assert_eq!(picked.state, StageState::Todo);
    assert_eq!(
        picked.cause,
        "3 gears, resolves, not saved to product.gdl yet."
    );
    assert_eq!(
        picked.action.as_ref().map(|a| a.kind.as_str()),
        Some("save_product")
    );

    let saved = product_stage(Some(&gears(3)), Some(4), None);
    assert_eq!(saved.state, StageState::Done);
    assert_eq!(saved.cause, "3 gears, resolves, saved as revision 4.");
    assert!(saved.action.is_none());

    let in_repository = product_stage(Some(&gears(0)), Some(0), None);
    assert_eq!(in_repository.state, StageState::Done);
}

#[test]
fn the_verdict_on_the_saved_revision_beats_an_older_preview() {
    let mut p = gears(2);
    p.resolves = Some(false);
    p.errors = 5;
    // The preview failed; the check kept for revision 7 resolves.
    let ok = CheckFacts {
        ok: true,
        errors: 0,
        revision: Some(7),
    };
    assert_eq!(
        product_stage(Some(&p), Some(7), Some(&ok)).state,
        StageState::Done
    );
    // A check of another revision says nothing of this one: the preview speaks.
    let stale = CheckFacts {
        revision: Some(6),
        ..ok
    };
    let failed = product_stage(Some(&p), Some(7), Some(&stale));
    assert_eq!(failed.state, StageState::Failed);
    assert_eq!(
        failed.cause,
        "2 gears as configured, does not resolve (5 errors)."
    );
    // The kept check of this revision fails: said as the saved revision's.
    let bad = CheckFacts {
        ok: false,
        errors: 49,
        revision: Some(7),
    };
    assert_eq!(
        product_stage(Some(&p), Some(7), Some(&bad)).cause,
        "2 gears; revision 7 as saved does not resolve (49 errors)."
    );
    // Never checked, never previewed: saved, not checked yet.
    let mut fresh = gears(2);
    fresh.resolves = None;
    assert_eq!(
        product_stage(Some(&fresh), Some(1), None).cause,
        "2 gears, not checked yet, saved as revision 1."
    );
}

#[test]
fn a_product_that_does_not_resolve_blocks_and_fails_on_the_strip() {
    let mut f = StatusFacts::default();
    assert_eq!(ProductWords.steps(&f)[0].done, None);
    assert_eq!(ProductWords.unread(&f)[0].name, "product");
    f.part.product = Some(ProductFacts {
        gears: 3,
        resolves: Some(false),
        errors: 2,
        written: false,
    });
    let step = &ProductWords.steps(&f)[0];
    assert_eq!(
        (step.status.as_str(), step.flow, step.tab),
        (
            "3 gears as configured, does not resolve (2 errors).",
            Some("failed"),
            "components"
        )
    );
    let signal = &ProductWords.signals(&f)[0];
    assert_eq!(
        (signal.phrase.as_str(), signal.detail.as_deref()),
        ("product does not resolve", Some("2 errors"))
    );
    assert!(ProductWords.unread(&f).is_empty());
}
