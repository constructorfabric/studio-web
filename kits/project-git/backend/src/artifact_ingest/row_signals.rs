//! The Git kit's answer to the core's rollup counts port (ADR-0079 §4): a
//! project's review and pull request signals, as its row in the projects
//! table says them, and its columns on that row ([`GitRows`]): the findings
//! its detectors recorded and those signals, counted for every project of a
//! workspace at once. The core names neither column's source.

use std::collections::HashMap;

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::port::{ProjectSignalSource, ProjectSignals};
use super::service::IngestService;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::rollups::{
    ACTIVITY_DAYS, ArtifactCounter, LastEvent, PullCounts, RowContributor, RowPart,
    RowSignalSource, RowSignals, RowSource,
};

/// The node type a detector writes its verdicts as: what a row's findings
/// column counts.
const FINDING_TYPE_LEAF: &str = "spec_finding";

inventory::submit! {
    RowContributor {
        gear: "studio-artifact-ingest",
        order: 20,
        source: &GitRows,
    }
}

/// The findings and signals columns of a workspace's projects: one count of
/// the findings and one read of the signals, side by side, for all of them.
struct GitRows;

#[async_trait]
impl RowSource for GitRows {
    async fn rows_in(
        &self,
        hub: &ClientHub,
        org: &Reached,
        _workspace: Uuid,
        projects: &[Uuid],
    ) -> HashMap<Uuid, RowPart> {
        let ctx = org.caller();
        let scopes: Vec<String> = projects.iter().map(Uuid::to_string).collect();
        let findings = async {
            match hub.get::<dyn ArtifactCounter>() {
                Ok(counter) => {
                    counter
                        .count_nodes_in_projects(ctx, FINDING_TYPE_LEAF, &scopes)
                        .await
                }
                Err(_) => HashMap::new(),
            }
        };
        let signals = async {
            match hub.get::<dyn RowSignalSource>() {
                Ok(source) => source.row_signals_in(ctx, &scopes, ACTIVITY_DAYS).await,
                Err(_) => HashMap::new(),
            }
        };
        let (mut findings, mut signals) = tokio::join!(findings, signals);
        projects
            .iter()
            .zip(&scopes)
            .map(|(project, scope)| {
                (
                    *project,
                    RowPart {
                        findings: findings.remove(scope),
                        signals: signals.remove(scope),
                        ..RowPart::default()
                    },
                )
            })
            .collect()
    }
}

/// A project's signals as its row says them: pull requests only when any
/// was ever synced, the last event as the feed words it.
pub fn row_of(s: ProjectSignals) -> RowSignals {
    RowSignals {
        open_findings: s.open_findings,
        open_comments: s.open_comments,
        pulls: s.pulls_known.then_some(PullCounts {
            open: s.pulls.open,
            merged: s.pulls.merged,
            days: s.pulls.days,
        }),
        last_event: s.last_event.map(|e| LastEvent {
            event: e.event,
            subject: e.subject,
            recorded: e.recorded,
        }),
    }
}

#[async_trait]
impl RowSignalSource for IngestService {
    async fn row_signals_in(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
        days: usize,
    ) -> HashMap<String, RowSignals> {
        ProjectSignalSource::project_signals_in(self, ctx, projects, days)
            .await
            .into_iter()
            .map(|(project, s)| (project, row_of(s)))
            .collect()
    }
}
