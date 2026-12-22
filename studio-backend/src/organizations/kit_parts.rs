//! Which kit owns which part of a project's status and delivery path
//! (ADR-0079 §4), declared by the kits instead of listed by the core, and
//! how each words its parts (`studio_kit_ports::status::StatusWords`).
//!
//! Every signal and step of a project's status, and every stage of its
//! delivery path but Sources, is said by the kit whose tab it opens
//! (ADR-0070 §7): a part whose kit does not apply to the project is not
//! asked for ([`super::status::Kits`]). The kit's gear registers what it owns
//! in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::project::ProjectKitParts {
//!         kit: "project-product",
//!         steps: &["kind", "product"],
//!         signals: &["product"],
//!         stages: &[PathStage { id: "product", number: 5, title: "Product", tab: "product" }],
//!         opens: &[("kind", "components"), ("product", "components")],
//!         words: Some(&ProductWords),
//!     }
//! }
//! ```
//!
//! What the core keeps is the shell's own (the repositories, a refused
//! connection, the Sources stage) and the assembly (`status.rs`,
//! `project_path.rs`): the path in its stages' order, the step to do now,
//! the signals worst first, the verdict, the focus.

use studio_kit_ports::status::StatusWords;

use super::status::Kits;

// The parts are the project port's (`studio_kit_ports::project`), which a
// kit's crate registers too; re-exported here, where the core named them.
pub use studio_kit_ports::project::ProjectKitParts;

fn registered() -> impl Iterator<Item = &'static ProjectKitParts> {
    inventory::iter::<ProjectKitParts>.into_iter()
}

/// The tab a step or signal opens, as a running kit declares it; `None`
/// when no running kit says (the words' own tab then).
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

/// A delivery path stage as its kit declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeclaredStage {
    /// Its place on the whole path, from 1.
    pub number: u32,
    pub title: &'static str,
    pub tab: &'static str,
    pub kit: &'static str,
}

/// A delivery path stage's place, title, tab and kit, as its kit declares
/// it.
pub fn stage(id: &str) -> Option<DeclaredStage> {
    registered().find_map(|p| {
        p.stages.iter().find(|s| s.id == id).map(|s| DeclaredStage {
            number: s.number,
            title: s.title,
            tab: s.tab,
            kit: p.kit,
        })
    })
}

/// Every stage the kits linked into this build declare, by its place on the
/// path.
pub fn stages() -> Vec<(u32, &'static str)> {
    let mut out: Vec<(u32, &'static str)> = registered()
        .flat_map(|p| p.stages.iter().map(|s| (s.number, s.id)))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Every step of the status path a kit linked into this build declares,
/// sorted: what a project type's next step may be done by, beside the
/// shell's own `repos`.
pub fn steps() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = registered().flat_map(|p| p.steps.iter().copied()).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A kit that words parts of a project's status, and its words.
pub type Speaking = (&'static str, &'static dyn StatusWords);

/// The kits that word parts of a project's status, of those that apply to
/// it (`kits`, which leaves a switched-off kit out), by slug: the order they
/// are asked in, so that two kits' steps of one stage stand the same way on
/// every read.
pub fn speaking(kits: &Kits) -> Vec<Speaking> {
    let mut out: Vec<Speaking> = registered()
        .filter(|p| kits.has(Some(p.kit)))
        .filter_map(|p| p.words.map(|w| (p.kit, w)))
        .collect();
    out.sort_by_key(|(kit, _)| *kit);
    out
}

/// The kit whose screen draws a project's path: the project port's
/// (`studio_kit_ports::project`), which the Project Git kit's crate submits
/// (#1201).
pub use studio_kit_ports::project::ProjectPathOwner;

/// Whether this deployment has a project path at all: the kit that draws it
/// runs (ADR-0079 §5). Without it (a minimal Studio, `STUDIO_KITS_ENABLED=none`)
/// a project's status has no steps and no stages, and its verdict never
/// speaks of a path.
pub fn path_on() -> bool {
    inventory::iter::<ProjectPathOwner>
        .into_iter()
        .any(|o| crate::composition::kit_on(o.kit))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sources, the shell's own, is 1; no two kits' stages share a place.
    #[test]
    fn every_declared_stage_has_a_place_of_its_own_after_sources() {
        let stages = stages();
        let mut numbers: Vec<u32> = stages.iter().map(|(n, _)| *n).collect();
        assert!(numbers.iter().all(|n| *n > 1), "{stages:?}");
        let all = numbers.len();
        numbers.dedup();
        assert_eq!(numbers.len(), all, "two stages of one place: {stages:?}");
        for (_, id) in &stages {
            assert_ne!(*id, "sources", "Sources is the shell's own");
        }
    }

    /// A step the kits declare is one of theirs only: the shell's own
    /// `repos` is none of them.
    #[test]
    fn the_shells_step_is_no_kits() {
        assert!(!steps().contains(&"repos"));
    }
}
