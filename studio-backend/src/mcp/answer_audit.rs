//! Every answer the safe-answers check sees is in the organization's audit.
//!
//! In the glasshouse edition each answer of an MCP tool, and each error,
//! passes the safe-answers check (`safe_answers.rs`) before it leaves for an
//! agent outside the deployment. This records each one, also when nothing was
//! taken out and also under `count`: an answer with no code in it is evidence
//! too, and someone gathering code over many small asks shows only in the
//! whole run of them. The event names the tool, the project or workspace the
//! call named, the check's mode, the rule it read code by (`vendor_index`:
//! only the vendor's lines, read against the project's index; `all_code`:
//! every line that reads as code), what happened to the answer (`sent`,
//! `cut`, `counted`) and how much was taken out or would have been. It
//! **never carries the answer**: counts and ids only.
//!
//! An answer leaving the deployment moves data across its boundary, so the
//! action is gated (ADR-0092 D5): written before the answer leaves. Where the
//! edition guarantees the audit and the event is not kept, the answer is not
//! given, and the agent reads `AUDIT_UNAVAILABLE` instead. The tool has run
//! by then, so the refusal says so: a change it made stands, and calling it
//! again could make the change twice.

use serde_json::{Map, Value, json};
use studio_kit_ports::audit::Channel;
use studio_kit_ports::session::VendorLines;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::safe_answers::{self, Mode, Removed, Rule};
use crate::audit::{Audit, AuditAction, AuditEvent, Gate};

const GEAR: &str = "studio-mcp";

/// An answer of an MCP tool passed the safe-answers check on its way out.
pub const ANSWER_CHECKED: &str = "mcp.answer_checked";

/// What the agent reads when the answer's event was not kept where the
/// audit is guaranteed.
pub const AUDIT_UNAVAILABLE: &str = "AUDIT_UNAVAILABLE";

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: ANSWER_CHECKED,
        gate: Gate::Gated,
        routes: &["POST /studio-mcp/v1/messages"],
        detail: &[
            "tool",
            "project_id",
            "workspace_id",
            "mode",
            "rule",
            "outcome",
            "code_lines",
            "secrets",
            "trace_lines",
            "answer_chars",
        ],
        summary: "An answer of one of Studio's MCP tools left through the safe-answers check \
                  (glasshouse edition): what the check took out, or would have, in counts; \
                  never the answer.",
    }
}

/// What happened to an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to take out: it left as it was.
    Sent,
    /// Code, secrets or a trace were taken out (`enforce`).
    Cut,
    /// The check would have taken something out, and under `count` it left
    /// as it was.
    Counted,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Cut => "cut",
            Self::Counted => "counted",
        }
    }

    fn of(mode: Mode, removed: &Removed) -> Self {
        match (removed.any(), mode) {
            (false, _) => Self::Sent,
            (true, Mode::Enforce) => Self::Cut,
            (true, _) => Self::Counted,
        }
    }
}

/// The answer that leaves for `tool`, called with `args` over `channel`,
/// under `mode`: the check applied, held to the project's protected code
/// when `index` is given (only the vendor's lines go), its event kept in
/// `tenant`'s audit first. `Err` is the refusal the agent reads when the event was not kept
/// where the audit is guaranteed.
///
/// The event says its channel and tool itself: the MCP route is not behind
/// the layer that records them for the other routes.
#[allow(clippy::too_many_arguments)]
pub async fn checked(
    audit: &Audit,
    ctx: &SecurityContext,
    tenant: Uuid,
    channel: Channel,
    mode: Mode,
    tool: &str,
    args: &Map<String, Value>,
    index: Option<&dyn VendorLines>,
    answer: Value,
) -> Result<Value, String> {
    let (cleaned, removed) = safe_answers::clean_with(&answer, index);
    let rule = if index.is_some() && !removed.all_code_fallback {
        Rule::VendorIndex
    } else {
        Rule::AllCode
    };
    let outcome = Outcome::of(mode, &removed);
    let mut event = AuditEvent::new(ctx, tenant, GEAR, ANSWER_CHECKED)
        .on(tool)
        .with(json!({
            "tool": tool,
            "project_id": id_arg(args, "project_id"),
            "workspace_id": id_arg(args, "workspace_id"),
            "mode": mode_word(mode),
            "rule": rule.as_str(),
            "outcome": outcome.as_str(),
            "code_lines": removed.code_lines,
            "secrets": removed.secrets,
            "trace_lines": removed.trace_lines,
            "answer_chars": chars(&answer),
        }));
    event.channel = channel;
    event.tool = Some(tool.to_owned());
    match audit.attempt(ctx, event).await {
        Ok(attempt) => attempt.done(Value::Null).await,
        Err(unavailable) => {
            tracing::warn!(
                tool,
                who = %ctx.subject_id(),
                "studio-mcp: an answer not given, its audit event was not kept: {}",
                unavailable.detail()
            );
            return Err(format!(
                "{AUDIT_UNAVAILABLE}: Glasshouse records every answer that leaves it, and this \
                 one could not be recorded, so it is not given. The tool has run, and any \
                 change it made stands: before calling a tool that changes something again, \
                 check with a tool that only reads whether the first call took effect. If it \
                 keeps happening, tell the person; an administrator of the deployment can \
                 check the audit."
            ));
        }
    }
    if removed.any() {
        // Counts only, never the text: the log is read outside Glasshouse too.
        tracing::info!(
            tool,
            who = %ctx.subject_id(),
            code_lines = removed.code_lines,
            secrets = removed.secrets,
            trace_lines = removed.trace_lines,
            enforced = mode == Mode::Enforce,
            rule = rule.as_str(),
            "studio-mcp: safe answers"
        );
    }
    Ok(match outcome {
        Outcome::Cut => with_note(cleaned, &safe_answers::note_for(&removed, rule)),
        Outcome::Sent | Outcome::Counted => answer,
    })
}

/// The id a call named under `key`, when it is one: never free text.
fn id_arg(args: &Map<String, Value>, key: &str) -> Option<Uuid> {
    args.get(key)
        .and_then(Value::as_str)
        .and_then(|raw| Uuid::parse_str(raw.trim()).ok())
}

fn mode_word(mode: Mode) -> &'static str {
    match mode {
        Mode::Off => "off",
        Mode::Count => "count",
        Mode::Enforce => "enforce",
    }
}

/// How long the answer is, in characters of its text (a JSON answer as JSON).
fn chars(answer: &Value) -> usize {
    match answer {
        Value::String(text) => text.chars().count(),
        other => other.to_string().chars().count(),
    }
}

/// The answer and the note the agent reads with it: after a text, or as a
/// field of its own beside the answer's fields.
fn with_note(answer: Value, note: &str) -> Value {
    match answer {
        Value::String(text) => Value::String(format!("{text}\n\n{note}")),
        Value::Object(mut fields) => {
            fields.insert("glasshouse_note".to_owned(), Value::String(note.to_owned()));
            Value::Object(fields)
        }
        other => json!({ "answer": other, "glasshouse_note": note }),
    }
}

#[cfg(test)]
#[path = "answer_audit_tests.rs"]
mod tests;
