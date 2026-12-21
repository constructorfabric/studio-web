//! Who contributes to the platform's gear repositories besides its
//! administrators (ADR-0042 §4's gear curators, ADR-0079 Amendment 4): the
//! core's own list, which the core's check reads
//! (`TenantReach::contribute_to_platform`).
//!
//! Kept as one account-management metadata row on the platform's root, as an
//! organization's vendor flag is on the organization. Read as this gear.
//! Written only by this gear, as the service, after checking that the caller
//! is a platform administrator: the PDP refuses anybody else's write of the
//! row (`studio_authz_plugin::GEAR_HELD_METADATA`), so no kit names a
//! contributor itself. A kit that keeps its own list of curators (the
//! catalogue's, with their names) hands it to the core through a platform
//! administrator's request.

use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::anyhow;
use gts::GtsTypeId;
use serde::{Deserialize, Serialize};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::logo::SERVICE_SUBJECT_ID;

/// The metadata type the list is kept under, on the platform's root.
pub const PLATFORM_CONTRIBUTORS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.platform.gear_contributors.v1~";

/// The platform's root, where the row is.
const ROOT: Uuid = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;

/// The stored row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contributors {
    /// Their Studio person ids (`org::PersonResolver::resolve_caller`).
    #[serde(default)]
    pub people: Vec<String>,
}

fn service_context() -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(SERVICE_SUBJECT_ID)
        .subject_type("service")
        .subject_tenant_id(ROOT)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("studio-organizations: cannot build a service context: {e}"))
}

/// The row and its version, read as this gear; `None` when it was never set.
async fn row(am: &Arc<dyn AccountManagementClient>) -> anyhow::Result<Option<(Contributors, i64)>> {
    let ctx = service_context()?;
    match am
        .get_metadata(
            &ctx,
            ROOT,
            GtsTypeId::new(PLATFORM_CONTRIBUTORS_METADATA_TYPE),
        )
        .await
    {
        Ok(entry) => {
            let list: Contributors = serde_json::from_value(entry.value)
                .map_err(|e| anyhow!("the stored platform contributors are unreadable: {e}"))?;
            Ok(Some((list, entry.version)))
        }
        Err(CanonicalError::NotFound { .. }) => Ok(None),
        Err(e) => Err(anyhow!(
            "cannot read who contributes to the platform's gear repositories: {e}"
        )),
    }
}

/// The people the platform named; none when it never named any.
pub async fn read(am: &Arc<dyn AccountManagementClient>) -> anyhow::Result<Vec<String>> {
    Ok(row(am)
        .await?
        .map(|(list, _)| list.people)
        .unwrap_or_default())
}

/// Name them, replacing the list. Written as the service; the caller's right
/// to it is checked before.
pub async fn write(am: &Arc<dyn AccountManagementClient>, people: &[String]) -> anyhow::Result<()> {
    let version = row(am).await?.map(|(_, v)| v);
    let mut people: Vec<String> = people
        .iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    people.sort();
    people.dedup();
    // Nobody named, and never set: done already.
    if people.is_empty() && version.is_none() {
        return Ok(());
    }
    let value = serde_json::to_value(Contributors { people })?;
    let mut request =
        UpsertMetadataRequest::new(GtsTypeId::new(PLATFORM_CONTRIBUTORS_METADATA_TYPE), value);
    if let Some(version) = version {
        request = request.with_expected_version(version);
    }
    am.upsert_metadata(&service_context()?, ROOT, request)
        .await
        .map(|_| ())
        .map_err(|e| {
            anyhow!("cannot keep who contributes to the platform's gear repositories: {e}")
        })
}

/// Does the core vouch for `person` contributing to the platform's gear
/// repositories? A platform administrator, or a person the list names.
pub fn admitted(platform_administrator: bool, named: &[String], person: &str) -> bool {
    platform_administrator || named.iter().any(|n| n == person)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A platform administrator contributes, named or not; a named curator
    /// contributes; anybody else does not.
    #[test]
    fn an_administrator_or_a_named_curator_contributes_and_nobody_else() {
        let curator = "person-11";
        let other = "person-12";
        let named = [curator.to_owned()];
        let table = [
            ("administrator", true, other, true),
            ("administrator, named too", true, curator, true),
            ("named curator", false, curator, true),
            ("neither", false, other, false),
        ];
        for (who, admin, subject, expected) in table {
            assert_eq!(admitted(admin, &named, subject), expected, "{who}");
        }
        assert!(
            !admitted(false, &[], curator),
            "nobody named, nobody but administrators"
        );
    }
}
