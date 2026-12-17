//! Stages 5-9 of a project's path from a delivering kit's steps
//! (`studio_kit_ports::path::DeliveryPath`, ADR-0079 §4): the stage ids, their
//! order and their rules are the core's (`project_path`); the build stage
//! falls back to the CI runs this gear keeps, so it answers the port. The
//! delivery kit's crate (#1201) asks it for its `GET /project-path` stages.

use std::sync::Arc;

use async_trait::async_trait;
use studio_kit_ports::path::{DeliveryPath, DeliveryStep, ProjectStageDto};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// Stages 5-9, resolved per call: the product record (the Project product
/// kit's, through `studio_kit_ports::product`, when it runs) and this gear's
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
        let record = async {
            let products = self
                .0
                .get::<dyn studio_kit_ports::product::ProductDescriptions>()
                .ok()?;
            let record = products
                .product_record(ctx, &project.to_string())
                .await
                .ok()?;
            Some(crate::organizations::product_record_facts(record.as_ref()))
        };
        let ci = async {
            let evidence = self.0.get::<dyn super::port::DeliveryEvidence>().ok()?;
            let runs = evidence.ci_runs(ctx, &project.to_string()).await.ok()?;
            Some(super::port::last_build(runs))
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
