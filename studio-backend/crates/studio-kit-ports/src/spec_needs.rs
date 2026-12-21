//! The document-capability port: what a project's specifications need, as
//! the documents gear indexes them, and the decisions members record about
//! the gears proposed for it -- what the Spec mapping kit's
//! studio-spec-mapping reads (ADR-0079 §4, #1201).
//!
//! The documents gear (studio-documents) answers [`SpecNeeds`] from its
//! index of every document's front matter and requirements, and the
//! artifact graph (studio-artifact-ingest) keeps the decisions
//! ([`MappingDecisionStore`]); both publish them on the ClientHub. How a
//! document is read for its needs is the kit's own rule, which the documents
//! gear calls through the reading hook (`crate::spec_reading`).
//!
//! The documents are read as written: front matter when it says, the
//! functional requirements otherwise. Every call takes the caller and ids.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// One capability of a workspace's vocabulary, as a reader matches it: its
/// key and label, the words and contracts that point at it, and whether it
/// is answered by where the product runs rather than by a gear.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityWords {
    /// Slug, as written in a question's `capability` field (`auth`, `storage`).
    pub key: String,
    pub label: String,
    /// Words that make a component a candidate. Empty means "match the key
    /// itself".
    pub terms: Vec<String>,
    /// What the Gearbox engine can report a gear as providing, any of which
    /// satisfies this capability: a contract id with or without its version,
    /// or a GTS extension-point segment.
    pub contracts: Vec<String>,
    /// Answered by where and how the product runs, not by what it is made
    /// of: the composer offers it no gears.
    pub nonfunctional: bool,
    /// Kept out of what a document is read for.
    pub hidden: bool,
}

/// One non-functional statement a project's document makes, and the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredRequirement {
    pub text: String,
    pub source: CapabilitySource,
}

/// A document declaring a capability: one Studio holds (`document`, by title)
/// or a bound repository file (`file`, by path).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilitySource {
    pub kind: String,
    pub id: Uuid,
    pub label: String,
    /// What the document was when this was read: a Studio document's
    /// `updated_at`, a file's `content_sha`. A mapping decided against one
    /// revision needs review once the document has another.
    pub revision: String,
    /// The artifact-graph node of a bound file, which a mapping decision links
    /// to. A Studio document has none.
    pub node_id: Option<String>,
    /// The capability is implied by the document's functional requirements,
    /// not declared in its front matter.
    pub inferred: bool,
    /// For an inferred capability, the requirements that imply it.
    pub because: Vec<String>,
    /// For an inferred capability, the capability's words those requirements
    /// use.
    pub terms: Vec<String>,
    /// For an inferred capability, how many requirements mention it; `because`
    /// keeps the first few headings only.
    pub requirements: usize,
    /// A person confirmed the document is what the classifier says, or Studio
    /// holds it. `false` for a repository file still awaiting review.
    pub confirmed: bool,
}

/// One capability a project's documents declare, and every document that does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredCapability {
    pub key: String,
    pub sources: Vec<CapabilitySource>,
}

/// What a project's specifications need, as the documents gear indexes them,
/// for the spec-mapping gear.
#[async_trait]
pub trait SpecNeeds: Send + Sync + 'static {
    /// The project's parent workspace, after checking the caller reaches both.
    /// `None` when the caller does not, or there is no such project: one
    /// answer, so a caller learns nothing about a project not theirs.
    async fn project_workspace(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<Uuid>>;

    /// The workspace's effective capability vocabulary.
    async fn vocabulary(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> anyhow::Result<Vec<CapabilityWords>>;

    /// The capabilities the project's documents need, and their
    /// non-functional statements, each with the document that says it.
    async fn needs(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> anyhow::Result<(Vec<DeclaredCapability>, Vec<DeclaredRequirement>)>;
}

/// A member's decision on one proposed mapping, as the portal sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingDecision {
    pub workspace_id: String,
    pub project_id: Option<String>,
    /// The declaring document: a bound file's binding id or a Studio
    /// document's id, as `declared-capabilities` names it.
    pub document: String,
    /// The artifact node of a bound file, for the `decision_on` edge.
    pub document_node: Option<String>,
    /// What the document was when this was decided.
    pub document_revision: String,
    /// Where in the document the capability is declared. `front matter` for a
    /// `capabilities:` line, which is where every capability comes from today.
    pub section: String,
    pub capability: String,
    /// The gear by catalogue name. A rejected gap uses the empty string.
    pub gear: String,
    pub gear_version: Option<String>,
    /// The mapping step that proposed it: `contract`, `evidence` or `gap`.
    pub step: String,
    /// `confirmed` or `rejected`.
    pub decision: String,
}

/// Where the spec-mapping gear keeps a member's decisions
/// (`cpt-studio-fr-mapping-decisions`): `mapping_decision` nodes in the
/// artifact graph, beside the documents they are about.
#[async_trait]
pub trait MappingDecisionStore: Send + Sync + 'static {
    /// Record one decision, replacing an earlier one on the same document,
    /// section, capability and gear. Answers the node's id and payload.
    async fn record_decision(
        &self,
        ctx: &SecurityContext,
        decision: &MappingDecision,
    ) -> anyhow::Result<(String, serde_json::Value)>;

    /// Every decision recorded in a workspace or project, as (id, payload).
    async fn list_decisions(
        &self,
        ctx: &SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<(String, serde_json::Value)>>;
}

/// The capability vocabulary an organization publishes -- the platform's,
/// with the organization's own over it -- for a gear that bounds a model's
/// suggestion by it, so a suggested capability is always one of these keys
/// (the components catalogue's registry, ADR-0041 P4). A contract between
/// kits (ADR-0079 Amendment 3): answered on the ClientHub by the kit that
/// keeps the vocabulary (the Specs kit's studio-documents); without it there
/// is no vocabulary, and a suggestion names no capability.
#[async_trait]
pub trait CapabilityVocabulary: Send + Sync + 'static {
    /// The organization's effective vocabulary, read as `ctx`.
    // TODO(0.3.0 Reached): take the core's proof that `ctx` reaches the
    // organization rather than the context and the organization's id.
    async fn organization_vocabulary(
        &self,
        ctx: &SecurityContext,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<CapabilityWords>>;

    /// The platform's built-in vocabulary: what bounds a suggestion when the
    /// organization's cannot be read.
    fn builtin_vocabulary(&self) -> Vec<CapabilityWords>;
}
