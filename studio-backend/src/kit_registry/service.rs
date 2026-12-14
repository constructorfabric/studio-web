use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, UpsertMetadataRequest};
use anyhow::{Context, Result, bail};
use gts::GtsTypeId;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

pub const INSTALLATIONS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.project.kit_installations.v1~";

/// The documents this gear keeps as domain objects, each record of their
/// lists an object (ADR-0066 §8a, `storage.metadata`).
pub(crate) static MODEL_KINDS: &[crate::model_metadata::Kind] = {
    use crate::model_metadata::{Kind, Part};
    &[Kind {
        type_id: INSTALLATIONS_METADATA_TYPE,
        gear: "studio-kits",
        parts: &[Part {
            field: "installations",
            entity: "kit-installation",
            name: "Kit Installation",
            description: "A kit a project wants installed, at which version and how.",
            key: &["kit_slug"],
        }],
    }]
};

/// One kit of the catalogue. In `STUDIO_KIT_CATALOGUE` only `slug`, `name`,
/// `repository_url` and `default_version` are required; the rest default as
/// the built-in kits have them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitDescriptor {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default = "default_visibility")]
    pub visibility: String,
    #[serde(default = "default_source")]
    pub source: String,
    pub repository_url: String,
    pub default_version: String,
    #[serde(default = "default_manifest_path")]
    pub manifest_path: String,
    /// The library shelf the kit is on (ADR-0068 §4): [`SHELF_BUILTIN`],
    /// [`SHELF_OFFICIAL`], [`SHELF_ORGANIZATION`] or [`SHELF_PLATFORM`]. A deployment's
    /// `STUDIO_KIT_CATALOGUE` names official kits only, so it defaults to that.
    #[serde(default = "default_shelf")]
    pub shelf: String,
    /// The levels the kit may be installed on (`platform`, `organization`, `workspace`,
    /// `project`), from its manifest's `[kit] levels`. Empty for a kit whose
    /// manifest is read in its repository rather than by this gear.
    #[serde(default)]
    pub levels: Vec<String>,
    /// The kit's icon (#1081), as its manifest names it: `lucide:<name>`, or
    /// `mfe/<package>/<file>.svg` in one of its bundles
    /// ([`super::manifest::kit_icon`]). `None` for a kit that names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Shipped in Studio's image and versioned with it (ADR-0068 §4). Installed
/// for every organization as a base kit until a platform administrator
/// removes it (ADR-0069 §4), except the kits of [`OPT_IN_BUILTIN`].
pub const SHELF_BUILTIN: &str = "builtin";

/// Built-in kits that are **not** base kits by default (ADR-0068 §7: "installed
/// only where someone asks for them"). An organization installs one for
/// itself, or a platform administrator makes it a base kit for every
/// organization; until then it is in the library and applies nowhere.
pub const OPT_IN_BUILTIN: &[&str] = &[
    CONSTRUCTOR_RESEARCH_KIT,
    QUOTAS_KIT,
    GEARS_MATCHER_KIT,
    "gears-project",
    SPEC_GRAPH_KIT,
    MNA_KIT,
    VENDOR_CODE_KIT,
    VENDOR_PRODUCT_KIT,
];

/// Built-in kits only a platform administrator installs for an organization
/// (an organization administrator may not, for itself), and whose project
/// type an organization is offered only once it is installed for it. The
/// Vendor product kit is how an organization is a vendor: the platform says
/// so by installing it, and no other organization sees the type.
pub const PLATFORM_GRANTED: &[&str] = &[VENDOR_PRODUCT_KIT];

/// Is `slug` a built-in kit only a platform administrator installs for an
/// organization ([`PLATFORM_GRANTED`])?
pub fn is_platform_granted(slug: &str) -> bool {
    PLATFORM_GRANTED.contains(&slug)
}

/// The M&A due diligence kit (studio-web#1024, `docs/design/mna-kit.md`): a
/// project type whose project is a deal, installed for that one project by
/// its creation.
pub const MNA_KIT: &str = "mna";

/// The Vendor code kit (`docs/glasshouse-plan.md`): Glasshouse's project
/// type, a company's work on its vendor's code -- a fork of the vendor's
/// repository whose specifications, domain model, IDE and builds are the
/// kits it requires. Installed for that one project by its creation.
pub const VENDOR_CODE_KIT: &str = "vendor-code";

/// The Vendor product kit (`docs/glasshouse-plan.md`): Glasshouse's project
/// type for the vendor's side -- its product on its existing repositories,
/// shared with companies as snapshots from the project's "Shared with" tab
/// (studio-vendor-code's publishing). Installed for an organization by a
/// platform administrator, which makes it a vendor ([`PLATFORM_GRANTED`]);
/// a project of the type gets it at its creation.
pub const VENDOR_PRODUCT_KIT: &str = "vendor-product";

/// The Constructor Research kit (`docs/design/studio-kits.md` §3.13): building
/// a project's product in Constructor Research and running it there as one of
/// its applications (ADR-0049). studio-environments asks for it before a
/// Research environment is added or changed, or a build, deploy or rollback
/// to one starts.
pub const CONSTRUCTOR_RESEARCH_KIT: &str = "constructor-research";

/// The Limits kit (ADR-0085): an organization runs within limits the
/// platform sets, counted by the platform's quota-enforcement. It fills the
/// core's admission port (`crate::admission`), so a creating gear (an IDE
/// session today) is refused at the limit. Requires Costs (`org-costs`),
/// opt-in: the platform installs it for the organizations it limits.
pub const QUOTAS_KIT: &str = "quotas";

/// The Gears matcher kit (ADR-0072): which gears cover a project's
/// specifications, as the gears-matcher service reads them, and a product
/// assembled from what it proposes. studio-product asks for it before a
/// project's product is assembled by the `gears_matcher` strategy.
pub const GEARS_MATCHER_KIT: &str = "gears-matcher";

/// The Spec mapping kit (ADR-0074): studio-spec-mapping's plan -- the gears
/// that could provide each capability a project's specifications name -- and
/// the product's `spec_mapping` assembly strategy. A base kit by default, so
/// an organization that never thought about it keeps what it had; one of the
/// base kits an organization may uninstall for itself
/// ([`ORGANIZATION_REMOVABLE_BASE`]).
pub const SPEC_MAPPING_KIT: &str = "spec-mapping";

/// The Spec graph kit: a project's documents as a typed graph through the
/// external spec-graph service (studio-spec-graph) -- deterministic rules that
/// may gate a pull request, contradictions judged and calibrated, and the graph
/// to resolve them. An extension of Project model (`requires`), opt-in: an
/// organization with the service installs it.
pub const SPEC_GRAPH_KIT: &str = "spec-graph";

/// Base kits an organization administrator may uninstall for that
/// organization alone (ADR-0074): the uninstall is recorded in the
/// organization's own document (`removed_base`), and installing the kit
/// again for the organization takes it back. Every other base kit is the
/// platform's to remove.
pub const ORGANIZATION_REMOVABLE_BASE: &[&str] = &[SPEC_MAPPING_KIT];

/// May an organization uninstall the base kit `slug` for itself?
pub fn is_organization_removable_base(slug: &str) -> bool {
    ORGANIZATION_REMOVABLE_BASE.contains(&slug)
}

/// Is `slug` a built-in kit only where somebody installs it?
pub fn is_opt_in_builtin(slug: &str) -> bool {
    OPT_IN_BUILTIN.contains(&slug)
}
/// Constructor's kits in their own repositories, pinned by version.
pub const SHELF_OFFICIAL: &str = "official";
/// A kit an organization publishes for itself (ADR-0068 phase 7).
pub const SHELF_ORGANIZATION: &str = "organization";
/// A kit a platform administrator adds from a repository for every
/// organization (#1156): kept on the platform root's document, offered in
/// every organization's library, installed as a base kit or by an
/// organization.
pub const SHELF_PLATFORM: &str = "platform";

/// Whether a kit of `shelf` was read from a repository and is kept, manifest
/// and all, on a shelf document: an organization's own or the platform's.
pub fn is_shelf_kit(shelf: &str) -> bool {
    shelf == SHELF_ORGANIZATION || shelf == SHELF_PLATFORM
}

fn default_shelf() -> String {
    SHELF_OFFICIAL.to_owned()
}

fn default_visibility() -> String {
    "public".to_owned()
}

fn default_source() -> String {
    "github".to_owned()
}

fn default_manifest_path() -> String {
    ".cf-studio-kit.toml".to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitInstallation {
    pub kit_slug: String,
    pub version: String,
    pub source: String,
    pub repository_url: String,
    /// A private shelf installation keeps the exact registered origin. Older
    /// installations come from the official catalogue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shelf_origin: Option<super::shelf::KitOrigin>,
    pub install_mode: String,
    /// Desired-state status of the most recent materialize attempt. Only a
    /// trusted `cfs` runner may advance this to `installed`; the registry API
    /// initially records `pending`.
    pub status: String,
    pub requested_by: String,
    pub requested_at: String,
    /// What this installation is meant to cover: `project` (the project
    /// repository alone) or `all-repositories` (every repository the IDE has
    /// mounted).
    ///
    /// This is INTENT, and it is the half `materializations` cannot express:
    /// the list says where the kit is, this says where it belongs. Without it
    /// there is nothing to reconcile a newly added repository against. Defaults
    /// to `project` on read, so documents written before the field existed keep
    /// the behaviour they had.
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<String>,
    /// One entry per repository this kit has been materialized into.
    ///
    /// A list rather than a field because a kit is installed into a PROJECT and
    /// materialized in repositories: the project can gain a repository after the
    /// kit was requested, and each target carries its own version and outcome.
    /// A single field could only ever hold the last one, which stops being true
    /// the moment a second repository is materialized.
    #[serde(default)]
    pub materializations: Vec<KitMaterialization>,
    /// Compatibility only. Documents written before `materializations` existed
    /// recorded one `repository_id`, overwritten on every materialize. It is the
    /// only record such a project has of where its kit landed, so it is read and
    /// promoted by [`upgrade_installation`] -- and never written again.
    #[serde(rename = "repository_id", default, skip_serializing)]
    pub legacy_repository_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

/// One repository this kit has been materialized into.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitMaterialization {
    pub repository_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_label: Option<String>,
    /// The version actually written into this repository. It can lag the
    /// installation's requested version when a bump has not reached every
    /// target yet -- which is precisely why this is per-repository.
    pub version: String,
    /// `installed` or `failed`, for this repository alone.
    pub status: String,
    pub materialized_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

/// One repository the project's running IDE has mounted, as offered to a
/// caller choosing where to materialize a kit.
///
/// Not persisted: the repository set is discovered by the IDE from the
/// workspace on disk, so it is only knowable while a session runs. Storing it
/// would mean storing a snapshot that goes stale the moment a source is cloned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRepository {
    pub repository_id: String,
    pub label: String,
    /// `"project"` or `"source"` -- see the SDK's `RepositoryDescriptor::kind`.
    pub kind: String,
    pub git_mode: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct InstallationDocument {
    #[serde(default)]
    installations: Vec<KitInstallation>,
}

pub struct KitRegistryService {
    account_management: Arc<dyn AccountManagementClient>,
    /// `STUDIO_KIT_CATALOGUE`, else [`official_catalogue`]; read once.
    catalogue: Vec<KitDescriptor>,
    /// The kits a bundle source adds to the library, read once; none takes a
    /// slug the built-in or official shelf holds.
    bundle_kits: Vec<KitDescriptor>,
    /// Kits whose micro-frontends are served at run time (ADR-0068 phase 5).
    bundles: Arc<super::bundles::KitBundles>,
    ide_shelf: Option<Arc<super::installed::KitInstaller>>,
    client_hub: Arc<ClientHub>,
}

impl KitRegistryService {
    /// Refused when `STUDIO_KIT_CATALOGUE` is set and does not read: a
    /// deployment that names its kits must not quietly offer others.
    pub fn new(
        account_management: Arc<dyn AccountManagementClient>,
        client_hub: Arc<ClientHub>,
    ) -> Result<Self> {
        let catalogue = match std::env::var("STUDIO_KIT_CATALOGUE")
            .ok()
            .filter(|v| !v.trim().is_empty())
        {
            Some(json) => parse_catalogue(&json).context("STUDIO_KIT_CATALOGUE")?,
            None => official_catalogue(),
        };
        let bundles = super::bundles::KitBundles::from_env()?;
        let mut bundle_kits = Vec::new();
        for kit in bundles.kits() {
            let taken = builtin_catalogue()
                .iter()
                .chain(catalogue.iter())
                .any(|known| known.slug == kit.slug);
            if taken {
                tracing::warn!(kit = %kit.slug, "studio-kits: a bundle kit takes a slug the library holds; left out");
            } else {
                bundle_kits.push(kit);
            }
        }
        Ok(Self {
            account_management,
            catalogue,
            bundle_kits,
            bundles: Arc::new(bundles),
            ide_shelf: None,
            client_hub,
        })
    }

    pub(super) fn with_ide_shelf(mut self, shelf: Arc<super::installed::KitInstaller>) -> Self {
        self.ide_shelf = Some(shelf);
        self
    }

    /// Every kit of the library: the built-in kits first, then the official
    /// ones (`STUDIO_KIT_CATALOGUE`, else [`official_catalogue`]), then the
    /// kits whose bundles a source brings (`STUDIO_KIT_BUNDLES_DIR`). A
    /// bundle kit never takes a slug the library already holds.
    pub fn catalogue(&self) -> Vec<KitDescriptor> {
        let mut all = builtin_catalogue();
        all.extend(self.catalogue.iter().cloned());
        all.extend(self.bundle_kits.iter().cloned());
        all
    }

    /// Where kits' micro-frontends are served from.
    pub fn bundles(&self) -> Arc<super::bundles::KitBundles> {
        self.bundles.clone()
    }

    /// One kit of the library with what it brings (ADR-0068 §4: shown before
    /// it is installed). `None` for a slug the library does not hold.
    pub fn kit(&self, slug: &str) -> Option<super::contents::KitDetail> {
        super::contents::find(self.catalogue(), slug).map(|d| self.with_local(d))
    }

    /// One kit of the library with what it brings, as [`Self::kit`] finds it.
    pub fn describe(&self, kit: KitDescriptor) -> super::contents::KitDetail {
        self.with_local(super::contents::describe(kit))
    }

    /// A bundle kit (`STUDIO_KIT_BUNDLES_DIR`) is described by its authored
    /// `kit.gdl`: its bundles, docs and artifact kinds.
    fn with_local(&self, mut detail: super::contents::KitDetail) -> super::contents::KitDetail {
        if detail.kit.source == super::bundles::SOURCE_BUNDLE_DIR
            && let Some(local) = self.bundles.local_kit(&detail.kit.slug)
        {
            detail.contents.mfe = local.mfe;
            detail.contents.docs = local.docs;
            detail.contents.kinds = local.kinds;
            detail.manifest = Some(super::contents::MANIFEST_KIT_GDL);
        }
        detail
    }

    /// The kits the IDE's installer can write into a checkout: the official
    /// shelf only. A built-in kit is compiled into the portal and has no
    /// repository for `cfs` to read.
    pub fn installable(&self) -> Vec<KitDescriptor> {
        self.catalogue.clone()
    }

    pub async fn list_installations(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Vec<KitInstallation>> {
        // Resolve the tenant under the caller's SecurityContext first. Besides
        // proving it exists, this delegates hierarchy authorization to AM.
        self.account_management
            .get_tenant(ctx, project_id)
            .await
            .map_err(|error| anyhow::anyhow!("cannot resolve project: {error}"))?;

        let type_id = GtsTypeId::new(INSTALLATIONS_METADATA_TYPE);
        let value = match self
            .account_management
            .get_metadata(ctx, project_id, type_id)
            .await
        {
            Ok(entry) => entry.value,
            Err(_) => return Ok(Vec::new()),
        };
        Ok(serde_json::from_value::<InstallationDocument>(value)
            .context("project kit-installation metadata is malformed")?
            .installations
            .into_iter()
            .map(upgrade_installation)
            .collect())
    }

    pub async fn request_installation(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        kit_slug: &str,
        version: &str,
        install_mode: &str,
        scope: &str,
    ) -> Result<KitInstallation> {
        let kit_slug = normalize_slug(kit_slug)?;
        let version = normalize_version(version)?;
        let install_mode = normalize_install_mode(install_mode)?;
        let scope = normalize_scope(scope)?;
        let mut installations = self.list_installations(ctx, project_id).await?;
        let (kit, shelf_origin) = match self
            .installable()
            .into_iter()
            .find(|kit| kit.slug == kit_slug)
        {
            Some(kit) => (kit, None),
            None => {
                let shelf = self.ide_shelf.as_ref().context("kit is not registered")?;
                let kit = shelf
                    .shelf_kit(ctx, project_id, &kit_slug)
                    .await
                    .map_err(|error| anyhow::anyhow!("{error:?}"))?
                    .context("kit is not registered")?;
                if kit.origin.manifest_file != super::manifest::CF_STUDIO_KIT_TOML {
                    bail!("IDE kits require a .cf-studio-kit.toml manifest");
                }
                if version != kit.origin.commit {
                    let Some(previous) = installations
                        .iter()
                        .find(|entry| entry.kit_slug == kit_slug && entry.version == version)
                    else {
                        bail!("select the kit's pinned commit {}", kit.origin.commit);
                    };
                    let origin = previous
                        .shelf_origin
                        .clone()
                        .context("the previous kit pin has no shelf origin")?;
                    (kit.kit, Some(origin))
                } else {
                    (kit.kit, Some(kit.origin))
                }
            }
        };
        if (kit.source == "github" || shelf_origin.is_some()) && install_mode != "copy" {
            bail!("repository kits use the managed copy install mode");
        }
        // Re-requesting a kit -- which is what the portal's "Reinstall /
        // update" does before every materialize -- must not forget where the
        // kit already is. `materializations` is observed state about
        // repositories on disk, not part of the request, and dropping it here
        // would reset the record on every click. Rows carry their own version,
        // so after a bump they correctly read as behind until each is
        // materialized again.
        let previous = installations
            .iter()
            .find(|entry| entry.kit_slug == kit_slug)
            .cloned();
        let previous_installed_at = previous
            .as_ref()
            .and_then(|entry| entry.installed_at.clone());
        let previous_materializations = previous
            .map(|entry| entry.materializations)
            .unwrap_or_default();
        let requested = KitInstallation {
            kit_slug: kit.slug,
            version,
            source: kit.source,
            repository_url: kit.repository_url,
            shelf_origin,
            install_mode,
            status: "pending".to_owned(),
            requested_by: ctx.subject_id().to_string(),
            requested_at: OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
            scope,
            installed_at: previous_installed_at,
            materializations: previous_materializations,
            legacy_repository_id: None,
            failure_reason: None,
        };
        installations.retain(|entry| entry.kit_slug != requested.kit_slug);
        installations.push(requested.clone());
        installations.sort_by(|left, right| left.kit_slug.cmp(&right.kit_slug));

        self.write_installations(ctx, project_id, installations)
            .await?;
        Ok(requested)
    }

    /// Repositories the project's running IDE has mounted, project repository
    /// first, so a caller can offer a materialization target and preselect the
    /// default the node would have picked anyway.
    ///
    /// Fails when the bridge is absent or no session is running. That is the
    /// honest answer rather than an empty list: an empty list reads as "this
    /// project has no repositories", which would be wrong.
    pub async fn list_repositories(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Vec<ProjectRepository>> {
        let mut repositories: Vec<ProjectRepository> = self
            .ide_bridge()?
            .repositories(ctx, project_id)
            .await?
            .into_iter()
            .map(|repository| ProjectRepository {
                repository_id: repository.repository_id,
                label: repository.label,
                kind: repository.kind,
                git_mode: repository.git_mode,
            })
            .collect();
        // The node orders repositories deepest-first, which puts the project
        // repository last. Callers render this list in order and preselect
        // the first entry, so the default has to lead.
        repositories.sort_by_key(|repository| u8::from(repository.kind != "project"));
        Ok(repositories)
    }

    /// The workspace IDE, through the core's IDE port (`crate::ide_bridge`),
    /// which the IDE kit's gear fills when it is wired.
    fn ide_bridge(&self) -> Result<Arc<dyn crate::ide_bridge::IdeBridge>> {
        if !crate::ide_bridge::compiled_in() {
            bail!("Theia control bridge is not compiled into this backend");
        }
        self.client_hub
            .try_get::<dyn crate::ide_bridge::IdeBridge>()
            .context("Theia control bridge is not enabled")
    }

    /// Fails with [`SessionUnavailable`] when the IDE could not do it (no
    /// bridge, no running session, the session's install refused), and with
    /// [`NotRequested`] when the project never asked for the kit.
    pub async fn materialize_installation(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        kit_slug: &str,
        repository_id: Option<String>,
    ) -> Result<KitInstallation> {
        let kit_slug = normalize_slug(kit_slug)?;
        let mut installations = self.list_installations(ctx, project_id).await?;
        let index = installations
            .iter()
            .position(|entry| entry.kit_slug == kit_slug)
            .ok_or_else(|| anyhow::Error::new(NotRequested(kit_slug.clone())))?;
        installations[index].status = "installing".to_owned();
        installations[index].failure_reason = None;
        // Cloned rather than moved: the failure arm needs to know which
        // repository was asked for, and the bridge arm consumes the original.
        let target_repository_id = repository_id.clone();
        self.write_installations(ctx, project_id, installations.clone())
            .await?;

        let outcome = async {
            let bridge = self.ide_bridge()?;
            let entry = &installations[index];
            let shelf_files = if let Some(origin) = &entry.shelf_origin {
                let shelf = self
                    .ide_shelf
                    .as_ref()
                    .context("organization shelf is not available")?;
                let org = shelf.shelf_organization(ctx, project_id).await;
                anyhow::ensure!(
                    entry.version == origin.commit,
                    "the IDE kit pin is inconsistent"
                );
                Some(
                    super::archive::ide_source(shelf.reader(), org, &entry.kit_slug, origin)
                        .await?,
                )
            } else {
                None
            };
            bridge
                .install_kit(
                    ctx,
                    project_id,
                    crate::ide_bridge::IdeKitInstall {
                        kit_slug: installations[index].kit_slug.clone(),
                        version: installations[index].version.clone(),
                        repository_id,
                        shelf_files,
                    },
                )
                .await
        }
        .await;

        match outcome {
            Ok(result) => {
                record_outcome(
                    &mut installations[index],
                    MaterializationOutcome {
                        repository_id: Some(result.repository_id),
                        repository_label: Some(result.repository_label),
                        failure: None,
                    },
                    now_rfc3339()?,
                );
                self.write_installations(ctx, project_id, installations.clone())
                    .await?;
                Ok(installations.remove(index))
            }
            Err(error) => {
                // Recorded per repository only when the caller named one. With
                // no target the node chose for us, and the error may well be
                // that it could not choose -- attributing the failure to a
                // guessed repository would put a red row on the wrong one.
                record_outcome(
                    &mut installations[index],
                    MaterializationOutcome {
                        repository_id: target_repository_id,
                        repository_label: None,
                        failure: Some(error.to_string()),
                    },
                    now_rfc3339()?,
                );
                self.write_installations(ctx, project_id, installations)
                    .await?;
                Err(anyhow::Error::new(SessionUnavailable(format!("{error:#}"))))
            }
        }
    }
}

/// The IDE could not materialize a kit: no bridge, no running session, or the
/// session's install failed. The repository set exists only while a session
/// runs, so this is an expected state (503), not a defect.
#[derive(Debug)]
pub struct SessionUnavailable(pub String);

impl std::fmt::Display for SessionUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SessionUnavailable {}

/// The project never requested the kit it asked to materialize (404).
#[derive(Debug)]
pub struct NotRequested(pub String);

impl std::fmt::Display for NotRequested {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the project has not requested kit `{}`", self.0)
    }
}

impl std::error::Error for NotRequested {}

impl KitRegistryService {
    /// Record an install that ran somewhere the backend cannot call: a
    /// desktop IDE (ADR-0027), which installs the kit into its own checkout
    /// with its own `cfs` and says how it went. The row changes exactly as a
    /// materialize through a session's bridge would change it. `None` when
    /// the project never requested the kit: there is no row to record against.
    pub async fn report_materialization(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        kit_slug: &str,
        repository_id: &str,
        repository_label: Option<String>,
        failure: Option<String>,
    ) -> Result<Option<KitInstallation>> {
        let kit_slug = normalize_slug(kit_slug)?;
        let repository_id = normalize_reported_label(repository_id, "repository_id")?;
        let repository_label = repository_label
            .map(|label| normalize_reported_label(&label, "repository_label"))
            .transpose()?;
        let mut installations = self.list_installations(ctx, project_id).await?;
        let Some(index) = installations
            .iter()
            .position(|entry| entry.kit_slug == kit_slug)
        else {
            return Ok(None);
        };
        record_outcome(
            &mut installations[index],
            MaterializationOutcome {
                repository_id: Some(repository_id),
                repository_label,
                failure,
            },
            now_rfc3339()?,
        );
        self.write_installations(ctx, project_id, installations.clone())
            .await?;
        Ok(Some(installations.remove(index)))
    }

    /// Bring every repository this installation is meant to cover up to the
    /// requested version.
    ///
    /// Reconciling is simply the difference between `scope` (where the kit
    /// belongs) and `materializations` (where it is). A repository already
    /// carrying this exact version is skipped, which is what makes the call
    /// cheap enough for the portal to make on every load — and what makes a
    /// repository added later pick the kit up without anyone clicking.
    ///
    /// One repository failing does not stop the others: each target is its own
    /// materialize, and the failure is recorded on that repository's row.
    /// Needs a running IDE, because the repository list does.
    pub async fn reconcile_installation(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        kit_slug: &str,
    ) -> Result<KitInstallation> {
        let kit_slug = normalize_slug(kit_slug)?;
        let installation = self
            .list_installations(ctx, project_id)
            .await?
            .into_iter()
            .find(|entry| entry.kit_slug == kit_slug)
            .context("kit installation has not been requested")?;

        let mounted = self.list_repositories(ctx, project_id).await?;
        for repository_id in reconciliation_targets(&installation, &mounted) {
            // The error is already recorded on the row by
            // `materialize_installation`; swallowing it here is what keeps one
            // bad repository from hiding the rest of the rollout.
            let _ = self
                .materialize_installation(ctx, project_id, &kit_slug, Some(repository_id))
                .await;
        }

        self.list_installations(ctx, project_id)
            .await?
            .into_iter()
            .find(|entry| entry.kit_slug == kit_slug)
            .context("kit installation disappeared while reconciling")
    }

    pub async fn remove_installation(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        kit_slug: &str,
    ) -> Result<bool> {
        let kit_slug = normalize_slug(kit_slug)?;
        let mut installations = self.list_installations(ctx, project_id).await?;
        let before = installations.len();
        installations.retain(|entry| entry.kit_slug != kit_slug);
        if installations.len() == before {
            return Ok(false);
        }
        self.write_installations(ctx, project_id, installations)
            .await?;
        Ok(true)
    }

    async fn write_installations(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        installations: Vec<KitInstallation>,
    ) -> Result<()> {
        let value = serde_json::to_value(InstallationDocument { installations })?;
        self.account_management
            .upsert_metadata(
                ctx,
                project_id,
                UpsertMetadataRequest::new(GtsTypeId::new(INSTALLATIONS_METADATA_TYPE), value),
            )
            .await
            .map_err(|error| anyhow::anyhow!("cannot write project kit installations: {error}"))?;
        Ok(())
    }
}

/// A deployment's catalogue: a JSON array of [`KitDescriptor`]s. Each slug
/// and default version must be one a request could name, and slugs distinct;
/// an empty list is a deployment without kits.
///
/// Each kit must also be one the IDE's installer can put in place: it holds
/// its own allow-list (`theia/studio/src/node/kit-installer.ts`), slug to
/// repository, and installs from that repository whatever the catalogue
/// says. So a deployment may offer fewer of Constructor's kits, describe
/// them its own way or pin other commits, but not add a kit or move one to
/// another repository -- that would be offered here and refused there.
fn parse_catalogue(json: &str) -> Result<Vec<KitDescriptor>> {
    let kits: Vec<KitDescriptor> =
        serde_json::from_str(json).context("not a JSON array of kits")?;
    let installable = official_catalogue();
    let mut seen = std::collections::HashSet::new();
    for kit in &kits {
        // Only the official shelf is the deployment's to name: a built-in kit
        // is in the image, and an organization's own comes from its repository.
        if kit.shelf != SHELF_OFFICIAL {
            bail!(
                "kit `{}`: STUDIO_KIT_CATALOGUE names official kits only, not `{}`",
                kit.slug,
                kit.shelf
            );
        }
        if normalize_slug(&kit.slug)? != kit.slug {
            bail!("kit slug `{}` must be lowercase", kit.slug);
        }
        if !seen.insert(kit.slug.as_str()) {
            bail!("two kits share the slug `{}`", kit.slug);
        }
        normalize_version(&kit.default_version).with_context(|| format!("kit `{}`", kit.slug))?;
        if !kit.repository_url.starts_with("https://") {
            bail!("kit `{}`: repository_url must be an https URL", kit.slug);
        }
        let repo = |url: &str| {
            url.trim()
                .trim_end_matches('/')
                .trim_end_matches(".git")
                .to_ascii_lowercase()
        };
        match installable.iter().find(|k| k.slug == kit.slug) {
            Some(known) if repo(&known.repository_url) == repo(&kit.repository_url) => {}
            Some(known) => bail!(
                "kit `{}`: the IDE installs it from {}, not {}",
                kit.slug,
                known.repository_url,
                kit.repository_url
            ),
            None => bail!(
                "kit `{}`: the IDE installs only {}; another kit needs its installer to know it first",
                kit.slug,
                installable
                    .iter()
                    .map(|k| format!("`{}`", k.slug))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
    Ok(kits)
}

/// The catalogue when the deployment names none: Constructor's own kits.
pub(crate) fn official_catalogue() -> Vec<KitDescriptor> {
    vec![
        KitDescriptor {
            slug: "sdlc".to_owned(),
            name: "Software Delivery Lifecycle".to_owned(),
            description: "Product-to-code traceability with PRD, ADR, DESIGN, FEATURE, review and validation workflows.".to_owned(),
            publisher: "Constructor Fabric".to_owned(),
            visibility: "public".to_owned(),
            source: "github".to_owned(),
            repository_url: "https://github.com/constructorfabric/studio-kit-sdlc".to_owned(),
            default_version: "5c5b85c870cb4b62ed0506ae1a8ca196156d1c74".to_owned(),
            manifest_path: ".cf-studio-kit.toml".to_owned(),
            shelf: SHELF_OFFICIAL.to_owned(),
            levels: vec!["project".to_owned()],
            icon: Some("lucide:workflow".to_owned()),
        },
        // `studio-kits-pm` is a MULTI-kit repository: its root manifest holds one
        // `[[kits]]` entry per kit, and `cfs` reads it to offer a selector. So the
        // slug here names the kit, not the repository -- the installer resolves the
        // pair and passes `--kit`, which is the difference from the entry above.
        KitDescriptor {
            slug: "compete".to_owned(),
            name: "Competitive Analysis".to_owned(),
            description: "Evidence-first competitive research: research requests, candidate registers, company dossiers, feature taxonomies and comparison matrices, every claim carrying an evidence locator.".to_owned(),
            publisher: "Constructor Fabric".to_owned(),
            visibility: "public".to_owned(),
            source: "github".to_owned(),
            repository_url: "https://github.com/constructorfabric/studio-kits-pm".to_owned(),
            default_version: "fbd2f5c43fd1f34d2c12767f2d57f6ac107f2b48".to_owned(),
            manifest_path: ".cf-studio-kit.toml".to_owned(),
            shelf: SHELF_OFFICIAL.to_owned(),
            levels: vec!["project".to_owned()],
            icon: Some("lucide:scale".to_owned()),
        },
    ]
}

/// The version every built-in kit carries: Studio's own, since a built-in kit
/// is compiled into its image and changes only with a Studio release.
pub const BUILTIN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Each built-in kit's icon (#1081), a lucide glyph. A built-in kit with a
/// `kit.json` names the same one there (`builtin_kits_name_their_icon_once`).
pub const BUILTIN_ICONS: &[(&str, &str)] = &[
    ("project-lifecycle", "lucide:route"),
    ("project-tests", "lucide:flask-conical"),
    ("org-costs", "lucide:wallet"),
    ("org-reports", "lucide:chart-column"),
    ("project-specs", "lucide:file-text"),
    ("studio-api-docs", "lucide:book-open"),
    ("components", "lucide:package"),
    ("delivery", "lucide:rocket"),
    ("project-product", "lucide:package"),
    ("project-domain-model", "lucide:shapes"),
    (CONSTRUCTOR_RESEARCH_KIT, "lucide:atom"),
    (QUOTAS_KIT, "lucide:gauge"),
    (GEARS_MATCHER_KIT, "lucide:scan-search"),
    (SPEC_GRAPH_KIT, "lucide:waypoints"),
    (SPEC_MAPPING_KIT, "lucide:git-compare-arrows"),
    ("gears-project", "lucide:boxes"),
    (MNA_KIT, "lucide:handshake"),
    (VENDOR_CODE_KIT, "lucide:git-fork"),
    (VENDOR_PRODUCT_KIT, "lucide:package"),
    ("assistant", "lucide:sparkles"),
    ("project-git", "lucide:git-pull-request"),
    ("ide", "lucide:file-code"),
];

/// Built-in kit `slug`'s icon.
pub fn builtin_icon(slug: &str) -> Option<&'static str> {
    BUILTIN_ICONS
        .iter()
        .find(|(s, _)| *s == slug)
        .map(|(_, icon)| *icon)
}

/// The kits shipped in Studio's image (ADR-0068 §7): today's tabs, each
/// becoming a kit. No repository: their manifest is compiled in, so `cfs`
/// never installs them and `repository_url` is empty.
pub fn builtin_catalogue() -> Vec<KitDescriptor> {
    let kit = |slug: &str, name: &str, description: &str, levels: &[&str]| KitDescriptor {
        slug: slug.to_owned(),
        name: name.to_owned(),
        description: description.to_owned(),
        publisher: "Constructor Fabric".to_owned(),
        visibility: "public".to_owned(),
        source: SHELF_BUILTIN.to_owned(),
        repository_url: String::new(),
        default_version: BUILTIN_VERSION.to_owned(),
        manifest_path: ".cf-studio-kit.toml".to_owned(),
        shelf: SHELF_BUILTIN.to_owned(),
        levels: levels.iter().map(|level| (*level).to_owned()).collect(),
        icon: builtin_icon(slug).map(str::to_owned),
    };
    vec![
        kit(
            "project-lifecycle",
            "Planning",
            "Project phases and templates, milestones, risks and delivery scope, and the project's Timeline.",
            &["organization", "workspace", "project"],
        ),
        kit(
            "project-tests",
            "Tests",
            "The project's Tests tab: its test runs and their results.",
            &["project"],
        ),
        kit(
            "org-costs",
            "Costs",
            "What an organization's model calls and IDE sessions cost, its price list and monthly budgets.",
            &["organization"],
        ),
        kit(
            "org-reports",
            "Reports",
            "Every report Studio draws, configured once for the organization.",
            &["organization"],
        ),
        kit(
            "project-specs",
            "Specs",
            "A project's specifications and their quality, and the document types a workspace offers.",
            &["workspace", "project"],
        ),
        kit(
            "studio-api-docs",
            "Docs & API",
            "The backend's API reference, grouped by the gear that serves it, opened from the product menu.",
            &["platform"],
        ),
        kit(
            "ide",
            "IDE",
            "A project's IDE in the browser (space-mfe), and a file handed to the desktop app where the project is open there.",
            &["project"],
        ),
        kit(
            "components",
            "Catalogue",
            "The platform's and the organization's component catalogue and registry, their gear repositories and publication requests.",
            &["platform", "organization", "project"],
        ),
        kit(
            "delivery",
            "Builds, releases & environments",
            "From a build to a running environment: the places an organization holds and the environments on them, a project's builds, images, its own environments and deploys up the ladder.",
            &["organization", "project"],
        ),
        kit(
            "project-product",
            "Product",
            "What a project's product is made of: its map, configurator, description and frontend, and the project's Components.",
            &["project"],
        ),
        kit(
            "project-domain-model",
            "Project model",
            "What a project's documents say the application is, and the open questions they leave to decide (not the Studio domain model).",
            &["project"],
        ),
        kit(
            "gears-project",
            "Gears",
            "Compose a product from Gears, configure its components and ship it through Releases.",
            &["project"],
        ),
        // Not a base kit by default (`OPT_IN_BUILTIN`): an organization that
        // runs its products in Constructor Research installs it.
        kit(
            CONSTRUCTOR_RESEARCH_KIT,
            "Constructor Research",
            "Build a project's product in Constructor Research and run it there as one of its applications: the Research projects, their hardware, and the deploys, rollbacks and addresses of what runs there. For the whole organization, or for one project.",
            &["organization", "project"],
        ),
        // Not a base kit by default (`OPT_IN_BUILTIN`): the platform installs
        // it for the organizations whose limits it enforces (ADR-0085).
        kit(
            QUOTAS_KIT,
            "Limits",
            "Run an organization within limits the platform sets: how many IDE sessions run at once, counted by the platform's quota-enforcement; at the limit a new one is refused with \"ask your administrator\".",
            &["organization"],
        ),
        // Not a base kit by default either (ADR-0072): an organization that
        // has the gears-matcher service and wants its paid reading installs it.
        kit(
            GEARS_MATCHER_KIT,
            "Gears matcher",
            "Which gears of the catalogue cover a project's specifications, as the gears-matcher service reads them requirement by requirement, and a product assembled from what it proposes. For the whole organization, or for one project.",
            &["organization", "project"],
        ),
        // A base kit by default (ADR-0074), which an organization may
        // uninstall for itself (`ORGANIZATION_REMOVABLE_BASE`).
        kit(
            SPEC_MAPPING_KIT,
            "Spec mapping",
            "The gears that could provide each capability a project's specifications name, matched by words and contracts: the plan on Components, the product map and the gear match, and a product assembled from it. Instant, free and deterministic. For the whole organization, or for one project.",
            &["organization", "project"],
        ),
        // Not a base kit by default: an organization that runs the
        // spec-graph service installs it.
        kit(
            SPEC_GRAPH_KIT,
            "Spec graph",
            "A project's documents as a typed graph: deterministic rules that may gate a pull request, contradictions judged by models and calibrated on people's decisions, review threads, and the graph to resolve what was found. Extends Project model. For the whole organization, or for one project.",
            &["organization", "project"],
        ),
        // A project type (ADR-0073), installed for the one project a deal is.
        kit(
            MNA_KIT,
            "M&A due diligence",
            "Technical due diligence of an acquisition target: the deal as a project, the target's repositories as its sources, findings, risks and open questions, the evidence Studio already holds, and a recommendation the deal lead signs off.",
            &["project"],
        ),
        // Glasshouse's project type, installed for the one project it is; and
        // at the organization, whose Vendor snapshots tab it draws (its
        // kit.json `levels`).
        kit(
            VENDOR_CODE_KIT,
            "Vendor code",
            "A company's work on its vendor's code: the project is a fork of the vendor's repository, its specifications improved and read into a domain model, changed in the IDE, built and deployed.",
            &["organization", "project"],
        ),
        // Glasshouse's vendor side: installed for an organization by a
        // platform administrator, which makes it a vendor
        // (`PLATFORM_GRANTED`), and for the one project it is.
        kit(
            VENDOR_PRODUCT_KIT,
            "Vendor product",
            "A vendor's product as a project: its existing repositories, shared with companies as snapshots of its code. Offered only to an organization a platform administrator made a vendor.",
            &["organization", "project"],
        ),
        kit(
            "assistant",
            "Assistant",
            "Studio AI: the chat assistant docked beside every screen, answering on the person's own model key.",
            &["organization", "workspace", "project"],
        ),
        kit(
            "project-git",
            "Git collaboration",
            "Work on a project's Git host: the pull requests of its repositories, its tracker issues, the discussion on both, and the project's Activity.",
            &["organization", "project"],
        ),
    ]
}

pub(crate) fn normalize_slug(value: &str) -> Result<String> {
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty()
        || value.len() > 80
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        bail!("kit slug must contain only lowercase letters, digits and hyphens");
    }
    Ok(value)
}

pub(crate) fn normalize_version(value: &str) -> Result<String> {
    if value
        .chars()
        .any(|character| matches!(character, '\0' | '\n' | '\r'))
    {
        bail!("kit version must not contain control characters");
    }
    let value = value.trim();
    if value.is_empty() || value.len() > 120 {
        bail!("kit version must be a non-empty Git ref of at most 120 characters");
    }
    let mut chars = value.chars();
    let first = chars.next().unwrap_or_default();
    if !first.is_ascii_alphanumeric()
        || !chars.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '/' | '-')
        })
        || value.contains("..")
        || value.contains("@{")
        || value.ends_with('/')
        || value.ends_with(".lock")
    {
        bail!("kit version must be a safe Git ref");
    }
    Ok(value.to_owned())
}

/// Only the project repository — the configured root, where the manifest lives.
pub const SCOPE_PROJECT: &str = "project";
/// Every repository the IDE has mounted, including ones cloned later.
pub const SCOPE_ALL_REPOSITORIES: &str = "all-repositories";

fn default_scope() -> String {
    SCOPE_PROJECT.to_owned()
}

fn normalize_scope(value: &str) -> Result<String> {
    match value.trim() {
        // Empty means "not specified", which is the project-only default
        // rather than an error: `all-repositories` writes files into every
        // checkout, so it has to be asked for, never inferred.
        "" | SCOPE_PROJECT => Ok(SCOPE_PROJECT.to_owned()),
        SCOPE_ALL_REPOSITORIES => Ok(SCOPE_ALL_REPOSITORIES.to_owned()),
        _ => bail!("kit scope must be project or all-repositories"),
    }
}

/// Repositories this installation should cover but does not yet carry at the
/// requested version.
///
/// An unknown scope narrows to the project repository rather than widening:
/// a document written by a newer backend must not make an older one install
/// kits into repositories it does not understand the intent for.
fn reconciliation_targets(
    installation: &KitInstallation,
    mounted: &[ProjectRepository],
) -> Vec<String> {
    mounted
        .iter()
        .filter(|repository| {
            installation.scope == SCOPE_ALL_REPOSITORIES || repository.kind == "project"
        })
        .filter(|repository| {
            !installation.materializations.iter().any(|entry| {
                entry.repository_id == repository.repository_id
                    && entry.status == "installed"
                    && entry.version == installation.version
            })
        })
        .map(|repository| repository.repository_id.clone())
        .collect()
}

fn normalize_install_mode(value: &str) -> Result<String> {
    match value.trim() {
        "copy" => Ok("copy".to_owned()),
        "register" => Ok("register".to_owned()),
        _ => bail!("install mode must be copy or register"),
    }
}

pub(crate) fn now_rfc3339() -> Result<String> {
    Ok(OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?)
}

/// Replace this repository's row, or append it.
///
/// Keyed by repository id because the interesting state is "where is this kit
/// now, and at which version", not every attempt ever made. Re-running an
/// install updates the row instead of growing a history nobody reads.
fn upsert_materialization(
    materializations: &mut Vec<KitMaterialization>,
    entry: KitMaterialization,
) {
    match materializations
        .iter_mut()
        .find(|candidate| candidate.repository_id == entry.repository_id)
    {
        Some(existing) => *existing = entry,
        None => materializations.push(entry),
    }
}

/// What one install into one repository came to, whoever ran it.
struct MaterializationOutcome {
    /// None when the runner chose the repository and failed before saying which.
    repository_id: Option<String>,
    repository_label: Option<String>,
    /// None for success; otherwise what went wrong, as the runner put it.
    failure: Option<String>,
}

/// Apply an outcome to its installation: the installation's status, and the
/// row of the repository it landed in (or failed in, when that is known).
fn record_outcome(installation: &mut KitInstallation, outcome: MaterializationOutcome, at: String) {
    let version = installation.version.clone();
    match outcome.failure {
        None => {
            installation.status = "installed".to_owned();
            installation.installed_at = Some(at.clone());
            installation.failure_reason = None;
            if let Some(repository_id) = outcome.repository_id {
                upsert_materialization(
                    &mut installation.materializations,
                    KitMaterialization {
                        repository_id,
                        repository_label: outcome.repository_label,
                        version,
                        status: "installed".to_owned(),
                        materialized_at: at,
                        failure_reason: None,
                    },
                );
            }
        }
        Some(failure) => {
            let detail: String = failure.chars().take(2_000).collect();
            installation.status = "failed".to_owned();
            installation.failure_reason = Some(detail.clone());
            if let Some(repository_id) = outcome.repository_id {
                upsert_materialization(
                    &mut installation.materializations,
                    KitMaterialization {
                        repository_id,
                        repository_label: outcome.repository_label,
                        version,
                        status: "failed".to_owned(),
                        materialized_at: at,
                        failure_reason: Some(detail),
                    },
                );
            }
        }
    }
}

/// A repository id or label a desktop reports: stored and shown, never run,
/// but still bounded and free of control characters.
fn normalize_reported_label(value: &str, field: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 200 || value.chars().any(char::is_control) {
        bail!("{field} must be 1..=200 printable characters");
    }
    Ok(value.to_owned())
}

/// Bring a stored installation up to the current shape.
///
/// Before materializations were a list, a successful install wrote its target
/// into `repository_id` and overwrote whatever was there. For a project written
/// by that code it is the only record of where the kit actually landed, so it is
/// promoted to a single materialization rather than dropped. Version and
/// timestamp come from the installation because that is all the old document
/// knew; the promoted row is then written back in the new shape on the next
/// materialize, and the legacy key never reappears.
fn upgrade_installation(mut installation: KitInstallation) -> KitInstallation {
    // Taken unconditionally: the legacy key is never written again, whether or
    // not it still has anything to contribute.
    let legacy_repository_id = installation.legacy_repository_id.take();
    if !installation.materializations.is_empty() {
        return installation;
    }
    let Some(repository_id) = legacy_repository_id else {
        return installation;
    };
    let materialized_at = installation
        .installed_at
        .clone()
        .unwrap_or_else(|| installation.requested_at.clone());
    installation.materializations.push(KitMaterialization {
        repository_id,
        repository_label: None,
        version: installation.version.clone(),
        status: installation.status.clone(),
        materialized_at,
        failure_reason: installation.failure_reason.clone(),
    });
    installation
}

#[cfg(test)]
mod tests {
    use super::{
        KitInstallation, KitMaterialization, MaterializationOutcome, ProjectRepository,
        SCOPE_ALL_REPOSITORIES, SCOPE_PROJECT, normalize_install_mode, normalize_reported_label,
        normalize_scope, normalize_slug, normalize_version, official_catalogue, parse_catalogue,
        reconciliation_targets, record_outcome, upgrade_installation, upsert_materialization,
    };

    #[test]
    fn official_catalogue_uses_the_canonical_git_kits() {
        let kits = official_catalogue();
        assert_eq!(kits.len(), 2);
        assert_eq!(kits[0].slug, "sdlc");
        assert_eq!(
            kits[0].repository_url,
            "https://github.com/constructorfabric/studio-kit-sdlc"
        );
        assert_eq!(kits[1].slug, "compete");
        assert_eq!(
            kits[1].repository_url,
            "https://github.com/constructorfabric/studio-kits-pm"
        );
    }

    #[test]
    fn every_catalogued_slug_is_installable_and_distinct() {
        // The slug is what a project stores and what the trusted runner looks up
        // in its own allow-list, so a slug the normaliser would reject could be
        // requested and never materialise.
        let kits = official_catalogue();
        let mut slugs: Vec<&str> = kits.iter().map(|k| k.slug.as_str()).collect();
        slugs.sort_unstable();
        let count = slugs.len();
        slugs.dedup();
        assert_eq!(slugs.len(), count, "two kits share a slug");
        for kit in &kits {
            assert_eq!(normalize_slug(&kit.slug).unwrap(), kit.slug);
            assert_eq!(
                normalize_version(&kit.default_version).unwrap(),
                kit.default_version
            );
        }
    }

    #[test]
    fn a_deployment_names_its_own_kits() {
        let kits = parse_catalogue(
            r#"[{"slug": "sdlc", "name": "Delivery", "repository_url": "https://github.com/constructorfabric/studio-kit-sdlc.git",
                 "default_version": "v1.2.0"}]"#,
        )
        .unwrap();
        assert_eq!(kits.len(), 1);
        assert_eq!(kits[0].default_version, "v1.2.0");
        assert_eq!(kits[0].source, "github");
        assert_eq!(kits[0].visibility, "public");
        assert_eq!(kits[0].manifest_path, ".cf-studio-kit.toml");
        assert!(parse_catalogue("[]").unwrap().is_empty());
        // The built-in list round-trips, so it is also a template to copy.
        let official = official_catalogue();
        let json = serde_json::to_string(&official).unwrap();
        assert_eq!(parse_catalogue(&json).unwrap(), official);
    }

    #[test]
    fn a_catalogue_that_does_not_read_is_refused() {
        let kit = |slug: &str, url: &str, version: &str| {
            format!(
                r#"{{"slug": "{slug}", "name": "n", "repository_url": "{url}", "default_version": "{version}"}}"#
            )
        };
        let ok = kit(
            "sdlc",
            "https://github.com/constructorfabric/studio-kit-sdlc",
            "main",
        );
        assert!(parse_catalogue(&format!("[{ok}]")).is_ok());
        assert!(parse_catalogue("{}").is_err());
        assert!(parse_catalogue(&format!("[{ok}, {ok}]")).is_err());
        // What the IDE's installer cannot put in place: a kit it does not
        // know, or one of its own from another repository.
        assert!(
            parse_catalogue(&format!(
                "[{}]",
                kit("ops", "https://github.com/acme/kit-ops", "main")
            ))
            .is_err()
        );
        assert!(
            parse_catalogue(&format!(
                "[{}]",
                kit("sdlc", "https://github.com/acme/kit-sdlc", "main")
            ))
            .is_err()
        );
        assert!(parse_catalogue(&format!("[{}]", kit("Ops", "https://x/y", "main"))).is_err());
        assert!(parse_catalogue(&format!("[{}]", kit("ops", "http://x/y", "main"))).is_err());
        assert!(parse_catalogue(&format!("[{}]", kit("ops", "https://x/y", "../main"))).is_err());
    }

    #[test]
    fn the_builtin_kits_are_today_s_tabs_on_their_own_shelf() {
        let kits = super::builtin_catalogue();
        let slugs: Vec<&str> = kits.iter().map(|k| k.slug.as_str()).collect();
        assert_eq!(
            slugs,
            [
                "project-lifecycle",
                "project-tests",
                "org-costs",
                "org-reports",
                "project-specs",
                "studio-api-docs",
                "ide",
                "components",
                "delivery",
                "project-product",
                "project-domain-model",
                "gears-project",
                "constructor-research",
                "quotas",
                "gears-matcher",
                "spec-mapping",
                "spec-graph",
                "mna",
                "vendor-code",
                "vendor-product",
                "assistant",
                "project-git"
            ]
        );
        for kit in &kits {
            assert_eq!(kit.shelf, super::SHELF_BUILTIN);
            // Compiled in: nothing for `cfs` to fetch.
            assert!(kit.repository_url.is_empty());
            assert_eq!(kit.default_version, super::BUILTIN_VERSION);
            assert_eq!(normalize_slug(&kit.slug).unwrap(), kit.slug);
            assert_eq!(
                normalize_version(&kit.default_version).unwrap(),
                kit.default_version
            );
            assert!(!kit.levels.is_empty());
            // No built-in kit shadows an official one.
            assert!(official_catalogue().iter().all(|o| o.slug != kit.slug));
        }
        assert!(
            official_catalogue()
                .iter()
                .all(|k| k.shelf == super::SHELF_OFFICIAL)
        );
    }

    #[test]
    fn a_deployment_names_official_kits_only() {
        let kit = |shelf: &str| {
            format!(
                r#"[{{"slug": "sdlc", "name": "n", "repository_url": "https://github.com/constructorfabric/studio-kit-sdlc", "default_version": "main", "shelf": "{shelf}"}}]"#
            )
        };
        assert!(parse_catalogue(&kit("official")).is_ok());
        assert!(parse_catalogue(&kit("builtin")).is_err());
        assert!(parse_catalogue(&kit("organization")).is_err());
    }

    #[test]
    fn request_fields_are_shell_safe_and_bounded() {
        assert_eq!(normalize_slug("SDLC").unwrap(), "sdlc");
        assert!(normalize_slug("sdlc; rm").is_err());
        assert!(normalize_version("\nmain").is_err());
        assert!(normalize_version("--help").is_err());
        assert!(normalize_version("feature/../main").is_err());
        assert!(normalize_install_mode("shell").is_err());
    }

    #[test]
    fn a_document_written_before_materializations_upgrades_on_read() {
        let legacy = serde_json::json!({
            "kit_slug": "sdlc",
            "version": "main",
            "source": "github",
            "repository_url": "https://github.com/constructorfabric/studio-kit-sdlc",
            "install_mode": "copy",
            "status": "installed",
            "requested_by": "user-1",
            "requested_at": "2026-08-30T10:00:00Z",
            "installed_at": "2026-08-30T10:05:00Z",
            "repository_id": "repo-project"
        });

        let upgraded = upgrade_installation(serde_json::from_value(legacy).unwrap());

        assert_eq!(upgraded.materializations.len(), 1);
        assert_eq!(upgraded.materializations[0].repository_id, "repo-project");
        assert_eq!(upgraded.materializations[0].version, "main");
        assert_eq!(upgraded.materializations[0].status, "installed");
        assert_eq!(
            upgraded.materializations[0].materialized_at,
            "2026-08-30T10:05:00Z"
        );
        assert!(upgraded.legacy_repository_id.is_none());

        // The legacy key is read-only: writing the upgraded document back must
        // not resurrect the field that could only ever hold one target.
        let written = serde_json::to_value(&upgraded).unwrap();
        assert!(written.get("repository_id").is_none());
        assert_eq!(
            written["materializations"][0]["repository_id"],
            "repo-project"
        );
    }

    #[test]
    fn upgrade_leaves_an_already_migrated_document_alone() {
        let current = serde_json::json!({
            "kit_slug": "sdlc",
            "version": "main",
            "source": "github",
            "repository_url": "https://github.com/constructorfabric/studio-kit-sdlc",
            "install_mode": "copy",
            "status": "installed",
            "requested_by": "user-1",
            "requested_at": "2026-08-30T10:00:00Z",
            "repository_id": "repo-stale",
            "materializations": [{
                "repository_id": "repo-app",
                "version": "main",
                "status": "installed",
                "materialized_at": "2026-08-31T09:00:00Z"
            }]
        });

        let upgraded = upgrade_installation(serde_json::from_value(current).unwrap());

        // The list wins: a stale single field left over from an older writer
        // must not add a phantom target.
        assert_eq!(upgraded.materializations.len(), 1);
        assert_eq!(upgraded.materializations[0].repository_id, "repo-app");
    }

    #[test]
    fn materializing_the_same_repository_twice_replaces_its_row() {
        let mut materializations = vec![row("repo-app", "v1", "installed")];

        upsert_materialization(
            &mut materializations,
            row("repo-project", "v1", "installed"),
        );
        upsert_materialization(&mut materializations, row("repo-app", "v2", "failed"));

        assert_eq!(materializations.len(), 2);
        assert_eq!(materializations[0].version, "v2");
        assert_eq!(materializations[0].status, "failed");
        assert_eq!(materializations[1].repository_id, "repo-project");
    }

    #[test]
    fn scope_defaults_to_the_project_and_rejects_anything_else() {
        assert_eq!(normalize_scope("").unwrap(), SCOPE_PROJECT);
        assert_eq!(normalize_scope(" project ").unwrap(), SCOPE_PROJECT);
        assert_eq!(
            normalize_scope("all-repositories").unwrap(),
            SCOPE_ALL_REPOSITORIES
        );
        assert!(normalize_scope("everything").is_err());
    }

    #[test]
    fn a_project_scoped_kit_reconciles_only_the_project_repository() {
        let installation = installation(SCOPE_PROJECT, "v2", vec![]);

        let targets = reconciliation_targets(&installation, &mounted());

        assert_eq!(targets, vec!["repo-project".to_owned()]);
    }

    #[test]
    fn an_all_repositories_kit_covers_a_repository_added_later() {
        let installation = installation(
            SCOPE_ALL_REPOSITORIES,
            "v2",
            vec![row("repo-project", "v2", "installed")],
        );

        let targets = reconciliation_targets(&installation, &mounted());

        // repo-project is already at v2 and is skipped; repo-app has never been
        // materialized, which is exactly the "a repository joined the project"
        // case this exists for.
        assert_eq!(targets, vec!["repo-app".to_owned()]);
    }

    #[test]
    fn a_repository_left_behind_by_a_version_bump_is_a_target_again() {
        let installation = installation(
            SCOPE_ALL_REPOSITORIES,
            "v2",
            vec![
                row("repo-project", "v2", "installed"),
                row("repo-app", "v1", "installed"),
            ],
        );

        let targets = reconciliation_targets(&installation, &mounted());

        assert_eq!(targets, vec!["repo-app".to_owned()]);
    }

    #[test]
    fn a_failed_repository_is_retried_rather_than_treated_as_done() {
        let installation = installation(
            SCOPE_ALL_REPOSITORIES,
            "v2",
            vec![row("repo-app", "v2", "failed")],
        );

        let targets = reconciliation_targets(&installation, &mounted());

        assert_eq!(
            targets,
            vec!["repo-project".to_owned(), "repo-app".to_owned()]
        );
    }

    fn mounted() -> Vec<ProjectRepository> {
        vec![
            ProjectRepository {
                repository_id: "repo-project".to_owned(),
                label: "workspace".to_owned(),
                kind: "project".to_owned(),
                git_mode: None,
            },
            ProjectRepository {
                repository_id: "repo-app".to_owned(),
                label: "app".to_owned(),
                kind: "source".to_owned(),
                git_mode: None,
            },
        ]
    }

    #[test]
    fn a_reported_install_marks_the_installation_and_its_repository() {
        let mut kit = installation(
            SCOPE_PROJECT,
            "v1.2.3",
            vec![row("repo-a", "v1.0.0", "installed")],
        );
        kit.status = "pending".to_owned();
        kit.failure_reason = Some("an earlier failure".to_owned());

        record_outcome(
            &mut kit,
            MaterializationOutcome {
                repository_id: Some("repo-a".to_owned()),
                repository_label: Some("app".to_owned()),
                failure: None,
            },
            "2026-09-29T12:00:00Z".to_owned(),
        );

        assert_eq!(kit.status, "installed");
        assert_eq!(kit.installed_at.as_deref(), Some("2026-09-29T12:00:00Z"));
        assert_eq!(kit.failure_reason, None);
        assert_eq!(
            kit.materializations.len(),
            1,
            "the row is updated, not appended"
        );
        let landed = &kit.materializations[0];
        assert_eq!(
            (landed.version.as_str(), landed.status.as_str()),
            ("v1.2.3", "installed")
        );
        assert_eq!(landed.repository_label.as_deref(), Some("app"));
    }

    #[test]
    fn a_reported_failure_is_kept_bounded_on_the_installation_and_its_repository() {
        let mut kit = installation(SCOPE_PROJECT, "main", Vec::new());

        record_outcome(
            &mut kit,
            MaterializationOutcome {
                repository_id: Some("repo-a".to_owned()),
                repository_label: None,
                failure: Some("x".repeat(5_000)),
            },
            "2026-09-29T12:00:00Z".to_owned(),
        );

        assert_eq!(kit.status, "failed");
        assert_eq!(kit.failure_reason.as_ref().map(String::len), Some(2_000));
        assert_eq!(kit.materializations[0].status, "failed");
        assert_eq!(kit.materializations[0].failure_reason, kit.failure_reason);
    }

    #[test]
    fn a_failure_with_no_known_repository_marks_no_repository() {
        let mut kit = installation(SCOPE_PROJECT, "main", Vec::new());

        record_outcome(
            &mut kit,
            MaterializationOutcome {
                repository_id: None,
                repository_label: None,
                failure: Some("no project repository".to_owned()),
            },
            "2026-09-29T12:00:00Z".to_owned(),
        );

        assert_eq!(kit.status, "failed");
        assert!(kit.materializations.is_empty());
    }

    #[test]
    fn a_reported_repository_is_bounded_and_printable() {
        assert_eq!(
            normalize_reported_label(" repo-a ", "repository_id").unwrap(),
            "repo-a"
        );
        assert!(normalize_reported_label("", "repository_id").is_err());
        assert!(
            normalize_reported_label(
                "a
b",
                "repository_id"
            )
            .is_err()
        );
        assert!(normalize_reported_label(&"a".repeat(201), "repository_id").is_err());
    }

    fn installation(
        scope: &str,
        version: &str,
        materializations: Vec<KitMaterialization>,
    ) -> KitInstallation {
        KitInstallation {
            kit_slug: "sdlc".to_owned(),
            version: version.to_owned(),
            source: "github".to_owned(),
            repository_url: "https://github.com/constructorfabric/studio-kit-sdlc".to_owned(),
            shelf_origin: None,
            install_mode: "copy".to_owned(),
            status: "installed".to_owned(),
            requested_by: "user-1".to_owned(),
            requested_at: "2026-09-01T00:00:00Z".to_owned(),
            scope: scope.to_owned(),
            installed_at: None,
            materializations,
            legacy_repository_id: None,
            failure_reason: None,
        }
    }

    fn row(repository_id: &str, version: &str, status: &str) -> KitMaterialization {
        KitMaterialization {
            repository_id: repository_id.to_owned(),
            repository_label: None,
            version: version.to_owned(),
            status: status.to_owned(),
            materialized_at: "2026-09-01T00:00:00Z".to_owned(),
            failure_reason: None,
        }
    }
}
