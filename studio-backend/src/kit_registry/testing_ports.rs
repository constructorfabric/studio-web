//! What the fake kits' crates would register through the ports
//! (`studio_kit_ports`), linked into the core's tests in their place: the
//! core's tests link no kit's crate (`docs/design/core-names-no-kit.md`
//! §3.1), so a test of the core that needs a kit's gear, a document it holds
//! or a privilege it declares reads these.
//!
//! A registration is the whole test process's, as a linked kit's is: each
//! here belongs to a fake kit of the standard set ([`super::FakeKitSet`]),
//! under its gear, so it means nothing to a test that does not ask about
//! that kit. The kit gears are the standard set's, as `fake_kits` hands them
//! to the composition switch.

use studio_kit_ports::access::{GearHeldMetadata, PlatformPrivilege, Privilege, SeededRole};
use studio_kit_ports::composition::KitGear;

use super::{BOARD, BOARD_GEAR, GLASS, GLASS_GEAR, GUARD, GUARD_GEAR, NOTES, NOTES_GEAR, SHARED};

// The kit gears, as the standard set gives them to the composition switch.
inventory::submit! { KitGear { gear: NOTES_GEAR, kit: NOTES } }
inventory::submit! { KitGear { gear: NOTES_GEAR, kit: SHARED } }
inventory::submit! { KitGear { gear: BOARD_GEAR, kit: BOARD } }
inventory::submit! { KitGear { gear: GLASS_GEAR, kit: GLASS } }
inventory::submit! { KitGear { gear: GUARD_GEAR, kit: GUARD } }

/// A tenant-metadata document [`NOTES_GEAR`] alone writes: the kits' records
/// keep it for that gear.
const NOTES_SETTINGS: &str = "gts.cf.core.am.tenant_metadata.v1~cf.studio.fx_notes.settings.v1~";

inventory::submit! { GearHeldMetadata { gear: NOTES_GEAR, type_ids: &[NOTES_SETTINGS] } }

/// The kind of the platform's approval queue [`BOARD`]'s curators answer.
const BOARD_REQUEST: &str = "fx-board-publication";

inventory::submit! {
    PlatformPrivilege {
        kit: BOARD,
        id: "fx_board.curate",
        answers: &[BOARD_REQUEST],
        label: "Answer the boards' publication requests",
    }
}

/// A privilege [`NOTES`] declares, which the seeded editor holds.
const NOTES_WRITE: &str = "fx_note.write";

inventory::submit! {
    Privilege {
        kit: NOTES,
        id: NOTES_WRITE,
        order: 5000,
        roles: &[SeededRole::Admin, SeededRole::Editor],
        group: "Notes",
        label: "Write notes",
    }
}
