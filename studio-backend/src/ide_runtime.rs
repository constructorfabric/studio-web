//! The IDE a session runs, as the core launches and reaches it (ADR-0080 §2).
//!
//! studio-session keeps everything that is the same whatever the IDE is: the
//! lifecycle, the drivers, the gate, the checkout, the brokers. What differs
//! is a runtime's: its image, the port and container name the gate holds, the
//! env it starts with, the path and token the backend reaches it on, and what
//! it can do. An IDE kit registers one [`IdeRuntime`] with `inventory`; the
//! core never names one. [`crate::ide_bridge::IdeBridge`] stays the control
//! half: the calls the core makes over the endpoint described here.
//!
//! A session records the runtime it started with (the container label
//! [`LABEL`]) and keeps it for its life, whatever the deployment chooses
//! later. A session that carries no label predates the port and is the
//! runtime that declares itself [`IdeRuntime::default`].

/// The container label a session's runtime id is recorded under.
pub const LABEL: &str = "cf.studio/ide";

// The runtime's description, its control endpoint and its capabilities are
// the IDE port (`studio_kit_ports::ide`), which an IDE kit's crate names.
#[cfg(test)]
pub use studio_kit_ports::ide::{CONTROL_V1, CONTROL_V2, method_capability};
pub use studio_kit_ports::ide::{Capability, IdeControl, IdeRuntime};

/// Every runtime this build registers.
pub fn all() -> impl Iterator<Item = &'static IdeRuntime> {
    inventory::iter::<IdeRuntime>.into_iter()
}

pub fn by_id(id: &str) -> Option<&'static IdeRuntime> {
    all().find(|r| r.id == id)
}

/// The runtime that declares itself the default.
pub fn default_runtime() -> Option<&'static IdeRuntime> {
    all().find(|r| r.default)
}

/// The runtime a deployment named, or the default when it named none.
pub fn resolve(named: Option<&str>) -> anyhow::Result<&'static IdeRuntime> {
    match named.map(str::trim).filter(|n| !n.is_empty()) {
        Some(id) => by_id(id).ok_or_else(|| {
            let known: Vec<&str> = all().map(|r| r.id).collect();
            anyhow::anyhow!(
                "no IDE called `{id}` is in this build (it has: {})",
                known.join(", ")
            )
        }),
        None => default_runtime().ok_or_else(|| anyhow::anyhow!("this build has no IDE")),
    }
}

/// The runtime a session recorded, from its [`LABEL`]: none is the default
/// runtime's; one this build no longer has is `None`.
pub fn of_label(label: Option<&str>) -> Option<&'static IdeRuntime> {
    match label.map(str::trim).filter(|l| !l.is_empty()) {
        Some(id) => by_id(id),
        None => default_runtime(),
    }
}

#[cfg(test)]
#[path = "ide_runtime_tests.rs"]
mod tests;
