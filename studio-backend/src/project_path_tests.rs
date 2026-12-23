//! The one path's own reading of the kept records. The path as the kits
//! linked into the binary declare and decide its stages is the assembly's to
//! test (`assembly/src/core_over_kits/project_path.rs`): the core's tests
//! link no kit. How each kit decides its own stages is tested in its crate.

use serde_json::json;

use super::*;

#[test]
fn the_kept_check_is_the_newest_of_any_profile() {
    let record = json!({"checks": {
        "dev": {"ok": false, "errors": 2, "revision": 3, "checked_at": "2026-11-20T10:00:00Z"},
        "prod": {"ok": true, "errors": 0, "revision": 4, "checked_at": "2026-11-21T10:00:00Z"},
        "old": {"note": "no verdict"}
    }});
    assert_eq!(
        check_facts(&record),
        Some(CheckFacts {
            ok: true,
            errors: 0,
            revision: Some(4)
        })
    );
    assert_eq!(check_facts(&json!({})), None);
}
