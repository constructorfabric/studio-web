//! The installation's API gate, as a kit's gear puts it on its router.
//!
//! An installation may let browsers reach the API only from the Construct
//! desktop app (studio-session's device gate). Every gear puts the gate on its
//! router as the last thing its `register_rest` does:
//!
//! ```ignore
//! Ok(studio_kit_ports::gate::gate_api(router))
//! ```
//!
//! Which installation has it on is the core's configuration: the core submits
//! its gate here ([`ApiGate`]), at link time. A build with no core submission
//! leaves the router as it is.

/// The core's gate, submitted once, by the core:
/// `inventory::submit! { ApiGate { gate: gate_api } }`.
pub struct ApiGate {
    /// `router` behind the installation's check when it has one on,
    /// unchanged otherwise.
    pub gate: fn(axum::Router) -> axum::Router,
}

inventory::collect!(ApiGate);

/// `router` behind the installation's API gate; unchanged in a build that
/// links no core gate.
pub fn gate_api(router: axum::Router) -> axum::Router {
    match inventory::iter::<ApiGate>.into_iter().next() {
        Some(core) => (core.gate)(router),
        None => router,
    }
}
