//! The Git space as MCP tools: each is one of its routes, so a tool is
//! refused exactly where the route is (an owner asks, a platform
//! administrator decides).

use serde_json::json;

use crate::mcp::sdk::{Effect, Run, Tool, object};

fn org() -> serde_json::Value {
    json!({ "type": "string", "format": "uuid", "description": "The organization" })
}

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "ci_runner_status",
            description: "Read the organization runner registration and readiness.",
            input_schema: || object(json!({"organization_id":org()}), &["organization_id"]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-gitea/v1/runners"),
        },
        Tool {
            name: "ci_runner_provision",
            description: "Provision the organization CI runner and mirrored actions as a platform administrator.",
            input_schema: || object(json!({"organization_id":org()}), &["organization_id"]),
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-gitea/v1/runners",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "ci_runner_remove",
            description: "Remove the organization CI runner and revoke its registrations as a platform administrator.",
            input_schema: || object(json!({"organization_id":org()}), &["organization_id"]),
            effect: Effect::Write,
            experimental: true,
            run: Run::Delete("/studio-gitea/v1/runners"),
        },
        Tool {
            name: "git_space_status",
            description: "An organization's Git space in the installation Git: `available` \
                (the platform has an installation Git), `connected` (the organization holds a \
                connection to it already) and its request with its status (pending, \
                provisioning, ready, failed, rejected), the reason of a rejection and what \
                provisioning has made.",
            input_schema: || object(json!({ "organization_id": org() }), &["organization_id"]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/git-space"),
        },
        Tool {
            name: "git_space_request",
            description: "Ask the platform for the organization's Git space: a private \
                organization in the installation Git, a service user with write on it, and the \
                organization's connection to it, made once a platform administrator approves \
                (or at once, when the platform approves automatically). The organization's \
                owner, or a platform administrator for any organization (owned or not), whose \
                ask is approved at once. Asking again answers the request that stands.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": org(),
                        "note": { "type": "string", "description": "A word for the platform administrator." }
                    }),
                    &["organization_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/git-space-requests",
                query: &[],
            },
        },
        Tool {
            name: "git_space_requests",
            description: "Every organization's Git space request, newest first. A platform \
                administrator only.",
            input_schema: || {
                object(
                    json!({
                        "status": {
                            "type": "string",
                            "enum": ["pending", "provisioning", "ready", "failed", "rejected"]
                        }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/git-space-requests"),
        },
        Tool {
            name: "git_space_decide",
            description: "Decide an organization's Git space request. `approve` (also retries a \
                failed one): Studio makes the Gitea organization, the service user, its team and \
                token, and the organization's connection, continuing where an earlier attempt \
                stopped. `reject` (a pending or failed request) needs a `reason`, which the \
                organization sees; it may ask again. A platform administrator only. Ask your \
                person first.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": org(),
                        "decision": { "type": "string", "enum": ["approve", "reject"] },
                        "reason": { "type": "string", "description": "Why it is rejected; required with `reject`." }
                    }),
                    &["organization_id", "decision"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/git-space-requests/decide",
                query: &[],
            },
        },
        Tool {
            name: "git_space_settings",
            description: "The platform's Git space settings: the installation Git (its \
                connection, and `source`: `deployment_secret` when it was connected from the \
                deployment's Secret, read-only here) and whether requests are approved \
                automatically. A platform administrator only.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/git-space-settings"),
        },
        Tool {
            name: "git_space_settings_set",
            description: "Approve Git space requests automatically or not, and, where the \
                deployment does not set it, pick the root's Gitea connection that is the \
                installation Git. A platform administrator only. Ask your person first.",
            input_schema: || {
                object(
                    json!({
                        "auto_approve": { "type": "boolean" },
                        "installation_connection_id": { "type": "string", "format": "uuid" }
                    }),
                    &["auto_approve"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-connector/v1/git-space-settings",
                query: &[],
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::sdk::request_of;

    #[test]
    fn a_decision_carries_the_organization_in_its_body() {
        let r = request_of(
            &tools(),
            "git_space_decide",
            json!({ "organization_id": "o-1", "decision": "reject", "reason": "not yet" }),
        );
        assert_eq!(r.path, "/studio-connector/v1/git-space-requests/decide");
        assert_eq!(
            r.body,
            json!({ "organization_id": "o-1", "decision": "reject", "reason": "not yet" })
        );
        let r = request_of(
            &tools(),
            "git_space_status",
            json!({ "organization_id": "o-1" }),
        );
        assert_eq!(r.path, "/studio-connector/v1/git-space");
        assert_eq!(
            r.query,
            vec![("organization_id".to_owned(), "o-1".to_owned())]
        );
    }
}
