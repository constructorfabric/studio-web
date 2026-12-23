//! How a document is read for what the product needs: the Spec mapping kit's
//! rule, run through the reading hook (`studio_kit_ports::spec_reading`) when
//! this gear indexes a document. Nothing here computes it.

pub use studio_kit_ports::spec_reading::{InferredCapability, declared_requirements};

use super::model::Capability;

/// The capabilities `content`'s functional requirements imply, out of the
/// workspace's vocabulary.
pub fn inferred_capabilities(content: &str, vocabulary: &[Capability]) -> Vec<InferredCapability> {
    let words: Vec<_> = vocabulary.iter().map(Capability::words).collect();
    studio_kit_ports::spec_reading::inferred_capabilities(content, &words)
}
