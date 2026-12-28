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

#[test]
fn the_allow_lists_are_absent_where_they_limit_nothing() {
    let got = narrow(Some(&ceiling()), None).unwrap();
    assert!(got.get(TOOLS).is_none());
    assert!(got.get(DEPLOY_TARGETS).is_none());
    assert!(allowed(None, "anything"));
}

#[test]
fn an_organization_only_narrows_the_tools_and_the_deploy_targets() {
    let mut c = ceiling();
    c[TOOLS] = json!(["read", "grep", "edit", "bash"]);
    c[DEPLOY_TARGETS] = json!(["dev", "preview-*"]);
    let n = json!({ "tools": ["read", "webfetch"], "deployTargets": ["preview-a*", "prod"] });
    let got = narrow(Some(&c), Some(&n)).unwrap();
    // `webfetch` and `prod` are not under the ceiling: dropped, never added.
    assert_eq!(got[TOOLS], json!(["read"]));
    assert_eq!(got[DEPLOY_TARGETS], json!(["preview-a*"]));
    let targets: Vec<String> = serde_json::from_value(got[DEPLOY_TARGETS].clone()).unwrap();
    assert!(DeployTargets::Only(targets.clone()).allows("preview-alpha"));
    assert!(!DeployTargets::Only(targets).allows("dev"));
    assert!(DeployTargets::Any.allows("prod"));
    assert!(!DeployTargets::Only(vec![]).allows("dev"));
}

#[test]
fn where_the_ceiling_limits_nothing_an_organization_sets_its_own_list() {
    let n = json!({ "deployTargets": ["staging"] });
    assert_eq!(
        allow_list(Some(&ceiling()), Some(&n), DEPLOY_TARGETS),
        Some(vec!["staging".to_owned()])
    );
    // Even with no boundary for its sessions.
    assert_eq!(
        allow_list(None, Some(&n), DEPLOY_TARGETS),
        Some(vec!["staging".to_owned()])
    );
    assert_eq!(narrow(None, Some(&n)), None);
}

#[test]
fn the_strictest_policy_allows_no_tool_and_no_deploy_target() {
    let got = strictest(Some(&ceiling()));
    assert_eq!(got[TOOLS], json!([]));
    assert_eq!(got[DEPLOY_TARGETS], json!([]));
}

#[test]
fn a_narrowing_takes_the_allow_lists() {
    let ok = checked_narrowing(&json!({ "tools": ["read"], "deployTargets": ["dev"] })).unwrap();
    assert_eq!(ok, json!({ "tools": ["read"], "deployTargets": ["dev"] }));
    assert!(checked_narrowing(&json!({ "tools": "read" })).is_err());
}

#[test]
fn studio_mcp_tools_are_allowed_by_name_or_by_reading_only() {
    let list: Vec<String> = ["read", "mcp:@read", "mcp:deploy_request"]
        .map(str::to_owned)
        .to_vec();
    assert!(mcp_tool_allowed(&list, "deployments", true));
    assert!(!mcp_tool_allowed(&list, "deploy_cancel", false));
    assert!(mcp_tool_allowed(&list, "deploy_request", false));
    // The agent's own tool names never give a Studio tool.
    assert!(!mcp_tool_allowed(&["read".to_owned()], "read", true));
    let scoped = vec!["mcp:@read:spec_graph_*".to_owned()];
    assert!(mcp_tool_allowed(&scoped, "spec_graph_node", true));
    assert!(!mcp_tool_allowed(&scoped, "spec_graph_run_start", false));
    assert!(!mcp_tool_allowed(&scoped, "deployments", true));
}

#[test]
fn under_a_read_only_ceiling_a_narrowed_mcp_entry_keeps_its_reads() {
    let mut c = ceiling();
    c[TOOLS] = json!(["read", "mcp:@read"]);
    let n = json!({ "tools": ["read", "mcp:spec_graph_*", "mcp:@read"] });
    assert_eq!(
        allow_list(Some(&c), Some(&n), TOOLS),
        Some(vec![
            "read".to_owned(),
            "mcp:@read:spec_graph_*".to_owned(),
            "mcp:@read".to_owned()
        ])
    );
}
