//! The share's lifecycle and its permission checks, over the ports in
//! memory: who may start, publish, change, revoke, answer; what a version
//! records; what the company sees.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::audit::{Audit as AuditHandle, AuditEvent, AuditRecorder, Outcome};
use studio_kit_ports::git::{GitConnection, GitSpace, GitSpaces};
use studio_kit_ports::org::{OrganizationDirectory, OrganizationVendors};
use studio_kit_ports::project::{
    NewProject, ProjectConfig, ProjectConfigs, ProjectCreation, SourceConnection,
};
use studio_kit_ports::reach::{NotReached, Reached, RunReach, TenantReach};
use studio_kit_ports::records::KitRecords;
use studio_kit_ports::tasks::{NewRun, RunView, TaskQueue};
use toolkit_canonical_errors::CanonicalError;

use super::service::{
    Artifacts, Denied, Frozen, Ports, Seen, ShareProject, ensure_linked, record_part,
};
use super::share::{
    CopiedPart, PartKind, PartState, RepositoryChoice, RepositoryPart, SHARE_REVOKED, SharePart,
    ShareState, VersionState, linked_project_id,
};
use super::store::GEAR;
use super::store::memory::Records;
use super::task::SnapshotPayload;
use super::workspace::{
    CompanyWorkspaces, FoundBy, Made, ORIGIN_METADATA_TYPE, WorkspaceChoice, workspace_id,
};

const VENDOR: Uuid = Uuid::from_u128(0x7e);
const COMPANY: Uuid = Uuid::from_u128(0xc0);
const OTHER: Uuid = Uuid::from_u128(0x0e);
const PROJECT: Uuid = Uuid::from_u128(0x7e1);
const COMPANYS_PROJECT: Uuid = Uuid::from_u128(0xc01);
const VENDOR_MEMBER: Uuid = Uuid::from_u128(0x71);
const COMPANY_OWNER: Uuid = Uuid::from_u128(0xc1);
const COMPANY_MEMBER: Uuid = Uuid::from_u128(0xc2);
const SPACE_CONNECTION: Uuid = Uuid::from_u128(0x5ace);

fn ctx(subject: Uuid, home: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("user")
        .subject_tenant_id(home)
        .build()
        .unwrap()
}

fn vendor() -> SecurityContext {
    ctx(VENDOR_MEMBER, VENDOR)
}
fn owner() -> SecurityContext {
    ctx(COMPANY_OWNER, COMPANY)
}
fn member() -> SecurityContext {
    ctx(COMPANY_MEMBER, COMPANY)
}

/// The core's proof that `ctx` reaches `tenant`, as the fake check makes it.
fn proof(ctx: &SecurityContext, tenant: Uuid) -> Reached {
    Reached::vouch(crate::test_voucher(), ctx, tenant).unwrap()
}

/// The vendor's proof: its member reaching the vendor organization.
fn vendor_proof() -> Reached {
    proof(&vendor(), VENDOR)
}

/// The core's check: each person reaches their own organization and its
/// projects, nothing else.
struct Reach;

#[async_trait]
impl TenantReach for Reach {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        if tenant == ctx.subject_tenant_id() {
            Ok(proof(ctx, tenant))
        } else {
            Err(NotReached::Refused(tenant))
        }
    }

    async fn reach_organization_of(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached> {
        let org = match scope {
            PROJECT | VENDOR => VENDOR,
            COMPANYS_PROJECT | COMPANY => COMPANY,
            _ => return Err(NotReached::Refused(scope)),
        };
        self.reach(ctx, org).await
    }

    async fn reach_for_run(&self, _run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(tenant))
    }
}

/// The vendor's member reaches the vendor's project; the company's people
/// reach the company's.
struct Vendors;

#[async_trait]
impl OrganizationVendors for Vendors {
    async fn vendor_of(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Option<(Uuid, bool)>> {
        let home = ctx.subject_tenant_id();
        Ok(match tenant {
            PROJECT | VENDOR if home == VENDOR => Some((VENDOR, true)),
            COMPANYS_PROJECT | COMPANY if home == COMPANY => Some((COMPANY, false)),
            _ => None,
        })
    }
}

struct Directory;

#[async_trait]
impl OrganizationDirectory for Directory {
    async fn organization(&self, _reached: &Reached, org: Uuid) -> anyhow::Result<Option<String>> {
        Ok(match org {
            VENDOR => Some("Acme".to_owned()),
            COMPANY => Some("Constructor Labs".to_owned()),
            OTHER => Some("Other".to_owned()),
            _ => None,
        })
    }

    async fn name_of(&self, reached: &Reached, tenant: Uuid) -> anyhow::Result<Option<String>> {
        Ok(match tenant {
            PROJECT => Some("Shop".to_owned()),
            t => self.organization(reached, t).await?,
        })
    }

    async fn is_owner(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        ctx.subject_id() == COMPANY_OWNER && org == COMPANY
            || ctx.subject_id() == VENDOR_MEMBER && org == VENDOR
    }
}

#[derive(Default)]
struct Audit(Mutex<Vec<AuditEvent>>);

#[async_trait]
impl AuditRecorder for Audit {
    async fn record(&self, _ctx: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()> {
        self.0.lock().unwrap().extend(events);
        Ok(())
    }
}

/// Specifications always; the dependency map only where `map` says.
struct Parts {
    map: bool,
    broken: HashSet<PartKind>,
}

#[async_trait]
impl Artifacts for Parts {
    async fn offers(&self, _ctx: &SecurityContext, _project: Uuid, kind: PartKind) -> bool {
        kind != PartKind::DependencyMap || self.map
    }

    async fn freeze(
        &self,
        _ctx: &SecurityContext,
        _project: Uuid,
        kind: PartKind,
    ) -> Result<Frozen, String> {
        if self.broken.contains(&kind) {
            return Err(format!("{} could not be read", kind.as_str()));
        }
        Ok(Frozen {
            content: json!({ "kind": kind.as_str(), "files": [{ "path": "docs/prd.md", "text": "PRD" }] }),
            files: 1,
        })
    }
}

#[derive(Default)]
struct Queue(Mutex<Vec<Value>>);

#[async_trait]
impl TaskQueue for Queue {
    async fn enqueue(&self, reached: &Reached, run: NewRun<'_>) -> anyhow::Result<Uuid> {
        // As the core's queue: only in the tenant proven.
        run.within(reached)?;
        let mut runs = self.0.lock().unwrap();
        runs.push(run.payload);
        Ok(Uuid::from_u128(0x1000 + runs.len() as u128))
    }
    async fn run(&self, _reached: &Reached, _run: Uuid) -> anyhow::Result<Option<RunView>> {
        Ok(None)
    }
    async fn request_cancel(&self, _reached: &Reached, _run: Uuid) -> anyhow::Result<()> {
        Ok(())
    }
}

struct Spaces;

#[async_trait]
impl GitSpaces for Spaces {
    async fn space_of(&self, _reached: &Reached, org: Uuid) -> anyhow::Result<Option<GitSpace>> {
        Ok((org == COMPANY).then(|| GitSpace {
            connection_id: SPACE_CONNECTION,
            owner: "constructor-labs".to_owned(),
        }))
    }
    async fn open_space(
        &self,
        _reached: &Reached,
        _org: Uuid,
    ) -> anyhow::Result<Box<dyn GitConnection>> {
        anyhow::bail!("not in these tests")
    }
}

/// The vendor's project's Sources, as the vendor's member reads them.
#[derive(Default)]
struct Configs(Mutex<Vec<SourceConnection>>);

impl Configs {
    fn add(&self, path: &str, branch: Option<&str>) {
        self.0.lock().unwrap().push(SourceConnection {
            full_path: path.to_owned(),
            connection_id: Some(Uuid::from_u128(0xc0e)),
            branch: branch.map(str::to_owned),
        });
    }
}

#[async_trait]
impl ProjectConfigs for Configs {
    async fn config(
        &self,
        _ctx: &SecurityContext,
        _project_id: Uuid,
    ) -> Result<Option<ProjectConfig>, String> {
        Ok(None)
    }

    async fn source_connections(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Vec<SourceConnection>, String> {
        if project_id == PROJECT && ctx.subject_tenant_id() == VENDOR {
            Ok(self.0.lock().unwrap().clone())
        } else {
            Ok(Vec::new())
        }
    }
}

/// The projects asked for, as the core's creation run would take them, and
/// the workspace each was asked in (`None`: the organization's first).
#[derive(Default)]
struct Creation(
    Mutex<Vec<NewProject>>,
    Mutex<Vec<Option<Uuid>>>,
    Mutex<bool>,
);

impl Creation {
    fn ask(&self, project: NewProject, workspace: Option<Uuid>) -> anyhow::Result<Uuid> {
        if *self.2.lock().unwrap() {
            anyhow::bail!("studio-tasks is not running here");
        }
        self.1.lock().unwrap().push(workspace);
        let mut asked = self.0.lock().unwrap();
        asked.push(project);
        Ok(Uuid::from_u128(0x2000 + asked.len() as u128))
    }
}

#[async_trait]
impl ProjectCreation for Creation {
    async fn ensure_project(
        &self,
        _reached: &Reached,
        project: NewProject,
    ) -> anyhow::Result<Uuid> {
        self.ask(project, None)
    }

    async fn ensure_project_in(
        &self,
        _reached: &Reached,
        project: NewProject,
        workspace: Uuid,
    ) -> anyhow::Result<Uuid> {
        self.ask(project, Some(workspace))
    }
}

const DEFAULT_WORKSPACE: Uuid = Uuid::from_u128(0xd0);

/// The company's workspaces in account-management: `Default` to start with.
/// The second list holds ids taken but not listed, with what making one
/// answers: made by another accept after the list was read, deleted, or
/// still being made.
struct Workspaces(Mutex<Vec<(Uuid, String)>>, Mutex<Vec<(Uuid, Made)>>);

impl Default for Workspaces {
    fn default() -> Self {
        Self(
            Mutex::new(vec![(DEFAULT_WORKSPACE, "Default".to_owned())]),
            Mutex::default(),
        )
    }
}

impl Workspaces {
    fn add(&self, id: Uuid, name: &str) {
        self.0.lock().unwrap().push((id, name.to_owned()));
    }
    fn take(&self, id: Uuid, made: Made) {
        self.1.lock().unwrap().push((id, made));
    }
    fn rename(&self, id: Uuid, name: &str) {
        for w in self.0.lock().unwrap().iter_mut().filter(|w| w.0 == id) {
            w.1 = name.to_owned();
        }
    }
    fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().iter().map(|w| w.1.clone()).collect()
    }
}

#[async_trait]
impl CompanyWorkspaces for Workspaces {
    async fn list(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<(Uuid, String)>> {
        assert_eq!(
            ctx.subject_id(),
            COMPANY_OWNER,
            "read as the company's owner"
        );
        Ok(if org == COMPANY {
            self.0.lock().unwrap().clone()
        } else {
            Vec::new()
        })
    }

    async fn create(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        id: Uuid,
        name: &str,
    ) -> Result<Made, CanonicalError> {
        assert_eq!(
            ctx.subject_id(),
            COMPANY_OWNER,
            "made as the company's owner"
        );
        assert_eq!(org, COMPANY);
        let mut list = self.0.lock().unwrap();
        if let Some(w) = list.iter().find(|w| w.0 == id) {
            return Ok(Made::Exists(w.1.clone()));
        }
        let taken = self.1.lock().unwrap().iter().find(|t| t.0 == id).cloned();
        if let Some((_, made)) = taken {
            if let Made::Exists(name) = &made {
                list.push((id, name.clone()));
            }
            return Ok(made);
        }
        list.push((id, name.to_owned()));
        Ok(Made::Created)
    }
}

struct World {
    ports: Ports,
    records: Arc<Records>,
    audit: Arc<Audit>,
    queue: Arc<Queue>,
    configs: Arc<Configs>,
    creation: Arc<Creation>,
    workspaces: Arc<Workspaces>,
}

fn world(map: bool, space: bool) -> World {
    let records = Arc::new(Records::default());
    let audit = Arc::new(Audit::default());
    let queue = Arc::new(Queue::default());
    let configs = Arc::new(Configs::default());
    let creation = Arc::new(Creation::default());
    let workspaces = Arc::new(Workspaces::default());
    World {
        ports: Ports {
            reach: Arc::new(Reach),
            records: records.clone(),
            vendors: Arc::new(Vendors),
            directory: Arc::new(Directory),
            audit: AuditHandle::fixed(audit.clone()),
            artifacts: Arc::new(Parts {
                map,
                broken: HashSet::new(),
            }),
            spaces: space.then(|| Arc::new(Spaces) as Arc<dyn GitSpaces>),
            queue: Some(queue.clone()),
            configs: Some(configs.clone()),
            creation: Some(creation.clone()),
            workspaces: Some(workspaces.clone()),
        },
        records,
        audit,
        queue,
        configs,
        creation,
        workspaces,
    }
}

fn repo(path: &str) -> SharePart {
    SharePart {
        kind: PartKind::Repository,
        repository: Some(RepositoryPart {
            connection_id: Uuid::from_u128(0xc0e),
            full_path: path.to_owned(),
            git_ref: "v1.4".to_owned(),
            name: None,
            target: None,
        }),
    }
}

fn specs() -> SharePart {
    SharePart {
        kind: PartKind::Specifications,
        repository: None,
    }
}

fn actions(w: &World) -> Vec<String> {
    w.audit
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|e| e.action.clone())
        .collect()
}

#[tokio::test]
async fn a_vendor_starts_a_share_and_the_company_owner_finds_the_invitation() {
    let w = world(false, true);
    let share = w
        .ports
        .start(
            &vendor(),
            PROJECT,
            COMPANY,
            vec![specs(), repo("acme/learn")],
        )
        .await
        .unwrap();
    assert_eq!(share.state, ShareState::Invited);
    assert_eq!(share.vendor_organization_id, VENDOR);
    assert_eq!(share.project_name.as_deref(), Some("Shop"));
    assert_eq!(share.company_name.as_deref(), Some("Constructor Labs"));
    // Repositories first, artifacts after.
    assert_eq!(share.selection[0].kind, PartKind::Repository);

    let invitations = w.ports.received(&owner(), None).await.unwrap();
    assert_eq!(invitations.len(), 1);
    assert_eq!(invitations[0].id, share.id);
    let inbox = w.ports.inbox(&owner(), None).await.unwrap();
    assert_eq!(inbox.len(), 1);
    // The item says where it is answered: the block at the top of the Inbox,
    // which needs no workspace (ADR-0086 Amendment 4).
    assert_eq!(
        crate::share_rest::inbox_title(&inbox[0]),
        "Acme shares Shop with your organization: accept or decline it in Invitations from \
         vendors, at the top of the Inbox"
    );
    // The organization the Inbox is read for: the company's own, the same
    // item; another one the caller owns none of, nothing.
    assert_eq!(
        w.ports.inbox(&owner(), Some(COMPANY)).await.unwrap().len(),
        1
    );
    assert!(
        w.ports
            .inbox(&owner(), Some(VENDOR))
            .await
            .unwrap()
            .is_empty()
    );
    // A member who is no owner has no item, and may not list.
    assert!(w.ports.inbox(&member(), None).await.unwrap().is_empty());
    assert!(
        w.ports
            .inbox(&member(), Some(COMPANY))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        w.ports.received(&member(), None).await,
        Err(Denied::NotAnOwner)
    );
    // The company reads it from its side.
    let (_, seen) = w.ports.find(&owner(), share.id, None).await.unwrap();
    assert_eq!(seen, Seen::Company);
    let (_, seen) = w.ports.find(&vendor(), share.id, None).await.unwrap();
    assert_eq!(seen, Seen::Vendor);
    // Written ahead, then done (ADR-0092 D6).
    assert_eq!(
        actions(&w),
        ["project_share.started", "project_share.started"]
    );
    let events = w.audit.0.lock().unwrap().clone();
    assert_eq!(
        events.iter().map(|e| e.outcome).collect::<Vec<_>>(),
        [Outcome::Attempted, Outcome::Done]
    );
    assert_eq!(events[1].refers_to, Some(events[0].id));
    let event = &events[0];
    assert_eq!(event.actor, VENDOR_MEMBER);
    assert_eq!(event.tenant, VENDOR);
    assert_eq!(event.detail["company_organization_id"], json!(COMPANY));
    assert_eq!(event.detail["share_id"], json!(share.id));
    // The company reads the vendor's step too.
    assert_eq!(event.parties, [COMPANY]);
}

/// Fails every event: the audit's store is down.
struct Down;

#[async_trait]
impl AuditRecorder for Down {
    async fn record(&self, _ctx: &SecurityContext, _: Vec<AuditEvent>) -> anyhow::Result<()> {
        anyhow::bail!("the audit store is down")
    }
}

/// ADR-0092 D2: under the guarantee a share whose start is not kept is not
/// started, and says why; without it the share starts.
#[tokio::test]
async fn a_share_the_guaranteed_audit_cannot_keep_is_not_started() {
    let mut w = world(false, true);
    w.ports.audit = AuditHandle::fixed(Arc::new(Down)).guaranteed(true);
    let refused = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await;
    let Err(Denied::Unavailable(why)) = refused else {
        panic!("not refused for the audit");
    };
    assert!(why.starts_with("AUDIT_UNAVAILABLE"), "{why}");
    assert!(w.ports.received(&owner(), None).await.unwrap().is_empty());

    w.ports.audit = AuditHandle::fixed(Arc::new(Down)).guaranteed(false);
    w.ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await
        .unwrap();
    assert_eq!(w.ports.received(&owner(), None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn only_a_vendors_project_reached_by_the_caller_is_shared_with_another_organization() {
    let w = world(false, false);
    // The company's project: its organization is no vendor.
    assert_eq!(
        w.ports
            .start(&member(), COMPANYS_PROJECT, VENDOR, vec![specs()])
            .await,
        Err(Denied::NotAVendor)
    );
    // A project the caller does not reach.
    assert!(matches!(
        w.ports
            .start(&member(), PROJECT, OTHER, vec![specs()])
            .await,
        Err(Denied::NotFound(_))
    ));
    // Not with itself, nor with an organization that is none.
    assert!(matches!(
        w.ports
            .start(&vendor(), PROJECT, VENDOR, vec![specs()])
            .await,
        Err(Denied::Invalid { .. })
    ));
    assert!(matches!(
        w.ports
            .start(&vendor(), PROJECT, Uuid::from_u128(0xdead), vec![specs()])
            .await,
        Err(Denied::Invalid { .. })
    ));
    // The map is offered only where its kit answers.
    assert!(matches!(
        w.ports
            .start(
                &vendor(),
                PROJECT,
                COMPANY,
                vec![SharePart {
                    kind: PartKind::DependencyMap,
                    repository: None
                }]
            )
            .await,
        Err(Denied::State {
            reason: "PART_NOT_OFFERED",
            ..
        })
    ));
    let with_map = world(true, false);
    assert!(
        with_map
            .ports
            .start(
                &vendor(),
                PROJECT,
                COMPANY,
                vec![SharePart {
                    kind: PartKind::DependencyMap,
                    repository: None
                }]
            )
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn only_an_owner_of_the_company_accepts_or_declines() {
    let w = world(false, false);
    let share = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await
        .unwrap();
    assert_eq!(
        w.ports.answer(&member(), share.id, None, true).await,
        Err(Denied::NotAnOwner)
    );
    // The vendor does not answer its own invitation.
    assert_eq!(
        w.ports.answer(&vendor(), share.id, None, true).await,
        Err(Denied::NotAnOwner)
    );
    let accepted = w
        .ports
        .answer(&owner(), share.id, None, true)
        .await
        .unwrap();
    assert_eq!(accepted.state, ShareState::Accepted);
    assert_eq!(accepted.answered_by, Some(COMPANY_OWNER));
    assert!(matches!(
        w.ports.answer(&owner(), share.id, None, false).await,
        Err(Denied::State { .. })
    ));
    // An accepted share is no invitation any more.
    assert!(w.ports.inbox(&owner(), None).await.unwrap().is_empty());
    assert!(actions(&w).contains(&"project_share.accepted".to_owned()));
}

#[tokio::test]
async fn publishing_freezes_the_artifacts_and_queues_a_snapshot_into_the_companys_git_space() {
    let w = world(false, true);
    let share = w
        .ports
        .start(
            &vendor(),
            PROJECT,
            COMPANY,
            vec![repo("acme/learn"), specs()],
        )
        .await
        .unwrap();
    let v = w.ports.publish(&vendor(), share.id, None).await.unwrap();
    assert_eq!(v.number, 1);
    assert_eq!(v.state, VersionState::Publishing);
    let specs_part = v
        .parts
        .iter()
        .find(|p| p.kind == Some(PartKind::Specifications))
        .unwrap();
    assert_eq!(specs_part.state, Some(PartState::Copied));
    let artifact = specs_part.artifact_id.clone().unwrap();
    assert!(artifact.starts_with("sha256:"));
    assert_eq!(specs_part.files, Some(1));

    let runs = w.queue.0.lock().unwrap().clone();
    assert_eq!(runs.len(), 1);
    let payload: SnapshotPayload = serde_json::from_value(runs[0].clone()).unwrap();
    assert_eq!(payload.source.tenant, VENDOR);
    assert_eq!(payload.source.repository, "acme/learn");
    assert_eq!(payload.git_ref, "v1.4");
    assert_eq!(payload.target.tenant, COMPANY);
    assert_eq!(payload.target.connection_id, SPACE_CONNECTION);
    assert_eq!(payload.target.repository, "constructor-labs/learn");
    assert!(payload.target_in_git_space);
    let link = payload.share.clone().unwrap();
    assert_eq!((link.share_id, link.version), (share.id, 1));

    // The run reports: the version is published, with what was copied.
    record_part(
        w.records.as_ref(),
        &vendor_proof(),
        VENDOR,
        share.id,
        1,
        &link.part,
        CopiedPart {
            state: Some(PartState::Copied),
            source_commit: Some("def456".to_owned()),
            branch: Some("main".to_owned()),
            commit: Some("abc123".to_owned()),
            ..CopiedPart::default()
        },
    )
    .await
    .unwrap();
    let (_, _, versions) = w.ports.versions(&vendor(), share.id, None).await.unwrap();
    let v1 = &versions[0];
    assert_eq!(v1.state, VersionState::Published);
    let code = &v1.parts[0];
    assert_eq!(code.source_commit.as_deref(), Some("def456"));
    assert_eq!(code.commit.as_deref(), Some("abc123"));
    assert_eq!(
        code.target_repository.as_deref(),
        Some("constructor-labs/learn")
    );
    assert_eq!(code.run_id, Some(Uuid::from_u128(0x1001)));
    // Published is final.
    assert!(
        record_part(
            w.records.as_ref(),
            &vendor_proof(),
            VENDOR,
            share.id,
            1,
            &link.part,
            CopiedPart::default()
        )
        .await
        .is_err()
    );
    assert!(actions(&w).contains(&"project_share.version_published".to_owned()));
}

#[tokio::test]
async fn without_a_git_space_a_repository_part_needs_a_target_or_the_version_fails() {
    let w = world(false, false);
    let share = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![repo("acme/learn")])
        .await
        .unwrap();
    let v = w.ports.publish(&vendor(), share.id, None).await.unwrap();
    assert_eq!(v.state, VersionState::Failed);
    assert!(v.error.unwrap().contains("Git space"));
    assert!(w.queue.0.lock().unwrap().is_empty());

    // A part that names where it goes is copied there, as today's snapshot.
    let mut named = repo("acme/learn");
    named.repository.as_mut().unwrap().target = Some(super::share::RepositoryTarget {
        tenant: COMPANY,
        connection_id: Uuid::from_u128(0x91),
        repository: "glasshouse/learn".to_owned(),
    });
    w.ports
        .select(&vendor(), share.id, None, vec![named])
        .await
        .unwrap();
    let v2 = w.ports.publish(&vendor(), share.id, None).await.unwrap();
    assert_eq!(v2.number, 2);
    assert_eq!(v2.state, VersionState::Publishing);
    let payload: SnapshotPayload =
        serde_json::from_value(w.queue.0.lock().unwrap()[0].clone()).unwrap();
    assert_eq!(payload.target.repository, "glasshouse/learn");
    assert!(!payload.target_in_git_space);
}

#[tokio::test]
async fn a_selection_change_is_seen_at_once_and_copied_only_by_the_next_version() {
    let w = world(false, true);
    let share = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await
        .unwrap();
    let v1 = w.ports.publish(&vendor(), share.id, None).await.unwrap();
    assert_eq!(
        v1.state,
        VersionState::Published,
        "an artifact alone settles at once"
    );
    let changed = w
        .ports
        .select(&vendor(), share.id, None, vec![specs(), repo("acme/learn")])
        .await
        .unwrap();
    assert_eq!(changed.selection.len(), 2);
    // The company sees version 1 as it was.
    let (_, seen, versions) = w.ports.versions(&owner(), share.id, None).await.unwrap();
    assert_eq!(seen, Seen::Company);
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].parts.len(), 1);
    let v2 = w.ports.publish(&vendor(), share.id, None).await.unwrap();
    assert_eq!(v2.parts.len(), 2);
    // The company does not see a version still publishing.
    let (_, _, versions) = w.ports.versions(&owner(), share.id, None).await.unwrap();
    assert_eq!(versions.len(), 1);
    // The company does not change the vendor's selection.
    assert!(matches!(
        w.ports
            .select(&owner(), share.id, None, vec![specs()])
            .await,
        Err(Denied::NotFound(_))
    ));
    assert!(actions(&w).contains(&"project_share.selection_changed".to_owned()));
}

#[tokio::test]
async fn a_failed_artifact_fails_the_version() {
    let mut w = world(false, true);
    w.ports.artifacts = Arc::new(Parts {
        map: false,
        broken: [PartKind::Specifications].into_iter().collect(),
    });
    let share = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await
        .unwrap();
    let v = w.ports.publish(&vendor(), share.id, None).await.unwrap();
    assert_eq!(v.state, VersionState::Failed);
    assert!(v.error.unwrap().contains("could not be read"));
}

#[tokio::test]
async fn after_revoke_nothing_is_published_and_the_invitation_is_gone() {
    let w = world(false, true);
    let share = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await
        .unwrap();
    // The company may not revoke.
    assert!(w.ports.revoke(&owner(), share.id, None).await.is_err());
    let revoked = w.ports.revoke(&vendor(), share.id, None).await.unwrap();
    assert_eq!(revoked.state, ShareState::Revoked);
    assert_eq!(revoked.revoked_by, Some(VENDOR_MEMBER));
    assert!(matches!(
        w.ports.publish(&vendor(), share.id, None).await,
        Err(Denied::State {
            reason: SHARE_REVOKED,
            ..
        })
    ));
    assert!(w.ports.inbox(&owner(), None).await.unwrap().is_empty());
    assert!(
        w.ports
            .answer(&owner(), share.id, None, true)
            .await
            .is_err()
    );
    assert!(actions(&w).contains(&"project_share.revoked".to_owned()));
}

#[tokio::test]
async fn the_vendor_lists_its_shares_by_project_and_organization() {
    let w = world(false, true);
    let share = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await
        .unwrap();
    let by_project = w.ports.given(&vendor(), None, Some(PROJECT)).await.unwrap();
    assert_eq!(by_project.len(), 1);
    let by_org = w.ports.given(&vendor(), None, None).await.unwrap();
    assert_eq!(by_org[0].id, share.id);
    // The company's own list of given shares is empty.
    assert!(
        w.ports
            .given(&owner(), None, None)
            .await
            .unwrap()
            .is_empty()
    );
    // A project the caller does not reach is not listed.
    assert!(w.ports.given(&owner(), None, Some(PROJECT)).await.is_err());
}

// Share project (ADR-0086 Amendment 1): the whole project, one company.

fn whole(choices: Vec<RepositoryChoice>) -> ShareProject {
    ShareProject {
        project: PROJECT,
        company: COMPANY,
        repositories: choices,
        artifacts: vec![PartKind::Specifications],
        private: Some(false),
        product_name: Some("Storefront".to_owned()),
    }
}

fn payloads(w: &World) -> Vec<SnapshotPayload> {
    w.queue
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|v| serde_json::from_value(v.clone()).unwrap())
        .collect()
}

/// The run of every queued snapshot of `version` reports it copied.
async fn copy_all(w: &World, share: Uuid, version: u32) {
    for p in payloads(w) {
        let link = p.share.clone().unwrap();
        if link.version != version {
            continue;
        }
        record_part(
            w.records.as_ref(),
            &vendor_proof(),
            VENDOR,
            share,
            version,
            &link.part,
            CopiedPart {
                state: Some(PartState::Copied),
                source_commit: Some("abc".to_owned()),
                target_repository: Some(p.target.repository.clone()),
                branch: Some("main".to_owned()),
                commit: Some("def".to_owned()),
                clone_url: Some(format!("https://git.example/{}.git", p.target.repository)),
                ..CopiedPart::default()
            },
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn the_plan_proposes_a_company_repository_for_every_repository_of_the_project() {
    let w = world(true, true);
    w.configs.add("acme/web/shop", Some("develop"));
    w.configs.add("acme/billing/core", None);
    w.configs.add("acme/mobile/shop", None);
    let plan = w.ports.plan(&vendor(), PROJECT, COMPANY).await.unwrap();
    assert_eq!(plan.company_name, "Constructor Labs");
    assert_eq!(plan.space.as_ref().unwrap().owner, "constructor-labs");
    let rows: Vec<(String, String, String)> = plan
        .parts
        .iter()
        .map(|p| {
            let r = p.repository.as_ref().unwrap();
            (
                r.full_path.clone(),
                super::share::target_name(r),
                r.git_ref.clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("acme/web/shop".into(), "web-shop".into(), "develop".into()),
            ("acme/billing/core".into(), "core".into(), "main".into()),
            (
                "acme/mobile/shop".into(),
                "mobile-shop".into(),
                "main".into()
            ),
        ]
    );
    assert_eq!(
        plan.offered,
        [PartKind::Specifications, PartKind::DependencyMap]
    );
    assert!(plan.share.is_none());
    // Only the vendor's side plans.
    assert!(w.ports.plan(&owner(), PROJECT, COMPANY).await.is_err());
    assert!(matches!(
        w.ports.plan(&vendor(), PROJECT, VENDOR).await,
        Err(Denied::Invalid { .. })
    ));
}

#[tokio::test]
async fn share_project_copies_every_repository_as_one_version() {
    let w = world(false, true);
    w.configs.add("acme/web", None);
    w.configs.add("acme/api", Some("release"));
    let (share, version) = w
        .ports
        .share_project(
            &vendor(),
            whole(vec![RepositoryChoice {
                full_path: "acme/api".to_owned(),
                name: Some("backend".to_owned()),
                git_ref: None,
            }]),
        )
        .await
        .unwrap();
    assert!(share.whole_project && !share.private);
    assert_eq!(share.state, ShareState::Invited);
    assert_eq!(share.product_name.as_deref(), Some("Storefront"));
    assert_eq!(version.number, 1);
    // Both repositories and the specifications, one version.
    assert_eq!(version.parts.len(), 3);
    let runs = payloads(&w);
    let targets: Vec<&str> = runs.iter().map(|p| p.target.repository.as_str()).collect();
    assert_eq!(
        targets,
        ["constructor-labs/web", "constructor-labs/backend"]
    );
    assert_eq!(runs[1].git_ref, "release");
    assert!(runs.iter().all(|p| !p.private && p.label == "Storefront"));
    assert!(actions(&w).contains(&"project_share.project_shared".to_owned()));

    // Nothing for the company's project while it has not accepted.
    copy_all(&w, share.id, 1).await;
    assert!(w.creation.0.lock().unwrap().is_empty());
    let v = w.ports.versions(&vendor(), share.id, None).await.unwrap().2;
    assert_eq!(v[0].state, VersionState::Published);

    // Shared again: the same share, the names kept, a repository added since joins.
    w.configs.add("acme/docs", None);
    let (again, v2) = w
        .ports
        .share_project(&vendor(), whole(vec![]))
        .await
        .unwrap();
    assert_eq!(again.id, share.id);
    assert_eq!(v2.number, 2);
    let targets: Vec<String> = payloads(&w)
        .iter()
        .filter(|p| p.share.as_ref().unwrap().version == 2)
        .map(|p| p.target.repository.clone())
        .collect();
    assert_eq!(
        targets,
        [
            "constructor-labs/web",
            "constructor-labs/backend",
            "constructor-labs/docs"
        ]
    );
    // One run per part of a version.
    assert_eq!(payloads(&w).len(), 5);
}

#[tokio::test]
async fn share_project_refuses_a_row_the_project_lacks_and_a_project_without_repositories() {
    let w = world(false, true);
    assert!(matches!(
        w.ports.share_project(&vendor(), whole(vec![])).await,
        Err(Denied::Invalid { .. })
    ));
    w.configs.add("acme/web", None);
    assert!(matches!(
        w.ports
            .share_project(
                &vendor(),
                whole(vec![RepositoryChoice {
                    full_path: "acme/none".to_owned(),
                    ..RepositoryChoice::default()
                }])
            )
            .await,
        Err(Denied::Invalid { .. })
    ));
    // Two rows named alike.
    w.configs.add("acme/api", None);
    assert!(matches!(
        w.ports
            .share_project(
                &vendor(),
                whole(vec![
                    RepositoryChoice {
                        full_path: "acme/web".to_owned(),
                        name: Some("site".to_owned()),
                        git_ref: None,
                    },
                    RepositoryChoice {
                        full_path: "acme/api".to_owned(),
                        name: Some("SITE".to_owned()),
                        git_ref: None,
                    }
                ])
            )
            .await,
        Err(Denied::Invalid { .. })
    ));
    // The company does not share the vendor's project.
    assert!(
        w.ports
            .share_project(&owner(), whole(vec![]))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_company_project_is_made_once_accepted_and_published_with_the_map() {
    let w = world(false, true);
    w.configs.add("acme/web", None);
    w.configs.add("acme/api", None);
    let (share, _) = w
        .ports
        .share_project(&vendor(), whole(vec![]))
        .await
        .unwrap();
    // Accepted before the version landed: nothing to make yet.
    w.ports
        .answer(&owner(), share.id, None, true)
        .await
        .unwrap();
    assert!(w.creation.0.lock().unwrap().is_empty());
    // The last snapshot settles it; the run then asks for the project.
    copy_all(&w, share.id, 1).await;
    let made = ensure_linked(
        w.records.as_ref(),
        w.creation.as_ref(),
        &vendor_proof(),
        VENDOR,
        share.id,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(made.0, linked_project_id(share.id));
    {
        let asked = w.creation.0.lock().unwrap();
        assert_eq!(asked.len(), 1);
        let p = &asked[0];
        assert_eq!(p.organization_id, COMPANY);
        assert_eq!(p.owner_id, Some(COMPANY_OWNER));
        assert_eq!(p.name, "Shop");
        assert_eq!(p.project_type_kit.as_deref(), Some("vendor-code"));
        let sources: Vec<&str> = p.sources.iter().map(|s| s.full_path.as_str()).collect();
        // The vendor project's repositories, in its order.
        assert_eq!(sources, ["constructor-labs/web", "constructor-labs/api"]);
        assert!(p.sources.iter().all(|s| s.connection_id == SPACE_CONNECTION
            && s.clone_url.ends_with(".git")
            && s.branch.as_deref() == Some("main")));
        assert_eq!(p.fields["share"], json!(share.id.to_string()));
        assert_eq!(p.fields["share_version"], json!(1));
    }
    // Asked again for the same version: nothing more.
    assert!(
        ensure_linked(
            w.records.as_ref(),
            w.creation.as_ref(),
            &vendor_proof(),
            VENDOR,
            share.id
        )
        .await
        .unwrap()
        .is_none()
    );
    let (kept, _) = w.ports.find(&vendor(), share.id, None).await.unwrap();
    assert_eq!(kept.linked_project_id, Some(linked_project_id(share.id)));
    assert_eq!(kept.linked_version, Some(1));

    // A later version with a new repository extends the same project.
    w.configs.add("acme/docs", None);
    w.ports
        .share_project(&vendor(), whole(vec![]))
        .await
        .unwrap();
    copy_all(&w, share.id, 2).await;
    ensure_linked(
        w.records.as_ref(),
        w.creation.as_ref(),
        &vendor_proof(),
        VENDOR,
        share.id,
    )
    .await
    .unwrap()
    .unwrap();
    let asked = w.creation.0.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].project_id, asked[0].project_id);
    assert_eq!(asked[1].sources.len(), 3);
    assert_eq!(asked[1].fields["share_version"], json!(2));
}

#[tokio::test]
async fn accepting_a_share_with_a_published_version_makes_the_company_project_at_once() {
    let w = world(false, true);
    w.configs.add("acme/web", None);
    let (share, _) = w
        .ports
        .share_project(&vendor(), whole(vec![]))
        .await
        .unwrap();
    copy_all(&w, share.id, 1).await;
    // The run's report found the share invited: no project.
    assert!(
        ensure_linked(
            w.records.as_ref(),
            w.creation.as_ref(),
            &vendor_proof(),
            VENDOR,
            share.id
        )
        .await
        .unwrap()
        .is_none()
    );
    let accepted = w
        .ports
        .answer(&owner(), share.id, None, true)
        .await
        .unwrap();
    assert_eq!(accepted.state, ShareState::Accepted);
    assert_eq!(w.creation.0.lock().unwrap().len(), 1);
    assert!(actions(&w).contains(&"project_share.company_project".to_owned()));
    // A declined share never gets one.
    let other = world(false, true);
    other.configs.add("acme/web", None);
    let (declined, _) = other
        .ports
        .share_project(&vendor(), whole(vec![]))
        .await
        .unwrap();
    copy_all(&other, declined.id, 1).await;
    other
        .ports
        .answer(&owner(), declined.id, None, false)
        .await
        .unwrap();
    assert!(other.creation.0.lock().unwrap().is_empty());
}

/// The vendor's whole project shared, its first version copied: an
/// invitation with a project to make.
async fn published(w: &World) -> Uuid {
    w.configs.add("acme/web", None);
    let (share, _) = w
        .ports
        .share_project(&vendor(), whole(vec![]))
        .await
        .unwrap();
    copy_all(w, share.id, 1).await;
    share.id
}

fn mark_of(w: &World, workspace: Uuid) -> Option<Value> {
    w.records.row(workspace, ORIGIN_METADATA_TYPE)
}

#[tokio::test]
async fn an_accepted_share_s_project_goes_to_a_new_workspace_named_after_the_vendor() {
    let w = world(false, true);
    let id = published(&w).await;
    // Before: the company has no workspace of the vendor's.
    let plan = w.ports.workspace_plan(&owner(), id, None).await.unwrap();
    assert_eq!(plan.vendors, None);
    assert_eq!(plan.default_name, "Acme — projects");
    assert_eq!(plan.workspaces.len(), 1);
    // A member who is no owner, and the vendor, are not told.
    assert_eq!(
        w.ports.workspace_plan(&member(), id, None).await,
        Err(Denied::NotAnOwner)
    );
    assert_eq!(
        w.ports.workspace_plan(&vendor(), id, None).await,
        Err(Denied::NotAnOwner)
    );

    let accepted = w
        .ports
        .accept(&owner(), id, None, WorkspaceChoice::Vendors)
        .await
        .unwrap();
    let placed = accepted.workspace.clone().unwrap();
    assert!(placed.created);
    assert_eq!(placed.found_by, None);
    assert_eq!(placed.name, "Acme — projects");
    assert_eq!(w.workspaces.names(), ["Default", "Acme — projects"]);
    // Marked as the vendor's, kept on the share, and the project asked for in it.
    assert_eq!(
        mark_of(&w, placed.id),
        Some(json!({ "shared_from_organization_id": VENDOR.to_string() }))
    );
    assert_eq!(accepted.share.state, ShareState::Accepted);
    assert_eq!(accepted.share.company_workspace_id, Some(placed.id));
    assert_eq!(*w.creation.1.lock().unwrap(), [Some(placed.id)]);
    // The answer is the share after its project was asked for.
    assert_eq!(
        accepted.share.linked_project_id,
        Some(linked_project_id(id))
    );
    assert_eq!(accepted.project_error, None);
}

#[tokio::test]
async fn the_vendors_workspace_is_found_by_its_name_then_by_its_mark_under_any_name() {
    let w = world(false, true);
    let named = Uuid::from_u128(0xa1);
    w.workspaces.add(named, "acme — PROJECTS");
    let id = published(&w).await;
    let plan = w.ports.workspace_plan(&owner(), id, None).await.unwrap();
    assert_eq!(
        plan.vendors.as_ref().map(|v| (v.id, v.found_by)),
        Some((named, Some(FoundBy::Name)))
    );

    let accepted = w
        .ports
        .accept(&owner(), id, None, WorkspaceChoice::Vendors)
        .await
        .unwrap();
    let placed = accepted.workspace.unwrap();
    assert_eq!((placed.id, placed.created), (named, false));
    assert_eq!(w.workspaces.names().len(), 2, "no workspace made");
    // Accepting into it marked it: renamed, it is still the vendor's.
    assert!(mark_of(&w, named).is_some());
    w.workspaces.rename(named, "Storefront work");
    let plan = w.ports.workspace_plan(&owner(), id, None).await.unwrap();
    let vendors = plan.vendors.unwrap();
    assert_eq!(
        (vendors.id, vendors.found_by),
        (named, Some(FoundBy::Marker))
    );
    assert_eq!(vendors.name, "Storefront work");
}

#[tokio::test]
async fn another_workspace_is_chosen_by_id_or_by_name_and_a_stranger_is_refused() {
    let w = world(false, true);
    let id = published(&w).await;
    // Not a workspace of the company: refused, the invitation left as it was.
    assert!(matches!(
        w.ports
            .accept(&owner(), id, None, WorkspaceChoice::Existing(Uuid::from_u128(0xbad)))
            .await,
        Err(Denied::Invalid { ref field, .. }) if field == "workspace_id"
    ));
    assert!(matches!(
        w.ports
            .accept(&owner(), id, None, WorkspaceChoice::Named("  ".to_owned()))
            .await,
        Err(Denied::Invalid { ref field, .. }) if field == "workspace_name"
    ));
    let (kept, _) = w.ports.find(&owner(), id, None).await.unwrap();
    assert_eq!(kept.state, ShareState::Invited);
    assert!(w.creation.0.lock().unwrap().is_empty());

    let accepted = w
        .ports
        .accept(
            &owner(),
            id,
            None,
            WorkspaceChoice::Existing(DEFAULT_WORKSPACE),
        )
        .await
        .unwrap();
    let placed = accepted.workspace.unwrap();
    assert_eq!(
        (placed.id, placed.found_by, placed.created),
        (DEFAULT_WORKSPACE, Some(FoundBy::Choice), false)
    );
    // A workspace chosen by id is not marked: the vendor's next share asks again.
    assert_eq!(mark_of(&w, DEFAULT_WORKSPACE), None);
    assert_eq!(*w.creation.1.lock().unwrap(), [Some(DEFAULT_WORKSPACE)]);

    // By name: the company's workspace of that name, else a new one.
    let other = world(false, true);
    let id = published(&other).await;
    let accepted = other
        .ports
        .accept(
            &owner(),
            id,
            None,
            WorkspaceChoice::Named(" default ".to_owned()),
        )
        .await
        .unwrap();
    let placed = accepted.workspace.unwrap();
    assert_eq!(
        (placed.id, placed.found_by, placed.created),
        (DEFAULT_WORKSPACE, Some(FoundBy::Name), false)
    );
    assert!(mark_of(&other, DEFAULT_WORKSPACE).is_some());
}

#[tokio::test]
async fn a_company_project_not_made_on_accept_is_said_in_the_answer() {
    let w = world(false, true);
    let id = published(&w).await;
    *w.creation.2.lock().unwrap() = true;
    let accepted = w
        .ports
        .accept(
            &owner(),
            id,
            None,
            WorkspaceChoice::Named("Acme work".to_owned()),
        )
        .await
        .unwrap();
    // Accepted all the same, in the workspace made for it; the project is asked again later.
    assert_eq!(accepted.share.state, ShareState::Accepted);
    assert_eq!(accepted.share.linked_project_id, None);
    assert!(accepted.workspace.unwrap().created);
    let error = accepted.project_error.unwrap();
    assert!(
        error.contains("studio-tasks is not running here"),
        "{error}"
    );
}

#[tokio::test]
async fn an_unreadable_mark_refuses_rather_than_reads_as_no_mark() {
    let w = world(false, true);
    let named = Uuid::from_u128(0xa1);
    w.workspaces.add(named, "Acme — projects");
    let id = published(&w).await;
    // Taken for no mark, the workspace would be found by its name and the
    // mark replaced.
    w.records
        .save(
            GEAR,
            &proof(&owner(), COMPANY),
            named,
            ORIGIN_METADATA_TYPE,
            json!("unreadable"),
            None,
        )
        .await
        .unwrap();
    assert!(matches!(
        w.ports
            .accept(&owner(), id, None, WorkspaceChoice::Vendors)
            .await,
        Err(Denied::Unavailable(_))
    ));
    assert_eq!(mark_of(&w, named), Some(json!("unreadable")));
    assert_eq!(w.workspaces.names().len(), 2, "no workspace made");
    let (kept, _) = w.ports.find(&owner(), id, None).await.unwrap();
    assert_eq!(kept.state, ShareState::Invited);
}

#[tokio::test]
async fn a_mark_not_kept_leaves_the_invitation_and_the_next_accept_finds_the_workspace() {
    let w = world(false, true);
    let id = published(&w).await;
    let acme_work = || WorkspaceChoice::Named("Acme work".to_owned());
    // Every save of the mark races another: it is not kept.
    *w.records.races.lock().unwrap() = 2;
    assert!(matches!(
        w.ports.accept(&owner(), id, None, acme_work()).await,
        Err(Denied::Unavailable(_))
    ));
    let (kept, _) = w.ports.find(&owner(), id, None).await.unwrap();
    assert_eq!(kept.state, ShareState::Invited);
    // The workspace made stays; the next accept finds it and marks it.
    assert_eq!(w.workspaces.names(), ["Default", "Acme work"]);
    let placed = w
        .ports
        .accept(&owner(), id, None, acme_work())
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!((placed.name.as_str(), placed.created), ("Acme work", false));
    assert!(mark_of(&w, placed.id).is_some());
    assert_eq!(w.workspaces.names().len(), 2, "made once");
}

#[tokio::test]
async fn a_workspace_another_accept_made_meanwhile_is_not_made_again() {
    let w = world(false, true);
    let id = published(&w).await;
    // Another accept of the vendor's made it after this one read the list.
    let made = workspace_id(COMPANY, VENDOR, "Acme — projects", 0);
    w.workspaces
        .take(made, Made::Exists("Acme — projects".to_owned()));
    let placed = w
        .ports
        .accept(&owner(), id, None, WorkspaceChoice::Vendors)
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(
        (placed.id, placed.found_by, placed.created),
        (made, Some(FoundBy::Name), false)
    );
    assert_eq!(w.workspaces.names(), ["Default", "Acme — projects"]);
    assert!(mark_of(&w, made).is_some());
}

#[tokio::test]
async fn the_next_id_follows_a_deleted_workspace_or_another_vendors() {
    let w = world(false, true);
    let id = published(&w).await;
    let nth = |n| workspace_id(COMPANY, VENDOR, "Acme — projects", n);
    w.workspaces.take(nth(0), Made::Deleted);
    w.workspaces
        .take(nth(1), Made::Exists("Acme — projects".to_owned()));
    let others = json!({ "shared_from_organization_id": OTHER.to_string() });
    w.records
        .save(
            GEAR,
            &proof(&owner(), COMPANY),
            nth(1),
            ORIGIN_METADATA_TYPE,
            others.clone(),
            None,
        )
        .await
        .unwrap();
    let placed = w
        .ports
        .accept(&owner(), id, None, WorkspaceChoice::Vendors)
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!((placed.id, placed.created), (nth(2), true));
    assert_eq!(
        mark_of(&w, nth(1)),
        Some(others),
        "another vendor's mark stays"
    );
}

#[tokio::test]
async fn a_workspace_another_accept_is_making_asks_to_try_again() {
    let w = world(false, true);
    let id = published(&w).await;
    w.workspaces.take(
        workspace_id(COMPANY, VENDOR, "Acme — projects", 0),
        Made::Making,
    );
    assert!(matches!(
        w.ports
            .accept(&owner(), id, None, WorkspaceChoice::Vendors)
            .await,
        Err(Denied::Unavailable(_))
    ));
    let (kept, _) = w.ports.find(&owner(), id, None).await.unwrap();
    assert_eq!(kept.state, ShareState::Invited);
    assert_eq!(w.workspaces.names(), ["Default"]);
}

/// ADR-0086 Amendment 4: a company that never installed the kit still sees
/// and answers a share. The kit's `every_organization` names exactly the
/// company's side, the Inbox source this gear answers and the tools that
/// read and answer an invitation, each one this gear serves; the vendor's
/// side keeps applying only where the kit is installed.
#[test]
fn the_company_side_reaches_organizations_without_the_kit() {
    let kit: Value = serde_json::from_str(include_str!("../../kit.json")).unwrap();
    let every = &kit["every_organization"];
    let names = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names(&every["inbox"]), ["share-invitations"]);
    let source = kit["inbox"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "share-invitations")
        .unwrap();
    assert_eq!(source["path"], "/studio-vendor-code/v1/share-inbox");
    let company = [
        "project_share_invitations",
        "project_share_workspace",
        "project_share_accept",
        "project_share_decline",
        "project_share_company_models",
    ];
    assert_eq!(names(&every["mcp_tools"]), company);
    let served: Vec<&str> = crate::mcp::tools().iter().map(|t| t.name).collect();
    for tool in company {
        assert!(served.contains(&tool), "`{tool}` is this gear's");
    }
    for vendor in [
        "project_share_start",
        "project_share_publish",
        "project_share_revoke",
    ] {
        assert!(
            !names(&every["mcp_tools"]).iter().any(|t| t == vendor),
            "{vendor}"
        );
    }
}

#[tokio::test]
async fn the_vendor_sets_a_share_s_models_and_only_the_company_s_owner_narrows_them() {
    let w = world(false, false);
    let share = w
        .ports
        .start(&vendor(), PROJECT, COMPANY, vec![specs()])
        .await
        .unwrap();
    let list = |l: &[&str]| Some(l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    let set = w
        .ports
        .set_models(&vendor(), share.id, None, list(&[" Claude-* ", "gpt-5"]))
        .await
        .unwrap();
    assert_eq!(set.allowed_models, list(&["claude-*", "gpt-5"]));
    assert!(matches!(
        w.ports
            .set_models(&vendor(), share.id, None, list(&["cl*ude"]))
            .await,
        Err(Denied::Invalid { .. })
    ));
    // The company does not set the vendor's list, and the vendor does not
    // narrow it for the company.
    assert!(
        w.ports
            .set_models(&owner(), share.id, None, list(&["gpt-*"]))
            .await
            .is_err()
    );
    assert_eq!(
        w.ports
            .narrow_models(&vendor(), share.id, None, list(&["claude-*"]))
            .await,
        Err(Denied::NotAnOwner)
    );
    assert_eq!(
        w.ports
            .narrow_models(&member(), share.id, None, list(&["claude-*"]))
            .await,
        Err(Denied::NotAnOwner)
    );
    let narrowed = w
        .ports
        .narrow_models(&owner(), share.id, None, list(&["claude-sonnet-*"]))
        .await
        .unwrap();
    assert_eq!(narrowed.company_models, list(&["claude-sonnet-*"]));
    // Kept on the vendor's share, beside its own list.
    let seen = w.ports.find(&vendor(), share.id, None).await.unwrap().0;
    assert_eq!(seen.allowed_models, list(&["claude-*", "gpt-5"]));
    assert_eq!(seen.company_models, list(&["claude-sonnet-*"]));
    // null takes the default again.
    let reset = w
        .ports
        .set_models(&vendor(), share.id, None, None)
        .await
        .unwrap();
    assert_eq!(reset.allowed_models, None);
    let done = actions(&w);
    assert!(done.contains(&"project_share.models_set".to_owned()));
    assert!(done.contains(&"project_share.models_narrowed".to_owned()));
}
