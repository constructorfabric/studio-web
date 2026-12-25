//! What delivery writes to the audit is what its actions declare, at the gate
//! they declare, and never a name, a value or a reference (#1308).

use studio_kit_ports::audit::{Gate, declared, misuse};

use super::*;

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(Uuid::from_u128(0x0a))
        .build()
        .unwrap()
}

fn written(action: &str, detail: Value) -> AuditEvent {
    AuditEvent::new(&ctx(), Uuid::from_u128(0x77), GEAR, action).with(detail)
}

#[test]
fn each_change_is_declared_at_the_gate_it_is_written_with() {
    let id = Uuid::from_u128(5);
    let cases = [
        (
            ENVIRONMENT_SAVED,
            Gate::Gated,
            environment_saved(PROJECT, id, EnvironmentKind::Kubernetes, true),
        ),
        (
            ENVIRONMENT_REMOVED,
            Gate::Gated,
            environment_removed(ORGANIZATION, id),
        ),
        (BINDINGS_SAVED, Gate::Gated, bindings_saved(3)),
        (
            BUILD_REQUESTED,
            Gate::Noted,
            build_requested(id, "b-12345678", Uuid::from_u128(9), true),
        ),
        (
            DEPLOYMENT_REQUESTED,
            Gate::Gated,
            deployment_requested(id, "install", Uuid::from_u128(8), false),
        ),
        (
            DEPLOYMENT_DECIDED,
            Gate::Gated,
            deployment_decided(true, &DeploymentState::Queued),
        ),
    ];
    for (action, gate, detail) in cases {
        assert_eq!(
            declared(GEAR, action).map(|a| a.gate),
            Some(gate),
            "{action}"
        );
        assert_eq!(misuse(&written(action, detail), gate), None, "{action}");
    }
}

#[test]
fn the_detail_is_ids_and_codes_only() {
    let saved = environment_saved(
        ORGANIZATION,
        Uuid::from_u128(5),
        EnvironmentKind::Research,
        false,
    );
    assert_eq!(saved["kind"], "research");
    assert_eq!(saved["scope"], "organization");
    let decided = deployment_decided(false, &DeploymentState::Declined);
    assert_eq!(decided, json!({ "approve": false, "state": "declined" }));
    // Nothing a person typed: every value is an id, a count, a code or a flag.
    for detail in [saved, decided, bindings_saved(2)] {
        for (key, value) in detail.as_object().unwrap() {
            assert!(
                value.is_boolean()
                    || value.is_number()
                    || value
                        .as_str()
                        .is_some_and(|s| s.len() <= 64 && !s.contains(' ')),
                "{key}: {value}"
            );
        }
    }
}

#[test]
fn a_refusal_the_caller_caused_is_told_from_a_failure() {
    assert!(caller_caused(&Refusal::Forbidden(
        "ENVIRONMENT_ADMIN_REQUIRED"
    )));
    assert!(caller_caused(&Refusal::Invalid("bad".into())));
    assert!(!caller_caused(&Refusal::Internal("down".into())));
    assert!(!caller_caused(&Refusal::Unavailable(
        "AUDIT_UNAVAILABLE: x".into()
    )));
}

#[test]
fn a_run_notes_how_its_build_or_deploy_ended() {
    use studio_kit_ports::audit::Outcome;
    use studio_kit_ports::builds::BuildOutcome;
    let project = Uuid::from_u128(0x77);
    let running = BuildOutcome::running("b-1", "acme/app", "prod");
    assert!(build_finished(&ctx(), project, &running).is_none());
    let failed = BuildOutcome::failed("b-1", "acme/app", "prod", "secret log text", "build");
    let event = build_finished(&ctx(), project, &failed).unwrap();
    assert_eq!(
        declared(GEAR, BUILD_FINISHED).map(|a| a.gate),
        Some(Gate::Noted)
    );
    assert_eq!(misuse(&event, Gate::Noted), None);
    assert_eq!(event.outcome, Outcome::Failed);
    assert_eq!(event.detail["status"], "failed");
    assert_eq!(event.detail["failure_step"], "build");
    // The failure's text is a log's tail: never in the audit.
    assert!(!event.detail.to_string().contains("secret log text"));

    let done = deployment_finished(
        &ctx(),
        project,
        Uuid::from_u128(8),
        Uuid::from_u128(5),
        "install",
        true,
        1,
    );
    assert_eq!(
        declared(GEAR, DEPLOYMENT_FINISHED).map(|a| a.gate),
        Some(Gate::Noted)
    );
    assert_eq!(misuse(&done, Gate::Noted), None);
    assert_eq!(done.outcome, Outcome::Done);
    assert_eq!(done.detail["state"], "succeeded");
    let lost = deployment_finished(
        &ctx(),
        project,
        Uuid::from_u128(8),
        Uuid::from_u128(5),
        "install",
        false,
        2,
    );
    assert_eq!(lost.outcome, Outcome::Failed);
}
