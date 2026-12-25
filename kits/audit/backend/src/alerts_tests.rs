//! The rules' own logic, without a database.

use serde_json::json;
use time::macros::datetime;

use super::*;

fn seen(action: &str, outcome: &str, channel: Option<&str>) -> Seen {
    Seen {
        seq: 1,
        id: "e1".into(),
        at: datetime!(2026-12-24 10:00 UTC),
        gear: "studio-theia".into(),
        action: action.into(),
        outcome: outcome.into(),
        person: Some("p1".into()),
        channel: channel.map(str::to_owned),
        session: Some("s1".into()),
        client_label: Some("cli".into()),
    }
}

fn rule(id: &str) -> Rule {
    default_rules().into_iter().find(|r| r.id == id).unwrap()
}

#[test]
fn a_glob_matches_with_its_wildcards() {
    assert!(glob("file.read", "file.read"));
    assert!(!glob("file.read", "file.reads"));
    assert!(glob("*.downloaded", "artifact.downloaded"));
    assert!(!glob("*.downloaded", "artifact.downloaded_twice"));
    assert!(glob("transfer.*", "transfer.requested"));
    assert!(glob("*share*", "project_share.revoked"));
    assert!(glob("*", ""));
    assert!(!glob("a*b", "ac"));
}

#[test]
fn a_pattern_becomes_an_escaped_like() {
    assert_eq!(like("*.file_read"), "%.file\\_read");
    assert_eq!(like("100%"), "100\\%");
}

#[test]
fn the_default_rules_are_valid() {
    assert_eq!(invalid(&default_rules()), None);
    let ids: Vec<String> = default_rules().into_iter().map(|r| r.id).collect();
    assert_eq!(
        ids,
        [
            "bulk_reads",
            "repeated_downloads",
            "repeated_refusals",
            "agent_overreach",
            "off_hours",
            "new_client"
        ]
    );
}

#[test]
fn bad_rules_are_named() {
    let mut rules = default_rules();
    rules[0].threshold = 1;
    assert!(invalid(&rules).unwrap().contains("threshold"));
    let mut rules = default_rules();
    rules[1].id = "bulk_reads".into();
    assert!(invalid(&rules).unwrap().contains("twice"));
    let mut rules = default_rules();
    rules[4].work_start_hour = 22;
    assert!(invalid(&rules).unwrap().contains("working day"));
    let mut rules = default_rules();
    rules[2].id = "Bad Id".into();
    assert!(invalid(&rules).is_some());
}

#[test]
fn a_rule_takes_only_what_its_filter_names() {
    assert!(takes(
        &rule("bulk_reads"),
        &seen("file.read", "done", Some("ide"))
    ));
    assert!(!takes(
        &rule("bulk_reads"),
        &seen("kit.installed", "done", None)
    ));
    assert!(takes(
        &rule("repeated_refusals"),
        &seen("ide_agent.refused", "refused", None)
    ));
    assert!(!takes(
        &rule("repeated_refusals"),
        &seen("ide_agent.asked", "done", None)
    ));
    assert!(takes(
        &rule("agent_overreach"),
        &seen("file.read", "done", Some("agent"))
    ));
    assert!(!takes(
        &rule("agent_overreach"),
        &seen("file.read", "done", Some("ide"))
    ));
    let mut off = rule("bulk_reads");
    off.enabled = false;
    assert!(!takes(&off, &seen("file.read", "done", None)));
}

#[test]
fn the_audit_s_own_events_are_never_counted() {
    let mut own = seen("audit_alert.raised", "done", None);
    own.gear = crate::GEAR.into();
    assert!(!takes(&rule("repeated_refusals"), &own));
    assert!(!takes(&rule("off_hours"), &own));
}

#[test]
fn working_hours_follow_the_offset_and_the_weekend() {
    let r = Rule {
        work_start_hour: 9,
        work_end_hour: 18,
        utc_offset_minutes: 180,
        weekends_off: true,
        ..rule("off_hours")
    };
    // Thursday 2026-12-24: 10:00 UTC is 13:00 at +3.
    assert!(!off_hours(&r, datetime!(2026-12-24 10:00 UTC)));
    // 16:00 UTC is 19:00 at +3.
    assert!(off_hours(&r, datetime!(2026-12-24 16:00 UTC)));
    // 05:30 UTC is 08:30 at +3.
    assert!(off_hours(&r, datetime!(2026-12-24 05:30 UTC)));
    // Saturday.
    assert!(off_hours(&r, datetime!(2026-12-26 10:00 UTC)));
    let weekdays_only = Rule {
        weekends_off: false,
        ..r
    };
    assert!(!off_hours(&weekdays_only, datetime!(2026-12-26 10:00 UTC)));
}

#[test]
fn a_rule_counts_by_person_or_session() {
    let e = seen("file.read", "done", Some("agent"));
    assert_eq!(e.key(&rule("bulk_reads")).as_deref(), Some("p1"));
    assert_eq!(e.key(&rule("agent_overreach")).as_deref(), Some("s1"));
    let anonymous = Seen {
        person: None,
        session: Some(String::new()),
        ..e
    };
    assert_eq!(anonymous.key(&rule("bulk_reads")), None);
    assert_eq!(anonymous.key(&rule("agent_overreach")), None);
}

#[test]
fn an_event_is_read_from_its_record() {
    let e = Seen::from_record(
        9,
        &json!({
            "id": "x", "at": "2026-12-24T10:00:00Z", "gear": "g", "action": "a.done",
            "outcome": "done", "person": "p", "channel": "ui", "session": null,
            "client_label": "studio-portal"
        }),
    )
    .unwrap();
    assert_eq!(e.seq, 9);
    assert_eq!(e.session, None);
    assert_eq!(e.client_label.as_deref(), Some("studio-portal"));
    assert!(Seen::from_record(1, &json!({ "id": "x" })).is_none());
}

#[test]
fn rules_round_trip_with_defaults_for_what_is_left_out() {
    let r: Rule = serde_json::from_value(json!({ "id": "mine", "threshold": 5 })).unwrap();
    assert_eq!(r.kind, RuleKind::Threshold);
    assert_eq!(r.window_secs, 600);
    assert!(r.enabled);
    assert!(serde_json::from_value::<Rule>(json!({ "id": "x", "nope": 1 })).is_err());
}

#[test]
fn the_noisy_default_rules_start_off() {
    for r in default_rules() {
        let off = matches!(r.id.as_str(), "off_hours" | "new_client");
        assert_eq!(r.enabled, !off, "{}", r.id);
    }
}

#[test]
fn an_event_counts_as_many_as_it_stands_for() {
    assert_eq!(weight(&json!({ "detail": { "count": 37 } })), 37);
    assert_eq!(weight(&json!({ "detail": { "count": 0 } })), 1);
    assert_eq!(weight(&json!({ "detail": { "count": 1_000_000 } })), 10_000);
    assert_eq!(weight(&json!({ "detail": { "rule": "internet" } })), 1);
    assert_eq!(weight(&json!({ "detail": null })), 1);
}

#[test]
fn the_file_read_rules_count_the_one_action_writers_emit() {
    for id in ["bulk_reads", "agent_overreach"] {
        assert_eq!(rule(id).actions, ["file.read"], "{id}");
    }
    assert!(takes(
        &rule("repeated_downloads"),
        &seen("artifact_output.downloaded", "done", Some("ui"))
    ));
}
