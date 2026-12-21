//! A kit gear's identities at the platform's root (ADR-0079 Amendment 3):
//! its own, which writes, only on a proof of the root; its reader, which
//! the core's stores refuse any write, on any proof.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    UpdateTenantRequest, UpsertMetadataRequest,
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
const GEAR: &str = "studio-components-catalog";

/// Account-management nobody asks: every decision here is made before it.
struct Unasked;

#[async_trait]
impl AccountManagementClient for Unasked {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        _: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!("account-management is not asked here")
    }
    async fn get_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!("account-management is not asked here")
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
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<MetadataEntry, CanonicalError> {
        unimplemented!("account-management is not asked here")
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
        core().as_gear(&within, GEAR, ROOT).await.err(),
        Some(NotReached::Refused(ROOT))
    );
    let reader = core().as_gear_reading_root(&within, GEAR).await.unwrap();
    assert_eq!(reader.subject_tenant_id(), ROOT);
    assert!(kit_records::reads_root_only(&reader));
    assert_ne!(reader.subject_id(), kit_records::gear_subject(GEAR));
}

/// A platform administrator's proof of the root: the gear's own identity,
/// which writes there.
#[tokio::test]
async fn on_a_proof_of_the_root_a_gear_acts_there_as_itself() {
    let within = Reached::vouch(voucher(), &person(ORG), ROOT).unwrap();
    let own = core().as_gear(&within, GEAR, ROOT).await.unwrap();
    assert_eq!(own.subject_tenant_id(), ROOT);
    assert_eq!(own.subject_id(), kit_records::gear_subject(GEAR));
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
