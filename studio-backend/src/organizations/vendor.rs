//! Whether an organization is a vendor (ADR-0073 Amendment 4): it may share
//! any of its projects' code with companies (Vendor code's snapshots, from a
//! project's Shared with tab).
//!
//! Kept as one account-management metadata row on the organization, as its
//! logo is. Read as this gear, once the caller was shown to reach the
//! organization. Written only by this gear, as the service,
//! after checking that the caller is a platform administrator: the PDP
//! refuses anybody else's write of the row
//! (`studio_authz_plugin::GEAR_HELD_METADATA`).

use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::anyhow;
use gts::GtsTypeId;
use serde::{Deserialize, Serialize};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::logo::SERVICE_SUBJECT_ID;

/// The metadata type the flag is kept under, on the organization's tenant.
pub const VENDOR_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.organization.vendor.v1~";

/// The stored row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VendorFlag {
    #[serde(default)]
    pub vendor: bool,
}

fn service_context(tenant: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(SERVICE_SUBJECT_ID)
        .subject_type("service")
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("studio-organizations: cannot build a service context: {e}"))
}

/// The row and its version, read as this gear; `None` when it was never set.
async fn row(
    am: &Arc<dyn AccountManagementClient>,
    org: Uuid,
) -> anyhow::Result<Option<(VendorFlag, i64)>> {
    let ctx = service_context(org)?;
    match am
        .get_metadata(&ctx, org, GtsTypeId::new(VENDOR_METADATA_TYPE))
        .await
    {
        Ok(entry) => {
            let flag: VendorFlag = serde_json::from_value(entry.value)
                .map_err(|e| anyhow!("the stored vendor flag is unreadable: {e}"))?;
            Ok(Some((flag, entry.version)))
        }
        Err(CanonicalError::NotFound { .. }) => Ok(None),
        Err(e) => Err(anyhow!(
            "cannot read whether the organization is a vendor: {e}"
        )),
    }
}

/// Is `org` a vendor? An organization never marked is not.
pub async fn read(am: &Arc<dyn AccountManagementClient>, org: Uuid) -> anyhow::Result<bool> {
    Ok(row(am, org).await?.is_some_and(|(flag, _)| flag.vendor))
}

/// Mark `org` a vendor, or not. Written as the service; the caller's right
/// to it is checked before.
pub async fn write(
    am: &Arc<dyn AccountManagementClient>,
    org: Uuid,
    vendor: bool,
) -> anyhow::Result<()> {
    let version = row(am, org).await?.map(|(_, v)| v);
    // Not a vendor, and never marked: done already.
    if !vendor && version.is_none() {
        return Ok(());
    }
    let value = serde_json::to_value(VendorFlag { vendor })?;
    let mut request = UpsertMetadataRequest::new(GtsTypeId::new(VENDOR_METADATA_TYPE), value);
    if let Some(version) = version {
        request = request.with_expected_version(version);
    }
    am.upsert_metadata(&service_context(org)?, org, request)
        .await
        .map(|_| ())
        .map_err(|e| anyhow!("cannot keep whether the organization is a vendor: {e}"))
}

/// Whether `reached` admits acting in organization `org` as Studio, for a
/// kit's port that does (a Git space opened, a project created, ADR-0079
/// Amendment 3): its subject reaches `org` itself, or the proof is of a
/// vendor organization, whose shares go to other organizations (ADR-0073
/// Amendment 4, ADR-0086). A platform administrator sets the flag, and the
/// PDP refuses anybody's own write of it, so a kit cannot grant it.
pub async fn admits(
    am: &Arc<dyn AccountManagementClient>,
    reached: &studio_kit_ports::reach::Reached,
    org: Uuid,
) -> anyhow::Result<bool> {
    if reached.tenant() == org {
        return Ok(true);
    }
    read(am, reached.tenant()).await
}

/// [`studio_kit_ports::org::OrganizationVendors`] over account-management: a
/// kit's gear asks whether the organization of a project is a vendor (Vendor
/// code, before sharing the project's code).
pub struct Vendors(pub Arc<dyn AccountManagementClient>);

#[async_trait::async_trait]
impl studio_kit_ports::org::OrganizationVendors for Vendors {
    async fn vendor_of(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Option<(Uuid, bool)>> {
        let Some(org) = super::sdk::organization_of(self.0.as_ref(), ctx, tenant).await else {
            return Ok(None);
        };
        Ok(Some((org, read(&self.0, org).await?)))
    }
}
