//! The repository metrics port (ADR-0079 §4): the git, CI and task half of
//! the metrics board, said by the kit that analyses repositories.
//!
//! Defined in `studio_kit_ports::metrics`, so a kit's own crate registers its
//! source there:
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
//! board's windows. With no source in the assembly the half is `absent`.
//! This module picks the source and turns its answer into the board's DTO.

pub use studio_kit_ports::metrics::{
    MetricsBucket, MetricsWindow, RepositoryBoard, RepositoryMetrics, RepositoryMetricsSource,
};

use super::metrics::{
    Bucket, OrgMetricsCellDto, OrgMetricsInsightDto, OrgMetricsMeasureDto, OrgMetricsPointDto,
    OrgMetricsReviewsDto, Span,
};

/// The registered source; the first by gear name when several are.
pub fn registered() -> Option<&'static RepositoryMetricsSource> {
    inventory::iter::<RepositoryMetricsSource>
        .into_iter()
        .filter(|s| crate::composition::contributes(s.gear))
        .min_by(|a, b| a.gear.cmp(b.gear))
}

/// The windows a source is asked about, from the board's span.
pub fn window(span: &Span) -> MetricsWindow {
    MetricsWindow {
        previous_from: span.previous_from,
        current_from: span.current_from,
        to: span.to,
        bucket: match span.bucket {
            Bucket::Day => MetricsBucket::Day,
            Bucket::Week => MetricsBucket::Week,
        },
    }
}

/// The half when the assembly has no source for it.
pub fn absent() -> OrgMetricsInsightDto {
    dto(RepositoryBoard::absent())
}

/// A source's answer, as the board's DTO.
pub fn dto(board: RepositoryBoard) -> OrgMetricsInsightDto {
    let cell = |c: studio_kit_ports::metrics::MetricsCell| OrgMetricsCellDto {
        total: c.total,
        median: c.median,
        count: c.count,
        people: c.people,
    };
    OrgMetricsInsightDto {
        state: board.state,
        detail: board.detail,
        truncated: board.truncated,
        measures: board
            .measures
            .into_iter()
            .map(|m| OrgMetricsMeasureDto {
                key: m.key,
                current: m.current.map(cell),
                previous: m.previous.map(cell),
                series: m
                    .series
                    .into_iter()
                    .map(|p| OrgMetricsPointDto {
                        bucket: p.bucket,
                        total: p.total,
                        median: p.median,
                        count: p.count,
                        people: p.people,
                    })
                    .collect(),
            })
            .collect(),
        reviews: board
            .reviews
            .into_iter()
            .map(|r| OrgMetricsReviewsDto {
                period: r.period,
                reviewers: r.reviewers,
                reviews: r.reviews,
                half: r.half,
                top: r.top,
            })
            .collect(),
        ai_rows: board.ai_rows,
    }
}
