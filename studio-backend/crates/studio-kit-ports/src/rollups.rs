//! The rollup counts port (ADR-0079 §4): what the portfolio and the projects
//! table count per project, declared here and answered by the kits that hold
//! the rows -- the documents a project binds and how its specs stand, the
//! artifact graph's nodes, the project's review and pull request signals, and
//! the phase a kit keeps it in.
//!
//! **A row's columns are the kits'** ([`RowContributor`]): the core walks the
//! organization's tree once per workspace and asks every registered
//! contributor whose gear runs for the projects of that workspace together;
//! each fills the columns it owns in a [`RowPart`], and the core merges the
//! parts lowest `order` first. A column no running kit fills stays unknown,
//! never zero: a switched-off kit's columns are null on the wire. The core
//! names no column's source: which node type a count reads, which signal a
//! column folds, whose phase a project is in are the contributing kit's.
//!
//! The counters ([`DocumentCounter`], [`ArtifactCounter`],
//! [`RowSignalSource`]) are seams a kit's gear publishes on the ClientHub in
//! its own module (`register::<dyn studio_kit_ports::rollups::DocumentCounter>`)
//! and its contributor reads. Moved from the core's `organizations::port`,
//! which re-exports each item, when the sync that answers two of them moved
//! into the Project Git kit's crate (#1201).

use std::collections::HashMap;

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::Reached;

/// A kit's columns on the rows of the projects table and the portfolio,
/// registered by the gear that reads them, in its own module:
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::rollups::RowContributor {
///         gear: "studio-documents",
///         order: 10,
///         source: &DocumentRows,
///     }
/// }
/// ```
pub struct RowContributor {
    /// The gear that reads it: asked only where that gear starts.
    pub gear: &'static str,
    /// Where its part stands when two fill the same column, lowest first.
    pub order: u16,
    pub source: &'static dyn RowSource,
}

inventory::collect!(RowContributor);

/// What a row contributor reads.
#[async_trait]
pub trait RowSource: Send + Sync {
    /// The columns this kit fills for `projects`, every one of them a
    /// project of the workspace `workspace` in the organization `org` proves
    /// (ADR-0079 Amendment 3). `org.caller()` is what the counts are read
    /// as: the caller, acting in the workspace's organization. A project
    /// missing from the answer, or a column left `None`, is unknown.
    ///
    /// Read for all of them at once: one read per seam the kit asks, per
    /// workspace, whatever the number of projects in it. The core keeps the
    /// rows 30 s per caller and shares them between the projects table and
    /// the Overview; a contributor that read per project would multiply its
    /// reads by every row of every screen (studio-web#1077).
    async fn rows_in(
        &self,
        hub: &ClientHub,
        org: &Reached,
        workspace: Uuid,
        projects: &[Uuid],
    ) -> HashMap<Uuid, RowPart>;
}

/// The columns of a project's row a kit fills; `None` is a number nobody
/// could tell. The wire's shape is fixed: a column no running kit fills is
/// null.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowPart {
    /// Files bound to a document type, or still undecided.
    pub documents: Option<u32>,
    /// How its specs stand.
    pub specs: Option<SpecSummary>,
    /// Verdicts its detectors recorded across its documents.
    pub findings: Option<u32>,
    /// Open findings and comments, pull requests over [`ACTIVITY_DAYS`] and
    /// the last thing that happened.
    pub signals: Option<RowSignals>,
    /// The phase a kit keeps the project in (`idea`, `discovery`, `build`,
    /// `run`).
    pub phase: Option<String>,
}

impl RowPart {
    /// `other`'s columns where this part has none.
    pub fn absorb(&mut self, other: RowPart) {
        fn take<T>(into: &mut Option<T>, from: Option<T>) {
            if into.is_none() {
                *into = from;
            }
        }
        take(&mut self.documents, other.documents);
        take(&mut self.specs, other.specs);
        take(&mut self.findings, other.findings);
        take(&mut self.signals, other.signals);
        take(&mut self.phase, other.phase);
    }
}

/// The window a projects-table row draws its pull requests over: the
/// `days` a row's signals are read for ([`RowSignalSource::row_signals_in`]),
/// and what a kit's screen says the window is.
pub const ACTIVITY_DAYS: usize = 7;

/// How much a project has in it, as the gear holding its documents counts it.
///
/// Separate from the documents gear's classifier because it is a different
/// seam: the classifier is that gear doing work for another, and this is
/// another gear asking it a question about its own rows. Both are published
/// the same way, and both stand down the same way when the gear has no
/// database.
///
/// The portfolio needs one number per project and nothing else, so the trait
/// returns a number rather than a page. A caller that receives `Ok(n)` knows
/// `n`; a caller that receives `Err` knows NOTHING, which is not the same as
/// zero and must not be rendered as one.
#[async_trait]
pub trait DocumentCounter: Send + Sync + 'static {
    /// Document bindings recorded for this project.
    ///
    /// `workspace_id` is the PARENT workspace: bindings are stored against it
    /// and scoped to the project, which is the pairing the Documents section
    /// uses and the one the rollup has to repeat to count the same rows.
    async fn count_bindings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> anyhow::Result<u32>;

    /// How this project's specs stand: how many, how many written in Studio,
    /// how many checked and how many of those fail. Same pairing of
    /// `workspace_id` and `project_id` as [`Self::count_bindings`].
    async fn spec_summary(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> anyhow::Result<SpecSummary>;

    /// [`Self::count_bindings`] and [`Self::spec_summary`] for several
    /// projects of one workspace at once, as a table of projects asks: the
    /// same numbers, counted for all of them together rather than read row
    /// by row per project.
    ///
    /// Every project asked for has an entry; a number that could not be read
    /// is `None` in it. Defaulted to the two calls per project.
    async fn project_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        projects: &[Uuid],
    ) -> std::collections::HashMap<Uuid, ProjectDocumentCounts> {
        let mut out = std::collections::HashMap::new();
        for p in projects {
            let (bindings, specs) = tokio::join!(
                self.count_bindings(ctx, workspace_id, *p),
                self.spec_summary(ctx, workspace_id, *p),
            );
            out.insert(
                *p,
                ProjectDocumentCounts {
                    bindings: bindings.ok(),
                    specs: specs.ok(),
                },
            );
        }
        out
    }
}

/// A project's documents as the projects table counts them; `None` is a
/// number nobody could tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectDocumentCounts {
    /// [`DocumentCounter::count_bindings`].
    pub bindings: Option<u32>,
    /// [`DocumentCounter::spec_summary`].
    pub specs: Option<SpecSummary>,
}

/// How a project's specs stand, for its one cell in the projects table.
///
/// A spec is what the Bound queue lists: a repository file somebody confirmed
/// or chose a type for, or a document written in Studio. A file a detector only
/// proposed is not one yet — it is waiting in Needs review.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpecSummary {
    pub specs: u32,
    /// Of those, written in Studio rather than found in a repository.
    pub authored: u32,
    /// Of those, with a validation verdict of either kind.
    pub checked: u32,
    /// Of the checked, the ones that do not conform.
    pub failing: u32,
    /// Decided repository files a spec layout keeps as history (an OpenSpec
    /// archive, `documents::classify::is_history_path`): bound and shown,
    /// never among `specs`, so none of the other numbers counts them.
    pub history: u32,
}

/// How much of the artifact graph belongs to one scope.
///
/// A second seam, added for the portfolio's per-project counts.
///
/// WHY NOT THE LISTING ENDPOINT. `GET /v1/nodes` answers the same question, and
/// the portfolio used to ask it that way — once per row, with `limit=1`,
/// reading `total`. That limit saves nothing: the projection cannot narrow by
/// payload, so the endpoint walks the tenant's whole typed node set and slices
/// it in this process. Measured on studio-dev: 28,717 nodes, 31 MB and 144
/// sequential round trips per call, a p95 of 8.06 s. A table of ten projects
/// asked for that ten times, from a browser.
///
/// Through here it is asked once per rollup, against the projection this
/// process already holds, and the caller is handed a number rather than a page
/// it has to count.
#[async_trait]
pub trait ArtifactCounter: Send + Sync + 'static {
    /// Nodes of `type_leaf` (`spec_finding`, `issue`, `file`, …) whose payload
    /// names `scope` as its workspace or its project.
    ///
    /// `Ok(n)` means n. An `Err` means the count is UNKNOWN, which a caller
    /// must not render as zero: "this project has no findings" and "nobody
    /// could tell me" are different sentences on a screen people use to decide
    /// where to look next.
    async fn count_nodes(
        &self,
        ctx: &toolkit_security::SecurityContext,
        type_leaf: &str,
        scope: &str,
    ) -> anyhow::Result<u32>;

    /// [`Self::count_nodes`] for several projects at once, as a table of
    /// projects asks: one question per type, not one per type and project.
    ///
    /// A project missing from the answer is UNKNOWN, by the same rule as an
    /// `Err` above. Defaulted to one count per project, which keeps the
    /// projects whose count failed out of the answer.
    async fn count_nodes_in_projects(
        &self,
        ctx: &toolkit_security::SecurityContext,
        type_leaf: &str,
        projects: &[String],
    ) -> std::collections::HashMap<String, u32> {
        let mut out = std::collections::HashMap::new();
        for p in projects {
            if let Ok(n) = self.count_nodes(ctx, type_leaf, p).await {
                out.insert(p.clone(), n);
            }
        }
        out
    }
}

/// What a project's row in the projects table says about its review and its
/// sources, as the gear holding its repositories folds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowSignals {
    /// Findings still to fix, placed in the text.
    pub open_findings: u32,
    /// Unresolved threads the project's repositories report, on documents
    /// and on pull requests under review. `None` when no repository could say.
    pub open_comments: Option<u32>,
    /// Pull requests over the window, folded across every repository of the
    /// project. `None` when none was ever synced: no activity to show, which
    /// is a different sentence from a quiet week.
    pub pulls: Option<PullCounts>,
    /// The newest thing the Activity feed lists, when it has a time.
    pub last_event: Option<LastEvent>,
}

/// A project's pull requests over the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullCounts {
    /// Open now, however old.
    pub open: u32,
    /// Merged inside the window.
    pub merged: u32,
    /// Pull requests that moved, per day, oldest first, always the window long.
    pub days: Vec<u32>,
}

/// The newest event of a project, as the Activity feed words it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastEvent {
    /// What happened (`Document checked`, `Comment`).
    pub event: String,
    /// What it happened to.
    pub subject: String,
    /// When, RFC 3339.
    pub recorded: Option<String>,
}

/// A project's review and pull request signals, for its row: open findings,
/// open comments, pull requests over a window and the last thing that
/// happened -- each a screen of its own, read here for a whole table at once.
#[async_trait]
pub trait RowSignalSource: Send + Sync + 'static {
    /// The rows for `projects` (their tenant ids), over the last `days`
    /// days. A project missing from the answer is UNKNOWN.
    async fn row_signals_in(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
        days: usize,
    ) -> std::collections::HashMap<String, RowSignals>;
}
