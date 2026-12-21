//! Git space requests waiting on a platform administrator, as items of the
//! MCP `inbox` tool (the Inbox port, ADR-0079 §4) and of the Inbox
//! (`user_profile::inbox`). Read through the list route as the caller: a
//! caller who is not a platform administrator is refused it, and has none.

use serde_json::{Value, json};

use crate::mcp::sdk::ToolError;
use crate::user_profile::port::{Api, InboxScope, InboxToolSource, ToolItemsFuture, text};

/// The Inbox source's id.
pub const SOURCE: &str = "git-space-requests";

const PENDING_PATH: &str = "/studio-connector/v1/git-space-requests";

inventory::submit! {
    InboxToolSource {
        kind: "git-space",
        gear: "studio-connector",
        order: 40,
        describes: "Git space requests waiting on a platform administrator",
        read: tool_items,
    }
}

/// The pending requests, as the caller reads them; none when refused or
/// absent.
pub async fn pending(api: &Api) -> Result<Vec<Value>, ToolError> {
    let answer = api
        .get_answer(PENDING_PATH, &[("status".to_owned(), "pending".to_owned())])
        .await?;
    if answer.status == 403 || answer.status == 404 || answer.status == 503 {
        return Ok(Vec::new());
    }
    if !answer.ok() {
        return Err(answer.refusal());
    }
    Ok(answer.body["items"].as_array().cloned().unwrap_or_default())
}

/// The Inbox's title of one request.
pub fn title(request: &Value) -> String {
    format!(
        "Approve a Git space for {} (Admin › Git spaces)",
        text(request, "organization_name")
    )
}

fn tool_items(api: Api, _scope: InboxScope) -> ToolItemsFuture {
    Box::pin(async move { Ok(tool_items_of(&pending(&api).await?)) })
}

fn tool_items_of(requests: &[Value]) -> Vec<Value> {
    requests
        .iter()
        .map(|r| {
            json!({
                "source": "git-space",
                "key": format!("git-space:{}@{}", text(r, "organization_id"), text(r, "requested_at")),
                "title": title(r),
                "detail": r["note"],
                "at": r["requested_at"],
                "act": {
                    "tool": "git_space_decide",
                    "arguments": { "organization_id": r["organization_id"], "decision": "approve" },
                    "or": {
                        "tool": "git_space_decide",
                        "arguments": {
                            "organization_id": r["organization_id"],
                            "decision": "reject",
                            "reason": "why"
                        }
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
    fn a_pending_request_says_how_to_decide_it() {
        let items = tool_items_of(&[json!({
            "organization_id": "o1", "organization_name": "Acme",
            "requested_at": "2026-12-15T10:00:00Z", "note": "please"
        })]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["key"], "git-space:o1@2026-12-15T10:00:00Z");
        assert_eq!(
            items[0]["title"],
            "Approve a Git space for Acme (Admin › Git spaces)"
        );
        assert_eq!(items[0]["act"]["tool"], "git_space_decide");
        assert_eq!(items[0]["act"]["arguments"]["decision"], "approve");
        assert_eq!(items[0]["act"]["or"]["arguments"]["decision"], "reject");
    }
}
