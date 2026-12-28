//! Deleting a project, a workspace, and what an organization holds.
//!
//! The three are account-management tenants, one under the other: a project
//! under a workspace (or straight under its organization, which the New
//! project wizard allows), a workspace under an organization.
//! account-management refuses to delete a tenant that still has children, and
//! that refusal stays the rule when nobody asked for more: a workspace with
//! projects in it is refused with how many, so the screen can offer to delete
//! them too. Asked for (`cascade`), the children go first, deepest first, each
//! through the same steps as deleting it alone.
//!
//! **What goes with a project.** Its IDE sessions end first — every one,
//! whoever it is for, because nobody could reach them afterwards and each
//! holds a clone of the project's repositories. Then its tenant, and with it
//! everything kept as its metadata (its configuration, its sources, its
//! logo). Then its graph: graph-storage keys every node, edge and type by
//! tenant, and a project is a tenant of its own, so whatever was written in
//! the project's tenant stays there until graph-storage is told to offboard
//! it ([`ProjectGraphs`]). That comes last because graph-storage refuses to
//! offboard a tenant the platform has not marked deleted. With it, the rows
//! the domain model's read model keeps under the project's tenant
//! ([`TenantReadModel`]). What is **not** touched: the git provider's repositories (they are
//! the organization's, and a project only pointed at them), and the cluster
//! namespaces of its environments (deleting what runs there is the cluster
//! owner's decision; the confirmation says so). Rows other gears keep under the
//! project's id stay where they are and are never asked for again: every
//! listing starts from account-management's tenant tree, where a deleted
//! tenant is not.
//!
//! **Who may.** Deleting a workspace or a project is running the organization
//! (ADR-0019 §2: the daily work of an administrator), not redefining it, so it
//! is asked of studio-user as administration with [`STRUCTURE_PRIVILEGE`] —
//! held by the owner and the admin roles, and by a platform administrator.
//! Deleting the organization itself stays its owner's or a platform
//! administrator's (ADR-0018 §6, `OrganizationService::may_delete`).
//!
//! Every step is idempotent: account-management answers the tombstone for a
//! tenant already deleted, a session already ended is not listed, and
//! graph-storage answers the same offboarding record however often it is
//! asked, so a cascade that stopped half way is finished by asking again.
//! One gap: a project deleted in a cascade is no longer listed as a child, so
//! a graph that could not be offboarded there is finished by deleting that
//! project again by its id (the tombstone still answers, through
//! account-management's retention window). The answer names those projects
//! ([`RemoveError::Graph`]).

use account_management_sdk::AccountManagementClient;
use anyhow::anyhow;
use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::rollups::children_of;
use super::sdk::{ORGANIZATION_TENANT_TYPE, PROJECT_TENANT_TYPE, WORKSPACE_TENANT_TYPE};
use crate::domain_model::mirror::TenantReadModel;
use crate::studio_session::sdk::ProjectSessionsClientV1;

/// The administration a workspace's or a project's deletion is asked as.
///
/// No privilege names projects (ADR-0019 retired `project.*`: reaching one is
/// membership). Changing what an organization is made of is the work
/// `people.manage` already stands for — an administrator's, which the owner
/// and the admin roles hold and an editor or a viewer does not.
pub const STRUCTURE_PRIVILEGE: &str = "people.manage";

/// What graph-storage reported for a project's tenant: its offboarding
/// record, as counts.
///
/// graph-storage deletes in the background once a tenant is fenced, so the
/// first answer is usually not `complete`: the tenant is fenced (nothing
/// reads or writes it any more) and the gear's worker removes the rows,
/// whether or not anybody asks again, and picks the deletion up after a
/// restart. Asking again only reads the record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GraphRemoval {
    /// Every row is gone.
    pub complete: bool,
    pub nodes: u64,
    pub edges: u64,
    pub types: u64,
    /// Every kind of row removed so far, the three above included.
    pub rows: u64,
    /// Deletion steps that failed in a row: non-zero means stuck, not
    /// merely running.
    pub failures: u32,
}

/// graph-storage's offboarding of a deleted project's tenant.
///
/// Implemented over the graph-storage client where the gear is linked
/// (`tenant_graph.rs`); absent elsewhere, and then there is no graph to
/// remove.
#[async_trait]
pub trait ProjectGraphs: Send + Sync {
    /// Start removing everything graph-storage holds for `project`'s tenant,
    /// or read how far that has come: asked as Studio, after
    /// account-management marked the tenant deleted. Idempotent.
    async fn offboard(&self, project: Uuid) -> anyhow::Result<GraphRemoval>;
}

/// A project's graph, as its deletion left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGraph {
    pub project: Uuid,
    /// The record, or why graph-storage could not be asked.
    pub outcome: Result<GraphRemoval, String>,
}

/// What a deletion took with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Removed {
    pub workspaces: usize,
    pub projects: usize,
    /// IDE sessions ended.
    pub sessions: usize,
    /// Every tenant deleted, with its type, in the order it went: what the
    /// portal is told about (`tenant.deleted`, one each).
    pub deleted: Vec<(Uuid, &'static str)>,
    /// Each project's graph offboarding, where graph-storage is linked.
    pub graphs: Vec<ProjectGraph>,
    /// Read-model rows (objects and edges) keyed by a deleted project's
    /// tenant, dropped.
    pub read_model_rows: u64,
}

impl Removed {
    fn add(&mut self, other: Removed) {
        self.workspaces += other.workspaces;
        self.projects += other.projects;
        self.sessions += other.sessions;
        self.deleted.extend(other.deleted);
        self.graphs.extend(other.graphs);
        self.read_model_rows += other.read_model_rows;
    }

    /// The projects whose graph graph-storage could not be asked to remove,
    /// and why.
    pub fn graph_failures(&self) -> Vec<(Uuid, String)> {
        self.graphs
            .iter()
            .filter_map(|g| g.outcome.as_ref().err().map(|e| (g.project, e.clone())))
            .collect()
    }

    /// The graph rows removed so far, summed over every project.
    pub fn graph_rows(&self) -> u64 {
        self.graphs
            .iter()
            .filter_map(|g| g.outcome.as_ref().ok())
            .map(|r| r.rows)
            .sum()
    }

    /// The projects whose graph is fenced and still being removed.
    pub fn graphs_pending(&self) -> usize {
        self.graphs
            .iter()
            .filter(|g| matches!(g.outcome, Ok(r) if !r.complete))
            .count()
    }

    /// `Err(RemoveError::Graph)` when a project's graph could not be
    /// offboarded: the tenants are gone either way, and the answer says
    /// which projects to delete again.
    pub fn graphs_settled(self) -> Result<Self, RemoveError> {
        let failed = self.graph_failures();
        if failed.is_empty() {
            Ok(self)
        } else {
            Err(RemoveError::Graph { failed })
        }
    }
}

/// Why a deletion did not happen.
#[derive(Debug)]
pub enum RemoveError {
    /// No tenant of that kind this caller reaches.
    NotFound,
    /// It still holds these, and the caller did not ask for them to go too.
    NotEmpty { workspaces: usize, projects: usize },
    /// The project's IDE sessions could not be ended, so it was not deleted.
    Sessions(anyhow::Error),
    /// account-management refused, or could not be asked.
    Refused(anyhow::Error),
    /// Everything was deleted, but graph-storage could not be asked to
    /// remove these projects' graphs. Deleting each project again by its id
    /// finishes it.
    Graph { failed: Vec<(Uuid, String)> },
}

impl RemoveError {
    pub fn message(&self) -> String {
        match self {
            Self::NotFound => "there is no such tenant for this caller".to_owned(),
            Self::NotEmpty {
                workspaces,
                projects,
            } => {
                let mut held = Vec::new();
                if *workspaces > 0 {
                    held.push(crate::plural::plural(
                        *workspaces,
                        "workspace",
                        "workspaces",
                    ));
                }
                if *projects > 0 {
                    held.push(crate::plural::plural(*projects, "project", "projects"));
                }
                format!(
                    "it still holds {}: delete them first, or ask for them to be deleted with it",
                    held.join(" and ")
                )
            }
            Self::Sessions(e) => format!("its IDE sessions could not be ended: {e:#}"),
            Self::Refused(e) => format!("{e:#}"),
            Self::Graph { failed, .. } => {
                let ids: Vec<String> = failed.iter().map(|(id, _)| id.to_string()).collect();
                let why = failed.first().map(|(_, e)| e.as_str()).unwrap_or_default();
                format!(
                    "deleted, but the knowledge graph of {} could not be removed yet ({why}); \
                     delete each again by its id to finish: {}",
                    crate::plural::plural(failed.len(), "project", "projects"),
                    ids.join(", ")
                )
            }
        }
    }
}

/// The steps, over account-management, the session port and graph-storage.
pub struct Remover<'a> {
    pub am: &'a dyn AccountManagementClient,
    /// Absent where container sessions do not run: there is nothing to end.
    pub sessions: Option<&'a dyn ProjectSessionsClientV1>,
    /// Absent where graph-storage is not linked: there is no graph.
    pub graphs: Option<&'a dyn ProjectGraphs>,
    /// The domain model's read model; absent without its database.
    pub read_model: Option<&'a dyn TenantReadModel>,
}

impl Remover<'_> {
    /// The tenant, when the caller reaches it and it is of `kind`.
    async fn require(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        kind: &str,
    ) -> Result<(), RemoveError> {
        let tenant = self
            .am
            .get_tenant(ctx, id)
            .await
            .map_err(|_| RemoveError::NotFound)?;
        if tenant.tenant_type.as_deref() == Some(kind) {
            Ok(())
        } else {
            Err(RemoveError::NotFound)
        }
    }

    async fn children(
        &self,
        ctx: &SecurityContext,
        parent: Uuid,
        kind: &str,
    ) -> Result<Vec<Uuid>, RemoveError> {
        Ok(children_of(self.am, ctx, parent, kind)
            .await
            .map_err(RemoveError::Refused)?
            .into_iter()
            .map(|(id, _)| id)
            .collect())
    }

    async fn delete_tenant(&self, ctx: &SecurityContext, id: Uuid) -> Result<(), RemoveError> {
        self.am
            .delete_tenant(ctx, id)
            .await
            .map(|_| ())
            .map_err(|e| RemoveError::Refused(anyhow!("cannot delete {id}: {e}")))
    }

    /// End a project's sessions, delete its tenant, then offboard its graph.
    ///
    /// The graph goes after the tenant because graph-storage offboards only a
    /// tenant the platform has marked deleted. Its failure does not stop
    /// the deletion — the tenant is gone and nothing would undo that — it is
    /// recorded in [`Removed::graphs`] and logged, and the caller answers
    /// with it ([`Removed::graphs_settled`]).
    async fn drop_project(&self, ctx: &SecurityContext, id: Uuid) -> Result<Removed, RemoveError> {
        let ended = match self.sessions {
            Some(sessions) => sessions
                .end_project_sessions(id)
                .await
                .map_err(RemoveError::Sessions)?,
            None => 0,
        };
        self.delete_tenant(ctx, id).await?;
        let graphs = match self.graphs {
            Some(graphs) => vec![offboard_graph(graphs, id).await],
            None => Vec::new(),
        };
        let read_model_rows = match self.read_model {
            Some(read_model) => forget_rows(read_model, id).await,
            None => 0,
        };
        Ok(Removed {
            workspaces: 0,
            projects: 1,
            sessions: ended,
            deleted: vec![(id, PROJECT_TENANT_TYPE)],
            graphs,
            read_model_rows,
        })
    }

    /// Delete one project.
    pub async fn project(&self, ctx: &SecurityContext, id: Uuid) -> Result<Removed, RemoveError> {
        self.require(ctx, id, PROJECT_TENANT_TYPE).await?;
        self.drop_project(ctx, id).await
    }

    /// Delete a workspace; with `cascade`, its projects first.
    pub async fn workspace(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        cascade: bool,
    ) -> Result<Removed, RemoveError> {
        self.require(ctx, id, WORKSPACE_TENANT_TYPE).await?;
        self.drop_workspace(ctx, id, cascade).await
    }

    async fn drop_workspace(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
        cascade: bool,
    ) -> Result<Removed, RemoveError> {
        let projects = self.children(ctx, id, PROJECT_TENANT_TYPE).await?;
        if !projects.is_empty() && !cascade {
            return Err(RemoveError::NotEmpty {
                workspaces: 0,
                projects: projects.len(),
            });
        }
        let mut removed = Removed::default();
        for project in projects {
            removed.add(self.drop_project(ctx, project).await?);
        }
        self.delete_tenant(ctx, id).await?;
        removed.workspaces += 1;
        removed.deleted.push((id, WORKSPACE_TENANT_TYPE));
        Ok(removed)
    }

    /// Empty an organization before its own deletion: refused while it holds
    /// a workspace or a project, unless `cascade`, and then every project
    /// (straight under it, and in each workspace) and every workspace goes.
    /// The organization's tenant itself is not deleted here: its memberships
    /// go before it (`OrganizationService::delete`).
    pub async fn organization_contents(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        cascade: bool,
    ) -> Result<Removed, RemoveError> {
        self.require(ctx, org, ORGANIZATION_TENANT_TYPE).await?;
        let workspaces = self.children(ctx, org, WORKSPACE_TENANT_TYPE).await?;
        let direct = self.children(ctx, org, PROJECT_TENANT_TYPE).await?;
        if !cascade {
            if workspaces.is_empty() && direct.is_empty() {
                return Ok(Removed::default());
            }
            let mut projects = direct.len();
            for workspace in &workspaces {
                projects += self
                    .children(ctx, *workspace, PROJECT_TENANT_TYPE)
                    .await?
                    .len();
            }
            return Err(RemoveError::NotEmpty {
                workspaces: workspaces.len(),
                projects,
            });
        }
        let mut removed = Removed::default();
        for project in direct {
            removed.add(self.drop_project(ctx, project).await?);
        }
        for workspace in workspaces {
            removed.add(self.drop_workspace(ctx, workspace, true).await?);
        }
        Ok(removed)
    }
}

/// Drop the read-model rows keyed by `project`'s tenant, logging how many.
/// A failure is logged and the deletion stands: the rows of a deleted tenant
/// are no longer reached, and deleting the project again drops them.
async fn forget_rows(read_model: &dyn TenantReadModel, project: Uuid) -> u64 {
    match read_model.forget_tenant(project).await {
        Ok(rows) => {
            if rows.objects + rows.edges > 0 {
                tracing::info!(
                    project = %project,
                    objects_removed = rows.objects,
                    edges_removed = rows.edges,
                    "studio-organizations: the project's read-model rows are dropped"
                );
            }
            rows.objects + rows.edges
        }
        Err(e) => {
            tracing::warn!(
                project = %project,
                error = %format!("{e:#}"),
                "studio-organizations: the project's read-model rows could not be dropped; \
                 deleting the project again drops them"
            );
            0
        }
    }
}

/// Ask graph-storage to offboard `project`'s tenant, logging what it said.
async fn offboard_graph(graphs: &dyn ProjectGraphs, project: Uuid) -> ProjectGraph {
    let outcome = match graphs.offboard(project).await {
        Ok(removal) => {
            tracing::info!(
                project = %project,
                complete = removal.complete,
                nodes_removed = removal.nodes,
                edges_removed = removal.edges,
                types_removed = removal.types,
                rows_removed = removal.rows,
                failed_steps = removal.failures,
                "studio-organizations: the project's graph is offboarded{}",
                if removal.complete { "" } else { " (graph-storage removes the rest in the background)" }
            );
            Ok(removal)
        }
        Err(e) => {
            tracing::error!(
                project = %project,
                error = %format!("{e:#}"),
                "studio-organizations: the project is deleted and its graph could not be \
                 offboarded; deleting the project again finishes it"
            );
            Err(format!("{e:#}"))
        }
    };
    ProjectGraph { project, outcome }
}

#[cfg(test)]
#[path = "tenant_delete_tests.rs"]
mod tests;
