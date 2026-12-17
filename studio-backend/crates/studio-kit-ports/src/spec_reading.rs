//! The reading hook: how a specification is read for what the product needs,
//! a rule of the Spec mapping kit that the documents gear runs when it
//! indexes a document (ADR-0079 §4, #1201).
//!
//! studio-documents keeps an index of what every document needs and indexes
//! it on every write and every sync; studio-spec-mapping reads the index back
//! through the document-capability port (`crate::spec_needs`). What a
//! document needs -- the capabilities its functional requirements imply, and
//! its non-functional statements -- is the kit's rule, so the kit submits it
//! here once and the documents gear asks [`inferred_capabilities`] and
//! [`declared_requirements`]:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::spec_reading::SpecReader {
//!         inferred_capabilities: reading::inferred_capabilities,
//!         declared_requirements: reading::declared_requirements,
//!     }
//! }
//! ```
//!
//! A build that links no reader indexes neither: both answer nothing, and a
//! document is read again on its next sync once one is linked.

use serde::{Deserialize, Serialize};

use crate::spec_needs::CapabilityWords;

/// A capability a document's requirements imply, and the requirements that
/// imply it: what a document says it needs when it never says so in its
/// front matter. Kept in the documents gear's index as JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InferredCapability {
    pub key: String,
    /// The headings of the requirements that mention the capability's words,
    /// at most a few, in document order.
    pub because: Vec<String>,
    /// How many requirements mention them, which may exceed `because`.
    pub count: usize,
    /// Which of the capability's words those requirements use, in vocabulary
    /// order: what the reader is shown as the reason. Empty in an index
    /// written before it was kept, until the document is read again.
    #[serde(default)]
    pub terms: Vec<String>,
}

/// The kit's reading of a document, submitted once by the kit that owns it.
pub struct SpecReader {
    /// The capabilities a document's functional requirements imply, out of
    /// the workspace's vocabulary.
    pub inferred_capabilities: fn(&str, &[CapabilityWords]) -> Vec<InferredCapability>,
    /// Every non-functional, operational and deployment statement a document
    /// makes, line by line.
    pub declared_requirements: fn(&str) -> Vec<String>,
}

inventory::collect!(SpecReader);

fn reader() -> Option<&'static SpecReader> {
    inventory::iter::<SpecReader>.into_iter().next()
}

/// What `content`'s functional requirements imply, out of `vocabulary`;
/// nothing without a reader.
pub fn inferred_capabilities(
    content: &str,
    vocabulary: &[CapabilityWords],
) -> Vec<InferredCapability> {
    reader().map_or_else(Vec::new, |r| (r.inferred_capabilities)(content, vocabulary))
}

/// `content`'s non-functional statements; nothing without a reader.
pub fn declared_requirements(content: &str) -> Vec<String> {
    reader().map_or_else(Vec::new, |r| (r.declared_requirements)(content))
}
