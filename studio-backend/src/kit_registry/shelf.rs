//! An organization's own kits (ADR-0068 §4 and phase 7): the `organization`
//! shelf of the library.
//!
//! An organization registers a kit source — a repository one of its own
//! connections reaches, a directory in it and a ref. Studio reads the kit's
//! manifest there ([`super::manifest`]: `kit.json`, else
//! `.cf-studio-kit.toml`), pins it to the newest commit that touched that
//! directory at the ref, checks it, and keeps the manifest as it was at that
//! commit on the organization's installed-kits document. Describing the kit
//! afterwards reads nothing; refreshing reads the ref again and re-pins.
//!
//! The shelf is the organization's alone: nobody else's catalogue lists it,
//! and its slugs may not shadow a built-in or official kit
//! ([`KIT_SLUG_TAKEN`]). The platform shelf (#1156) is the same shape, kept
//! on the platform root and offered to every organization; one slug is one
//! kit across both, so neither may add a slug the other has (also
//! [`KIT_SLUG_TAKEN`], naming the platform shelf or the organizations). Adding, refreshing and removing need the same
//! authority as installing (`kit.manage`); a kit the organization has
//! installed is not removed from its shelf ([`KIT_INSTALLED`]). Installing and
//! uninstalling go through the installer like any other kit's.

use std::sync::Arc;

use anyhow::anyhow;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::installed::{KitInstaller, PLATFORM_TENANT, Refusal, service_context};
use super::manifest::{
    CF_STUDIO_KIT_TOML, KIT_JSON, KitManifest, MANIFEST_FILES, read_cf_studio_kit, read_kit_json,
};
use super::service::{
    KitDescriptor, SHELF_ORGANIZATION, SHELF_PLATFORM, is_shelf_kit, normalize_version, now_rfc3339,
};

/// The `failed_precondition` kind for a shelf kit whose slug a built-in or
/// official kit already has, or a kit of the other shelf: the platform's,
/// for an organization's kit, or an organization's, for a platform kit.
pub const KIT_SLUG_TAKEN: &str = "KIT_SLUG_TAKEN";
/// The `failed_precondition` kind for removing from the shelf a kit the
/// organization has installed.
pub const KIT_INSTALLED: &str = "KIT_INSTALLED";
/// The `failed_precondition` kind for a shelf kit whose `editions` do not
/// name the deployment's edition (#1157): not added, not installed.
pub const KIT_NOT_IN_EDITION: &str = "KIT_NOT_IN_EDITION";

/// The refusal for a shelf kit `manifest` that does not run in this
/// deployment's edition, if it does not.
pub fn edition_refusal(manifest: &KitManifest) -> Option<Refusal> {
    (!crate::composition::edition_admits(&manifest.editions)).then(|| {
        Refusal::Precondition(
            "kit",
            format!(
                "`{}` runs in the editions {}, and this Studio is the `{}` edition",
                manifest.slug,
                manifest.editions.join(", "),
                crate::composition::edition()
            ),
            KIT_NOT_IN_EDITION,
        )
    })
}

/// The `failed_precondition` kind for a shelf kit whose `studio` range does
/// not admit this Studio's version (#1155, #1200): not added, not installed.
pub const KIT_STUDIO_INCOMPATIBLE: &str = "KIT_STUDIO_INCOMPATIBLE";

/// The refusal for a shelf kit `manifest` built for other Studio versions
/// than this one, if it was.
pub fn studio_refusal(manifest: &KitManifest) -> Option<Refusal> {
    studio_refusal_reason(manifest)
        .map(|why| Refusal::Precondition("kit", why, KIT_STUDIO_INCOMPATIBLE))
}

/// Why a kit `manifest` built for other Studio versions than this one does
/// not run here, if it was: what [`studio_refusal`] says, and what the shell
/// shows in its screens' place when the kit was installed before (#1200).
pub fn studio_refusal_reason(manifest: &KitManifest) -> Option<String> {
    let range = manifest.studio.as_deref()?;
    (!super::manifest::studio_admits(Some(range))).then(|| {
        format!(
            "`{}` is built for Studio {range}, and this Studio is {}: install a version of \
             the kit built for it",
            manifest.slug,
            super::manifest::STUDIO_VERSION
        )
    })
}

/// The `failed_precondition` kind for an organization's shelf kit that
/// brings code of its own to run: `run_gears`, a `wasm` function or
/// `services` (ADR-0077 Amendment 1). Only a platform shelf kit or a built-in
/// kit runs code; an organization's kit brings screens, a model, MCP tools
/// and declarative parts.
pub const KIT_RUN_GEARS_NOT_ALLOWED: &str = "KIT_RUN_GEARS_NOT_ALLOWED";
/// The `failed_precondition` kind for a platform shelf kit whose
/// `run_gears` names a gear another kit already runs: a gear's name is its
/// identity in Studio's directory, one name one kit.
pub const KIT_GEAR_TAKEN: &str = "KIT_GEAR_TAKEN";

/// The refusal for a kit of `shelf` whose `manifest` brings code of its own
/// to run where it may not: on an organization's shelf, any
/// ([`super::manifest::own_code`]).
pub fn own_code_refusal(shelf: &str, manifest: &KitManifest) -> Option<Refusal> {
    if shelf != SHELF_ORGANIZATION {
        return None;
    }
    let code = super::manifest::own_code(manifest);
    (!code.is_empty()).then(|| {
        Refusal::Precondition(
            "kit",
            format!(
                "`{}` brings code of its own to run ({}): only a platform shelf kit or a \
                 built-in kit runs code; an organization's kit brings screens, a model, MCP \
                 tools and declarative parts",
                manifest.slug,
                code.join(", ")
            ),
            KIT_RUN_GEARS_NOT_ALLOWED,
        )
    })
}

/// Why a shelf kit `manifest` does not run in this deployment: another
/// edition, or another Studio version. `None` when it runs.
pub fn deployment_refusal(manifest: &KitManifest) -> Option<Refusal> {
    edition_refusal(manifest).or_else(|| studio_refusal(manifest))
}

/// One kit on an organization's shelf, as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfKit {
    /// Its catalogue entry: shelf `organization`, `default_version` the pinned
    /// commit, `manifest_path` the file it was read from.
    pub kit: KitDescriptor,
    pub origin: KitOrigin,
    /// The manifest at the pinned commit.
    pub manifest: KitManifest,
}

/// Where a shelf kit came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitOrigin {
    pub connection_id: Uuid,
    pub provider: String,
    /// `owner/name`.
    pub repository: String,
    /// The kit's directory in the repository; empty for its root.
    pub path: String,
    /// The ref it follows; `None` is the default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    /// The commit it is pinned to.
    pub commit: String,
    /// [`KIT_JSON`] or [`CF_STUDIO_KIT_TOML`].
    pub manifest_file: String,
    pub added_by: String,
    pub added_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed_at: Option<String>,
}

/// What a caller names to add a kit: where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInput {
    pub connection_id: Uuid,
    pub repository: String,
    pub path: String,
    pub git_ref: Option<String>,
    /// Which kit of a multi-kit `.cf-studio-kit.toml`.
    pub slug: Option<String>,
}

/// A manifest read from a repository, at the commit it was pinned to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    pub provider: String,
    pub commit: String,
    /// [`KIT_JSON`] or [`CF_STUDIO_KIT_TOML`].
    pub file: &'static str,
    pub body: String,
    /// A web address of the repository, when the provider has a known one.
    pub repository_url: String,
}

/// Reads a kit's manifest through one of the organization's connections.
#[async_trait]
pub trait KitSourceReader: Send + Sync {
    /// Pin `input` to a commit and read its manifest there, as `ctx` acting
    /// in `org`.
    async fn fetch(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        input: &SourceInput,
    ) -> Result<Fetched, Refusal>;

    /// One file of the kit's repository at the commit `origin` is pinned to
    /// (`path` from the repository's root), text or not: a built bundle's
    /// chunk ([`super::shelf_bundles`]). `None` when there is no such file.
    async fn read_file(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        origin: &KitOrigin,
        path: &str,
    ) -> Result<Option<Vec<u8>>, Refusal> {
        let _ = (ctx, org, origin, path);
        Err(Refusal::Internal(anyhow!(
            "this reader cannot read a kit's files"
        )))
    }

    /// Every file of a repository at a commit, `(path, size)`, for the kit
    /// archive's directories ([`super::archive`]). As `ctx` acting in `org`.
    async fn list_at(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        at: &RepoAt,
    ) -> Result<Vec<(String, Option<i64>)>, Refusal> {
        let _ = (ctx, org, at);
        Err(Refusal::Internal(anyhow!(
            "this reader cannot list a repository"
        )))
    }

    /// One file of a repository at a commit, for the kit archive; `None`
    /// when there is no such file.
    async fn read_at(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        at: &RepoAt,
        path: &str,
    ) -> Result<Option<Vec<u8>>, Refusal> {
        let _ = (ctx, org, at, path);
        Err(Refusal::Internal(anyhow!(
            "this reader cannot read a kit's files"
        )))
    }
}

/// A repository at one commit, as the kit archive reads a kit's files: an
/// organization's kit through the connection its shelf names, an official
/// kit through the first connection of the provider the organization has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoAt {
    /// `None`: the organization's first connection of `provider`.
    pub connection_id: Option<Uuid>,
    pub provider: String,
    /// `owner/name`.
    pub repository: String,
    pub commit: String,
}

impl From<&KitOrigin> for RepoAt {
    fn from(o: &KitOrigin) -> Self {
        Self {
            connection_id: Some(o.connection_id),
            provider: o.provider.clone(),
            repository: o.repository.clone(),
            commit: o.commit.clone(),
        }
    }
}

/// `owner/name` of a GitHub repository's web address
/// (`https://github.com/owner/name`, `.git` or not).
pub fn github_repository(url: &str) -> Option<String> {
    let rest = url
        .trim()
        .strip_prefix("https://github.com/")?
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let parts: Vec<&str> = rest.split('/').collect();
    let ok = parts.len() == 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        });
    ok.then(|| rest.to_owned())
}

/// No connector in this assembly: every source is unreadable.
pub struct NoReader;

#[async_trait]
impl KitSourceReader for NoReader {
    async fn fetch(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &SourceInput,
    ) -> Result<Fetched, Refusal> {
        Err(Refusal::Internal(anyhow!(
            "studio-connector is not running here, so no repository can be read"
        )))
    }
}

/// Check what a caller named, before anything is read.
pub fn normalize_input(mut input: SourceInput) -> Result<SourceInput, Refusal> {
    let repository = input.repository.trim().trim_matches('/').to_owned();
    let parts: Vec<&str> = repository.split('/').collect();
    let well_formed = parts.len() >= 2
        && repository.len() <= 200
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        });
    if !well_formed {
        return Err(Refusal::Invalid(format!(
            "`repository` is `owner/name`, not `{}`",
            input.repository
        )));
    }
    let path = input.path.trim().trim_matches('/').to_owned();
    if path.len() > 200
        || path.split('/').any(|p| p == ".." || p == ".")
        || path.chars().any(|c| c.is_control() || c == '\\')
    {
        return Err(Refusal::Invalid(format!(
            "`path` is a directory of the repository, not `{}`",
            input.path
        )));
    }
    let git_ref = match input
        .git_ref
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        Some(r) => Some(normalize_version(r).map_err(|e| Refusal::Invalid(format!("`ref`: {e}")))?),
        None => None,
    };
    input.repository = repository;
    input.path = path;
    input.git_ref = git_ref;
    input.slug = input
        .slug
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    Ok(input)
}

/// A shelf kit and what it brings, as the library describes a kit.
pub fn detail(kit: &ShelfKit) -> super::contents::KitDetail {
    super::contents::KitDetail {
        kit: kit.kit.clone(),
        contents: super::manifest::contents_of(&kit.manifest),
        manifest: Some(if kit.origin.manifest_file == KIT_JSON {
            super::contents::MANIFEST_KIT_JSON
        } else {
            super::contents::MANIFEST_CF_STUDIO_KIT
        }),
    }
}

/// The kit of `shelf` ([`SHELF_ORGANIZATION`] or [`SHELF_PLATFORM`]) a
/// fetched manifest makes: read, checked, its catalogue entry built. `taken`
/// answers the refusal for a slug something else already has, `None` when
/// it is free.
pub fn shelf_kit_on(
    shelf: &str,
    input: &SourceInput,
    fetched: Fetched,
    by: String,
    at: String,
    taken: &dyn Fn(&str) -> Option<Refusal>,
) -> Result<ShelfKit, Refusal> {
    let manifest = match fetched.file {
        KIT_JSON => read_kit_json(&fetched.body),
        _ => read_cf_studio_kit(&fetched.body, input.slug.as_deref()),
    }
    .map_err(Refusal::Invalid)?;
    if let Some(want) = &input.slug
        && *want != manifest.slug
    {
        return Err(Refusal::Invalid(format!(
            "the manifest describes `{}`, not `{want}`",
            manifest.slug
        )));
    }
    if let Some(refusal) = own_code_refusal(shelf, &manifest) {
        return Err(refusal);
    }
    if let Some(refusal) = taken(&manifest.slug) {
        return Err(refusal);
    }
    if let Some(refusal) = deployment_refusal(&manifest) {
        return Err(refusal);
    }
    // One type, tool or write route, one kit (ADR-0071 §1): what a built-in
    // kit claims, the core's types and the shell's tools are not a shelf
    // kit's to claim.
    if let Some(why) = super::claims::Claims::builtin().conflict_with(&manifest) {
        return Err(Refusal::ModelConflict(format!(
            "`{}` claims what is not its own: {why}",
            manifest.slug
        )));
    }
    let commit = normalize_version(&fetched.commit)
        .map_err(|e| Refusal::Internal(anyhow!("the pinned commit: {e}")))?;
    let manifest_path = if input.path.is_empty() {
        fetched.file.to_owned()
    } else {
        format!("{}/{}", input.path, fetched.file)
    };
    let levels = if manifest.levels.is_empty() {
        vec!["organization".to_owned()]
    } else {
        manifest.levels.clone()
    };
    Ok(ShelfKit {
        kit: KitDescriptor {
            slug: manifest.slug.clone(),
            name: manifest.name.trim().to_owned(),
            description: manifest.description.clone(),
            publisher: manifest.publisher.clone(),
            visibility: if shelf == SHELF_PLATFORM {
                "public".to_owned()
            } else {
                "private".to_owned()
            },
            source: fetched.provider.clone(),
            repository_url: fetched.repository_url,
            default_version: commit.clone(),
            manifest_path,
            shelf: shelf.to_owned(),
            levels,
            icon: manifest.icon.clone(),
            category: manifest.category.clone(),
        },
        origin: KitOrigin {
            connection_id: input.connection_id,
            provider: fetched.provider,
            repository: input.repository.clone(),
            path: input.path.clone(),
            git_ref: input.git_ref.clone(),
            commit,
            manifest_file: fetched.file.to_owned(),
            added_by: by,
            added_at: at,
            refreshed_at: None,
        },
        manifest,
    })
}

impl KitInstaller {
    /// The organization `tenant` belongs to's shelf. The caller has been
    /// shown to reach it.
    pub async fn shelf(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> Result<Vec<ShelfKit>, Refusal> {
        let org = self.store().organization_of(ctx, tenant).await;
        if org == PLATFORM_TENANT {
            return Ok(Vec::new());
        }
        Ok(self.store().read(&service_context(org)?, org).await?.shelf)
    }

    /// The platform's shelf (#1156): kits a platform administrator added
    /// from a repository for every organization. Every signed-in person may
    /// list it, as the shared library.
    pub async fn platform_shelf(&self) -> Result<Vec<ShelfKit>, Refusal> {
        Ok(self
            .store()
            .read(&service_context(PLATFORM_TENANT)?, PLATFORM_TENANT)
            .await?
            .shelf)
    }

    /// The organization whose shelf `tenant` reads: what a shelf kit's
    /// bundle grant names ([`super::bundles::KitBundles::org_grant`]).
    pub async fn shelf_organization(&self, ctx: &SecurityContext, tenant: Uuid) -> Uuid {
        self.store().organization_of(ctx, tenant).await
    }

    /// One kit of `org`'s shelf.
    pub async fn shelf_kit(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        slug: &str,
    ) -> Result<Option<ShelfKit>, Refusal> {
        Ok(self
            .shelf(ctx, tenant)
            .await?
            .into_iter()
            .find(|k| k.kit.slug == slug))
    }

    /// One kit of the platform's shelf.
    pub async fn platform_shelf_kit(&self, slug: &str) -> Result<Option<ShelfKit>, Refusal> {
        Ok(self
            .platform_shelf()
            .await?
            .into_iter()
            .find(|k| k.kit.slug == slug))
    }

    /// Read a source without keeping it: what adding it would add.
    pub async fn preview_shelf_kit(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        input: SourceInput,
    ) -> Result<ShelfKit, Refusal> {
        let org = self.require_shelf_admin(ctx, tenant).await?;
        self.preview_on(ctx, org, input).await
    }

    /// Read a source and put its kit on the organization's shelf, replacing
    /// a kit of the same slug.
    pub async fn add_shelf_kit(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        input: SourceInput,
    ) -> Result<ShelfKit, Refusal> {
        let org = self.require_shelf_admin(ctx, tenant).await?;
        self.add_on(ctx, org, input).await
    }

    /// Read a shelf kit's source again at its ref and re-pin it. An
    /// organization that installed it keeps the version it installed until it
    /// installs it again.
    pub async fn refresh_shelf_kit(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        slug: &str,
    ) -> Result<ShelfKit, Refusal> {
        let org = self.require_shelf_admin(ctx, tenant).await?;
        let Some(old) = self.shelf_kit(ctx, org, slug).await? else {
            return Err(Refusal::NotFound(
                slug.to_owned(),
                "the organization's shelf has no such kit".into(),
            ));
        };
        self.refresh_on(ctx, org, old).await
    }

    /// Take a kit off the organization's shelf. Refused while the
    /// organization has it installed.
    pub async fn remove_shelf_kit(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        slug: &str,
    ) -> Result<(), Refusal> {
        let org = self.require_shelf_admin(ctx, tenant).await?;
        self.remove_from(org, slug).await
    }

    /// The platform shelf's preview: what adding a source would add, read
    /// through a connection the platform root holds. Platform administrators.
    pub async fn preview_platform_shelf_kit(
        &self,
        ctx: &SecurityContext,
        input: SourceInput,
    ) -> Result<ShelfKit, Refusal> {
        self.require_platform_admin(ctx).await?;
        self.preview_on(ctx, PLATFORM_TENANT, input).await
    }

    /// Put a kit on the platform's shelf, replacing one of the same slug.
    pub async fn add_platform_shelf_kit(
        &self,
        ctx: &SecurityContext,
        input: SourceInput,
    ) -> Result<ShelfKit, Refusal> {
        self.require_platform_admin(ctx).await?;
        self.add_on(ctx, PLATFORM_TENANT, input).await
    }

    /// [`Self::add_platform_shelf_kit`] as the gear itself, for the sources
    /// the deployment names (`STUDIO_KIT_PLATFORM_SOURCES`,
    /// [`super::platform_sources`]). No person is checked: nothing a request
    /// reaches calls this.
    pub(super) async fn add_platform_shelf_kit_as_gear(
        &self,
        input: SourceInput,
    ) -> Result<ShelfKit, Refusal> {
        let ctx = service_context(PLATFORM_TENANT)?;
        self.add_on(&ctx, PLATFORM_TENANT, input).await
    }

    /// Re-pin a platform shelf kit at its ref. Installations keep the
    /// version they installed.
    pub async fn refresh_platform_shelf_kit(
        &self,
        ctx: &SecurityContext,
        slug: &str,
    ) -> Result<ShelfKit, Refusal> {
        self.require_platform_admin(ctx).await?;
        let Some(old) = self.platform_shelf_kit(slug).await? else {
            return Err(Refusal::NotFound(
                slug.to_owned(),
                "the platform's shelf has no such kit".into(),
            ));
        };
        self.refresh_on(ctx, PLATFORM_TENANT, old).await
    }

    /// Take a kit off the platform's shelf: refused while it is a base kit.
    /// Organizations that installed it keep it at the version they installed
    /// (its manifest stays among the shelf's kept versions); nobody new is
    /// offered it.
    pub async fn remove_platform_shelf_kit(
        &self,
        ctx: &SecurityContext,
        slug: &str,
    ) -> Result<(), Refusal> {
        self.require_platform_admin(ctx).await?;
        self.remove_from(PLATFORM_TENANT, slug).await
    }

    async fn preview_on(
        &self,
        ctx: &SecurityContext,
        holder: Uuid,
        input: SourceInput,
    ) -> Result<ShelfKit, Refusal> {
        let input = normalize_input(input)?;
        self.read_source(
            ctx,
            holder,
            &input,
            ctx.subject_id().to_string(),
            now_rfc3339()?,
            true,
        )
        .await
    }

    async fn add_on(
        &self,
        ctx: &SecurityContext,
        holder: Uuid,
        input: SourceInput,
    ) -> Result<ShelfKit, Refusal> {
        let kit = self.preview_on(ctx, holder, input).await?;
        self.put_on_shelf(holder, kit.clone()).await?;
        Ok(kit)
    }

    async fn refresh_on(
        &self,
        ctx: &SecurityContext,
        holder: Uuid,
        old: ShelfKit,
    ) -> Result<ShelfKit, Refusal> {
        let input = SourceInput {
            connection_id: old.origin.connection_id,
            repository: old.origin.repository.clone(),
            path: old.origin.path.clone(),
            git_ref: old.origin.git_ref.clone(),
            slug: Some(old.kit.slug.clone()),
        };
        let mut kit = self
            .read_source(
                ctx,
                holder,
                &input,
                old.origin.added_by.clone(),
                old.origin.added_at.clone(),
                // The kit holds its slug already: a refresh re-pins it.
                false,
            )
            .await?;
        kit.origin.refreshed_at = Some(now_rfc3339()?);
        self.put_on_shelf(holder, kit.clone()).await?;
        Ok(kit)
    }

    async fn remove_from(&self, holder: Uuid, slug: &str) -> Result<(), Refusal> {
        let slug = slug.trim().to_ascii_lowercase();
        let whose = if holder == PLATFORM_TENANT {
            "the platform's"
        } else {
            "the organization's"
        };
        self.store()
            .update(holder, &mut |doc| {
                if doc.kits.iter().any(|k| k.kit_slug == slug) {
                    return Err(Refusal::KitInstalled(slug.clone()));
                }
                let Some(at) = doc.shelf.iter().position(|k| k.kit.slug == slug) else {
                    return Err(Refusal::NotFound(
                        slug.clone(),
                        format!("{whose} shelf has no such kit"),
                    ));
                };
                let gone = doc.shelf.remove(at);
                if holder == PLATFORM_TENANT {
                    // Organizations elsewhere may have installed it: their
                    // installations keep reading its manifest and bundles.
                    keep_version(doc, gone);
                } else {
                    doc.shelf_versions.retain(|k| k.kit.slug != slug);
                }
                Ok(None)
            })
            .await?;
        Ok(())
    }

    async fn put_on_shelf(&self, holder: Uuid, kit: ShelfKit) -> Result<(), Refusal> {
        self.store()
            .update(holder, &mut |doc| {
                // Refreshing the shelf does not upgrade its installations. Keep
                // their pinned manifests, including Inbox sources and overlays.
                // The platform's installations are in every organization's
                // document, so the platform keeps every version it replaces.
                if let Some(old) = doc.shelf.iter().find(|k| {
                    k.kit.slug == kit.kit.slug && k.kit.default_version != kit.kit.default_version
                }) {
                    let old = old.clone();
                    if holder == PLATFORM_TENANT
                        || doc.kits.iter().any(|k| {
                            k.kit_slug == old.kit.slug && k.version == old.kit.default_version
                        })
                    {
                        keep_version(doc, old);
                    }
                }
                doc.shelf.retain(|k| k.kit.slug != kit.kit.slug);
                doc.shelf.push(kit.clone());
                doc.shelf.sort_by(|a, b| a.kit.slug.cmp(&b.kit.slug));
                Ok(None)
            })
            .await?;
        Ok(())
    }

    /// The manifest at the installed commit, even after a shelf refresh.
    pub(super) async fn pinned_manifest(
        &self,
        org: Uuid,
        slug: &str,
        version: &str,
    ) -> Result<Option<KitManifest>, Refusal> {
        Ok(self
            .shelf_kit_at(org, slug, version)
            .await?
            .map(|k| k.manifest))
    }

    /// `org`'s shelf kit `slug` at `version` (its pinned commit): the
    /// organization's shelf's current one or one kept for an installation
    /// after a refresh, else the platform's.
    pub(super) async fn shelf_kit_at(
        &self,
        org: Uuid,
        slug: &str,
        version: &str,
    ) -> Result<Option<ShelfKit>, Refusal> {
        Ok(self
            .shelf_kit_held_at(org, slug, version)
            .await?
            .map(|(_, kit)| kit))
    }

    /// As [`Self::shelf_kit_at`], with the tenant whose shelf holds it: the
    /// one whose connection reads its files.
    pub(super) async fn shelf_kit_held_at(
        &self,
        org: Uuid,
        slug: &str,
        version: &str,
    ) -> Result<Option<(Uuid, ShelfKit)>, Refusal> {
        let find = |doc: super::installed::InstalledDocument| {
            doc.shelf
                .into_iter()
                .chain(doc.shelf_versions)
                .find(|k| k.kit.slug == slug && k.kit.default_version == version)
        };
        if org != PLATFORM_TENANT && !org.is_nil() {
            let doc = self.store().read(&service_context(org)?, org).await?;
            if let Some(kit) = find(doc) {
                return Ok(Some((org, kit)));
            }
        }
        let root = self
            .store()
            .read(&service_context(PLATFORM_TENANT)?, PLATFORM_TENANT)
            .await?;
        Ok(find(root).map(|kit| (PLATFORM_TENANT, kit)))
    }

    /// Refuse installing a shelf kit whose manifest at `version` does not
    /// run in this deployment's edition (#1157). Every other kit passes: a
    /// built-in kit is governed by the composition switch.
    pub(super) async fn check_edition(
        &self,
        org: Uuid,
        kit: &KitDescriptor,
        version: &str,
    ) -> Result<(), Refusal> {
        if !is_shelf_kit(&kit.shelf) {
            return Ok(());
        }
        match self.pinned_manifest(org, &kit.slug, version).await? {
            Some(manifest) => deployment_refusal(&manifest).map_or(Ok(()), Err),
            None => Ok(()),
        }
    }

    /// Read `input` and make the kit `holder`'s shelf would keep. Its slug is
    /// checked against the library, and, when `adding` (a preview or an
    /// addition, never a refresh), against the other shelves (#1156): an organization's kit does not take a slug the
    /// platform shelf offers, and a platform shelf kit does not take one an
    /// organization's own shelf has, where that kit would shadow it.
    async fn read_source(
        &self,
        ctx: &SecurityContext,
        holder: Uuid,
        input: &SourceInput,
        by: String,
        at: String,
        adding: bool,
    ) -> Result<ShelfKit, Refusal> {
        let fetched = self.reader().fetch(ctx, holder, input).await?;
        let library = self.library();
        let (shelf, platform, organizations) = if holder == PLATFORM_TENANT {
            let organizations = if adding {
                self.organization_shelf_slugs().await?
            } else {
                Vec::new()
            };
            (SHELF_PLATFORM, Vec::new(), organizations)
        } else {
            // A refresh keeps the slug the kit already has, so a clash that
            // predates the rule does not stop its pin moving.
            let platform = if adding {
                self.platform_shelf().await?
            } else {
                Vec::new()
            };
            (SHELF_ORGANIZATION, platform, Vec::new())
        };
        let kit = shelf_kit_on(shelf, input, fetched, by, at, &|slug: &str| {
            if library.iter().any(|k| k.slug == slug) {
                return Some(Refusal::SlugTaken(slug.to_owned()));
            }
            if platform.iter().any(|k| k.kit.slug == slug) {
                return Some(Refusal::SlugOnPlatformShelf(slug.to_owned()));
            }
            let clashing: Vec<Uuid> = organizations
                .iter()
                .filter(|(_, slugs)| slugs.iter().any(|s| s == slug))
                .map(|(org, _)| *org)
                .collect();
            (!clashing.is_empty()).then(|| Refusal::SlugOnOrganizationShelves {
                slug: slug.to_owned(),
                organizations: clashing,
            })
        })?;
        // One gear name, one kit, across the platform's shelf and the
        // built-in kits; only those run gears.
        if holder == PLATFORM_TENANT && !kit.manifest.run_gears.is_empty() {
            let platform_kits = self.platform_shelf().await?;
            let others = platform_kits
                .iter()
                .map(|k| &k.manifest)
                .chain(super::manifest::builtin_manifests_ref());
            if let Some((gear, by)) = super::manifest::run_gear_taken(&kit.manifest, others) {
                return Err(Refusal::Precondition(
                    "kit",
                    format!(
                        "`{gear}` is a gear the kit `{by}` already runs: a gear's name is its \
                         identity in Studio's directory, so `{}` names its gear otherwise",
                        kit.manifest.slug
                    ),
                    KIT_GEAR_TAKEN,
                ));
            }
        }
        Ok(kit)
    }

    /// Every organization and the slugs on its own shelf. Read once per
    /// platform shelf addition, a platform administrator's rare act; an
    /// organization that cannot be read stops the addition rather than let a
    /// clash through.
    async fn organization_shelf_slugs(&self) -> Result<Vec<(Uuid, Vec<String>)>, Refusal> {
        let mut out = Vec::new();
        for org in self.store().organizations().await? {
            if org == PLATFORM_TENANT || org.is_nil() {
                continue;
            }
            let doc = self.store().read(&service_context(org)?, org).await?;
            if !doc.shelf.is_empty() {
                out.push((org, doc.shelf.into_iter().map(|k| k.kit.slug).collect()));
            }
        }
        Ok(out)
    }

    /// The organization `tenant` is, when the caller may manage its kits.
    async fn require_shelf_admin(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> Result<Uuid, Refusal> {
        self.require_org_admin_pub(ctx, tenant).await
    }
}

/// Keep `kit` among the shelf's versions an installation may still use,
/// once.
fn keep_version(doc: &mut super::installed::InstalledDocument, kit: ShelfKit) {
    if !doc
        .shelf_versions
        .iter()
        .any(|k| k.kit.slug == kit.kit.slug && k.kit.default_version == kit.kit.default_version)
    {
        doc.shelf_versions.push(kit);
    }
}

/// Reads a source through the connector service.
pub struct ConnectorSourceReader(pub crate::connectors::sdk::Connectors);

impl ConnectorSourceReader {
    /// The connector service and the provider of `connection_id`, when it
    /// is a connection the organization `org` holds and shares: an
    /// organization's kit is read through nothing else.
    async fn organization_connection(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        connection_id: Uuid,
    ) -> Result<(Arc<crate::connectors::sdk::ConnectorService>, String), Refusal> {
        use crate::connectors::sdk::holder_of_row;
        let service = self.0.get().ok_or_else(|| {
            Refusal::Internal(anyhow!(
                "studio-connector is not running here, so no repository can be read"
            ))
        })?;
        let Some((found, connection)) = service.nearest_by_id(ctx, org, connection_id).await else {
            return Err(Refusal::Invalid(format!(
                "the organization has no connection {connection_id}"
            )));
        };
        let holder = holder_of_row(&connection, found);
        if holder != org {
            return Err(Refusal::Invalid(format!(
                "connection {connection_id} is held by {holder}, not by the organization: an \
                 organization's kit is read through one of its own connections"
            )));
        }
        if connection.scope.trim().eq_ignore_ascii_case("personal") {
            return Err(Refusal::Invalid(format!(
                "connection {connection_id} is personal: an organization's kit is read through \
                 a connection the organization shares"
            )));
        }
        Ok((service, connection.provider))
    }

    /// The repository `at` names, at its commit: through the organization's
    /// own connection when one is named, else its first of the provider.
    async fn open_at(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        at: &RepoAt,
    ) -> Result<crate::connectors::sdk::Repository, Refusal> {
        use crate::connectors::sdk::Repository;
        let (service, provider) = match at.connection_id {
            Some(id) => self.organization_connection(ctx, org, id).await?,
            None => (
                self.0.get().ok_or_else(|| {
                    Refusal::Internal(anyhow!(
                        "studio-connector is not running here, so no repository can be read"
                    ))
                })?,
                at.provider.clone(),
            ),
        };
        Repository::open(
            &service,
            ctx,
            org,
            at.connection_id,
            &provider,
            &at.repository,
            Some(&at.commit),
        )
        .await
        .map_err(Refusal::Internal)
    }
}

#[async_trait]
impl KitSourceReader for ConnectorSourceReader {
    async fn read_file(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        origin: &KitOrigin,
        path: &str,
    ) -> Result<Option<Vec<u8>>, Refusal> {
        use crate::connectors::sdk::Repository;
        let (service, provider) = self
            .organization_connection(ctx, org, origin.connection_id)
            .await?;
        let at_commit = Repository::open(
            &service,
            ctx,
            org,
            Some(origin.connection_id),
            &provider,
            &origin.repository,
            Some(&origin.commit),
        )
        .await
        .map_err(Refusal::Internal)?;
        at_commit.read_bytes(path).await.map_err(Refusal::Internal)
    }

    async fn list_at(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        at: &RepoAt,
    ) -> Result<Vec<(String, Option<i64>)>, Refusal> {
        let repo = self.open_at(ctx, org, at).await?;
        let tree = repo.tree().await.map_err(Refusal::Internal)?;
        if tree.truncated {
            tracing::warn!(repository = %at.repository, "studio-kits: the provider cut a repository's file list short");
        }
        Ok(tree
            .files
            .into_iter()
            .filter(|f| !f.is_dir)
            .map(|f| (f.path, f.size))
            .collect())
    }

    async fn read_at(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        at: &RepoAt,
        path: &str,
    ) -> Result<Option<Vec<u8>>, Refusal> {
        let repo = self.open_at(ctx, org, at).await?;
        repo.read_bytes(path).await.map_err(Refusal::Internal)
    }

    async fn fetch(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        input: &SourceInput,
    ) -> Result<Fetched, Refusal> {
        use crate::connectors::sdk::Repository;
        let (service, provider) = self
            .organization_connection(ctx, org, input.connection_id)
            .await?;
        let holder = org;
        let unreadable = |e: anyhow::Error| {
            Refusal::Invalid(format!(
                "{} cannot be read through connection {}: {e:#}",
                input.repository, input.connection_id
            ))
        };
        let at_ref = Repository::open(
            &service,
            ctx,
            holder,
            Some(input.connection_id),
            &provider,
            &input.repository,
            input.git_ref.as_deref(),
        )
        .await
        .map_err(unreadable)?;
        // The pin: the newest commit that touched the kit's directory at the
        // ref. The directory reads the same there as at the ref.
        let commit = match at_ref.history(&input.path, 1).await {
            Ok(commits) if !commits.is_empty() => commits[0].sha.clone(),
            _ => {
                let branch = match input.git_ref.as_deref() {
                    Some(r) => r.to_owned(),
                    None => at_ref.default_branch().await.map_err(unreadable)?,
                };
                if branch.len() == 40 && branch.chars().all(|c| c.is_ascii_hexdigit()) {
                    branch
                } else {
                    at_ref
                        .head_of(&branch)
                        .await
                        .map_err(unreadable)?
                        .ok_or_else(|| {
                            Refusal::Invalid(format!(
                                "{} has no branch `{branch}` (a tag or a commit is named by \
                                 the commit it points at)",
                                input.repository
                            ))
                        })?
                }
            }
        };
        let pinned = Repository::open(
            &service,
            ctx,
            holder,
            Some(input.connection_id),
            &provider,
            &input.repository,
            Some(&commit),
        )
        .await
        .map_err(unreadable)?;
        for file in MANIFEST_FILES {
            let path = if input.path.is_empty() {
                file.to_owned()
            } else {
                format!("{}/{file}", input.path)
            };
            if let Some(found) = pinned.read_file(&path).await.map_err(unreadable)? {
                let repository_url = if provider == "github" {
                    format!("https://github.com/{}", input.repository)
                } else {
                    String::new()
                };
                return Ok(Fetched {
                    provider: provider.clone(),
                    commit,
                    file,
                    body: found.text,
                    repository_url,
                });
            }
        }
        Err(Refusal::Invalid(format!(
            "{}/{} has neither {KIT_JSON} nor {CF_STUDIO_KIT_TOML} at {commit}",
            input.repository, input.path
        )))
    }
}

/// The reader this assembly has.
pub fn reader(hub: Arc<toolkit::client_hub::ClientHub>) -> Arc<dyn KitSourceReader> {
    Arc::new(ConnectorSourceReader(
        crate::connectors::sdk::Connectors::new(hub),
    ))
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
