//! A project's dependency map as MCP tools (`studio_kit_ports::mcp`): the
//! whole map, and one node with its edges. The Dependency map kit claims them
//! (ADR-0071), so where it is not installed they answer `KIT_NOT_INSTALLED`.

use serde_json::{Value, json};

use studio_kit_ports::mcp::{Effect, Run, Tool, object};

const PROJECT: &str = "The project: the id in the portal's address of that project.";

fn project_only() -> Value {
    object(
        json!({ "project_id": { "type": "string", "description": PROJECT } }),
        &["project_id"],
    )
}

fn node() -> Value {
    object(
        json!({
            "project_id": { "type": "string", "description": PROJECT },
            "id": { "type": "string", "description": "The node's id as dependency_map names it: repo:<repo>, unit:<repo>:<dir>, chart:<repo>:<dir>, pipeline:<repo>:<file>, compose:<repo>:<file>, ci:<definition>[@<version>], infra:<kind>." }
        }),
        &["project_id", "id"],
    )
}

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "dependency_map",
            description: "A project's dependency map, read from its own repositories and \
                documents: what the project is (its first README) and an overview of it (parts, \
                how they are built and deployed, environments with manual gates, \
                infrastructure, links between repositories); its repositories; the services, \
                apps and libraries in them, each with its stack, what building it makes \
                (container image, static web bundle, package), how it is deployed (chart, \
                values, pipeline, compose, shared CI definition) and to which environments, and \
                the infrastructure it needs (PostgreSQL, Kafka, Redis, ...); and the edges: \
                contains, depends-on (package, path, FROM image, compose depends_on), \
                deployed-by, includes (pipeline to shared CI definition), uses (part to \
                infrastructure), calls (a front end or service to the service serving an API \
                it calls; inferred when matched by name only). Deterministic, read at the synced commits. Open one node with \
                dependency_map_node.",
            input_schema: project_only,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-dependency-map/v1/map"),
        },
        Tool {
            name: "dependency_map_node",
            description: "One node of a project's dependency map by its id: the node, every \
                edge at it in either direction (what it depends on, what depends on it, what \
                deploys it), and the nodes at their other ends.",
            input_schema: node,
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-dependency-map/v1/node"),
        },
    ]
}
