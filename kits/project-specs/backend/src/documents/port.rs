//! What another gear may ask studio-documents to do.
//!
//! One seam, deliberately. `studio-artifact-ingest` walks a repository and
//! ends up holding every file's path and text; this gear owns the type
//! catalogue and decides what each file is. Neither can answer alone and
//! neither should learn the other's job, so the seam between them is a trait
//! this gear declares and the ingest gear calls.
//!
//! Published on the ClientHub rather than reached for directly: the documents
//! gear stands down when it has no database, and a consumer that resolves the
//! client and finds nothing simply does not classify — rather than failing a
//! repository sync over it.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// What a project's status (studio-organizations) reads of its documents,
/// in process: the counts `/spec-rows`, `/project-domain-model` and its
/// `/findings` would give, as whoever asks -- the organizations gear
/// computing the status as itself in the background as much as a person.
/// Registered in the REST phase; absent before it.
#[async_trait]
pub trait ProjectStatusFacts: Send + Sync + 'static {
    /// `Err` when the project cannot be read at all; a part that could not
    /// be read is `None` in the answer.
    async fn status_facts(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<DocumentStatusFacts>;
}

/// [`ProjectStatusFacts::status_facts`]'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentStatusFacts {
    /// `(queue, count)` of the spec rows' queues (`bound`, `needs-review`,
    /// `not-scanned`, ...).
    pub queues: Option<Vec<(String, u32)>>,
    pub model: Option<ModelCounts>,
    pub findings: Option<FindingCounts>,
}

/// The project domain model in counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelCounts {
    pub documents: u32,
    pub extracted: u32,
    pub facts: u32,
    pub running: bool,
}

/// The project domain model's findings nobody decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindingCounts {
    pub open: u32,
    pub high: u32,
}

/// What the documents gear decides about each file a sync walked, and what a
/// file is called: the documents port's (`studio_kit_ports::documents`),
/// moved there when the sync moved into the Project Git kit's crate (#1201).
pub use studio_kit_ports::documents::{
    BindingNames, ClassifiedCounts, DocumentClassifier, IngestedDocument,
};

/// How much a project has in it: the rollup counts port
/// (`studio_kit_ports::rollups`), which this gear answers (ADR-0079).
pub use studio_kit_ports::rollups::{DocumentCounter, ProjectDocumentCounts, SpecSummary};

/// Records a detector's gate verdict on a document, for a stage to read: the
/// spec-quality port (`studio_kit_ports::spec_quality`), filled by this gear.
pub use studio_kit_ports::spec_quality::{AnalysisRecorder, DetectorVerdict};

/// The capability vocabulary an organization publishes, for the catalogue's
/// registry to bound a model's suggestion by (ADR-0041 P4): a contract
/// between kits (`studio_kit_ports::spec_needs`), answered by this gear.
pub use studio_kit_ports::spec_needs::CapabilityVocabulary;

// What a project's specifications need, for the Spec mapping kit's
// studio-spec-mapping: the document-capability port
// (`studio_kit_ports::spec_needs`), answered by this gear's service.
pub use studio_kit_ports::spec_needs::SpecNeeds;

/// A project's first document, written by its creation run
/// (studio-organizations, `organizations.project_create`): the same write
/// `POST /workspaces/{workspace_id}/projects/{project_id}/documents` makes,
/// as the run's service context, with the person who asked for the project
/// recorded as its author.
#[async_trait]
pub trait ProjectDocuments: Send + Sync + 'static {
    /// Whether the project has a document of `type_key` already.
    async fn has_document(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        type_key: &str,
    ) -> anyhow::Result<bool>;

    /// Write a document of `type_key` from one questionnaire answer
    /// (`question_id`, `text`); its id.
    #[allow(clippy::too_many_arguments)]
    async fn create_answered(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        type_key: &str,
        title: &str,
        answers: &[(String, String)],
        created_by: &str,
    ) -> anyhow::Result<Uuid>;
}

/// A project's specifications with their text, for a gear that sends them
/// elsewhere (studio-product's gear match): a contract between kits
/// (`studio_kit_ports::spec_texts`), answered by this gear.
pub use studio_kit_ports::spec_texts::{SpecText, SpecTexts, SpecTextsRead, SpecTextsRefused};
