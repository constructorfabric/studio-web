//! The documents gear's columns on a project's row (the rollup counts port,
//! `studio_kit_ports::rollups`, ADR-0079 §4): the documents a project binds
//! and how its specs stand, counted for every project of a workspace at
//! once. The core asks it once per workspace and names neither column's
//! source.

use std::collections::HashMap;

use async_trait::async_trait;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::rollups::{DocumentCounter, RowContributor, RowPart, RowSource};
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

inventory::submit! {
    RowContributor {
        gear: "studio-documents",
        order: 10,
        source: &DocumentRows,
    }
}

struct DocumentRows;

#[async_trait]
impl RowSource for DocumentRows {
    async fn rows_in(
        &self,
        hub: &ClientHub,
        org: &Reached,
        workspace: Uuid,
        projects: &[Uuid],
    ) -> HashMap<Uuid, RowPart> {
        // No documents database here: the columns stay unknown.
        let Ok(counter) = hub.get::<dyn DocumentCounter>() else {
            return HashMap::new();
        };
        counter
            .project_documents(org.caller(), workspace, projects)
            .await
            .into_iter()
            .map(|(project, counts)| {
                (
                    project,
                    RowPart {
                        documents: counts.bindings,
                        specs: counts.specs,
                        ..RowPart::default()
                    },
                )
            })
            .collect()
    }
}
