//! The audit's MCP tools (ADR-0092 D14: a tool per route), through its
//! routes as the caller.

use serde_json::json;
use studio_kit_ports::mcp::{Effect, Run, Tool, object};

pub fn tools() -> Vec<Tool> {
    vec![Tool {
        name: "audit_status",
        description: "Whether Studio's audit keeps what its gears give it, for a platform \
            administrator: `recording` (an audit recorder is on), `store` (`ok`, `unavailable`, \
            or `none` with no database), `guaranteed` (this edition refuses a gated action whose \
            event is not kept, `AUDIT_UNAVAILABLE`), the buffer of noted events, what was kept \
            and dropped since the start, and the last write's error. Reads no event.",
        input_schema: || object(json!({}), &[]),
        effect: Effect::Read,
        experimental: true,
        run: Run::Get("/studio-audit/v1/status"),
    }]
}
