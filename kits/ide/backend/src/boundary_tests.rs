use serde_json::json;

use super::*;

#[test]
fn the_fields_read_and_write_the_policy_the_ide_reads() {
    let fields = BoundaryPolicyFields {
        shell_allow: Some(vec!["npm test*".into()]),
        terminal: Some(false),
        ..Default::default()
    };
    let policy = fields.to_policy();
    // Only what the narrowing says; a field left out keeps the installation's.
    assert_eq!(
        policy,
        json!({ "shellAllow": ["npm test*"], "terminal": false })
    );
    let back = BoundaryPolicyFields::of_policy(&policy);
    assert_eq!(back.shell_allow, fields.shell_allow);
    assert_eq!(back.terminal, Some(false));
    assert_eq!(back.text_files, None);
}

#[test]
fn the_answer_shows_the_ceiling_the_narrowing_and_what_sessions_get() {
    let org = Uuid::new_v4();
    let ceiling = json!({ "shellAllow": ["npm run *"], "terminal": true, "textFiles": ["md"] });
    let narrowing = json!({ "shellAllow": ["npm run test*", "go test*"], "terminal": false });
    let got = dto(org, Some(ceiling), Some(narrowing));
    assert_eq!(got.organization_id, org);
    let effective = got.effective.unwrap();
    assert_eq!(
        effective.shell_allow,
        Some(vec!["npm run test*".to_owned()])
    );
    assert_eq!(effective.terminal, Some(false));
    assert_eq!(got.narrowing.unwrap().shell_allow.unwrap().len(), 2);
    // No installation boundary and no narrowing: no boundary.
    assert!(dto(org, None, None).effective.is_none());
}

#[test]
fn a_narrowing_naming_an_unknown_field_is_refused_before_it_is_kept() {
    let fields = BoundaryPolicyFields {
        text_files: Some(vec!["../etc".into()]),
        ..Default::default()
    };
    assert!(checked_narrowing(&fields.to_policy()).is_err());
}

#[test]
fn the_allow_lists_travel_as_the_ide_and_delivery_read_them() {
    let fields = BoundaryPolicyFields {
        tools: Some(vec!["read".into()]),
        deploy_targets: Some(vec!["dev".into()]),
        ..Default::default()
    };
    let policy = fields.to_policy();
    assert_eq!(
        policy,
        json!({ "tools": ["read"], "deployTargets": ["dev"] })
    );
    let back = BoundaryPolicyFields::of_policy(&policy);
    assert_eq!(back.tools, fields.tools);
    assert_eq!(back.deploy_targets, fields.deploy_targets);
}
