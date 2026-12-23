//! ADR-0090 runner tools use the same authenticated routes as the portal:
//! an organization's runner (§8), and the settings every runner is
//! provisioned with (§5), which a platform administrator sets here or in
//! Admin › Git spaces.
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
        Tool {
            name: "ci_runner_settings",
            description: "Read the cluster and images organizations' Gitea Actions runners are \
                provisioned with, a platform administrator only. `source` says where \
                provisioning reads them now: `stored` (set with ci_runner_settings_set; they \
                win), `environment` (the deployment's variables, while nothing is stored) or \
                `none`. The cluster's token is never answered: `token_set` says whether one \
                is kept.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-gitea/v1/runner-settings"),
        },
        Tool {
            name: "ci_runner_settings_set",
            description: "Store the cluster and images every organization's Gitea Actions runner \
                is provisioned with, a platform administrator only: the cluster's https API \
                server, its PEM CA, the bootstrap deployer's token (write-only: omit it to keep \
                the kept one; required the first time) and the runner and job images pinned by \
                digest. A cluster administrator applies the bootstrap policy and gives the \
                token. Stored settings win over the deployment's variables from the next \
                ci_runner_provision on. Ask your person first.",
            input_schema: || {
                object(
                    json!({
                        "cluster_url": { "type": "string", "description": "The cluster's API server, https://" },
                        "cluster_ca": { "type": "string", "description": "The cluster's CA, PEM" },
                        "cluster_token": { "type": "string", "description": "The bootstrap deployer's token; omit to keep the kept one" },
                        "runner_image": { "type": "string", "description": "The Gitea runner's image, <image>@sha256:<digest>" },
                        "job_image": { "type": "string", "description": "The job pods' image, <image>@sha256:<digest>" }
                    }),
                    &["cluster_url", "cluster_ca", "runner_image", "job_image"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-gitea/v1/runner-settings",
                query: &[],
            },
        },
        Tool {
            name: "ci_runner_settings_clear",
            description: "Clear the stored runner settings and the runner cluster's token, a \
                platform administrator only: the deployment's variables count again from the \
                next ci_runner_provision on; runners already provisioned keep running. Fails \
                when nothing is stored. Ask your person first.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-gitea/v1/runner-settings"),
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
            "ci_runner_remove",
            "ci_runner_settings",
            "ci_runner_settings_set",
            "ci_runner_settings_clear"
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
    assert!(matches!(
        tools[3].run,
        Run::Get("/studio-gitea/v1/runner-settings")
    ));
    assert!(matches!(
        tools[4].run,
        Run::Put {
            path: "/studio-gitea/v1/runner-settings",
            query: []
        }
    ));
    assert!(matches!(
        tools[5].run,
        Run::Delete("/studio-gitea/v1/runner-settings")
    ));
}

/// The settings' token is the agent's to give, never to read back: the read
/// takes nothing, and the token is the one setting the write may leave out.
#[test]
fn the_runner_settings_token_is_write_only() {
    let tools = tools();
    let read = (tools[3].input_schema)();
    assert_eq!(read["properties"], json!({}));
    let set = (tools[4].input_schema)();
    assert!(set["properties"]["cluster_token"].is_object());
    let required: Vec<&str> = set["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(!required.contains(&"cluster_token"));
    assert!(tools[4].experimental && tools[5].experimental);
}
