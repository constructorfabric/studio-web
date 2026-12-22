//! Project lifecycle's column on a project's row (the rollup counts port,
//! `studio_kit_ports::rollups`, ADR-0079 §4): the phase each project of a
//! workspace is in, read once for the workspace's organization -- the model
//! answers every project of it, and the rows keep the ones asked for. The
//! core names neither the column's source nor the kit.

use std::collections::HashMap;

use async_trait::async_trait;
use studio_kit_ports::composition::kit_on;
use studio_kit_ports::project::ProjectPhases;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::rollups::{RowContributor, RowPart, RowSource};
use studio_kit_ports::runtime::GEAR;
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use crate::phase::SLUG;

inventory::submit! {
    RowContributor {
        gear: GEAR,
        order: 30,
        source: &PhaseRows,
    }
}

struct PhaseRows;

#[async_trait]
impl RowSource for PhaseRows {
    async fn rows_in(
        &self,
        hub: &ClientHub,
        org: &Reached,
        _workspace: Uuid,
        projects: &[Uuid],
    ) -> HashMap<Uuid, RowPart> {
        // Switched off, or its function not started: no project has a phase.
        if !kit_on(SLUG) {
            return HashMap::new();
        }
        let Ok(phases) = hub.get::<dyn ProjectPhases>() else {
            return HashMap::new();
        };
        // Phases that cannot be read cost the phase, not the row.
        let phases = match phases.phases_in(org).await {
            Ok(phases) => phases.unwrap_or_default(),
            Err(e) => {
                tracing::warn!(organization_id = %org.tenant(), error = %e, "project-lifecycle: the projects' phases could not be read");
                return HashMap::new();
            }
        };
        rows_of(phases, projects)
    }
}

/// The rows of `projects` among the organization's `phases`: a project with
/// no phase has none on its row.
fn rows_of(mut phases: HashMap<Uuid, String>, projects: &[Uuid]) -> HashMap<Uuid, RowPart> {
    projects
        .iter()
        .filter_map(|p| {
            let phase = phases.remove(p)?;
            Some((
                *p,
                RowPart {
                    phase: Some(phase),
                    ..RowPart::default()
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_carries_its_own_projects_phase_only() {
        let (a, b, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let rows = rows_of(
            HashMap::from([(a, "build".to_owned()), (other, "run".to_owned())]),
            &[a, b],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[&a].phase.as_deref(), Some("build"));
        assert!(!rows.contains_key(&other));
    }
}
