//! The vendor's workspace in the company (ADR-0086 Amendment 3): where the
//! company's "Work on vendor code" project of an accepted share goes.
//!
//! A company keeps each vendor's projects in a workspace of their own,
//! `<vendor> — projects` by default. That workspace is found by a mark, not by
//! its name: a document of this gear on the workspace,
//! [`ORIGIN_METADATA_TYPE`], says which organization's shares it holds
//! (`shared_from_organization_id`), so a workspace the company renamed is
//! still the vendor's. Only when no workspace carries the mark is one found
//! by the default name, compared without case, among the workspaces no other
//! vendor marked; accepting into it marks it.
//!
//! A workspace this gear makes takes an id derived from the company, the
//! vendor and the name ([`workspace_id`]), so two accepts that make it at
//! once make one: account-management keeps one tenant per id, and the later
//! accept finds the earlier one's.
//!
//! The workspaces are read and made through account-management as the
//! caller, an owner of the company (the platform's tenants, as the portal
//! makes a workspace); the mark is kept through the kits' records port, as
//! this gear.

use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, CreateTenantRequest, TenantStatus};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use toolkit_canonical_errors::CanonicalError;
use toolkit_odata::{CursorV1, ODataQuery};
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// Studio's workspace, as account-management types the tenant.
pub const WORKSPACE_TENANT_TYPE: &str =
    "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.workspace.v1~";

/// The account-management metadata type of the mark: on a company's
/// workspace, the vendor organization whose shares it holds. Written only by
/// this gear (`studio_kit_ports::access::GearHeldMetadata`).
pub const ORIGIN_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.vendor_code.workspace_origin.v1~";

/// The mark's document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceOrigin {
    pub shared_from_organization_id: Uuid,
}

/// The vendor's workspace's default name, as the API says it; the portal
/// proposes the same in the person's language.
pub fn default_name(vendor: &str) -> String {
    format!("{} — projects", vendor.trim())
}

/// Whether two workspace names are the same name: trimmed, without case.
pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// How many ids a workspace of one name is tried under: the next follows
/// one the company deleted, or one another vendor's mark took.
pub const WORKSPACE_IDS: u32 = 8;

/// The id of the `n`th workspace this gear makes for `vendor`'s projects in
/// `company` under `name` (the [`same_name`] of it): derived, so asking for
/// it again is the same workspace.
pub fn workspace_id(company: Uuid, vendor: Uuid, name: &str, n: u32) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!(
            "studio:vendor-code:workspace:{company}:{vendor}:{n}:{}",
            name.trim().to_lowercase()
        )
        .as_bytes(),
    )
}

/// How the workspace the project goes to was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    /// It carries the vendor's mark.
    Marker,
    /// Its name is the one asked for (the default one, or the caller's) and
    /// no other vendor marked it.
    Name,
    /// The caller chose it.
    Choice,
}

impl FoundBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Marker => "marker",
            Self::Name => "name",
            Self::Choice => "choice",
        }
    }
}

/// One of the company's workspaces, with the vendor that marked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyWorkspace {
    pub id: Uuid,
    pub name: String,
    pub marked_for: Option<Uuid>,
}

/// The vendor's workspace among `workspaces`: the one that carries
/// `vendor`'s mark, else the first unmarked one named `name`.
pub fn vendors_workspace(
    workspaces: &[CompanyWorkspace],
    vendor: Uuid,
    name: &str,
) -> Option<(usize, FoundBy)> {
    if let Some(i) = workspaces.iter().position(|w| w.marked_for == Some(vendor)) {
        return Some((i, FoundBy::Marker));
    }
    workspaces
        .iter()
        .position(|w| w.marked_for.is_none() && same_name(&w.name, name))
        .map(|i| (i, FoundBy::Name))
}

/// Where the company's project of an accepted share goes, as the caller
/// asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum WorkspaceChoice {
    /// The vendor's workspace, made under the default name when the company
    /// has none.
    #[default]
    Vendors,
    /// This workspace of the company.
    Existing(Uuid),
    /// The workspace of this name, made when the company has none by it.
    Named(String),
}

/// The workspace the company's project goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub id: Uuid,
    pub name: String,
    /// `None` when this accept made it.
    pub found_by: Option<FoundBy>,
    /// Made by this accept.
    pub created: bool,
}

/// Where an invitation's project would go: the vendor's workspace when the
/// company has one, the default name of a new one, and the company's
/// workspaces to choose another from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePlan {
    pub vendors: Option<Placed>,
    pub default_name: String,
    pub workspaces: Vec<CompanyWorkspace>,
}

/// What making a workspace under its id came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made {
    /// Made now.
    Created,
    /// The id is a workspace of the company already, named so now: an
    /// earlier accept made it.
    Exists(String),
    /// The id was a workspace the company deleted.
    Deleted,
    /// Another accept is making it now.
    Making,
}

/// A company's workspaces as this gear reaches them. Filled over
/// account-management (`AmWorkspaces`), or a test's double.
#[async_trait]
pub trait CompanyWorkspaces: Send + Sync {
    /// The organization's workspaces, by id and name, as `ctx` reads them.
    async fn list(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<(Uuid, String)>>;

    /// Workspace `id` of `org` named `name`, made as `ctx`, or what holds
    /// the id when it is taken. `Err` with account-management's refusal.
    async fn create(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        id: Uuid,
        name: &str,
    ) -> Result<Made, CanonicalError>;
}

/// [`CompanyWorkspaces`] over the platform's account-management.
pub struct AmWorkspaces(pub Arc<dyn AccountManagementClient>);

/// A tree with more pages of workspaces than this is not read: the listing
/// fails rather than answer part of it as all.
const MAX_PAGES: usize = 50;

#[async_trait]
impl CompanyWorkspaces for AmWorkspaces {
    async fn list(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<(Uuid, String)>> {
        let mut out = Vec::new();
        let mut query = ODataQuery::default();
        for _ in 0..MAX_PAGES {
            let page = self
                .0
                .list_children(ctx, org, &query)
                .await
                .map_err(|e| anyhow::anyhow!("the organization's workspaces: {e}"))?;
            out.extend(
                page.items
                    .into_iter()
                    .filter(|t| t.tenant_type.as_deref() == Some(WORKSPACE_TENANT_TYPE))
                    .map(|t| (t.id.0, t.name)),
            );
            let Some(next) = page.page_info.next_cursor else {
                return Ok(out);
            };
            let cursor = CursorV1::decode(&next)
                .map_err(|e| anyhow::anyhow!("an undecodable cursor of workspaces: {e}"))?;
            query = ODataQuery::default().with_cursor(cursor);
        }
        Err(anyhow::anyhow!(
            "the organization's workspaces run past {MAX_PAGES} pages; not read further"
        ))
    }

    async fn create(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        id: Uuid,
        name: &str,
    ) -> Result<Made, CanonicalError> {
        let request =
            CreateTenantRequest::new(id, org, name, gts::GtsTypeId::new(WORKSPACE_TENANT_TYPE));
        match self.0.create_tenant(ctx, request).await {
            Ok(_) => Ok(Made::Created),
            // The id is taken: what holds it. A tenant account-management
            // is still provisioning reads as not found.
            Err(CanonicalError::AlreadyExists { .. }) => match self.0.get_tenant(ctx, id).await {
                Ok(t) if t.status == TenantStatus::Deleted => Ok(Made::Deleted),
                Ok(t) => Ok(Made::Exists(t.name)),
                Err(CanonicalError::NotFound { .. }) => Ok(Made::Making),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(n: u128, name: &str, marked_for: Option<u128>) -> CompanyWorkspace {
        CompanyWorkspace {
            id: Uuid::from_u128(n),
            name: name.to_owned(),
            marked_for: marked_for.map(Uuid::from_u128),
        }
    }

    #[test]
    fn the_default_name_is_the_vendors_name_and_projects() {
        assert_eq!(default_name(" Acme "), "Acme — projects");
        assert!(same_name("ACME — Projects ", "acme — projects"));
        assert!(!same_name("Acme projects", "Acme — projects"));
    }

    #[test]
    fn a_workspace_s_id_is_derived_from_the_company_the_vendor_and_the_name() {
        let (company, vendor) = (Uuid::from_u128(1), Uuid::from_u128(7));
        let id = workspace_id(company, vendor, "Acme — projects", 0);
        assert_eq!(id, workspace_id(company, vendor, " ACME — Projects ", 0));
        assert_ne!(id, workspace_id(company, vendor, "Acme — projects", 1));
        assert_ne!(
            id,
            workspace_id(company, Uuid::from_u128(8), "Acme — projects", 0)
        );
        assert_ne!(
            id,
            workspace_id(Uuid::from_u128(2), vendor, "Acme — projects", 0)
        );
        assert_ne!(id, workspace_id(company, vendor, "Acme work", 0));
    }

    #[test]
    fn the_mark_decides_before_the_name() {
        let vendor = 7;
        let list = [
            ws(1, "Acme — projects", None),
            ws(2, "Renamed by the company", Some(vendor)),
        ];
        assert_eq!(
            vendors_workspace(&list, Uuid::from_u128(vendor), "Acme — projects"),
            Some((1, FoundBy::Marker))
        );
    }

    #[test]
    fn without_a_mark_the_default_name_finds_it_in_any_case() {
        let list = [ws(1, "Default", None), ws(2, "acme — PROJECTS", None)];
        assert_eq!(
            vendors_workspace(&list, Uuid::from_u128(7), "Acme — projects"),
            Some((1, FoundBy::Name))
        );
    }

    #[test]
    fn another_vendors_workspace_is_not_found_by_its_name() {
        let list = [ws(1, "Acme — projects", Some(8))];
        assert_eq!(
            vendors_workspace(&list, Uuid::from_u128(7), "Acme — projects"),
            None
        );
        assert_eq!(vendors_workspace(&[], Uuid::from_u128(7), "x"), None);
    }
}
