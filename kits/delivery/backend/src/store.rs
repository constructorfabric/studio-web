//! Where environments, bindings and deployment records are kept: one
//! account-management metadata row each, on the organization (environments,
//! deployments) or the project (bindings).
//!
//! Reads are the caller's, so a person reads only what their tenants reach.
//! Writes of environments, deployments and bindings are this gear's: the
//! core keeps them as Studio, through the kits' records port
//! (`studio_kit_ports::records::KitRecords`), in a tenant its proof of the
//! caller reaches (ADR-0079 Amendment 3); a run's bookkeeping reads them the
//! same way ([`Store::load`]). The PDP refuses anybody else's write of those
//! documents (`studio_kit_ports::access::GearHeldMetadata`, registered in
//! `lib.rs`), which is what makes the gear's own checks the only way to
//! change them.
//!
//! What the gear reads on its own authority besides -- an environment's
//! shared connections, a secret it keeps -- it reads as the identity the
//! core makes for it in a proven tenant ([`gear_in`]); it builds none.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use anyhow::anyhow;
use gts::GtsTypeId;
use serde::Serialize;
use serde::de::DeserializeOwned;
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::reach::Reached;
use studio_kit_ports::records::{KitRecords, RecordConflict};

/// The gear that holds environments, deployments and bindings.
pub const GEAR: &str = "studio-environments";

/// This gear acting as itself in `tenant` -- the tenant `within` proves or
/// one under it -- as the core makes it (`reach::as_gear`): what an
/// environment's shared connections and the secrets the gear keeps are read
/// with, once the gear's own rules decided the caller may.
pub async fn gear_in(
    hub: &ClientHub,
    within: &Reached,
    tenant: Uuid,
) -> anyhow::Result<SecurityContext> {
    studio_kit_ports::reach::as_gear(hub, within, GEAR, tenant)
        .await
        .map_err(|e| anyhow!("studio-environments cannot act in {tenant}: {e}"))
}

/// How many times a write re-reads and tries again when somebody else wrote
/// the same row in between.
const WRITE_ATTEMPTS: usize = 4;

#[derive(Clone)]
pub struct Store {
    am: Arc<dyn AccountManagementClient>,
    hub: Arc<ClientHub>,
}

impl Store {
    pub fn new(am: Arc<dyn AccountManagementClient>, hub: Arc<ClientHub>) -> Self {
        Self { am, hub }
    }

    fn records(&self) -> anyhow::Result<Arc<dyn KitRecords>> {
        self.hub
            .get::<dyn KitRecords>()
            .map_err(|_| anyhow!("the kits' records are not available yet"))
    }

    /// The row `type_id` on `tenant` and its version, read by the core as
    /// Studio on `within`'s proof (a run's bookkeeping, a check that needs
    /// the whole row); the default and version 0 when there is none yet.
    pub async fn load<T: DeserializeOwned + Default>(
        &self,
        within: &Reached,
        tenant: Uuid,
        type_id: &str,
    ) -> anyhow::Result<(T, i64)> {
        match self.records()?.load(GEAR, within, tenant, type_id).await? {
            Some(row) => {
                let value = serde_json::from_value(row.value)
                    .map_err(|e| anyhow!("the stored {type_id} is unreadable: {e}"))?;
                Ok((value, row.version))
            }
            None => Ok((T::default(), 0)),
        }
    }

    pub fn am(&self) -> &Arc<dyn AccountManagementClient> {
        &self.am
    }

    /// The row `type_id` on `tenant` and its version, read as `ctx`; the
    /// default and version 0 when there is none yet. Any other failure is an
    /// error: treating it as "empty" and writing would wipe the row.
    pub async fn read<T: DeserializeOwned + Default>(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        type_id: &str,
    ) -> anyhow::Result<(T, i64)> {
        match self
            .am
            .get_metadata(ctx, tenant, GtsTypeId::new(type_id))
            .await
        {
            Ok(entry) => {
                let value = serde_json::from_value(entry.value)
                    .map_err(|e| anyhow!("the stored {type_id} is unreadable: {e}"))?;
                Ok((value, entry.version))
            }
            Err(CanonicalError::NotFound { .. }) => Ok((T::default(), 0)),
            Err(e) => Err(anyhow!("cannot read {type_id}: {e}")),
        }
    }

    /// Read, change and write back the row `type_id` on `tenant`, kept by
    /// the core as Studio on `within`'s proof (the tenant it proves, or one
    /// under it), version-checked so two writers do not lose each other's
    /// change. `change` may refuse; its answer is returned with the written
    /// value.
    pub async fn update<T, R, E>(
        &self,
        within: &Reached,
        tenant: Uuid,
        type_id: &str,
        mut change: impl FnMut(&mut T) -> Result<R, E>,
    ) -> anyhow::Result<Result<(T, R), E>>
    where
        T: DeserializeOwned + Serialize + Default,
    {
        let records = self.records()?;
        let mut last = None;
        for _ in 0..WRITE_ATTEMPTS {
            let (mut value, version): (T, i64) = self.load(within, tenant, type_id).await?;
            let answer = match change(&mut value) {
                Ok(answer) => answer,
                Err(refused) => return Ok(Err(refused)),
            };
            match records
                .save(
                    GEAR,
                    within,
                    tenant,
                    type_id,
                    serde_json::to_value(&value)?,
                    (version > 0).then_some(version),
                )
                .await
            {
                Ok(()) => return Ok(Ok((value, answer))),
                Err(e) if e.downcast_ref::<RecordConflict>().is_some() => last = Some(e),
                Err(e) => return Err(e.context(format!("cannot write {type_id}"))),
            }
        }
        Err(anyhow!(
            "cannot write {type_id}: {}",
            last.map(|e| format!("{e:#}")).unwrap_or_default()
        ))
    }

    /// A tenant's name, read as `ctx`. An error when account-management
    /// does not answer it, or answers no name: a namespace is made of it,
    /// and one made of nothing is not the project's.
    pub async fn tenant_name(&self, ctx: &SecurityContext, tenant: Uuid) -> anyhow::Result<String> {
        let t = self
            .am
            .get_tenant(ctx, tenant)
            .await
            .map_err(|e| anyhow!("account-management did not answer tenant {tenant}: {e}"))?;
        named(tenant, t.name)
    }
}

/// `name` as a tenant's name: not blank.
fn named(tenant: Uuid, name: String) -> anyhow::Result<String> {
    if name.trim().is_empty() {
        Err(anyhow!("tenant {tenant} has no name"))
    } else {
        Ok(name)
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn a_blank_tenant_name_is_an_error_not_a_namespace() {
        let t = Uuid::from_u128(5);
        assert_eq!(named(t, "shop".into()).unwrap(), "shop");
        let e = named(t, "  ".into()).unwrap_err().to_string();
        assert!(
            e.contains("has no name") && e.contains(&t.to_string()),
            "{e}"
        );
    }
}
