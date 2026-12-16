//! The installation-wide API gate (ADR-0079 §4), as a kit's gear puts it on
//! its routes.
//!
//! An installation may require Construct Browser for its API: a browser
//! without it is refused on every gear's routes but the exempt ones. The core
//! (studio-session) holds the rule and submits it here at link time
//! ([`ApiGate`]); a kit's gear calls [`gate_api`] as the last thing its
//! `register_rest` does, as the core's gears do. A build that links no core
//! answer leaves the router as it is.

use axum::Router;

/// The core's gate, submitted once: `inventory::submit! { ApiGate { gate } }`.
pub struct ApiGate {
    /// `router` behind the check when the installation has it on, unchanged
    /// otherwise.
    pub gate: fn(Router) -> Router,
}

inventory::collect!(ApiGate);

/// `router` behind the installation-wide check, as the core's gears are.
pub fn gate_api(router: Router) -> Router {
    match inventory::iter::<ApiGate>.into_iter().next() {
        Some(core) => (core.gate)(router),
        None => router,
    }
}
