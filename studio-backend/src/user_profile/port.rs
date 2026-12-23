//! The core's Inbox port (ADR-0079 §4): what waits on a person is read from
//! the kits' sources, and studio-user only collects them.
//!
//! Two registrations, one per reader:
//!
//! - [`InboxSource`] — a source of `GET /studio-user/v1/me/inbox` a kit's
//!   gear reads itself, per workspace, as the person. It says its id, what
//!   its items are and the events that move it (`moves_on`), so the core
//!   names no kit's source. Its kit lists it in its `kit.json` as a
//!   `studio` source with the same id; the Inbox reads it only while that
//!   kit applies to the organization.
//! - [`InboxToolSource`] — a kind of item of the MCP `inbox` tool, with what
//!   its items are and the tool to call to act on it.
//!
//! A kit's gear submits either in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::inbox::InboxSource {
//!         id: "approvals",
//!         gear: "studio-acme",
//!         describes: "approvals waiting for your answer",
//!         moves_on: Some("approval"),
//!         order: 10,
//!         first_at_equal_due: true,
//!         read: read_approvals,
//!         items: approval_items,
//!     }
//! }
//! ```
//!
//! The kits' declarative sources (`query`, `endpoint` in `kit.json`) need no
//! code and are not registered here.

pub use crate::mcp::sdk::Api;

/// A source of the Inbox a kit's gear reads itself, and what it reads: the
/// ports' (`studio_kit_ports::inbox`), where a kit's crate submits its own
/// (#1201).
pub use studio_kit_ports::inbox::{InboxSource, WorkspaceRows};

/// Every registered source, lowest `order` first, then by id.
pub fn sources() -> Vec<&'static InboxSource> {
    let mut out: Vec<&'static InboxSource> = inventory::iter::<InboxSource>
        .into_iter()
        .filter(|s| crate::composition::contributes(s.gear))
        .collect();
    out.sort_by_key(|s| (s.order, s.id));
    out
}

/// The subject types whose events move a registered source, each once.
pub fn moved_on() -> std::collections::BTreeSet<&'static str> {
    studio_kit_ports::inbox::sources()
        .filter_map(|s| s.moves_on)
        .collect()
}

/// Whether an item of `source` comes first at an equal due date.
pub fn first_at_equal_due(source: &str) -> bool {
    inventory::iter::<InboxSource>
        .into_iter()
        .any(|s| s.id == source && s.first_at_equal_due)
}

/// The MCP `inbox` tool's kinds of item, their scope and the helpers a kind
/// reads with: the ports' (`studio_kit_ports::inbox`), where a kit's crate
/// submits its own (#1201).
pub use studio_kit_ports::inbox::{
    InboxScope, InboxToolSource, ToolItemsFuture, list_or_none, text,
};

/// Every registered kind, lowest `order` first, then by kind.
pub fn tool_sources() -> Vec<&'static InboxToolSource> {
    let mut out: Vec<&'static InboxToolSource> = studio_kit_ports::inbox::tool_sources()
        .filter(|s| crate::composition::contributes(s.gear))
        .collect();
    out.sort_by_key(|s| (s.order, s.kind));
    out
}

// ADR-0081: what studio-user answers about the platform's roles, its grants to
// an organization and the terms a person has yet to accept. Resolved in the
// ClientHub under `IDENTITY_INSTANCE_ID`.
pub use super::platform_access::PlatformAccessPort;
