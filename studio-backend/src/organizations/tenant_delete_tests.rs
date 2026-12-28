//! Deleting a project, a workspace and what an organization holds: who may,
//! what is refused without a cascade, and what goes, in which order, with one.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    TenantId, TenantStatus, UpdateTenantRequest, UpsertMetadataRequest,
};
use async_trait::async_trait;
use gts::GtsTypeId;
use time::OffsetDateTime;
use toolkit_canonical_errors::CanonicalError;
use toolkit_odata::{ODataQuery, Page, PageInfo};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{GraphRemoval, ProjectGraphs, RemoveError, Remover, STRUCTURE_PRIVILEGE};
use crate::organizations::creation::Creation;
use crate::organizations::sdk::{
    ORGANIZATION_TENANT_TYPE, PROJECT_TENANT_TYPE, WORKSPACE_TENANT_TYPE,
};
use crate::organizations::service::OrganizationService;
use crate::studio_session::sdk::ProjectSessionsClientV1;

const ORG: Uuid = Uuid::from_u128(0x0a);
const WS: Uuid = Uuid::from_u128(0x1a);
const EMPTY_WS: Uuid = Uuid::from_u128(0x2a);
const P1: Uuid = Uuid::from_u128(0x101);
const P2: Uuid = Uuid::from_u128(0x102);
/// A project straight under the organization, as the wizard allows.
const P_DIRECT: Uuid = Uuid::from_u128(0x103);

fn tenant(id: Uuid, parent: Option<Uuid>, tenant_type: &str) -> Tenant {
    let now = OffsetDateTime::now_utc();
    Tenant {
        id: TenantId(id),
        name: format!("t-{id}"),
        status: TenantStatus::Active,
        tenant_type: Some(tenant_type.to_owned()),
        parent_id: parent.map(TenantId),
        self_managed: false,
        depth: 1,
        child_count: 0,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    }
}

/// An organization's tree that deletes as account-management does: a tenant
/// with a live child is refused, a deleted one is no longer listed, and
/// reading or deleting it again answers its tombstone.
struct Tree {
    tenants: Mutex<HashMap<Uuid, (Option<Uuid>, &'static str)>>,
    /// The deleted ones, as their tombstones answer.
    gone: Mutex<HashMap<Uuid, (Option<Uuid>, &'static str)>>,
    deleted: Mutex<Vec<Uuid>>,
    /// Each tenant created: who asked (their subject type) and its parent.
    created: Mutex<Vec<(Option<String>, Option<Uuid>)>>,
    /// Refuse a person's `create_tenant` under the root, as the root-home
    /// rule of the PDP does (#1331).
    root_for_services_only: bool,
}

impl Tree {
    fn new(with_direct: bool) -> Arc<Self> {
        let mut tenants = HashMap::from([
            (ORG, (None, ORGANIZATION_TENANT_TYPE)),
            (WS, (Some(ORG), WORKSPACE_TENANT_TYPE)),
            (EMPTY_WS, (Some(ORG), WORKSPACE_TENANT_TYPE)),
            (P1, (Some(WS), PROJECT_TENANT_TYPE)),
            (P2, (Some(WS), PROJECT_TENANT_TYPE)),
        ]);
        if with_direct {
            tenants.insert(P_DIRECT, (Some(ORG), PROJECT_TENANT_TYPE));
        }
        Arc::new(Self {
            tenants: Mutex::new(tenants),
            gone: Mutex::new(HashMap::new()),
            deleted: Mutex::new(Vec::new()),
            created: Mutex::new(Vec::new()),
            root_for_services_only: true,
        })
    }

    fn deleted(&self) -> Vec<Uuid> {
        self.deleted.lock().unwrap().clone()
    }

    fn live(&self, id: Uuid) -> bool {
        self.tenants.lock().unwrap().contains_key(&id)
    }
}

fn tombstone(id: Uuid, parent: Option<Uuid>, tenant_type: &str) -> Tenant {
    Tenant {
        status: TenantStatus::Deleted,
        deleted_at: Some(OffsetDateTime::now_utc()),
        ..tenant(id, parent, tenant_type)
    }
}

fn missing() -> CanonicalError {
    CanonicalError::internal("no such tenant").create()
}

#[async_trait]
impl AccountManagementClient for Tree {
    async fn create_tenant(
        &self,
        ctx: &SecurityContext,
        req: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        let asker = ctx.subject_type().map(str::to_owned);
        if self.root_for_services_only && asker.as_deref() != Some("service") {
            return Err(
                crate::organizations::rest::OrganizationError::permission_denied()
                    .with_reason("ROOT_NOT_REACHED")
                    .create(),
            );
        }
        let parent = req.parent_id;
        self.created.lock().unwrap().push((asker, Some(parent)));
        self.tenants
            .lock()
            .unwrap()
            .insert(req.child_id, (Some(parent), ORGANIZATION_TENANT_TYPE));
        Ok(tenant(req.child_id, Some(parent), ORGANIZATION_TENANT_TYPE))
    }
    async fn get_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        if let Some((parent, kind)) = self.tenants.lock().unwrap().get(&id) {
            return Ok(tenant(id, *parent, kind));
        }
        let gone = self.gone.lock().unwrap();
        let (parent, kind) = gone.get(&id).ok_or_else(missing)?;
        Ok(tombstone(id, *parent, kind))
    }
    async fn list_children(
        &self,
        _: &SecurityContext,
        parent: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<Tenant>, CanonicalError> {
        let mut items: Vec<Tenant> = self
            .tenants
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, (p, _))| *p == Some(parent))
            .map(|(id, (p, kind))| tenant(*id, *p, kind))
            .collect();
        items.sort_by_key(|t| t.id.0);
        Ok(Page::new(
            items,
            PageInfo {
                next_cursor: None,
                prev_cursor: None,
                limit: 200,
            },
        ))
    }
    async fn update_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: UpdateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn suspend_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn unsuspend_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn delete_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        if let Some((parent, kind)) = self.gone.lock().unwrap().get(&id) {
            return Ok(tombstone(id, *parent, kind));
        }
        let mut tenants = self.tenants.lock().unwrap();
        if tenants.values().any(|(p, _)| *p == Some(id)) {
            return Err(CanonicalError::internal("the tenant still has children").create());
        }
        let (parent, kind) = tenants.remove(&id).ok_or_else(missing)?;
        self.gone.lock().unwrap().insert(id, (parent, kind));
        self.deleted.lock().unwrap().push(id);
        Ok(tombstone(id, parent, kind))
    }
    async fn create_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: IdpNewUser,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn get_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn list_users(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: ListUsersQuery,
    ) -> Result<Page<IdpUser>, CanonicalError> {
        unimplemented!()
    }
    async fn delete_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
    async fn update_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
        _: IdpUserPatch,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn create_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: String,
        _: Vec<String>,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!()
    }
    async fn list_service_accounts(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Vec<IdpServiceAccountSummary>, CanonicalError> {
        unimplemented!()
    }
    async fn rotate_service_account_secret(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!()
    }
    async fn revoke_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
    async fn get_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<MetadataEntry, CanonicalError> {
        Err(CanonicalError::internal("no metadata here").create())
    }
    async fn resolve_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<Option<MetadataEntry>, CanonicalError> {
        Ok(None)
    }
    async fn list_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<MetadataEntry>, CanonicalError> {
        unimplemented!()
    }
    async fn upsert_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: UpsertMetadataRequest,
    ) -> Result<MetadataEntry, CanonicalError> {
        unimplemented!()
    }
    async fn delete_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
}

/// The session gear: which projects' sessions were ended, two sessions each.
#[derive(Default)]
struct Sessions {
    ended: Mutex<Vec<Uuid>>,
    fails: bool,
}

#[async_trait]
impl ProjectSessionsClientV1 for Sessions {
    async fn end_project_sessions(&self, project_id: Uuid) -> anyhow::Result<usize> {
        if self.fails {
            anyhow::bail!("the runtime is unreachable");
        }
        self.ended.lock().unwrap().push(project_id);
        Ok(2)
    }
}

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xC0))
        .subject_type("user")
        .subject_tenant_id(ORG)
        .build()
        .expect("security context")
}

#[tokio::test]
async fn a_project_ends_its_sessions_then_its_tenant_goes() {
    let tree = Tree::new(false);
    let sessions = Sessions::default();
    let remover = Remover {
        am: &*tree,
        sessions: Some(&sessions),
        graphs: None,
        read_model: None,
    };
    let removed = remover.project(&ctx(), P1).await.unwrap();
    assert_eq!((removed.projects, removed.sessions), (1, 2));
    assert_eq!(removed.deleted, vec![(P1, PROJECT_TENANT_TYPE)]);
    assert_eq!(*sessions.ended.lock().unwrap(), vec![P1]);
    assert_eq!(tree.deleted(), vec![P1]);
    assert!(tree.live(WS));
}

#[tokio::test]
async fn a_project_whose_sessions_cannot_end_stays() {
    let tree = Tree::new(false);
    let sessions = Sessions {
        fails: true,
        ..Sessions::default()
    };
    let remover = Remover {
        am: &*tree,
        sessions: Some(&sessions),
        graphs: None,
        read_model: None,
    };
    let error = remover.project(&ctx(), P1).await.unwrap_err();
    assert!(matches!(error, RemoveError::Sessions(_)));
    assert!(tree.live(P1));
}

#[tokio::test]
async fn only_a_project_is_deleted_as_a_project() {
    let tree = Tree::new(false);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: None,
        read_model: None,
    };
    // A workspace or an organization named as a project is not one.
    assert!(matches!(
        remover.project(&ctx(), EMPTY_WS).await,
        Err(RemoveError::NotFound)
    ));
    assert!(matches!(
        remover.project(&ctx(), ORG).await,
        Err(RemoveError::NotFound)
    ));
    // Nor is one the caller does not reach.
    assert!(matches!(
        remover.project(&ctx(), Uuid::from_u128(0xdead)).await,
        Err(RemoveError::NotFound)
    ));
    assert!(tree.deleted().is_empty());
}

#[tokio::test]
async fn a_workspace_with_projects_is_refused_with_how_many_unless_they_go_too() {
    let tree = Tree::new(false);
    let sessions = Sessions::default();
    let remover = Remover {
        am: &*tree,
        sessions: Some(&sessions),
        graphs: None,
        read_model: None,
    };
    let refused = remover.workspace(&ctx(), WS, false).await.unwrap_err();
    assert!(matches!(
        refused,
        RemoveError::NotEmpty {
            workspaces: 0,
            projects: 2
        }
    ));
    assert!(refused.message().contains("2 projects"));
    assert!(tree.deleted().is_empty());

    let removed = remover.workspace(&ctx(), WS, true).await.unwrap();
    assert_eq!(
        (removed.workspaces, removed.projects, removed.sessions),
        (1, 2, 4)
    );
    // The projects first, the workspace last.
    assert_eq!(tree.deleted(), vec![P1, P2, WS]);
    assert_eq!(removed.deleted.last(), Some(&(WS, WORKSPACE_TENANT_TYPE)));
}

#[tokio::test]
async fn an_empty_workspace_goes_without_a_cascade() {
    let tree = Tree::new(false);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: None,
        read_model: None,
    };
    let removed = remover.workspace(&ctx(), EMPTY_WS, false).await.unwrap();
    assert_eq!((removed.workspaces, removed.projects), (1, 0));
    assert_eq!(tree.deleted(), vec![EMPTY_WS]);
}

#[tokio::test]
async fn an_organization_names_everything_it_holds_and_with_a_cascade_empties() {
    let tree = Tree::new(true);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: None,
        read_model: None,
    };
    let refused = remover
        .organization_contents(&ctx(), ORG, false)
        .await
        .unwrap_err();
    assert!(matches!(
        refused,
        RemoveError::NotEmpty {
            workspaces: 2,
            projects: 3
        }
    ));
    assert!(tree.deleted().is_empty());

    let removed = remover
        .organization_contents(&ctx(), ORG, true)
        .await
        .unwrap();
    assert_eq!((removed.workspaces, removed.projects), (2, 3));
    let deleted = tree.deleted();
    assert_eq!(deleted.len(), 5);
    // Every project before the workspace that held it; the organization
    // itself is the service's to delete, after its memberships.
    let at = |id| deleted.iter().position(|d| *d == id).unwrap();
    assert!(at(P1) < at(WS) && at(P2) < at(WS));
    assert!(tree.live(ORG));
}

#[tokio::test]
async fn an_empty_organization_has_nothing_to_empty() {
    let tree = Tree::new(false);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: None,
        read_model: None,
    };
    remover.workspace(&ctx(), WS, true).await.unwrap();
    remover.workspace(&ctx(), EMPTY_WS, false).await.unwrap();
    let removed = remover
        .organization_contents(&ctx(), ORG, false)
        .await
        .unwrap();
    assert_eq!(removed, super::Removed::default());
    // A workspace is not an organization.
    let tree = Tree::new(false);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: None,
        read_model: None,
    };
    assert!(matches!(
        remover.organization_contents(&ctx(), WS, true).await,
        Err(RemoveError::NotFound)
    ));
}

// --- the project's graph: graph-storage offboards its tenant ---

/// graph-storage's offboarding: each project asked about, and whether its
/// tenant was still live in `tree` when it was; refuses while `down`.
struct Graphs {
    tree: Arc<Tree>,
    asked: Mutex<Vec<(Uuid, bool)>>,
    down: Mutex<bool>,
}

impl Graphs {
    fn new(tree: &Arc<Tree>, down: bool) -> Arc<Self> {
        Arc::new(Self {
            tree: tree.clone(),
            asked: Mutex::default(),
            down: Mutex::new(down),
        })
    }

    fn asked(&self) -> Vec<Uuid> {
        self.asked.lock().unwrap().iter().map(|(p, _)| *p).collect()
    }
}

#[async_trait]
impl ProjectGraphs for Graphs {
    async fn offboard(&self, project: Uuid) -> anyhow::Result<GraphRemoval> {
        self.asked
            .lock()
            .unwrap()
            .push((project, self.tree.live(project)));
        if *self.down.lock().unwrap() {
            anyhow::bail!("graph-storage: the database is down");
        }
        Ok(GraphRemoval {
            complete: false,
            nodes: 4,
            edges: 2,
            types: 1,
            rows: 8,
            failures: 0,
        })
    }
}

#[tokio::test]
async fn a_projects_graph_is_offboarded_once_its_tenant_is_gone() {
    let tree = Tree::new(false);
    let graphs = Graphs::new(&tree, false);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: Some(&*graphs),
        read_model: None,
    };
    let removed = remover.project(&ctx(), P1).await.unwrap();
    // After the tenant went: graph-storage offboards only a deleted tenant.
    assert_eq!(*graphs.asked.lock().unwrap(), vec![(P1, false)]);
    assert_eq!(removed.graphs.len(), 1);
    assert_eq!(removed.graphs[0].project, P1);
    assert_eq!(
        (removed.graph_rows(), removed.graphs_pending()),
        (8, 1),
        "the record as counts; the gear removes the rest in the background"
    );
    assert!(removed.graph_failures().is_empty());
    assert!(removed.graphs_settled().is_ok());
}

#[tokio::test]
async fn a_project_whose_sessions_cannot_end_keeps_its_graph_too() {
    let tree = Tree::new(false);
    let graphs = Graphs::new(&tree, false);
    let sessions = Sessions {
        fails: true,
        ..Sessions::default()
    };
    let remover = Remover {
        am: &*tree,
        sessions: Some(&sessions),
        graphs: Some(&*graphs),
        read_model: None,
    };
    remover.project(&ctx(), P1).await.unwrap_err();
    assert!(tree.live(P1));
    assert!(graphs.asked().is_empty());
}

#[tokio::test]
async fn a_graph_that_cannot_be_offboarded_is_named_and_finished_by_deleting_again() {
    let tree = Tree::new(false);
    let graphs = Graphs::new(&tree, true);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: Some(&*graphs),
        read_model: None,
    };
    let removed = remover.project(&ctx(), P1).await.unwrap();
    // The tenant is gone either way: nothing would undo that.
    assert!(!tree.live(P1));
    let failed = removed.graph_failures();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, P1);
    let Err(error) = removed.graphs_settled() else {
        panic!("a graph left behind was answered as settled");
    };
    assert!(matches!(error, RemoveError::Graph { .. }));
    let message = error.message();
    assert!(message.contains(&P1.to_string()), "{message}");
    assert!(message.contains("database is down"), "{message}");

    // Asked again, as the answer says: the tombstone still reads as the
    // project, its tenant's deletion answers the same, and the graph goes.
    *graphs.down.lock().unwrap() = false;
    let again = remover.project(&ctx(), P1).await.unwrap();
    assert!(again.graph_failures().is_empty());
    assert_eq!(graphs.asked(), vec![P1, P1]);
    assert_eq!(tree.deleted(), vec![P1], "deleted once");
}

#[tokio::test]
async fn a_cascade_offboards_every_projects_graph_and_no_workspaces() {
    let tree = Tree::new(true);
    let graphs = Graphs::new(&tree, false);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: Some(&*graphs),
        read_model: None,
    };
    let removed = remover.workspace(&ctx(), WS, true).await.unwrap();
    assert_eq!(graphs.asked(), vec![P1, P2]);
    assert_eq!(removed.graph_rows(), 16);

    let removed = remover
        .organization_contents(&ctx(), ORG, true)
        .await
        .unwrap();
    // What was left: the project straight under the organization.
    assert_eq!(graphs.asked(), vec![P1, P2, P_DIRECT]);
    assert_eq!(removed.graphs.len(), 1);
    assert!(
        graphs.asked.lock().unwrap().iter().all(|(_, live)| !live),
        "each asked after its tenant went"
    );
}

#[tokio::test]
async fn a_cascade_goes_on_past_a_graph_it_could_not_offboard_and_names_each() {
    let tree = Tree::new(false);
    let graphs = Graphs::new(&tree, true);
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: Some(&*graphs),
        read_model: None,
    };
    let removed = remover.workspace(&ctx(), WS, true).await.unwrap();
    assert_eq!(tree.deleted(), vec![P1, P2, WS]);
    assert_eq!(removed.workspaces, 1);
    let Err(RemoveError::Graph { failed }) = removed.graphs_settled() else {
        panic!("the graphs left behind were not named");
    };
    assert_eq!(
        failed.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
        vec![P1, P2]
    );
}

/// The read model: the tenants whose rows were dropped, three rows each the
/// first time and none after; fails while `down`.
#[derive(Default)]
struct ReadModel {
    forgotten: Mutex<Vec<Uuid>>,
    down: bool,
}

#[async_trait]
impl crate::domain_model::mirror::TenantReadModel for ReadModel {
    async fn forget_tenant(
        &self,
        tenant: Uuid,
    ) -> anyhow::Result<crate::domain_model::mirror::ForgottenRows> {
        if self.down {
            anyhow::bail!("the read model's database is down");
        }
        let mut forgotten = self.forgotten.lock().unwrap();
        let first = !forgotten.contains(&tenant);
        forgotten.push(tenant);
        Ok(crate::domain_model::mirror::ForgottenRows {
            objects: if first { 2 } else { 0 },
            edges: u64::from(first),
        })
    }
}

#[tokio::test]
async fn a_projects_read_model_rows_go_with_it_and_a_failure_does_not_stop_it() {
    let tree = Tree::new(false);
    let read_model = ReadModel::default();
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: None,
        read_model: Some(&read_model),
    };
    let removed = remover.workspace(&ctx(), WS, true).await.unwrap();
    assert_eq!(*read_model.forgotten.lock().unwrap(), vec![P1, P2]);
    assert_eq!(removed.read_model_rows, 6);
    // Asked again: nothing left.
    assert_eq!(
        remover.project(&ctx(), P1).await.unwrap().read_model_rows,
        0
    );

    let tree = Tree::new(false);
    let down = ReadModel {
        down: true,
        ..ReadModel::default()
    };
    let remover = Remover {
        am: &*tree,
        sessions: None,
        graphs: None,
        read_model: Some(&down),
    };
    let removed = remover.project(&ctx(), P1).await.unwrap();
    assert_eq!(removed.read_model_rows, 0);
    assert!(removed.graphs_settled().is_ok());
    assert!(!tree.live(P1));
}

// --- who may: the service, over studio-user's answers ---

/// studio-user's answers: who administers with which privilege, who owns.
struct Authority {
    administers: Vec<(Uuid, &'static str)>,
    owns: bool,
}

#[async_trait]
impl crate::user_profile::OrgAuthority for Authority {
    async fn may_administer(&self, _: &SecurityContext, org: Uuid, privilege: &str) -> bool {
        self.administers
            .iter()
            .any(|(o, p)| *o == org && *p == privilege)
    }
    async fn may_dispose(&self, _: &SecurityContext, _: Uuid) -> bool {
        self.owns
    }
}

struct NoRecorder;

#[async_trait]
impl crate::user_profile::AssignmentRecorder for NoRecorder {
    async fn record_assignment(
        &self,
        _: &SecurityContext,
        _: &str,
        _: Uuid,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
    ) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn record_creation(&self, _: &SecurityContext, _: &str, _: Uuid) -> anyhow::Result<()> {
        unimplemented!()
    }
}

/// studio-user as a resume finds it: `creator` created every organization
/// asked about, and the organizations whose creation was finished.
struct Creators {
    creator: Uuid,
    finished: Mutex<Vec<Uuid>>,
}

#[async_trait]
impl crate::user_profile::AssignmentRecorder for Creators {
    async fn record_assignment(
        &self,
        _: &SecurityContext,
        _: &str,
        _: Uuid,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
    ) -> anyhow::Result<()> {
        unimplemented!()
    }
    /// A resume never records a creation: it would write a membership.
    async fn record_creation(&self, _: &SecurityContext, _: &str, _: Uuid) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn resume_creation(
        &self,
        _: &SecurityContext,
        subject: &str,
        org: Uuid,
    ) -> anyhow::Result<bool> {
        let theirs = subject == self.creator.to_string();
        if theirs {
            self.finished.lock().unwrap().push(org);
        }
        Ok(theirs)
    }
}

#[derive(Default)]
struct Evictions(Mutex<Vec<Uuid>>);

#[async_trait]
impl crate::user_profile::MembershipEvictor for Evictions {
    async fn evict_everybody(
        &self,
        _: &SecurityContext,
        org: Uuid,
    ) -> anyhow::Result<crate::user_profile::Eviction> {
        self.0.lock().unwrap().push(org);
        Ok(crate::user_profile::Eviction {
            people: 3,
            connections: 1,
        })
    }
}

fn service(
    tree: Arc<Tree>,
    authority: Authority,
    evictions: Arc<Evictions>,
) -> OrganizationService {
    OrganizationService::new(
        tree,
        Arc::new(NoRecorder),
        evictions,
        Arc::new(authority),
        None,
        None,
        Uuid::nil(),
    )
}

#[tokio::test]
async fn an_administrator_of_the_organization_may_restructure_it_and_nobody_else() {
    let admin = service(
        Tree::new(false),
        Authority {
            administers: vec![(ORG, STRUCTURE_PRIVILEGE)],
            owns: false,
        },
        Arc::default(),
    );
    // A project two levels down and a workspace one level down: both are its.
    assert!(admin.may_restructure(&ctx(), P1).await);
    assert!(admin.may_restructure(&ctx(), WS).await);

    // Another privilege is not this one: an editor, a viewer, a member.
    let editor = service(
        Tree::new(false),
        Authority {
            administers: vec![(ORG, "domain.edit")],
            owns: false,
        },
        Arc::default(),
    );
    assert!(!editor.may_restructure(&ctx(), P1).await);
    assert!(!editor.may_restructure(&ctx(), WS).await);

    // A tenant under no organization the caller reaches is a platform
    // administrator's alone, and this caller is not one.
    assert!(!admin.may_restructure(&ctx(), Uuid::from_u128(0xdead)).await);
}

#[tokio::test]
async fn an_organization_with_work_in_it_keeps_its_members_until_the_cascade_is_asked() {
    let tree = Tree::new(false);
    let evictions = Arc::new(Evictions::default());
    let owner = service(
        tree.clone(),
        Authority {
            administers: vec![],
            owns: true,
        },
        evictions.clone(),
    );
    let refused = owner.delete(&ctx(), ORG, false).await.unwrap_err();
    assert!(matches!(refused, RemoveError::NotEmpty { .. }));
    // Refused before anything was touched: nobody was evicted.
    assert!(evictions.0.lock().unwrap().is_empty());
    assert!(tree.deleted().is_empty());

    let gone = owner.delete(&ctx(), ORG, true).await.unwrap();
    assert_eq!((gone.workspaces, gone.projects, gone.people), (2, 2, 3));
    assert_eq!(*evictions.0.lock().unwrap(), vec![ORG]);
    // The organization last.
    assert_eq!(tree.deleted().last(), Some(&ORG));
    assert!(!tree.live(ORG));
}

#[tokio::test]
async fn deleting_through_the_service_names_the_kind() {
    let tree = Tree::new(false);
    let admin = service(
        tree.clone(),
        Authority {
            administers: vec![(ORG, STRUCTURE_PRIVILEGE)],
            owns: false,
        },
        Arc::default(),
    );
    assert!(matches!(
        admin.delete_project(&ctx(), WS).await,
        Err(RemoveError::NotFound)
    ));
    assert!(matches!(
        admin.delete_workspace(&ctx(), P1, true).await,
        Err(RemoveError::NotFound)
    ));
    admin.delete_project(&ctx(), P2).await.unwrap();
    admin.delete_workspace(&ctx(), WS, false).await.unwrap_err();
    admin.delete_workspace(&ctx(), WS, true).await.unwrap();
    assert_eq!(tree.deleted(), vec![P2, P1, WS]);
}

#[tokio::test]
async fn the_service_deletes_the_project_and_answers_a_graph_it_could_not_offboard() {
    let tree = Tree::new(false);
    let graphs = Graphs::new(&tree, true);
    let read_model = Arc::new(ReadModel::default());
    let admin = service(
        tree.clone(),
        Authority {
            administers: vec![(ORG, STRUCTURE_PRIVILEGE)],
            owns: false,
        },
        Arc::default(),
    )
    .with_project_graphs(graphs.clone())
    .with_read_model(read_model.clone());
    let error = admin.delete_project(&ctx(), P1).await.unwrap_err();
    assert!(matches!(error, RemoveError::Graph { .. }));
    assert!(!tree.live(P1));
    assert_eq!(*read_model.forgotten.lock().unwrap(), vec![P1]);

    // The organization's deletion offboards each project it takes with it.
    *graphs.down.lock().unwrap() = false;
    admin.delete_project(&ctx(), P1).await.unwrap();
    let owner = service(
        tree.clone(),
        Authority {
            administers: vec![],
            owns: true,
        },
        Arc::default(),
    )
    .with_project_graphs(graphs.clone());
    let gone = owner.delete(&ctx(), ORG, true).await.unwrap();
    assert_eq!(gone.projects, 1);
    assert_eq!(graphs.asked(), vec![P1, P1, P2]);
    assert!(!tree.live(ORG));
}

/// Finishing a creation names an organization the caller reaches and is the
/// creator's alone: anybody else, a workspace and a tenant out of reach are
/// refused with nothing written, and no resume records a creation again.
#[tokio::test]
async fn a_creation_is_resumed_by_its_creator_alone_and_only_on_an_organization() {
    use crate::organizations::service::Step;
    let recorder = Arc::new(Creators {
        creator: ctx().subject_id(),
        finished: Mutex::default(),
    });
    let organizations = OrganizationService::new(
        Tree::new(false),
        recorder.clone(),
        Arc::<Evictions>::default(),
        Arc::new(Authority {
            administers: Vec::new(),
            owns: false,
        }),
        None,
        None,
        Uuid::nil(),
    );
    let member = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xC1))
        .subject_type("user")
        .subject_tenant_id(ORG)
        .build()
        .expect("security context");
    for (caller, tenant) in [
        (&member, ORG),
        (&ctx(), WS),
        (&ctx(), Uuid::from_u128(0xdead)),
    ] {
        let Err((step, _, named)) = organizations
            .create(caller, "Acme", Some(tenant), Creation::Open)
            .await
        else {
            panic!("a resume of {tenant} was let through");
        };
        assert_eq!((step, named), (Step::Resume, None), "{tenant}");
    }
    assert!(recorder.finished.lock().unwrap().is_empty());

    let finished = organizations
        .create(&ctx(), "Acme", Some(ORG), Creation::Open)
        .await
        .expect("the creator finishes it");
    assert_eq!(finished.id, ORG);
    assert_eq!(*recorder.finished.lock().unwrap(), vec![ORG]);
}

/// studio-user as a creation finds it: the membership's subject, and the
/// context the owner grant was written with.
#[derive(Default)]
struct Recorded(Mutex<Vec<(String, Option<String>, Uuid)>>);

#[async_trait]
impl crate::user_profile::AssignmentRecorder for Recorded {
    async fn record_assignment(
        &self,
        _: &SecurityContext,
        _: &str,
        _: Uuid,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
    ) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn record_creation(
        &self,
        ctx: &SecurityContext,
        subject: &str,
        org: Uuid,
    ) -> anyhow::Result<()> {
        self.0.lock().unwrap().push((
            subject.to_owned(),
            ctx.subject_type().map(str::to_owned),
            org,
        ));
        Ok(())
    }
}

/// #1331: in `open` mode a person whose home is the platform root, which the
/// PDP lets only a platform administrator and a service reach, creates an
/// organization they own: the gear decides, the tenant and the owner grant
/// are written as Studio, the caller is the owner. Anywhere creation is not
/// `open`, and for a caller who is not a person, it is refused with nothing
/// written.
#[tokio::test]
async fn in_open_mode_a_person_creates_an_organization_they_own() {
    use crate::organizations::service::Step;
    let root = Uuid::nil();
    let tree = Tree::new(false);
    let recorder = Arc::new(Recorded::default());
    let organizations = OrganizationService::new(
        tree.clone(),
        recorder.clone(),
        Arc::<Evictions>::default(),
        Arc::new(Authority {
            administers: Vec::new(),
            owns: false,
        }),
        None,
        None,
        root,
    );
    let person = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xF1))
        .subject_type("user")
        .subject_tenant_id(root)
        .build()
        .expect("security context");

    let made = organizations
        .create(&person, " Acme ", None, Creation::Open)
        .await
        .expect("an open installation lets a person create one");
    assert_eq!(made.name, "Acme");
    assert_eq!(
        *tree.created.lock().unwrap(),
        vec![(Some("service".to_owned()), Some(root))]
    );
    assert_eq!(
        *recorder.0.lock().unwrap(),
        vec![(
            person.subject_id().to_string(),
            Some("service".to_owned()),
            made.id
        )]
    );

    let service = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xF2))
        .subject_type("service")
        .subject_tenant_id(root)
        .build()
        .expect("security context");
    for (caller, creation) in [
        (&person, Creation::Request),
        (&person, Creation::Off),
        (&service, Creation::Open),
    ] {
        let Err((step, _, named)) = organizations.create(caller, "Acme", None, creation).await
        else {
            panic!("{creation:?} let a creation through");
        };
        assert_eq!((step, named), (Step::Refused, None), "{creation:?}");
    }
    assert_eq!(tree.created.lock().unwrap().len(), 1);
    assert_eq!(recorder.0.lock().unwrap().len(), 1);
}
