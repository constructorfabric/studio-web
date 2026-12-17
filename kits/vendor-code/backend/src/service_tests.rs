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
use studio_kit_ports::tasks::{NewRun, RunView, TaskQueue};

use super::service::{Artifacts, Denied, Frozen, Ports, Seen, record_part};
use super::share::{
    CopiedPart, PartKind, PartState, RepositoryPart, SHARE_REVOKED, SharePart, ShareState,
    VersionState,
};
use super::store::memory::Records;
use super::task::SnapshotPayload;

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
    async fn organization(&self, org: Uuid) -> anyhow::Result<Option<String>> {
        Ok(match org {
            VENDOR => Some("Acme".to_owned()),
            COMPANY => Some("Constructor Labs".to_owned()),
            OTHER => Some("Other".to_owned()),
            _ => None,
        })
    }

    async fn name_of(&self, tenant: Uuid) -> anyhow::Result<Option<String>> {
        Ok(match tenant {
            PROJECT => Some("Learn".to_owned()),
            t => self.organization(t).await?,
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
    async fn enqueue(&self, _ctx: &SecurityContext, run: NewRun<'_>) -> anyhow::Result<Uuid> {
        let mut runs = self.0.lock().unwrap();
        runs.push(run.payload);
        Ok(Uuid::from_u128(0x1000 + runs.len() as u128))
    }
    async fn run(&self, _tenant: Uuid, _run: Uuid) -> anyhow::Result<Option<RunView>> {
        Ok(None)
    }
    async fn request_cancel(&self, _tenant: Uuid, _run: Uuid) -> anyhow::Result<()> {
        Ok(())
    }
}

struct Spaces;

#[async_trait]
impl GitSpaces for Spaces {
    async fn space_of(&self, org: Uuid) -> anyhow::Result<Option<GitSpace>> {
        Ok((org == COMPANY).then(|| GitSpace {
            connection_id: SPACE_CONNECTION,
            owner: "constructor-labs".to_owned(),
        }))
    }
    async fn open_space(&self, _org: Uuid) -> anyhow::Result<Box<dyn GitConnection>> {
        anyhow::bail!("not in these tests")
    }
}

struct World {
    ports: Ports,
    records: Arc<Records>,
    audit: Arc<Audit>,
    queue: Arc<Queue>,
}

fn world(map: bool, space: bool) -> World {
    let records = Arc::new(Records::default());
    let audit = Arc::new(Audit::default());
    let queue = Arc::new(Queue::default());
    World {
        ports: Ports {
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
        },
        records,
        audit,
        queue,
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
    assert_eq!(share.project_name.as_deref(), Some("Learn"));
    assert_eq!(share.company_name.as_deref(), Some("Constructor Labs"));
    // Repositories first, artifacts after.
    assert_eq!(share.selection[0].kind, PartKind::Repository);

    let invitations = w.ports.received(&owner(), None).await.unwrap();
    assert_eq!(invitations.len(), 1);
    assert_eq!(invitations[0].id, share.id);
    let inbox = w.ports.inbox(&owner()).await.unwrap();
    assert_eq!(inbox.len(), 1);
    // A member who is no owner has no item, and may not list.
    assert!(w.ports.inbox(&member()).await.unwrap().is_empty());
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
    assert!(w.ports.inbox(&owner()).await.unwrap().is_empty());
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
    assert!(w.ports.inbox(&owner()).await.unwrap().is_empty());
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
