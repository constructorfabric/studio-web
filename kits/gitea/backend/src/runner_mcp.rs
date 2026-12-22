//! ADR-0090 runner tools use the same authenticated routes as the portal.
use serde_json::json;

use studio_kit_ports::mcp::{Effect, Run, Tool, object};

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
    ]
}

#[test]
fn runner_tools_keep_their_public_names_and_routes() {
    let tools = tools();
    assert_eq!(
        tools.iter().map(|t| t.name).collect::<Vec<_>>(),
        [
            "ci_runner_status",
            "ci_runner_provision",
            "ci_runner_remove"
        ]
    );
    assert!(matches!(tools[0].run, Run::Get("/studio-gitea/v1/runners")));
    assert!(matches!(
        tools[1].run,
        Run::Post {
            path: "/studio-gitea/v1/runners",
            query: ["organization_id"]
        }
    ));
    assert!(matches!(
        tools[2].run,
        Run::Delete("/studio-gitea/v1/runners")
    ));
}
