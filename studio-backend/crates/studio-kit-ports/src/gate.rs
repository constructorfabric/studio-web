//! The installation's trusted-device gate on a gear's API, as a kit's gear
//! puts it on its router.
//!
//! Where the installation requires its own desktop browser everywhere, the
//! core refuses an API call from any other browser. A kit's gear puts the
//! same check on its router as the last thing its `register_rest` does:
//! `Ok(studio_kit_ports::gate::gate_api(router))`. The check is the core's
//! (studio-session), submitted here once ([`ApiGate`]); a build that links
//! no core leaves the router as it is.

/// The core's gate, submitted once, by the core:
/// `inventory::submit! { ApiGate { gate } }`.
pub struct ApiGate {
    /// `router` behind the check when the installation has it on.
    pub gate: fn(axum::Router) -> axum::Router,
}

inventory::collect!(ApiGate);

/// `router` behind the installation's trusted-device check when it has it on,
/// unchanged otherwise.
pub fn gate_api(router: axum::Router) -> axum::Router {
    match inventory::iter::<ApiGate>.into_iter().next() {
        Some(core) => (core.gate)(router),
        None => router,
    }
}
