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

/// How much a project has in it: the core's rollup counts port, which this
/// gear answers (ADR-0079).
pub use crate::organizations::port::{DocumentCounter, ProjectDocumentCounts, SpecSummary};

/// Records a detector's gate verdict on a document, for a stage to read: the
/// spec-quality port (`studio_kit_ports::spec_quality`), filled by this gear.
pub use studio_kit_ports::spec_quality::{AnalysisRecorder, DetectorVerdict};

pub use super::model::Capability;

/// The capability vocabulary an organization publishes: the platform's, with
/// the organization's own over it. The catalogue's registry passes it to a
/// model so a suggested capability is always one of these keys (ADR-0041 P4).
#[async_trait]
pub trait CapabilityVocabulary: Send + Sync + 'static {
    async fn organization_vocabulary(
        &self,
        ctx: &SecurityContext,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<Capability>>;
}

/// The platform's built-in vocabulary, for a reader without the documents
/// gear.
pub fn builtin_vocabulary() -> Vec<Capability> {
    super::model::builtin_capabilities()
}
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

/// One of a project's specifications as its text is read now, for a gear
/// that sends it elsewhere (studio-product's gear match). The same documents
/// the project domain model reads: the typed documents of the project's
/// repository, its Studio documents (`studio:<id>`) and its uploaded sources
/// (`upload:<name>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecText {
    pub path: String,
    pub text: String,
    /// The document's type key, when it has one.
    pub doc_type: Option<String>,
    /// The commit and branch a repository document was read at; `None` for a
    /// Studio document or an upload.
    pub commit: Option<String>,
    pub branch: Option<String>,
}

/// The documents read, and the ones whose text could not be.
#[derive(Debug, Clone, Default)]
pub struct SpecTextsRead {
    pub documents: Vec<SpecText>,
    pub unread: Vec<String>,
}

/// Why no texts were read.
#[derive(Debug)]
pub enum SpecTextsRefused {
    /// The caller does not reach the project.
    NotFound(String),
    /// The selection names what the project's model does not have.
    UnknownSelection(String),
    /// This deployment cannot read them (no checkout reader).
    Unavailable(String),
    Failed(anyhow::Error),
}

impl std::fmt::Display for SpecTextsRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(m) | Self::UnknownSelection(m) | Self::Unavailable(m) => f.write_str(m),
            Self::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

/// A project's specifications with their text, read as the caller: reading
/// the project is what authorizes it, exactly as the project domain model's
/// own routes do.
#[async_trait]
pub trait SpecTexts: Send + Sync + 'static {
    /// The documents `paths` and `glob` select (`docs/project-domain-model.md`,
    /// "Selecting what a build reads"); every document of the model when both
    /// are empty.
    async fn spec_texts(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        paths: &[String],
        glob: Option<&str>,
    ) -> Result<SpecTextsRead, SpecTextsRefused>;
}
