//! The sandbox tenant is seeded once, under the root, as a tenant that is not
//! an organization and can hold nothing.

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
use toolkit_odata::{ODataQuery, Page};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::*;
use crate::organizations::sdk::{ORGANIZATION_TENANT_TYPE, organization_of};

const ROOT: Uuid = Uuid::from_u128(1);
const PLATFORM_TYPE: &str = "gts.cf.core.am.tenant_type.v1~cf.core.am.platform.v1~";

/// Tenants by id: parent and type. Creating one under a parent it does not
/// hold fails, as account-management does before its root exists.
struct Tenants {
    tenants: Mutex<HashMap<Uuid, (Option<Uuid>, String)>>,
    creates: Mutex<Vec<CreateTenantRequest>>,
}

impl Tenants {
    fn new(with_root: bool) -> Self {
        let mut tenants = HashMap::new();
        if with_root {
            tenants.insert(ROOT, (None, PLATFORM_TYPE.to_owned()));
        }
        Self {
            tenants: Mutex::new(tenants),
            creates: Mutex::default(),
        }
    }

    fn created(&self) -> usize {
        self.creates.lock().unwrap().len()
    }
}

fn ctx() -> SecurityContext {
    seeder_context(ROOT).unwrap()
}

fn missing() -> CanonicalError {
    CanonicalError::internal("no such tenant").create()
}

#[async_trait]
impl AccountManagementClient for Tenants {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        request: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        let mut tenants = self.tenants.lock().unwrap();
        if !tenants.contains_key(&request.parent_id) {
            return Err(CanonicalError::internal("parent not found").create());
        }
        if tenants.contains_key(&request.child_id) {
            return Err(CanonicalError::internal("already exists").create());
        }
        tenants.insert(
            request.child_id,
            (Some(request.parent_id), request.tenant_type.to_string()),
        );
        let made = tenant(
            request.child_id,
            Some(request.parent_id),
            request.tenant_type.as_ref(),
        );
        self.creates.lock().unwrap().push(request);
        Ok(made)
    }
    async fn get_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        let tenants = self.tenants.lock().unwrap();
        let (parent, kind) = tenants.get(&id).ok_or_else(missing)?;
        Ok(tenant(id, *parent, kind))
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
        unimplemented!()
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

#[tokio::test]
async fn the_sandbox_is_created_once_under_the_root() {
    let am = Tenants::new(true);
    let id = DEFAULT_SANDBOX_TENANT_ID;

    assert_eq!(
        ensure(&am, &ctx(), ROOT, id).await.unwrap(),
        Seeded::Created
    );
    assert_eq!(
        ensure(&am, &ctx(), ROOT, id).await.unwrap(),
        Seeded::Present
    );
    assert_eq!(am.created(), 1);

    let made = &am.creates.lock().unwrap()[0];
    assert_eq!(made.child_id, id);
    assert_eq!(made.parent_id, ROOT);
    assert_eq!(made.tenant_type.to_string(), SANDBOX_TENANT_TYPE);
}

#[tokio::test]
async fn before_the_root_exists_seeding_fails_and_a_later_try_creates_it() {
    let am = Tenants::new(false);
    let id = DEFAULT_SANDBOX_TENANT_ID;

    assert!(ensure(&am, &ctx(), ROOT, id).await.is_err());
    am.tenants
        .lock()
        .unwrap()
        .insert(ROOT, (None, PLATFORM_TYPE.to_owned()));
    assert_eq!(
        ensure(&am, &ctx(), ROOT, id).await.unwrap(),
        Seeded::Created
    );
}

#[tokio::test]
async fn a_tenant_of_another_type_at_that_id_is_left_alone() {
    let am = Tenants::new(true);
    let id = DEFAULT_SANDBOX_TENANT_ID;
    am.tenants
        .lock()
        .unwrap()
        .insert(id, (Some(ROOT), ORGANIZATION_TENANT_TYPE.to_owned()));

    let refused = ensure(&am, &ctx(), ROOT, id).await.unwrap_err();
    assert!(
        refused.to_string().contains("not as the sandbox"),
        "{refused:#}"
    );
    assert_eq!(am.created(), 0);
}

/// Naming the sandbox reaches no organization: it is not one, and the walk up
/// from it finds none.
#[tokio::test]
async fn the_sandbox_is_not_an_organization() {
    assert_ne!(SANDBOX_TENANT_TYPE, ORGANIZATION_TENANT_TYPE);
    let am = Tenants::new(true);
    let id = DEFAULT_SANDBOX_TENANT_ID;
    ensure(&am, &ctx(), ROOT, id).await.unwrap();

    assert_eq!(organization_of(&am, &ctx(), id).await, None);
}

#[test]
fn the_configured_id_defaults_to_the_brokers_and_blank_seeds_none() {
    assert_eq!(
        configured("00000000-0000-0000-0000-000000000002", ROOT).unwrap(),
        Some(DEFAULT_SANDBOX_TENANT_ID)
    );
    assert_eq!(
        super::super::StudioOrganizationsConfig::default().sandbox_tenant_id,
        "00000000-0000-0000-0000-000000000002"
    );
    assert_eq!(configured("  ", ROOT).unwrap(), None);
    // The root is never made a sandbox.
    assert_eq!(configured(&ROOT.to_string(), ROOT).unwrap(), None);
    assert!(configured("not-a-uuid", ROOT).is_err());
}

/// Every profile declares the type, as a child of the platform root and a
/// parent of nothing: no organization, workspace or project can hang under
/// the sandbox, so the reach it gives ends at itself.
#[test]
fn every_profile_declares_the_sandbox_as_a_leaf_under_the_root() {
    let profiles = [
        ("dev.yaml", include_str!("../../config/dev.yaml")),
        ("docker.yaml", include_str!("../../config/docker.yaml")),
        ("k8s.yaml", include_str!("../../config/k8s.yaml")),
        ("oidc.yaml", include_str!("../../config/oidc.yaml")),
        ("postgres.yaml", include_str!("../../config/postgres.yaml")),
        (
            "stand-product.yaml",
            include_str!("../../config/stand-product.yaml"),
        ),
    ];
    let sandbox_id = format!("gts://{SANDBOX_TENANT_TYPE}");
    for (name, text) in profiles {
        let doc: serde_yaml::Value = serde_yaml::from_str(text).unwrap();
        let entities = doc["gears"]["types-registry"]["config"]["entities"]
            .as_sequence()
            .unwrap_or_else(|| panic!("{name}: no types-registry entities"));
        let sandbox = entities
            .iter()
            .find(|e| e["$id"].as_str() == Some(sandbox_id.as_str()))
            .unwrap_or_else(|| panic!("{name}: the sandbox tenant type is not declared"));
        let parents: Vec<&str> = sandbox["x-gts-traits"]["allowed_parent_types"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        assert_eq!(parents, [PLATFORM_TYPE], "{name}");
        for e in entities {
            let admits = e["x-gts-traits"]["allowed_parent_types"]
                .as_sequence()
                .is_some_and(|ps| ps.iter().any(|p| p.as_str() == Some(SANDBOX_TENANT_TYPE)));
            assert!(!admits, "{name}: {:?} may hang under the sandbox", e["$id"]);
        }
    }
}

/// The audit's organization of a tenant (ADR-0092 D3): a project's and a
/// workspace's is the organization above them, the root answers as itself,
/// and the sandbox, under no organization, has none.
#[tokio::test]
async fn the_audit_files_a_tenant_under_its_organization() {
    use crate::organizations::sdk::{PROJECT_TENANT_TYPE, WORKSPACE_TENANT_TYPE};
    use studio_kit_ports::org::OrganizationOf as _;
    let am = Arc::new(Tenants::new(true));
    let (org, ws, project) = (
        Uuid::from_u128(0x0a),
        Uuid::from_u128(0x0b),
        Uuid::from_u128(0x0c),
    );
    {
        let mut t = am.tenants.lock().unwrap();
        t.insert(org, (Some(ROOT), ORGANIZATION_TENANT_TYPE.to_owned()));
        t.insert(ws, (Some(org), WORKSPACE_TENANT_TYPE.to_owned()));
        t.insert(project, (Some(ws), PROJECT_TENANT_TYPE.to_owned()));
    }
    ensure(am.as_ref(), &ctx(), ROOT, DEFAULT_SANDBOX_TENANT_ID)
        .await
        .unwrap();
    let of = crate::organizations::kit_records::OrganizationOf {
        am: am.clone(),
        root: ROOT,
    };
    assert_eq!(of.organization_of(project).await.unwrap(), Some(org));
    assert_eq!(of.organization_of(ws).await.unwrap(), Some(org));
    assert_eq!(of.organization_of(org).await.unwrap(), Some(org));
    assert_eq!(of.organization_of(ROOT).await.unwrap(), Some(ROOT));
    assert_eq!(
        of.organization_of(DEFAULT_SANDBOX_TENANT_ID).await.unwrap(),
        None
    );
}
