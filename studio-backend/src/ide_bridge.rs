//! The IDE a workspace has open, as the core reaches it (ADR-0079).
//!
//! studio-notify shows a message in a workspace's IDE, and studio-kits asks it
//! which repositories it has and installs a kit into one. Neither names the
//! gear that talks to the IDE: the IDE kit's gear registers an [`IdeBridge`]
//! in the `ClientHub` when it is wired, and its crate declares the gear
//! (`studio_kit_ports::ide::IdeBridgeGear`) wherever it is compiled in. A
//! deployment without it has none. Every error the bridge returns is already a
//! sentence for the caller.

// The port's types are `studio_kit_ports::ide`, which the IDE kit's crate
// names; re-exported here, where the core always named them.
pub use studio_kit_ports::ide::{EditorNote, IdeBridge, IdeKitFile, IdeKitInstall};
// What only a test double of the bridge names.
#[cfg(test)]
pub use studio_kit_ports::ide::{IdeKitInstalled, IdeRepository, IdeStatus};

/// Why there is no bridge to reach, in the words each caller used before the
/// port: a build that links no gear filling the port cannot grow one, a
/// deployment that switched it off can.
pub fn compiled_in() -> bool {
    studio_kit_ports::ide::bridge_linked()
}
