//! The repository metrics port (ADR-0079 §4): the git, CI and task half of
//! an organization's metrics board, said by the kit that analyses
//! repositories.
//!
//! A kit's gear registers its source in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::metrics::RepositoryMetricsSource {
//!         gear: "studio-insight",
//!         source: &InsightBoard,
//!     }
//! }
//! ```
//!
//! The core reads which repositories the scope's projects are made of
//! (`project.config` `sources[]`); the source says which of them it can be
//! asked about, by what key, and answers the board's half for them over the
//! board's windows. With no source in the assembly, or none whose kit runs,
//! the half is [`RepositoryBoard::absent`]. The core turns the answer into
//! its API's shape.

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;

/// The source of the board's repository half, registered by its kit's gear.
pub struct RepositoryMetricsSource {
    /// The gear that answers it (`studio-insight`): the core counts it only
    /// while that gear's kit runs, and names it in logs.
    pub gear: &'static str,
    pub source: &'static dyn RepositoryMetrics,
}

inventory::collect!(RepositoryMetricsSource);

/// How a window is cut for a chart: days for a week, Monday weeks otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsBucket {
    Day,
    Week,
}

/// The windows the board compares, in UTC days: the previous one is
/// `[previous_from, current_from)`, the current one `[current_from, to]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsWindow {
    pub previous_from: time::Date,
    pub current_from: time::Date,
    pub to: time::Date,
    pub bucket: MetricsBucket,
}

#[async_trait]
pub trait RepositoryMetrics: Send + Sync {
    /// The key the source is asked about a repository by (`owner/name`,
    /// lower case), from one of a project's source URLs; `None` for one it
    /// cannot be asked about.
    fn repository_key(&self, url: &str) -> Option<String>;

    /// The board's repository half for `repositories` (keys, distinct and
    /// sorted) over `window`. Never an error: a source that could not
    /// answer says why in the answer's `state`.
    async fn board(
        &self,
        hub: &ClientHub,
        repositories: &[String],
        window: &MetricsWindow,
    ) -> RepositoryBoard;
}

/// The board's repository half, or why there is none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepositoryBoard {
    /// `ok`, `unconfigured`, `unreachable`, `failed`, `absent` (no source in
    /// this deployment) or `no_repositories` (nothing to ask about).
    pub state: String,
    pub detail: Option<String>,
    /// The source capped a page: a figure is over a prefix.
    pub truncated: bool,
    /// One per measure that had any observation, keyed `domain.measure`
    /// (`git.pr_merged`, `ci.gate_runs`, `task.bugs_fixed`, …).
    pub measures: Vec<MetricsMeasure>,
    /// How reviews spread over reviewers: `cur` and `prev`.
    pub reviews: Vec<MetricsReviews>,
    /// Rows the source's AI connectors wrote, warehouse-wide; 0 is "never
    /// ingested", `None` is "could not ask".
    pub ai_rows: Option<u64>,
}

impl RepositoryBoard {
    /// The half when the assembly has no source for it.
    pub fn absent() -> Self {
        Self::unanswered(
            "absent",
            Some("no kit in this deployment measures repositories".into()),
        )
    }

    /// A half with no figures: `state` and why.
    pub fn unanswered(state: &str, detail: Option<String>) -> Self {
        Self {
            state: state.to_owned(),
            detail,
            ..Self::default()
        }
    }
}

/// One measure: the current window, the previous one, and the current one
/// per bucket.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsMeasure {
    pub key: String,
    pub current: Option<MetricsCell>,
    pub previous: Option<MetricsCell>,
    /// The current window per bucket; sparse.
    pub series: Vec<MetricsPoint>,
}

/// One measure over one window.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsCell {
    pub total: f64,
    pub median: Option<f64>,
    /// Observations.
    pub count: u64,
    /// Distinct entities.
    pub people: u64,
}

/// One measure over one bucket of the current window.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsPoint {
    /// The bucket's first day, `YYYY-MM-DD`.
    pub bucket: String,
    pub total: f64,
    pub median: Option<f64>,
    pub count: u64,
    pub people: u64,
}

/// How reviews spread over reviewers in one period (`cur` or `prev`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsReviews {
    pub period: String,
    pub reviewers: u64,
    pub reviews: u64,
    /// The fewest reviewers who did half of the reviews.
    pub half: u64,
    /// The five busiest reviewers' counts, busiest first; no names.
    pub top: Vec<u64>,
}
