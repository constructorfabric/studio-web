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
//! logo). What is **not** touched: the git provider's repositories (they are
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
//! tenant already deleted, and a session already ended is not listed, so a
//! cascade that stopped half way is finished by asking again.

use account_management_sdk::AccountManagementClient;
use anyhow::anyhow;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::rollups::children_of;
use super::sdk::{ORGANIZATION_TENANT_TYPE, PROJECT_TENANT_TYPE, WORKSPACE_TENANT_TYPE};
use crate::studio_session::sdk::ProjectSessionsClientV1;

/// The administration a workspace's or a project's deletion is asked as.
///
/// No privilege names projects (ADR-0019 retired `project.*`: reaching one is
/// membership). Changing what an organization is made of is the work
/// `people.manage` already stands for — an administrator's, which the owner
/// and the admin roles hold and an editor or a viewer does not.
pub const STRUCTURE_PRIVILEGE: &str = "people.manage";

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
}

impl Removed {
    fn add(&mut self, other: Removed) {
        self.workspaces += other.workspaces;
        self.projects += other.projects;
        self.sessions += other.sessions;
        self.deleted.extend(other.deleted);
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
        }
    }
}

/// The steps, over account-management and the session port.
pub struct Remover<'a> {
    pub am: &'a dyn AccountManagementClient,
    /// Absent where container sessions do not run: there is nothing to end.
    pub sessions: Option<&'a dyn ProjectSessionsClientV1>,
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

    /// End a project's sessions, then delete its tenant.
    async fn drop_project(&self, ctx: &SecurityContext, id: Uuid) -> Result<Removed, RemoveError> {
        let ended = match self.sessions {
            Some(sessions) => sessions
                .end_project_sessions(id)
                .await
                .map_err(RemoveError::Sessions)?,
            None => 0,
        };
        self.delete_tenant(ctx, id).await?;
        Ok(Removed {
            workspaces: 0,
            projects: 1,
            sessions: ended,
            deleted: vec![(id, PROJECT_TENANT_TYPE)],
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

#[cfg(test)]
#[path = "tenant_delete_tests.rs"]
mod tests;
