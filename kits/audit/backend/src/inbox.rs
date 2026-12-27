//! What the audit kit puts in a reviewer's Inbox (the Inbox port, ADR-0079
//! §4): the organization's open alerts (#1310), as items of the MCP `inbox`
//! tool. Someone who does not review the organization's audit (no
//! `audit.read`) is answered 403 by the route, and sees none.

use serde_json::{Value, json};
use studio_kit_ports::inbox::{InboxScope, InboxToolSource, ToolItemsFuture, text};
use studio_kit_ports::mcp::Api;

inventory::submit! {
    InboxToolSource {
        kind: "alert",
        gear: crate::GEAR,
        order: 40,
        describes: "suspicious activity the audit's rules found, waiting for a reviewer",
        read: alerts,
    }
}

fn alerts(api: Api, scope: InboxScope) -> ToolItemsFuture {
    Box::pin(async move {
        let answer = api
            .get_answer(
                "/studio-audit/v1/alerts",
                &[
                    ("organization_id".to_owned(), scope.organization_id.clone()),
                    ("state".to_owned(), "open".to_owned()),
                ],
            )
            .await?;
        if !answer.ok() {
            // Not a reviewer here (403), or no audit in this deployment (404).
            return Ok(Vec::new());
        }
        Ok(alert_items(&answer.body["items"], &scope.organization_id))
    })
}

fn alert_items(list: &Value, organization_id: &str) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            json!({
                "source": "alert",
                "key": format!("alert:{}", text(a, "id")),
                "title": format!("Review an audit alert: {}", text(a, "summary")),
                "detail": format!("rule {}, {}", text(a, "rule"), text(a, "key")),
                "at": a["at"],
                "act": {
                    "tool": "audit_alert_resolve",
                    "arguments": {
                        "alert_id": a["id"],
                        "organization_id": organization_id,
                        "note": "what you found"
                    }
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_alert_is_an_item_to_resolve() {
        let items = alert_items(
            &json!([{ "id": "a1", "summary": "A burst", "rule": "bulk_reads", "key": "p1", "at": "2026-12-24T10:00:00Z" }]),
            "org",
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["key"], "alert:a1");
        assert_eq!(items[0]["act"]["tool"], "audit_alert_resolve");
        assert_eq!(items[0]["act"]["arguments"]["organization_id"], "org");
    }
}
