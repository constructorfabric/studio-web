//! The kits' project creation port (`studio_kit_ports::project::ProjectCreation`,
//! ADR-0086 Amendment 1): a kit's gear creates a project in an organization
//! as Studio, with no person behind the request -- the Vendor code kit's
//! company project, made once the company accepted a vendor's share.
//!
//! It is the same creation run a person's request queues
//! (`project_create`, `organizations.project_create`), with a plan the kit
//! decided: the project in the organization's first workspace, or the one
//! the kit chose (`ensure_project_in`: the vendor's workspace in the company,
//! ADR-0086 Amendment 3), under the id the kit chose. Every step of that run checks what is there before it
//! writes, so a plan asked again under the same id brings the project made
//! before up to it (its sources and kits added, its fields set) instead of
//! making a second one.
//!
//! The kit has decided that it may; the port checks the proof it is handed
//! (`studio_kit_ports::reach::Reached`, ADR-0079 Amendment 3): its subject
//! reaches the organization (the company's owner accepting the share), or it
//! is a vendor organization's (the share's versions landing). The run acts
//! as this gear's service, as every creation run does.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use studio_kit_ports::project::{NewProject, ProjectCreation};
use studio_kit_ports::reach::Reached;
use toolkit::client_hub::{ClientHub, ClientScope};
use uuid::Uuid;

use super::project_create::{KitPick, Plan, SourcePick, TASK_TYPE, service_ctx};
use super::rollups::children_of;
use super::sdk::WORKSPACE_TENANT_TYPE;

/// studio-organizations' [`ProjectCreation`].
pub struct KitProjectCreation {
    pub am: Arc<dyn AccountManagementClient>,
    pub hub: Arc<ClientHub>,
}

/// The creation plan for `p` in `workspace`: what a person's request would
/// have approved, the kit's choices in it.
pub fn plan_of(p: &NewProject, workspace: Uuid) -> Plan {
    let mut config = Map::new();
    config.insert("mode".into(), json!("modernize"));
    config.insert("status".into(), json!("draft"));
    config.insert(
        "owner_id".into(),
        json!(p.owner_id.unwrap_or(p.asked_by).to_string()),
    );
    if let Some(kit) = p.project_type_kit.as_deref().filter(|k| !k.is_empty()) {
        config.insert("project_type_kit".into(), json!(kit));
    }
    if let Some(id) = p.project_type_id.as_deref().filter(|k| !k.is_empty()) {
        config.insert("project_type_id".into(), json!(id));
    }
    for (k, v) in &p.fields {
        config.insert(k.clone(), v.clone());
    }
    Plan {
        asked_by: p.asked_by,
        organization_id: p.organization_id,
        workspace_id: workspace,
        project_id: p.project_id,
        name: p.name.clone(),
        config,
        sources: p
            .sources
            .iter()
            .map(|s| SourcePick {
                connection_id: s.connection_id,
                // Recorded only: the run acts as the service, which resolves
                // the connection from the organization.
                holder: p.organization_id,
                full_path: s.full_path.clone(),
                clone_url: s.clone_url.clone(),
                branch: s.branch.clone(),
            })
            .collect(),
        repository: None,
        scaffold: None,
        prd: None,
        kits: p
            .kits
            .iter()
            .map(|slug| KitPick {
                slug: slug.clone(),
                version: None,
            })
            .collect(),
    }
}

/// One run per distinct plan: asking again with the same plan is the run
/// queued before; a plan with another source or field is a new run over the
/// same project.
pub fn idempotency_key(plan: &Plan) -> String {
    let body = serde_json::to_vec(plan).unwrap_or_default();
    let hash = Sha256::digest(&body);
    let short: String = hash.iter().take(12).map(|b| format!("{b:02x}")).collect();
    format!("{TASK_TYPE}:kit:{}:{short}", plan.project_id)
}

impl KitProjectCreation {
    /// The organization's workspaces, read as the service.
    async fn workspaces(&self, org: Uuid) -> anyhow::Result<Vec<Uuid>> {
        let ctx = service_ctx(org).map_err(|e| anyhow::anyhow!("{}", e.text()))?;
        Ok(
            children_of(self.am.as_ref(), &ctx, org, WORKSPACE_TENANT_TYPE)
                .await?
                .into_iter()
                .map(|(id, _)| id)
                .collect(),
        )
    }

    /// Queue the creation run of `p` in `workspace`: one run per plan.
    async fn queue(&self, p: NewProject, workspace: Uuid) -> anyhow::Result<Uuid> {
        let ctx = service_ctx(p.organization_id).map_err(|e| anyhow::anyhow!("{}", e.text()))?;
        let plan = plan_of(&p, workspace);
        let key = idempotency_key(&plan);
        let project = plan.project_id.to_string();
        let payload: Value = serde_json::to_value(&plan)?;
        let queue = self
            .hub
            .get_scoped::<dyn crate::tasks::TaskQueue>(&ClientScope::gts_id(
                crate::tasks::TASK_QUEUE_INSTANCE_ID,
            ))
            .map_err(|_| anyhow::anyhow!("studio-tasks is not running here"))?;
        queue
            .enqueue(
                &crate::tasks::core_reached(&ctx, plan.organization_id)?,
                crate::tasks::sdk::NewRun {
                    tenant: plan.organization_id,
                    task_type: TASK_TYPE,
                    payload,
                    partition_key: Some(&project),
                    idempotency_key: Some(&key),
                    coalesce_queued: false,
                    notify_workspace_id: None,
                },
            )
            .await
    }
}

impl KitProjectCreation {
    /// Refused unless `reached` admits the project's organization.
    async fn admitted(&self, reached: &Reached, p: &NewProject) -> anyhow::Result<()> {
        if super::vendor::admits(&self.am, reached, p.organization_id).await? {
            return Ok(());
        }
        anyhow::bail!(
            "a project is not made in organization {} for this caller: it reaches neither the \
             organization nor a vendor's",
            p.organization_id
        )
    }
}

#[async_trait]
impl ProjectCreation for KitProjectCreation {
    async fn ensure_project(&self, reached: &Reached, p: NewProject) -> anyhow::Result<Uuid> {
        self.admitted(reached, &p).await?;
        let Some(workspace) = self.workspaces(p.organization_id).await?.first().copied() else {
            anyhow::bail!(
                "the organization {} has no workspace to create the project in",
                p.organization_id
            );
        };
        self.queue(p, workspace).await
    }

    async fn ensure_project_in(
        &self,
        reached: &Reached,
        p: NewProject,
        workspace: Uuid,
    ) -> anyhow::Result<Uuid> {
        self.admitted(reached, &p).await?;
        if !self
            .workspaces(p.organization_id)
            .await?
            .contains(&workspace)
        {
            anyhow::bail!(
                "{workspace} is no workspace of the organization {}",
                p.organization_id
            );
        }
        self.queue(p, workspace).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit_registry::testing::{DEAL, NOTES};
    use studio_kit_ports::project::NewProjectSource;

    fn project() -> NewProject {
        let mut fields = Map::new();
        fields.insert("share".into(), json!("s1"));
        NewProject {
            organization_id: Uuid::from_u128(1),
            project_id: Uuid::from_u128(2),
            name: "Product".into(),
            asked_by: Uuid::from_u128(3),
            owner_id: Some(Uuid::from_u128(4)),
            project_type_kit: Some(DEAL.into()),
            project_type_id: Some("gts.x~".into()),
            fields,
            sources: vec![NewProjectSource {
                connection_id: Uuid::from_u128(5),
                full_path: "space/web".into(),
                clone_url: "https://git.example/space/web.git".into(),
                branch: Some("main".into()),
            }],
            kits: vec![NOTES.into()],
        }
    }

    #[test]
    fn a_kits_project_is_a_creation_plan_of_its_sources_type_and_fields() {
        let plan = plan_of(&project(), Uuid::from_u128(9));
        assert_eq!(plan.workspace_id, Uuid::from_u128(9));
        assert_eq!(plan.project_id, Uuid::from_u128(2));
        assert_eq!(plan.config["owner_id"], Uuid::from_u128(4).to_string());
        assert_eq!(plan.config["project_type_kit"], DEAL);
        assert_eq!(plan.config["share"], "s1");
        assert_eq!(plan.sources[0].full_path, "space/web");
        assert_eq!(plan.kits[0].slug, NOTES);
        assert!(plan.repository.is_none() && plan.prd.is_none());
        // The steps a re-run checks before writing: tenant, config, sources, kits, model.
        assert_eq!(
            super::super::project_create::steps_of(&plan),
            ["tenant", "config", "sources", "kits", "model"]
        );
    }

    #[test]
    fn the_same_plan_is_one_run_and_another_source_is_another() {
        let a = plan_of(&project(), Uuid::from_u128(9));
        assert_eq!(idempotency_key(&a), idempotency_key(&a.clone()));
        let mut more = project();
        more.sources.push(NewProjectSource {
            connection_id: Uuid::from_u128(5),
            full_path: "space/api".into(),
            clone_url: "https://git.example/space/api.git".into(),
            branch: None,
        });
        let b = plan_of(&more, Uuid::from_u128(9));
        assert_ne!(idempotency_key(&a), idempotency_key(&b));
        assert!(idempotency_key(&b).contains(&Uuid::from_u128(2).to_string()));
    }
}
