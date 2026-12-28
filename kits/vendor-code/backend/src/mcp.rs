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

fn accept() -> Value {
    object(
        json!({
            "share_id": { "type": "string", "description": SHARE },
            "organization_id": { "type": "string", "description": ORG },
            "workspace_id": { "type": "string", "description": "Put the company's project in this workspace of the company (one of project_share_workspace's `workspaces`) instead of the vendor's." },
            "workspace_name": { "type": "string", "description": "Put it in the company's workspace of this name, made and marked as the vendor's when there is none. Not with workspace_id." }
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

fn models() -> Value {
    object(
        json!({
            "share_id": { "type": "string", "description": SHARE },
            "organization_id": { "type": "string", "description": ORG },
            "models": {
                "type": ["array", "null"],
                "items": { "type": "string" },
                "description": "Models (`claude-sonnet-4-5`), prefixes (`claude-*`) or a provider's \
                    models (`anthropic/claude-*`). null drops the list."
            }
        }),
        &["share_id", "models"],
    )
}

fn runtime_paths() -> Value {
    object(
        json!({
            "share_id": { "type": "string", "description": SHARE },
            "organization_id": { "type": "string", "description": ORG },
            "runtime_paths": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Globs on repository paths (`public/*`, `*/static/*`) of the \
                    vendor's files that ship as they are in a running product. Empty for none."
            }
        }),
        &["share_id", "runtime_paths"],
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

fn plan() -> Value {
    object(
        json!({
            "project_id": { "type": "string", "description": "The vendor's project; its organization must be a vendor." },
            "company_organization_id": { "type": "string", "description": "The company: another organization of this installation." }
        }),
        &["project_id", "company_organization_id"],
    )
}

fn share_project() -> Value {
    object(
        json!({
            "project_id": { "type": "string", "description": "The vendor's project: every repository of its Sources is shared." },
            "company_organization_id": { "type": "string", "description": "The company: another organization of this installation." },
            "repositories": {
                "type": "array",
                "description": "Only the rows you change from project_share_plan's proposal: \
                    {full_path (the vendor's repository), name? (one path segment in the company's \
                    Git space), git_ref?}. Every other repository of the project is shared as proposed.",
                "items": {
                    "type": "object",
                    "properties": {
                        "full_path": { "type": "string" },
                        "name": { "type": "string" },
                        "git_ref": { "type": "string" }
                    },
                    "required": ["full_path"]
                }
            },
            "artifacts": {
                "type": "array",
                "description": "Artifact parts beside the repositories, from project_share_plan's `offered`.",
                "items": { "type": "string", "enum": ["specifications", "dependency-map"] }
            },
            "private": { "type": "boolean", "description": "A company repository the share makes is private (default yes)." },
            "product_name": { "type": "string", "description": "The product's name in the snapshots' commit subject; the project's name when absent." }
        }),
        &["project_id", "company_organization_id"],
    )
}

const Q: &[&str] = &["organization_id"];

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "project_share_plan",
            description: "What sharing a vendor's whole project with a company proposes \
                (ADR-0086 Amendment 1): a row per repository of the project's Sources with the \
                company repository it goes to (`<space owner>/<name>`, the name its last segment, \
                flattened where two collide; the live share's names kept), the company's Git \
                space, the live share with that company if any, and the artifact parts offered. \
                Read it before project_share_project, and show the rows to the person.",
            input_schema: plan,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-vendor-code/v1/share-plan"),
        },
        Tool {
            name: "project_share_project",
            description: "Share a vendor's whole project with a company organization, or share \
                it again (ADR-0086 Amendment 1): every repository of the project goes into the \
                company's Git space as one version, a snapshot run per repository; a repository \
                added to the project since joins. Pass only the rows you rename. The share starts \
                invited when there is none; once the company's owner accepts (project_share_accept) \
                and a version is published, the company's \"Work on vendor code\" project is made \
                with the same repositories in the same order. Follow the version with \
                project_share_versions. A company repository that holds anything but a snapshot \
                of the same vendor repository is not written: its row fails TARGET_TAKEN; rename \
                it and share again. Writes into the company's Git space: say what you share first.",
            input_schema: share_project,
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-vendor-code/v1/project-shares",
                query: &[],
            },
        },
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
            name: "project_share_models",
            description: "Set, as the vendor, the models a share's code may be sent to. A model \
                request from the company's workspace of the share is refused \
                (MODEL_NOT_APPROVED) for any other model; null takes the installation's default \
                again, an empty list allows none.",
            input_schema: models,
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-vendor-code/v1/shares/{share_id}/models",
                query: Q,
            },
        },
        Tool {
            name: "project_share_runtime_paths",
            description: "Set, as the vendor, which of its files a share's copies may ship as \
                they are in a company's running product (static assets, public/*), as globs on \
                repository paths. Under build protection a company's image carrying any other \
                copy of the vendor's files is refused; the company cannot widen the list.",
            input_schema: runtime_paths,
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-vendor-code/v1/shares/{share_id}/runtime-paths",
                query: Q,
            },
        },
        Tool {
            name: "project_share_company_models",
            description: "Narrow, as an owner of the company, the models a received share's code \
                may be sent to: a model must be on the vendor's list and on this one, so this \
                takes models away and never adds one. null drops the narrowing.",
            input_schema: models,
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-vendor-code/v1/shares/{share_id}/company-models",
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
            name: "project_share_workspace",
            description: "Where a vendor share's company project would go if accepted now \
                (ADR-0086 Amendment 3): the vendor's workspace in the company when it has one \
                (`workspace`, found by the vendor's mark, else by the default name), the name a \
                new one gets (`default_name`, `<vendor> — projects`) and the company's \
                `workspaces`. Its owners' only. Read it before project_share_accept and say \
                where the project goes.",
            input_schema: one,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-vendor-code/v1/shares/{share_id}/workspace"),
        },
        Tool {
            name: "project_share_accept",
            description: "Accept a vendor's project share, as an owner of the company \
                organization (refused NOT_AN_OWNER otherwise). The company's \"Work on vendor \
                code\" project goes to the vendor's workspace in the company, made as \
                `<vendor> — projects` when there is none (project_share_workspace says which); \
                pass workspace_id for another workspace of the company, or workspace_name for \
                one by that name. The answer says the `workspace` (and whether it was \
                `created`), `linked_project_id` once the project is asked for, and \
                `project_error` when it could not be made now.",
            input_schema: accept,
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
        let r = request_of(
            &all,
            "project_share_plan",
            json!({ "project_id": "p", "company_organization_id": "c" }),
        );
        assert_eq!(r.method, Method::Get);
        assert_eq!(r.path, "/studio-vendor-code/v1/share-plan");
        assert!(r.query.contains(&("project_id".to_owned(), "p".to_owned())));
        assert!(
            r.query
                .contains(&("company_organization_id".to_owned(), "c".to_owned()))
        );
        let r = request_of(
            &all,
            "project_share_project",
            json!({
                "project_id": "p",
                "company_organization_id": "c",
                "repositories": [{ "full_path": "acme/web", "name": "storefront" }],
                "private": false
            }),
        );
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/studio-vendor-code/v1/project-shares");
        assert_eq!(r.body["repositories"][0]["name"], "storefront");
        assert_eq!(r.body["private"], false);
        assert!(r.query.is_empty());
        let r = request_of(
            &all,
            "project_share_accept",
            json!({ "share_id": "s1", "organization_id": "o1", "workspace_name": "Acme — projects" }),
        );
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/studio-vendor-code/v1/shares/s1/accept");
        assert_eq!(r.query, [("organization_id".to_owned(), "o1".to_owned())]);
        assert_eq!(r.body["workspace_name"], "Acme — projects");
        let r = request_of(
            &all,
            "project_share_workspace",
            json!({ "share_id": "s1", "organization_id": "o1" }),
        );
        assert_eq!(r.method, Method::Get);
        assert_eq!(r.path, "/studio-vendor-code/v1/shares/s1/workspace");
        assert_eq!(r.query, [("organization_id".to_owned(), "o1".to_owned())]);
        let r = request_of(
            &all,
            "project_share_company_models",
            json!({ "share_id": "s1", "models": ["claude-*"] }),
        );
        assert_eq!(r.method, Method::Put);
        assert_eq!(r.path, "/studio-vendor-code/v1/shares/s1/company-models");
        assert_eq!(r.body["models"][0], "claude-*");
        assert!(!r.body.as_object().unwrap().contains_key("share_id"));
        for t in &all {
            assert!(t.name.starts_with("project_share_"), "{}", t.name);
            if t.effect != Effect::Read {
                assert!(t.experimental, "{}", t.name);
            }
        }
    }
}
