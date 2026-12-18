//! The kits' records and organization directory (`studio_kit_ports::records`,
//! `studio_kit_ports::org::OrganizationDirectory`), over account-management:
//! what a kit whose backend is a crate of its own keeps on an organization,
//! and what it may know of an organization, read as Studio.
//!
//! A kit's gear writes a document only of a type it holds
//! (`studio_kit_ports::access::GearHeldMetadata`): the PDP refuses anybody's
//! own write of it, and this module refuses the gear any other type. Each is
//! read and written as the service, after the gear's own rules decided.

use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::anyhow;
use async_trait::async_trait;
use gts::GtsTypeId;
use serde_json::Value;
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::access::GearHeldMetadata;
use studio_kit_ports::records::{KeptRecord, KitRecords, RecordConflict};

use super::logo::SERVICE_SUBJECT_ID;

fn service_context(tenant: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(SERVICE_SUBJECT_ID)
        .subject_type("service")
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("studio-organizations: cannot build a service context: {e}"))
}

/// Whether gear `gear` holds metadata type `type_id`.
pub fn held_by(gear: &str, type_id: &str) -> bool {
    inventory::iter::<GearHeldMetadata>
        .into_iter()
        .any(|h| h.gear == gear && h.type_ids.contains(&type_id))
}

/// [`KitRecords`] over account-management's tenant metadata.
pub struct AmKitRecords(pub Arc<dyn AccountManagementClient>);

#[async_trait]
impl KitRecords for AmKitRecords {
    async fn load(
        &self,
        gear: &str,
        tenant: Uuid,
        type_id: &str,
    ) -> anyhow::Result<Option<KeptRecord>> {
        if !held_by(gear, type_id) {
            anyhow::bail!("{gear} holds no metadata type {type_id}");
        }
        match self
            .0
            .get_metadata(&service_context(tenant)?, tenant, GtsTypeId::new(type_id))
            .await
        {
            Ok(entry) => Ok(Some(KeptRecord {
                value: entry.value,
                version: entry.version,
            })),
            Err(CanonicalError::NotFound { .. }) => Ok(None),
            Err(e) => Err(anyhow!("cannot read {gear}'s record: {e}")),
        }
    }

    async fn save(
        &self,
        gear: &str,
        tenant: Uuid,
        type_id: &str,
        value: Value,
        expected_version: Option<i64>,
    ) -> anyhow::Result<()> {
        if !held_by(gear, type_id) {
            anyhow::bail!("{gear} holds no metadata type {type_id}");
        }
        let mut request = UpsertMetadataRequest::new(GtsTypeId::new(type_id), value);
        if let Some(v) = expected_version {
            request = request.with_expected_version(v);
        }
        match self
            .0
            .upsert_metadata(&service_context(tenant)?, tenant, request)
            .await
        {
            Ok(_) => Ok(()),
            Err(CanonicalError::Aborted { .. }) => Err(RecordConflict.into()),
            Err(e) => Err(anyhow!("cannot keep {gear}'s record: {e}")),
        }
    }
}

/// [`studio_kit_ports::org::OrganizationDirectory`] over account-management
/// and studio-user's answer about an organization's owner.
pub struct Directory {
    pub am: Arc<dyn AccountManagementClient>,
    pub hub: Arc<ClientHub>,
}

#[async_trait]
impl studio_kit_ports::org::OrganizationDirectory for Directory {
    async fn organization(&self, org: Uuid) -> anyhow::Result<Option<String>> {
        let ctx = service_context(org)?;
        if super::sdk::organization_of(self.am.as_ref(), &ctx, org).await != Some(org) {
            return Ok(None);
        }
        self.name_of(org).await
    }

    async fn name_of(&self, tenant: Uuid) -> anyhow::Result<Option<String>> {
        match self.am.get_tenant(&service_context(tenant)?, tenant).await {
            Ok(t) => Ok(Some(t.name)),
            Err(CanonicalError::NotFound { .. }) => Ok(None),
            Err(e) => Err(anyhow!("cannot read the tenant: {e}")),
        }
    }

    async fn is_owner(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        match self
            .hub
            .get_scoped::<dyn crate::user_profile::OrgAuthority>(&ClientScope::gts_id(
                crate::user_profile::IDENTITY_INSTANCE_ID,
            )) {
            Ok(authority) => authority.may_dispose(ctx, org).await,
            Err(_) => false,
        }
    }
}

/// [`studio_kit_ports::org::OrganizationOf`] over account-management's tenant
/// tree, read as Studio: the organization the audit files an event under
/// (ADR-0092 D3).
pub struct OrganizationOf {
    pub am: Arc<dyn AccountManagementClient>,
    /// The platform's root tenant, which answers as itself.
    pub root: Uuid,
}

#[async_trait]
impl studio_kit_ports::org::OrganizationOf for OrganizationOf {
    async fn organization_of(&self, tenant: Uuid) -> anyhow::Result<Option<Uuid>> {
        if tenant == self.root {
            return Ok(Some(tenant));
        }
        let mut id = tenant;
        // A project hangs under a workspace, a workspace under an organization.
        for _ in 0..3 {
            let t = match self.am.get_tenant(&service_context(id)?, id).await {
                Ok(t) => t,
                Err(CanonicalError::NotFound { .. }) => return Ok(None),
                Err(e) => return Err(anyhow!("cannot read the tenant {id}: {e}")),
            };
            if t.tenant_type.as_deref() == Some(super::sdk::ORGANIZATION_TENANT_TYPE) {
                return Ok(Some(id));
            }
            match t.parent_id {
                Some(parent) => id = parent.0,
                None => return Ok(None),
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gear_holds_only_the_types_it_registered() {
        assert!(held_by(
            "studio-connector",
            gitea_kit::GIT_SPACES_METADATA_TYPE
        ));
        assert!(!held_by(
            "studio-vendor-code",
            gitea_kit::GIT_SPACES_METADATA_TYPE
        ));
        assert!(held_by(
            "studio-vendor-code",
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.vendor_code.project_shares.v1~"
        ));
    }
}
