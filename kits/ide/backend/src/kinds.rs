//! The `studio-events` kinds the IDE kit publishes, each a row in
//! `docs/events-catalog.md`. Compiled and registered whatever the features
//! (`studio_kit_ports::events::PublishedKinds`), so the core's check of the
//! catalogue reads them whether or not the bridge gear is linked.

use studio_kit_ports::events::PublishedKinds;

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
/// (`kits/ide/bridge/protocol.json`, `events.kinds`).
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

/// The gear that publishes them.
const GEAR: &str = "studio-theia";

fn prefixed(prefix: &str, kinds: &[&str]) -> Vec<String> {
    kinds.iter().map(|k| format!("{prefix}{k}")).collect()
}

fn republished() -> Vec<String> {
    prefixed("theia.", REPUBLISHED_KINDS)
}

fn republished_v2() -> Vec<String> {
    prefixed("ide.", REPUBLISHED_KINDS_V2)
}

fn desktop_commands() -> Vec<String> {
    vec![COMMAND_SENT.to_owned()]
}

inventory::submit! {
    PublishedKinds { gear: GEAR, prefix: "theia.", kinds: republished }
}
inventory::submit! {
    PublishedKinds { gear: GEAR, prefix: "ide.", kinds: republished_v2 }
}
inventory::submit! {
    PublishedKinds { gear: GEAR, prefix: "desktop_session.", kinds: desktop_commands }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_registered_kind_starts_with_its_prefix() {
        let mine: Vec<&PublishedKinds> = studio_kit_ports::events::published_kinds()
            .filter(|p| p.gear == GEAR)
            .collect();
        assert_eq!(mine.len(), 3);
        for p in mine {
            let kinds = (p.kinds)();
            assert!(!kinds.is_empty(), "{}", p.prefix);
            for kind in kinds {
                assert!(kind.starts_with(p.prefix), "{kind} is not {}*", p.prefix);
            }
        }
    }
}
