//! What another gear may ask studio-artifact-ingest for: the artifacts port
//! (`studio_kit_ports::artifacts`, ADR-0079 §4), which this gear fills on the
//! ClientHub, re-exported here where this gear always named it, and the
//! seams of its own.

use async_trait::async_trait;

/// What the sync answers other gears: the artifacts port's.
pub use studio_kit_ports::artifacts::{
    ArtifactFiles, CheckoutHistory, CiRun, DeliveryEvidence, GitRevision, IngestedFile,
    LoggedCommit, OpenPull, OpenPullFiles, OpenPullRequests, ProjectWork, RepoFileReader,
    ReviewSummary, WorkItem, latest_completed as latest_completed_run,
};
/// A project's one checkout of each source: the checkout port's.
pub use studio_kit_ports::checkout::{CheckoutLayout, ProjectCheckout, SourceCheckout};
/// How much of the artifact graph belongs to one scope: the rollup counts
/// port's, which this gear answers.
pub use studio_kit_ports::rollups::ArtifactCounter;

pub use super::activity::ProjectSignals;

/// What a project's row in the projects table says about its review and its
/// sources: open findings, open comments, pull requests over a window and the
/// last thing that happened.
///
/// WHY THIS EXISTS, like [`ArtifactCounter`]: each of these is a screen of its
/// own (`/nodes?type=spec_finding`, `/source-activity`, `/activity`), and a
/// table that asked each of them for every row was the browser fan-out the
/// rollup replaced. Here it is four indexed reads in this process per project.
#[async_trait]
pub trait ProjectSignalSource: Send + Sync + 'static {
    /// The row for `scope` (a project's tenant id), over the last `days` days.
    ///
    /// An `Err` means every signal is UNKNOWN; a caller renders it as such.
    async fn project_signals(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
        days: usize,
    ) -> anyhow::Result<ProjectSignals>;

    /// [`Self::project_signals`] for several projects at once: four reads
    /// for all of them rather than four per project. A project missing from
    /// the answer is UNKNOWN. Defaulted to one read per project.
    async fn project_signals_in(
        &self,
        ctx: &toolkit_security::SecurityContext,
        projects: &[String],
        days: usize,
    ) -> std::collections::HashMap<String, ProjectSignals> {
        let mut out = std::collections::HashMap::new();
        for p in projects {
            if let Ok(s) = self.project_signals(ctx, p, days).await {
                out.insert(p.clone(), s);
            }
        }
        out
    }
}

pub use studio_kit_ports::spec_quality::QualityFinding;

/// Writes spec-quality findings into the artifact graph: the spec-quality
/// port (`studio_kit_ports::spec_quality`), filled by this gear.
pub use studio_kit_ports::spec_quality::SpecFindingWriter;

// Where the spec-mapping gear keeps a member's decisions: the
// document-capability port's store (`studio_kit_ports::spec_needs`), answered
// by this gear's service as `mapping_decision` nodes in this graph, beside the
// documents they are about, written through the `GraphStore` like every other
// artifact so the index follows them.
pub use studio_kit_ports::spec_needs::MappingDecisionStore;

/// A project's builds as their records say them: the ports' (moved there for
/// the delivery kit's crate, #1201), named here as before.
pub use studio_kit_ports::builds::{
    BuildChart, BuildOutcome, BuildPlace, BuildRecord, BuildRecords,
};

pub use studio_kit_ports::clones::{
    CloneCause, CloneChannel, CloneFailure, CloneOutcome, CloneOutcomes, clone_order,
};
