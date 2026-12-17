//! Which kit owns which part of a project's status and delivery path
//! (ADR-0079 §4), declared by the kits instead of listed by the core.
//!
//! Every signal and step of a project's status, and every stage of its
//! delivery path but Sources, names the kit whose tab it opens (ADR-0070 §7):
//! a part whose kit does not apply to the project is left out
//! ([`super::status::Kits`]). The kit's gear registers what it owns in its
//! own module:
//!
//! ```ignore
//! inventory::submit! {
//!     crate::organizations::port::ProjectKitParts {
//!         kit: "project-product",
//!         steps: &["kind", "product"],
//!         signals: &["product"],
//!         stages: &[PathStage { id: "product", title: "Product", tab: "product" }],
//!         opens: &[("kind", "components"), ("product", "components")],
//!     }
//! }
//! ```
//!
//! What a step, signal or stage is and where it stands on the path stay the
//! core's (`status.rs`, `project_path.rs`); a part no kit claims is the
//! shell's own.

// The parts are the project port's (`studio_kit_ports::project`), which a
// kit's crate registers too; re-exported here, where the core named them.
pub use studio_kit_ports::project::{PathStage, ProjectKitParts};

fn registered() -> impl Iterator<Item = &'static ProjectKitParts> {
    inventory::iter::<ProjectKitParts>.into_iter()
}

/// The kit a step of the status path is done in; `None` for the shell's own.
pub fn step_kit(id: &str) -> Option<&'static str> {
    registered().find(|p| p.steps.contains(&id)).map(|p| p.kit)
}

/// The kit a signal belongs to, by its key; `None` for the shell's own.
pub fn signal_kit(key: &str) -> Option<&'static str> {
    registered()
        .find(|p| p.signals.contains(&key))
        .map(|p| p.kit)
}

/// The tab a step or signal opens, as a running kit declares it; `None`
/// when no running kit says (the caller's own tab then).
pub fn opens(part: &str) -> Option<&'static str> {
    registered()
        .filter(|p| crate::composition::kit_on(p.kit))
        .find_map(|p| {
            p.opens
                .iter()
                .find(|(id, _)| *id == part)
                .map(|(_, tab)| *tab)
        })
}

/// A delivery path stage's title, tab and kit, as its kit declares it.
pub fn stage(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    registered().find_map(|p| {
        p.stages
            .iter()
            .find(|s| s.id == id)
            .map(|s| (s.title, s.tab, p.kit))
    })
}

/// The kit whose screen draws a project's path (the Overview's path strip,
/// project-git's `overviewPath` since 2026-12-01). Registered by that kit's
/// gear, like [`ProjectKitParts`], so the core names no kit:
///
/// ```ignore
/// inventory::submit! { crate::organizations::port::ProjectPathOwner { kit: "project-git" } }
/// ```
pub struct ProjectPathOwner {
    /// The kit (`project-git`), as `kit_registry` lists it.
    pub kit: &'static str,
}

inventory::collect!(ProjectPathOwner);

/// Whether this deployment has a project path at all: the kit that draws it
/// runs (ADR-0079 §5). Without it (a minimal Studio, `STUDIO_KITS_ENABLED=none`)
/// a project's status has no steps and no stages, and its verdict never
/// speaks of a path.
pub fn path_on() -> bool {
    inventory::iter::<ProjectPathOwner>
        .into_iter()
        .any(|o| crate::composition::kit_on(o.kit))
}
