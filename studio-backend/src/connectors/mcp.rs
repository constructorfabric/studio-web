//! Connections, as MCP tools (`crate::mcp`): which a project may read its
//! repositories through, the repositories each reaches, the providers a
//! connection can be made to, and making one -- with a pasted credential, or
//! by starting a sign-in the person finishes in their browser (Constructor
//! Research, ADR-0049). A credential goes in and is never answered.

use serde_json::{Map, Value, json};

use crate::mcp::sdk::{
    Api, Effect, Run, Tool, ToolFuture, fill_path, object, optional_text, project_id, required_text,
};

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "pull_request_list",
            description: "List pull requests across project sources, one page per source.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"page":{"type":"integer","minimum":1}}),
                    &["project_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/pull-requests/list"),
        },
        Tool {
            name: "pull_request_get",
            description: "Read a pull request, its reviews and head checks.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"source":{"type":"string"},"number":{"type":"integer","minimum":1}}),
                    &["project_id", "source", "number"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/pull-requests/get"),
        },
        Tool {
            name: "pull_request_diff",
            description: "Read changed files and a bounded patch with the host URL.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"source":{"type":"string"},"number":{"type":"integer","minimum":1}}),
                    &["project_id", "source", "number"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/pull-requests/diff"),
        },
        Tool {
            name: "pull_request_review",
            description: "Review the expected head of a pull request.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"source":{"type":"string"},"number":{"type":"integer","minimum":1},"sha":{"type":"string"},"event":{"type":"string","enum":["approve","request_changes","comment"]},"body":{"type":"string"}}),
                    &["project_id", "source", "number", "sha", "event"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/pull-requests/review",
                query: &[],
            },
        },
        Tool {
            name: "pull_request_comment",
            description: "Post a discussion comment on a pull request through its project source.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"source":{"type":"string"},"number":{"type":"integer","minimum":1},"body":{"type":"string"}}),
                    &["project_id", "source", "number", "body"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/pull-requests/comment",
                query: &[],
            },
        },
        Tool {
            name: "pull_request_merge",
            description: "Merge the expected head when project policy and host protection allow it.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"source":{"type":"string"},"number":{"type":"integer","minimum":1},"sha":{"type":"string"},"style":{"type":"string","enum":["merge","squash","rebase"]}}),
                    &["project_id", "source", "number", "sha", "style"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/pull-requests/merge",
                query: &[],
            },
        },
        Tool {
            name: "pull_request_policy",
            description: "Read the merge policy and optionally a source's default branch protection.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"source":{"type":"string"}}),
                    &["project_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/pull-requests/policy"),
        },
        Tool {
            name: "pull_request_policy_set",
            description: "Replace scoped merge rules (principal, effect, conditions) or change a legacy preset.",
            input_schema: || {
                object(
                    json!({"project_id":{"type":"string","format":"uuid"},"source":{"type":"string"},"required_approvals":{"type":"integer","minimum":1,"maximum":100},"merge_through_studio":{"type":"boolean"},"agents_may_merge":{"type":"boolean"},"scope":{"type":"string","enum":["platform","organization","project"]},"rules":{"type":"array","items":{"type":"object","required":["principal","effect"],"properties":{"principal":{"type":"string"},"effect":{"enum":["allow","deny"]},"conditions":{"type":"object"}}}}}),
                    &["project_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/pull-requests/policy-set",
                query: &[],
            },
        },
        Tool {
            name: "project_connections",
            description: "The connections a project can use: its own, its workspace's and its \
                organization's together, each marked `inherited` when it is held above the \
                project (`owner_tenant_id` says where). Each with `id` (what a project source \
                names as `connection_id`), provider (github, gitlab, kubernetes, registry, \
                research…), label, account, base URL, scope (`personal`: one person's token) \
                and whether it is the caller's.",
            input_schema: || object(json!({ "project_id": project_id() }), &["project_id"]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Custom(project_connections),
        },
        Tool {
            name: "connection_repositories",
            description: "The repositories a source-host connection reaches, as seen from the \
                project: each with `full_path`, `clone_url` and default branch -- what \
                `project_sources_set` takes. Refused for a connection that lists none (a \
                cluster, a model provider) or whose credential no longer works.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "connection_id": { "type": "string" },
                        "search": { "type": "string", "description": "Only repositories whose name has this." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }),
                    &["project_id", "connection_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Custom(connection_repositories),
        },
        Tool {
            name: "connection_providers",
            description: "The providers this deployment can make a connection to (github, \
                gitlab, kubernetes, registry, research…), each with what its form takes: \
                `sign_in` when a connection is made by signing in \
                (`connection_sign_in_start`), `pasted_key` when it takes a pasted credential \
                (`connection_create`), the credential's label and hint, the default address, \
                and who may hold one (`holder`). Constructor Research offers both, or only the \
                pasted `rk-` key where the deployment has no sign-in to it.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-connector/v1/providers"),
        },
        Tool {
            name: "connection_create",
            description: "Make a connection with a pasted credential: a provider whose \
                `pasted_key` is true (`connection_providers`). Studio checks the credential \
                with the provider before it stores anything, keeps it in its credential store \
                and never answers it. For Constructor Research the credential is the person's \
                own access key (`rk-…`, made in Research) and the connection is theirs \
                (`scope: personal`). Answers the account the credential belongs to. Ask your \
                person for the credential; do not invent one.",
            input_schema: || {
                object(
                    json!({
                        "provider": { "type": "string", "description": "From `connection_providers`, e.g. `research`." },
                        "label": { "type": "string", "description": "What the connection is called in the portal." },
                        "token": { "type": "string", "description": "The credential (for `research`: an `rk-` access key). Stored, never answered." },
                        "base_url": { "type": "string", "description": "The provider's address; absent: its default (for `research`, the deployment's Research)." },
                        "scope": { "type": "string", "enum": ["personal", "workspace", "organization"],
                            "description": "Whose it is; default `workspace`. A Research connection is `personal`." },
                        "owner_tenant_id": { "type": "string", "description": "The organization, workspace or project it is attached to; absent: the caller's own." },
                        "options": { "type": "object", "additionalProperties": { "type": "string" },
                            "description": "The provider's options, as its form names them." }
                    }),
                    &["provider", "label", "token"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/connections",
                query: &[],
            },
        },
        Tool {
            name: "connection_sign_in_start",
            description: "Start a connection made by signing in: a provider whose `sign_in` \
                is true (`connection_providers`), such as Constructor Research. Answers \
                `authorize_url`: give it to your person to open in their browser while signed \
                in to the Studio portal; they sign in there, the portal's callback page \
                finishes the connection, and it is theirs. You cannot finish it yourself. Then \
                find it with `project_connections`. Valid for ten minutes.",
            input_schema: || {
                object(
                    json!({
                        "provider": { "type": "string", "description": "From `connection_providers`, e.g. `research`." },
                        "label": { "type": "string", "description": "What the connection will be called in the portal." },
                        "base_url": { "type": "string", "description": "The provider's address; absent: its default." },
                        "scope": { "type": "string", "enum": ["personal", "workspace", "organization"],
                            "description": "Whose it is; default `personal`." },
                        "owner_tenant_id": { "type": "string", "description": "The tenant it is attached to; absent: the caller's own." },
                        "redirect_uri": { "type": "string", "description": "The portal's callback page to come back to; absent: the deployment's default." }
                    }),
                    &["provider", "label"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-connector/v1/oauth/start",
                query: &[],
            },
        },
    ]
}

fn project_connections(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let tenant = required_text(&args, "project_id")?;
        let list = api
            .get(
                "/studio-connector/v1/connections",
                &[
                    ("tenant".to_owned(), tenant),
                    ("with_ancestors".to_owned(), "true".to_owned()),
                ],
            )
            .await?;
        Ok(compact_connections(&list))
    })
}

/// What picking a connection needs; the credential's reference and the
/// provider options stay out.
fn compact_connections(list: &Value) -> Value {
    let items: Vec<Value> = list["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|c| {
            json!({
                "id": c["id"],
                "provider": c["provider"],
                "label": c["label"],
                "account": c["account"],
                "base_url": c["base_url"],
                "scope": c["scope"],
                "owner_tenant_id": c["owner_tenant_id"],
                "inherited": c["inherited"],
                "mine": c["mine"],
            })
        })
        .collect();
    json!({ "total": items.len(), "items": items })
}

fn connection_repositories(api: Api, mut args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let tenant = required_text(&args, "project_id")?;
        let mut query = vec![("tenant".to_owned(), tenant)];
        if let Some(s) = optional_text(&args, "search") {
            query.push(("search".to_owned(), s));
        }
        if let Some(n) = args.get("limit").and_then(Value::as_u64) {
            query.push(("limit".to_owned(), n.to_string()));
        }
        args.retain(|k, _| k == "connection_id");
        let (path, _) = fill_path(
            "/studio-connector/v1/connections/{connection_id}/repositories",
            args,
        )?;
        api.get(&path, &query).await
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::sdk::{Method, request_of};

    #[test]
    fn a_research_connection_is_made_with_a_pasted_key_or_a_sign_in() {
        let all = tools();
        let r = request_of(&all, "connection_providers", json!({}));
        assert_eq!(
            (r.method, r.path.as_str()),
            (Method::Get, "/studio-connector/v1/providers")
        );
        let key = json!({"provider": "research", "label": "My Research",
                         "token": "rk-synthetic", "scope": "personal"});
        let r = request_of(&all, "connection_create", key.clone());
        assert_eq!(
            (r.method, r.path.as_str()),
            (Method::Post, "/studio-connector/v1/connections")
        );
        assert!(r.query.is_empty());
        assert_eq!(r.body, key);
        let sign_in = json!({"provider": "research", "label": "My Research"});
        let r = request_of(&all, "connection_sign_in_start", sign_in.clone());
        assert_eq!(
            (r.method, r.path.as_str()),
            (Method::Post, "/studio-connector/v1/oauth/start")
        );
        assert_eq!(r.body, sign_in);
        let create = all.iter().find(|t| t.name == "connection_create").unwrap();
        assert_eq!(create.effect, Effect::Write);
        assert!(create.description.contains("never answers it"));
    }

    #[test]
    fn a_connection_is_listed_without_its_credential() {
        let list = json!({"items": [{
            "id": "c1", "provider": "github", "label": "Acme", "account": "bot",
            "base_url": "https://github.com", "scope": "tenant", "owner_tenant_id": "o",
            "secret_ref": "cred://x", "options": {"k": "v"}, "mine": false,
            "inherited": true, "created_at_epoch_secs": 1
        }]});
        let out = compact_connections(&list);
        assert_eq!(out["total"], 1);
        assert_eq!(out["items"][0]["id"], "c1");
        assert_eq!(out["items"][0]["inherited"], true);
        assert!(out["items"][0].get("secret_ref").is_none());
        assert!(out.to_string().find("cred://").is_none());
    }
}
