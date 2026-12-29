//! Core-owned private records. Only the host chooses a kit namespace.
use anyhow::{Result, anyhow, ensure};
use async_trait::async_trait;
use credstore_sdk::{CredStoreClientV1, SecretRef, SecretValue, SharingMode, WritePrecondition};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use studio_kit_ports::{
    connectors::PLATFORM_ROOT_TENANT,
    org::{IDENTITY_INSTANCE_ID, OrgAuthority},
    session::{CredentialChange, DriverStorage, PlatformSettings, SettingsStore},
};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use uuid::Uuid;

fn context() -> Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x4268_7602_7b66_4a40_8e45_9646_9d14_dc54))
        .subject_type("service")
        .subject_tenant_id(PLATFORM_ROOT_TENANT)
        .token_scopes(Vec::new())
        .build()
        .map_err(|_| anyhow!("private storage unavailable"))
}

fn checked_key(kit: &str, name: &str) -> Result<SecretRef> {
    ensure!(
        !kit.is_empty()
            && kit
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
        "invalid kit"
    );
    let prefix = format!("studio-{kit}-");
    let suffix = name
        .strip_prefix(&prefix)
        .ok_or_else(|| anyhow!("outside kit namespace"))?;
    ensure!(
        suffix == "settings"
            || suffix
                .strip_prefix("launch-")
                .and_then(|s| Uuid::parse_str(s).ok())
                .is_some_and(|id| suffix == format!("launch-{id}")),
        "invalid record"
    );
    SecretRef::new(name).map_err(|_| anyhow!("invalid storage key"))
}

#[derive(Serialize, Deserialize)]
struct Stored {
    settings: Value,
    credential: Option<(String, String)>,
}
impl Stored {
    fn public(&self) -> PlatformSettings {
        PlatformSettings {
            settings: self.settings.clone(),
            credential_set: self.credential.is_some(),
        }
    }
}

pub(crate) struct Store {
    hub: Arc<ClientHub>,
    kit: &'static str,
}
impl Store {
    pub(crate) fn new(hub: Arc<ClientHub>, kit: &'static str) -> Self {
        Self { hub, kit }
    }
    fn client(&self) -> Result<Arc<dyn CredStoreClientV1>> {
        self.hub
            .get::<dyn CredStoreClientV1>()
            .map_err(|_| anyhow!("credential storage unavailable"))
    }
    fn config_key(&self) -> String {
        format!("studio-{}-settings", self.kit)
    }
    fn launch_key(&self, id: Uuid) -> String {
        format!("studio-{}-launch-{id}", self.kit)
    }
    async fn authorize(&self, caller: &SecurityContext) -> Result<()> {
        let authority = self
            .hub
            // The identity service registers its authority under its own
            // scope; an unscoped lookup never finds it and refuses everybody.
            .get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
            .map_err(|_| anyhow!("authority unavailable"))?;
        ensure!(
            authority.may_administer_platform(caller).await,
            "platform administrator required"
        );
        Ok(())
    }
    pub(crate) async fn driver_config(
        &self,
    ) -> Result<Option<studio_kit_ports::session::DriverConfig>> {
        if self.client().is_err() {
            return Ok(None);
        }
        Ok(self
            .read::<Stored>(&self.config_key())
            .await?
            .map(|s| (s.settings, s.credential)))
    }
    async fn delete(&self, name: &str) -> Result<()> {
        let key = checked_key(self.kit, name)?;
        self.client()?
            .delete(&context()?, &key, WritePrecondition::Exists)
            .await
            .map_err(|_| anyhow!("cannot remove launch data"))?;
        Ok(())
    }

    async fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let key = checked_key(self.kit, name)?;
        let Some(secret) = self
            .client()?
            .get(&context()?, &key)
            .await
            .map_err(|_| anyhow!("session settings unavailable"))?
        else {
            return Ok(None);
        };
        ensure!(
            secret.sharing == SharingMode::Private,
            "unexpected sharing mode"
        );
        Ok(Some(
            serde_json::from_slice(secret.value.as_bytes())
                .map_err(|_| anyhow!("unreadable session settings"))?,
        ))
    }

    async fn write<T: Serialize>(&self, name: &str, value: &T, replace: bool) -> Result<()> {
        let key = checked_key(self.kit, name)?;
        let data = SecretValue::new(serde_json::to_vec(value)?);
        if replace {
            self.client()?
                .put(
                    &context()?,
                    &key,
                    data,
                    SharingMode::Private,
                    WritePrecondition::Exists,
                )
                .await
                .map_err(|_| anyhow!("cannot replace session settings"))?;
        } else {
            self.client()?
                .create(&context()?, &key, data, SharingMode::Private)
                .await
                .map_err(|_| anyhow!("cannot create session settings"))?;
        }
        Ok(())
    }
}

#[async_trait]
impl SettingsStore for Store {
    async fn current(&self, caller: &SecurityContext) -> Result<Option<PlatformSettings>> {
        self.authorize(caller).await?;
        Ok(self
            .read::<Stored>(&self.config_key())
            .await?
            .map(|s| s.public()))
    }
    async fn save(
        &self,
        caller: &SecurityContext,
        settings: Value,
        change: CredentialChange,
    ) -> Result<PlatformSettings> {
        self.authorize(caller).await?;
        let key = self.config_key();
        let old = self.read::<Stored>(&key).await?;
        let replace = old.is_some();
        let credential = match change {
            CredentialChange::Clear => None,
            CredentialChange::Replace(id, value) => Some((id, value)),
            CredentialChange::Retain(expected) => Some(
                old.filter(|v| v.settings == expected)
                    .and_then(|v| v.credential)
                    .ok_or_else(|| anyhow!("settings changed"))?,
            ),
        };
        let stored = Stored {
            settings,
            credential,
        };
        self.write(&key, &stored, replace).await?;
        Ok(stored.public())
    }
    async fn credential(&self, caller: &SecurityContext) -> Result<Option<(String, String)>> {
        self.authorize(caller).await?;
        Ok(self
            .read::<Stored>(&self.config_key())
            .await?
            .and_then(|s| s.credential))
    }
}
#[async_trait]
impl DriverStorage for Store {
    async fn settings(&self) -> Result<Option<Value>> {
        Ok(self
            .read::<Stored>(&self.config_key())
            .await?
            .map(|s| s.settings))
    }
    async fn launch(&self, id: Uuid) -> Result<Option<Vec<u8>>> {
        self.read(&self.launch_key(id)).await
    }
    async fn create(&self, id: Uuid, record: Vec<u8>) -> Result<()> {
        self.write(&self.launch_key(id), &record, false).await
    }
    async fn remove(&self, id: Uuid) -> Result<()> {
        self.delete(&self.launch_key(id)).await
    }
    async fn record(&self, expected: &Value, settings: Value) -> Result<bool> {
        let key = self.config_key();
        let Some(old) = self.read::<Stored>(&key).await? else {
            return Ok(false);
        };
        if old.settings != *expected {
            return Ok(false);
        }
        let stored = Stored {
            settings,
            credential: old.credential,
        };
        self.write(&key, &stored, true).await?;
        Ok(true)
    }
}

#[test]
fn private_records_are_scoped_to_the_exact_host_assigned_kit() {
    assert!(context().is_ok());
    let id = Uuid::nil();
    assert!(checked_key("alpha", "studio-alpha-settings").is_ok());
    assert!(checked_key("alpha", &format!("studio-alpha-launch-{id}")).is_ok());
    for key in [
        "studio-beta-settings",
        "studio-alpha-other-settings",
        "studio-alpha-launch-../settings",
        "studio-alpha-launch-bad",
        "studio-alpha-settings/extra",
        "other",
    ] {
        assert!(checked_key("alpha", key).is_err());
    }
    assert!(checked_key("../alpha", "studio-../alpha-settings").is_err());
}
#[test]
fn admin_projection_has_only_settings_and_presence() {
    let stored = Stored {
        settings: serde_json::json!({"enabled":true}),
        credential: Some(Default::default()),
    };
    let PlatformSettings {
        settings,
        credential_set,
    } = stored.public();
    assert!(credential_set);
    assert_eq!(settings, serde_json::json!({"enabled":true}));
}

#[cfg(test)]
mod authority_lookup_tests {
    use super::*;

    struct Admins;
    #[async_trait]
    impl OrgAuthority for Admins {
        async fn may_administer(&self, _: &SecurityContext, _: Uuid, _: &str) -> bool {
            false
        }
        async fn may_dispose(&self, _: &SecurityContext, _: Uuid) -> bool {
            false
        }
        async fn may_administer_platform(&self, _: &SecurityContext) -> bool {
            true
        }
    }

    /// The authority is found where the identity service registers it.
    #[tokio::test]
    async fn a_platform_administrator_is_found_under_the_identity_scope() {
        let hub = Arc::new(ClientHub::new());
        hub.register_scoped::<dyn OrgAuthority>(
            ClientScope::gts_id(IDENTITY_INSTANCE_ID),
            Arc::new(Admins),
        );
        let caller = SecurityContext::builder()
            .subject_id(Uuid::from_u128(7))
            .subject_tenant_id(Uuid::from_u128(1))
            .build()
            .unwrap();
        Store::new(hub, "a-kit").authorize(&caller).await.unwrap();
    }
}
