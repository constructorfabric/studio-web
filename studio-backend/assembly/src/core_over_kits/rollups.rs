//! What a table of projects asks its sources: once per workspace, whatever
//! the number of projects in it (studio-web#1077).
//!
//! Rollups, the organization's overview and a project's status are all
//! built from [`Sources`]. When each project asked each source for itself,
//! a workspace of 19 projects asked the domain model 19 times per type, and
//! each of those reads went through every row of the type in the
//! organization. These fakes count what is asked, so a return to reading
//! per project fails here.
//!
//! The columns are the kits' (`studio_kit_ports::rollups::RowContributor`):
//! the fakes stand on the ClientHub where the kits' gears publish their
//! counters, and the contributors of the kits linked into this binary read
//! them, so a contributor that read per project fails here too. Here rather
//! than in the core's tests, which link no kit.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    TenantId, TenantStatus, UpdateTenantRequest, UpsertMetadataRequest,
};
use async_trait::async_trait;
use gts::GtsTypeId;
use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::CanonicalError;
use toolkit_odata::{ODataQuery, Page, PageInfo};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use cf_studio_backend::assembly_tests::composition;
use cf_studio_backend::assembly_tests::rollups::{
    FlightCache, ORGANIZATION_TENANT_TYPE, PROJECT_TENANT_TYPE, ROLLUPS_KEPT_FOR, Rollup,
    RollupScope, Sources, WORKSPACE_TENANT_TYPE,
};
use studio_kit_ports::rollups::{
    ArtifactCounter, DocumentCounter, ProjectDocumentCounts, RowSignalSource, RowSignals,
    SpecSummary,
};

const ORG: Uuid = Uuid::from_u128(0x0a);
const WS_1: Uuid = Uuid::from_u128(0x1a);
const WS_2: Uuid = Uuid::from_u128(0x2a);

/// Five projects in the first workspace, three in the second.
fn projects_of(ws: Uuid) -> Vec<Uuid> {
    match ws {
        WS_1 => (1..=5).map(|n| Uuid::from_u128(0x100 + n)).collect(),
        WS_2 => (1..=3).map(|n| Uuid::from_u128(0x200 + n)).collect(),
        _ => Vec::new(),
    }
}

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

/// The organization's tree; no tenant carries metadata.
struct Tree;

#[async_trait]
impl AccountManagementClient for Tree {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        _: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn get_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        Ok(match id {
            ORG => tenant(ORG, None, ORGANIZATION_TENANT_TYPE),
            WS_1 | WS_2 => tenant(id, Some(ORG), WORKSPACE_TENANT_TYPE),
            _ => {
                let ws = [WS_1, WS_2]
                    .into_iter()
                    .find(|ws| projects_of(*ws).contains(&id))
                    .ok_or_else(|| CanonicalError::internal("no such tenant").create())?;
                tenant(id, Some(ws), PROJECT_TENANT_TYPE)
            }
        })
    }
    async fn list_children(
        &self,
        _: &SecurityContext,
        parent: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<Tenant>, CanonicalError> {
        let items = match parent {
            ORG => vec![
                tenant(WS_1, Some(ORG), WORKSPACE_TENANT_TYPE),
                tenant(WS_2, Some(ORG), WORKSPACE_TENANT_TYPE),
            ],
            ws => projects_of(ws)
                .into_iter()
                .map(|p| tenant(p, Some(ws), PROJECT_TENANT_TYPE))
                .collect(),
        };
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
    async fn delete_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!()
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

/// Every source at once, counting what it is asked. A project's numbers are
/// derived from its id, so a row can be checked against its own project.
#[derive(Default)]
struct Counted {
    /// Calls that read one project.
    per_project: AtomicUsize,
    /// Calls that read many projects at once, and how many they named.
    batches: AtomicUsize,
    named: AtomicUsize,
    /// The tenant each batch of signals was read in.
    read_in: std::sync::Mutex<Vec<Uuid>>,
}

fn findings_of(project: &str) -> u32 {
    u32::from(project.as_bytes()[project.len() - 1] - b'0')
}

#[async_trait]
impl DocumentCounter for Counted {
    async fn count_bindings(&self, _: &SecurityContext, _: Uuid, _: Uuid) -> anyhow::Result<u32> {
        self.per_project.fetch_add(1, Ordering::SeqCst);
        Ok(0)
    }
    async fn spec_summary(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> anyhow::Result<SpecSummary> {
        self.per_project.fetch_add(1, Ordering::SeqCst);
        Ok(SpecSummary::default())
    }
    async fn project_documents(
        &self,
        _: &SecurityContext,
        _: Uuid,
        projects: &[Uuid],
    ) -> HashMap<Uuid, ProjectDocumentCounts> {
        self.batches.fetch_add(1, Ordering::SeqCst);
        self.named.fetch_add(projects.len(), Ordering::SeqCst);
        projects
            .iter()
            .map(|p| {
                (
                    *p,
                    ProjectDocumentCounts {
                        bindings: Some(findings_of(&p.to_string()) * 10),
                        specs: Some(SpecSummary {
                            specs: 1,
                            ..SpecSummary::default()
                        }),
                    },
                )
            })
            .collect()
    }
}

#[async_trait]
impl ArtifactCounter for Counted {
    async fn count_nodes(&self, _: &SecurityContext, _: &str, _: &str) -> anyhow::Result<u32> {
        self.per_project.fetch_add(1, Ordering::SeqCst);
        Ok(0)
    }
    async fn count_nodes_in_projects(
        &self,
        _: &SecurityContext,
        _: &str,
        projects: &[String],
    ) -> HashMap<String, u32> {
        self.batches.fetch_add(1, Ordering::SeqCst);
        self.named.fetch_add(projects.len(), Ordering::SeqCst);
        // The last project's count is unknown: it stays unknown in its row.
        projects
            .iter()
            .filter(|p| !p.ends_with('5'))
            .map(|p| (p.clone(), findings_of(p)))
            .collect()
    }
}

#[async_trait]
impl RowSignalSource for Counted {
    async fn row_signals_in(
        &self,
        ctx: &SecurityContext,
        projects: &[String],
        _: usize,
    ) -> HashMap<String, RowSignals> {
        self.read_in.lock().unwrap().push(ctx.subject_tenant_id());
        self.batches.fetch_add(1, Ordering::SeqCst);
        self.named.fetch_add(projects.len(), Ordering::SeqCst);
        HashMap::new()
    }
}

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(ORG)
        .build()
        .unwrap()
}

fn sources(counted: &Arc<Counted>) -> Sources {
    sources_with(counted, None)
}

/// The counters on the hub, as the kits' gears publish them, and the
/// phases when given.
fn sources_with(
    counted: &Arc<Counted>,
    phases: Option<Arc<dyn studio_kit_ports::project::ProjectPhases>>,
) -> Sources {
    let hub = ClientHub::new();
    hub.register::<dyn DocumentCounter>(counted.clone());
    hub.register::<dyn ArtifactCounter>(counted.clone());
    hub.register::<dyn RowSignalSource>(counted.clone());
    if let Some(phases) = phases {
        hub.register::<dyn studio_kit_ports::project::ProjectPhases>(phases);
    }
    Sources {
        am: Arc::new(Tree),
        hub: Arc::new(hub),
        roster: None,
        kept: FlightCache::new(ROLLUPS_KEPT_FOR),
    }
}

fn projects(rows: &[Rollup]) -> Vec<&Rollup> {
    rows.iter().filter(|r| r.parent_id.is_some()).collect()
}

#[tokio::test]
async fn an_organization_is_counted_once_per_workspace_not_once_per_project() {
    let counted = Arc::new(Counted::default());
    let rows = sources(&counted).organization_with(&ctx(), ORG, None).await;

    assert_eq!(projects(&rows).len(), 8);
    assert_eq!(
        counted.per_project.load(Ordering::SeqCst),
        0,
        "no source is asked about one project at a time"
    );
    assert_eq!(
        counted.batches.load(Ordering::SeqCst),
        2 * 3,
        "three sources, asked once for each of the two workspaces"
    );
    assert_eq!(
        counted.named.load(Ordering::SeqCst),
        3 * 8,
        "and each project is named once to each of them"
    );
}

#[tokio::test]
async fn the_overview_reads_no_workspace_the_projects_table_just_read() {
    // studio-web#1077: the Overview's rows are the projects table's, kept
    // for the same caller, not every workspace read again.
    let counted = Arc::new(Counted::default());
    let sources = sources(&counted);
    let ctx = ctx();
    let table = sources.answer(&ctx, RollupScope::Workspace(WS_1)).await;
    assert_eq!(counted.batches.load(Ordering::SeqCst), 3);

    let rows = sources.organization_with(&ctx, ORG, None).await;
    assert_eq!(projects(&rows).len(), 8);
    assert_eq!(
        counted.batches.load(Ordering::SeqCst),
        2 * 3,
        "only the workspace the table had not read is read, once per source"
    );
    let kept: Vec<&Rollup> = rows
        .iter()
        .filter(|r| r.id == WS_1 || r.parent_id == Some(WS_1))
        .collect();
    assert_eq!(
        format!("{kept:?}"),
        format!("{:?}", table.iter().collect::<Vec<_>>()),
        "the same rows"
    );

    // And the other way round: the table finds the Overview's.
    let _ = sources.answer(&ctx, RollupScope::Workspace(WS_2)).await;
    assert_eq!(counted.batches.load(Ordering::SeqCst), 2 * 3);
}

#[tokio::test]
async fn concurrent_rollup_requests_of_one_caller_share_one_read() {
    let counted = Arc::new(Counted::default());
    let sources = sources(&counted);
    let ctx = ctx();
    let answers = futures_util::future::join_all(
        (0..4).map(|_| sources.answer(&ctx, RollupScope::Workspace(WS_1))),
    )
    .await;
    for rows in &answers {
        assert_eq!(projects(rows).len(), 5);
    }
    assert_eq!(
        counted.batches.load(Ordering::SeqCst),
        3,
        "three sources, asked once for the one workspace, whoever asked"
    );
}

#[tokio::test]
async fn another_callers_rollups_are_read_for_them() {
    let counted = Arc::new(Counted::default());
    let sources = sources(&counted);
    let other = SecurityContext::builder()
        .subject_id(Uuid::from_u128(2))
        .subject_tenant_id(ORG)
        .build()
        .unwrap();
    sources.answer(&ctx(), RollupScope::Workspace(WS_1)).await;
    sources.answer(&other, RollupScope::Workspace(WS_1)).await;
    sources.answer(&ctx(), RollupScope::Workspace(WS_2)).await;
    assert_eq!(
        counted.batches.load(Ordering::SeqCst),
        3 * 3,
        "one read per caller and scope, none shared between them"
    );
}

#[tokio::test]
async fn every_row_carries_its_own_projects_numbers() {
    let counted = Arc::new(Counted::default());
    let rows = sources(&counted).portfolio(&ctx()).await;
    for row in projects(&rows) {
        let id = row.id.to_string();
        assert_eq!(row.documents, Some(findings_of(&id) * 10), "{id}");
        assert_eq!(row.specs.map(|s| s.specs), Some(1), "{id}");
        if id.ends_with('5') {
            assert_eq!(row.findings, None, "unknown stays unknown, never 0");
        } else {
            assert_eq!(row.findings, Some(findings_of(&id)), "{id}");
        }
        assert!(row.signals.is_none(), "a source that could not say");
    }
}

#[tokio::test]
async fn one_project_is_counted_by_the_same_reads() {
    let counted = Arc::new(Counted::default());
    let project = projects_of(WS_2)[0];
    let row = sources(&counted)
        .one_project(&ctx(), project)
        .await
        .expect("the project");
    assert_eq!(row.id, project);
    assert_eq!(row.parent_id, Some(WS_2));
    assert_eq!(row.findings, Some(findings_of(&project.to_string())));
    assert_eq!(counted.per_project.load(Ordering::SeqCst), 0);
    assert_eq!(counted.batches.load(Ordering::SeqCst), 3);
    assert_eq!(counted.named.load(Ordering::SeqCst), 3, "only this project");
}

/// A platform administrator's home is the root, not the organization: a
/// workspace's counts are still read in its organization, where its findings
/// are (the projects list said "0 open findings" beside an Overview with 213).
#[tokio::test]
async fn a_workspace_is_counted_in_its_organization_whatever_the_callers_home() {
    let counted = Arc::new(Counted::default());
    let admin = SecurityContext::builder()
        .subject_id(Uuid::from_u128(2))
        .subject_tenant_id(Uuid::from_u128(1))
        .build()
        .unwrap();
    let rows = sources(&counted).one_workspace(&admin, WS_1).await;
    assert_eq!(projects(&rows).len(), 5);
    assert_eq!(*counted.read_in.lock().unwrap(), vec![ORG]);
}

/// Project lifecycle's phases: asked once per workspace, in its organization.
#[derive(Default)]
struct Phases {
    asked_in: std::sync::Mutex<Vec<Uuid>>,
    fail: bool,
}

#[async_trait]
impl studio_kit_ports::project::ProjectPhases for Phases {
    async fn phases_in(
        &self,
        reached: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<Option<HashMap<Uuid, String>>> {
        self.asked_in.lock().unwrap().push(reached.tenant());
        if self.fail {
            anyhow::bail!("the model is not running");
        }
        // The organization's projects, a project of another workspace among
        // them; the first project of WS_1 has no phase.
        Ok(Some(HashMap::from([
            (projects_of(WS_1)[1], "build".to_owned()),
            (projects_of(WS_1)[2], "idea".to_owned()),
            (projects_of(WS_2)[0], "run".to_owned()),
        ])))
    }
}

/// The projects list draws each project's phase from its row: no request per
/// project, and none of its own.
#[tokio::test]
async fn a_project_row_carries_its_phase_read_once_for_the_workspace() {
    let counted = Arc::new(Counted::default());
    let phases = Arc::new(Phases::default());
    let sources = sources_with(&counted, Some(phases.clone()));
    let rows = sources.one_workspace(&ctx(), WS_1).await;
    let phase = |n: usize| {
        rows.iter()
            .find(|r| r.id == projects_of(WS_1)[n])
            .unwrap()
            .phase
            .clone()
    };
    assert_eq!(phase(0), None, "no phase is no phase");
    assert_eq!(phase(1).as_deref(), Some("build"));
    assert_eq!(phase(2).as_deref(), Some("idea"));
    assert!(rows.iter().all(|r| r.id != projects_of(WS_2)[0]));
    assert!(rows[0].phase.is_none(), "a workspace has no phase");
    assert_eq!(
        *phases.asked_in.lock().unwrap(),
        vec![ORG],
        "once, in the organization"
    );
}

/// Phases that cannot be read cost the phase, not the row.
#[tokio::test]
async fn phases_that_cannot_be_read_leave_the_rest_of_the_row() {
    let counted = Arc::new(Counted::default());
    let sources = sources_with(
        &counted,
        Some(Arc::new(Phases {
            fail: true,
            ..Phases::default()
        })),
    );
    let rows = sources.one_workspace(&ctx(), WS_1).await;
    for row in projects(&rows) {
        assert_eq!(row.phase, None);
        assert_eq!(row.specs.map(|s| s.specs), Some(1));
    }
}

/// A switched-off kit's columns are unknown, never zero, and its counters
/// are not asked; the row is still there. Here every kit is off.
#[test]
fn a_switched_off_kits_columns_are_unknown_and_not_read() {
    use composition::{Composition, with};
    let counted = Arc::new(Counted::default());
    let phases = Arc::new(Phases::default());
    let sources = sources_with(&counted, Some(phases.clone()));
    // The switch is the thread's: the rows are read on it.
    let rows = with(Composition::Only(Default::default()), || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(sources.one_workspace(&ctx(), WS_1))
    });
    assert_eq!(projects(&rows).len(), 5);
    for row in projects(&rows) {
        assert_eq!((row.documents, row.findings), (None, None));
        assert!(row.specs.is_none() && row.signals.is_none() && row.phase.is_none());
    }
    assert_eq!(
        counted.batches.load(Ordering::SeqCst),
        0,
        "no counter is read"
    );
    assert!(phases.asked_in.lock().unwrap().is_empty());
}
