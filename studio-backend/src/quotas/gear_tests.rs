//! The quotas kit in the composition: opt-in, requires Costs, and its gear
//! fills the admission port only while the kit runs.

use std::sync::Arc;

use serde_json::Value;
use tokio_util::sync::CancellationToken;
use toolkit::client_hub::ClientHub;
use toolkit::{Gear, GearCtx};
use uuid::Uuid;

use super::{QUOTAS_KIT, StudioQuotasGear};
use crate::admission::AdmissionPort;
use crate::composition::{Composition, kit_of, known_kits, with};

struct NoConfig;
impl toolkit::config::ConfigProvider for NoConfig {
    fn get_gear_config(&self, _gear: &str) -> Option<&Value> {
        None
    }
}

fn init_with(composition: Composition) -> bool {
    let hub = Arc::new(ClientHub::new());
    let ctx = GearCtx::new(
        "studio-quotas",
        Uuid::nil(),
        Arc::new(NoConfig),
        Arc::clone(&hub),
        CancellationToken::new(),
    );
    // `with` holds the composition for this thread, so the init runs to the
    // end inside it.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    with(composition, || {
        runtime.block_on(StudioQuotasGear::default().init(&ctx))
    })
    .unwrap();
    hub.get::<dyn AdmissionPort>().is_ok()
}

#[test]
fn the_gear_fills_the_admission_port_only_while_its_kit_runs() {
    assert!(init_with(Composition::All), "kit on: the port is filled");
    let off = Composition::Only(
        known_kits()
            .into_iter()
            .filter(|k| k != QUOTAS_KIT)
            .collect(),
    );
    assert!(!init_with(off), "kit off: the core admits everything");
}

#[test]
fn the_kit_is_opt_in_requires_costs_and_owns_its_gear() {
    use crate::kit_registry::service::{builtin_catalogue, is_opt_in_builtin};
    assert!(
        is_opt_in_builtin(QUOTAS_KIT),
        "nobody is limited until it is installed"
    );
    assert!(builtin_catalogue().iter().any(|k| k.slug == QUOTAS_KIT));
    assert_eq!(kit_of("studio-quotas"), Some(QUOTAS_KIT));
    let manifest: Value =
        serde_json::from_str(include_str!("../kit_registry/builtin/quotas.kit.json")).unwrap();
    assert_eq!(manifest["requires"], serde_json::json!(["org-costs"]));
    assert_eq!(manifest["version"], "0.1.0");
    // Studio's only, optional there (#1222: the edition's file says so).
    assert_eq!(crate::composition::kit_editions(QUOTAS_KIT), ["studio"]);
    assert!(manifest.get("editions").is_none() && manifest.get("opt_in").is_none());
}
