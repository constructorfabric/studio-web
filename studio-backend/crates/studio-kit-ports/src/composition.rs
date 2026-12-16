//! Which kits run (ADR-0079 §5), as a kit's gear asks it.
//!
//! A kit's gear says which kit it belongs to, and which API domain it serves,
//! in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::composition::KitGear { gear: "studio-vendor-code", kit: "vendor-code" }
//! }
//! inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-vendor-code") }
//! ```
//!
//! and asks [`gear_on`] / [`stands_down`] at `init` and `register_rest`. The
//! answer is the deployment's configuration, which only the core reads: the
//! core submits it here ([`Composition`]), at link time, so there is no start
//! order to get wrong. A build with no core submission has every gear on, as
//! the core itself answers before it is configured.

/// A kit's gear, as the kit's module registers it: the gear starts only
/// while its kit is switched on.
///
/// A gear more than one kit brings is registered once per kit, and starts
/// while any of them is on: studio-spec-mapping serves the Spec mapping kit's
/// plan and the Project model kit's capabilities and requirements, so it runs
/// in an edition with Project model and without Spec mapping. What a kit
/// claims of it (its tools, its write routes) still answers only while that
/// kit is on.
pub struct KitGear {
    /// The gear's name (`#[toolkit::gear(name = …)]`).
    pub gear: &'static str,
    /// The kit it belongs to, by slug.
    pub kit: &'static str,
}

inventory::collect!(KitGear);

/// A kit gear's API domain, registered in the gear's own module. The core's
/// domain registry (`api_contract`) reads every one beside its own: "new
/// domain or typo?" is asked where the kit is.
pub struct ApiDomain(pub &'static str);

inventory::collect!(ApiDomain);

/// What the core answers for a gear, submitted once, by the core:
/// `inventory::submit! { Composition { gear_on, stands_down } }`.
pub struct Composition {
    /// Whether gear `gear` starts: a core gear always, a kit's gear while any
    /// kit that brings it is switched on.
    pub gear_on: fn(&str) -> bool,
    /// [`Self::gear_on`]'s negation, said in the log when it is `true`.
    pub stands_down: fn(&str) -> bool,
}

inventory::collect!(Composition);

/// The core's answer, if this build links one.
fn core() -> Option<&'static Composition> {
    inventory::iter::<Composition>.into_iter().next()
}

/// Whether gear `gear` starts in this deployment; `true` in a build that
/// links no core answer.
pub fn gear_on(gear: &str) -> bool {
    core().is_none_or(|c| (c.gear_on)(gear))
}

/// What a kit's gear asks first at `init`: `true` when its kit is switched
/// off and the gear starts nothing. `false` in a build that links no core
/// answer.
pub fn stands_down(gear: &str) -> bool {
    core().is_some_and(|c| (c.stands_down)(gear))
}

/// The installation-wide request check a gear's routes go behind (the core's
/// `studio_session::gate_api`: a browser that is not Construct is refused
/// where the installation asks for it), submitted once, by the core.
pub struct ApiGate(pub fn(axum::Router) -> axum::Router);

inventory::collect!(ApiGate);

/// `router` behind the core's installation-wide check, as the last thing a
/// kit gear's `register_rest` does; unchanged in a build that links no core
/// answer.
pub fn gate_api(router: axum::Router) -> axum::Router {
    match inventory::iter::<ApiGate>.into_iter().next() {
        Some(ApiGate(gate)) => gate(router),
        None => router,
    }
}
