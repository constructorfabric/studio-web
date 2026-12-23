//! The kits' records and organization directory (`studio_kit_ports::records`,
//! `studio_kit_ports::org::OrganizationDirectory`), over account-management:
//! what a kit whose backend is a crate of its own keeps on an organization,
//! and what it may know of an organization, read as Studio.
//!
//! A kit's gear writes a document only of a type it holds
//! (`studio_kit_ports::access::GearHeldMetadata`): the PDP refuses anybody's
//! own write of it, and this module refuses the gear any other type, and any
//! gear that is no kit's (a core gear's held documents are its own). Each is
//! read and written as the gear's own service subject, which the core makes
//! ([`gear_context`]), after the gear's own rules decided, and only in a
//! tenant the kit's proof of its caller (`studio_kit_ports::reach::Reached`)
//! sees ([`sees`]): the directory answers a name by the same rule
//! (ADR-0079 Amendment 3). A document the gear keeps in the domain model is
//! read and written through the client it keeps it with
//! (`crate::model_metadata::kept_client`).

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
use studio_kit_ports::reach::{NotReached, Reached};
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

/// The namespace a kit gear's own subject id is made in: v5 of the gear's
/// name ([`gear_subject`]).
const KIT_GEAR_SUBJECTS: Uuid = Uuid::from_u128(0x6b17_9e05_2c4d_4f3a_9e8b_0a79_3a3d_0b51);

/// The subject a kit's gear acts as on its own authority: one per gear, made
/// by the core from the gear's name, so account-management's audit says
/// which gear wrote a row. A kit's crate never names it.
pub fn gear_subject(gear: &str) -> Uuid {
    Uuid::new_v5(&KIT_GEAR_SUBJECTS, gear.as_bytes())
}

/// Kit gear `gear` acting as itself in `tenant`: its own service subject,
/// every scope, the tenant everything downstream reads and writes in. Made
/// only once the caller's proof was checked (`sees`, or [`at_or_under`] for
/// `TenantReach::as_gear`).
pub fn gear_context(gear: &str, tenant: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(gear_subject(gear))
        .subject_type("service")
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("cannot build {gear}'s own context: {e}"))
}

/// The namespace a kit gear's subject for reading the platform's root is
/// made in ([`root_reader_subject`]): not [`KIT_GEAR_SUBJECTS`], so the
/// reader is never the gear's own subject.
const KIT_GEAR_ROOT_READERS: Uuid = Uuid::from_u128(0x7f3e_52a1_0c6b_4d29_8a47_e1b0_9d63_c218);

/// The subject a kit's gear reads the platform's root as
/// (`TenantReach::as_gear_reading_root`): one per gear, apart from its own
/// ([`gear_subject`]), so the core's stores tell a read of the platform's
/// tier from a write and refuse the write ([`reads_root_only`]).
pub fn root_reader_subject(gear: &str) -> Uuid {
    Uuid::new_v5(&KIT_GEAR_ROOT_READERS, gear.as_bytes())
}

/// Kit gear `gear` reading the platform's root: its reader subject in the
/// root, a service subject with no bearer, as the gear itself is.
pub fn root_reader_context(gear: &str) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(root_reader_subject(gear))
        .subject_type("service")
        .subject_tenant_id(studio_kit_ports::connectors::PLATFORM_ROOT_TENANT)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("cannot build {gear}'s reader of the root: {e}"))
}

/// Whether `ctx` is a kit gear's reader of the platform's root
/// ([`root_reader_context`]): what reads the platform's tier and writes
/// nothing. The core's stores refuse it any write.
pub fn reads_root_only(ctx: &SecurityContext) -> bool {
    static READERS: std::sync::OnceLock<std::collections::HashSet<Uuid>> =
        std::sync::OnceLock::new();
    ctx.subject_type() == Some("service")
        && ctx.bearer_token().is_none()
        && READERS
            .get_or_init(|| {
                inventory::iter::<KitGear>
                    .into_iter()
                    .map(|g| root_reader_subject(g.gear))
                    .collect()
            })
            .contains(&ctx.subject_id())
}

/// Whether `tenant` is `above` or hangs under it (a project under a
/// workspace under an organization), read as Studio.
pub async fn at_or_under(
    am: &dyn AccountManagementClient,
    tenant: Uuid,
    above: Uuid,
) -> anyhow::Result<bool> {
    let mut id = tenant;
    for _ in 0..4 {
        if id == above {
            return Ok(true);
        }
        match am.get_tenant(&service_context(id)?, id).await {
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

/// Whether `reached`'s subject sees `tenant` (ADR-0079 Amendment 3): a
/// tenant at or under the one the proof reached; any organization, to a
/// subject who reaches a vendor (a vendor picks its company by name, and a
/// share lands in the company, ADR-0086); a vendor organization's own, to
/// anybody (a company reads it on a share's invitation, and answers the share
/// in the vendor's ledger). The directory names, and the kits' records keep,
/// only what this admits.
pub async fn sees(
    am: &Arc<dyn AccountManagementClient>,
    reached: &Reached,
    tenant: Uuid,
) -> anyhow::Result<bool> {
    if at_or_under(am.as_ref(), tenant, reached.tenant()).await? {
        return Ok(true);
    }
    if super::vendor::read(am, reached.tenant()).await? {
        return Ok(true);
    }
    super::vendor::read(am, tenant).await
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

impl AmKitRecords {
    /// The context `gear`'s document of `type_id` on `tenant` is read and
    /// written as, once the gear is a kit's that holds the type and
    /// `within` sees the tenant; and the client it is kept through: the one
    /// the gear keeps it in the model with, else account-management.
    async fn admitted(
        &self,
        gear: &str,
        within: &Reached,
        tenant: Uuid,
        type_id: &str,
    ) -> anyhow::Result<(SecurityContext, Arc<dyn AccountManagementClient>)> {
        kept_for_a_kit(gear, type_id)?;
        if !sees(&self.0, within, tenant).await? {
            return Err(
                anyhow::Error::new(NotReached::Refused(tenant)).context(format!(
                    "{gear}'s record on {tenant} is not within its caller's reach"
                )),
            );
        }
        let client =
            crate::model_metadata::kept_client(type_id).unwrap_or_else(|| Arc::clone(&self.0));
        Ok((gear_context(gear, tenant)?, client))
    }
}

#[async_trait]
impl KitRecords for AmKitRecords {
    async fn load(
        &self,
        gear: &str,
        within: &Reached,
        tenant: Uuid,
        type_id: &str,
    ) -> anyhow::Result<Option<KeptRecord>> {
        let (ctx, client) = self.admitted(gear, within, tenant, type_id).await?;
        match client
            .get_metadata(&ctx, tenant, GtsTypeId::new(type_id))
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
        within: &Reached,
        tenant: Uuid,
        type_id: &str,
        value: Value,
        expected_version: Option<i64>,
    ) -> anyhow::Result<()> {
        let (ctx, client) = self.admitted(gear, within, tenant, type_id).await?;
        let mut request = UpsertMetadataRequest::new(GtsTypeId::new(type_id), value);
        if let Some(v) = expected_version {
            request = request.with_expected_version(v);
        }
        match client.upsert_metadata(&ctx, tenant, request).await {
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

    /// Whether `reached`'s subject may see `tenant`'s name ([`sees`]).
    async fn sees(&self, reached: &Reached, tenant: Uuid) -> anyhow::Result<bool> {
        sees(&self.am, reached, tenant).await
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

    /// A kit's gear and a metadata type it holds, whichever linked kit's.
    fn a_kit_gear_and_its_type() -> (&'static str, &'static str) {
        inventory::iter::<GearHeldMetadata>
            .into_iter()
            .filter(|h| kit_gear(h.gear))
            .find_map(|h| h.type_ids.first().map(|t| (h.gear, *t)))
            .expect("no kit's gear holds a metadata type")
    }

    /// A kit gear's reader of the root is a subject apart from the gear's
    /// own, and only it reads the root only: the gear itself, a core gear's
    /// name and a person are not readers.
    #[test]
    fn a_kit_gears_reader_of_the_root_is_not_its_own_subject() {
        let gear = inventory::iter::<KitGear>
            .into_iter()
            .next()
            .expect("no kit's gear is linked")
            .gear;
        assert_ne!(root_reader_subject(gear), gear_subject(gear));
        let reader = root_reader_context(gear).unwrap();
        assert_eq!(
            reader.subject_tenant_id(),
            studio_kit_ports::connectors::PLATFORM_ROOT_TENANT
        );
        assert!(reads_root_only(&reader));
        let own = gear_context(gear, studio_kit_ports::connectors::PLATFORM_ROOT_TENANT).unwrap();
        assert!(!reads_root_only(&own));
        assert!(!reads_root_only(
            &root_reader_context("studio-core").unwrap()
        ));
        let person = SecurityContext::builder()
            .subject_id(root_reader_subject(gear))
            .subject_type("service")
            .subject_tenant_id(studio_kit_ports::connectors::PLATFORM_ROOT_TENANT)
            .bearer_token("t0ken".to_owned())
            .build()
            .unwrap();
        assert!(
            !reads_root_only(&person),
            "a token from outside is no reader"
        );
    }

    /// A gear holds the types it registered and not another gear's.
    #[test]
    fn a_gear_holds_only_the_types_it_registered() {
        let (gear, type_id) = a_kit_gear_and_its_type();
        assert!(held_by(gear, type_id));
        let (other, theirs) = inventory::iter::<GearHeldMetadata>
            .into_iter()
            .filter(|h| h.gear != gear)
            .find_map(|h| {
                h.type_ids
                    .iter()
                    .find(|t| !held_by(gear, t))
                    .map(|t| (h.gear, *t))
            })
            .expect("another gear holds a type of its own");
        assert!(held_by(other, theirs));
        assert!(!held_by(gear, theirs));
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
        assert!(!kit_gear("studio-connector"));
        assert!(
            kept_for_a_kit("studio-connector", studio_kit_ports::git_space::LEDGER_TYPE).is_err()
        );
        // A kit's gear's own type is kept for it.
        let (gear, type_id) = a_kit_gear_and_its_type();
        assert!(kit_gear(gear));
        assert!(kept_for_a_kit(gear, type_id).is_ok());
    }
}
