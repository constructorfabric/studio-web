//! Every answer the safe-answers check sees is in the audit, before it
//! leaves; one whose event is not kept where the audit is guaranteed is not
//! given.

use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use studio_kit_ports::audit::{AuditRecorder, Channel, Outcome as Kept};
use studio_kit_ports::session::VendorLines;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::*;

const ORG: Uuid = Uuid::from_u128(0x0c);
const PROJECT: &str = "00000000-0000-0000-0000-0000000000a1";

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x5e))
        .subject_tenant_id(Uuid::from_u128(0x0a))
        .build()
        .unwrap()
}

/// Every event, as written.
#[derive(Default)]
struct All(Mutex<Vec<AuditEvent>>);

#[async_trait]
impl AuditRecorder for All {
    async fn record(&self, _: &SecurityContext, events: Vec<AuditEvent>) -> Result<()> {
        self.0.lock().unwrap().extend(events);
        Ok(())
    }
}

/// Fails every event: the audit's store is down.
struct Down;

#[async_trait]
impl AuditRecorder for Down {
    async fn record(&self, _: &SecurityContext, _: Vec<AuditEvent>) -> Result<()> {
        anyhow::bail!("the audit store is down")
    }
}

fn args(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

const WITH_CODE: &str =
    "It sorts the list:\n```rust\nfn sort(v: &mut Vec<i32>) { v.sort(); }\n```\nand returns.";

async fn check(
    audit: &Audit,
    mode: Mode,
    called: Value,
    answer: Value,
) -> std::result::Result<Value, String> {
    checked(
        audit,
        &ctx(),
        ORG,
        Channel::Mcp,
        mode,
        "a_tool",
        &args(called),
        None,
        answer,
    )
    .await
}

#[tokio::test]
async fn an_answer_with_nothing_to_take_out_is_recorded_too_and_leaves_as_it_was() {
    let all = Arc::new(All::default());
    let answer = json!("The build passed in 3 minutes.");
    let out = check(
        &Audit::fixed(all.clone()),
        Mode::Enforce,
        json!({"project_id": PROJECT}),
        answer.clone(),
    )
    .await;
    assert_eq!(out, Ok(answer));
    let events = all.0.lock().unwrap().clone();
    assert_eq!(
        events.iter().map(|e| e.outcome).collect::<Vec<_>>(),
        [Kept::Attempted, Kept::Done],
        "written ahead, then closed"
    );
    let first = &events[0];
    assert_eq!(first.action, ANSWER_CHECKED);
    assert_eq!(first.tenant, ORG);
    // Said by the event itself: the MCP route records no request facts.
    assert_eq!(first.channel, Channel::Mcp);
    assert_eq!(first.tool.as_deref(), Some("a_tool"));
    assert_eq!(
        first.detail,
        json!({
            "tool": "a_tool",
            "project_id": PROJECT,
            "workspace_id": null,
            "mode": "enforce",
            "rule": "all_code",
            "outcome": "sent",
            "code_lines": 0,
            "secrets": 0,
            "trace_lines": 0,
            "answer_chars": 30,
        })
    );
    assert_eq!(events[1].refers_to, Some(first.id));
}

#[tokio::test]
async fn a_cut_answer_is_recorded_with_its_counts_and_never_the_code() {
    let all = Arc::new(All::default());
    let out = check(
        &Audit::fixed(all.clone()),
        Mode::Enforce,
        json!({"project_id": PROJECT}),
        json!(WITH_CODE),
    )
    .await
    .unwrap();
    let text = out.as_str().unwrap();
    assert!(!text.contains("v.sort()"), "{text}");
    assert!(text.contains(safe_answers::CODE_MARKER), "{text}");
    let events = all.0.lock().unwrap().clone();
    let detail = &events[0].detail;
    assert_eq!(detail["outcome"], "cut");
    assert!(detail["code_lines"].as_u64().unwrap() > 0, "{detail}");
    for event in &events {
        let written = serde_json::to_string(event).unwrap();
        assert!(
            !written.contains("sort"),
            "the event carries the answer: {written}"
        );
    }
}

/// The vendor's code as an index knows it: whole lines of `.rs` files.
struct VendorIndex;

impl VendorLines for VendorIndex {
    fn holds(&self, line: &str) -> bool {
        line.trim() == "fn price_with_tax(net: u64) -> u64 {"
    }
    fn covers(&self, path: &str) -> bool {
        path.ends_with(".rs")
    }
}

#[tokio::test]
async fn a_diff_whose_only_change_is_its_hunk_headers_context_is_cut_not_sent_as_it_was() {
    // The company's own lines, and in the header a shortened vendor signature
    // the index does not hold as such: trimming it is the only change.
    let diff = "diff --git a/src/discount.rs b/src/discount.rs\n--- a/src/discount.rs\n+++ b/src/discount.rs\n@@ -11,3 +11,4 @@ fn price_with_tax(net\n     let base = p * 9 / 10;\n+    let floor = base.max(100);\n     base\n";
    let all = Arc::new(All::default());
    let out = checked(
        &Audit::fixed(all.clone()),
        &ctx(),
        ORG,
        Channel::Mcp,
        Mode::Enforce,
        "a_tool",
        &args(json!({"project_id": PROJECT})),
        Some(&VendorIndex),
        json!(diff),
    )
    .await
    .unwrap();
    let text = out.as_str().unwrap();
    assert!(!text.contains("price_with_tax"), "{text}");
    assert!(text.contains("@@ -11,3 +11,4 @@\n"), "{text}");
    assert!(text.contains("+    let floor = base.max(100);"), "{text}");
    let detail = &all.0.lock().unwrap()[0].detail;
    assert_eq!(detail["outcome"], "cut", "{detail}");
    assert_eq!(detail["rule"], "vendor_index", "{detail}");
    assert_eq!(detail["code_lines"], 1, "{detail}");
}

/// Checks a diff at the MCP exit in enforce mode, with the vendor index.
async fn enforced_with_index(diff: &str) -> (String, Value) {
    let all = Arc::new(All::default());
    let out = checked(
        &Audit::fixed(all.clone()),
        &ctx(),
        ORG,
        Channel::Mcp,
        Mode::Enforce,
        "a_tool",
        &args(json!({"project_id": PROJECT})),
        Some(&VendorIndex),
        json!(diff),
    )
    .await
    .unwrap();
    let detail = all.0.lock().unwrap()[0].detail.clone();
    (out.as_str().unwrap().to_owned(), detail)
}

#[tokio::test]
async fn a_code_diff_whose_first_hunk_holds_fence_lines_still_withholds_its_second_hunk() {
    // The vendor's code (a context line the index holds), so the diff goes
    // whole. The first hunk's fence lines are lines of the diff and use up its
    // range, so the second hunk is read as a hunk, not as prose.
    let diff = "diff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,4 +1,4 @@\n fn price_with_tax(net: u64) -> u64 {\n ```\n-old example\n+new example\n ```\n@@ -20 +20 @@\n-    net * 119 / 100\n+    net * 120 / 100";
    let (text, detail) = enforced_with_index(diff).await;
    assert!(!text.contains("net * 120 / 100"), "{text}");
    assert!(!text.contains("net * 119 / 100"), "{text}");
    assert!(!text.contains("price_with_tax"), "{text}");
    assert_eq!(detail["outcome"], "cut", "{detail}");
}

#[tokio::test]
async fn a_document_diff_whose_first_hunk_holds_fence_lines_still_withholds_its_second_hunk() {
    // A document is not a file the index reads, so its diff goes whole, the
    // second hunk too.
    let diff = "diff --git a/docs/rates.md b/docs/rates.md\n--- a/docs/rates.md\n+++ b/docs/rates.md\n@@ -1,3 +1,3 @@\n ```\n-old example\n+new example\n ```\n@@ -20 +20 @@\n-The old regional rate, as the vendor wrote it.\n+The new regional rate, as the vendor wrote it.";
    let (text, detail) = enforced_with_index(diff).await;
    assert!(!text.contains("regional rate"), "{text}");
    assert!(!text.contains("example"), "{text}");
    assert_eq!(detail["outcome"], "cut", "{detail}");
}

#[tokio::test]
async fn under_count_the_answer_leaves_whole_and_the_audit_says_what_would_have_gone() {
    let all = Arc::new(All::default());
    let out = check(
        &Audit::fixed(all.clone()),
        Mode::Count,
        json!({}),
        json!(WITH_CODE),
    )
    .await;
    assert_eq!(out, Ok(json!(WITH_CODE)));
    let detail = all.0.lock().unwrap()[0].detail.clone();
    assert_eq!(detail["mode"], "count");
    assert_eq!(detail["outcome"], "counted");
    assert!(detail["code_lines"].as_u64().unwrap() > 0, "{detail}");
}

// On tokio's paused clock: the guaranteed audit retries against its 2 s
// deadline (`studio_kit_ports::audit`), which then takes no real time.
#[tokio::test(start_paused = true)]
async fn where_the_audit_is_guaranteed_an_answer_whose_event_is_not_kept_is_not_given() {
    let out = check(
        &Audit::fixed(Arc::new(Down)).guaranteed(true),
        Mode::Enforce,
        json!({"project_id": PROJECT}),
        json!("The build passed."),
    )
    .await;
    let refusal = out.unwrap_err();
    assert!(refusal.starts_with(AUDIT_UNAVAILABLE), "{refusal}");
    assert!(!refusal.contains("passed"), "{refusal}");
    // The tool has run: the agent is told its change stands, not to try again.
    assert!(refusal.contains("any change it made stands"), "{refusal}");
    assert!(!refusal.contains("Try again"), "{refusal}");
}

// On tokio's paused clock: the guaranteed audit retries against its 2 s
// deadline (`studio_kit_ports::audit`), which then takes no real time.
#[tokio::test(start_paused = true)]
async fn where_it_is_not_guaranteed_the_answer_goes_on_without_its_event() {
    let out = check(
        &Audit::fixed(Arc::new(Down)).guaranteed(false),
        Mode::Enforce,
        json!({}),
        json!("The build passed."),
    )
    .await;
    assert_eq!(out, Ok(json!("The build passed.")));
}

#[tokio::test]
async fn only_ids_are_taken_from_the_call_never_free_text() {
    let all = Arc::new(All::default());
    check(
        &Audit::fixed(all.clone()),
        Mode::Enforce,
        json!({"project_id": "fn main() { leak() }", "workspace_id": PROJECT, "query": "secret plan"}),
        json!({"status": "ok"}),
    )
    .await
    .unwrap();
    let event = all.0.lock().unwrap()[0].clone();
    assert_eq!(event.detail["project_id"], Value::Null);
    assert_eq!(event.detail["workspace_id"], PROJECT);
    let written = serde_json::to_string(&event).unwrap();
    assert!(
        !written.contains("leak") && !written.contains("secret plan"),
        "{written}"
    );
    assert_eq!(
        event.detail["answer_chars"], 15,
        "a JSON answer counted as JSON"
    );
}

#[test]
fn the_note_follows_a_text_and_sits_beside_an_objects_fields() {
    assert_eq!(with_note(json!("It sorts."), "N"), json!("It sorts.\n\nN"));
    assert_eq!(
        with_note(json!({"answer": "x"}), "N"),
        json!({"answer": "x", "glasshouse_note": "N"})
    );
    assert_eq!(
        with_note(json!([1]), "N"),
        json!({"answer": [1], "glasshouse_note": "N"})
    );
}
