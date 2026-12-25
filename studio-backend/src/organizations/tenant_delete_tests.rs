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

use super::{RemoveError, Remover, STRUCTURE_PRIVILEGE};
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
/// with a live child is refused, and a deleted one is no longer read.
struct Tree {
    tenants: Mutex<HashMap<Uuid, (Option<Uuid>, &'static str)>>,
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
        let tenants = self.tenants.lock().unwrap();
        let (parent, kind) = tenants.get(&id).ok_or_else(missing)?;
        Ok(tenant(id, *parent, kind))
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
        let mut tenants = self.tenants.lock().unwrap();
        if tenants.values().any(|(p, _)| *p == Some(id)) {
            return Err(CanonicalError::internal("the tenant still has children").create());
        }
        let (parent, kind) = tenants.remove(&id).ok_or_else(missing)?;
        self.deleted.lock().unwrap().push(id);
        Ok(tenant(id, parent, kind))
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
    };
    assert!(matches!(
        remover.organization_contents(&ctx(), WS, true).await,
        Err(RemoveError::NotFound)
    ));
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
