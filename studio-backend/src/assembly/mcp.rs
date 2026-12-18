//! What is deployed, as an MCP tool (`crate::mcp`): the same read as the
//! portal's About this Studio, through the route, as the caller.

use serde_json::json;

use crate::mcp::sdk::{Effect, Run, Tool, object};

pub fn tools() -> Vec<Tool> {
    vec![Tool {
        name: "studio_versions",
        description: "Which build of Studio runs here, for a bug report: the backend's commit, \
            branch or tag, build time, version and cargo features; the Helm chart that deployed \
            it (version, app version, release revision; null without one); the `edition` and \
            the `kits` that run, each with its kit.json version and level; the `images` the \
            deployment runs (backend, frontend, keycloak, and `session`, the IDE image a session \
            starts from, with its runtime), each as name, tag and digest without the registry \
            host; and the platform release the backend was built against (`upstreams`: \
            gears-rust, toolkit, gearbox). The portal's own build is its `/version.json`.",
        input_schema: || object(json!({}), &[]),
        effect: Effect::Read,
        experimental: false,
        run: Run::Get("/studio-assembly/v1/versions"),
    }]
}
