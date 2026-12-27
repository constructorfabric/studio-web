use serde_json::json;

use super::*;

fn ceiling() -> Value {
    json!({
        "enabled": true,
        "locked": false,
        "terminal": true,
        "textFiles": ["txt", "md", "csv"],
        "shellAllow": ["git status*", "npm run *", "cargo test*"],
        "protectedPaths": ["opencode.json"],
    })
}

#[test]
fn a_glob_matches_a_narrower_glob_but_not_a_wider_one() {
    assert!(glob_matches("npm run *", "npm run test*"));
    assert!(glob_matches("npm run *", "npm run lint"));
    assert!(glob_matches("git status*", "git status"));
    assert!(!glob_matches("npm run test*", "npm run *"));
    assert!(!glob_matches("cargo test*", "cargo build"));
    assert!(glob_matches("*", "anything at all"));
}

#[test]
fn without_a_narrowing_the_ceiling_applies() {
    let c = ceiling();
    let got = narrow(Some(&c), None).unwrap();
    assert_eq!(got["shellAllow"], c["shellAllow"]);
    assert_eq!(got["terminal"], true);
    assert_eq!(got["locked"], false);
}

#[test]
fn an_organization_only_narrows() {
    let c = ceiling();
    let n = json!({
        "shellAllow": ["npm run test*", "go test*", "git status*"],
        "textFiles": ["md", "rs"],
        "terminal": false,
        "locked": true,
        "enabled": false,
        "protectedPaths": ["Makefile"],
    });
    let got = narrow(Some(&c), Some(&n)).unwrap();
    // `go test*` is not under the ceiling: it is dropped, never added.
    assert_eq!(got["shellAllow"], json!(["npm run test*", "git status*"]));
    // `rs` is not a kind the ceiling shows.
    assert_eq!(got["textFiles"], json!(["md"]));
    assert_eq!(got["terminal"], false);
    assert_eq!(got["locked"], true);
    // The ceiling's `enabled` is not switched off by the organization.
    assert_eq!(got["enabled"], true);
    assert_eq!(got["protectedPaths"], json!(["opencode.json", "Makefile"]));
}

#[test]
fn an_organization_cannot_open_the_terminal_the_ceiling_closes() {
    let mut c = ceiling();
    c["terminal"] = json!(false);
    let got = narrow(Some(&c), Some(&json!({ "terminal": true }))).unwrap();
    assert_eq!(got["terminal"], false);
}

#[test]
fn with_no_ceiling_an_organization_may_switch_a_boundary_on() {
    assert_eq!(narrow(None, None), None);
    assert_eq!(narrow(None, Some(&json!({ "enabled": false }))), None);
    let got = narrow(
        None,
        Some(&json!({ "enabled": true, "shellAllow": ["go test*"] })),
    )
    .unwrap();
    assert_eq!(got["shellAllow"], json!(["go test*"]));
    assert_eq!(got["terminal"], false);
    assert_eq!(got["textFiles"], json!([]));
}

#[test]
fn the_strictest_policy_keeps_only_the_protected_paths() {
    let c = ceiling();
    let got = strictest(Some(&c));
    assert_eq!(got["locked"], true);
    assert_eq!(got["shellAllow"], json!([]));
    assert_eq!(got["terminal"], false);
    assert_eq!(got["protectedPaths"], json!(["opencode.json"]));
    assert_eq!(strictest(None)["protectedPaths"], json!([]));
}

#[test]
fn a_narrowing_is_checked_field_by_field() {
    let ok = checked_narrowing(&json!({ "textFiles": [".md", "txt"], "terminal": false })).unwrap();
    assert_eq!(ok, json!({ "textFiles": ["md", "txt"], "terminal": false }));
    assert!(checked_narrowing(&json!([])).is_err());
    assert!(
        checked_narrowing(&json!({ "shell": [] }))
            .unwrap_err()
            .contains("shell")
    );
    assert!(checked_narrowing(&json!({ "terminal": "no" })).is_err());
    assert!(checked_narrowing(&json!({ "shellAllow": [""] })).is_err());
    assert!(checked_narrowing(&json!({ "textFiles": ["../x"] })).is_err());
    let many: Vec<String> = (0..=MAX_ENTRIES).map(|i| format!("c{i}")).collect();
    assert!(checked_narrowing(&json!({ "shellAllow": many })).is_err());
}

#[test]
fn the_ceilings_command_mode_reaches_every_policy_and_an_organization_cannot_set_it() {
    let mut c = ceiling();
    c["commandMode"] = json!("lock");
    assert_eq!(narrow(Some(&c), None).unwrap()["commandMode"], "lock");
    let narrowed = narrow(
        Some(&c),
        Some(&json!({ "terminal": false, "commandMode": "off" })),
    )
    .unwrap();
    assert_eq!(
        narrowed["commandMode"], "lock",
        "the organization's own value is ignored"
    );
    assert_eq!(strictest(Some(&c))["commandMode"], "lock");
    assert!(checked_narrowing(&json!({ "commandMode": "off" })).is_err());
    // A value the guard does not know, or none, is left out: the guard then uses its default.
    c["commandMode"] = json!("strict");
    assert!(narrow(Some(&c), None).unwrap().get("commandMode").is_none());
    assert!(
        narrow(Some(&ceiling()), None)
            .unwrap()
            .get("commandMode")
            .is_none()
    );
}
