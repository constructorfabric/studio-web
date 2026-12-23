//! The GTS documents a kit's gear registers, contributed to the assembly's
//! offline inventory (ADR-0079 §4): `studio-backend gts-types` prints them
//! and the core's tests check them without a registry, so a malformed type
//! fails a pull request instead of a boot.
//!
//! A gear submits its set in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::gts_inventory::GtsSchemas {
//!         gear: "studio-reports",
//!         schemas: gts::inventory_entries,
//!     }
//! }
//! ```
//!
//! Moved from the core's `gts_inventory`, which re-exports each item and
//! collects the sets.

use serde_json::{Value, json};

/// The platform types-registry -- the catalog every gear registers into at
/// `init`.
pub const TYPES_REGISTRY: &str = "types-registry";

/// The graph-storage ontology -- a second document set for the same logical
/// types, each deriving from one of the graph families.
pub const GRAPH_STORAGE: &str = "graph-storage";

/// What a refused registration does to the boot: it fails.
pub const BOOT_FAILS: &str = "boot_fails";
/// What a refused registration does to the boot: a warning, and the gear
/// goes on without the type.
pub const WARN_AND_CONTINUE: &str = "warn_and_continue";

/// The documents a kit's gear registers, contributed to the inventory.
/// `schemas` answers [`entry`] values.
pub struct GtsSchemas {
    /// The gear that registers them (each entry names it too).
    pub gear: &'static str,
    pub schemas: fn() -> Vec<Value>,
}

inventory::collect!(GtsSchemas);

/// Every contributed set.
pub fn sets() -> impl Iterator<Item = &'static GtsSchemas> {
    inventory::iter::<GtsSchemas>.into_iter()
}

/// One registered document, as the inventory records it.
pub fn entry(registry: &str, gear: &str, on_refusal: &str, schema: Value) -> Value {
    let type_id = schema
        .get("$id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim_start_matches("gts://")
        .to_owned();
    json!({
        "registry": registry,
        "gear": gear,
        "type_id": type_id,
        "on_refusal": on_refusal,
        "schema": schema,
    })
}

/// A type a kit's gear names but the deployment profile declares, rather
/// than a schema the gear registers: the core lists it with the types the
/// profile must declare. Moved from the core's `gts_inventory` (which
/// re-exports it), #1201.
pub struct ProfileDeclaredType {
    pub gear: &'static str,
    pub type_id: &'static str,
}

inventory::collect!(ProfileDeclaredType);
