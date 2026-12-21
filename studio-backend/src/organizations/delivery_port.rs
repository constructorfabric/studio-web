//! The delivering kit's part of a project's status, through the ports
//! (`studio_kit_ports::path`, ADR-0079 §4, "Project status"), so the core
//! names no delivering kit: [`DeliveryStatus`] reads the
//! [`ProjectDeliveryStages`] and [`ProjectDeployments`] it registered on the
//! ClientHub. Without the kit neither is there, and the part says nothing.
//! The stages themselves are the core's (`project_path`), laid over the
//! kit's steps by `studio_kit_ports::path::DeliveryPath`, which the sync
//! (`artifact_ingest::delivery_path`) answers: it holds the CI runs.

use async_trait::async_trait;
use studio_kit_ports::path::{ProjectDeliveryStages, ProjectDeployments};
use toolkit::client_hub::ClientHub;

use super::port::{StatusContributor, StatusPart, StatusSource, deploys};
use studio_kit_ports::reach::Reached;

// The delivering kit's part of a project's status: stages 5-9 as Releases
// says them, and the project's deployments.
inventory::submit! {
    StatusContributor {
        gear: "studio-organizations",
        order: 40,
        source: &DeliveryStatus,
    }
}

/// The delivering kit's part of a project's status, read through the ports.
pub struct DeliveryStatus;

#[async_trait]
impl StatusSource for DeliveryStatus {
    async fn read(&self, hub: &ClientHub, reached: &Reached) -> StatusPart {
        let (ctx, project) = (reached.caller(), reached.tenant());
        // Stages 5-9 as Releases says them, read as the organizations gear.
        // A refused read is said in the log: without it the Overview falls
        // back to the CI runs and stops agreeing with Releases, and nothing
        // said why (TEST, 2026-12-02).
        let delivery = async {
            let port = hub.get::<dyn ProjectDeliveryStages>().ok()?;
            let stages = port
                .delivery_stages(ctx, project)
                .await
                .inspect_err(|e| {
                    tracing::warn!(
                        %project,
                        error = %format!("{e:#}"),
                        "studio-organizations: the project's delivery path could not be read for its status"
                    );
                })
                .ok()?;
            // None said (no path port behind the kit): this status's own
            // rules over the product and the CI runs then say them. Only the
            // stages this core numbers are said (`project_path::stage_of`).
            let stages: Vec<_> = stages
                .into_iter()
                .filter(|s| crate::project_path::stage_of(s).is_some())
                .collect();
            (!stages.is_empty()).then_some(stages)
        };
        let deployments = async {
            let port = hub.get::<dyn ProjectDeployments>().ok()?;
            port.deployments_page(ctx, project)
                .await
                .ok()
                .map(|page| deploys(&page))
        };
        let (delivery, deployments) = tokio::join!(delivery, deployments);
        StatusPart {
            delivery,
            deployments,
            ..StatusPart::default()
        }
    }
}
