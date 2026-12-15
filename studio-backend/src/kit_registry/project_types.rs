//! An organization's project types (ADR-0073 Amendment 2, studio-web#1119).
//!
//! A project type is a kit whose model derives a type of its own from the
//! core Project type. An organization's types are the built-in ones plus the
//! kits installed in that organization (its own, from its shelf) whose
//! overlay declares such a subtype: the administrator installing one is the
//! trust decision.
//!
//! Such a kit runs no code of its own at creation. Its `project_creation`
//! names only steps of Studio's fixed vocabulary
//! ([`super::manifest::PROJECT_CREATION_STEPS`]), checked when its manifest is
//! read, and its `next_steps` routes must be screens Studio has: the shell's
//! own sections, a built-in kit's screens, or the kit's own. Both are checked
//! again when it is installed ([`check_project_type`]), and an install that
//! fails them is refused with the reason.
//!
//! A project created with it gets the kit at the version its organization
//! installed, not whatever the shelf moved on to since.
//!
//! A kit may declare several project types (ADR-0073 Amendment 3): each is
//! offered on its own. One the kit marks `granted` (Vendor code's Vendor
//! product) is offered only to an organization a platform administrator
//! granted it ([`KitInstaller::grant_project_type`]): that grant is what makes
//! the organization a vendor.

use std::collections::BTreeSet;

use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::installed::{
    InstalledDocument, KitInstaller, PLATFORM_TENANT, Refusal, service_context,
};
use super::manifest::{
    KitManifest, PROJECT_CREATION_STEPS, ProjectSubtype, project_type_kit, project_type_kits,
};
use super::service::{SHELF_BUILTIN, SHELF_ORGANIZATION, SHELF_PLATFORM, is_shelf_kit};

/// The shell's own screens a next step may open: the sections no kit brings
/// (`studio-frontend/src-app/mfe_packages/*/mfe.json`; a test holds the two
/// together).
pub const SHELL_ROUTES: [&str; 13] = [
    "/projects/overview",
    "/projects/sources",
    "/projects/sources/connect",
    "/projects/settings",
    "/projects/team",
    "/projects/artifacts",
    "/projects/activity",
    "/connections",
    "/kits",
    "/people",
    "/organization/settings",
    "/organization/workspaces",
    "/search",
];

/// One project type an organization offers: the kit's manifest, which of
/// its types, and the version it comes at (Studio's own for a built-in kit,
/// the version the organization installed for one of its own).
#[derive(Clone, Debug)]
pub struct OrgProjectType {
    pub manifest: KitManifest,
    pub subtype: ProjectSubtype,
    pub version: Option<String>,
    /// `builtin`, `organization` or `platform`.
    pub shelf: &'static str,
}

/// Every screen route a project type's next step may open: the shell's
/// sections, each built-in kit's screens, and `kit`'s own screens.
pub fn known_routes(kit: &KitManifest) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = SHELL_ROUTES.iter().map(|r| (*r).to_owned()).collect();
    out.extend(super::contents::builtin_screen_routes());
    out.extend(kit.screens.iter().filter_map(|s| s.route.clone()));
    out
}

/// Every project type of `manifest` as offered at `version` from `shelf`.
pub fn types_of(
    manifest: &KitManifest,
    version: Option<String>,
    shelf: &'static str,
) -> Vec<OrgProjectType> {
    manifest
        .project_subtypes()
        .into_iter()
        .map(|subtype| OrgProjectType {
            manifest: manifest.clone(),
            subtype,
            version: version.clone(),
            shelf,
        })
        .collect()
}

/// Is `kit`, as a project type, one Studio can create projects of? Each of
/// its types' creation steps are Studio's fixed ones and each next step
/// opens a screen Studio has. A kit that is no project type passes.
pub fn check_project_type(kit: &KitManifest) -> Result<(), String> {
    for subtype in kit.project_subtypes() {
        check_subtype(kit, &subtype)?;
    }
    Ok(())
}

fn check_subtype(kit: &KitManifest, subtype: &ProjectSubtype) -> Result<(), String> {
    let Some(creation) = &subtype.creation else {
        return Ok(());
    };
    if let Some(step) = creation
        .steps
        .iter()
        .find(|s| !PROJECT_CREATION_STEPS.contains(&s.as_str()))
    {
        return Err(format!(
            "`{}` is a project type whose creation step `{step}` is not one of Studio's ({})",
            kit.slug,
            PROJECT_CREATION_STEPS.join(", ")
        ));
    }
    let known = known_routes(kit);
    if let Some(n) = creation
        .next_steps
        .iter()
        .find(|n| !known.contains(&n.route))
    {
        return Err(format!(
            "`{}` is a project type whose next step `{}` opens `{}`, which is no screen of \
             Studio's or of the kit's own; a next step opens one of {}",
            kit.slug,
            n.id,
            n.route,
            known.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(())
}

impl KitInstaller {
    /// The project types `org` offers: the built-in ones, in the library's
    /// order, then the shelf kits that are one, by slug, each at its
    /// installed version: the platform's shelf kits installed as base kits
    /// (#1156), then those the organization installed (its own, or one from
    /// the platform's shelf). A kit of another edition (#1157) is not offered.
    pub(super) async fn project_types(&self, org: Uuid) -> Result<Vec<OrgProjectType>, Refusal> {
        let builtin =
            project_type_kits().flat_map(|manifest| types_of(&manifest, None, SHELF_BUILTIN));
        if org == PLATFORM_TENANT || org.is_nil() {
            // No organization: no type the platform grants one.
            return Ok(builtin.filter(|t| !t.subtype.granted).collect());
        }
        let root = self
            .store()
            .read(&service_context(PLATFORM_TENANT)?, PLATFORM_TENANT)
            .await?;
        let doc = self.store().read(&service_context(org)?, org).await?;
        let mut out: Vec<OrgProjectType> = builtin.filter(|t| granted_to(t, &doc)).collect();
        let mut base: Vec<_> = root
            .kits
            .iter()
            .filter(|r| r.shelf == SHELF_PLATFORM && !doc.removed_base.contains(&r.kit_slug))
            .collect();
        base.sort_by(|a, b| a.kit_slug.cmp(&b.kit_slug));
        let mut own: Vec<_> = doc
            .kits
            .iter()
            .filter(|r| is_shelf_kit(&r.shelf) && !base.iter().any(|b| b.kit_slug == r.kit_slug))
            .collect();
        own.sort_by(|a, b| a.kit_slug.cmp(&b.kit_slug));
        for record in base.into_iter().chain(own) {
            let Some(manifest) = self
                .pinned_manifest(org, &record.kit_slug, &record.version)
                .await?
            else {
                continue;
            };
            // One that no longer passes is not offered (it was checked when
            // installed; the rules can tighten since).
            if check_project_type(&manifest).is_ok()
                && crate::composition::edition_admits(&manifest.editions)
                && super::manifest::studio_admits(manifest.studio.as_deref())
            {
                let shelf = if record.shelf == SHELF_PLATFORM {
                    SHELF_PLATFORM
                } else {
                    SHELF_ORGANIZATION
                };
                out.extend(
                    types_of(&manifest, Some(record.version.clone()), shelf)
                        .into_iter()
                        .filter(|t| granted_to(t, &doc)),
                );
            }
        }
        Ok(out)
    }

    /// `org`'s project type of the kit `slug` whose GTS id is `type_id`, or
    /// with none the kit's first it offers, if it offers one.
    pub(super) async fn project_type(
        &self,
        org: Uuid,
        slug: &str,
        type_id: Option<&str>,
    ) -> Result<Option<OrgProjectType>, Refusal> {
        let wanted = |t: &OrgProjectType| type_id.is_none_or(|id| t.subtype.gts == id);
        // A built-in type whose kit this deployment does not run is offered
        // nowhere here.
        if let Some(manifest) = project_type_kit(slug).filter(|_| crate::composition::kit_on(slug))
        {
            let doc = self.granted_document(org).await?;
            // A built-in type the organization installed itself comes at
            // that version; otherwise at Studio's.
            let version = self.organization_version(org, slug).await?;
            return Ok(types_of(&manifest, version, SHELF_BUILTIN)
                .into_iter()
                .filter(|t| doc.as_ref().is_some_and(|d| granted_to(t, d)) || !t.subtype.granted)
                .find(wanted));
        }
        Ok(self
            .project_types(org)
            .await?
            .into_iter()
            .filter(|t| t.manifest.slug == slug)
            .find(wanted))
    }

    /// `org`'s installed-kits document, which holds the types granted it;
    /// none for no organization.
    async fn granted_document(&self, org: Uuid) -> Result<Option<InstalledDocument>, Refusal> {
        if org == PLATFORM_TENANT || org.is_nil() {
            return Ok(None);
        }
        Ok(Some(self.store().read(&service_context(org)?, org).await?))
    }

    /// Grant (or, with `grant` false, take back) the organization `tenant`
    /// the project type `type_name` of the kit `slug`, one the kit marks
    /// `granted`: the platform administrator's alone (ADR-0073 Amendment 3).
    /// Answers the types granted the organization afterwards.
    pub async fn grant_project_type(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        slug: &str,
        type_name: &str,
        grant: bool,
    ) -> Result<Vec<String>, Refusal> {
        self.require_platform_admin(ctx).await?;
        let org = self.require_org_admin_pub(ctx, tenant).await?;
        let manifest = match project_type_kit(slug) {
            Some(manifest) => Some(manifest),
            None => {
                let doc = self.store().read(&service_context(org)?, org).await?;
                match doc.kits.iter().find(|r| r.kit_slug == slug) {
                    Some(record) => self.pinned_manifest(org, slug, &record.version).await?,
                    None => None,
                }
            }
        };
        let Some(subtype) = manifest
            .iter()
            .flat_map(KitManifest::project_subtypes)
            .find(|t| t.key == type_name && t.granted)
        else {
            return Err(Refusal::Invalid(format!(
                "`{slug}` has no project type `{type_name}` a platform administrator grants"
            )));
        };
        let gts = subtype.gts;
        self.store()
            .update(org, &mut |doc| {
                doc.granted_types.retain(|g| *g != gts);
                if grant {
                    doc.granted_types.push(gts.clone());
                }
                Ok(None)
            })
            .await?;
        self.audit_pub(
            ctx,
            org,
            if grant {
                "kit.project_type_granted"
            } else {
                "kit.project_type_revoked"
            },
            &format!("{slug}/{type_name}"),
        )
        .await;
        Ok(self
            .store()
            .read(&service_context(org)?, org)
            .await?
            .granted_types)
    }

    /// The version `org` itself installed `slug` at, if it did.
    async fn organization_version(&self, org: Uuid, slug: &str) -> Result<Option<String>, Refusal> {
        if org == PLATFORM_TENANT || org.is_nil() {
            return Ok(None);
        }
        let doc = self.store().read(&service_context(org)?, org).await?;
        Ok(doc
            .kits
            .into_iter()
            .find(|r| r.kit_slug == slug)
            .map(|r| r.version))
    }
}

/// Is the project type `t` offered to the organization whose installed-kits
/// document is `doc`: always, unless its kit marks it `granted`; then only
/// once a platform administrator granted it the organization.
pub(super) fn granted_to(t: &OrgProjectType, doc: &InstalledDocument) -> bool {
    !t.subtype.granted || doc.granted_types.contains(&t.subtype.gts)
}

#[cfg(test)]
#[path = "project_types_tests.rs"]
mod tests;
