//! The spec-quality port: what Specs' gears and the spec-quality detectors
//! (the Specs kit's studio-spec-quality) say to each other (ADR-0079 §4).
//!
//! A caller that queues analysis (studio-documents, on a source sync or a
//! person's request) names the batch task ([`BATCH_TASK_TYPE`]) and tells
//! the run what to record against which document ([`RecordSpec`]); it asks
//! [`is_configured`] first for analysis nobody asked for. The run records
//! its results through two seams the core publishes on the ClientHub: a
//! detector's gate verdict on a document ([`AnalysisRecorder`], filled by
//! studio-documents) and its findings in the artifact graph
//! ([`SpecFindingWriter`], filled by studio-artifact-ingest).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The task type of the run that analyses many documents and records what
/// it found (`TaskQueue` payload: the detectors, the items and a
/// [`RecordSpec`] under `record`).
pub const BATCH_TASK_TYPE: &str = "spec_quality.analyze_batch";

/// Whether this process can reach the detectors: a base URL and a key were
/// configured. Set once, when studio-spec-quality initialises.
static CONFIGURED: AtomicBool = AtomicBool::new(false);

/// Whether the detectors are configured in this process.
///
/// For a caller deciding whether to queue analysis nobody asked for -- a
/// source sync -- where a run that can only fail item by item is noise, not
/// news. A caller a person is waiting on submits anyway and shows the 500
/// that says what is missing.
#[must_use]
pub fn is_configured() -> bool {
    CONFIGURED.load(Ordering::Relaxed)
}

/// Said by studio-spec-quality when it initialises, and by a test of a caller
/// that consults [`is_configured`] (process-wide, like the flag: such a test
/// holds whatever lock its suite uses and puts it back).
pub fn set_configured(configured: bool) {
    CONFIGURED.store(configured, Ordering::Relaxed);
}

/// What a run should record, and against what.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordSpec {
    /// The workspace the documents are in, which the graph node is tagged with
    /// and the analysis row is scoped to.
    pub workspace_id: Uuid,
    /// The project, when the documents are a project's.
    #[serde(default)]
    pub project_id: Option<Uuid>,
    /// Each document the run covers, by the path the run names it with.
    pub subjects: BTreeMap<String, RecordSubject>,
}

/// One document a verdict is recorded against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordSubject {
    /// What its findings are keyed on: the graph file node for a repository
    /// document, `studio-doc:<id>` for one written in Studio. The same key
    /// both clients used.
    pub node: String,
    /// The binding a stage gate reads, for a repository document.
    #[serde(default)]
    pub binding_id: Option<Uuid>,
    /// The Studio document, for one written in Studio.
    #[serde(default)]
    pub document_id: Option<Uuid>,
}

/// Records a detector's gate verdict on a document, for a stage to read.
///
/// The REST `PUT …/analyses/{detector}` routes do the same for a caller that
/// read the verdict itself. This is the seam for a Spec Quality run that
/// records its own results as each document finishes, so a stage gate is
/// answered even for an analysis nobody was watching.
#[async_trait]
pub trait AnalysisRecorder: Send + Sync + 'static {
    async fn record_detector_verdict(
        &self,
        ctx: &SecurityContext,
        verdict: DetectorVerdict,
    ) -> anyhow::Result<()>;
}

/// One detector's gate verdict on one document.
#[derive(Debug, Clone)]
pub struct DetectorVerdict {
    pub workspace_id: Uuid,
    /// Exactly one of `binding_id` (a repository document) and `document_id`
    /// (one written in Studio) names the document.
    pub binding_id: Option<Uuid>,
    pub document_id: Option<Uuid>,
    pub detector: String,
    /// `pending`, `passed` or `failed`.
    pub state: String,
    /// The upstream task the verdict was read from.
    pub task_id: Option<String>,
    pub summary: String,
}

/// Writes spec-quality findings into the artifact graph.
///
/// The REST `POST /quality` writes the same nodes for a caller that parsed a
/// verdict itself. This is the seam for the one that does not need to: a
/// Spec Quality run that records its own results as each document finishes,
/// including a run started by a source sync with nobody watching it.
#[async_trait]
pub trait SpecFindingWriter: Send + Sync + 'static {
    /// One `spec_finding` node per (detector, document), its `finding_on`
    /// edge, and the derived document relations. Idempotent, as the REST
    /// route is. Returns (nodes, edges).
    async fn write_spec_findings(
        &self,
        ctx: &SecurityContext,
        findings: &[QualityFinding],
        duplicates: &[QualityLink],
        workspace_id: Option<&str>,
        project_id: Option<&str>,
    ) -> anyhow::Result<(usize, usize)>;

    /// Forget every verdict recorded on `subjects` in `scope`, for the gear
    /// whose document went: a verdict outliving its document kept counting in
    /// the projects table's `open_findings` (studio-web#706). `subjects` are
    /// what verdicts are keyed on — `studio-doc:<id>` for a document written
    /// in Studio. Returns how many went; a subject with none is not an error.
    async fn forget_spec_findings(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        subjects: &[String],
    ) -> anyhow::Result<usize>;
}

/// One spec-quality finding to persist. Built by the portal from a detector
/// result; `subject` is the document node's instance id.
pub struct QualityFinding {
    pub detector: String,
    pub subject: String,
    pub path: Option<String>,
    pub severity: Option<String>,
    pub summary: Option<String>,
    pub score: Option<f64>,
    pub details: serde_json::Value,
}

/// A relation between two document nodes derived from a detector (bloat
/// duplicate / traceability link). Endpoints are node instance ids.
pub struct QualityLink {
    pub from: String,
    pub to: String,
}
