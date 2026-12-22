//! What another gear may ask about an organization's tenant tree.
//!
//! `ProjectsOf` lists an organization's projects (ADR-0041 §1). The tree is
//! walked here and nowhere else -- `rollups::projects_of`, the same two levels
//! the portfolio walks -- so a gear that needs every project of an
//! organization (the components registry) asks rather than walking the tree
//! itself and growing its own idea of where projects sit.
//!
//! Published on the ClientHub at init, while account-management is the one
//! dependency it needs.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

// A kit's gear asks it too: the trait is the organization port's
// (`studio_kit_ports::org`).
pub use studio_kit_ports::org::{OrgProject, ProjectsOf};

/// The organizations gear's answer to [`ProjectsOf`].
pub struct TenantTreeProjects {
    am: Arc<dyn AccountManagementClient>,
}

impl TenantTreeProjects {
    pub fn new(am: Arc<dyn AccountManagementClient>) -> Self {
        Self { am }
    }
}

#[async_trait]
impl ProjectsOf for TenantTreeProjects {
    async fn projects_of(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> anyhow::Result<Vec<OrgProject>> {
        super::rollups::projects_of(self.am.as_ref(), ctx, org).await
    }
}

/// Whether this deployment draws a project's path at all (ADR-0079 §5), and
/// the steps of it the kits linked into this build declare: what a project
/// type's next step may be done by (`kit_registry/manifest.rs`).
pub use super::kit_parts::{path_on, steps as path_steps};
/// The project status port (ADR-0079 §4): what a kit's gear registers to
/// say its facts about a project's status and delivery path.
pub use super::status::{BuildFacts, Pull};
pub use super::status_port::{StatusContributor, StatusPart, StatusSource};
pub use super::status_read::{build_facts, deploys};
/// The rollup counts port (ADR-0079 §4): what a kit's gear publishes on the
/// ClientHub to fill a project's row in the portfolio and the projects table.
pub use studio_kit_ports::rollups::{ArtifactCounter, DocumentCounter, RowSignalSource};
#[cfg(test)]
pub use studio_kit_ports::rollups::{ProjectDocumentCounts, RowSignals, SpecSummary};
