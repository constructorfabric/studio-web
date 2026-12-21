//! The `studio-events` kinds the IDE kit publishes, each a row in
//! `docs/events-catalog.md`. Compiled whatever the features, so the core's
//! check of the catalogue (`api_contract::events`) reads them whether or not
//! the bridge gear is linked.

/// The forwarded kinds `sink::StudioEventsSink` republishes from a v1
/// bridge, as `theia.<kind>`.
///
/// A kind the bridge sends that is not here is traced and dropped: a consumer
/// may rely only on what the catalogue lists, so a new one is added here and
/// there in the same PR, not discovered on the stream.
pub const REPUBLISHED_KINDS: &[&str] = &[
    "operation",
    "audit",
    "repositories-changed",
    "workspace-snapshot-changed",
    "workspace-activity",
];

/// The kinds it republishes from a v2 bridge, as `ide.<kind>`: the v1 kinds
/// and `open-artifact`, an IDE asking the portal to open something
/// (`ide-bridge/protocol.json`, `events.kinds`).
pub const REPUBLISHED_KINDS_V2: &[&str] = &[
    "operation",
    "audit",
    "repositories-changed",
    "workspace-snapshot-changed",
    "workspace-activity",
    "open-artifact",
];

/// The kind a desktop session's command goes out as (`commands`).
pub const COMMAND_SENT: &str = "desktop_session.command_sent";
