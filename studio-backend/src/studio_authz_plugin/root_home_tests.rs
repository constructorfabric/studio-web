//! An organization's objects need its membership.
//!
//! A person whose token names the platform root reached every organization:
//! the clamp kept the token's tenant, and the root's subtree is everything.
//! So account-management answered `get_tenant` for any organization, and every
//! route that acts in the organization a request names (`?organization_id=`,
//! a project's scope) took that as reach. Here the root counts only for a
//! platform administrator (a membership of the root) and for a service.
//!
//! The same holds for any home a person's token names: it is the identity
//! provider's `tenant_id` claim, and it counts only while an active
//! membership vouches for it, or when it is the shared sandbox.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    TenantId, TenantStatus, UpdateTenantRequest, UpsertMetadataRequest,
};
use authz_resolver_sdk::{Action, EvaluationRequestContext, Resource, Subject, TenantContext};
use time::OffsetDateTime;
use toolkit_canonical_errors::CanonicalError;
use toolkit_odata::{ODataQuery, Page};

use super::*;

const ROOT: Uuid = PLATFORM_ROOT;
const ORG: Uuid = Uuid::from_u128(0x0ee5);
const OTHER_ORG: Uuid = Uuid::from_u128(0x41c6);
/// A workspace of `ORG`: a home a caller acting in it names.
const WORKSPACE: Uuid = Uuid::from_u128(0x3e5);
const SANDBOX: Uuid = Uuid::from_u128(2);
const PERSON: Uuid = Uuid::from_u128(0xde0);

const AM_TENANT: &str = "gts.cf.core.am.tenant.v1~";
const GRAPH_NODE: &str = "gts.cf.core.graph.node.v1~";

/// What studio-user answers: the caller's memberships, as studio-user keeps
/// them. `organizations_of` leaves a suspended one out, as the real one does;
/// a change moves the generation, as a membership write does.
struct Members {
    held: Mutex<Vec<(Uuid, &'static str)>>,
    generation: AtomicU64,
}

impl Members {
    fn active(orgs: &[Uuid]) -> Self {
        Self::with(&orgs.iter().map(|o| (*o, "active")).collect::<Vec<_>>())
    }

    fn with(held: &[(Uuid, &'static str)]) -> Self {
        Self {
            held: Mutex::new(held.to_vec()),
            generation: AtomicU64::new(0),
        }
    }

    /// Replace what is held, as leaving, removal or suspension does.
    fn set(&self, held: &[(Uuid, &'static str)]) {
        *self.held.lock().unwrap() = held.to_vec();
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

#[async_trait]
impl crate::user_profile::OrganizationReader for Members {
    async fn organizations_of(&self, _: &str) -> anyhow::Result<Vec<Uuid>> {
        Ok(self
            .held
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, status)| *status == "active")
            .map(|(org, _)| *org)
            .collect())
    }
    async fn grant_keys_of(&self, subject: &str) -> anyhow::Result<Vec<String>> {
        Ok(vec![subject.to_owned()])
    }
    async fn is_platform_admin(&self, s: &str) -> anyhow::Result<bool> {
        Ok(self.organizations_of(s).await?.contains(&ROOT))
    }
    async fn memberships_of_subject(
        &self,
        _: &str,
    ) -> anyhow::Result<Vec<crate::user_profile::SubjectMembership>> {
        Ok(self
            .held
            .lock()
            .unwrap()
            .iter()
            .map(|(org, status)| crate::user_profile::SubjectMembership {
                org_id: *org,
                role: "member".to_owned(),
                status: (*status).to_owned(),
            })
            .collect())
    }
    fn membership_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

/// The tenant tree: root <- ORG <- WORKSPACE, root <- OTHER_ORG, and the
/// sandbox under the root. Anything else is not there.
fn tenant(id: Uuid) -> Option<Tenant> {
    let parent = match id {
        t if t == ROOT => None,
        t if t == ORG || t == OTHER_ORG || t == SANDBOX => Some(ROOT),
        t if t == WORKSPACE => Some(ORG),
        _ => return None,
    };
    let now = OffsetDateTime::now_utc();
    Some(Tenant {
        id: TenantId(id),
        name: format!("t-{id}"),
        status: TenantStatus::Active,
        tenant_type: None,
        parent_id: parent.map(TenantId),
        self_managed: false,
        depth: u32::from(parent.is_some()),
        child_count: 0,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    })
}

/// No organization has an access config: every one is on the tenant model,
/// as the stand's was. The tree is [`tenant`]'s.
struct NoConfigs;

#[async_trait]
impl AccountManagementClient for NoConfigs {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        _: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn get_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        tenant(id).ok_or_else(|| CanonicalError::internal("no such tenant").create())
    }
    async fn list_children(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<Tenant>, CanonicalError> {
        unimplemented!()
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
        unimplemented!()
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

fn pdp(memberships: &[Uuid]) -> Service {
    pdp_with(Arc::new(Members::active(memberships)))
}

fn pdp_with(members: Arc<Members>) -> Service {
    let hub = Arc::new(ClientHub::new());
    hub.register_scoped::<dyn crate::user_profile::OrganizationReader>(
        ClientScope::gts_id(crate::user_profile::IDENTITY_INSTANCE_ID),
        members,
    );
    Service::new(Arc::new(NoConfigs), hub).with_sandbox(Some(SANDBOX))
}

/// A request from `home`, about `resource_type`, as a tenant-scoped PEP with
/// the hierarchy capability sends it (account-management's `get_tenant`, the
/// domain model's object read).
fn asked(
    resource_type: &str,
    action: &str,
    home: Uuid,
    subject_type: Option<&str>,
) -> EvaluationRequest {
    let mut properties = HashMap::new();
    properties.insert("tenant_id".to_owned(), serde_json::json!(home.to_string()));
    EvaluationRequest {
        subject: Subject {
            id: PERSON,
            subject_type: subject_type.map(str::to_owned),
            properties,
        },
        action: Action {
            name: action.to_owned(),
        },
        resource: Resource {
            resource_type: resource_type.to_owned(),
            id: None,
            properties: HashMap::new(),
        },
        context: EvaluationRequestContext {
            tenant_context: Some(TenantContext {
                root_id: Some(home),
                ..TenantContext::default()
            }),
            token_scopes: vec!["*".to_owned()],
            require_constraints: true,
            capabilities: vec![Capability::TenantHierarchy],
            supported_properties: vec![pep_properties::OWNER_TENANT_ID.to_owned()],
            bearer_token: None,
        },
    }
}

/// Every tenant the answer's constraints admit, by value or as a subtree.
fn admitted(answer: &EvaluationResponse) -> Vec<Uuid> {
    let mut out = Vec::new();
    for c in &answer.context.constraints {
        for p in &c.predicates {
            let ids: Vec<Uuid> = match p {
                Predicate::In(inp) => inp
                    .values
                    .iter()
                    .filter_map(|v| v.as_str().and_then(|s| Uuid::parse_str(s).ok()))
                    .collect(),
                Predicate::InTenantSubtree(t) => t
                    .root_tenant_id
                    .as_str()
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            };
            for id in ids {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    }
    out
}

/// What the stand showed: a person whose token names the root, a member of
/// nothing, read another organization's tenant (so `?organization_id=` and a
/// project's scope resolved) and its domain objects. Now neither.
#[tokio::test]
async fn a_root_home_alone_reaches_no_organization() {
    let pdp = pdp(&[]);
    for subject_type in [
        None,
        Some("user"),
        Some("gts.cf.core.security.subject_user.v1~"),
    ] {
        let tenant = pdp
            .evaluate(asked(AM_TENANT, "get", ROOT, subject_type))
            .await
            .unwrap();
        assert!(!tenant.decision, "{subject_type:?} reached the tenant tree");
        let objects = pdp
            .evaluate(asked(
                crate::domain_model::DOMAIN_OBJECT_RESOURCE,
                "read",
                ROOT,
                subject_type,
            ))
            .await
            .unwrap();
        assert!(!objects.decision, "{subject_type:?} read domain objects");
    }
}

/// A member of one organization, home the root, reaches that organization
/// and not the root's subtree: not another organization.
#[tokio::test]
async fn a_root_home_reaches_only_the_organizations_it_is_a_member_of() {
    let answer = pdp(&[OTHER_ORG])
        .evaluate(asked(AM_TENANT, "get", ROOT, None))
        .await
        .unwrap();
    assert!(answer.decision);
    let reach = admitted(&answer);
    assert!(reach.contains(&OTHER_ORG));
    assert!(
        !reach.contains(&ROOT),
        "the root's subtree is every organization"
    );
    assert!(!reach.contains(&ORG));
}

/// A platform administrator is a member of the root, and reaches through it.
#[tokio::test]
async fn a_platform_administrator_reaches_through_the_root_membership() {
    let answer = pdp(&[ROOT])
        .evaluate(asked(AM_TENANT, "get", ROOT, None))
        .await
        .unwrap();
    assert!(answer.decision);
    assert!(admitted(&answer).contains(&ROOT));
}

/// A service has a tenant and no memberships: its root stays.
#[tokio::test]
async fn a_service_keeps_its_root() {
    for service in ["service", SERVICE_SUBJECT_TYPE] {
        let answer = pdp(&[])
            .evaluate(asked(AM_TENANT, "get", ROOT, Some(service)))
            .await
            .unwrap();
        assert!(answer.decision, "{service}");
        assert!(admitted(&answer).contains(&ROOT), "{service}");
    }
}

/// A request about `target` (graph-storage's `?tenant=`) from a caller whose
/// token names `home`.
fn targeting(
    resource_type: &str,
    home: Uuid,
    target: Uuid,
    subject_type: Option<&str>,
) -> EvaluationRequest {
    let mut r = asked(resource_type, "get", home, subject_type);
    r.context.tenant_context = Some(TenantContext {
        root_id: Some(target),
        ..TenantContext::default()
    });
    r
}

const DOMAIN_OBJECT: &str = crate::domain_model::DOMAIN_OBJECT_RESOURCE;

/// A home the person is an active member of reaches itself, as it always did.
#[tokio::test]
async fn a_members_home_reaches_itself() {
    let answer = pdp(&[ORG])
        .evaluate(asked(AM_TENANT, "get", ORG, None))
        .await
        .unwrap();
    assert!(answer.decision);
    assert_eq!(admitted(&answer), vec![ORG]);
    let objects = pdp(&[ORG])
        .evaluate(asked(DOMAIN_OBJECT, "read", ORG, None))
        .await
        .unwrap();
    assert!(objects.decision);
    assert_eq!(admitted(&objects), vec![ORG]);
}

/// A home under the organization the person belongs to (a caller acting in
/// one of its workspaces) counts: the membership vouches for it.
#[tokio::test]
async fn a_home_under_the_members_organization_counts() {
    let answer = pdp(&[ORG])
        .evaluate(asked(AM_TENANT, "get", WORKSPACE, None))
        .await
        .unwrap();
    assert!(answer.decision);
    assert_eq!(admitted(&answer), vec![WORKSPACE, ORG]);
    let graph = pdp(&[ORG])
        .evaluate(targeting(GRAPH_NODE, ORG, WORKSPACE, None))
        .await
        .unwrap();
    assert!(graph.decision);
    assert_eq!(admitted(&graph), vec![WORKSPACE]);
}

/// The token's `tenant_id` is the identity provider's claim. With no
/// membership behind it, it reaches nothing: not the tenant, not its domain
/// objects, not a tenant under it named as a target.
#[tokio::test]
async fn a_home_without_a_membership_reaches_nothing() {
    let pdp = pdp(&[]);
    for subject_type in [
        None,
        Some("user"),
        Some("gts.cf.core.security.subject_user.v1~"),
    ] {
        for home in [ORG, WORKSPACE] {
            let tenant = pdp
                .evaluate(asked(AM_TENANT, "get", home, subject_type))
                .await
                .unwrap();
            assert!(!tenant.decision, "{subject_type:?} reached {home}");
            let objects = pdp
                .evaluate(asked(DOMAIN_OBJECT, "read", home, subject_type))
                .await
                .unwrap();
            assert!(!objects.decision, "{subject_type:?} read {home}'s objects");
        }
        let graph = pdp
            .evaluate(targeting(GRAPH_NODE, ORG, WORKSPACE, subject_type))
            .await
            .unwrap();
        assert!(
            !graph.decision,
            "{subject_type:?} reached a tenant under its home"
        );
    }
}

/// A member of one organization whose token names another reaches the one
/// they belong to, and nothing of the one the token names.
#[tokio::test]
async fn a_home_the_person_does_not_belong_to_adds_nothing() {
    let pdp = pdp(&[OTHER_ORG]);
    let tenant = pdp
        .evaluate(asked(AM_TENANT, "get", ORG, None))
        .await
        .unwrap();
    assert!(tenant.decision);
    assert_eq!(admitted(&tenant), vec![OTHER_ORG]);
    let objects = pdp
        .evaluate(asked(DOMAIN_OBJECT, "read", ORG, None))
        .await
        .unwrap();
    assert!(objects.decision);
    assert_eq!(admitted(&objects), vec![OTHER_ORG]);
    let graph = pdp
        .evaluate(targeting(GRAPH_NODE, ORG, WORKSPACE, None))
        .await
        .unwrap();
    assert!(!graph.decision);
}

/// A suspended membership grants nothing while it stands, the home it names
/// included.
#[tokio::test]
async fn a_suspended_members_home_reaches_nothing() {
    let pdp = pdp_with(Arc::new(Members::with(&[(ORG, "suspended")])));
    let tenant = pdp
        .evaluate(asked(AM_TENANT, "get", ORG, None))
        .await
        .unwrap();
    assert!(!tenant.decision);
    let objects = pdp
        .evaluate(asked(DOMAIN_OBJECT, "read", ORG, None))
        .await
        .unwrap();
    assert!(!objects.decision);
}

/// Leaving, removal and suspension take the home's reach away on the next
/// request, though the token still names it; reinstatement gives it back.
#[tokio::test]
async fn a_membership_that_ends_takes_the_homes_reach_on_the_next_request() {
    let members = Arc::new(Members::active(&[ORG]));
    let pdp = pdp_with(Arc::clone(&members));
    let reaches = || async {
        pdp.evaluate(asked(AM_TENANT, "get", ORG, None))
            .await
            .unwrap()
            .decision
    };
    assert!(reaches().await);
    members.set(&[]);
    assert!(!reaches().await, "left or removed");
    members.set(&[(ORG, "suspended")]);
    assert!(!reaches().await, "suspended");
    members.set(&[(ORG, "active")]);
    assert!(reaches().await, "reinstated");
}

/// The shared sandbox, the home the realm's brokers give everybody, counts
/// without a membership: nothing hangs under it.
#[tokio::test]
async fn a_sandbox_home_still_reaches_the_sandbox() {
    let answer = pdp(&[])
        .evaluate(asked(AM_TENANT, "get", SANDBOX, None))
        .await
        .unwrap();
    assert!(answer.decision);
    assert_eq!(admitted(&answer), vec![SANDBOX]);
    let both = pdp(&[ORG])
        .evaluate(asked(AM_TENANT, "get", SANDBOX, None))
        .await
        .unwrap();
    assert_eq!(admitted(&both), vec![SANDBOX, ORG]);

    // An installation with no sandbox has no home that counts on its own.
    let hub = Arc::new(ClientHub::new());
    hub.register_scoped::<dyn crate::user_profile::OrganizationReader>(
        ClientScope::gts_id(crate::user_profile::IDENTITY_INSTANCE_ID),
        Arc::new(Members::active(&[])),
    );
    let none = Service::new(Arc::new(NoConfigs), hub)
        .evaluate(asked(AM_TENANT, "get", SANDBOX, None))
        .await
        .unwrap();
    assert!(!none.decision);
}

/// A service names its tenant and holds no memberships: it keeps it, as it
/// keeps its root.
#[tokio::test]
async fn a_service_keeps_its_home() {
    for service in ["service", SERVICE_SUBJECT_TYPE] {
        let answer = pdp(&[])
            .evaluate(asked(AM_TENANT, "get", ORG, Some(service)))
            .await
            .unwrap();
        assert!(answer.decision, "{service}");
        assert_eq!(admitted(&answer), vec![ORG], "{service}");
    }
}

#[test]
fn only_a_service_a_reserved_service_and_the_sandbox_count_on_their_own_word() {
    let sandbox = Some(SANDBOX);
    assert!(!home_in_reach(ORG, None, false, sandbox));
    assert!(!home_in_reach(ORG, Some("user"), false, sandbox));
    assert!(!home_in_reach(ROOT, None, false, sandbox));
    assert!(!home_in_reach(ROOT, Some("user"), false, sandbox));
    assert!(home_in_reach(SANDBOX, None, false, sandbox));
    assert!(home_in_reach(SANDBOX, Some("user"), false, sandbox));
    assert!(!home_in_reach(SANDBOX, None, false, None));
    // A sandbox configured at the root is no sandbox.
    assert!(!home_in_reach(ROOT, None, false, Some(ROOT)));
    assert!(home_in_reach(ROOT, None, true, sandbox));
    for service in ["service", SERVICE_SUBJECT_TYPE] {
        assert!(home_in_reach(ROOT, Some(service), false, sandbox));
        assert!(home_in_reach(ORG, Some(service), false, sandbox));
    }
}

#[tokio::test]
async fn a_membership_vouches_for_its_organization_and_what_lies_under_it() {
    let parent = |t: Uuid| async move { tenant(t).and_then(|t| t.parent_id).map(|p| p.0) };
    assert!(home_vouched(ORG, &[ORG], parent).await);
    assert!(home_vouched(WORKSPACE, &[ORG], parent).await);
    assert!(!home_vouched(ORG, &[OTHER_ORG], parent).await);
    assert!(!home_vouched(WORKSPACE, &[OTHER_ORG], parent).await);
    assert!(!home_vouched(ORG, &[], parent).await);
    assert!(!home_vouched(ROOT, &[ORG], parent).await);
    assert!(home_vouched(ROOT, &[ROOT], parent).await);
    assert!(home_vouched(ORG, &[ROOT], parent).await);
    // A tenant nobody can place is not vouched for.
    assert!(!home_vouched(Uuid::from_u128(0xdead), &[ORG], parent).await);
}

/// A clamp over no tenant admits nothing a tenant owns, and still leaves a
/// platform-global resource (no tenant property) alone.
#[test]
fn a_clamp_over_no_tenant_is_a_refusal() {
    let owned = asked(AM_TENANT, "get", ROOT, None);
    assert!(!tenant_clamp(&owned, &[]).decision);
    let mut global = asked("gts.cf.core.uc.usage_type.v1~", "list", ROOT, None);
    global.context.supported_properties = Vec::new();
    global.context.capabilities = Vec::new();
    assert!(tenant_clamp(&global, &[]).decision);
}
