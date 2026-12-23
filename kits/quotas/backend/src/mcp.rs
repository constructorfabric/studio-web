//! The Limits kit's MCP tool (ADR-0085 §9), through its route as the caller.

use serde_json::json;
use studio_kit_ports::mcp::{Effect, Run, Tool, object};

pub fn tools() -> Vec<Tool> {
    vec![Tool {
        name: "organization_limits",
        description: "An organization's limits and their use (ADR-0085): one entry per resource \
            a limit is set on -- `studio.sessions.running`, the IDE sessions running at once -- \
            with the tightest `limit` and how much is `used`. `applies` says whether the Limits \
            kit is installed for the organization, `enforced` whether this deployment counts at \
            all; an empty list with both true means no limit is set (unlimited). At a limit a \
            creation is refused with 429 `ORGANIZATION_LIMIT_EXHAUSTED`; 503 \
            `ORGANIZATION_LIMITS_UNAVAILABLE` when quota-enforcement cannot answer. Limits are \
            set by the platform administrator in quota-enforcement.",
        input_schema: || {
            object(
                json!({ "organization_id": { "type": "string", "format": "uuid" } }),
                &["organization_id"],
            )
        },
        effect: Effect::Read,
        experimental: true,
        run: Run::Get("/studio-quotas/v1/limits"),
    }]
}
