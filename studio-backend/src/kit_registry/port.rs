//! What another gear asks studio-kits for, through the ClientHub.
//!
//! - [`ProjectKitRequests`]: the kits a project asked for, and a request for
//!   one more -- what a project's creation run (studio-organizations,
//!   `organizations.project_create`) records for the kits picked when it was
//!   created. The same desired-state write `POST
//!   /studio-kits/v1/projects/{project_id}/installations` makes; materializing
//!   stays `cfs`'s job.
//! - [`KitPresence`]: whether a kit applies to an organization or a project --
//!   what a gear asks before it does what only a kit brings (ADR-0070 §7,
//!   decision 5: `KIT_NOT_INSTALLED`). Each gear names the kit it asks for
//!   itself: the registry names no kit.
//! - [`ProjectPhases`]: every project's phase in an organization (the kit
//!   keeping it registers it) -- what studio-organizations' rollups carry on
//!   a project's row, so the projects list shows it without a request per
//!   row.

use std::sync::Arc;

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

pub use super::claims::{Claims, builtin_gear_claims};
pub use super::gate::{KitRefusal, tool_refusal, with_claimed_routes};
use super::installed::{KitInstaller, Refusal};
pub(crate) use super::manifest::{PROJECT_CREATION_STEPS, project_type_kit, project_type_kits};
pub use super::owners::{KitOwners, MarkOn, Rehome};
pub(crate) use super::project_types::{OrgProjectType, types_of};
use super::service::KitRegistryService;

/// A way of assembling a product that a kit provides (ADR-0074): its
/// manifest's `assembly_strategy`. The assembly port's
/// (`studio_kit_ports::assembly`), which the assembling kit reads.
pub use studio_kit_ports::assembly::ProvidedStrategy;

// What a kit's gear reads of the kits and the gears (the kit-registry
// port): a kit's passport, the built-in kits' claims on a gear, and the MCP
// tools by gear, studio-mcp's (ADR-0079 Amendment 4).
inventory::submit! {
    studio_kit_ports::kit_registry::KitRegistryCore {
        read_passport: super::kit_gdl::read,
        gear_claims: builtin_gear_claims,
        tools_by_gear: crate::mcp::tools_by_gear,
    }
}

/// A manifest's `assembly_strategy`, as the kit provides it.
fn provided_of(m: super::manifest::KitManifest) -> Option<ProvidedStrategy> {
    let s = m.assembly_strategy?;
    Some(ProvidedStrategy {
        kit: m.slug,
        id: s.id,
        name: s.name,
        description: s.description,
        service: s.service.map(|v| v.contract),
    })
}

/// The core's answer to the assembly port: the built-in kits' manifests,
/// and studio-kits' [`KitPresence`] where it runs.
struct CoreStrategies;

#[async_trait]
impl studio_kit_ports::assembly::AssemblyStrategies for CoreStrategies {
    fn builtin(&self, slugs: &[String]) -> Vec<ProvidedStrategy> {
        assembly_strategies(slugs)
    }

    async fn applying(
        &self,
        hub: &toolkit::client_hub::ClientHub,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> Option<anyhow::Result<Vec<ProvidedStrategy>>> {
        let presence = hub.get::<dyn KitPresence>().ok()?;
        Some(presence.strategies(ctx, tenant).await)
    }

    fn not_installed(&self, kit: &str) -> studio_kit_ports::claims::KitRefused {
        let refusal = KitRefusal::NotInstalled {
            kit: kit.to_owned(),
        };
        studio_kit_ports::claims::KitRefused {
            code: studio_kit_ports::claims::KIT_NOT_INSTALLED,
            detail: refusal.detail(),
            problem: refusal.problem(),
        }
    }
}

inventory::submit! {
    studio_kit_ports::assembly::AssemblyStrategiesCore(&CoreStrategies)
}

/// The strategy `id` a built-in kit provides, if one does: the kit, and the
/// contract of the service that runs it (its manifest's
/// `assembly_strategy.service.contract`).
pub fn builtin_strategy(id: &str) -> Option<ProvidedStrategy> {
    super::manifest::builtin_manifests_ref()
        .iter()
        .find(|m| m.assembly_strategy.as_ref().is_some_and(|s| s.id == id))
        .and_then(|m| provided_of(m.clone()))
}

/// The assembly strategies the built-in kits `slugs` provide, in the order
/// given; a slug that is not a built-in kit, or a kit that declares none,
/// provides none. [`KitPresence::strategies`] adds an organization's own.
pub fn assembly_strategies(slugs: &[String]) -> Vec<ProvidedStrategy> {
    slugs
        .iter()
        .filter_map(|slug| provided_of(super::manifest::builtin_manifest(slug)?))
        .collect()
}

#[async_trait]
pub trait ProjectKitRequests: Send + Sync + 'static {
    /// The slugs of the kits the project asked for.
    async fn requested(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Vec<String>>;

    /// Ask for `kit_slug` at `version` (its catalogue default when `None`),
    /// copied into all of the project's repositories. A kit the catalogue does
    /// not offer is refused.
    async fn request(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        kit_slug: &str,
        version: Option<&str>,
    ) -> anyhow::Result<()>;

    /// Activate the chosen type on the project a creation run just made: a
    /// built-in project type, or one `organization` installed, at the
    /// version the organization has (ADR-0073 Amendment 2).
    /// `type_id`: which of the kit's project types, by GTS id (a kit may
    /// declare several, ADR-0073 Amendment 3); its first when absent.
    async fn install_project_type(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        organization: Uuid,
        slug: &str,
        type_id: Option<&str>,
    ) -> anyhow::Result<()>;

    /// The project types `organization` offers: the built-in ones, then the
    /// kits it installed whose model derives a subtype of Project, each at
    /// the version it comes at. Read as this gear: the caller has been shown
    /// to reach the organization.
    async fn project_types(&self, _organization: Uuid) -> anyhow::Result<Vec<OrgProjectType>> {
        Ok(project_type_kits()
            .flat_map(|manifest| {
                super::project_types::types_of(&manifest, None, super::service::SHELF_BUILTIN)
            })
            .collect())
    }
}

/// studio-kits' [`ProjectKitRequests`].
pub struct KitRequests {
    service: Arc<KitRegistryService>,
    installer: Arc<KitInstaller>,
}

impl KitRequests {
    pub(super) fn new(service: Arc<KitRegistryService>, installer: Arc<KitInstaller>) -> Self {
        Self { service, installer }
    }
}

#[async_trait]
impl ProjectKitRequests for KitRequests {
    async fn install_project_type(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        organization: Uuid,
        slug: &str,
        type_id: Option<&str>,
    ) -> anyhow::Result<()> {
        self.installer
            .install_for_created_project(ctx, project, organization, slug, type_id)
            .await
            .map(|_| ())
            .map_err(|failure| match failure {
                // The run's step line, read in the New project dialog.
                Refusal::Internal(error) => error,
                Refusal::Invalid(why) => anyhow::anyhow!(why),
                Refusal::RequiresKits { kit, missing } => anyhow::anyhow!(
                    "`{kit}` requires {}, which the organization does not have",
                    missing.join(", ")
                ),
                Refusal::Forbidden(reason) => {
                    anyhow::anyhow!("refused ({reason}): the run may only type its own new project")
                }
                other => anyhow::anyhow!("{other}"),
            })
    }

    async fn project_types(&self, organization: Uuid) -> anyhow::Result<Vec<OrgProjectType>> {
        self.installer
            .project_types(organization)
            .await
            .map_err(|failure| anyhow::anyhow!("{failure}"))
    }

    async fn requested(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Vec<String>> {
        Ok(self
            .service
            .list_installations(ctx, project_id)
            .await?
            .into_iter()
            .map(|i| i.kit_slug)
            .collect())
    }

    async fn request(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        kit_slug: &str,
        version: Option<&str>,
    ) -> anyhow::Result<()> {
        let default = self
            .service
            .installable()
            .into_iter()
            .find(|k| k.slug == kit_slug)
            .map(|k| k.default_version)
            .ok_or_else(|| anyhow::anyhow!("the catalogue offers no kit `{kit_slug}`"))?;
        self.service
            .request_installation(
                ctx,
                project_id,
                kit_slug,
                version.unwrap_or(&default),
                "copy",
                "all-repositories",
            )
            .await
            .map(|_| ())
    }
}

/// Whether a kit applies where a gear is asked to act.
#[async_trait]
pub trait KitPresence: Send + Sync + 'static {
    /// Does `kit_slug` apply where `tenant` is? For a project: its effective
    /// kits, base ∪ organization ∪ the project's own. For an organization (or
    /// any other tenant of one): base ∪ the organization's own. The caller has
    /// already been shown to reach `tenant`; the installations are read as
    /// this gear's service.
    async fn applies(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        kit_slug: &str,
    ) -> anyhow::Result<bool>;

    /// The slugs of every kit that applies where `tenant` is, as
    /// [`Self::applies`] reads them: what a reader of several kits' signals
    /// asks once (studio-organizations' project status and Overview).
    async fn effective(&self, ctx: &SecurityContext, tenant: Uuid) -> anyhow::Result<Vec<String>>;

    /// The assembly strategies the kits that apply where `tenant` is provide
    /// (ADR-0074): the built-in kits' and, for an organization's own kit, its
    /// manifest at the version installed.
    async fn strategies(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Vec<ProvidedStrategy>> {
        Ok(assembly_strategies(&self.effective(ctx, tenant).await?))
    }
}

/// studio-kits' [`KitPresence`]: the same answer `GET /installed-kits` gives.
pub struct InstalledKits {
    installer: Arc<KitInstaller>,
}

impl InstalledKits {
    pub(crate) fn new(installer: Arc<KitInstaller>) -> Self {
        Self { installer }
    }
}

#[async_trait]
impl KitPresence for InstalledKits {
    async fn applies(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        kit_slug: &str,
    ) -> anyhow::Result<bool> {
        Ok(self
            .effective(ctx, tenant)
            .await?
            .iter()
            .any(|k| k == kit_slug))
    }

    async fn effective(&self, ctx: &SecurityContext, tenant: Uuid) -> anyhow::Result<Vec<String>> {
        let installed = if self.installer.store().is_project(ctx, tenant).await {
            self.installer.installed_in_project(ctx, tenant).await
        } else {
            self.installer.installed(ctx, tenant).await
        }
        .map_err(|refusal| anyhow::anyhow!("the installed kits could not be read: {refusal}"))?;
        // A retired slug applies where every kit it resolves to does
        // (ADR-0071 §8), for a gear that still asks by it.
        Ok(super::aliases::with_retired(&installed.effective)
            .into_iter()
            .map(|k| k.kit_slug)
            .collect())
    }

    async fn strategies(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> anyhow::Result<Vec<ProvidedStrategy>> {
        let installed = if self.installer.store().is_project(ctx, tenant).await {
            self.installer.installed_in_project(ctx, tenant).await
        } else {
            self.installer.installed(ctx, tenant).await
        }
        .map_err(|refusal| anyhow::anyhow!("the installed kits could not be read: {refusal}"))?;
        let mut out = Vec::new();
        for k in &installed.effective {
            let manifest = if super::service::is_shelf_kit(&k.shelf) {
                // The organization's own kit, as pinned at its installation;
                // its manifest was checked when it was put on the shelf.
                self.installer
                    .pinned_manifest(installed.organization_id, &k.kit_slug, &k.version)
                    .await
                    .ok()
                    .flatten()
            } else {
                super::manifest::builtin_manifest(&k.kit_slug)
            };
            if let Some(p) = manifest.and_then(provided_of)
                && !out.iter().any(|o: &ProvidedStrategy| o.id == p.id)
            {
                out.push(p);
            }
        }
        Ok(out)
    }
}

/// Every project's phase in an organization: the port's (#1201), which the
/// kit keeping a project's phase registers on the hub, started through the
/// kit-runtime port (ADR-0079).
pub use studio_kit_ports::project::ProjectPhases;
