//! The spec pipeline's rules: when a proposal is confirmed without a person,
//! when a step runs again, how a build without a key stops the chain, and
//! that a build that ended hands the pipeline its next turn.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::*;
use studio_kit_ports::models::{CompletionError, CompletionRequest, ModelInfo, ModelProviders};
use studio_kit_ports::reach::Reached;

fn settings(enabled: bool, threshold: f32) -> PipelineSettings {
    PipelineSettings {
        enabled,
        auto_confirm_threshold: threshold,
    }
}

// ── settings ─────────────────────────────────────────────────────────────

#[test]
fn a_project_without_settings_runs_the_pipeline_at_eighty_percent() {
    assert_eq!(
        PipelineSettings::from_config(&json!({})),
        settings(true, 0.8)
    );
    assert_eq!(
        PipelineSettings::from_config(&json!({ "sources": [] })),
        settings(true, 0.8)
    );
}

#[test]
fn settings_are_read_from_the_project_config_and_nonsense_is_the_default() {
    let read = |v: Value| PipelineSettings::from_config(&json!({ (CONFIG_KEY): v }));
    assert_eq!(
        read(json!({ "enabled": false, "auto_confirm_threshold": 0.9 })),
        settings(false, 0.9)
    );
    assert_eq!(
        read(json!({ "auto_confirm_threshold": 1.5 })),
        settings(true, 0.8)
    );
    assert_eq!(
        read(json!({ "auto_confirm_threshold": "high" })),
        settings(true, 0.8)
    );
    assert_eq!(read(json!({ "enabled": "yes" })), settings(true, 0.8));
}

#[test]
fn writing_settings_keeps_the_rest_of_the_config_and_says_whether_it_changed() {
    let mut config = json!({ "sources": [{ "full_path": "acme/api" }] });
    assert!(PipelineSettings::write(&mut config, Some(false), None));
    assert_eq!(config["sources"][0]["full_path"], "acme/api");
    assert_eq!(PipelineSettings::from_config(&config), settings(false, 0.8));
    assert!(!PipelineSettings::write(&mut config, Some(false), None));
    assert!(PipelineSettings::write(&mut config, None, Some(0.95)));
    assert_eq!(
        PipelineSettings::from_config(&config),
        settings(false, 0.95)
    );
    // A threshold out of range is not written.
    assert!(!PipelineSettings::write(&mut config, None, Some(2.0)));
}

// ── auto-confirm ─────────────────────────────────────────────────────────

#[test]
fn a_proposal_at_or_over_the_threshold_is_confirmed_by_auto() {
    let s = settings(true, 0.8);
    for (confidence, confirmed) in [
        (Some(0.95), true),
        (Some(0.8), true),
        (Some(0.79), false),
        (None, false),
    ] {
        let (state, by) = auto_settle(BindingState::Detected, confidence, Some(&s));
        if confirmed {
            assert_eq!(state, BindingState::Confirmed, "{confidence:?}");
            assert_eq!(by.as_deref(), Some(CONFIRMED_BY_AUTO));
        } else {
            assert_eq!(state, BindingState::Detected, "{confidence:?}");
            assert_eq!(by, None);
        }
    }
}

#[test]
fn a_threshold_of_one_or_a_pipeline_turned_off_confirms_nothing() {
    for s in [settings(true, 1.0), settings(false, 0.5)] {
        assert_eq!(
            auto_settle(BindingState::Detected, Some(1.0), Some(&s)),
            (BindingState::Detected, None),
            "{s:?}"
        );
    }
    // A workspace-level scan has no project settings.
    assert_eq!(
        auto_settle(BindingState::Detected, Some(0.99), None),
        (BindingState::Detected, None)
    );
}

#[test]
fn only_a_proposal_is_confirmed_automatically() {
    let s = settings(true, 0.5);
    for state in [
        BindingState::Unknown,
        BindingState::Manual,
        BindingState::NotADocument,
        BindingState::Confirmed,
    ] {
        assert_eq!(auto_settle(state, Some(0.99), Some(&s)), (state, None));
    }
}

// ── idempotency ──────────────────────────────────────────────────────────

fn step(state: StepState, input: &str) -> Step {
    Step {
        step: "domain_model".to_owned(),
        state,
        input: Some(input.to_owned()),
        reason: Some("no key".to_owned()),
        ..Step::default()
    }
}

fn idle() -> BuildState {
    BuildState::default()
}

#[test]
fn the_digest_does_not_depend_on_order() {
    assert_eq!(
        digest(["b@2".to_owned(), "a@1".to_owned()]),
        digest(["a@1".to_owned(), "b@2".to_owned()])
    );
    assert_ne!(digest(["a@1".to_owned()]), digest(["a@2".to_owned()]));
}

#[test]
fn the_model_is_not_built_again_while_its_documents_are_unchanged() {
    for state in [StepState::Done, StepState::Unchanged] {
        assert_eq!(
            domain_action(Some(&step(state, "d1")), "d1", &idle()),
            DomainAction::Unchanged
        );
        assert_eq!(
            domain_action(Some(&step(state, "d1")), "d2", &idle()),
            DomainAction::Start,
            "a changed document is read"
        );
    }
    assert_eq!(domain_action(None, "d1", &idle()), DomainAction::Start);
}

#[test]
fn a_build_where_every_document_failed_is_a_stop_not_done() {
    let ended = BuildState {
        documents: 2,
        done: 2,
        failed: 2,
        failure: Some("anthropic 401 Invalid Anthropic API Key".into()),
        finished_at: Some(OffsetDateTime::now_utc()),
        ..BuildState::default()
    };
    assert_eq!(
        domain_action(Some(&step(StepState::Running, "d1")), "d1", &ended),
        DomainAction::Finished(Some("anthropic 401 Invalid Anthropic API Key".into()))
    );
    let some = BuildState { done: 5, ..ended };
    assert_eq!(
        domain_action(Some(&step(StepState::Running, "d1")), "d1", &some),
        DomainAction::Finished(None)
    );
}

#[test]
fn a_build_somebody_runs_is_waited_for_not_doubled() {
    let running = BuildState {
        running: true,
        ..BuildState::default()
    };
    assert_eq!(domain_action(None, "d1", &running), DomainAction::Running);
    assert_eq!(
        domain_action(Some(&step(StepState::Running, "d1")), "d1", &running),
        DomainAction::Running
    );
}

#[test]
fn a_build_lost_with_its_process_starts_again() {
    assert_eq!(
        domain_action(Some(&step(StepState::Running, "d1")), "d1", &idle()),
        DomainAction::Start
    );
}

#[test]
fn product_and_mapping_run_once_per_input() {
    let done = Step {
        step: "product".to_owned(),
        state: StepState::Done,
        input: Some("p1".to_owned()),
        ..Step::default()
    };
    assert!(!due(Some(&done), "p1"));
    assert!(due(Some(&done), "p2"));
    assert!(due(None, "p1"));
    let waiting = Step {
        state: StepState::Waiting,
        ..done.clone()
    };
    assert!(
        due(Some(&waiting), "p1"),
        "a step that only waited never ran"
    );
}

// ── no key: the chain stops with a reason ────────────────────────────────

/// A model client for an organization with no AI connection.
struct Keyless;

#[async_trait]
impl ModelProviders for Keyless {
    async fn list_models(
        &self,
        _: &str,
        _: Option<&str>,
        _: &str,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        Ok(Vec::new())
    }

    async fn complete(
        &self,
        _: &SecurityContext,
        _: &CompletionRequest,
    ) -> Result<Completion, CompletionError> {
        Err(CompletionError::NoKey(
            "no AI connection with a chat model is set up".to_owned(),
        ))
    }
}

use studio_kit_ports::models::Completion;

fn worker() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x5e))
        .subject_type("service")
        .subject_tenant_id(Uuid::from_u128(0x0a))
        .build()
        .expect("security context")
}

#[tokio::test]
async fn without_a_usable_key_the_build_stops_and_the_step_says_why_and_stays_stopped() {
    use super::super::spec_model::build;
    let stop = build::read_document(
        &Keyless,
        &worker(),
        "docs/prd.md",
        Some("prd"),
        "# PRD\n\nText.\n",
    )
    .await
    .err()
    .expect("no key stops the build");
    let reason = stop.0;
    assert!(reason.contains("no AI connection"), "{reason}");

    // The run after the build ended records the stop, with the reason.
    let ended = BuildState {
        error: Some(reason.clone()),
        finished_at: Some(OffsetDateTime::now_utc()),
        ..BuildState::default()
    };
    let action = domain_action(Some(&step(StepState::Running, "d1")), "d1", &ended);
    assert_eq!(action, DomainAction::Finished(Some(reason.clone())));
    let shown = stopped_reason(&reason);
    assert!(
        shown.contains(&reason) && shown.contains("AI connection"),
        "{shown}"
    );
    assert!(!StepState::Stopped.passed(), "the chain goes no further");

    // The next sync with the same documents does not try again.
    let stopped = Step {
        reason: Some(shown.clone()),
        ..step(StepState::Stopped, "d1")
    };
    assert_eq!(
        domain_action(Some(&stopped), "d1", &ended),
        DomainAction::Held(shown)
    );
    // Changed documents do.
    assert_eq!(
        domain_action(Some(&stopped), "d2", &ended),
        DomainAction::Start
    );
}

/// The model layer's "no key for you" is a person's message (their profile,
/// their Connections). The pipeline runs as the organization, so it says
/// where the organization's AI connection is added and which providers this
/// installation offers -- its own gateways among them when configured.
#[test]
fn a_missing_key_is_told_in_the_organizations_terms() {
    let refused = studio_kit_ports::models::no_key_message("anthropic, openai or acme-llm");
    let shown = stopped_reason(&refused);
    assert!(!shown.contains("Studio profile, or connect one"), "{shown}");
    assert!(
        shown.contains(
            "No AI connection of the organization answers for Anthropic, OpenAI or acme-llm"
        ),
        "{shown}"
    );
    assert!(
        shown.contains("Add connection, AI: Anthropic, OpenAI, acme-llm"),
        "{shown}"
    );

    // Without a gateway configured, none is offered.
    let shown = stopped_reason(&studio_kit_ports::models::no_key_message(
        "anthropic or openai",
    ));
    assert!(shown.contains("for Anthropic or OpenAI."), "{shown}");
    assert!(!shown.contains("acme-llm"), "{shown}");

    // Any other stop keeps its own words.
    let shown = stopped_reason("acme-llm 429 Too Many Requests: slow down");
    assert!(
        shown.starts_with("acme-llm 429 Too Many Requests: slow down. The pipeline"),
        "{shown}"
    );
}

// ── the chain goes on ────────────────────────────────────────────────────

/// What the derived-view core was asked to compute: the tenant its proof
/// proves, the view and the project.
type Asked = (Uuid, &'static str, Uuid);

static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

/// The core's derived-view mechanism, as this crate's tests have it. A kit's
/// crate links no core, and without one `studio_kit_ports::derived::request`
/// refuses ("this build links none"): what the gear asks of it is kept here.
/// How the core queues the run it was asked for (its partition, a burst
/// joined into one) is the core's, tested in its `derived_view` tests.
struct AskedViews;

#[async_trait]
impl studio_kit_ports::derived::DerivedViews for AskedViews {
    fn register(
        &self,
        _: Arc<ClientHub>,
        _: Arc<dyn studio_kit_ports::derived::Derive>,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    async fn request(
        &self,
        _: &ClientHub,
        reached: &Reached,
        spec: &'static ViewSpec,
        project: Uuid,
    ) -> anyhow::Result<Uuid> {
        ASKED
            .lock()
            .unwrap()
            .push((reached.tenant(), spec.view, project));
        Ok(Uuid::new_v4())
    }

    fn store(&self, _: &ClientHub) -> Option<Arc<dyn studio_kit_ports::derived::ViewStore>> {
        None
    }
}

inventory::submit! { studio_kit_ports::derived::DerivedViewsCore(&AskedViews) }

#[tokio::test]
async fn a_build_that_ended_queues_the_next_turn_of_the_pipeline_once() {
    let hub = ClientHub::new();
    hub.register::<dyn studio_kit_ports::reach::TenantReach>(Arc::new(crate::ReachesEverything));
    let project = Uuid::from_u128(0x77);

    after_build(&hub, &worker(), project).await;

    let asked: Vec<Asked> = ASKED
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, _, p)| *p == project)
        .copied()
        .collect();
    // Asked once, for the pipeline's view, in the project's organization
    // (`ReachesEverything` takes a scope for its own organization).
    assert_eq!(asked, [(project, VIEW.view, project)]);
}

#[tokio::test]
async fn a_build_that_ended_without_a_queue_does_not_fail() {
    after_build(&ClientHub::new(), &worker(), Uuid::from_u128(0x78)).await;
}

#[test]
fn the_steps_read_back_from_the_view_rows() {
    let rows = vec![
        json!({ "project_id": "p", "step": "specs", "state": "done", "summary": "2 bound" }),
        json!({ "project_id": "p", "step": "product", "state": "stopped", "reason": "no matcher", "input": "x" }),
        json!({ "project_id": "p", "state": "done" }),
    ];
    let steps = steps_of(rows);
    assert_eq!(steps.len(), 2);
    assert_eq!(steps["specs"].state, StepState::Done);
    assert_eq!(steps["product"].reason.as_deref(), Some("no matcher"));
    assert!(!due(Some(&steps["product"]), "x"));
}

/// The Specs step's "N bound" is the project's documents: history (an
/// OpenSpec archive) is told apart, never among them, and neither is a guess.
#[test]
fn the_specs_step_counts_history_apart_from_the_bound_documents() {
    use BindingState::{Confirmed, Detected, Manual, NotADocument};
    let counts = SpecCounts::of([
        (Confirmed, true, false),
        (Manual, false, false),
        (Confirmed, false, true),
        (Manual, false, true),
        (Detected, false, false),
        (Detected, false, true),
        (NotADocument, false, true),
    ]);
    assert_eq!(
        counts,
        SpecCounts {
            bound: 2,
            auto: 1,
            history: 2,
            proposed: 2,
        }
    );
    assert_eq!(
        counts.summary(0, 0.8),
        "2 bound (1 confirmed automatically), 2 kept as history, 2 proposed below 80% wait for a person"
    );
    // No history, no clause: the sentence reads as it always has.
    assert_eq!(
        SpecCounts::of([(Confirmed, false, false)]).summary(1, 0.5),
        "1 bound (0 confirmed automatically, 1 now), 0 proposed below 50% wait for a person"
    );
}
