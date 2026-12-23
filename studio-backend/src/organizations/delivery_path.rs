//! Stages 5-9 of a project's path from a delivering kit's steps
//! (`studio_kit_ports::path::DeliveryPath`, ADR-0079 §4): each stage is
//! declared and decided by its kit (`StatusWords::delivery_stages`), the core
//! assembles them (`project_path`); the build stage falls back to the CI
//! runs the sync of a project's repositories keeps
//! (`studio_kit_ports::artifacts::DeliveryEvidence`). The delivery kit's
//! crate (#1201) asks it for its `GET /project-path` stages. Moved here from
//! the sync's own module when the sync moved into the Project Git kit's crate
//! (#1201): it says no stage where no sync runs, as when the sync registered
//! it.

use std::sync::Arc;

use async_trait::async_trait;
use studio_kit_ports::artifacts::DeliveryEvidence;
use studio_kit_ports::path::{DeliveryPath, DeliveryStep, ProjectStageDto};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// Stages 5-9, resolved per call: the product record (the Project product
/// kit's, through `studio_kit_ports::product`, when it runs) and the synced
/// CI runs are read when asked, as a project's status reads them.
pub struct HubDeliveryPath(pub Arc<ClientHub>);

#[async_trait]
impl DeliveryPath for HubDeliveryPath {
    async fn delivery_stages(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        revision: Option<i64>,
        steps: &[DeliveryStep],
    ) -> anyhow::Result<Vec<ProjectStageDto>> {
        // No sync of the project's repositories runs here: no stage is said,
        // as when the sync was the one to answer.
        let Ok(evidence) = self.0.get::<dyn DeliveryEvidence>() else {
            return Ok(Vec::new());
        };
        let record = async {
            let products = self
                .0
                .get::<dyn studio_kit_ports::product::ProductDescriptions>()
                .ok()?;
            let record = products
                .product_record(ctx, &project.to_string())
                .await
                .ok()?;
            Some(super::product_record_facts(record.as_ref()))
        };
        let ci = async {
            let runs = evidence.ci_runs(ctx, &project.to_string()).await.ok()?;
            Some(super::git_status::last_build(runs))
        };
        let (record, ci) = tokio::join!(record, ci);
        let (product, check) = match &record {
            Some((product, check)) => (Some(product), check.as_ref()),
            None => (None, None),
        };
        let stages = crate::project_path::delivery_stages(&crate::project_path::DeliveryFacts {
            product,
            revision,
            check,
            ci: ci.as_ref(),
            path: Some(steps),
        });
        Ok(crate::project_path::stages_dto(&stages))
    }
}
