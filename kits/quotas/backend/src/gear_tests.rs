//! The Limits kit's gear: it fills the admission port only while its kit
//! runs; its manifest requires Costs, and the gear is the kit's.

use std::cell::Cell;
use std::sync::Arc;

use serde_json::Value;
use studio_kit_ports::admission::AdmissionPort;
use studio_kit_ports::composition::{self, KitGear};
use tokio_util::sync::CancellationToken;
use toolkit::client_hub::ClientHub;
use toolkit::{Gear, GearCtx};
use uuid::Uuid;

use super::{GEAR, QUOTAS_KIT, StudioQuotasGear};

thread_local! {
    /// Whether this thread's deployment switched the kit off.
    static KIT_OFF: Cell<bool> = const { Cell::new(false) };
}

fn off() -> bool {
    KIT_OFF.with(Cell::get)
}
fn gear_on(gear: &str) -> bool {
    !stands_down(gear)
}
fn stands_down(gear: &str) -> bool {
    gear == GEAR && off()
}
fn kit_on(slug: &str) -> bool {
    !(slug == QUOTAS_KIT && off())
}
fn guaranteed(_word: &str) -> bool {
    false
}

// This test binary links no core, so it answers the composition itself: as
// a build without the core does (everything on), but with the kit switched
// off on a thread that asks for it.
inventory::submit! {
    composition::Composition {
        gear_on,
        stands_down,
        kit_on,
        guaranteed,
    }
}

struct NoConfig;
impl toolkit::config::ConfigProvider for NoConfig {
    fn get_gear_config(&self, _gear: &str) -> Option<&Value> {
        None
    }
}

fn init_with(kit_off: bool) -> bool {
    let hub = Arc::new(ClientHub::new());
    let ctx = GearCtx::new(
        GEAR,
        Uuid::nil(),
        Arc::new(NoConfig),
        Arc::clone(&hub),
        CancellationToken::new(),
    );
    // The switch is this thread's, so the init runs to the end on it.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    KIT_OFF.with(|k| k.set(kit_off));
    let started = runtime.block_on(StudioQuotasGear::default().init(&ctx));
    KIT_OFF.with(|k| k.set(false));
    started.unwrap();
    hub.get::<dyn AdmissionPort>().is_ok()
}

#[test]
fn the_gear_fills_the_admission_port_only_while_its_kit_runs() {
    assert!(init_with(false), "kit on: the port is filled");
    assert!(!init_with(true), "kit off: the core admits everything");
}

#[test]
fn the_kit_requires_costs_and_owns_its_gear() {
    let manifest: Value = serde_json::from_str(include_str!("../../kit.json")).unwrap();
    assert_eq!(manifest["slug"], QUOTAS_KIT);
    assert_eq!(manifest["requires"], serde_json::json!(["org-costs"]));
    assert_eq!(manifest["version"], "0.1.0");
    // Opt-in, and Studio's only: the edition's file says so, not the
    // manifest.
    assert!(manifest.get("editions").is_none() && manifest.get("opt_in").is_none());
    // Its gear's MCP tools are the kit's, claimed in its manifest.
    let served: Vec<&str> = super::mcp::tools().iter().map(|t| t.name).collect();
    assert_eq!(
        manifest["gears"],
        serde_json::json!([{"gear": GEAR, "mcp_tools": served}])
    );
    let listed: Vec<&str> = manifest["mcp_tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(listed, served);
    let kits: Vec<&str> = inventory::iter::<KitGear>
        .into_iter()
        .filter(|g| g.gear == GEAR)
        .map(|g| g.kit)
        .collect();
    assert_eq!(kits, [QUOTAS_KIT]);
}
