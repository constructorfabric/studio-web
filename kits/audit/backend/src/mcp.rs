//! The audit's MCP tools (ADR-0092 D14: a tool per route), through its
//! routes as the caller.

use serde_json::json;
use studio_kit_ports::mcp::{Effect, Run, Tool, object};

const ORG: &str = "The organization's id; the caller's home organization when left out";

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "audit_status",
            description: "Whether Studio's audit keeps what its gears give it, for a platform \
                administrator: `recording` (an audit recorder is on), `store` (`ok`, `unavailable`, \
                or `none` with no database), `guaranteed` (this edition refuses a gated action whose \
                event is not kept, `AUDIT_UNAVAILABLE`), the buffer of noted events, what was kept \
                and dropped since the start, and the last write's error. Reads no event.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-audit/v1/status"),
        },
        Tool {
            name: "audit_export_status",
            description: "The organization's exports of its audit to its SIEM (needs \
                `audit.export`): each one's connection, position in the chain and `lag`, what it \
                delivered, the events the receiver refused on their own (`dead_letters`), and why \
                the last try did not land.",
            input_schema: || {
                object(
                    json!({ "organization_id": { "type": "string", "description": ORG } }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-audit/v1/exports"),
        },
        Tool {
            name: "audit_export_create",
            description: "Send the organization's audit to one of its SIEM connections (a \
                `siem-webhook` or `siem-syslog` connection; make one with `connection_create`). \
                `from`: `now` (the default) or `start` (the whole chain). Needs `audit.export`.",
            input_schema: || {
                object(
                    json!({
                        "connection_id": { "type": "string", "description": "The SIEM connection's id" },
                        "from": { "type": "string", "enum": ["now", "start"] },
                        "organization_id": { "type": "string", "description": ORG }
                    }),
                    &["connection_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-audit/v1/exports",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "audit_export_patch",
            description: "Switch an export of the audit to a SIEM on or off (`enabled`); on again, \
                it is tried at once from where it stopped. Needs `audit.export`.",
            input_schema: || {
                object(
                    json!({
                        "export_id": { "type": "string" },
                        "enabled": { "type": "boolean" }
                    }),
                    &["export_id", "enabled"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Patch("/studio-audit/v1/exports/{export_id}"),
        },
        Tool {
            name: "audit_export_delete",
            description: "Stop sending the audit to a SIEM connection: the export and its \
                position go, the connection stays. Needs `audit.export`.",
            input_schema: || {
                object(
                    json!({
                        "export_id": { "type": "string" },
                        "organization_id": { "type": "string", "description": ORG }
                    }),
                    &["export_id"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-audit/v1/exports/{export_id}"),
        },
        Tool {
            name: "audit_export_read",
            description: "Read the organization's audit after a position in its chain (`after`, a \
                seq; 0 for the start), in order, each event with its chain hash; read on with the \
                last seq. Needs `audit.export`.",
            input_schema: || {
                object(
                    json!({
                        "after": { "type": "integer", "minimum": 0 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 },
                        "organization_id": { "type": "string", "description": ORG }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-audit/v1/export"),
        },
        Tool {
            name: "audit_events",
            description: "Read the organization's audit as a reviewer (`audit.read`), newest \
                first, narrowed by each filter given: `session` (an IDE session's id: everything \
                that session and its agent did, the model calls and file reads among them), \
                `person`, `action` (exactly, e.g. `file.read`), `from` and `to` (RFC 3339). Each \
                read is itself recorded as `audit.read`, with the filter.",
            input_schema: || {
                object(
                    json!({
                        "session": { "type": "string", "maxLength": 64 },
                        "person": { "type": "string" },
                        "action": { "type": "string" },
                        "from": { "type": "string", "description": "RFC 3339" },
                        "to": { "type": "string", "description": "RFC 3339, excluded" },
                        "offset": { "type": "integer", "minimum": 0 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 },
                        "organization_id": { "type": "string", "description": ORG }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-audit/v1/events"),
        },
        Tool {
            name: "audit_alerts",
            description: "The alerts the audit's rules raised in the organization, newest first \
                (`state`: `open`, the default, `resolved` or `all`), each with the events that \
                tripped it. For its reviewers (`audit.read`).",
            input_schema: || {
                object(
                    json!({
                        "state": { "type": "string", "enum": ["open", "resolved", "all"] },
                        "offset": { "type": "integer", "minimum": 0 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 },
                        "organization_id": { "type": "string", "description": ORG }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-audit/v1/alerts"),
        },
        Tool {
            name: "audit_alert_resolve",
            description: "Mark an audit alert as reviewed, with what you found (`note`). For the \
                organization's reviewers (`audit.read`).",
            input_schema: || {
                object(
                    json!({
                        "alert_id": { "type": "string" },
                        "note": { "type": "string", "maxLength": 2000 },
                        "organization_id": { "type": "string", "description": ORG }
                    }),
                    &["alert_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-audit/v1/alerts/{alert_id}/resolve",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "audit_alert_rules",
            description: "The rules the organization's audit is watched by: its own, or the \
                defaults (`customized: false`). Needs `audit.read`.",
            input_schema: || {
                object(
                    json!({ "organization_id": { "type": "string", "description": ORG } }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-audit/v1/alert-rules"),
        },
        Tool {
            name: "audit_alert_rules_set",
            description: "Replace the rules the organization's audit is watched by (`rules`, each \
                as `audit_alert_rules` answers them: a `threshold`, `off_hours` or `new_client` \
                rule with its thresholds). Needs `audit.settings`.",
            input_schema: || {
                object(
                    json!({
                        "rules": { "type": "array", "items": { "type": "object" } },
                        "organization_id": { "type": "string", "description": ORG }
                    }),
                    &["rules"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Put {
                path: "/studio-audit/v1/alert-rules",
                query: &["organization_id"],
            },
        },
    ]
}
