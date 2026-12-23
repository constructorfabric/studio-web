//! A kit gear's identities at the platform's root (ADR-0079 Amendment 3):
//! its own, which writes, only on a proof of the root; its reader, which
//! the core's stores refuse any write, on any proof. And what a run nobody
//! asked for reaches: a schedule's, its organization and what is under it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    TenantId, TenantStatus, UpdateTenantRequest, UpsertMetadataRequest,
};
use async_trait::async_trait;
use gts::GtsTypeId;
use std::sync::Arc;
use studio_kit_ports::connectors::PLATFORM_ROOT_TENANT as ROOT;
use studio_kit_ports::reach::{NotReached, Reached, TenantReach};
use toolkit_canonical_errors::CanonicalError;
use toolkit_odata::{ODataQuery, Page};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{CoreReach, voucher};
use crate::organizations::kit_records;

const ORG: Uuid = Uuid::from_u128(0x0e6);
/// A project of [`ORG`]'s, under a workspace.
const PROJECT: Uuid = Uuid::from_u128(0x0e62);
const WORKSPACE: Uuid = Uuid::from_u128(0x0e61);
/// Another organization, and its project.
const OTHER_ORG: Uuid = Uuid::from_u128(0x0f6);
const OTHER_PROJECT: Uuid = Uuid::from_u128(0x0f62);

/// Account-management that answers only where a tenant hangs (the
/// platform's root, two organizations, a workspace and a project under
/// each) and whom the platform named its curator ([`CURATOR`]); every other
/// decision here is made before it is asked.
struct Unasked;

fn tenant(id: Uuid, parent: Option<Uuid>) -> Tenant {
    let now = time::OffsetDateTime::now_utc();
    Tenant {
        id: TenantId(id),
        name: format!("t-{id}"),
        status: TenantStatus::Active,
        tenant_type: None,
        parent_id: parent.map(TenantId),
        self_managed: false,
        depth: 1,
        child_count: 0,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    }
}

#[async_trait]
impl AccountManagementClient for Unasked {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        _: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn get_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        let parent = match id {
            ROOT => None,
            ORG | OTHER_ORG => Some(ROOT),
            WORKSPACE => Some(ORG),
            PROJECT => Some(WORKSPACE),
            OTHER_PROJECT => Some(OTHER_ORG),
            _ => return Err(CanonicalError::internal("no such tenant").create()),
        };
        Ok(tenant(id, parent))
    }
    async fn list_children(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<Tenant>, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn update_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: UpdateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn suspend_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn unsuspend_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn delete_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn create_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: IdpNewUser,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn get_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn list_users(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: ListUsersQuery,
    ) -> Result<Page<IdpUser>, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn delete_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<(), CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn update_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
        _: IdpUserPatch,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn create_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: String,
        _: Vec<String>,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn list_service_accounts(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Vec<IdpServiceAccountSummary>, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn rotate_service_account_secret(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn revoke_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<(), CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn get_metadata(
        &self,
        _: &SecurityContext,
        tenant: Uuid,
        type_id: GtsTypeId,
    ) -> Result<MetadataEntry, CanonicalError> {
        // The core's own list of the platform's curators: one person named.
        use crate::organizations::platform_contributors::PLATFORM_CONTRIBUTORS_METADATA_TYPE;
        assert_eq!(tenant, ROOT, "the list is the root's");
        assert_eq!(type_id, GtsTypeId::new(PLATFORM_CONTRIBUTORS_METADATA_TYPE));
        Ok(MetadataEntry::new(
            type_id,
            serde_json::json!({ "people": [CURATOR.to_string()] }),
            time::OffsetDateTime::now_utc(),
            1,
        ))
    }
    async fn resolve_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<Option<MetadataEntry>, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn list_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<MetadataEntry>, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn upsert_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: UpsertMetadataRequest,
    ) -> Result<MetadataEntry, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn delete_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<(), CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
}

fn person(home: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x5e1f))
        .subject_type("user")
        .subject_tenant_id(home)
        .token_scopes(vec!["studio".into()])
        .bearer_token("t0ken".to_string())
        .build()
        .unwrap()
}

fn core() -> CoreReach {
    CoreReach::new(Arc::new(Unasked))
}

/// An organization's member: the gear's own identity is refused at the
/// root, so it cannot write the platform's tier; its reader is made, and
/// it is the reader, not the gear.
#[tokio::test]
async fn on_an_organizations_proof_a_gear_reads_the_root_and_cannot_write_it() {
    let within = Reached::vouch(voucher(), &person(ORG), ORG).unwrap();
    assert_eq!(
        core().as_gear(&within, gear(), ROOT).await.err(),
        Some(NotReached::Refused(ROOT))
    );
    let reader = core().as_gear_reading_root(&within, gear()).await.unwrap();
    assert_eq!(reader.subject_tenant_id(), ROOT);
    assert!(kit_records::reads_root_only(&reader));
    assert_ne!(reader.subject_id(), kit_records::gear_subject(gear()));
}

/// A platform administrator's proof of the root: the gear's own identity,
/// which writes there.
#[tokio::test]
async fn on_a_proof_of_the_root_a_gear_acts_there_as_itself() {
    let within = Reached::vouch(voucher(), &person(ORG), ROOT).unwrap();
    let own = core().as_gear(&within, gear(), ROOT).await.unwrap();
    assert_eq!(own.subject_tenant_id(), ROOT);
    assert_eq!(own.subject_id(), kit_records::gear_subject(gear()));
    assert!(!kit_records::reads_root_only(&own));
}

/// A core gear's name gets neither.
#[tokio::test]
async fn a_core_gear_reads_the_root_through_no_kit_port() {
    let within = Reached::vouch(voucher(), &person(ORG), ORG).unwrap();
    assert_eq!(
        core()
            .as_gear_reading_root(&within, "studio-core")
            .await
            .err(),
        Some(NotReached::Refused(ROOT))
    );
}

/// A service subject acting in `tenant`: the queue's worker, or the
/// scheduler.
fn service(subject: Uuid, tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("service")
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".into()])
        .build()
        .unwrap()
}

/// The hourly registry walk, end to end (ADR-0079 Amendment 3): the
/// scheduler fires it in the root, naming the organization its schedule is
/// kept for; the run hands itself to that organization on the proof the core
/// hands it there, which is the schedule's own; the handed run, which nobody
/// asked for either, reads the organization's projects, and no other
/// organization's.
#[tokio::test]
async fn a_scheduled_walk_reaches_its_organizations_projects_and_no_others() {
    use crate::tasks::run_reach;
    let scheduler = crate::scheduler::SERVICE_SUBJECT_ID;
    let worker = crate::tasks::WORKER_SUBJECT_ID;
    let payload = serde_json::json!({ "organization_id": ORG });

    // Fired by the ticker, in the root, for ORG.
    let fired = run_reach(&service(worker, ROOT), ROOT, scheduler, &payload).unwrap();
    assert_eq!(fired.kept_for(), Some(ORG));
    let organization = core().reach_for_run(&fired, ORG).await.unwrap();
    assert_eq!(organization.tenant(), ORG);
    assert_eq!(
        organization.caller().subject_id(),
        scheduler,
        "the hand-off is queued as the schedule's"
    );

    // Handed on: queued in ORG on that proof, with no tenant in its payload.
    let handed = run_reach(
        &service(worker, ORG),
        ORG,
        organization.caller().subject_id(),
        &serde_json::json!({}),
    )
    .unwrap();
    assert_eq!(handed.kept_for(), Some(ORG));
    assert_eq!(handed.asked_by(), None, "nobody asked for it");
    for under in [PROJECT, WORKSPACE] {
        let reached = core().reach_for_run(&handed, under).await.unwrap();
        assert_eq!(reached.tenant(), under);
        assert_eq!(reached.acting().subject_tenant_id(), under);
    }
    for elsewhere in [OTHER_PROJECT, OTHER_ORG, ROOT] {
        assert_eq!(
            core().reach_for_run(&handed, elsewhere).await.err(),
            Some(NotReached::Refused(elsewhere)),
            "{elsewhere} is not under the schedule's organization"
        );
    }

    // What the walk queues after itself (a project's own sync) on its home
    // is the schedule's too, and reaches as far.
    let follow_up = run_reach(
        &service(worker, ORG),
        ORG,
        handed.home().caller().subject_id(),
        &serde_json::json!({ "project": PROJECT }),
    )
    .unwrap();
    assert!(core().reach_for_run(&follow_up, PROJECT).await.is_ok());
}

/// A run queued in an organization names no other as the one it is kept
/// for: whatever its payload says, it is kept for its own tenant. Nor does a
/// run the worker queued, which nobody asked for and no schedule fired,
/// reach anything but its own tenant.
#[tokio::test]
async fn a_run_nobody_asked_for_reaches_no_other_organization() {
    use crate::tasks::run_reach;
    let scheduler = crate::scheduler::SERVICE_SUBJECT_ID;
    let worker = crate::tasks::WORKER_SUBJECT_ID;

    let naming_another = run_reach(
        &service(worker, ORG),
        ORG,
        scheduler,
        &serde_json::json!({ "organization_id": OTHER_ORG }),
    )
    .unwrap();
    assert_eq!(naming_another.kept_for(), Some(ORG));
    for elsewhere in [OTHER_ORG, OTHER_PROJECT] {
        assert_eq!(
            core().reach_for_run(&naming_another, elsewhere).await.err(),
            Some(NotReached::Refused(elsewhere))
        );
    }

    let workers = run_reach(&service(worker, ORG), ORG, worker, &serde_json::json!({})).unwrap();
    assert_eq!(workers.kept_for(), None);
    assert_eq!(
        core().reach_for_run(&workers, PROJECT).await.err(),
        Some(NotReached::Refused(PROJECT)),
        "a run the worker queued is no schedule's"
    );

    // The platform's own schedule (its payload names no tenant) reaches the
    // root alone.
    let platform = run_reach(
        &service(worker, ROOT),
        ROOT,
        scheduler,
        &serde_json::json!({}),
    )
    .unwrap();
    assert_eq!(platform.kept_for(), None);
    assert_eq!(
        core().reach_for_run(&platform, ORG).await.err(),
        Some(NotReached::Refused(ORG))
    );
}

/// The person the platform named its curator, a member of no organization
/// here.
const CURATOR: Uuid = Uuid::from_u128(0xc0a7);
/// A platform administrator.
const PLATFORM_ADMIN: Uuid = Uuid::from_u128(0xad);
/// A kind of request the platform's curators answer, and the gear of the
/// kit that answers it: taken from what the linked kits declare, whichever
/// kit that is. The first such kind by name whose answering kit has a gear
/// that serves it first, as `reach_answering` reads a gear's kit.
fn answered() -> (&'static str, &'static str) {
    use crate::organizations::platform_contributors::answering;
    use studio_kit_ports::composition::KitGear;
    let kit_of = |gear: &str| {
        inventory::iter::<KitGear>
            .into_iter()
            .find(|g| g.gear == gear)
            .map(|g| g.kit)
    };
    let mut kinds: Vec<&'static str> = studio_kit_ports::access::declared_platform_privileges()
        .flat_map(|p| p.answers.iter().copied())
        .collect();
    kinds.sort_unstable();
    kinds
        .into_iter()
        .find_map(|kind| {
            let kit = answering(kind)?.kit;
            inventory::iter::<KitGear>
                .into_iter()
                .map(|g| g.gear)
                .find(|gear| kit_of(gear) == Some(kit))
                .map(|gear| (gear, kind))
        })
        .expect("no linked kit answers a kind of the platform's approval queue")
}

/// The answering kit's gear ([`answered`]): a kit's gear, whichever.
fn gear() -> &'static str {
    answered().0
}

/// The kind its curators answer ([`answered`]).
fn kind() -> &'static str {
    answered().1
}

struct PlatformAdmins;

#[async_trait]
impl studio_kit_ports::org::OrgAuthority for PlatformAdmins {
    async fn may_administer(&self, _: &SecurityContext, _: Uuid, _: &str) -> bool {
        false
    }
    async fn may_dispose(&self, _: &SecurityContext, _: Uuid) -> bool {
        false
    }
    async fn may_administer_platform(&self, ctx: &SecurityContext) -> bool {
        ctx.subject_id() == PLATFORM_ADMIN
    }
}

fn someone(subject: Uuid, home: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("user")
        .subject_tenant_id(home)
        .build()
        .unwrap()
}

/// The core's check with the platform's administrators and its approval
/// queue (the domain model, in memory), and the queue's port.
async fn core_with_queue() -> (CoreReach, Arc<dyn studio_kit_ports::objects::OrgObjects>) {
    use studio_kit_ports::objects::{APPROVAL_REQUEST, OrgObjects, TypeNeed};
    let hub = Arc::new(toolkit::client_hub::ClientHub::new());
    hub.register_scoped::<dyn studio_kit_ports::org::OrgAuthority>(
        toolkit::client_hub::ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
        Arc::new(PlatformAdmins),
    );
    let objects = crate::domain_model::port::in_memory_without_grants();
    hub.register::<dyn crate::domain_model::port::DomainObjects>(Arc::clone(&objects));
    let port: Arc<dyn OrgObjects> =
        Arc::new(crate::domain_model::port::KitObjectsPort(objects, None));
    let need = TypeNeed {
        declared_by: gear().to_owned(),
        id: APPROVAL_REQUEST.to_owned(),
        fields: vec![
            ("kind".into(), "string".into(), String::new()),
            ("organization_id".into(), "string".into(), String::new()),
            ("name".into(), "string".into(), String::new()),
        ],
        ..TypeNeed::default()
    };
    port.ensure_type(&kit_records::root_reader_context(gear()).unwrap(), &need)
        .await
        .unwrap();
    (core().with_platform(hub), port)
}

/// The organization asks the platform, on its own proof.
async fn asked(port: &dyn studio_kit_ports::objects::OrgObjects) {
    let org = Reached::vouch(voucher(), &person(ORG), ORG).unwrap();
    port.submit_approval(
        &org,
        kind(),
        "Ledger",
        serde_json::json!({ "name": "ledger" }),
    )
    .await
    .unwrap();
}

/// The core's word that a caller answers an organization's request: a
/// named curator who reaches no organization, or a platform administrator,
/// and only while the core holds the request open; anybody else, a kind no
/// switched-on kit answers, and the root are refused.
#[tokio::test]
async fn a_curator_answers_an_open_request_on_the_cores_word() {
    let (core, port) = core_with_queue().await;
    let curator = someone(CURATOR, OTHER_ORG);
    assert_eq!(
        core.answer_approval(&curator, kind(), ORG, "ledger")
            .await
            .err(),
        Some(NotReached::Refused(ORG)),
        "nothing asked yet"
    );
    asked(port.as_ref()).await;

    let answer = core
        .answer_approval(&curator, kind(), ORG, "ledger")
        .await
        .unwrap();
    assert_eq!(answer.organization(), ORG);
    assert_eq!((answer.kind(), answer.key()), (kind(), "ledger"));
    assert_eq!(answer.caller().subject_id(), CURATOR);
    assert!(!answer.privilege().is_empty());
    let admin = someone(PLATFORM_ADMIN, OTHER_ORG);
    assert!(
        core.answer_approval(&admin, kind(), ORG, "ledger")
            .await
            .is_ok()
    );

    let nobody = someone(Uuid::from_u128(0x0b0d), ORG);
    assert_eq!(
        core.answer_approval(&nobody, kind(), ORG, "ledger")
            .await
            .err(),
        Some(NotReached::Refused(ROOT)),
        "a member of the organization is no curator"
    );
    assert_eq!(
        core.answer_approval(&curator, "widget-publication", ORG, "ledger")
            .await
            .err(),
        Some(NotReached::Refused(ROOT)),
        "a kind no switched-on kit answers"
    );
    assert_eq!(
        core.answer_approval(&curator, kind(), OTHER_ORG, "ledger")
            .await
            .err(),
        Some(NotReached::Refused(OTHER_ORG)),
        "another organization asked nothing"
    );
    assert!(
        core.answer_approval(&curator, kind(), ROOT, "ledger")
            .await
            .is_err()
    );
}

/// What a curator's answer reaches: the answering kit's own gear, as
/// itself, in the organization that asked and the tenants under it, while
/// the request is open; never the curator, another organization, the root,
/// or a gear of no kit. Once the core takes the request out, nothing.
#[tokio::test]
async fn an_answer_reaches_the_asking_organization_as_the_gear_and_nothing_else() {
    let (core, port) = core_with_queue().await;
    asked(port.as_ref()).await;
    let curator = someone(CURATOR, OTHER_ORG);
    let answer = core
        .answer_approval(&curator, kind(), ORG, "ledger")
        .await
        .unwrap();

    let reached = core.reach_answering(&answer, gear(), ORG).await.unwrap();
    assert_eq!(reached.tenant(), ORG);
    assert_eq!(
        reached.acting().subject_id(),
        kit_records::gear_subject(gear())
    );
    assert_ne!(reached.caller().subject_id(), CURATOR);
    assert!(core.reach_answering(&answer, gear(), PROJECT).await.is_ok());
    for tenant in [OTHER_ORG, OTHER_PROJECT, ROOT] {
        assert_eq!(
            core.reach_answering(&answer, gear(), tenant).await.err(),
            Some(NotReached::Refused(tenant)),
            "{tenant}"
        );
    }
    assert!(
        core.reach_answering(&answer, "studio-organizations", ORG)
            .await
            .is_err(),
        "a gear of no kit"
    );

    port.close_answered(&answer).await.unwrap();
    assert_eq!(
        core.reach_answering(&answer, gear(), ORG).await.err(),
        Some(NotReached::Refused(ORG)),
        "answered: the request is closed"
    );
    assert_eq!(
        core.answer_approval(&curator, kind(), ORG, "ledger")
            .await
            .err(),
        Some(NotReached::Refused(ORG))
    );
}
