//! A project's specifications with their text, for a kit's gear that sends
//! them elsewhere (the product kit's gear match): a contract between kits
//! (ADR-0079 Amendment 3, "How kits depend on each other", #1201).
//!
//! The kit that keeps a project's documents (the Specs kit's studio-documents)
//! answers [`SpecTexts`] on the ClientHub
//! (`hub.get::<dyn SpecTexts>()`). The documents are the ones the project
//! domain model reads: the typed documents of the project's repositories, its
//! Studio documents (`studio:<id>`) and its uploaded sources
//! (`upload:<name>`). Without that kit nothing is read, and the asking gear
//! goes without the feature that needs them. Moved from studio-documents'
//! `port`, which re-exports each item.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// One of a project's specifications as its text is read now.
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
    // TODO(0.3.0 Reached): take the core's proof that `ctx` reaches the
    // project rather than the context and the project's id.
    async fn spec_texts(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        paths: &[String],
        glob: Option<&str>,
    ) -> Result<SpecTextsRead, SpecTextsRefused>;
}
