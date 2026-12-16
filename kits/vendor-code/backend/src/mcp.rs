//! The project share as MCP tools (`studio_kit_ports::mcp`, ADR-0086 "Every
//! step through MCP"): one tool per route of `share_rest`, each calling the
//! route as the agent's person, so each is allowed exactly where the route
//! allows it. Registered with the gear's set, so a deployment without the
//! Vendor code kit lists none of them.

use serde_json::{Value, json};

use studio_kit_ports::mcp::{Effect, Run, Tool, object};

const SHARE: &str =
    "The project share's id, as project_share_start or project_share_list answered it.";
const ORG: &str = "The organization you act in, when it is not your home organization.";

fn parts_schema() -> Value {
    json!({
        "type": "array",
        "description": "The parts the share's versions copy: a repository each \
            ({kind: repository, repository: {connection_id, full_path, git_ref?, name?, target?}}), \
            and {kind: specifications} or {kind: dependency-map} (the map only where the \
            dependency-map kit is installed for the project). `target` \
            ({tenant, connection_id, repository}) is where a repository goes while the company \
            organization has no Git space.",
        "items": {
            "type": "object",
            "properties": {
                "kind": { "type": "string", "enum": ["repository", "specifications", "dependency-map"] },
                "repository": { "type": "object" }
            },
            "required": ["kind"]
        }
    })
}

fn start() -> Value {
    object(
        json!({
            "project_id": { "type": "string", "description": "The vendor's project; its organization must be a vendor." },
            "company_organization_id": { "type": "string", "description": "The company: another organization of this installation." },
            "parts": parts_schema()
        }),
        &["project_id", "company_organization_id", "parts"],
    )
}

fn list() -> Value {
    object(
        json!({
            "project_id": { "type": "string", "description": "One project's shares." },
            "organization_id": { "type": "string", "description": ORG },
            "limit": { "type": "integer", "description": "At most this many (default 50, at most 200)." }
        }),
        &[],
    )
}

fn one() -> Value {
    object(
        json!({
            "share_id": { "type": "string", "description": SHARE },
            "organization_id": { "type": "string", "description": ORG }
        }),
        &["share_id"],
    )
}

fn select() -> Value {
    object(
        json!({
            "share_id": { "type": "string", "description": SHARE },
            "organization_id": { "type": "string", "description": ORG },
            "parts": parts_schema()
        }),
        &["share_id", "parts"],
    )
}

fn invitations() -> Value {
    object(
        json!({
            "organization_id": { "type": "string", "description": "The company organization; your home when absent." }
        }),
        &[],
    )
}

const Q: &[&str] = &["organization_id"];

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "project_share_start",
            description: "Share a vendor organization's project with a company organization \
                (ADR-0086): choose its parts (repositories, specifications, the dependency map). \
                The share starts invited; the company's owners find the invitation in their \
                Inbox. Nothing is copied until project_share_publish. Refused NOT_A_VENDOR when \
                the project's organization is not a vendor.",
            input_schema: start,
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-vendor-code/v1/shares",
                query: &[],
            },
        },
        Tool {
            name: "project_share_list",
            description: "The project shares a vendor organization gives (or one project's): \
                each share's company, state (invited, accepted, declined, revoked), selection \
                and newest published version.",
            input_schema: list,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-vendor-code/v1/shares"),
        },
        Tool {
            name: "project_share_get",
            description: "One project share, from the vendor's side or, for a company's owner, \
                the company's (the vendor, the project's name and the parts' kinds).",
            input_schema: one,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-vendor-code/v1/shares/{share_id}"),
        },
        Tool {
            name: "project_share_select",
            description: "Change what a share's next version copies. The change reaches the \
                company only with the next project_share_publish; published versions keep what \
                they copied.",
            input_schema: select,
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-vendor-code/v1/shares/{share_id}/parts",
                query: Q,
            },
        },
        Tool {
            name: "project_share_publish",
            description: "Publish a share's next version: artifacts frozen now, each repository \
                copied by a snapshot run into the company's Git space. Answers the version \
                publishing; follow it with project_share_versions until it is published or \
                failed.",
            input_schema: one,
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-vendor-code/v1/shares/{share_id}/versions",
                query: Q,
            },
        },
        Tool {
            name: "project_share_versions",
            description: "A share's versions, newest first: each one's state and, per part, \
                what it copied (the vendor's commit and the company's snapshot commit for a \
                repository, the frozen copy's id and hash for an artifact).",
            input_schema: one,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-vendor-code/v1/shares/{share_id}/versions"),
        },
        Tool {
            name: "project_share_revoke",
            description: "Revoke a project share: no version is published after, and a pending \
                invitation leaves the company's Inbox. What the company received stays with it.",
            input_schema: one,
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Post {
                path: "/studio-vendor-code/v1/shares/{share_id}/revoke",
                query: Q,
            },
        },
        Tool {
            name: "project_share_invitations",
            description: "The project shares a company organization received: invitations \
                waiting for its owner's answer and the shares it answered. Its owners' only.",
            input_schema: invitations,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-vendor-code/v1/share-invitations"),
        },
        Tool {
            name: "project_share_accept",
            description: "Accept a vendor's project share, as an owner of the company \
                organization (refused NOT_AN_OWNER otherwise).",
            input_schema: one,
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-vendor-code/v1/shares/{share_id}/accept",
                query: Q,
            },
        },
        Tool {
            name: "project_share_decline",
            description: "Decline a vendor's project share, as an owner of the company \
                organization. A declined share stays declined; the vendor may start a new one.",
            input_schema: one,
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Post {
                path: "/studio-vendor-code/v1/shares/{share_id}/decline",
                query: Q,
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_kit_ports::mcp::{Method, Request, request};

    fn request_of(tools: &[Tool], name: &str, args: Value) -> Request {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        request(&tool.run, args.as_object().cloned().unwrap_or_default()).unwrap()
    }

    #[test]
    fn each_tool_calls_its_route_with_the_share_in_the_path() {
        let all = tools();
        let r = request_of(
            &all,
            "project_share_publish",
            json!({ "share_id": "s1", "organization_id": "o1" }),
        );
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/studio-vendor-code/v1/shares/s1/versions");
        assert_eq!(r.query, [("organization_id".to_owned(), "o1".to_owned())]);
        let r = request_of(
            &all,
            "project_share_start",
            json!({ "project_id": "p", "company_organization_id": "c", "parts": [{ "kind": "specifications" }] }),
        );
        assert_eq!(r.path, "/studio-vendor-code/v1/shares");
        assert_eq!(r.body["parts"][0]["kind"], "specifications");
        for t in &all {
            assert!(t.name.starts_with("project_share_"), "{}", t.name);
            if t.effect != Effect::Read {
                assert!(t.experimental, "{}", t.name);
            }
        }
    }
}
