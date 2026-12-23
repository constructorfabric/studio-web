//! An organization's CI (ADR-0090 §3): where its projects' builds and
//! pipelines run. `studio`, the default, is Studio's own CI on Kubernetes (the
//! BuildKit build Job, ADR-0062); any other value is a CI a kit brings and
//! registers (`studio_kit_ports::org::CiKit`), which needs that kit.
//!
//! Kept as one account-management metadata row on the organization, as the
//! vendor flag is. Read as this gear, once the caller was shown to reach the
//! organization. Written only by this gear, as the service, after checking
//! that the caller administers the organization's builds or is a platform
//! administrator, and that every kit the choice needs applies to the
//! organization: the PDP refuses anybody else's write of the row
//! (`studio_authz_plugin::GEAR_HELD_METADATA`).
//!
//! The core names only its own value, never a kit: every other value, the
//! kit it needs and where a project's build then starts are the kit's own
//! word (`studio_kit_ports::org::CiKit`, submitted from the kit's module),
//! and which kits apply comes through `KitPresence` (ADR-0079). What is
//! stored and what the API and MCP take are the values as registered.

use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::anyhow;
use gts::GtsTypeId;
use serde::{Deserialize, Serialize};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::logo::SERVICE_SUBJECT_ID;

/// The metadata type the choice is kept under, on the organization's tenant.
pub const CI_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.organization.ci.v1~";

/// The privileges that let an organization's role choose its CI: those the
/// switched-on kits that administer its builds and environments register
/// (`studio_kit_ports::org::CiPrivilege`), sorted. Its owner and a platform
/// administrator may without one; while there is none, only they may.
pub fn ci_privileges() -> Vec<&'static str> {
    studio_kit_ports::org::ci_privileges()
        .into_iter()
        .filter(|c| crate::composition::kit_on(c.kit))
        .map(|c| c.privilege)
        .collect()
}

/// Where an organization's builds and pipelines run: Studio's own CI, or one
/// a linked kit registered (`studio_kit_ports::org::CiKit`), by the value it
/// is spelled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ci(&'static str);

impl Default for Ci {
    fn default() -> Self {
        Ci::STUDIO
    }
}

impl Ci {
    /// Studio's own CI on Kubernetes: the BuildKit build Job.
    pub const STUDIO: Ci = Ci("studio");

    /// Every value, in the order a screen offers them: Studio's own, then
    /// the kits' as registered.
    pub fn all() -> Vec<Ci> {
        std::iter::once(Ci::STUDIO)
            .chain(
                studio_kit_ports::org::ci_kits()
                    .into_iter()
                    .filter(|c| c.ci != Ci::STUDIO.0)
                    .map(|c| Ci(c.ci)),
            )
            .collect()
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }

    /// A value as the API spells it, case and surrounding blanks aside; a
    /// value no linked kit registers is none.
    pub fn parse(raw: &str) -> Option<Ci> {
        let raw = raw.trim();
        Ci::all()
            .into_iter()
            .find(|c| c.as_str().eq_ignore_ascii_case(raw))
    }

    /// The registration of a kit's CI; `None` for Studio's own.
    fn registered(self) -> Option<&'static studio_kit_ports::org::CiKit> {
        if self == Ci::STUDIO {
            return None;
        }
        studio_kit_ports::org::ci_kits()
            .into_iter()
            .find(|c| c.ci == self.0)
    }

    /// The kit that must apply to the organization for this choice, as the
    /// kit that brings it says. `None` for Studio's own CI, which needs none.
    pub fn requires_kit(self) -> Option<&'static str> {
        self.registered().map(|c| c.kit)
    }

    /// The ADR-0089 `build_on` kind a project's build configuration starts
    /// from when its members chose none (ADR-0090 §4): an environment's
    /// cluster for Studio's CI, what the kit says for its own.
    pub fn build_on(self) -> &'static str {
        self.registered().map_or("environment", |c| c.build_on)
    }

    /// What a person reads for this CI: Studio's own CI's name, or the one
    /// its kit registered.
    pub fn label(self) -> &'static str {
        self.registered().map_or("Studio CI", |c| c.label)
    }

    /// Whether this choice may be made where `kits` apply. A CI no linked
    /// kit brings is never available.
    pub fn available(self, kits: &[String]) -> bool {
        if self == Ci::STUDIO {
            return true;
        }
        self.requires_kit()
            .is_some_and(|kit| kits.iter().any(|k| k == kit))
    }
}

/// The values the API takes, for a refusal's words.
pub fn values() -> String {
    Ci::all()
        .iter()
        .map(|c| c.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// One value a screen offers, and whether it may be chosen here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CiOption {
    pub ci: Ci,
    pub requires_kit: Option<&'static str>,
    pub available: bool,
}

/// The organization's CI as it reads: the choice kept, the one in force, and
/// every option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CiView {
    /// What was chosen; `studio` when nothing was.
    pub ci: Ci,
    /// What is in force: the choice, or `studio` when a kit it needs no
    /// longer applies (the choice is kept, builds go on).
    pub effective: Ci,
    pub options: Vec<CiOption>,
}

/// The view of `stored` where `kits` apply.
pub fn view(stored: Ci, kits: &[String]) -> CiView {
    CiView {
        ci: stored,
        effective: if stored.available(kits) {
            stored
        } else {
            Ci::STUDIO
        },
        options: Ci::all()
            .into_iter()
            .map(|ci| CiOption {
                ci,
                requires_kit: ci.requires_kit(),
                available: ci.available(kits),
            })
            .collect(),
    }
}

/// May `ci` be chosen where `kits` apply? The refusal says which kit is
/// missing.
pub fn check(ci: Ci, kits: &[String]) -> Result<(), String> {
    if ci.available(kits) {
        return Ok(());
    }
    Err(match ci.requires_kit() {
        Some(kit) => format!(
            "`{}` needs the `{kit}` kit, which is not installed for this organization",
            ci.as_str()
        ),
        None => format!(
            "`{}` needs a kit this installation does not have",
            ci.as_str()
        ),
    })
}

/// The stored row. The value is kept as written, so a value a newer Studio
/// wrote, or one whose kit this build does not link, reads as `studio` here
/// instead of failing the read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiRow {
    #[serde(default)]
    pub ci: String,
}

impl CiRow {
    pub fn ci(&self) -> Ci {
        Ci::parse(&self.ci).unwrap_or_default()
    }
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
) -> anyhow::Result<Option<(CiRow, i64)>> {
    let ctx = service_context(org)?;
    match am
        .get_metadata(&ctx, org, GtsTypeId::new(CI_METADATA_TYPE))
        .await
    {
        Ok(entry) => {
            let row: CiRow = serde_json::from_value(entry.value)
                .map_err(|e| anyhow!("the stored CI choice is unreadable: {e}"))?;
            Ok(Some((row, entry.version)))
        }
        Err(CanonicalError::NotFound { .. }) => Ok(None),
        Err(e) => Err(anyhow!("cannot read the organization's CI: {e}")),
    }
}

/// The CI `org` chose; `studio` when it never chose.
pub async fn read(am: &Arc<dyn AccountManagementClient>, org: Uuid) -> anyhow::Result<Ci> {
    Ok(row(am, org)
        .await?
        .map(|(row, _)| row.ci())
        .unwrap_or_default())
}

/// Keep `ci` as `org`'s choice. Written as the service; the caller's right
/// to it and the kits it needs are checked before.
pub async fn write(am: &Arc<dyn AccountManagementClient>, org: Uuid, ci: Ci) -> anyhow::Result<()> {
    let version = row(am, org).await?.map(|(_, v)| v);
    // The default, and never chosen: done already.
    if ci == Ci::STUDIO && version.is_none() {
        return Ok(());
    }
    let value = serde_json::to_value(CiRow {
        ci: ci.as_str().to_owned(),
    })?;
    let mut request = UpsertMetadataRequest::new(GtsTypeId::new(CI_METADATA_TYPE), value);
    if let Some(version) = version {
        request = request.with_expected_version(version);
    }
    am.upsert_metadata(&service_context(org)?, org, request)
        .await
        .map(|_| ())
        .map_err(|e| anyhow!("cannot keep the organization's CI: {e}"))
}

/// [`studio_kit_ports::org::OrganizationCi`] over account-management and
/// studio-kits: the build place a project's build configuration starts from,
/// for the gear that keeps it (ADR-0090 §4).
pub struct CiReader {
    pub am: Arc<dyn AccountManagementClient>,
    pub hub: Arc<toolkit::client_hub::ClientHub>,
}

#[async_trait::async_trait]
impl studio_kit_ports::org::OrganizationCi for CiReader {
    async fn build_on_default(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Option<String>> {
        let Some(org) = super::sdk::organization_of(self.am.as_ref(), ctx, tenant).await else {
            return Ok(None);
        };
        let stored = read(&self.am, org).await?;
        // Without studio-kits no kit applies: Studio's own CI is in force.
        let kits = match self.hub.get::<dyn crate::kit_registry::port::KitPresence>() {
            Ok(presence) => presence.effective(ctx, org).await.unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        Ok(Some(view(stored, &kits).effective.build_on().to_owned()))
    }
}

#[cfg(test)]
#[path = "ci_tests.rs"]
mod tests;
