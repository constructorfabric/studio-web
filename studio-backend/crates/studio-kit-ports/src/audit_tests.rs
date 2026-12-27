//! The one handle: it writes through the recorder a kit registered, holds a
//! writer to the catalogue, retries an attempt with the same id, and fills
//! what the request says.

use std::sync::Mutex;

use axum::http::{HeaderMap, HeaderValue};
use serde_json::json;

use super::*;

inventory::submit! {
    AuditAction {
        gear: "studio-test",
        action: "thing.noted",
        gate: Gate::Noted,
        routes: &["POST /studio-test/v1/things"],
        detail: &["version"],
        summary: "A test noted a thing.",
    }
}

inventory::submit! {
    AuditAction {
        gear: "studio-test",
        action: "thing.granted",
        gate: Gate::Gated,
        routes: &["PUT /studio-test/v1/things/{id}"],
        detail: &["grant_id"],
        summary: "A test granted a thing.",
    }
}

#[derive(Default)]
struct Kept(Mutex<Vec<AuditEvent>>);

#[async_trait]
impl AuditRecorder for Kept {
    async fn record(&self, _: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()> {
        self.0.lock().unwrap().extend(events);
        Ok(())
    }
}

impl Kept {
    fn all(&self) -> Vec<AuditEvent> {
        self.0.lock().unwrap().clone()
    }
}

/// Fails the first `fail` calls, then keeps; every event it was handed is
/// in `seen`.
struct Flaky {
    fail: Mutex<u32>,
    seen: Mutex<Vec<AuditEvent>>,
}

#[async_trait]
impl AuditRecorder for Flaky {
    async fn record(&self, _: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()> {
        self.seen.lock().unwrap().extend(events);
        let mut fail = self.fail.lock().unwrap();
        if *fail > 0 {
            *fail -= 1;
            anyhow::bail!("the audit store is busy");
        }
        Ok(())
    }
}

struct Broken;

#[async_trait]
impl AuditRecorder for Broken {
    async fn record(&self, _: &SecurityContext, _: Vec<AuditEvent>) -> anyhow::Result<()> {
        anyhow::bail!("the audit store is down")
    }
}

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x5e))
        .subject_tenant_id(Uuid::from_u128(0x0a))
        .build()
        .unwrap()
}

fn noted() -> AuditEvent {
    AuditEvent::new(&ctx(), Uuid::from_u128(0x0a), "studio-test", "thing.noted")
        .on("thing-1")
        .with(json!({ "version": "1" }))
}

fn granted() -> AuditEvent {
    AuditEvent::new(
        &ctx(),
        Uuid::from_u128(0x0a),
        "studio-test",
        "thing.granted",
    )
    .with(json!({ "grant_id": "g-1" }))
}

#[test]
fn a_new_event_is_this_schema_with_an_id_of_its_own() {
    let (a, b) = (noted(), noted());
    assert_eq!(a.schema, SCHEMA);
    assert_eq!(a.id.get_version_num(), 7);
    assert_ne!(a.id, b.id);
    assert_eq!(a.outcome, Outcome::Done);
    assert_eq!(a.channel, Channel::Unknown);
    let parties = noted()
        .parties([
            Uuid::from_u128(0x0b),
            Uuid::from_u128(0x0a),
            Uuid::from_u128(0x0b),
        ])
        .parties;
    assert_eq!(
        parties,
        [Uuid::from_u128(0x0b)],
        "not the tenant, once each"
    );
}

#[tokio::test]
async fn a_handle_records_through_the_recorder_a_kit_registered() {
    let hub = Arc::new(ClientHub::new());
    let audit = Audit::new(Arc::clone(&hub));
    // Registered after the handle was made: it is looked up per event.
    let kept = Arc::new(Kept::default());
    hub.register::<dyn AuditRecorder>(kept.clone());
    audit.note(&ctx(), noted()).await;
    let kept = kept.all();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].actor, Uuid::from_u128(0x5e));
    assert_eq!(kept[0].action, "thing.noted");
    assert_eq!(kept[0].subject.as_deref(), Some("thing-1"));
    assert_eq!(kept[0].detail, json!({ "version": "1" }));
}

#[tokio::test]
async fn without_a_recorder_nothing_is_kept_and_nothing_fails() {
    let audit = Audit::new(Arc::new(ClientHub::new())).guaranteed(false);
    audit.note(&ctx(), noted()).await;
    let attempt = audit.attempt(&ctx(), granted()).await.unwrap();
    attempt.done(Value::Null).await;
}

#[tokio::test]
async fn a_failing_recorder_is_logged_and_counted_and_the_action_goes_on() {
    let audit = Audit::fixed(Arc::new(Broken)).guaranteed(false);
    let before = not_kept();
    audit.note(&ctx(), noted()).await;
    assert!(not_kept() > before);
    // Without the guarantee an attempt not kept lets the action go on.
    let attempt = audit.attempt(&ctx(), granted()).await;
    assert!(attempt.is_ok());
}

/// ADR-0092 D2: where the edition guarantees the audit, a gated action
/// whose attempt is not kept is refused, and says why.
#[tokio::test]
async fn under_the_guarantee_an_attempt_not_kept_refuses_the_action() {
    let before = not_kept();
    let broken = Audit::fixed(Arc::new(Broken)).guaranteed(true);
    let refused = broken.attempt(&ctx(), granted()).await.err().unwrap();
    assert!(refused.detail().starts_with(AUDIT_UNAVAILABLE), "{refused}");
    assert!(refused.0.contains("down"), "{refused}");
    assert!(not_kept() > before);

    // No recorder at all is the same refusal.
    let none = Audit::new(Arc::new(ClientHub::new())).guaranteed(true);
    let refused = none.attempt(&ctx(), granted()).await.err().unwrap();
    assert!(refused.0.contains("no audit recorder"), "{refused}");

    // A recorder that keeps it lets the action go on under the guarantee.
    let kept = Arc::new(Kept::default());
    let audit = Audit::fixed(kept.clone()).guaranteed(true);
    let attempt = audit.attempt(&ctx(), granted()).await.unwrap();
    assert_eq!(kept.all().len(), 1);
    attempt.done(Value::Null).await;
}

#[test]
fn the_guarantee_is_the_editions_unless_a_test_says() {
    let audit = Audit::new(Arc::new(ClientHub::new()));
    // No core in this crate's tests: no edition guarantees anything.
    assert!(!audit.is_guaranteed());
    assert!(audit.clone().guaranteed(true).is_guaranteed());
    assert!(!crate::composition::guaranteed(GUARANTEE));
}

#[tokio::test]
async fn an_attempt_is_written_ahead_and_its_outcome_refers_to_it() {
    let kept = Arc::new(Kept::default());
    let audit = Audit::fixed(kept.clone());
    let attempt = audit.attempt(&ctx(), granted()).await.unwrap();
    let id = attempt.id();
    assert_eq!(kept.all().len(), 1, "kept before the change");
    assert_eq!(kept.all()[0].outcome, Outcome::Attempted);
    assert_eq!(kept.all()[0].id, id);
    attempt.done(json!({ "grant_id": "g-1" })).await;
    let all = kept.all();
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].outcome, Outcome::Done);
    assert_eq!(all[1].refers_to, Some(id));
    assert_ne!(all[1].id, id);
    assert_eq!(all[1].action, "thing.granted");

    let attempt = audit.attempt(&ctx(), granted()).await.unwrap();
    attempt.failed("the store refused the row").await;
    let failed = kept.all().pop().unwrap();
    assert_eq!(failed.outcome, Outcome::Failed);
    assert_eq!(failed.detail["reason"], "the store refused the row");
}

#[tokio::test]
async fn an_attempt_is_retried_with_the_same_id() {
    let flaky = Arc::new(Flaky {
        fail: Mutex::new(1),
        seen: Mutex::new(Vec::new()),
    });
    let audit = Audit::fixed(flaky.clone());
    let attempt = audit.attempt(&ctx(), granted()).await.unwrap();
    let seen = flaky.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "tried, failed, tried again");
    assert_eq!(seen[0].id, seen[1].id);
    assert_eq!(seen[0].id, attempt.id());
    drop(attempt);
}

#[tokio::test]
#[should_panic(expected = "no AuditAction of the gear declares")]
async fn an_action_the_catalogue_lacks_is_refused() {
    let audit = Audit::fixed(Arc::new(Kept::default()));
    let event = AuditEvent::new(&ctx(), Uuid::nil(), "studio-test", "thing.invented");
    audit.note(&ctx(), event).await;
}

#[tokio::test]
#[should_panic(expected = "does not declare")]
async fn a_detail_key_the_action_does_not_declare_is_refused() {
    let audit = Audit::fixed(Arc::new(Kept::default()));
    audit
        .note(
            &ctx(),
            noted().with(json!({ "email": "someone@example.com" })),
        )
        .await;
}

#[tokio::test]
#[should_panic(expected = "a gated action goes through Audit::attempt")]
async fn a_gated_action_written_as_noted_is_refused() {
    let audit = Audit::fixed(Arc::new(Kept::default()));
    audit.note(&ctx(), granted()).await;
}

#[tokio::test]
#[should_panic(expected = "a gated action goes through Audit::attempt")]
async fn a_noted_action_written_ahead_is_refused() {
    let audit = Audit::fixed(Arc::new(Kept::default()));
    let _ = audit.attempt(&ctx(), noted()).await;
}

#[test]
fn the_catalogue_is_read_by_gear_and_action() {
    let a = declared("studio-test", "thing.granted").unwrap();
    assert_eq!(a.gate, Gate::Gated);
    assert_eq!(a.routes, ["PUT /studio-test/v1/things/{id}"]);
    assert!(declared("studio-test", "thing.invented").is_none());
    assert!(declared("studio-other", "thing.granted").is_none());
}

fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(*k, HeaderValue::from_static(v));
    }
    h
}

#[tokio::test]
async fn channel_and_correlation_are_taken_from_the_requests_facts() {
    let kept = Arc::new(Kept::default());
    let audit = Audit::fixed(kept.clone());
    let facts = RequestFacts::from_request(
        &headers(&[
            (CHANNEL_HEADER, "mcp"),
            (TOOL_HEADER, "thing_note"),
            (
                "traceparent",
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            ),
            ("x-forwarded-for", "203.0.113.7, 10.0.0.1"),
        ]),
        Some("POST /studio-test/v1/things".to_owned()),
    );
    facts
        .scope(async {
            audit.note(&ctx(), noted()).await;
            let attempt = audit.attempt(&ctx(), granted()).await.unwrap();
            attempt.done(Value::Null).await;
        })
        .await;
    let all = kept.all();
    assert_eq!(all.len(), 3);
    for e in &all {
        assert_eq!(e.channel, Channel::Mcp);
        assert_eq!(e.tool.as_deref(), Some("thing_note"));
        assert_eq!(
            e.correlation.as_deref(),
            Some("4bf92f3577b34da6a3ce929d0e0e4736")
        );
        assert_eq!(e.client.as_deref(), Some("203.0.113.7"));
        assert_eq!(e.route.as_deref(), Some("POST /studio-test/v1/things"));
    }
    // Outside a request nothing is filled.
    audit.note(&ctx(), noted()).await;
    let outside = kept.all().pop().unwrap();
    assert_eq!(outside.channel, Channel::Unknown);
    assert_eq!(outside.correlation, None);
}

#[test]
fn a_request_names_its_channel_and_never_the_service() {
    let f = RequestFacts::from_request(&headers(&[(CHANNEL_HEADER, "UI")]), None);
    assert_eq!(f.channel, Channel::Ui);
    assert!(f.correlation.is_some(), "a request without one gets one");
    let f = RequestFacts::from_request(&headers(&[(CHANNEL_HEADER, "service")]), None);
    assert_eq!(f.channel, Channel::Unknown);
    // A tool is read only for an MCP call.
    let f = RequestFacts::from_request(
        &headers(&[(CHANNEL_HEADER, "ui"), (TOOL_HEADER, "thing_note")]),
        None,
    );
    assert_eq!(f.tool, None);
    let f = RequestFacts::from_request(&headers(&[(REQUEST_ID_HEADER, "req-7")]), None);
    assert_eq!(f.correlation.as_deref(), Some("req-7"));
}

#[tokio::test]
async fn a_run_acts_as_the_service_for_the_person_who_asked() {
    let kept = Arc::new(Kept::default());
    let audit = Audit::fixed(kept.clone());
    let run = Uuid::from_u128(0x77);
    let person = Uuid::from_u128(0x99);
    RequestFacts::for_run(run, Some(person))
        .scope(audit.note(&ctx(), noted()))
        .await;
    let e = kept.all().pop().unwrap();
    assert_eq!(e.channel, Channel::Service);
    assert_eq!(e.on_behalf_of, Some(person));
    assert_eq!(e.correlation, Some(run.simple().to_string()));
}

#[test]
fn an_event_reads_as_the_trail_keeps_it() {
    let e = noted().parties([Uuid::from_u128(0x0b)]);
    let v = serde_json::to_value(&e).unwrap();
    assert_eq!(v["schema"], 3);
    assert_eq!(v["outcome"], "done");
    assert_eq!(v["channel"], "unknown");
    assert_eq!(v["gear"], "studio-test");
    assert!(v["at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(v["parties"][0], json!(Uuid::from_u128(0x0b)));
}

/// The session and the client's label come from their headers, in a plain
/// shape only: anything else a header says is dropped (#1308, ADR-0094 D8).
#[tokio::test]
async fn the_session_and_the_clients_label_are_taken_plain_or_not_at_all() {
    let kept = Arc::new(Kept::default());
    let audit = Audit::fixed(kept.clone());
    let facts = RequestFacts::from_request(
        &headers(&[
            (SESSION_HEADER, "6f1c2a7e-0000-4000-8000-000000000001"),
            (CLIENT_HEADER, "opencode"),
        ]),
        None,
    );
    facts.scope(audit.note(&ctx(), noted())).await;
    let e = kept.all().pop().unwrap();
    assert_eq!(
        e.session.as_deref(),
        Some("6f1c2a7e-0000-4000-8000-000000000001")
    );
    assert_eq!(e.client_label.as_deref(), Some("opencode"));
    let v = serde_json::to_value(&e).unwrap();
    assert_eq!(v["session"], "6f1c2a7e-0000-4000-8000-000000000001");
    assert_eq!(v["client_label"], "opencode");

    let odd = RequestFacts::from_request(
        &headers(&[
            (SESSION_HEADER, "s; drop table"),
            (CLIENT_HEADER, "Construct Browser <script>"),
        ]),
        None,
    );
    assert_eq!(odd.session, None);
    assert_eq!(odd.client_label, None);
}
