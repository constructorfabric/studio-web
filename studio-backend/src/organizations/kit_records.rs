//! The kits' records and organization directory (`studio_kit_ports::records`,
//! `studio_kit_ports::org::OrganizationDirectory`), over account-management:
//! what a kit whose backend is a crate of its own keeps on an organization,
//! and what it may know of an organization, read as Studio.
//!
//! A kit's gear writes a document only of a type it holds
//! (`studio_kit_ports::access::GearHeldMetadata`): the PDP refuses anybody's
//! own write of it, and this module refuses the gear any other type, and any
//! gear that is no kit's (a core gear's held documents are its own). Each is
//! read and written as the service, after the gear's own rules decided. The
//! directory answers a name only where the kit's proof of its caller
//! (`studio_kit_ports::reach::Reached`) lets the caller see it.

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
use studio_kit_ports::composition::KitGear;
use studio_kit_ports::reach::Reached;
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

/// Whether `gear` is a kit's gear ([`KitGear`]): the only gears whose
/// documents [`KitRecords`] keeps. A core gear's held documents (an
/// organization's vendor flag, its logo) are written by that gear alone,
/// never through the kits' records, whatever name a caller gives.
pub fn kit_gear(gear: &str) -> bool {
    inventory::iter::<KitGear>
        .into_iter()
        .any(|g| g.gear == gear)
}

/// [`held_by`], for a kit's gear only ([`kit_gear`]).
fn kept_for_a_kit(gear: &str, type_id: &str) -> anyhow::Result<()> {
    if !kit_gear(gear) {
        anyhow::bail!("{gear} is no kit's gear: the kits' records keep nothing for it");
    }
    if !held_by(gear, type_id) {
        anyhow::bail!("{gear} holds no metadata type {type_id}");
    }
    Ok(())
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
        kept_for_a_kit(gear, type_id)?;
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
        kept_for_a_kit(gear, type_id)?;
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

impl Directory {
    /// Tenant `tenant`'s name, read as Studio.
    async fn read_name(&self, tenant: Uuid) -> anyhow::Result<Option<String>> {
        match self.am.get_tenant(&service_context(tenant)?, tenant).await {
            Ok(t) => Ok(Some(t.name)),
            Err(CanonicalError::NotFound { .. }) => Ok(None),
            Err(e) => Err(anyhow!("cannot read the tenant: {e}")),
        }
    }

    /// Whether `tenant` is `above` or hangs under it (a project under a
    /// workspace under an organization), read as Studio.
    async fn at_or_under(&self, tenant: Uuid, above: Uuid) -> anyhow::Result<bool> {
        let mut id = tenant;
        for _ in 0..4 {
            if id == above {
                return Ok(true);
            }
            match self.am.get_tenant(&service_context(id)?, id).await {
                Ok(t) => match t.parent_id {
                    Some(parent) if parent.0 != id => id = parent.0,
                    _ => return Ok(false),
                },
                Err(CanonicalError::NotFound { .. }) => return Ok(false),
                Err(e) => return Err(anyhow!("cannot read the tenant {id}: {e}")),
            }
        }
        Ok(false)
    }

    /// Whether `reached`'s subject may see `tenant`'s name (ADR-0079
    /// Amendment 3): a tenant at or under the one the proof reached; any
    /// organization, to a subject who reaches a vendor (a vendor picks its
    /// company by name, ADR-0086); a vendor organization's own, to anybody
    /// (a company reads it on a share's invitation).
    async fn sees(&self, reached: &Reached, tenant: Uuid) -> anyhow::Result<bool> {
        if self.at_or_under(tenant, reached.tenant()).await? {
            return Ok(true);
        }
        if super::vendor::read(&self.am, reached.tenant()).await? {
            return Ok(true);
        }
        super::vendor::read(&self.am, tenant).await
    }
}

#[async_trait]
impl studio_kit_ports::org::OrganizationDirectory for Directory {
    async fn organization(&self, reached: &Reached, org: Uuid) -> anyhow::Result<Option<String>> {
        let ctx = service_context(org)?;
        if super::sdk::organization_of(self.am.as_ref(), &ctx, org).await != Some(org) {
            return Ok(None);
        }
        if !self.sees(reached, org).await? {
            return Ok(None);
        }
        self.read_name(org).await
    }

    async fn name_of(&self, reached: &Reached, tenant: Uuid) -> anyhow::Result<Option<String>> {
        if !self.sees(reached, tenant).await? {
            return Ok(None);
        }
        self.read_name(tenant).await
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

    #[test]
    fn the_kits_records_keep_a_kits_gear_documents_and_never_a_core_gears() {
        // The vendor flag is held by a core gear: a kit naming that gear is
        // refused, so it cannot make an organization a vendor.
        assert!(held_by(
            "studio-core",
            super::super::vendor::VENDOR_METADATA_TYPE
        ));
        assert!(!kit_gear("studio-core"));
        assert!(kept_for_a_kit("studio-core", super::super::vendor::VENDOR_METADATA_TYPE).is_err());
        // The Git space ledger is studio-connector's, kept through the
        // Git space port only.
        assert!(kept_for_a_kit("studio-connector", gitea_kit::GIT_SPACES_METADATA_TYPE).is_err());
        assert!(kit_gear("studio-vendor-code"));
        assert!(
            kept_for_a_kit(
                "studio-vendor-code",
                "gts.cf.core.am.tenant_metadata.v1~cf.studio.vendor_code.project_shares.v1~"
            )
            .is_ok()
        );
    }
}
