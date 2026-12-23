use std::sync::Arc;

use axum::{Extension, Router, extract::Path, extract::Query};
use studio_kit_ports::runtime_api::{KIT_GEAR_UNVERIFIED, KitGearCheck, Served};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::bundles::{KitBundles, KitMfeManifest};
use super::contents::{KitDetail, KitNamed};
use super::installed::{
    BASE_KIT, InstalledKit, KIT_REQUIRED_BY, KIT_REQUIRED_BY_EDITION, KIT_REQUIRES_KIT,
    KitInstaller, NOT_A_PROJECT_KIT, ORGANIZATION_KIT, Refusal,
};
use super::models::{KIT_MODEL_CONFLICT, MODEL_KIT_NOT_FOR_PROJECT};
use super::service::{
    KitDescriptor, KitInstallation, KitMaterialization, KitRegistryService, ProjectRepository,
};
use super::shelf::{KIT_INSTALLED, KIT_SLUG_TAKEN};
use crate::org_scope::{OrgAccess, OrgCtx};
use crate::pagination::{PageQuery, page_of};

#[resource_error(gts_id!("cf.studio.kits.registry.v1~"))]
pub struct KitRegistryError;

pub(super) struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitDto {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub publisher: String,
    pub visibility: String,
    pub source: String,
    pub repository_url: String,
    pub default_version: String,
    pub manifest_path: String,
    /// The library shelf: `builtin` (shipped in Studio's image; no
    /// repository, so `repository_url` is empty and `source` is `builtin`),
    /// `official` (Constructor's kits in their own repositories) or
    /// `organization` (an organization's own).
    pub shelf: String,
    /// The levels the kit may be installed on: `platform`, `organization`, `workspace`,
    /// `project`.
    pub levels: Vec<String>,
    /// The kit's icon as its manifest names it: `lucide:<name>`, or an SVG in
    /// one of its bundles, `mfe/<package>/<file>.svg`. Null when it names none.
    pub icon: Option<String>,
    /// Where a bundled `icon` is served: the kit bundle route, carrying the
    /// grant that lets it answer. Null for a lucide icon, for none, and for
    /// an organization's kit read without its organization.
    pub icon_url: Option<String>,
    /// The section of the kit library it is shown under, as its manifest
    /// names it: `planning`, `product`, `delivery`, `research`, `reporting`
    /// or `studio`. Null for a kit that names none, shown under `other`.
    pub category: Option<String>,
    /// The kit's type, computed from what it brings (ADR-0068 §8): `runtime`
    /// (its own code runs in Studio: micro-frontend bundles loaded at run
    /// time, WebAssembly or agent functions, a kit service), `gears` (built on
    /// Studio's gears: its screens are Studio's own and its data the gears'),
    /// `model` (types and rules only, no code) or `material` (files `cfs`
    /// writes into a project's checkout only). The strongest of `brings`.
    pub kind: String,
    /// Every tier the kit brings, strongest first (`runtime`, `gears`,
    /// `model`, `material`); never empty.
    pub brings: Vec<String>,
    /// Whether this deployment runs the kit (ADR-0079 §5). A kit linked into
    /// Studio that the deployment's composition switched off is `false`: its
    /// gears start nothing and its routes answer `KIT_NOT_INSTALLED`, so it
    /// cannot be used or installed here. Every other kit is `true`.
    pub available_in_deployment: bool,
    /// The edition this deployment runs, when it cannot run without the kit
    /// (#1222, `editions/<edition>.json`): such a kit is not uninstalled
    /// (`KIT_REQUIRED_BY_EDITION`). Null for every other kit.
    pub required_by_edition: Option<String>,
}

/// A catalogue entry for a caller in `org`, with where its bundled icon is
/// served and its type, from what it brings.
fn kit_dto(detail: &KitDetail, bundles: &KitBundles, org: Option<Uuid>) -> KitDto {
    let url = bundles.icon_url(&detail.kit, org);
    let mut dto: KitDto = detail.kit.clone().into();
    dto.icon_url = url;
    set_kind(&mut dto, detail);
    dto
}

fn set_kind(dto: &mut KitDto, detail: &KitDetail) {
    let kind = super::kind::kind_of(detail);
    dto.kind = kind.kind.to_owned();
    dto.brings = kind.brings.iter().map(|b| (*b).to_owned()).collect();
}

/// A kit described for a caller in `org`, its MCP tools with their
/// descriptions from the MCP registry.
fn detail_dto(mut detail: KitDetail, bundles: &KitBundles, org: Option<Uuid>) -> KitDetailDto {
    super::archive::with_tool_descriptions(&mut detail.contents);
    let url = bundles.icon_url(&detail.kit, org);
    let mut dto: KitDetailDto = detail.into();
    dto.kit.icon_url = url;
    dto
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitListDto {
    pub items: Vec<KitDto>,
    /// Kits in the catalogue across every page, so a caller can show "N of M" and
    /// knows a next page exists exactly when `offset + items.len() < total`.
    pub total: u32,
    /// With `include=contents`: what each kit of `items` brings, in the same
    /// order, as `GET /catalog/{kit_slug}` answers it, so a list showing
    /// every kit's contents needs no request per kit. Null otherwise.
    pub details: Option<Vec<KitDetailDto>>,
}

/// A screen a kit brings (ADR-0068 §2).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitScreenDto {
    /// `tab` (on a level's tab bar) or `section` (inside another screen).
    pub kind: String,
    /// The level it shows on: `platform`, `organization`, `workspace` or `project`.
    pub level: String,
    pub label: String,
    /// The portal route; null when the screen is not in the portal yet.
    pub route: Option<String>,
    /// For a section, the slot of the screen it goes in; null for a tab.
    pub slot: Option<String>,
    /// Domain types another kit brings that the screen shows (`milestone`):
    /// where one is not installed the shell hides the screen.
    pub needs: Vec<String>,
}

/// A GTS type a kit registers under its own namespace.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitTypeDto {
    pub gts: String,
    pub name: String,
    pub description: Option<String>,
    /// The type's id in the model: `<slug>-<name>`, or the id it declares.
    pub id: String,
    /// Declared by an id Studio's core already has: an organization that has
    /// the type keeps it and its objects, and one left dormant becomes this
    /// kit's again (ADR-0070 §4).
    pub adopts: bool,
    /// Its fields, relations aside.
    pub fields: Vec<KitFieldDto>,
}

/// A field of a kit's model.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitFieldDto {
    /// The type it is on, by its model id; null for a field listed under its type.
    pub on: Option<String>,
    pub name: String,
    /// The field's type as the model writes it (`string`, `idea | build`, `timestamp?`).
    #[serde(rename = "type")]
    pub type_name: String,
    pub description: Option<String>,
    pub required: bool,
    /// `kit` (the kit declares it) or `core` (moved out of Studio's core into the kit).
    pub origin: String,
}

/// A relation a kit's model declares, between two types by their model ids.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitRelationDto {
    pub on: String,
    pub name: String,
    pub target: String,
    pub label: Option<String>,
    /// `references`, `owns`, `member`, `composes`, `derives`, ...
    pub verb: Option<String>,
    /// `kit` or `core`, as for a field.
    pub origin: String,
}

/// A tab a kit's model shows on a level (a `shows` relation, ADR-0066).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitModelTabDto {
    /// `organization`, `workspace` or `project`.
    pub level: String,
    pub name: String,
    pub label: String,
    /// The type it lists, by its model id.
    pub target: String,
}

/// What a kit's model adds beside its own types.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitModelDto {
    /// Fields it adds to types it does not bring (and, for a type moved out
    /// of the core, the ones that moved with it).
    pub fields: Vec<KitFieldDto>,
    pub relations: Vec<KitRelationDto>,
    pub tabs: Vec<KitModelTabDto>,
}

impl From<super::contents::KitField> for KitFieldDto {
    fn from(f: super::contents::KitField) -> Self {
        Self {
            on: f.on,
            name: f.name,
            type_name: f.type_name,
            description: f.description,
            required: f.required,
            origin: f.origin.to_owned(),
        }
    }
}

/// A rule, a kit service or an MCP tool a kit brings.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitNamedDto {
    pub name: String,
    pub description: Option<String>,
}

/// A function a kit brings (ADR-0068 §8).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitFunctionDto {
    pub name: String,
    /// `wasm` (the kit's own code) or `agent` (a prompt and the tools it may call).
    pub runtime: String,
    pub description: Option<String>,
}

/// A source of the person's Inbox a kit brings (ADR-0068 §6).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitInboxSourceDto {
    pub id: String,
    pub label: String,
    /// Which screen and tool answer its items; null when it names none.
    pub destination: Option<KitInboxDestinationDto>,
}

/// Where a kit's Inbox item is answered (ADR-0068 §6).
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct KitInboxDestinationDto {
    /// The portal route of the kit's screen that answers it.
    pub route: Option<String>,
    /// The kit's MCP tool that acts on it.
    pub mcp_tool: Option<String>,
}

impl From<super::manifest::ManifestInboxDestination> for KitInboxDestinationDto {
    fn from(d: super::manifest::ManifestInboxDestination) -> Self {
        Self {
            route: d.route,
            mcp_tool: d.mcp_tool,
        }
    }
}

/// What a kit's code and rules are held to.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitPermissionsDto {
    /// What it reads: GTS types, or for a built-in kit the gears' routes its
    /// screen calls (`METHOD /path`).
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    /// Event kinds it listens to.
    pub listens: Vec<String>,
}

/// A file or directory `cfs` writes into a project's checkout.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitMaterialDto {
    /// Relative to the kit's directory in the checkout
    /// (`<cf-studio-path>/config/kits/<slug>/`); a directory ends in `/`.
    pub path: String,
    pub description: Option<String>,
}

/// What a kit claims of one gear (ADR-0071 §2): the gear's types whose
/// state the kit decides, and the gear's MCP tools and write routes, which
/// answer `KIT_NOT_INSTALLED` where the kit does not apply.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitGearClaimDto {
    /// The gear's name (`studio-environments`).
    pub gear: String,
    pub types: Vec<String>,
    pub mcp_tools: Vec<String>,
    /// Write routes, `METHOD /path`.
    pub routes: Vec<String>,
    /// The gear skips its sync of these types where the kit does not apply:
    /// after an install, their data starts from the next sync.
    pub sync_only_with_kit: bool,
    /// What installing means for these types, in a sentence for the install
    /// summary; null when nothing needs saying.
    pub note: Option<String>,
}

impl From<super::manifest::ManifestGearClaim> for KitGearClaimDto {
    fn from(c: super::manifest::ManifestGearClaim) -> Self {
        let note = c.sync_only_with_kit.then(|| {
            format!(
                "{} does not sync these types where this kit is not installed: after an \
                 install, their data starts from the next sync",
                c.gear
            )
        });
        Self {
            gear: c.gear,
            types: c.types,
            mcp_tools: c.mcp_tools,
            routes: c.routes,
            sync_only_with_kit: c.sync_only_with_kit,
            note,
        }
    }
}

/// A gear the kit runs beside Studio (ADR-0077 §3, Amendment 2), as its
/// manifest's `run_gears` says: only a platform shelf kit or a built-in kit
/// carries one. Read and checked; nothing deploys it yet.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitRunGearDto {
    /// The gear's name, `kit-<slug>` or `kit-<slug>-<name>`: its identity in
    /// Studio's directory, its routes served at `/cf/<gear>/v1/…`.
    pub gear: String,
    /// The published package it is built from.
    pub package: KitRunGearPackageDto,
    /// The image the kit's CI built, by its digest (`sha256:…`).
    pub image: String,
    /// Its routes, `METHOD /<gear>/v1/…`.
    pub routes: Vec<String>,
    /// The MCP tools Studio serves for it, each with the route it calls.
    pub mcp_tools: Vec<KitRunGearToolDto>,
    /// What one instance may use.
    pub resources: KitRunGearResourcesDto,
    /// It needs a database and a role of its own.
    pub database: bool,
}

/// The package a kit's gear is built from.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitRunGearPackageDto {
    pub name: String,
    /// Semver.
    pub version: String,
}

/// An MCP tool of a kit's gear.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitRunGearToolDto {
    pub name: String,
    /// The gear's route it calls, `METHOD /<gear>/v1/…`.
    pub route: String,
}

/// What one instance of a kit's gear may use.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitRunGearResourcesDto {
    /// Memory limit, MiB.
    pub memory_mb: u32,
    /// CPU limit, millicores.
    pub cpu_m: u32,
}

impl From<super::manifest::ManifestRunGear> for KitRunGearDto {
    fn from(g: super::manifest::ManifestRunGear) -> Self {
        Self {
            gear: g.gear,
            package: KitRunGearPackageDto {
                name: g.package.name,
                version: g.package.version,
            },
            image: g.image,
            routes: g.routes,
            mcp_tools: g
                .mcp_tools
                .into_iter()
                .map(|t| KitRunGearToolDto {
                    name: t.name,
                    route: t.route,
                })
                .collect(),
            resources: KitRunGearResourcesDto {
                memory_mb: g.resources.memory_mb,
                cpu_m: g.resources.cpu_m,
            },
            database: g.database,
        }
    }
}

/// What a kit brings, by the sections of its manifest (ADR-0068 §3, §8).
/// Every list is present, empty when the kit brings none.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitContentsDto {
    pub screens: Vec<KitScreenDto>,
    pub types: Vec<KitTypeDto>,
    pub rules: Vec<KitNamedDto>,
    pub functions: Vec<KitFunctionDto>,
    pub services: Vec<KitNamedDto>,
    pub inbox: Vec<KitInboxSourceDto>,
    pub mcp_tools: Vec<KitNamedDto>,
    /// What it claims of the gears it stands for (ADR-0071 §2): their types,
    /// tools and write routes, one entry per gear.
    pub gears: Vec<KitGearClaimDto>,
    /// The gears it runs beside Studio (ADR-0077 §3): a platform shelf
    /// kit's or a built-in kit's only; an organization's shelf refuses a
    /// kit that has any (`KIT_RUN_GEARS_NOT_ALLOWED`).
    pub run_gears: Vec<KitRunGearDto>,
    pub permissions: KitPermissionsDto,
    pub material: Vec<KitMaterialDto>,
    /// The artifact kinds it brings templates and rules for (PRD, ADR, ...).
    pub kinds: Vec<String>,
    pub docs: Vec<String>,
    /// The built micro-frontends it carries (`mfe/<package>`), served to the
    /// shell at run time (`GET /mfe-manifests`).
    pub mfe: Vec<String>,
    /// The kits it cannot work without (ADR-0071 §5): installing it where one
    /// of them does not apply is refused (`KIT_REQUIRES_KIT`).
    pub requires: Vec<String>,
    /// What its model adds beside its own types: fields and relations on
    /// other types, and the tabs it shows.
    pub model: KitModelDto,
}

/// One kit of the library and what is inside it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitDetailDto {
    /// The same entry `GET /catalog` lists.
    pub kit: KitDto,
    pub contents: KitContentsDto,
    /// Where `contents` came from: `built-in`, `.cf-studio-kit.toml`
    /// (a copy at the pinned version) or `kit.gdl`; null when nothing reliable
    /// describes the kit, and every list is empty.
    pub manifest: Option<String>,
    /// Where an organization's own kit came from (its shelf entry); null for
    /// a built-in or official kit.
    pub origin: Option<KitOriginDto>,
    /// What `GET /catalog/{kit_slug}/kit.gdl` renders the kit's `kit.gdl`
    /// from (`kit.json`, `.cf-studio-kit.toml`, the built-in kit.json and
    /// Studio's screens, or the catalogue entry); null when the kit has an
    /// authored `kit.gdl`, served as written.
    pub gdl_rendered_from: Option<String>,
    /// The source manifest `GET /catalog/{kit_slug}/manifest` answers with
    /// (`kit.json`, `.cf-studio-kit.toml` or `kit.gdl`); null when no
    /// manifest describes the kit.
    pub source_manifest: Option<String>,
}

/// Where a kit of an organization's shelf came from: the repository a
/// connection of the organization reaches, the directory and ref, and the
/// commit it is pinned to.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitOriginDto {
    pub connection_id: String,
    /// The connection's provider (`github`, `gitlab`, ...).
    pub provider: String,
    /// `owner/name`.
    pub repository: String,
    /// The kit's directory; empty for the repository's root.
    pub path: String,
    /// The ref it follows; null is the default branch.
    pub git_ref: Option<String>,
    /// The commit it is pinned to.
    pub commit: String,
    /// `kit.json` or `.cf-studio-kit.toml`.
    pub manifest_file: String,
    pub added_by: String,
    pub added_at: String,
    /// When it was last re-pinned.
    pub refreshed_at: Option<String>,
}

/// The organization's shelf.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ShelfListDto {
    pub items: Vec<KitDetailDto>,
    pub total: u32,
}

/// Where a kit is: a repository through one of the organization's
/// connections, a directory and a ref.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ShelfSourceDto {
    pub connection_id: Uuid,
    /// `owner/name`.
    pub repository: String,
    /// The kit's directory; empty or absent for the repository's root.
    pub path: Option<String>,
    /// A branch, a tag or a commit; the default branch when absent.
    #[serde(rename = "ref")]
    pub git_ref: Option<String>,
    /// Which kit of a `.cf-studio-kit.toml` that lists several.
    pub slug: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitMaterializationDto {
    pub repository_id: String,
    pub repository_label: Option<String>,
    /// The version actually in this repository, which can lag the
    /// installation's `version` when a bump has not reached every target.
    pub version: String,
    /// "installed" or "failed", for this repository alone.
    pub status: String,
    pub materialized_at: String,
    pub failure_reason: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitInstallationDto {
    pub kit_slug: String,
    pub version: String,
    pub source: String,
    pub repository_url: String,
    pub install_mode: String,
    pub status: String,
    pub requested_by: String,
    pub requested_at: String,
    /// Where this kit belongs: "project" or "all-repositories". Intent, as
    /// opposed to `materializations`, which is where it actually is.
    pub scope: String,
    pub installed_at: Option<String>,
    /// The most recently materialized target, derived from `materializations`
    /// rather than stored. Kept because "install this again where it already
    /// is" is the common case and a caller should not have to sort the list to
    /// find it -- but it is a view of the list, so it cannot drift from it.
    pub repository_id: Option<String>,
    /// Every repository this kit has been materialized into, with its own
    /// version and outcome.
    pub materializations: Vec<KitMaterializationDto>,
    pub failure_reason: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitInstallationListDto {
    pub items: Vec<KitInstallationDto>,
    /// Installations on this project across every page, so a caller can show "N of M" and
    /// knows a next page exists exactly when `offset + items.len() < total`.
    pub total: u32,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectRepositoryDto {
    pub repository_id: String,
    pub label: String,
    /// "project" for the project's own repository (where `.cf-studio-kit.toml`
    /// lives, and the target the IDE picks when none is named), "source" for a
    /// checkout mounted below it.
    pub kind: String,
    pub git_mode: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectRepositoryListDto {
    pub items: Vec<ProjectRepositoryDto>,
    /// Repositories on this project across every page, so a caller can show "N of M" and
    /// knows a next page exists exactly when `offset + items.len() < total`.
    pub total: u32,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct RequestKitInstallationDto {
    pub kit_slug: String,
    pub version: String,
    pub install_mode: String,
    /// "project" (default) or "all-repositories". Omitted means project-only:
    /// rolling a kit into every checkout writes files, so it is opted into.
    pub scope: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct MaterializeKitInstallationDto {
    pub repository_id: Option<String>,
}

/// How an install the IDE ran itself went: a desktop, which the backend
/// cannot call (ADR-0027), installs into its own checkout and reports here.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ReportKitMaterializationDto {
    pub repository_id: String,
    pub repository_label: Option<String>,
    /// "installed" or "failed".
    pub status: String,
    pub failure_reason: Option<String>,
}

impl From<KitDescriptor> for KitDto {
    fn from(value: KitDescriptor) -> Self {
        // What the library alone says the kit brings; a caller holding the
        // kit's detail (a shelf kit's manifest) sets it again (`set_kind`).
        let kind = super::kind::kind_of(&super::contents::describe(value.clone()));
        let available_in_deployment = crate::composition::kit_available(&value.slug);
        Self {
            available_in_deployment,
            required_by_edition: crate::composition::required_by_edition(&value.slug),
            kind: kind.kind.to_owned(),
            brings: kind.brings.iter().map(|b| (*b).to_owned()).collect(),
            slug: value.slug,
            name: value.name,
            description: value.description,
            publisher: value.publisher,
            visibility: value.visibility,
            source: value.source,
            repository_url: value.repository_url,
            default_version: value.default_version,
            manifest_path: value.manifest_path,
            shelf: value.shelf,
            levels: value.levels,
            icon: value.icon,
            icon_url: None,
            category: value.category,
        }
    }
}

impl From<KitDetail> for KitDetailDto {
    fn from(value: KitDetail) -> Self {
        let named = |items: Vec<KitNamed>| {
            items
                .into_iter()
                .map(|n| KitNamedDto {
                    name: n.name,
                    description: n.description,
                })
                .collect()
        };
        let gdl_rendered_from = super::archive::rendered_from(&value).map(str::to_owned);
        let source_manifest = super::archive::source_file(&value).map(str::to_owned);
        let mut kit: KitDto = value.kit.clone().into();
        set_kind(&mut kit, &value);
        let c = value.contents;
        Self {
            gdl_rendered_from,
            source_manifest,
            kit,
            contents: KitContentsDto {
                screens: c
                    .screens
                    .into_iter()
                    .map(|s| KitScreenDto {
                        kind: s.kind.to_owned(),
                        level: s.level,
                        label: s.label,
                        route: s.route,
                        slot: s.slot,
                        needs: s.needs,
                    })
                    .collect(),
                types: c
                    .types
                    .into_iter()
                    .map(|t| KitTypeDto {
                        gts: t.gts,
                        name: t.name,
                        description: t.description,
                        id: t.id,
                        adopts: t.adopts,
                        fields: t.fields.into_iter().map(Into::into).collect(),
                    })
                    .collect(),
                rules: named(c.rules),
                functions: c
                    .functions
                    .into_iter()
                    .map(|f| KitFunctionDto {
                        name: f.name,
                        runtime: f.runtime.to_owned(),
                        description: f.description,
                    })
                    .collect(),
                services: named(c.services),
                inbox: c
                    .inbox
                    .into_iter()
                    .map(|i| KitInboxSourceDto {
                        id: i.id,
                        label: i.label,
                        destination: i.destination.map(Into::into),
                    })
                    .collect(),
                mcp_tools: named(c.mcp_tools),
                gears: c.gears.into_iter().map(Into::into).collect(),
                run_gears: c.run_gears.into_iter().map(Into::into).collect(),
                permissions: KitPermissionsDto {
                    reads: c.permissions.reads,
                    writes: c.permissions.writes,
                    listens: c.permissions.listens,
                },
                material: c
                    .material
                    .into_iter()
                    .map(|m| KitMaterialDto {
                        path: m.path,
                        description: m.description,
                    })
                    .collect(),
                kinds: c.kinds,
                docs: c.docs,
                mfe: c.mfe,
                requires: c.requires,
                model: KitModelDto {
                    fields: c.model.fields.into_iter().map(Into::into).collect(),
                    relations: c
                        .model
                        .relations
                        .into_iter()
                        .map(|r| KitRelationDto {
                            on: r.on,
                            name: r.name,
                            target: r.target,
                            label: r.label,
                            verb: r.verb,
                            origin: r.origin.to_owned(),
                        })
                        .collect(),
                    tabs: c
                        .model
                        .tabs
                        .into_iter()
                        .map(|t| KitModelTabDto {
                            level: t.level,
                            name: t.name,
                            label: t.label,
                            target: t.target,
                        })
                        .collect(),
                },
            },
            manifest: value.manifest.map(str::to_owned),
            origin: None,
        }
    }
}

impl From<super::shelf::KitOrigin> for KitOriginDto {
    fn from(o: super::shelf::KitOrigin) -> Self {
        Self {
            connection_id: o.connection_id.to_string(),
            provider: o.provider,
            repository: o.repository,
            path: o.path,
            git_ref: o.git_ref,
            commit: o.commit,
            manifest_file: o.manifest_file,
            added_by: o.added_by,
            added_at: o.added_at,
            refreshed_at: o.refreshed_at,
        }
    }
}

/// A shelf kit as the library describes it, with where it came from. `org`
/// is the organization whose shelf holds it, `None` for a preview, which is
/// on no shelf yet, so its bundled icon is served nowhere.
fn shelf_detail(
    kit: super::shelf::ShelfKit,
    bundles: &KitBundles,
    org: Option<Uuid>,
) -> KitDetailDto {
    let mut dto = detail_dto(super::shelf::detail(&kit), bundles, org);
    dto.origin = Some(kit.origin.into());
    dto
}

impl From<ProjectRepository> for ProjectRepositoryDto {
    fn from(value: ProjectRepository) -> Self {
        Self {
            repository_id: value.repository_id,
            label: value.label,
            kind: value.kind,
            git_mode: value.git_mode,
        }
    }
}

impl From<KitMaterialization> for KitMaterializationDto {
    fn from(value: KitMaterialization) -> Self {
        Self {
            repository_id: value.repository_id,
            repository_label: value.repository_label,
            version: value.version,
            status: value.status,
            materialized_at: value.materialized_at,
            failure_reason: value.failure_reason,
        }
    }
}

impl From<KitInstallation> for KitInstallationDto {
    fn from(value: KitInstallation) -> Self {
        // Timestamps are RFC 3339 UTC written by one writer, so the lexical
        // maximum is the chronological one.
        let repository_id = value
            .materializations
            .iter()
            .max_by(|left, right| left.materialized_at.cmp(&right.materialized_at))
            .map(|entry| entry.repository_id.clone());
        Self {
            kit_slug: value.kit_slug,
            version: value.version,
            source: value.source,
            repository_url: value.repository_url,
            install_mode: value.install_mode,
            status: value.status,
            requested_by: value.requested_by,
            requested_at: value.requested_at,
            scope: value.scope,
            installed_at: value.installed_at,
            repository_id,
            materializations: value.materializations.into_iter().map(Into::into).collect(),
            failure_reason: value.failure_reason,
        }
    }
}

/// `GET /catalog`'s query: a shelf, and the page.
#[derive(Debug, Default, serde::Deserialize)]
pub struct CatalogueQuery {
    #[serde(default)]
    pub shelf: Option<String>,
    /// List this organization's own kits too.
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    /// `contents`: answer each listed kit's contents too (`details`).
    #[serde(default)]
    pub include: Option<String>,
    #[serde(flatten)]
    pub page: PageQuery,
}

/// One installed kit (ADR-0069 §4).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InstalledKitDto {
    pub kit_slug: String,
    /// The version that applies. A built-in kit is always at Studio's own.
    pub version: String,
    /// `builtin`, `official` or `organization`: the library shelf.
    pub shelf: String,
    /// `base` (installed by the platform for every organization),
    /// `organization` (installed by the organization for itself) or `project`
    /// (installed for one project). In `effective`, the installation whose
    /// version won.
    pub kind: String,
    /// Who installed it: a subject id. Absent for a built-in kit installed by
    /// default, which nobody installed.
    pub installed_by: Option<String>,
    /// When, RFC 3339 UTC. Absent exactly when `installed_by` is.
    pub installed_at: Option<String>,
    /// A built-in kit installed because nobody removed it.
    pub by_default: bool,
    /// The kit's icon, as the catalogue lists it (`KitDto.icon`): what a tab
    /// of the kit shows when its screen names no icon of its own.
    pub icon: Option<String>,
    /// Where a bundled `icon` is served at this version (`KitDto.icon_url`).
    pub icon_url: Option<String>,
    /// A retired slug (ADR-0071 §8), listed in `effective` during the alias
    /// release for an old client: every kit it resolves to applies here.
    pub retired: bool,
    /// A base kit an organization administrator may uninstall for that
    /// organization alone (ADR-0074); every other base kit is the platform's.
    pub removable_by_organization: bool,
    /// Whether this deployment runs the kit (ADR-0079 §5), as
    /// `KitDto.available_in_deployment`: `false` for a kit the deployment's
    /// composition switched off, whose screens the shell does not show.
    pub available_in_deployment: bool,
    /// As `KitDto.required_by_edition`: the edition that cannot run without
    /// the kit, which is then not uninstalled; null otherwise.
    pub required_by_edition: Option<String>,
}

/// A retired kit slug a document named, and what it is now (ADR-0071 §8).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RenamedKitDto {
    pub from: String,
    /// The kits it resolves to; empty when it went to the shell.
    pub to: Vec<String>,
}

/// The kits that apply to one organization, or to one project of it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct InstalledKitsDto {
    /// The organization this is about (a project or workspace named in
    /// `organization_id` answers for its organization; so does `project_id`).
    pub organization_id: String,
    /// The project asked about with `project_id`; null for an organization.
    pub project_id: Option<String>,
    /// What the platform installed for every organization, built-in kits
    /// nobody removed included. An organization cannot uninstall these.
    pub base: Vec<InstalledKitDto>,
    /// What the organization installed for itself.
    pub organization: Vec<InstalledKitDto>,
    /// What was installed for the project alone; empty without `project_id`.
    pub project: Vec<InstalledKitDto>,
    /// What applies: `base`, `organization` and `project` together, one
    /// entry per kit, at the newest version. During the alias release
    /// (ADR-0071 §8) it also lists each retired slug whose kits all apply,
    /// marked `retired`.
    pub effective: Vec<InstalledKitDto>,
    /// The retired slugs the platform's, the organization's or the
    /// project's installations named, and what each is now (ADR-0071 §8).
    pub renamed: Vec<RenamedKitDto>,
    /// Kits that apply again although a kit merged into them had been
    /// removed (ADR-0071 §8): what administrators are told is shown again.
    pub shown_again: Vec<String>,
}

/// One micro-frontend package of a kit, for the shell to register
/// (ADR-0068 phase 5).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitMfeManifestDto {
    pub kit_slug: String,
    /// The installed version the package was built as.
    pub version: String,
    /// The package: the `<package>` of the kit's `mfe/<package>`.
    pub package: String,
    /// Where the package's files are served, through the gateway, ending in
    /// `/`: the `publicPath` its manifest is loaded from. It carries the grant
    /// that lets the anonymous file route answer.
    pub base_path: String,
    /// The package's `mfe-manifest.json` as its build wrote it: the FrontX
    /// manifest, entries, extensions and schemas. Null when it does not read.
    pub config: Option<serde_json::Value>,
    /// Why `config` is null; null otherwise.
    pub error: Option<String>,
}

impl From<KitMfeManifest> for KitMfeManifestDto {
    fn from(value: KitMfeManifest) -> Self {
        Self {
            kit_slug: value.kit_slug,
            version: value.version,
            package: value.package,
            base_path: value.base_path,
            config: value.config,
            error: value.error,
        }
    }
}

/// The micro-frontends of the kits effective in one scope.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitMfeManifestListDto {
    /// The organization this is about.
    pub organization_id: String,
    /// The project asked about; null for an organization.
    pub project_id: Option<String>,
    pub items: Vec<KitMfeManifestDto>,
    /// Packages in `items`; the list is never paged.
    pub total: u32,
}

/// `?project_id=`: the project a project-kit route is about.
#[derive(Debug, serde::Deserialize)]
pub struct ProjectKitQuery {
    pub project_id: Uuid,
}

/// `GET /installed-kits`'s query: an organization, or a project.
#[derive(Debug, Default, serde::Deserialize)]
pub struct InstalledQuery {
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

/// Install a kit: at `version`, or the kit's default when absent.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct InstallKitDto {
    /// A Git ref for an official kit. A built-in kit takes Studio's version
    /// only; another is refused.
    pub version: Option<String>,
}

impl From<InstalledKit> for InstalledKitDto {
    fn from(value: InstalledKit) -> Self {
        let removable_by_organization = value.kind == super::installed::KIND_BASE
            && super::service::is_organization_removable_base(&value.kit_slug);
        Self {
            removable_by_organization,
            available_in_deployment: crate::composition::kit_available(&value.kit_slug),
            required_by_edition: crate::composition::required_by_edition(&value.kit_slug),
            kit_slug: value.kit_slug,
            version: value.version,
            shelf: value.shelf,
            kind: value.kind.to_owned(),
            installed_by: value.installed_by,
            installed_at: value.installed_at,
            by_default: value.by_default,
            icon: None,
            icon_url: None,
            retired: value.retired,
        }
    }
}

/// The catalogue entry of each installed kit at the version installed, by
/// `slug@version`: the shared library's, or the organization's shelf kit
/// kept at that commit. A kit neither knows has no entry.
async fn installed_entries(
    service: &KitRegistryService,
    installer: &KitInstaller,
    installed: &super::installed::Installed,
) -> std::collections::HashMap<String, KitDescriptor> {
    let library = service.catalogue();
    let mut entries = std::collections::HashMap::new();
    let all = installed
        .base
        .iter()
        .chain(&installed.organization)
        .chain(&installed.project)
        .chain(&installed.effective);
    for kit in all {
        let key = format!("{}@{}", kit.kit_slug, kit.version);
        if entries.contains_key(&key) {
            continue;
        }
        let entry = match library.iter().find(|k| k.slug == kit.kit_slug) {
            Some(shared) => Some(shared.clone()),
            None => installer
                .shelf_kit_at(installed.organization_id, &kit.kit_slug, &kit.version)
                .await
                .ok()
                .flatten()
                .map(|k| k.kit),
        };
        if let Some(mut entry) = entry {
            entry.default_version.clone_from(&kit.version);
            entries.insert(key, entry);
        }
    }
    entries
}

pub fn refused(refusal: Refusal) -> CanonicalError {
    match refusal {
        Refusal::TypeAbsent(absence) => crate::domain_model::port::absence_problem(&absence),
        Refusal::Forbidden(reason) => KitRegistryError::permission_denied()
            .with_reason(reason)
            .create(),
        Refusal::Invalid(detail) => KitRegistryError::invalid_argument()
            .with_constraint(detail)
            .create(),
        Refusal::NotFound(slug, detail) => KitRegistryError::not_found(detail)
            .with_resource(slug)
            .create(),
        Refusal::BaseKit(slug) => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                "kit",
                format!(
                    "`{slug}` is a base kit, installed by the platform for every organization; \
                     an organization or a project cannot uninstall it"
                ),
                BASE_KIT,
            )
            .create(),
        Refusal::OrganizationKit(slug) => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                "kit",
                format!(
                    "`{slug}` is installed by the project's organization; a project cannot \
                     uninstall it"
                ),
                ORGANIZATION_KIT,
            )
            .create(),
        Refusal::NotAProjectKit(slug) => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                "kit",
                format!("`{slug}` does not name `project` among its levels: it is not installed in a project"),
                NOT_A_PROJECT_KIT,
            )
            .create(),
        Refusal::SlugTaken(slug) => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                "kit",
                format!(
                    "`{slug}` is a kit of Studio's own library; an organization's kit takes \
                     another slug"
                ),
                KIT_SLUG_TAKEN,
            )
            .create(),
        Refusal::SlugOnPlatformShelf(slug) => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                "kit",
                format!(
                    "`{slug}` is a kit the platform shelf offers to every organization; an \
                     organization's kit takes another slug"
                ),
                KIT_SLUG_TAKEN,
            )
            .create(),
        // One violation per organization, its id as the subject, so a client
        // can name each one whose own kit holds the slug.
        Refusal::SlugOnOrganizationShelves {
            slug,
            organizations,
        } => violations(
            organizations
                .iter()
                .map(|org| {
                    (
                        org.to_string(),
                        format!(
                            "`{slug}` is on the shelf of the organization {org}, where its own \
                             kit would shadow the platform's: that organization takes it off \
                             its shelf first, or the platform kit takes another slug"
                        ),
                    )
                })
                .collect(),
            KIT_SLUG_TAKEN,
        ),
        Refusal::KitInstalled(slug) => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                "kit",
                format!(
                    "`{slug}` is installed for the organization; uninstall it before taking it \
                     off the shelf"
                ),
                KIT_INSTALLED,
            )
            .create(),
        Refusal::ModelConflict(detail) => KitRegistryError::failed_precondition()
            .with_precondition_violation("model", detail, KIT_MODEL_CONFLICT)
            .create(),
        Refusal::ModelKitNotForProject(slug) => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                "kit",
                format!(
                    "`{slug}` brings a model, which is the organization's: install it for the \
                     organization, not for one project"
                ),
                MODEL_KIT_NOT_FOR_PROJECT,
            )
            .create(),
        // The one shared answer (ADR-0071 §4), as every gear gives it.
        Refusal::KitNotInstalled(kit) => super::gate::KitRefusal::NotInstalled { kit }.problem(),
        // One violation per kit involved, its slug as the subject, so a client
        // can offer to install (or uninstall) them together (ADR-0071 §5).
        Refusal::RequiresKits { kit, missing } => violations(
            missing
                .iter()
                .map(|m| {
                    (
                        m.clone(),
                        format!(
                            "`{kit}` requires the kit `{m}`, which does not apply here: \
                             install `{m}` first, or both together"
                        ),
                    )
                })
                .collect(),
            KIT_REQUIRES_KIT,
        ),
        Refusal::RequiredBy { kit, by } => violations(
            by.iter()
                .map(|b| {
                    (
                        b.clone(),
                        format!(
                            "`{b}` requires `{kit}` and still applies here: uninstall \
                             `{b}` first, or both together"
                        ),
                    )
                })
                .collect(),
            KIT_REQUIRED_BY,
        ),
        // The edition as the subject (#1222): no kit a client could
        // uninstall first lifts it.
        Refusal::RequiredByEdition {
            kit,
            edition,
            reason,
        } => KitRegistryError::failed_precondition()
            .with_precondition_violation(
                edition.clone(),
                match reason {
                    Some(why) => format!(
                        "the {edition} edition requires `{kit}`, so it stays installed: {why}"
                    ),
                    None => format!("the {edition} edition requires `{kit}`, so it stays installed"),
                },
                KIT_REQUIRED_BY_EDITION,
            )
            .create(),
        Refusal::Precondition(subject, detail, kind) => KitRegistryError::failed_precondition()
            .with_precondition_violation(subject, detail, kind)
            .create(),
        // ADR-0092 D2: the edition guarantees the audit and the change's
        // event was not kept, so nothing changed.
        Refusal::AuditUnavailable(unavailable) => CanonicalError::service_unavailable()
            .with_detail(unavailable.detail())
            .create(),
        Refusal::Internal(error) => internal(error),
    }
}

/// One `failed_precondition` with a violation per `(subject, description)`,
/// all of `kind`.
fn violations(items: Vec<(String, String)>, kind: &'static str) -> CanonicalError {
    let mut items = items.into_iter();
    let (subject, description) = items
        .next()
        .unwrap_or_else(|| ("kit".to_owned(), kind.to_owned()));
    let mut problem = KitRegistryError::failed_precondition().with_precondition_violation(
        subject,
        description,
        kind,
    );
    for (subject, description) in items {
        problem = problem.with_precondition_violation(subject, description, kind);
    }
    problem.create()
}

/// What applies where the query points: a project named wins, and answers
/// for its organization as well.
async fn installed_for(
    ctx: &SecurityContext,
    access: &OrgAccess,
    installer: &KitInstaller,
    query: &InstalledQuery,
) -> Result<super::installed::Installed, CanonicalError> {
    match query.project_id {
        Some(project) => {
            let ctx = crate::org_scope::resolve(access.0.as_ref(), ctx, Some(project)).await?;
            installer.installed_in_project(&ctx, project).await
        }
        None => {
            let ctx =
                crate::org_scope::resolve(access.0.as_ref(), ctx, query.organization_id).await?;
            installer.installed(&ctx, ctx.subject_tenant_id()).await
        }
    }
    .map_err(refused)
}

async fn get_installed(
    Extension(ctx): Extension<SecurityContext>,
    Extension(access): Extension<OrgAccess>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Query(query): Query<InstalledQuery>,
) -> ApiResult<JsonBody<InstalledKitsDto>> {
    let installed = installed_for(&ctx, &access, &installer, &query).await?;
    // The model follows what is installed: a base kit reaches an
    // organization's model when the organization is first read after it
    // changed (docs/design/studio-kits.md §3.10). What cannot be applied is
    // logged; the read does not fail for it.
    if let Err(refusal) = installer.models_in_step(installed.organization_id).await {
        tracing::warn!(organization_id = %installed.organization_id, ?refusal, "studio-kits: kit models not reconciled");
    }
    let entries = installed_entries(&service, &installer, &installed).await;
    let bundles = service.bundles();
    let org = Some(installed.organization_id);
    let reports = installer
        .rename_reports(
            &ctx,
            installed.project_id.unwrap_or(installed.organization_id),
        )
        .await;
    let mut renamed: Vec<RenamedKitDto> = Vec::new();
    let mut shown_again: Vec<String> = Vec::new();
    for r in reports {
        for k in r.renamed {
            if !renamed.iter().any(|x| x.from == k.from) {
                renamed.push(RenamedKitDto {
                    from: k.from,
                    to: k.to,
                });
            }
        }
        for k in r.shown_again {
            if !shown_again.contains(&k) {
                shown_again.push(k);
            }
        }
    }
    let effective = super::aliases::with_retired(&installed.effective);
    let list = |kits: Vec<InstalledKit>| {
        kits.into_iter()
            .map(|kit| {
                let entry = entries.get(&format!("{}@{}", kit.kit_slug, kit.version));
                let mut dto: InstalledKitDto = kit.into();
                if let Some(entry) = entry {
                    dto.icon.clone_from(&entry.icon);
                    dto.icon_url = bundles.icon_url(entry, org);
                }
                dto
            })
            .collect()
    };
    Ok(Json(InstalledKitsDto {
        organization_id: installed.organization_id.to_string(),
        project_id: installed.project_id.map(|id| id.to_string()),
        base: list(installed.base),
        organization: list(installed.organization),
        project: list(installed.project),
        effective: list(effective),
        renamed,
        shown_again,
    }))
}

async fn list_mfe_manifests(
    Extension(ctx): Extension<SecurityContext>,
    Extension(access): Extension<OrgAccess>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Query(query): Query<InstalledQuery>,
) -> ApiResult<JsonBody<KitMfeManifestListDto>> {
    let installed = installed_for(&ctx, &access, &installer, &query).await?;
    let kits: Vec<(String, String)> = installed
        .effective
        .iter()
        .map(|kit| (kit.kit_slug.clone(), kit.version.clone()))
        .collect();
    let items: Vec<KitMfeManifestDto> = bundles
        .manifests(installed.organization_id, &kits)
        .await
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(KitMfeManifestListDto {
        organization_id: installed.organization_id.to_string(),
        project_id: installed.project_id.map(|id| id.to_string()),
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }))
}

/// One file of a kit's bundle. Anonymous: the shell's module loader sends no
/// token. The grant in the path is learned only from `list_mfe_manifests`,
/// and anything it does not cover answers 404, as a missing file does.
async fn get_mfe_file(
    Extension(bundles): Extension<Arc<KitBundles>>,
    Path((kit_slug, version, grant, package, file)): Path<(String, String, String, String, String)>,
) -> axum::response::Response {
    let read = bundles
        .file(&kit_slug, &version, &grant, &package, &file)
        .await;
    let pinned = KitBundles::is_org_grant(&grant);
    mfe_file_response(read, pinned, &kit_slug, &version, &package)
}

fn mfe_file_response(
    read: anyhow::Result<Option<(super::bundles::BundleFile, Vec<u8>)>>,
    pinned: bool,
    kit_slug: &str,
    version: &str,
    package: &str,
) -> axum::response::Response {
    use axum::http::{HeaderValue, header};
    use axum::response::IntoResponse;
    match read {
        Ok(Some((file, bytes))) => {
            let mut response = bytes.into_response();
            let headers = response.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(file.content_type()),
            );
            // `assets/` is hashed by the build; the rest (`remoteEntry.js`,
            // the manifests) names it, so it is asked again every time.
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(if pinned || file.is_immutable() {
                    "private, max-age=31536000, immutable"
                } else {
                    "private, no-cache"
                }),
            );
            headers.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            // Read by `fetch` and run as a module of the portal: never a page.
            headers.insert(
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; sandbox"),
            );
            headers.insert(
                "cross-origin-resource-policy",
                HeaderValue::from_static("same-origin"),
            );
            response
        }
        Ok(None) => (StatusCode::NOT_FOUND, "no such file").into_response(),
        Err(error) => {
            tracing::warn!(kit = %kit_slug, %version, %package, "studio-kits: a bundle file could not be read: {error:#}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "the file could not be read",
            )
                .into_response()
        }
    }
}

async fn upsert_project_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(access): Extension<OrgAccess>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
    Query(query): Query<ProjectKitQuery>,
    Json(body): Json<InstallKitDto>,
) -> ApiResult<JsonBody<InstalledKitDto>> {
    let ctx = crate::org_scope::resolve(access.0.as_ref(), &ctx, Some(query.project_id)).await?;
    let kit = installer
        .install_for_project(&ctx, query.project_id, &kit_slug, body.version.as_deref())
        .await
        .map_err(refused)?;
    Ok(Json(kit.into()))
}

async fn delete_project_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(access): Extension<OrgAccess>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
    Query(query): Query<ProjectKitQuery>,
) -> ApiResult<StatusCode> {
    let ctx = crate::org_scope::resolve(access.0.as_ref(), &ctx, Some(query.project_id)).await?;
    installer
        .uninstall_for_project(&ctx, query.project_id, &kit_slug)
        .await
        .map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn upsert_base_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
    Json(body): Json<InstallKitDto>,
) -> ApiResult<JsonBody<InstalledKitDto>> {
    let kit = installer
        .install_base(&ctx, &kit_slug, body.version.as_deref())
        .await
        .map_err(refused)?;
    Ok(Json(kit.into()))
}

async fn delete_base_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<StatusCode> {
    installer
        .uninstall_base(&ctx, &kit_slug)
        .await
        .map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn upsert_organization_kit(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
    Json(body): Json<InstallKitDto>,
) -> ApiResult<JsonBody<InstalledKitDto>> {
    let kit = installer
        .install_for_organization(
            &ctx,
            ctx.subject_tenant_id(),
            &kit_slug,
            body.version.as_deref(),
        )
        .await
        .map_err(refused)?;
    Ok(Json(kit.into()))
}

async fn delete_organization_kit(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<StatusCode> {
    installer
        .uninstall_for_organization(&ctx, ctx.subject_tenant_id(), &kit_slug)
        .await
        .map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The installer's routes (ADR-0069 §4).
fn register_installer_routes(mut router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    router = OperationBuilder::get("/studio-kits/v1/installed-kits")
        .operation_id("studio_kits.get_installed_kits")
        .summary(
            "The kits that apply to an organization or a project: each level's, and all together",
        )
        .description(
            "Any member may read it. `base` is what the platform installed for every \
             organization (the built-in kits nobody removed among them), `organization` what \
             the organization installed for itself, `project` what was installed for the \
             project named in `project_id` (empty, and `project_id` null, without one), and \
             `effective` all of them together, one entry per kit at the newest version. A \
             project or workspace named in `organization_id` answers for its organization; \
             `project_id` wins over `organization_id`, and a tenant that is not a project there \
             is 400. One the caller does not reach is 404.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .query_param_typed(
            "project_id",
            false,
            "A project: answer for it, its own kits included",
            "string",
        )
        .handler(get_installed)
        .json_response_with_schema::<InstalledKitsDto>(openapi, StatusCode::OK, "Installed kits")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/mfe-manifests")
        .operation_id("studio_kits.list_mfe_manifests")
        .summary("The micro-frontends of the kits that apply here, for the shell to load")
        .description(
            "Any member, for the scope `installed-kits` answers for (`project_id` wins over \
             `organization_id`; 400 and 404 the same way). One item per micro-frontend package \
             of each effective kit whose bundle is served at the installed version (ADR-0068 \
             phase 5): the package's `mfe-manifest.json` as its build wrote it, and \
             `base_path`, where its files are served. A kit with no bundle, or none at that \
             version, has no item; a bundle that does not read has one with `config` null and \
             `error` saying why. The shell registers these beside the screens it was built \
             with, so a kit's screen needs no portal rebuild.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .query_param_typed(
            "project_id",
            false,
            "A project: its own kits count too",
            "string",
        )
        .handler(list_mfe_manifests)
        .json_response_with_schema::<KitMfeManifestListDto>(
            openapi,
            StatusCode::OK,
            "The kits' micro-frontend packages",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get(
        "/studio-kits/v1/kits/{kit_slug}/{version}/mfe/{grant}/{package}/{*file}",
    )
    .operation_id("studio_kits.get_mfe_file")
    .summary("One file of a kit's micro-frontend bundle")
    .description(
        "Anonymous, because the shell's module loader fetches a bundle's chunks with no \
         token: `grant` is learned only from `list_mfe_manifests`, which answers for kits \
         effective where the caller is a member, and a wrong one answers 404 like a missing \
         file. Serves only a bundle's own types (scripts, styles, JSON, images, fonts, wasm) \
         with their content type and `nosniff`; never an HTML page, a hidden file or \
         anything outside the package. `assets/` is cached as immutable, the rest revalidated. \
         An organization's own kit (`kit.json` `mfe`) has a grant naming the organization: its \
         files are read from the organization's repository through its connection at the \
         commit the kit is pinned to (`version`), kept in memory, and all cached as immutable.",
    )
    .tag("StudioKits")
    .anonymous()
    .exposed()
    .path_param("kit_slug", "Kit slug")
    .path_param("version", "The installed version")
    .path_param("grant", "As `base_path` names it")
    .path_param("package", "The package")
    .path_param("file", "A file inside the package")
    .handler(get_mfe_file)
    .text_response(StatusCode::OK, "The file", "text/javascript")
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    router = OperationBuilder::put("/studio-kits/v1/project-kits/{kit_slug}")
        .operation_id("studio_kits.upsert_project_kit")
        .summary("Install a kit for one project")
        .description(
            "Whoever may install kits for the project's organization (its owner, a role with \
             `kit.manage`, or a platform administrator); 403 `KIT_ADMIN_REQUIRED` otherwise. \
             `project_id` names the project; one the caller does not reach is 404, a tenant \
             that is not a project 400. Only a kit whose `levels` name `project` (400 \
             `failed_precondition`, `NOT_A_PROJECT_KIT`). At `version` or the kit's default; \
             installing it again changes the version. A kit the organization or the platform \
             also installed applies at the newest version. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the change (ADR-0092): nothing changed.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<InstallKitDto>(openapi, "The version, optional")
        .handler(upsert_project_kit)
        .json_response_with_schema::<InstalledKitDto>(openapi, StatusCode::OK, "The project kit")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-kits/v1/project-kits/{kit_slug}")
        .operation_id("studio_kits.delete_project_kit")
        .summary("Uninstall a kit installed for one project")
        .description(
            "Whoever may install kits for the project's organization; 403 `KIT_ADMIN_REQUIRED` \
             otherwise. A kit the project has only from its organization is refused with 400 \
             `failed_precondition` (`ORGANIZATION_KIT`), one it has only from the platform \
             with `BASE_KIT`: those are theirs to remove. A kit never installed for the \
             project is 404. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the change (ADR-0092): nothing changed.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed("project_id", true, "The project", "string")
        .handler(delete_project_kit)
        .no_content_response(StatusCode::NO_CONTENT, "Uninstalled")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-kits/v1/base-kits/{kit_slug}")
        .operation_id("studio_kits.upsert_base_kit")
        .summary("Install a kit for every organization (a base kit)")
        .description(
            "Platform administrators only (403 `PLATFORM_ADMIN_REQUIRED`). Installs a built-in \
             or official kit of the library as a base kit, at `version` or the kit's default; \
             installing it again changes the version. A built-in kit removed earlier comes \
             back. A slug the library does not hold is 404. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the change (ADR-0092): nothing changed.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .json_request::<InstallKitDto>(openapi, "The version, optional")
        .handler(upsert_base_kit)
        .json_response_with_schema::<InstalledKitDto>(openapi, StatusCode::OK, "The base kit")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-kits/v1/base-kits/{kit_slug}")
        .operation_id("studio_kits.delete_base_kit")
        .summary("Stop a kit being installed for every organization")
        .description(
            "Platform administrators only (403 `PLATFORM_ADMIN_REQUIRED`). A built-in kit stays \
             removed until it is installed again. Organizations that installed the kit for \
             themselves keep it. A kit that is not a base kit is 404. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the change (ADR-0092): nothing changed.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .handler(delete_base_kit)
        .no_content_response(StatusCode::NO_CONTENT, "No longer a base kit")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-kits/v1/organization-kits/{kit_slug}")
        .operation_id("studio_kits.upsert_organization_kit")
        .summary("Install a kit for one organization")
        .description(
            "The organization's administrators (its owner, a role with `kit.manage`) or a \
             platform administrator; 403 `KIT_ADMIN_REQUIRED` otherwise. `organization_id` \
             names the organization, the caller's home when absent; a project or workspace is \
             400. At `version` or the kit's default; installing it again changes the version. \
             A kit that is also a base kit applies at the newer of the two versions. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the change (ADR-0092): nothing changed.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .json_request::<InstallKitDto>(openapi, "The version, optional")
        .handler(upsert_organization_kit)
        .json_response_with_schema::<InstalledKitDto>(
            openapi,
            StatusCode::OK,
            "The organization kit",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    OperationBuilder::delete("/studio-kits/v1/organization-kits/{kit_slug}")
        .operation_id("studio_kits.delete_organization_kit")
        .summary("Uninstall a kit the organization installed for itself")
        .description(
            "The organization's administrators or a platform administrator; 403 \
             `KIT_ADMIN_REQUIRED` otherwise. A kit the organization has only as a base kit is \
             refused with 400 `failed_precondition` (`BASE_KIT`): the platform installed it for \
             everyone, and the organization may only hide its tabs. A kit it never installed \
             is 404. \
             503 `AUDIT_UNAVAILABLE` where the edition guarantees the audit and it could not \
             keep the change (ADR-0092): nothing changed.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .handler(delete_organization_kit)
        .no_content_response(StatusCode::NO_CONTENT, "Uninstalled")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi)
}

fn internal(error: anyhow::Error) -> CanonicalError {
    CanonicalError::internal(format!("kit registry failed: {error:#}")).create()
}

async fn catalogue(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(access): Extension<OrgAccess>,
    Query(query): Query<CatalogueQuery>,
) -> ApiResult<JsonBody<KitListDto>> {
    let page = query.page;
    // Each kit with what it brings: its type is computed from that.
    let mut library: Vec<KitDetail> = service
        .catalogue()
        .into_iter()
        .map(|kit| service.describe(kit))
        .collect();
    let mut org = None;
    // A shelf kit of another edition is not offered here (#1157).
    let offered =
        |kit: &&super::shelf::ShelfKit| crate::composition::edition_admits(&kit.manifest.editions);
    // An organization's own kits are listed only for it, and only when it is
    // named: the IDE and other callers see the shared library as before.
    let mut own_slugs = Vec::new();
    if let Some(named) = query.organization_id {
        let ctx = crate::org_scope::resolve(access.0.as_ref(), &ctx, Some(named)).await?;
        let shelf = installer
            .shelf(&ctx, ctx.subject_tenant_id())
            .await
            .map_err(refused)?;
        own_slugs = shelf.iter().map(|k| k.kit.slug.clone()).collect();
        library.extend(shelf.iter().filter(offered).map(super::shelf::detail));
        org = Some(
            installer
                .shelf_organization(&ctx, ctx.subject_tenant_id())
                .await,
        );
    }
    // The platform's shelf (#1156), for everyone; an organization's own kit
    // of the same slug is the one it sees.
    let platform = installer.platform_shelf().await.map_err(refused)?;
    library.extend(
        platform
            .iter()
            .filter(offered)
            .filter(|k| !own_slugs.contains(&k.kit.slug))
            .map(super::shelf::detail),
    );
    let bundles = service.bundles();
    let listed: Vec<KitDetail> = library
        .into_iter()
        .filter(|detail| {
            query
                .shelf
                .as_deref()
                .is_none_or(|shelf| detail.kit.shelf == shelf)
        })
        .collect();
    let (listed, total) = page_of(listed, page);
    let items: Vec<KitDto> = listed
        .iter()
        .map(|detail| kit_dto(detail, &bundles, org))
        .collect();
    let with_contents = query
        .include
        .as_deref()
        .is_some_and(|i| i.split(',').any(|p| p.trim() == "contents"));
    let details = with_contents.then(|| {
        listed
            .into_iter()
            .map(|detail| {
                // A kit of the shared library names no organization, as `get_kit` answers it.
                let grant = super::service::is_shelf_kit(&detail.kit.shelf)
                    .then_some(org)
                    .flatten();
                detail_dto(detail, &bundles, grant)
            })
            .collect()
    });
    Ok(Json(KitListDto {
        items,
        total,
        details,
    }))
}

async fn get_kit(
    OrgCtx(ctx): OrgCtx,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<JsonBody<KitDetailDto>> {
    let bundles = service.bundles();
    if let Some(detail) = service.kit(&kit_slug) {
        // The shared library's kits are everybody's: their grant names no organization.
        return Ok(Json(detail_dto(detail, &bundles, None)));
    }
    let org = Some(
        installer
            .shelf_organization(&ctx, ctx.subject_tenant_id())
            .await,
    );
    // Not in the shared library: the organization's own shelf, then the
    // platform's (#1156).
    let slug = kit_slug.trim().to_ascii_lowercase();
    let own = installer
        .shelf_kit(&ctx, ctx.subject_tenant_id(), &slug)
        .await
        .map_err(refused)?;
    let found = match own {
        Some(kit) => Some(kit),
        None => installer.platform_shelf_kit(&slug).await.map_err(refused)?,
    };
    match found {
        Some(kit) => Ok(Json(shelf_detail(kit, &bundles, org))),
        None => Err(
            KitRegistryError::not_found("the kit library does not hold this kit")
                .with_resource(kit_slug)
                .create(),
        ),
    }
}

/// A kit as the file routes find it: in the shared library, else on the
/// organization's own shelf, else on the platform's; with the tenant whose
/// connections read its repository (the platform root for a platform shelf
/// kit).
async fn find_kit(
    ctx: &SecurityContext,
    service: &KitRegistryService,
    installer: &KitInstaller,
    kit_slug: &str,
) -> Result<(KitDetail, Option<super::shelf::ShelfKit>, Uuid), CanonicalError> {
    let org = installer
        .shelf_organization(ctx, ctx.subject_tenant_id())
        .await;
    if let Some(detail) = service.kit(kit_slug) {
        return Ok((detail, None, org));
    }
    let slug = kit_slug.trim().to_ascii_lowercase();
    if let Some(kit) = installer
        .shelf_kit(ctx, ctx.subject_tenant_id(), &slug)
        .await
        .map_err(refused)?
    {
        return Ok((super::shelf::detail(&kit), Some(kit), org));
    }
    match installer.platform_shelf_kit(&slug).await.map_err(refused)? {
        Some(kit) => Ok((
            super::shelf::detail(&kit),
            Some(kit),
            super::installed::PLATFORM_TENANT,
        )),
        None => Err(
            KitRegistryError::not_found("the kit library does not hold this kit")
                .with_resource(kit_slug.to_owned())
                .create(),
        ),
    }
}

/// A file answer: its bytes, content type and `Content-Disposition`.
fn file_response(
    bytes: Vec<u8>,
    content_type: &str,
    disposition: &str,
    file_name: &str,
    extra: Option<(&'static str, String)>,
) -> axum::response::Response {
    use axum::http::{HeaderValue, header};
    use axum::response::IntoResponse;
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    if let Ok(v) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, v);
    }
    // The name is a slug and a version, or a fixed file name: nothing to quote.
    if let Ok(v) = HeaderValue::from_str(&format!("{disposition}; filename=\"{file_name}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Some((name, value)) = extra
        && let Ok(v) = HeaderValue::from_str(&value)
    {
        headers.insert(name, v);
    }
    response
}

/// The header saying what a served `kit.gdl` was rendered from.
const RENDERED_FROM_HEADER: &str = "x-kit-gdl-rendered-from";

async fn get_kit_gdl(
    OrgCtx(ctx): OrgCtx,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<axum::response::Response> {
    let (detail, shelf, _) = find_kit(&ctx, &service, &installer, &kit_slug).await?;
    let local = service.bundles().local_kit(&detail.kit.slug);
    let text = super::archive::gdl_text(
        &detail,
        shelf.as_ref(),
        local.as_ref().map(|l| l.root.as_path()),
    )
    .await
    .map_err(internal)?;
    let from = super::archive::rendered_from(&detail).map(|from| {
        (
            RENDERED_FROM_HEADER,
            from.replace(|c: char| !c.is_ascii() || c.is_ascii_control(), " "),
        )
    });
    Ok(file_response(
        text.into_bytes(),
        "text/plain; charset=utf-8",
        "inline",
        super::gdl::KIT_GDL,
        from,
    ))
}

async fn get_kit_manifest(
    OrgCtx(ctx): OrgCtx,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<axum::response::Response> {
    let (detail, shelf, org) = find_kit(&ctx, &service, &installer, &kit_slug).await?;
    let local = service.bundles().local_kit(&detail.kit.slug);
    match super::archive::source_manifest(
        &detail,
        shelf.as_ref(),
        local.as_ref().map(|l| l.root.as_path()),
        installer.reader(),
        org,
    )
    .await
    {
        Ok(Some(found)) => Ok(file_response(
            found.body.into_bytes(),
            super::archive::content_type_of(found.file),
            "inline",
            found.file,
            found
                .kept_copy
                .then(|| ("x-kit-manifest-copy", "the shelf's kept copy".to_owned())),
        )),
        Ok(None) => Err(KitRegistryError::not_found(
            "no manifest describes this kit at the version the library offers",
        )
        .with_resource(kit_slug)
        .create()),
        Err(why) => Err(CanonicalError::internal(format!(
            "the kit's manifest could not be read: {why}"
        ))
        .create()),
    }
}

async fn get_kit_archive(
    OrgCtx(ctx): OrgCtx,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<axum::response::Response> {
    let (mut detail, shelf, org) = find_kit(&ctx, &service, &installer, &kit_slug).await?;
    super::archive::with_tool_descriptions(&mut detail.contents);
    let local = service.bundles().local_kit(&detail.kit.slug);
    let bytes = super::archive::build(
        &detail,
        shelf.as_ref(),
        local.as_ref(),
        installer.reader(),
        org,
    )
    .await
    .map_err(internal)?;
    Ok(file_response(
        bytes,
        "application/gzip",
        "attachment",
        &super::archive::file_name(&detail),
        None,
    ))
}

async fn list_shelf(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Query(page): Query<PageQuery>,
) -> ApiResult<JsonBody<ShelfListDto>> {
    let shelf = installer
        .shelf(&ctx, ctx.subject_tenant_id())
        .await
        .map_err(refused)?;
    let org = Some(
        installer
            .shelf_organization(&ctx, ctx.subject_tenant_id())
            .await,
    );
    let items: Vec<KitDetailDto> = shelf
        .into_iter()
        .map(|kit| shelf_detail(kit, &bundles, org))
        .collect();
    let (items, total) = page_of(items, page);
    Ok(Json(ShelfListDto { items, total }))
}

fn source_of(body: ShelfSourceDto) -> super::shelf::SourceInput {
    super::shelf::SourceInput {
        connection_id: body.connection_id,
        repository: body.repository,
        path: body.path.unwrap_or_default(),
        git_ref: body.git_ref,
        slug: body.slug,
    }
}

async fn preview_shelf_kit(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Json(body): Json<ShelfSourceDto>,
) -> ApiResult<JsonBody<KitDetailDto>> {
    let kit = installer
        .preview_shelf_kit(&ctx, ctx.subject_tenant_id(), source_of(body))
        .await
        .map_err(refused)?;
    // On no shelf yet: nothing serves its files.
    Ok(Json(shelf_detail(kit, &bundles, None)))
}

async fn add_shelf_kit(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Json(body): Json<ShelfSourceDto>,
) -> ApiResult<JsonBody<KitDetailDto>> {
    let kit = installer
        .add_shelf_kit(&ctx, ctx.subject_tenant_id(), source_of(body))
        .await
        .map_err(refused)?;
    let org = installer
        .shelf_organization(&ctx, ctx.subject_tenant_id())
        .await;
    Ok(Json(shelf_detail(kit, &bundles, Some(org))))
}

async fn refresh_shelf_kit(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<JsonBody<KitDetailDto>> {
    let kit = installer
        .refresh_shelf_kit(&ctx, ctx.subject_tenant_id(), &kit_slug)
        .await
        .map_err(refused)?;
    let org = installer
        .shelf_organization(&ctx, ctx.subject_tenant_id())
        .await;
    Ok(Json(shelf_detail(kit, &bundles, Some(org))))
}

async fn remove_shelf_kit(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<StatusCode> {
    installer
        .remove_shelf_kit(&ctx, ctx.subject_tenant_id(), &kit_slug)
        .await
        .map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_platform_shelf(
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Query(page): Query<PageQuery>,
) -> ApiResult<JsonBody<ShelfListDto>> {
    let shelf = installer.platform_shelf().await.map_err(refused)?;
    // No organization is named, so no bundle grant: icons come with the
    // catalogue an organization reads.
    let items: Vec<KitDetailDto> = shelf
        .into_iter()
        .map(|kit| shelf_detail(kit, &bundles, None))
        .collect();
    let (items, total) = page_of(items, page);
    Ok(Json(ShelfListDto { items, total }))
}

async fn preview_platform_shelf_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Json(body): Json<ShelfSourceDto>,
) -> ApiResult<JsonBody<KitDetailDto>> {
    let kit = installer
        .preview_platform_shelf_kit(&ctx, source_of(body))
        .await
        .map_err(refused)?;
    Ok(Json(shelf_detail(kit, &bundles, None)))
}

async fn add_platform_shelf_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Json(body): Json<ShelfSourceDto>,
) -> ApiResult<JsonBody<KitDetailDto>> {
    let kit = installer
        .add_platform_shelf_kit(&ctx, source_of(body))
        .await
        .map_err(refused)?;
    Ok(Json(shelf_detail(kit, &bundles, None)))
}

async fn refresh_platform_shelf_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Extension(bundles): Extension<Arc<KitBundles>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<JsonBody<KitDetailDto>> {
    let kit = installer
        .refresh_platform_shelf_kit(&ctx, &kit_slug)
        .await
        .map_err(refused)?;
    Ok(Json(shelf_detail(kit, &bundles, None)))
}

async fn remove_platform_shelf_kit(
    Extension(ctx): Extension<SecurityContext>,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Path(kit_slug): Path<String>,
) -> ApiResult<StatusCode> {
    installer
        .remove_platform_shelf_kit(&ctx, &kit_slug)
        .await
        .map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The platform's shelf (#1156): kits a platform administrator adds from a
/// repository for every organization.
fn register_platform_shelf_routes(mut router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    router = OperationBuilder::get("/studio-kits/v1/platform-shelf")
        .operation_id("studio_kits.list_platform_shelf")
        .summary("The kits the platform added from repositories for every organization")
        .description(
            "Any signed-in person. Each kit as `GET /catalog/{kit_slug}` describes it, with \
                 `origin`: the platform's connection, repository, directory and ref it was read \
                 from and the commit it is pinned to. Every organization's catalogue lists \
                 them (`shelf` = `platform`), except one of another edition.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_platform_shelf)
        .json_response_with_schema::<ShelfListDto>(openapi, StatusCode::OK, "The shelf")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-kits/v1/platform-shelf/preview")
        .operation_id("studio_kits.probe_platform_shelf_kit")
        .summary("Read a kit for the platform's shelf without adding it")
        .description(
            "Platform administrators only (403 `PLATFORM_ADMIN_REQUIRED`). As \
                 `POST /organization-shelf/preview`, through a connection the platform root \
                 holds. A slug a built-in or official kit has, or one on an organization's own \
                 shelf, is 400 `failed_precondition` (`KIT_SLUG_TAKEN`; for organizations, one \
                 violation per organization, its id as the subject); a kit whose `editions` do \
                 not name this Studio's edition is 400 `failed_precondition` \
                 (`KIT_NOT_IN_EDITION`). A platform kit may run gears beside Studio: \
                 `contents.run_gears` is that section as read and checked (ADR-0077 §3); a gear \
                 another kit already runs is 400 `failed_precondition` (`KIT_GEAR_TAKEN`).",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ShelfSourceDto>(openapi, "Where the kit is")
        .handler(preview_platform_shelf_kit)
        .json_response_with_schema::<KitDetailDto>(openapi, StatusCode::OK, "The kit it would add")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-kits/v1/platform-shelf")
        .operation_id("studio_kits.create_platform_shelf_kit")
        .summary("Add a kit from a repository to the platform's shelf")
        .description(
            "Platform administrators only. Reads the kit as the preview does, pins it, and \
                 keeps it on the platform's shelf, replacing a kit of the same slug there. It \
                 is then installed like any kit: as a base kit (`PUT /base-kits/{kit_slug}`) \
                 or by an organization. The preview's refusals apply.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ShelfSourceDto>(openapi, "Where the kit is")
        .handler(add_platform_shelf_kit)
        .json_response_with_schema::<KitDetailDto>(openapi, StatusCode::OK, "The kit added")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-kits/v1/platform-shelf/{kit_slug}/refresh")
        .operation_id("studio_kits.sync_platform_shelf_kit")
        .summary("Read a platform shelf kit again at its ref and re-pin it")
        .description(
            "Platform administrators only. Installations keep the commit they installed until \
                 they install the kit again. A slug not on the shelf is 404.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .handler(refresh_platform_shelf_kit)
        .json_response_with_schema::<KitDetailDto>(openapi, StatusCode::OK, "The kit, re-pinned")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    OperationBuilder::delete("/studio-kits/v1/platform-shelf/{kit_slug}")
        .operation_id("studio_kits.delete_platform_shelf_kit")
        .summary("Take a kit off the platform's shelf")
        .description(
            "Platform administrators only. A base kit stays: 400 `failed_precondition` \
                 (`KIT_INSTALLED`); uninstall it as a base kit first. Organizations that \
                 installed it keep it at the version they installed; nobody else is offered it. \
                 A slug not on the shelf is 404.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .handler(remove_platform_shelf_kit)
        .no_content_response(StatusCode::NO_CONTENT, "Removed from the shelf")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
}

/// The organization's shelf (ADR-0068 phase 7).
fn register_shelf_routes(mut router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    router = OperationBuilder::get("/studio-kits/v1/organization-shelf")
        .operation_id("studio_kits.list_organization_shelf")
        .summary("The kits an organization added from its own repositories")
        .description(
            "Any member. Each kit as `GET /catalog/{kit_slug}` describes it, with `origin`: \
                 the connection, repository, directory and ref it was read from and the commit \
                 it is pinned to. Only this organization's catalogue lists them.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_shelf)
        .json_response_with_schema::<ShelfListDto>(openapi, StatusCode::OK, "The shelf")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-kits/v1/organization-shelf/preview")
        .operation_id("studio_kits.probe_organization_shelf_kit")
        .summary("Read a kit from a repository without adding it")
        .description(
            "What adding the kit would add: its manifest (`kit.json`, else \
                 `.cf-studio-kit.toml`) read in `path` of `repository` through the \
                 organization's connection `connection_id`, at the newest commit that touched \
                 that directory on `ref`. Nothing is kept. Those who may install kits for the \
                 organization (403 `KIT_ADMIN_REQUIRED`). A connection that is not the \
                 organization's own, a repository it cannot read, a directory with no \
                 manifest or a manifest that does not check is 400; a slug a built-in or \
                 official kit has, or one the platform shelf offers, is 400 \
                 `failed_precondition` (`KIT_SLUG_TAKEN`). A kit that brings code of its own to \
                 run (`run_gears`, a `wasm` function, `services`) is 400 `failed_precondition` \
                 (`KIT_RUN_GEARS_NOT_ALLOWED`): only a platform shelf kit runs code.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .json_request::<ShelfSourceDto>(openapi, "Where the kit is")
        .handler(preview_shelf_kit)
        .json_response_with_schema::<KitDetailDto>(openapi, StatusCode::OK, "The kit it would add")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-kits/v1/organization-shelf")
        .operation_id("studio_kits.create_organization_shelf_kit")
        .summary("Add a kit from a repository to the organization's shelf")
        .description(
            "Reads the kit as `POST /organization-shelf/preview` does, pins it, and keeps it \
                 on the organization's shelf, replacing a kit of the same slug there. It is \
                 then installed like any kit (`PUT /organization-kits/{kit_slug}`, \
                 `PUT /project-kits/{kit_slug}`). The same refusals as the preview.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .json_request::<ShelfSourceDto>(openapi, "Where the kit is")
        .handler(add_shelf_kit)
        .json_response_with_schema::<KitDetailDto>(openapi, StatusCode::OK, "The kit added")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-kits/v1/organization-shelf/{kit_slug}/refresh")
        .operation_id("studio_kits.sync_organization_shelf_kit")
        .summary("Read a shelf kit again at its ref and re-pin it")
        .description(
            "Those who may install kits for the organization. The kit's source is read \
                 again at its ref and pinned to the commit found; an organization or project \
                 that installed the kit keeps the commit it installed until it installs the kit \
                 again. A slug not on the shelf is 404; the preview's refusals apply.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .path_param("kit_slug", "Kit slug")
        .handler(refresh_shelf_kit)
        .json_response_with_schema::<KitDetailDto>(openapi, StatusCode::OK, "The kit, re-pinned")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    OperationBuilder::delete("/studio-kits/v1/organization-shelf/{kit_slug}")
        .operation_id("studio_kits.delete_organization_shelf_kit")
        .summary("Take a kit off the organization's shelf")
        .description(
            "Those who may install kits for the organization. A kit the organization has \
                 installed stays: 400 `failed_precondition` (`KIT_INSTALLED`); uninstall it \
                 first. A slug not on the shelf is 404.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .path_param("kit_slug", "Kit slug")
        .handler(remove_shelf_kit)
        .no_content_response(StatusCode::NO_CONTENT, "Removed from the shelf")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
}

/// One Inbox source a kit brings (ADR-0068 §6).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitInboxSourceQueryDto {
    pub kit_slug: String,
    /// The kit's name, for the person: an item says which kit it comes from.
    pub kit_name: String,
    /// The version installed.
    pub kit_version: String,
    pub id: String,
    pub label: String,
    /// `query`: `query` is run over the kit's objects. `endpoint`: `path` is
    /// called, and answers `{items: [{id, title?, …}]}` for the caller.
    /// `studio`: one of the sources studio-user's Inbox reads itself, a
    /// kit's gear registers by its id, on while its kit is installed for the
    /// whole organization.
    pub kind: String,
    /// For a `query` source, the body `POST /studio-domain-model/v1/query`
    /// takes; the string `"$me"` in it is the person whose Inbox is read.
    /// `null` for an `endpoint` source.
    pub query: serde_json::Value,
    /// For an `endpoint` source: the gear's route, `GET`, called as the
    /// person whose Inbox is read.
    pub path: Option<String>,
    /// An item's title; `{field}` is a field of the row.
    pub title: Option<String>,
    /// The row's field naming the workspace an item is in.
    pub workspace_field: Option<String>,
    /// Which screen and tool answer an item; null when the source names
    /// none, and an item opens the kit's workspace.
    pub destination: Option<KitInboxDestinationDto>,
    /// The studio-events subject types whose events may change what the
    /// source holds (`review_request`): the portal reads the Inbox count
    /// again on one. Empty when the source names none.
    pub moves_on: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitInboxSourceListDto {
    pub items: Vec<KitInboxSourceQueryDto>,
    pub total: u32,
}

async fn list_inbox_sources(
    OrgCtx(ctx): OrgCtx,
    Extension(installer): Extension<Arc<KitInstaller>>,
    Query(page): Query<PageQuery>,
) -> ApiResult<JsonBody<KitInboxSourceListDto>> {
    let sources = installer
        .inbox_sources(&ctx, ctx.subject_tenant_id())
        .await
        .map_err(refused)?;
    let items: Vec<KitInboxSourceQueryDto> = sources
        .into_iter()
        .map(|s| KitInboxSourceQueryDto {
            kit_slug: s.kit_slug,
            kit_name: s.kit_name,
            kit_version: s.kit_version,
            kind: s.source.kind().to_owned(),
            id: s.source.id,
            label: s.source.label,
            query: s.source.query.unwrap_or_default(),
            path: s.source.path,
            title: s.source.title,
            workspace_field: s.source.workspace_field,
            destination: s.source.destination.map(Into::into),
            moves_on: s.source.moves_on,
        })
        .collect();
    let (items, total) = page_of(items, page);
    Ok(Json(KitInboxSourceListDto { items, total }))
}

/// The kits' Inbox sources (ADR-0068 §6).
fn register_inbox_routes(router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    OperationBuilder::get("/studio-kits/v1/inbox-sources")
        .operation_id("studio_kits.list_inbox_sources")
        .summary("The Inbox sources of the kits installed for an organization")
        .description(
            "Any member. Each source a kit installed for the whole organization (a base kit or \
             its own) declares (ADR-0068 §6), and the `endpoint` sources of a built-in kit a \
             project may install on its own: a `query` over the kit's objects that says what \
             waits on whom (`\"$me\"` is the person whose Inbox is read), or an `endpoint`, a \
             gear's route that answers the person's items, or `studio`, one of Studio's own \
             sources (review requests, pull requests) that the kit turns on; how an item is \
             titled, and the kit \
             it comes from. studio-user's Inbox runs them as the person.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_inbox_sources)
        .json_response_with_schema::<KitInboxSourceListDto>(openapi, StatusCode::OK, "The sources")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
}

async fn list_installations(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Path(project_id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<JsonBody<KitInstallationListDto>> {
    let items = service
        .list_installations(&ctx, project_id)
        .await
        .map_err(internal)?;
    let items: Vec<KitInstallationDto> = items.into_iter().map(Into::into).collect();
    let (items, total) = page_of(items, page);
    Ok(Json(KitInstallationListDto { items, total }))
}

async fn request_installation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<RequestKitInstallationDto>,
) -> ApiResult<JsonBody<KitInstallationDto>> {
    let value = service
        .request_installation(
            &ctx,
            project_id,
            &body.kit_slug,
            &body.version,
            &body.install_mode,
            body.scope.as_deref().unwrap_or_default(),
        )
        .await
        .map_err(|error| {
            KitRegistryError::invalid_argument()
                .with_constraint(error.to_string())
                .create()
        })?;
    Ok(Json(value.into()))
}

async fn remove_installation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Path((project_id, kit_slug)): Path<(Uuid, String)>,
) -> ApiResult<StatusCode> {
    service
        .remove_installation(&ctx, project_id, &kit_slug)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// A missing bridge or a stopped IDE is an expected state, not a defect: the
/// repository set only exists while a session runs. 503 lets the portal say
/// "open the IDE first" instead of surfacing an internal error.
fn session_unavailable(error: anyhow::Error) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(format!("project repositories are unavailable: {error:#}"))
        .create()
}

async fn list_repositories(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Path(project_id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<JsonBody<ProjectRepositoryListDto>> {
    let items = service
        .list_repositories(&ctx, project_id)
        .await
        .map_err(session_unavailable)?;
    let items: Vec<ProjectRepositoryDto> = items.into_iter().map(Into::into).collect();
    let (items, total) = page_of(items, page);
    Ok(Json(ProjectRepositoryListDto { items, total }))
}

async fn materialize_installation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Path((project_id, kit_slug)): Path<(Uuid, String)>,
    Json(body): Json<MaterializeKitInstallationDto>,
) -> ApiResult<JsonBody<KitInstallationDto>> {
    let value = service
        .materialize_installation(&ctx, project_id, &kit_slug, body.repository_id)
        .await
        .map_err(|error| {
            if error.is::<super::service::SessionUnavailable>() {
                session_unavailable(error)
            } else if error.is::<super::service::NotRequested>() {
                KitRegistryError::not_found(error.to_string())
                    .with_resource(kit_slug.clone())
                    .create()
            } else {
                internal(error)
            }
        })?;
    Ok(Json(value.into()))
}

async fn report_materialization(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Path((project_id, kit_slug)): Path<(Uuid, String)>,
    Json(body): Json<ReportKitMaterializationDto>,
) -> ApiResult<JsonBody<KitInstallationDto>> {
    let failure = match body.status.as_str() {
        "installed" => None,
        "failed" => Some(
            body.failure_reason
                .filter(|reason| !reason.trim().is_empty())
                .unwrap_or_else(|| "the IDE reported a failure without a reason".to_owned()),
        ),
        _ => {
            return Err(KitRegistryError::invalid_argument()
                .with_constraint("status must be \"installed\" or \"failed\"")
                .create());
        }
    };
    let value = service
        .report_materialization(
            &ctx,
            project_id,
            &kit_slug,
            &body.repository_id,
            body.repository_label,
            failure,
        )
        .await
        .map_err(|error| {
            KitRegistryError::invalid_argument()
                .with_constraint(error.to_string())
                .create()
        })?
        .ok_or_else(|| {
            KitRegistryError::not_found("the project has not requested this kit")
                .with_resource(kit_slug.clone())
                .create()
        })?;
    Ok(Json(value.into()))
}

async fn reconcile_installation(
    Extension(ctx): Extension<SecurityContext>,
    Extension(service): Extension<Arc<KitRegistryService>>,
    Path((project_id, kit_slug)): Path<(Uuid, String)>,
) -> ApiResult<JsonBody<KitInstallationDto>> {
    let value = service
        .reconcile_installation(&ctx, project_id, &kit_slug)
        .await
        .map_err(session_unavailable)?;
    Ok(Json(value.into()))
}

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Arc<KitRegistryService>,
    installer: Arc<KitInstaller>,
    access: OrgAccess,
) -> Router {
    router = register_installer_routes(router, openapi);
    router = register_shelf_routes(router, openapi);
    router = register_platform_shelf_routes(router, openapi);
    router = register_inbox_routes(router, openapi);
    router = super::edition::register_edition_route(router, openapi);
    router = OperationBuilder::get("/studio-kits/v1/catalog")
        .operation_id("studio_kits.list_catalog")
        .summary("List kits available to Constructor Studio")
        .description(
            "Returns the kits this deployment knows about — name, slug and where \
             the canonical repository is. The kit's files stay in Git; this is \
             the metadata about them. With `organization_id`, that organization's own \
             kits (the `organization` shelf) are listed too; nobody else's ever are.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            "An organization whose own kits to list as well",
            "string",
        )
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .query_param_typed(
            "shelf",
            false,
            "Only this shelf: builtin, official or organization",
            "string",
        )
        .query_param_typed(
            "include",
            false,
            "`contents`: each listed kit's contents too (`details`)",
            "string",
        )
        .handler(catalogue)
        .json_response_with_schema::<KitListDto>(openapi, StatusCode::OK, "Kit catalogue")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/catalog/{kit_slug}")
        .operation_id("studio_kits.get_kit")
        .summary("One kit of the library and what is inside it")
        .description(
            "Any signed-in user. The catalogue entry and what the kit brings, by the sections \
             of its manifest (ADR-0068 §3): screens, types, rules, functions, services, inbox \
             sources, MCP tools, permissions, the material `cfs` writes into a checkout, the \
             artifact kinds it covers and its docs. Every list is present, empty when the kit \
             brings none. `manifest` says where the description came from: `built-in` \
             (compiled into Studio), `.cf-studio-kit.toml` (a copy of the official kit's \
             manifest at the pinned version; never fetched on request) or null when nothing \
             reliable describes it, such as a kit pinned to another version by the \
             deployment. A kit of the organization's own shelf (`organization_id`, the \
             caller's home when absent) is described from the manifest kept at its pinned \
             commit (`kit.json` or `.cf-studio-kit.toml`), with `origin` saying where it came \
             from. A slug the library does not hold is 404.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .handler(get_kit)
        .json_response_with_schema::<KitDetailDto>(
            openapi,
            StatusCode::OK,
            "The kit and its contents",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/catalog/{kit_slug}/kit.gdl")
        .operation_id("studio_kits.get_kit_gdl")
        .summary("A kit's manifest as kit.gdl")
        .description(
            "Any signed-in user, for a kit `GET /catalog/{kit_slug}` describes. The kit's \
             manifest in the GDL 1.7 shape of ADR-0068 §3 (`kit(slug, name, version, levels, \
             types = [kit_type(...)], tabs = [kit_tab(...)], mcp_tools, gears, permissions, \
             material, ...)`), as text. A kit with an authored `kit.gdl` (a bundle kit) gets \
             it as written; every other kit's is rendered by the server from the manifest \
             Studio read (a built-in kit's compiled-in `kit.json` and its screens, an official \
             kit's `.cf-studio-kit.toml` copy, an organization kit's kept manifest), which its \
             first line and the `x-kit-gdl-rendered-from` header say. Nothing is fetched.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .handler(get_kit_gdl)
        .text_response(StatusCode::OK, "The kit.gdl", "text/plain")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/catalog/{kit_slug}/manifest")
        .operation_id("studio_kits.get_kit_manifest")
        .summary("A kit's source manifest, as written")
        .description(
            "Any signed-in user. The manifest the kit is described by, as written: a built-in \
             kit's compiled-in `kit.json` (`application/json`), an official kit's \
             `.cf-studio-kit.toml` at the pinned version (`application/toml`), an organization \
             kit's manifest read from its repository at the pinned commit through its \
             connection (its `kit.json` as the shelf keeps it when the repository does not \
             answer, marked by `x-kit-manifest-copy`), a bundle kit's `kit.gdl`. The file name \
             is in `Content-Disposition` and in `source_manifest` of `GET \
             /catalog/{kit_slug}`. 404 when no manifest describes the kit (an official kit \
             pinned to another version).",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .handler(get_kit_manifest)
        .text_response(StatusCode::OK, "The source manifest", "text/plain")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/catalog/{kit_slug}/archive")
        .operation_id("studio_kits.get_kit_archive")
        .summary("An archive of a kit's contents")
        .description(
            "Any signed-in user. A `.tar.gz` (`application/gzip`, `attachment; \
             filename=\"<slug>-<version>.tar.gz\"`) with everything under `<slug>/`: \
             `README.md` (what is here and what is missing), `kit.gdl` (authored or rendered), \
             the source manifest as written, `model/overlay.json` (the model overlay as \
             written) and `model/contents.json` (its types with GTS id, new or existing, \
             fields), `claims.json` (gear claims, MCP tools, Inbox sources, rules, functions, \
             permissions), `material/…` (the files `cfs` writes into a checkout, read from the \
             kit's repository at its pinned commit: an official kit through the organization's \
             first GitHub connection, an organization's kit through the connection its shelf \
             names) and `mfe/<package>/…` (the bundles it serves at run time). A built-in \
             kit's screens ship in Studio's portal image and are not included. A repository \
             that does not answer leaves its files out and the README says why. At most 8 MiB \
             a file, 64 MiB and 2000 files in all, 60 s of repository reads; every path is \
             relative with no `..`.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("kit_slug", "Kit slug")
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .handler(get_kit_archive)
        .text_response(StatusCode::OK, "The archive", "application/gzip")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/projects/{project_id}/installations")
        .operation_id("studio_kits.list_project_installations")
        .summary("List desired kit installations for a project")
        .description(
            "Returns the kits a project wants installed. Desired state only: \
             materializing the files into a checkout is `cfs`'s job.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_installations)
        .json_response_with_schema::<KitInstallationListDto>(
            openapi,
            StatusCode::OK,
            "Project kit installations",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-kits/v1/projects/{project_id}/installations")
        .operation_id("studio_kits.request_installation")
        .summary("Request a registered kit for a project")
        .description("Records desired state as pending. A trusted cfs runner materializes it in a later phase.")
        .tag("StudioKits").authenticated().require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .json_request::<RequestKitInstallationDto>(openapi, "Kit installation request")
        .handler(request_installation)
        .json_response_with_schema::<KitInstallationDto>(openapi, StatusCode::OK, "Requested installation")
        .error_400(openapi).error_401(openapi).error_403(openapi).error_500(openapi).register(router, openapi);

    router = OperationBuilder::post(
        "/studio-kits/v1/projects/{project_id}/installations/{kit_slug}/materialize",
    )
    .operation_id("studio_kits.materialize_installation")
    .summary("Install a requested kit in the project's running IDE")
    .description(
        "Calls the IDE's S2S-token-gated runner. The kit and Git ref are independently \
         validated by the IDE. 503 when the IDE could not do it -- no running session, or the \
         session's install failed (the row records why) -- as `reconcile` and `repositories` \
         answer; 404 when the project never requested the kit.",
    )
    .tag("StudioKits")
    .authenticated()
    .require_license_features::<License>([])
    .path_param("project_id", "Project tenant id")
    .path_param("kit_slug", "Registered kit slug")
    .json_request::<MaterializeKitInstallationDto>(openapi, "Optional target repository")
    .handler(materialize_installation)
    .json_response_with_schema::<KitInstallationDto>(
        openapi,
        StatusCode::OK,
        "Materialized installation",
    )
    .error_401(openapi)
    .error_403(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .error_503(openapi)
    .register(router, openapi);

    router = OperationBuilder::post(
        "/studio-kits/v1/projects/{project_id}/installations/{kit_slug}/materializations",
    )
    .operation_id("studio_kits.create_materialization")
    .summary("Record how an install the IDE ran itself went")
    .description("For an IDE the backend cannot call -- a desktop -- which installs the requested kit into its own checkout with its own cfs. Updates the installation and its repository row exactly as a materialize through a session would.")
    .tag("StudioKits")
    .authenticated()
    .require_license_features::<License>([])
    .path_param("project_id", "Project tenant id")
    .path_param("kit_slug", "Registered kit slug")
    .json_request::<ReportKitMaterializationDto>(openapi, "The repository and the outcome")
    .handler(report_materialization)
    .json_response_with_schema::<KitInstallationDto>(openapi, StatusCode::OK, "Updated installation")
    .error_400(openapi)
    .error_401(openapi)
    .error_403(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    router = OperationBuilder::post(
        "/studio-kits/v1/projects/{project_id}/installations/{kit_slug}/reconcile",
    )
    .operation_id("studio_kits.reconcile_installation")
    .summary("Materialize this kit wherever its scope says it belongs")
    .description("Idempotent: repositories already carrying the requested version are skipped, so this is the call that picks up a repository added after the kit was installed. Requires a running session.")
    .tag("StudioKits")
    .authenticated()
    .require_license_features::<License>([])
    .path_param("project_id", "Project tenant id")
    .path_param("kit_slug", "Registered kit slug")
    .handler(reconcile_installation)
    .json_response_with_schema::<KitInstallationDto>(openapi, StatusCode::OK, "Reconciled installation")
    .error_401(openapi)
    .error_403(openapi)
    .error_500(openapi)
    .register(router, openapi);

    router = OperationBuilder::get("/studio-kits/v1/projects/{project_id}/repositories")
        .operation_id("studio_kits.list_project_repositories")
        .summary("List the repositories the project's running IDE has mounted")
        .description("Live view from the IDE, not stored state: the project repository is listed first and is the target a materialize call without repositoryId will use. Requires a running session.")
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param_typed("offset", false, "Zero-based index of the first item", "integer")
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_repositories)
        .json_response_with_schema::<ProjectRepositoryListDto>(
            openapi,
            StatusCode::OK,
            "Project repositories",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // The kit-runtime port over REST, for a kit gear beside Studio
    // (studio-kits §3.23 step 3): the routes the ports crate's `remote`
    // implementations call, over the ports a kit function has in process.
    router = studio_kit_ports::runtime_api::register_routes(
        router,
        openapi,
        kit_runtime_served(&installer, &access),
    );

    OperationBuilder::delete("/studio-kits/v1/projects/{project_id}/installations/{kit_slug}")
        .operation_id("studio_kits.remove_installation")
        .summary("Remove a project's desired kit installation")
        .description(
            "Stops a project wanting a kit. Files already materialized into a \
             checkout are left alone.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .path_param("kit_slug", "Kit slug")
        .handler(remove_installation)
        .no_content_response(StatusCode::NO_CONTENT, "Installation removed")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi)
        .layer(Extension(service.bundles()))
        .layer(Extension(service))
        .layer(Extension(installer))
        .layer(Extension(access))
}

/// What the kit-runtime port's REST routes act through: the ports a kit
/// function has in process, and the check of the gear that calls them.
fn kit_runtime_served(installer: &Arc<KitInstaller>, access: &OrgAccess) -> Served {
    Served {
        objects: Arc::new(super::runtime::PortObjects(Arc::new(
            super::runtime::InstallerRuntime(Arc::clone(installer)),
        ))),
        access: Arc::new(super::runtime::PortAccess(access.clone())),
        gears: Arc::new(GearIdentityPending),
        refused: super::runtime::port_refused,
    }
}

/// Studio's check of a kit gear calling the kit-runtime port over REST,
/// until it can verify one: every call is refused (403
/// `KIT_GEAR_UNVERIFIED`). A gear's platform-plane token is a projected
/// `kube` service-account token, which Studio cannot verify before it links
/// the `k8s-auth` support (§3.23 step 2's blocker); the kit egress check
/// (step 6) maps a verified token to its kit and replaces this. No gear runs
/// beside Studio before then, so nothing is refused that should pass.
struct GearIdentityPending;

#[async_trait::async_trait]
impl KitGearCheck for GearIdentityPending {
    async fn admit(&self, _token: Option<&str>, _kit: Option<&str>) -> Result<(), CanonicalError> {
        Err(KitRegistryError::permission_denied()
            .with_reason(KIT_GEAR_UNVERIFIED)
            .create())
    }
}

#[cfg(test)]
#[path = "rest_tests.rs"]
mod platform_shelf_tests;

#[cfg(test)]
mod kit_runtime_tests {
    use studio_kit_ports::runtime_api::{KIT_GEAR_UNVERIFIED, KitGearCheck};

    use super::GearIdentityPending;

    #[tokio::test]
    async fn no_kit_gear_is_admitted_before_studio_can_verify_one() {
        for (token, kit) in [
            (None, None),
            (Some("a-token"), None),
            (Some("a-token"), Some("fx-notes-phase")),
        ] {
            let refused = GearIdentityPending.admit(token, kit).await.unwrap_err();
            assert_eq!(refused.status_code(), 403);
            let problem = toolkit_canonical_errors::Problem::from(refused);
            assert_eq!(problem.context["reason"], KIT_GEAR_UNVERIFIED);
        }
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;
    use crate::kit_registry::testing::{NOTES, SHARED, fake_kits};

    fn bundles() -> KitBundles {
        KitBundles::new(Vec::new(), b"a key of sixteen bytes or more".to_vec())
    }

    #[test]
    fn the_catalogue_entry_carries_the_kits_icon() {
        let _kits = fake_kits();
        let kit = super::super::service::builtin_catalogue()
            .into_iter()
            .find(|k| k.slug == NOTES)
            .unwrap();
        let dto = kit_dto(&super::super::contents::describe(kit), &bundles(), None);
        assert_eq!(dto.icon.as_deref(), Some("lucide:notebook"));
        assert_eq!(dto.icon_url, None, "a lucide icon is drawn by the shell");
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["icon"], "lucide:notebook");
    }

    #[test]
    fn a_described_kit_carries_its_icon_and_where_a_bundled_one_is_served() {
        let _kits = fake_kits();
        let org = Uuid::new_v4();
        let b = bundles();
        let mut kit = super::super::service::builtin_catalogue().remove(0);
        kit.slug = "hello-kit".into();
        kit.shelf = super::super::service::SHELF_ORGANIZATION.into();
        kit.source = "github".into();
        kit.icon = Some("mfe/hello/kit.svg".into());
        let detail = KitDetail {
            kit: kit.clone(),
            contents: super::super::contents::KitContents::default(),
            manifest: None,
        };
        let dto = detail_dto(detail, &b, Some(org));
        assert_eq!(dto.kit.icon.as_deref(), Some("mfe/hello/kit.svg"));
        let grant = b.org_grant(org, "hello-kit", &kit.default_version);
        assert_eq!(
            dto.kit.icon_url,
            Some(format!(
                "/cf/studio-kits/v1/kits/hello-kit/{}/mfe/{grant}/hello/kit.svg",
                kit.default_version
            ))
        );
    }

    #[test]
    fn an_installed_kit_starts_without_an_icon_until_its_entry_is_found() {
        let _kits = fake_kits();
        let dto: InstalledKitDto = InstalledKit {
            kit_slug: NOTES.into(),
            version: "1".into(),
            shelf: "builtin".into(),
            kind: super::super::installed::KIND_BASE,
            installed_by: None,
            installed_at: None,
            by_default: true,
            retired: false,
        }
        .into();
        assert_eq!(dto.icon, None);
        assert_eq!(dto.icon_url, None);
        assert!(dto.available_in_deployment);
    }

    fn installed(slug: &str) -> InstalledKitDto {
        InstalledKit {
            kit_slug: slug.into(),
            version: "1".into(),
            shelf: "builtin".into(),
            kind: super::super::installed::KIND_BASE,
            installed_by: None,
            installed_at: None,
            by_default: true,
            retired: false,
        }
        .into()
    }

    /// ADR-0079 §5: the portal is told which kits the deployment runs, on
    /// the installed list and in the library alike.
    #[test]
    fn a_switched_off_kit_is_not_available_in_the_deployment() {
        let _kits = fake_kits();
        // Every kit but one no other kit requires.
        let on: std::collections::BTreeSet<String> = crate::composition::known_kits()
            .into_iter()
            .filter(|k| k != SHARED)
            .collect();
        crate::composition::with(crate::composition::Composition::Only(on), || {
            assert!(!installed(SHARED).available_in_deployment);
            assert!(installed(NOTES).available_in_deployment);
            let library: Vec<KitDto> = super::super::service::builtin_catalogue()
                .into_iter()
                .map(KitDto::from)
                .collect();
            let shared = library.iter().find(|k| k.slug == SHARED).unwrap();
            assert!(!shared.available_in_deployment);
            assert!(
                library
                    .iter()
                    .filter(|k| k.slug != SHARED)
                    .all(|k| k.available_in_deployment)
            );
            // A kit this build does not link (an official or an
            // organization's) is not the switch's to govern.
            assert!(installed("hello-kit").available_in_deployment);
        });
    }
}
