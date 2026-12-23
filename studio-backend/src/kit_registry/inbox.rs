//! Inbox sources from kits (ADR-0068 §6, phase 4).
//!
//! A kit declares, in its manifest's `inbox`, what waits on whom. Two kinds:
//!
//! - `query` (the default): a query over its objects. `query` is the body
//!   `POST /studio-domain-model/v1/query` takes, with the string `"$me"`
//!   standing for the person whose Inbox is read; `title` names an item
//!   (`{field}` is a field of the row); `workspace_field` names the field that
//!   holds the workspace an item is in.
//! - `endpoint`: a gear's route (`path`, which the kit's `permissions.reads`
//!   names) that answers `{items: [{id, title?, …}]}` for whoever calls it,
//!   from records that are not domain objects -- a deploy, a sign-in.
//! - `studio`: one of the sources studio-user's Inbox reads itself, which a
//!   built-in kit's gear registers by its id (the Inbox port's
//!   `InboxSource`; ADR-0070 §7). Listed only while the kit
//!   applies to the whole organization, so an organization without it has no
//!   such items. A project's own installation does not turn it on: the Inbox
//!   reads by workspace, not by project.
//!
//! This gear only says which sources apply to an organization -- those of the
//! kits installed for the whole of it (base and its own), at the version
//! installed. A built-in kit that may also be installed for one project
//! brings its `endpoint` sources to every organization: its route answers only
//! for the projects that have the kit, which this gear cannot list. So does a
//! built-in kit's `endpoint` source its `every_organization` names (ADR-0086
//! Amendment 4): what another organization sent this one, an invitation,
//! reaches it whether it installed the kit or not. A `query`
//! source of a project's own kit is not listed (it would need the project's
//! PDP scope). studio-user's Inbox runs them as the person
//! (`GET /studio-user/v1/me/inbox`), so the PDP and the route decide what each
//! person sees.

use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::installed::{KitInstaller, LEVEL_PROJECT, PLATFORM_TENANT, Refusal};
use super::manifest::{
    INBOX_KIND_ENDPOINT, INBOX_KIND_STUDIO, ManifestInboxSource, builtin_manifest,
};
use super::service::{SHELF_BUILTIN, is_shelf_kit};

/// One source, with the kit it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KitInboxSource {
    pub kit_slug: String,
    pub kit_name: String,
    pub kit_version: String,
    pub source: ManifestInboxSource,
}

impl KitInstaller {
    /// The Inbox sources of the kits that apply to the organization `org`.
    /// The caller has been shown to reach it. The kits' models are brought
    /// up to date first, so the fields the sources query exist.
    pub async fn inbox_sources(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<Vec<KitInboxSource>, Refusal> {
        let installed = self.installed(ctx, org).await?;
        let org = installed.organization_id;
        self.models_in_step(org).await?;
        let mut out = Vec::new();
        for kit in &installed.effective {
            // A kit this deployment does not run has no source to answer:
            // asked anyway, every overview said "Could not be read: … 404"
            // for it (a minimal Studio, 2026-12-01).
            if !crate::composition::kit_available(&kit.kit_slug) {
                continue;
            }
            let Ok(descriptor) = self.kit_for(org, &kit.kit_slug).await else {
                continue;
            };
            let manifest = match descriptor.shelf.as_str() {
                SHELF_BUILTIN => builtin_manifest(&kit.kit_slug),
                shelf if is_shelf_kit(shelf) => {
                    self.pinned_manifest(org, &kit.kit_slug, &kit.version)
                        .await?
                }
                _ => None,
            };
            for source in manifest.into_iter().flat_map(|m| m.inbox) {
                if source.kind() == INBOX_KIND_STUDIO {
                    // Only a built-in kit turns one of Studio's own on.
                    if descriptor.shelf != SHELF_BUILTIN {
                        continue;
                    }
                } else if source.kind() != INBOX_KIND_ENDPOINT
                    && (source.query.is_none() || org == PLATFORM_TENANT)
                {
                    // The platform's own tenant is no organization: its model
                    // never carries a kit's overlay (`reconcile` leaves it), so
                    // a query over a kit's fields there could only be refused,
                    // and the Inbox of everybody whose home it is said "not
                    // everything could be read" over it (`phase_owner` is not a
                    // field of `project`). It has no projects to find either.
                    continue;
                }
                out.push(KitInboxSource {
                    kit_slug: kit.kit_slug.clone(),
                    kit_name: descriptor.name.clone(),
                    kit_version: kit.version.clone(),
                    source,
                });
            }
        }
        // A built-in kit the organization does not have: the `endpoint`
        // sources of one a project may have on its own, which answer only
        // where the kit applies, and those its `every_organization` names,
        // which reach every organization (ADR-0086 Amendment 4).
        for kit in self.library().iter().filter(|k| {
            k.shelf == SHELF_BUILTIN
                && crate::composition::kit_available(&k.slug)
                && !installed.effective.iter().any(|e| e.kit_slug == k.slug)
        }) {
            let Some(manifest) = builtin_manifest(&kit.slug) else {
                continue;
            };
            let per_project = kit.levels.iter().any(|l| l == LEVEL_PROJECT);
            let every = manifest.every_organization.inbox;
            for source in manifest
                .inbox
                .into_iter()
                .filter(|s| s.kind() == INBOX_KIND_ENDPOINT)
                .filter(|s| per_project || every.contains(&s.id))
            {
                out.push(KitInboxSource {
                    kit_slug: kit.slug.clone(),
                    kit_name: kit.name.clone(),
                    kit_version: kit.default_version.clone(),
                    source,
                });
            }
        }
        Ok(out)
    }
}
