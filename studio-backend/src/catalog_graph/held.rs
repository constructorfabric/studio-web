//! What the stores read of the gears that keep records here: the
//! catalogue-graph port's registrations (`studio_kit_ports::catalog_graph`),
//! every one this build links. The stores name no gear's type; they ask here.
//!
//! A test of the stores gives its own registrations on its thread
//! ([`testing::hold`]), so it tests the stores on types of its own and not
//! on whichever kits the build links.

use studio_kit_ports::catalog_graph::{GraphVocabulary, HeldMoves, HeldNodeTypes, HeldRelations};

/// Every linked gear's node types, switched on or off.
pub(super) fn node_types() -> Vec<&'static HeldNodeTypes> {
    #[cfg(test)]
    if let Some(held) = testing::held() {
        return held.node_types.to_vec();
    }
    inventory::iter::<HeldNodeTypes>.into_iter().collect()
}

/// Every linked gear's relations, switched on or off.
pub(super) fn relations() -> Vec<&'static HeldRelations> {
    #[cfg(test)]
    if let Some(held) = testing::held() {
        return held.relations.to_vec();
    }
    inventory::iter::<HeldRelations>.into_iter().collect()
}

/// How every linked gear's nodes move, switched on or off.
pub(super) fn moves() -> Vec<&'static HeldMoves> {
    #[cfg(test)]
    if let Some(held) = testing::held() {
        return held.moves.to_vec();
    }
    inventory::iter::<HeldMoves>.into_iter().collect()
}

/// Every linked vocabulary, as the graph store registers and lists it.
pub(super) fn vocabularies() -> Vec<&'static GraphVocabulary> {
    #[cfg(test)]
    if let Some(held) = testing::held() {
        return held.vocabularies.to_vec();
    }
    inventory::iter::<GraphVocabulary>.into_iter().collect()
}

#[cfg(test)]
pub(super) mod testing {
    use std::cell::RefCell;

    use super::{GraphVocabulary, HeldMoves, HeldNodeTypes, HeldRelations};

    /// A test's registrations, in place of the linked ones.
    #[derive(Clone, Copy, Default)]
    pub(crate) struct Held {
        pub node_types: &'static [&'static HeldNodeTypes],
        pub relations: &'static [&'static HeldRelations],
        pub moves: &'static [&'static HeldMoves],
        pub vocabularies: &'static [&'static GraphVocabulary],
    }

    thread_local! {
        static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
    }

    pub(super) fn held() -> Option<Held> {
        HELD.with(|h| *h.borrow())
    }

    /// Puts the linked registrations back on this thread when dropped.
    pub(crate) struct Reset;

    impl Drop for Reset {
        fn drop(&mut self) {
            HELD.with(|h| *h.borrow_mut() = None);
        }
    }

    /// Read `held` in place of the linked registrations on this thread until
    /// the answer is dropped: across the awaits of a current-thread test
    /// runtime too.
    pub(crate) fn hold(held: Held) -> Reset {
        HELD.with(|h| *h.borrow_mut() = Some(held));
        Reset
    }
}

#[cfg(test)]
mod tests {
    /// A node type a linked gear keeps that no linked vocabulary lists would
    /// never be read back from the graph store, and one it keeps by day
    /// would be listed as a node: what the gears hold and what the
    /// vocabularies list must agree in the build that links them.
    #[test]
    fn every_held_node_type_is_listed_by_a_linked_vocabulary_or_kept_by_day() {
        let listed: Vec<&str> = super::vocabularies()
            .into_iter()
            .flat_map(|v| v.node_types.iter().copied())
            .collect();
        let daily: Vec<&str> = super::moves()
            .into_iter()
            .filter_map(|m| m.daily)
            .map(|a| a.type_id)
            .collect();
        for held in super::node_types() {
            for t in held.type_ids {
                assert!(
                    listed.contains(t) != daily.contains(t),
                    "{t}, kept by {}, must be listed by a linked vocabulary or kept by day, \
                     and not both",
                    held.gear
                );
            }
        }
    }
}
