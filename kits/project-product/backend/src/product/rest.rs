//! REST surface of studio-product: a project's product, the repository it
//! is written to, and the Gearbox engine behind both.
//!
//! These routes lived under `/studio-components-catalog/v1/` until the product
//! became a gear of its own. Two of the old paths stay, registered here: an IDE
//! released before the move reads the corpus catalogue from the old path, and
//! a desktop corpus clone keeps the URL it was cloned from (see
//! [`register_legacy_routes`]).

use std::sync::Arc;

use axum::extract::{Path, Query, Request};
use axum::response::Response;
use axum::{Extension, Router};
use serde_json::Value;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::gearbox::{GearRoot, Gearbox, PROFILES, PreviewInput, Scope};
use super::service::ProductService;
use crate::org_scope::OrgCtx;
use studio_kit_ports::catalog_graph::gts::GtsNode;

#[path = "explanations_rest.rs"]
mod explanations_rest;

#[path = "descriptions_rest.rs"]
mod descriptions_rest;

#[path = "check_task.rs"]
pub(super) mod check_task;

#[path = "description_ops_rest.rs"]
mod description_ops_rest;

#[path = "gear_match_rest.rs"]
mod gear_match_rest;

#[path = "assembly_rest.rs"]
mod assembly_rest;

#[path = "gear_match_usage_rest.rs"]
mod gear_match_usage_rest;

#[path = "gear_match_settings_rest.rs"]
mod gear_match_settings_rest;

/// Errors attributable to a product resource.
#[resource_error(gts_id!("cf.studio._.product.v1~"))]
pub struct StudioProductError;

/// A write that did not happen, as a problem: 400 `failed_precondition`
/// `CONNECTION_NOT_OWNED` when its connection is not the organization's
/// (`cpt-studio-constraint-connector-own-connections`), else 400 with `what`
/// and the cause.
/// Where a product description is saved: `(open_pr, onto_base)`. What the
/// caller asked for, else what the repository's `share_mode` says -- the
/// same rule the IDE's Share follows, so a desktop opening the project finds
/// the description on the branch it checks out whenever the project commits
/// there directly.
pub(super) fn save_mode(
    open_pr: Option<bool>,
    onto_base: Option<bool>,
    share: Option<studio_kit_ports::sources::ShareMode>,
) -> (bool, bool) {
    use studio_kit_ports::sources::ShareMode;
    if open_pr.is_some() || onto_base.is_some() {
        let open_pr = open_pr.unwrap_or(false);
        return (open_pr, onto_base.unwrap_or(false) && !open_pr);
    }
    match share {
        Some(ShareMode::Branch) => (false, true),
        Some(ShareMode::PullRequest) => (true, false),
        None => (false, false),
    }
}

pub(super) fn write_problem(what: &str, e: &anyhow::Error) -> CanonicalError {
    use studio_kit_ports::connectors::{CONNECTION_NOT_OWNED, NotOwned};
    if let Some(refused) = e.downcast_ref::<NotOwned>() {
        return StudioProductError::failed_precondition()
            .with_precondition_violation(
                format!("connection:{}", refused.holder),
                format!("{what}: {refused}"),
                CONNECTION_NOT_OWNED,
            )
            .create();
    }
    StudioProductError::invalid_argument()
        .with_constraint(format!("{what}: {e:#}"))
        .create()
}

/// Service handle, injected into the handlers.
#[derive(Clone)]
pub struct Product {
    pub service: Arc<ProductService>,
    /// Resolved per request: the corpus relay checks sign-ins through the
    /// AuthN resolver.
    hub: Arc<ClientHub>,
    /// Product previews; `None` when no corpus workdir is configured.
    gearbox: Option<Arc<Gearbox>>,
}

impl Product {
    pub fn new(
        service: Arc<ProductService>,
        hub: Arc<ClientHub>,
        gearbox: Option<Arc<Gearbox>>,
    ) -> Self {
        Self {
            service,
            hub,
            gearbox,
        }
    }

    /// The corpus a request in `tenant` reads (ADR-0046): its organization's,
    /// with the organization's own gear repositories read in when due (or
    /// `now`), else the platform's.
    async fn scope(&self, ctx: &SecurityContext, tenant: Uuid, now: bool) -> Scope {
        let gearbox = self.gearbox.as_ref()?;
        // The organization, on the core's proof that the caller reaches it.
        let org = studio_kit_ports::reach::reach_organization_of(&self.hub, ctx, tenant)
            .await
            .ok();
        super::gear_roots::scope_for(gearbox, &self.hub, org.as_ref(), now).await
    }

    /// The core's proof that the caller reaches the organization `project`
    /// hangs under (ADR-0079 Amendment 3): what a read or write through the
    /// project's connections acts on. Refused, it is 404: "not yours" and
    /// "not there" are one answer.
    pub(super) async fn reach(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> ApiResult<studio_kit_ports::reach::Reached> {
        use studio_kit_ports::reach::NotReached;
        match studio_kit_ports::reach::reach_organization_of(&self.hub, ctx, project).await {
            Ok(reached) => Ok(reached),
            Err(NotReached::Refused(_)) => Err(StudioProductError::not_found(format!(
                "there is no project {project} for this caller"
            ))
            .with_resource("project")
            .create()),
            Err(NotReached::Unavailable(why)) => Err(CanonicalError::service_unavailable()
                .with_detail(why)
                .create()),
        }
    }

    /// The project's home repository, checked out (ADR-0060 §6). `Ok(None)`
    /// when the project has none the server reads; an error while it is
    /// still being cloned.
    async fn home(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project: Uuid,
    ) -> anyhow::Result<Option<super::gearbox::HomeCheckout>> {
        self.home_with(reached, project, false).await
    }

    /// [`Self::home`], fetched first when `fetch`: only a queued check does,
    /// a request reads the server's clone as it is.
    pub(super) async fn home_with(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project: Uuid,
        fetch: bool,
    ) -> anyhow::Result<Option<super::gearbox::HomeCheckout>> {
        let (Some(gearbox), Ok(repositories), Ok(am), Ok(checkouts)) = (
            self.gearbox.as_ref(),
            self.hub
                .get::<dyn studio_kit_ports::repositories::Repositories>(),
            self.hub
                .get::<dyn account_management_sdk::AccountManagementClient>(),
            self.hub
                .get::<dyn studio_kit_ports::checkout::ProjectCheckout>(),
        ) else {
            return Ok(None);
        };
        super::project_roots::home_checkout(
            gearbox,
            repositories.as_ref(),
            checkouts.as_ref(),
            am.as_ref(),
            reached,
            project,
            fetch,
        )
        .await
        .transpose()
    }

    fn gearbox(&self) -> ApiResult<&Arc<Gearbox>> {
        self.gearbox.as_ref().ok_or_else(|| {
            CanonicalError::service_unavailable()
                .with_detail(
                    "product previews are not available in this deployment \
                     (STUDIO_GEARBOX_WORKDIR is not set)",
                )
                .create()
        })
    }
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// One record of a project's product: its gear repository or its product.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductRecordDto {
    /// GTS type id, e.g. `gts.cf.studio.catalog.project_product.v1~`.
    pub type_id: String,
    /// Deterministic instance id, keyed on the project.
    pub instance_id: String,
    #[schema(value_type = Object)]
    pub value: Value,
}

/// Zero or one record: a project with none has simply not made one yet.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductRecordListDto {
    pub nodes: Vec<ProductRecordDto>,
    /// Always false: a project has at most one of each record.
    #[serde(default)]
    pub truncated: bool,
}

fn to_dtos(nodes: Vec<GtsNode>) -> Vec<ProductRecordDto> {
    nodes
        .into_iter()
        .map(|n| ProductRecordDto {
            type_id: n.type_id.to_string(),
            instance_id: n.instance_id,
            value: n.value,
        })
        .collect()
}

/// One file of a scaffolded gear: sent in to be written, or handed back to say
/// what was written — which is why it is both halves of the contract.
#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct ScaffoldFileDto {
    pub path: String,
    pub content: String,
}

/// Write a scaffolded gear skeleton into the project's connected gear repo.
///
/// `files` is optional, and leaving it out is the ordinary case: the canonical
/// skeleton is generated here (`skeleton.rs`) from `capability` and the rest.
/// It used to be required, which meant the layout of a gear was known only to
/// whatever client had a copy of it — so "create a new gear" could not be asked
/// for without a browser, and a second copy of the layout was the price of
/// asking any other way.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ScaffoldRequest {
    /// Gear slug, used for the branch name `scaffold/<slug>`. With no `files`
    /// it is also what the skeleton is generated from, and what the gear's
    /// directory and crate are named after.
    pub slug: String,
    /// Explicit files to write. Omit to have the canonical skeleton generated.
    pub files: Option<Vec<ScaffoldFileDto>>,
    /// What the gear is being built for; named in its manifest and its PRD.
    pub app_title: Option<String>,
    /// The PRD's opening sentence. Omitted falls back to the capability-gap one.
    pub problem: Option<String>,
    /// Provenance note for the manifest and the crate header.
    pub origin: Option<String>,
    /// One line saying what the gear is, for its manifest description.
    /// Omitted falls back to `problem`.
    pub summary: Option<String>,
    /// When to reach for the gear; written into the description as "Use when ...".
    pub use_when: Option<String>,
    /// Directory the gear's own directory goes under (default `gears`). A
    /// shared store usually groups them — `gears/system`, `gears/bss`.
    pub parent_dir: Option<String>,
    /// Return the files that WOULD be written and touch nothing. Lets a caller
    /// show them first without a second generator to keep in step.
    pub dry_run: Option<bool>,
    /// Open a pull request back into the base branch (default false).
    pub open_pr: Option<bool>,
    /// The shape of the gear: `service` (default), `minimal` or `plugin`.
    /// With the Gearbox engine configured, it writes the gear's `gear.gdl`.
    pub gear_kind: Option<String>,
    /// For a `plugin`: the host whose extension point it fills, by crate
    /// name (`cf-gears-authn-resolver`), from `GET /gearbox/extension-points`.
    pub plugin_host: Option<String>,
    /// For a `plugin` whose host declares more than one extension point: which
    /// one, by its GTS spec id, from `GET /gearbox/extension-points`.
    pub plugin_spec: Option<String>,
    /// The subsystem the gear belongs to (`bss`, `gen-ai`), written into its
    /// `gear.gdl` and `gear.toml`; omitted is `platform`. Ignored with `files`.
    pub category: Option<String>,
    /// Capability keys the gear provides, written into its `gear.toml`, so the
    /// gear declares them once the catalogue syncs it (`auth`, `storage`).
    /// Ignored with `files`.
    pub capabilities: Option<Vec<String>>,
}

/// Whether product previews can run here, and against which gear corpus.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxCatalogueDto {
    /// The source id the corpus's gears are joined on; every descriptor's
    /// `source` names it.
    pub source_id: String,
    /// `owner/repo@ref` of the checkout, as a person reads it.
    pub corpus: String,
    /// The repository the corpus is checked out from, without credentials.
    pub corpus_url: String,
    pub corpus_ref: String,
    pub corpus_commit: Option<String>,
    /// Whether cloning it takes a token. This backend never hands one out, so
    /// an IDE cannot clone such a corpus itself.
    pub corpus_needs_token: bool,
    /// Set when it does: the gateway-rooted path to clone the corpus through
    /// this backend with the member's Studio token, the corpus's own token
    /// attached upstream. Read-only.
    pub corpus_clone_path: Option<String>,
    /// Every root the catalogue was read from, in the engine's order
    /// (ADR-0046): an IDE brings in each under its `source_id`. The `corpus_*`
    /// fields above are the first, for an IDE that reads one.
    pub roots: Vec<GearboxRootDto>,
    /// The roots read out of the organization's projects' own repositories
    /// (their product.gdl's `path(...)` sources), by source id: the project's
    /// own gears. Not in `roots`, because an IDE has the project open already
    /// and must not clone it a second time as a corpus.
    #[serde(default)]
    pub project_sources: Vec<String>,
    /// Whose each of `project_sources` is: the projects whose product file
    /// was read from the repository and branch the root is in, by source id.
    /// Several when projects share a repository. A screen about one project
    /// calls only its own roots' gears "this project's".
    #[serde(default)]
    pub project_source_owners: std::collections::BTreeMap<String, Vec<String>>,
    /// The organization's project sources the last read could not read, and
    /// why: their gears are missing from the catalogue (or are the last ones
    /// read), not absent.
    #[serde(default)]
    pub unreadable: Vec<UnreadableSourceDto>,
    /// `gearbox catalogue --format json` verbatim: `gears` by id, each a
    /// `GearDescriptor`, plus `contracts`, `sources` and `diagnostics`.
    pub catalogue: Value,
}

/// A project source the server could not read, and why ("the token for
/// connection 'X' is not readable -- it may belong to another user").
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct UnreadableSourceDto {
    /// The project it belongs to; absent when the organization's projects
    /// could not be read at all.
    #[schema(value_type = Option<String>)]
    pub project_id: Option<Uuid>,
    /// `owner/repo`, or `project config` when the project's list of sources
    /// itself could not be read.
    pub source: String,
    pub reason: String,
}

impl From<super::project_roots::UnreadableSource> for UnreadableSourceDto {
    fn from(u: super::project_roots::UnreadableSource) -> Self {
        Self {
            project_id: u.project_id,
            source: u.source,
            reason: u.reason,
        }
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxStatusDto {
    /// False when `STUDIO_GEARBOX_WORKDIR` is unset; nothing else is filled.
    pub enabled: bool,
    pub engine_version: Option<String>,
    /// The gear corpus a session should check out beside the project, under
    /// `source_id`, for the generated `product.gdl` to resolve there too.
    pub corpus_url: Option<String>,
    pub corpus_ref: Option<String>,
    pub corpus_commit: Option<String>,
    pub source_id: String,
    /// The deployment profiles a generated description declares.
    pub profiles: Vec<String>,
    /// Why previews will fail, when they will.
    pub problem: Option<String>,
    /// Every gear repository the engine reads, in its order (ADR-0046): the
    /// platform's, or the deployment's corpus while it has none, then the
    /// organization's own.
    pub sources: Vec<GearboxSourceDto>,
    /// The organization's repositories left out because a platform
    /// repository has the same source id, by source id.
    pub shadowed: Vec<String>,
    /// The organization's project sources the last read could not read, and
    /// why.
    #[serde(default)]
    pub unreadable: Vec<UnreadableSourceDto>,
    /// Where a product's frontend starts in this deployment
    /// (`STUDIO_FRONTX_*`); filled whether or not Gearbox is.
    pub frontx: FrontxDefaultsDto,
}

/// The deployment's FrontX starting points (`product/frontx.rs`).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct FrontxDefaultsDto {
    /// The shell template a new frontend is assembled on, as
    /// `github:<owner>/<repo>//<dir>@<ref>`.
    pub shell_template: String,
    /// The FrontX repository the frontend constructor suggests as a
    /// micro-frontend source, `owner/repo`.
    pub source_repo: String,
    /// Its ref.
    pub source_ref: String,
}

impl FrontxDefaultsDto {
    fn from_env() -> Self {
        let d = super::frontx::FrontxDefaults::from_env();
        Self {
            shell_template: d.shell_template,
            source_repo: d.source_repo,
            source_ref: d.source_ref,
        }
    }
}

/// One gear repository as the engine last read it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxSourceDto {
    /// The id the engine and `product.gdl` know it by.
    pub source_id: String,
    /// `owner/repo`.
    pub repo: String,
    /// Empty: the repository's default branch.
    pub git_ref: String,
    pub commit: Option<String>,
    /// Gears the engine found in it.
    pub gears: u32,
    /// The gear repository connection it is read through; absent for the
    /// deployment's corpus.
    #[schema(value_type = Option<String>)]
    pub connection_id: Option<Uuid>,
    /// `platform`, or `organization` for the organization's own.
    pub tier: String,
}

/// One root of the corpus as an IDE brings it in (ADR-0046 phase 2): cloned
/// under `source_id`, at `commit`.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxRootDto {
    /// The directory name the engine and `product.gdl` know it by.
    pub source_id: String,
    /// The repository, without credentials.
    pub url: String,
    /// Empty: the repository's default branch.
    pub git_ref: String,
    pub commit: Option<String>,
    /// Whether cloning it takes a token, which this backend never hands out.
    pub needs_token: bool,
    /// Set when it does: the gateway-rooted path to clone it through this
    /// backend with the member's Studio token. Read-only.
    pub clone_path: Option<String>,
    /// `platform`, or `organization` for the organization's own.
    pub tier: String,
    /// Gears the engine found in it.
    pub gears: u32,
}

/// Save what a project's product is made of. Every field is optional and
/// merged: the picks change as a person clicks, the profile separately.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SaveProjectProductRequest {
    pub product_id: Option<String>,
    pub name: Option<String>,
    /// Crate names (`cf-gears-api-gateway`) or engine ids.
    pub gears: Option<Vec<String>>,
    pub profile: Option<String>,
    /// How the product configures its gears: gear crate name -> {field: value},
    /// written into `product.gdl` as the gear's or plugin's `config`.
    pub config: Option<Value>,
    /// The product's `FrontX` frontend as the Frontend section picks it:
    /// `{shell, mfes, libraries}`, each `{repo, path, ref}`, a micro-frontend
    /// with the gears it `requires`. Written into `product.gdl` as its
    /// `frontend` block (GDL 1.5); `null` takes the frontend away.
    pub frontend: Option<Value>,
}

/// Picks to complete into a set the engine can resolve.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CompleteProductRequest {
    pub gears: Vec<String>,
    /// The product's configuration so far (gear crate name -> {field: value});
    /// completion keeps it and adds what the result needs.
    pub config: Option<Value>,
}

/// A product's gears and one candidate to weigh before adding it.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct GearBringsRequest {
    /// The product's gears now, by crate name or engine id.
    pub gears: Vec<String>,
    /// The gear being considered.
    pub candidate: String,
    /// The product's configuration so far (gear crate name -> {field: value}).
    pub config: Option<Value>,
}

/// One gear the candidate would add, and why.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BroughtGearDto {
    /// Crate name.
    pub gear: String,
    pub reason: String,
    /// It keeps its own database.
    pub database: bool,
}

/// A contract the product would then get from two gears.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ContractOverlapDto {
    pub contract: String,
    /// Crate names already in the product that provide it.
    pub already: Vec<String>,
    /// Crate names the candidate brings that provide it too.
    pub brought: Vec<String>,
}

/// A component's description file, as the server's checkout holds it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GdlFileDto {
    /// The repository it was read from: a source id of the product, or a
    /// gear repository of the corpus.
    pub source: String,
    /// Its path in that repository (`gears/x/gear.gdl`).
    pub path: String,
    pub text: String,
}

#[derive(Debug, serde::Deserialize)]
pub struct GdlFileQuery {
    pub project_id: Uuid,
    /// A gear, by engine id or crate name: its `gear.gdl`.
    pub gear: Option<String>,
    /// A `.gdl` path in a repository: a micro-frontend's `frontx.gdl`, a
    /// service's `service.gdl`.
    pub path: Option<String>,
}

/// What adding a candidate would bring with it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearBringsDto {
    /// False when no `gear.gdl` in the corpus describes the candidate.
    pub described: bool,
    /// What is new to the product, the candidate first.
    pub brought: Vec<BroughtGearDto>,
    pub overlaps: Vec<ContractOverlapDto>,
    /// Further changes completion would make with the candidate in.
    pub changes: Vec<ProductChangeDto>,
}

/// One change completion made, and why.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductChangeDto {
    /// Crate name.
    pub gear: String,
    /// True when added, false when taken out -- or, with `needs`, kept.
    pub added: bool,
    pub reason: String,
    /// A picked gear kept with configuration it has yet to be given: the
    /// fields the product is to set. Empty for an addition or a removal.
    pub needs: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CompleteProductDto {
    /// The completed picks, by crate name.
    pub gears: Vec<String>,
    pub changes: Vec<ProductChangeDto>,
    /// The configuration to keep with the picks: what was sent, plus what
    /// completion set (a plugin's `vendor` aligned with its host's).
    pub config: Value,
}

/// The most gears one config-schema request may name; a product is a few
/// dozen at most.
const MAX_SCHEMA_GEARS: usize = 200;

/// The gears whose configuration a form is about to ask for.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct GearConfigSchemaRequest {
    /// Crate names (`cf-gears-api-gateway`) or engine ids, as the product's
    /// picks name them. At most 200.
    pub gears: Vec<String>,
}

/// One field of a gear's configuration, from its `gear.gdl`.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearConfigFieldDto {
    pub name: String,
    /// Declared required. With no `default`, not `derived`, and not set by
    /// the product, the engine refuses the product.
    pub required: bool,
    /// What the gear falls back to when the product sets nothing; absent when
    /// it has no default.
    pub default: Option<Value>,
    /// Written by generation from the topology (an endpoint's address), so
    /// not the product's to set.
    pub derived: bool,
}

/// One requested gear's configuration schema.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearConfigSchemaDto {
    /// The name as it was sent; the key the product's `config` uses.
    pub gear: String,
    /// The engine id; absent when no `gear.gdl` in the corpus describes the
    /// gear (then `fields` is empty).
    pub id: Option<String>,
    /// In the order the gear declares them.
    pub fields: Vec<GearConfigFieldDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearConfigSchemaListDto {
    /// One per distinct requested gear, in request order.
    pub items: Vec<GearConfigSchemaDto>,
    /// Every requested gear is in `items`: nothing is paged.
    pub total: u32,
}

/// Compose a product from picked gears and ask the engine about it.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ProductPreviewRequest {
    /// The product's kebab-case id; also the self-hosted host application.
    pub product_id: String,
    /// Display name. Omitted means the id.
    pub name: Option<String>,
    /// Gears by crate name (`cf-gears-api-gateway`) or engine id (`api-gateway`).
    /// Empty: the product record's picks (ADR-0060 §4); with `write` and a
    /// record with none, the description a product project starts from.
    pub gears: Vec<String>,
    /// The profile to check: `dev` (embedded), `local` (self-hosted) or
    /// `prod` (kubernetes). Default `dev`. The description names `dev` as its
    /// default whichever is checked (ADR-0057).
    pub profile: Option<String>,
    /// Save the composed `product.gdl` as the project's next description
    /// revision, which Studio keeps (ADR-0053 §1). Nothing goes to the
    /// repository unless `publish`, `open_pr` or `onto_base` asks.
    pub write: Option<bool>,
    /// With `write`, the revision the composition started from: a save
    /// against one that is no longer the latest is a 409 with both texts.
    /// Absent, the save follows the latest.
    pub base_revision: Option<i64>,
    /// With `write`, also publish the revision to the repository (ADR-0053
    /// §3): onto `product/<id>` with one pull request, or -- as the
    /// repository's source shares, or with `onto_base` -- onto the base
    /// branch.
    pub publish: Option<bool>,
    /// With `write`, publish onto `product/<id>` with a pull request.
    pub open_pr: Option<bool>,
    /// With `write` and no `open_pr`, publish straight onto the repo's base
    /// branch.
    pub onto_base: Option<bool>,
    /// How the product configures its gears: gear crate name -> {field: value}.
    /// Written into `product.gdl` and kept with the project's product.
    /// Absent: the record's configuration. The frontend is always the
    /// record's (`PUT …/product`). A save that would still drop a gear or the
    /// frontend the latest revision has is refused (ADR-0060 §4).
    pub config: Option<Value>,
    /// `dev` checks the profile as a development one -- the production
    /// rules' findings as warnings -- for an environment of dev strictness
    /// (ADR-0060 §5). Absent or `prod`: as the description says. Only the
    /// check: the saved text is unchanged.
    pub strictness: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxDiagnosticDto {
    pub code: String,
    /// `error`, `warning` or `info`.
    pub severity: String,
    pub message: String,
    pub help: Option<String>,
    /// `product.gdl`, or the corpus path of the `gear.gdl` it is about.
    pub file: Option<String>,
    /// One-based.
    pub line: Option<u32>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxListenDto {
    pub name: String,
    pub gear: String,
    pub address: String,
}

/// One generated binary and the gears co-located in it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxApplicationDto {
    pub name: String,
    pub kind: String,
    pub anchor: Option<String>,
    pub gears: Vec<String>,
    pub replicas: u32,
    pub listens: Vec<GearboxListenDto>,
}

/// A gear the resolved product contains, and why.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxGearDto {
    pub id: String,
    pub crate_name: String,
    /// `selected`, `colocated with <gear>`, `plugin of <host>`.
    pub reasons: Vec<String>,
}

/// A picked host that needs a plugin, and the gears that could be it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxPluginOptionDto {
    pub host: String,
    /// Crate names, like every other pick; send one back in `gears`.
    pub available: Vec<String>,
}

/// A gear the description gained that nobody picked.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GearboxAddedDto {
    pub id: String,
    pub reason: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductWriteDto {
    pub branch: String,
    pub commit_sha: String,
    pub pr_url: Option<String>,
}

/// The description revision a preview's `write` saved.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductPreviewRevisionDto {
    pub revision: i64,
    /// False when the text already was the latest revision's.
    pub created: bool,
    pub sha256: String,
}

/// What the engine made of the picked gears.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductPreviewDto {
    /// The description, exactly as it would be committed.
    pub product_gdl: String,
    /// Hex SHA-256 of `product_gdl`: a profile's kept check (`checks` on the
    /// product) is about this description while its hash is this one.
    pub gdl_sha256: String,
    pub profile: String,
    /// No error diagnostics: the product resolves for this profile.
    pub ok: bool,
    pub diagnostics: Vec<GearboxDiagnosticDto>,
    /// Empty when validation failed before resolving.
    pub applications: Vec<GearboxApplicationDto>,
    pub gears: Vec<GearboxGearDto>,
    pub added: Vec<GearboxAddedDto>,
    /// Picked names no `gear.gdl` declares; left out of the description.
    pub not_described: Vec<String>,
    /// Hosts picked without the plugin their extension point needs.
    pub plugin_options: Vec<GearboxPluginOptionDto>,
    pub corpus_commit: Option<String>,
    /// Set when `write` published the description to the repository.
    pub written: Option<ProductWriteDto>,
    /// Set when `write` saved it as a revision Studio keeps (ADR-0053).
    pub description_revision: Option<ProductPreviewRevisionDto>,
    /// A save answered before the engine finished checking it: `ok`,
    /// `diagnostics`, `applications` and `gears` are not known yet (and
    /// `ok` is false). The check carries on and is kept under the product's
    /// `checks.<profile>` when it finishes.
    pub checking: bool,
    /// The project's sources the check could not read, and why: it ran
    /// without them (its home repository's own gears are then missing).
    #[serde(default)]
    pub unreadable: Vec<UnreadableSourceDto>,
}

/// Where the scaffold landed, and what it wrote.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ScaffoldResultDto {
    pub branch: String,
    pub commit_sha: String,
    pub pr_url: Option<String>,
    /// The files written, or — on a dry run — the ones that would be. Always
    /// returned, so a caller never has to guess what it just asked for.
    pub files: Vec<ScaffoldFileDto>,
    /// `owner/name` of the repository written into, or — on a dry run — the
    /// one it would be; absent when the project has nowhere to write.
    pub repo: Option<String>,
    /// Why that repository (ADR-0042 §2): `project` (the project's gear
    /// repository), `organization` (the organization's gear repository) or
    /// `sources` (the project's own repository from its sources).
    pub target: Option<String>,
}

/// Create a new repository via the connector and set it as the project's gear repo.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CreateRepoRequest {
    /// Tenant that owns the connection (usually the workspace/organization).
    pub tenant: Uuid,
    /// Connector connection id; when omitted the first GitHub connection is used.
    pub connection_id: Option<Uuid>,
    /// Organization login when `is_org`; empty/None = under the authed user.
    pub owner: Option<String>,
    /// Create under an organization (`owner`) rather than the user.
    pub is_org: Option<bool>,
    /// New repository name (without owner).
    pub name: String,
    /// Private repository (default true).
    pub private: Option<bool>,
}

/// The created repository.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CreateRepoResultDto {
    pub full_name: String,
    pub html_url: String,
    pub default_branch: String,
}

/// The gear repository connected to a project — where its gears live and where
/// scaffolded gears are written.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct SetProjectRepoRequest {
    /// Tenant that owns the connection (usually the workspace/organization).
    pub tenant: Uuid,
    /// Connector connection id; when omitted the first GitHub connection is used.
    pub connection_id: Option<Uuid>,
    /// `owner/name` of the repository.
    pub repo: String,
    /// Branch scaffolded gears are written to (default the repository's
    /// default branch, `main` when it cannot be read).
    pub branch: Option<String>,
}

async fn get_project_repo(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Path(project_id): Path<Uuid>,
) -> ApiResult<JsonBody<ProductRecordListDto>> {
    let reached = product.reach(&ctx, project_id).await?;
    let node = product
        .service
        .get_project_repo(&reached, &project_id.to_string())
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(ProductRecordListDto {
        nodes: to_dtos(node.into_iter().collect()),
        truncated: false,
    }))
}

async fn set_project_repo(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<SetProjectRepoRequest>,
) -> ApiResult<JsonBody<ProductRecordDto>> {
    let reached = product.reach(&ctx, project_id).await?;
    // Every write to it would go through this connection: refuse one the
    // organization does not own before it is recorded.
    let target = super::port::RepositoryTarget {
        tenant: body.tenant,
        connection_id: body.connection_id,
        repo: body.repo.clone(),
        base_branch: String::new(),
    };
    product
        .service
        .ensure_owned(&reached, &target)
        .await
        .map_err(|e| write_problem("invalid gear repo", &e))?;
    // Not every repository's branch is `main`: ask the host which it is.
    let branch = match body
        .branch
        .map(|b| b.trim().to_owned())
        .filter(|b| !b.is_empty())
    {
        Some(b) => b,
        None => product
            .service
            .default_branch_of(&reached, &target)
            .await
            .unwrap_or_else(|| "main".to_string()),
    };
    let repo = serde_json::json!({
        "tenant": body.tenant,
        "connection_id": body.connection_id,
        "repo": body.repo,
        "branch": branch,
    });
    let node = product
        .service
        .set_project_repo(&reached, &project_id.to_string(), repo)
        .await
        .map_err(|e| {
            StudioProductError::invalid_argument()
                .with_constraint(format!("invalid gear repo: {e:#}"))
                .create()
        })?;
    let dto = to_dtos(vec![node])
        .into_iter()
        .next()
        .expect("one node converts to one DTO");
    Ok(Json(dto))
}

/// The organization's gear repository, as the catalogue keeps it, for the
/// organization `project_id` hangs under: the second place a project's new
/// gear may go (ADR-0042 §2). Best effort -- an assembly without the
/// catalogue, or an organization that cannot be read, has none -- and read
/// on the core's proof that the caller reaches the project's organization
/// (ADR-0079 Amendment 3), acting there, where its connection is readable.
async fn organization_gear_repo(
    product: &Product,
    organization: &studio_kit_ports::reach::Reached,
) -> Option<super::port::RepositoryTarget> {
    // Where the organization's new gears go: a contract between kits
    // (`studio_kit_ports::gears`), answered by the kit that keeps the
    // registry; none without it.
    let registry = product
        .hub
        .get::<dyn studio_kit_ports::gears::OrganizationGearRepository>()
        .ok()?;
    match registry.gear_repository(organization).await {
        Ok(repo) => Some(repo?.target()),
        Err(e) => {
            tracing::warn!(organization_id = %organization.tenant(), error = %format!("{e:#}"), "studio-product: the organization's gear repository could not be read");
            None
        }
    }
}

/// The request's gear, in the port's terms.
fn new_gear_of(body: &ScaffoldRequest) -> super::port::NewGear {
    super::port::NewGear {
        slug: body.slug.clone(),
        app_title: body.app_title.clone(),
        problem: body.problem.clone(),
        origin: body.origin.clone(),
        summary: body.summary.clone(),
        use_when: body.use_when.clone(),
        parent_dir: body.parent_dir.clone(),
        gear_kind: body.gear_kind.clone(),
        plugin_host: body.plugin_host.clone(),
        plugin_spec: body.plugin_spec.clone(),
        category: body.category.clone(),
        capabilities: body.capabilities.clone().unwrap_or_default(),
        open_pr: body.open_pr.unwrap_or(false),
        dry_run: body.dry_run.unwrap_or(false),
    }
}

/// A scaffold that did not happen, as a problem.
fn scaffold_problem(e: super::port::ScaffoldFailure) -> CanonicalError {
    match e {
        super::port::ScaffoldFailure::Invalid(msg) => StudioProductError::invalid_argument()
            .with_constraint(msg)
            .create(),
        super::port::ScaffoldFailure::Failed(e) => {
            CanonicalError::internal(format!("{e:#}")).create()
        }
    }
}

async fn scaffold_gear(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<ScaffoldRequest>,
) -> ApiResult<JsonBody<ScaffoldResultDto>> {
    let reached = product.reach(&ctx, project_id).await?;
    let dry_run = body.dry_run.unwrap_or(false);
    // Where it goes: the project's gear repository, else the organization's,
    // else the project's sources (ADR-0042 §2). Asked of the catalogue only
    // when the project has none of its own.
    let has_own = product
        .service
        .get_project_repo(&reached, &project_id.to_string())
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        .is_some();
    let org_target = if has_own {
        None
    } else {
        organization_gear_repo(&product, &reached).await
    };
    let target = product
        .service
        .scaffold_target(&reached, &project_id.to_string(), org_target)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let target_repo = target
        .as_ref()
        .map(|t| t.target.repo.clone())
        .unwrap_or_default();

    // Explicit files win, because a caller that has already decided what to
    // write is not asking for a skeleton. Everything else is generated here.
    let gear = new_gear_of(&body);
    let files: Vec<super::scaffold::ScaffoldFile> = match body.files {
        Some(files) => files
            .into_iter()
            .map(|f| super::scaffold::ScaffoldFile {
                path: f.path,
                content: f.content,
            })
            .collect(),
        None => {
            let scope = product.scope(&ctx, project_id, false).await;
            super::new_gear::files(product.gearbox.as_deref(), scope, &target_repo, &gear)
                .await
                .map_err(scaffold_problem)?
        }
    };
    let written: Vec<ScaffoldFileDto> = files
        .iter()
        .map(|f| ScaffoldFileDto {
            path: f.path.clone(),
            content: f.content.clone(),
        })
        .collect();
    let repo = target.as_ref().map(|t| t.target.repo.clone());
    let into = target.as_ref().map(|t| t.origin.as_str().to_owned());
    if dry_run {
        return Ok(Json(ScaffoldResultDto {
            branch: format!("scaffold/{}", super::skeleton::gear_slug(&body.slug)),
            commit_sha: String::new(),
            pr_url: None,
            files: written,
            repo,
            target: into,
        }));
    }
    let Some(target) = target else {
        return Err(StudioProductError::invalid_argument()
            .with_constraint(format!(
                "scaffold failed: {}",
                super::service::no_repo_text()
            ))
            .create());
    };
    // The organization's repository is written as the organization, where
    // its connection is readable; the project's as before.
    // The organization's repository and the project's are both written on
    // the proof of the project's organization, where their connections are
    // readable. Only through a connection the project's organization owns:
    // a source or gear repository connected through the platform's
    // (inherited) connection is refused, CONNECTION_NOT_OWNED.
    let w = product
        .service
        .scaffold_into_target(&reached, &target.target, &body.slug, &files, gear.open_pr)
        .await
        .map_err(|e| write_problem("scaffold failed", &e))?;
    Ok(Json(ScaffoldResultDto {
        branch: w.branch,
        commit_sha: w.commit_sha,
        pr_url: w.pr_url,
        files: written,
        repo,
        target: into,
    }))
}

async fn get_gdl_file(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Query(q): Query<GdlFileQuery>,
) -> ApiResult<JsonBody<GdlFileDto>> {
    let project_id = q.project_id;
    let reached = product.reach(&ctx, project_id).await?;
    let gear = q.gear.as_deref().map(str::trim).filter(|g| !g.is_empty());
    let path = q.path.as_deref().map(str::trim).filter(|p| !p.is_empty());
    if gear.is_some() == path.is_some() {
        return Err(StudioProductError::invalid_argument()
            .with_constraint("name a `gear` or a `path`, one of them".to_string())
            .create());
    }
    let gearbox = product.gearbox()?;
    let (scope, home) = tokio::join!(
        product.scope(&ctx, project_id, false),
        product.home(&reached, project_id),
    );
    // A repository still being cloned is read on the next ask; the corpus
    // answers meanwhile. One that cannot be read is said when nothing else
    // has the file, not taken for no repository.
    let (home, missed) = match home {
        Ok(home) => (home, None),
        Err(e) => (None, Some(e)),
    };
    let still_reading = |e: &anyhow::Error| {
        e.downcast_ref::<super::gearbox::HomeStillReading>()
            .is_some()
    };
    let found = gearbox
        .gdl_file(scope, home.as_ref(), gear, path)
        .await
        .map_err(|e| {
            if still_reading(&e) {
                CanonicalError::service_unavailable()
                    .with_detail(format!("{e:#}"))
                    .create()
            } else {
                CanonicalError::internal(format!("{e:#}")).create()
            }
        })?;
    let Some(found) = found else {
        let what = gear.map_or_else(
            || path.unwrap_or_default().to_owned(),
            |g| format!("gear.gdl of {g}"),
        );
        return Err(match missed {
            Some(e) if still_reading(&e) => CanonicalError::service_unavailable()
                .with_detail(format!("no gear repository has {what}, and {e:#}"))
                .create(),
            Some(e) => StudioProductError::not_found(format!(
                "no repository the server reads has {what}; the project's own repository \
                 could not be read: {e:#}"
            ))
            .with_resource(what)
            .create(),
            None => {
                StudioProductError::not_found(format!("no repository the server reads has {what}"))
                    .with_resource(what)
                    .create()
            }
        });
    };
    Ok(Json(GdlFileDto {
        source: found.source,
        path: found.path,
        text: found.text,
    }))
}

async fn get_project_product(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Path(project_id): Path<Uuid>,
) -> ApiResult<JsonBody<ProductRecordListDto>> {
    // A project whose repository keeps its own product.gdl is that product:
    // its gears are what the file names, whatever was picked here. Read with
    // the organization's roots, so asking for the scope reads it when due.
    // The record and the scope do not need each other: read side by side.
    let project = project_id.to_string();
    let (node, scope) = tokio::join!(
        product.service.get_project_product(&ctx, &project),
        product.scope(&ctx, project_id, false),
    );
    let node = node.map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let file = file_in_scope(
        product
            .gearbox
            .as_ref()
            .and_then(|g| g.project_file(project_id)),
        scope,
    );
    let node = match file {
        Some(file) => Some(from_product_file(node, &project_id.to_string(), &file)),
        None => node,
    };
    Ok(Json(ProductRecordListDto {
        nodes: to_dtos(node.into_iter().collect()),
        truncated: false,
    }))
}

/// The cached product file, only for a caller whose context resolved the
/// project's organization to the one the file was read for. The cache is
/// keyed by project alone and shared by every request, so a caller who cannot
/// reach the project (its scope is `None`, or another organization) must not
/// get its repository, branch and gears out of it.
fn file_in_scope(
    file: Option<super::gearbox::ProjectFile>,
    scope: super::gearbox::Scope,
) -> Option<super::gearbox::ProjectFile> {
    file.filter(|f| scope == Some(f.organization))
}

/// The commit of the project's product.gdl the record's gears were picked
/// over (`save_project_product`); absent on a record never edited here.
const EDITED_OVER: &str = "gears_edited_over";

/// The product record as the project's own `product.gdl` says it: its gears,
/// and where they were read (`from_file`). What the file does not say -- the
/// profile, the configuration, the last preview -- stays the record's.
///
/// Gears picked here after the file was last read win until the file moves
/// on: before 2026-11-30 the file always won, so a gear added, taken out or
/// the product cleared on the Product page came back on the next read
/// whenever the file was cached. A new commit of the file (an edit in the IDE
/// or a merged pull request) is the newer word again.
pub(crate) fn from_product_file(
    node: Option<GtsNode>,
    project_id: &str,
    file: &super::gearbox::ProjectFile,
) -> GtsNode {
    let mut value = node
        .and_then(|n| n.value.as_object().cloned())
        .unwrap_or_default();
    value.insert(
        "project_id".to_owned(),
        Value::String(project_id.to_owned()),
    );
    let edited_here = value.contains_key("gears")
        && value
            .get(EDITED_OVER)
            .is_some_and(|over| *over == serde_json::json!(file.commit));
    if !edited_here {
        value.insert("gears".to_owned(), serde_json::json!(file.gears));
    }
    value.insert(
        "from_file".to_owned(),
        serde_json::json!({
            "path": file.path,
            "repo": file.repo,
            "branch": file.branch,
            "commit": file.commit,
        }),
    );
    studio_kit_ports::catalog_graph::gts::project_product_node(project_id, Value::Object(value))
}

async fn save_project_product(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<SaveProjectProductRequest>,
) -> ApiResult<JsonBody<ProductRecordDto>> {
    let invalid = |msg: String| {
        StudioProductError::invalid_argument()
            .with_constraint(msg)
            .create()
    };
    let mut patch = serde_json::Map::new();
    if let Some(id) = body.product_id {
        if !super::gearbox::is_kebab_id(&id) {
            return Err(invalid(format!("product id `{id}` is not a kebab-case id")));
        }
        patch.insert("product_id".into(), id.into());
    }
    if let Some(name) = body.name {
        patch.insert("name".into(), name.into());
    }
    if let Some(gears) = body.gears {
        let gears: Vec<String> = gears
            .into_iter()
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
            .collect();
        patch.insert("gears".into(), serde_json::json!(gears));
        // Gears picked here are kept over the project's own product.gdl
        // until the file moves on: remember the file they were picked over
        // (none: the record is the product anyway).
        let scope = product.scope(&ctx, project_id, false).await;
        let file = file_in_scope(
            product
                .gearbox
                .as_ref()
                .and_then(|g| g.project_file(project_id)),
            scope,
        );
        patch.insert(
            EDITED_OVER.into(),
            file.map_or(Value::Null, |f| serde_json::json!(f.commit)),
        );
    }
    if let Some(profile) = body.profile {
        if !super::gearbox::is_profile_id(&profile) {
            return Err(invalid(format!("`{profile}` is not a profile id")));
        }
        patch.insert("profile".into(), profile.into());
    }
    if body.config.is_some() {
        let config = super::gearbox::gear_config_from(body.config.as_ref())
            .map_err(|e| invalid(format!("{e:#}")))?;
        patch.insert(
            "config".into(),
            serde_json::to_value(&config).unwrap_or(Value::Null),
        );
    }
    if let Some(frontend) = body.frontend {
        let pick = super::gearbox::frontend_pick_from(Some(&frontend))
            .map_err(|e| invalid(format!("{e:#}")))?;
        patch.insert(
            "frontend".into(),
            pick.map_or(Value::Null, |p| {
                serde_json::to_value(p).unwrap_or(Value::Null)
            }),
        );
    }
    let node = product
        .service
        .update_project_product(&ctx, &project_id.to_string(), patch)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let dto = to_dtos(vec![node])
        .into_iter()
        .next()
        .expect("one node converts to one DTO");
    Ok(Json(dto))
}

/// A host a new plugin can fill.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ExtensionPointDto {
    pub host: String,
    pub host_id: String,
    /// The SDK crate its extension point is declared in.
    pub sdk: String,
    /// The point's GTS spec id: its identity, and what a scaffold names as
    /// `plugin_spec` when the host declares more than one.
    pub spec: String,
    /// The interface a plugin of this point implements.
    pub trait_ident: String,
    /// Whether the host can run in a product from this corpus.
    pub runs: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ExtensionPointListDto {
    pub items: Vec<ExtensionPointDto>,
    /// Every point is in `items`: the corpus is read whole, never paged.
    pub total: u32,
}

async fn extension_points(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
) -> ApiResult<JsonBody<ExtensionPointListDto>> {
    let scope = product.scope(&ctx, ctx.subject_tenant_id(), false).await;
    let points = product
        .gearbox()?
        .extension_points(scope)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let items: Vec<ExtensionPointDto> = points
        .into_iter()
        .map(|p| ExtensionPointDto {
            host: p.host_crate,
            host_id: p.host_id,
            sdk: p.sdk_crate,
            spec: p.spec,
            trait_ident: p.trait_ident,
            runs: p.runs,
        })
        .collect();
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(ExtensionPointListDto { items, total }))
}

async fn complete_product(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Json(body): Json<CompleteProductRequest>,
) -> ApiResult<JsonBody<CompleteProductDto>> {
    let scope = product.scope(&ctx, ctx.subject_tenant_id(), false).await;
    let config = super::gearbox::gear_config_from(body.config.as_ref()).map_err(|e| {
        StudioProductError::invalid_argument()
            .with_constraint(format!("{e:#}"))
            .create()
    })?;
    let completion = product
        .gearbox()?
        .complete(scope, &body.gears, &config)
        .await
        .map_err(|e| {
            StudioProductError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok(Json(CompleteProductDto {
        gears: completion.gears,
        changes: completion
            .changes
            .into_iter()
            .map(|c| ProductChangeDto {
                gear: c.gear,
                added: c.added,
                reason: c.reason,
                needs: c.needs,
            })
            .collect(),
        config: serde_json::to_value(&completion.config).unwrap_or(Value::Null),
    }))
}

async fn gear_brings(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Json(body): Json<GearBringsRequest>,
) -> ApiResult<JsonBody<GearBringsDto>> {
    let scope = product.scope(&ctx, ctx.subject_tenant_id(), false).await;
    let invalid = |why: String| {
        StudioProductError::invalid_argument()
            .with_constraint(why)
            .create()
    };
    if body.candidate.trim().is_empty() {
        return Err(invalid("`candidate` names no gear".to_string()));
    }
    let config = super::gearbox::gear_config_from(body.config.as_ref())
        .map_err(|e| invalid(format!("{e:#}")))?;
    let b = product
        .gearbox()?
        .brings(scope, &body.gears, &body.candidate, &config)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(GearBringsDto {
        described: b.described,
        brought: b
            .brought
            .into_iter()
            .map(|g| BroughtGearDto {
                gear: g.gear,
                reason: g.reason,
                database: g.database,
            })
            .collect(),
        overlaps: b
            .overlaps
            .into_iter()
            .map(|o| ContractOverlapDto {
                contract: o.contract,
                already: o.already,
                brought: o.brought,
            })
            .collect(),
        changes: b
            .changes
            .into_iter()
            .map(|c| ProductChangeDto {
                gear: c.gear,
                added: c.added,
                reason: c.reason,
                needs: c.needs,
            })
            .collect(),
    }))
}

async fn gear_config_schemas(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Json(body): Json<GearConfigSchemaRequest>,
) -> ApiResult<JsonBody<GearConfigSchemaListDto>> {
    let scope = product.scope(&ctx, ctx.subject_tenant_id(), false).await;
    if body.gears.len() > MAX_SCHEMA_GEARS {
        return Err(StudioProductError::invalid_argument()
            .with_constraint(format!(
                "at most {MAX_SCHEMA_GEARS} gears per request, got {}",
                body.gears.len()
            ))
            .create());
    }
    let schemas = product
        .gearbox()?
        .config_schemas(scope, &body.gears)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let items: Vec<GearConfigSchemaDto> = schemas
        .into_iter()
        .map(|s| GearConfigSchemaDto {
            gear: s.gear,
            id: s.id,
            fields: s
                .fields
                .into_iter()
                .map(|f| GearConfigFieldDto {
                    name: f.name,
                    required: f.required,
                    default: f.default,
                    derived: f.derived,
                })
                .collect(),
        })
        .collect();
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(GearConfigSchemaListDto { items, total }))
}

async fn gearbox_catalogue(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
) -> ApiResult<Response> {
    let gearbox = product.gearbox()?;
    let scope = product.scope(&ctx, ctx.subject_tenant_id(), false).await;
    let (raw, commit) = gearbox
        .catalogue_json(scope)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let (corpus_url, corpus_ref, corpus_needs_token) = gearbox.corpus_origin(scope);
    let (project_roots, corpus_roots): (Vec<_>, Vec<_>) = gearbox
        .read_roots(scope)
        .await
        .into_iter()
        .partition(|r| r.root.subdir.is_some());
    let project_roots: Vec<GearRoot> = project_roots.into_iter().map(|r| r.root).collect();
    let project_source_owners = project_source_owners(
        &project_roots,
        &scope
            .map(|org| gearbox.project_files_of(org))
            .unwrap_or_default(),
    );
    let project_sources = project_roots.into_iter().map(|r| r.id).collect();
    let roots = corpus_roots
        .into_iter()
        .map(|r| catalogue_root(scope, r))
        .collect();
    let dto = GearboxCatalogueDto {
        source_id: gearbox.corpus_source_id(scope),
        corpus: gearbox.corpus_label(scope),
        corpus_url,
        corpus_ref,
        corpus_commit: commit,
        corpus_clone_path: corpus_needs_token.then(|| CORPUS_GIT_PATH.to_string()),
        corpus_needs_token,
        roots,
        project_sources,
        project_source_owners,
        unreadable: scope
            .map(|org| gearbox.unreadable_sources_of(org))
            .unwrap_or_default()
            .into_iter()
            .map(UnreadableSourceDto::from)
            .collect(),
        // Written from the shared copy below instead of cloned into here.
        catalogue: Value::Null,
    };
    let internal = |e: serde_json::Error| CanonicalError::internal(format!("{e}")).create();
    let Value::Object(head) = serde_json::to_value(&dto).map_err(internal)? else {
        return Err(CanonicalError::internal("the catalogue response is not an object").create());
    };
    let body = serde_json::to_vec(&WithCatalogue {
        head: &head,
        catalogue: &raw,
    })
    .map_err(internal)?;
    Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .map_err(|e| CanonicalError::internal(format!("{e}")).create())
}

/// [`GearboxCatalogueDto`] as it serializes, with its `catalogue` written
/// straight from the engine's answer that every request shares. Cloning that
/// answer into each response copied the whole corpus's descriptors per call.
struct WithCatalogue<'a> {
    head: &'a serde_json::Map<String, Value>,
    catalogue: &'a Value,
}

impl serde::Serialize for WithCatalogue<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let mut map = s.serialize_map(Some(self.head.len()))?;
        for (k, v) in self.head {
            if k == "catalogue" {
                map.serialize_entry(k, self.catalogue)?;
            } else {
                map.serialize_entry(k, v)?;
            }
        }
        map.end()
    }
}

/// For each project root, the projects whose product file was read from the
/// same repository and branch: the root is a directory that file names.
fn project_source_owners(
    roots: &[GearRoot],
    files: &[(Uuid, super::gearbox::ProjectFile)],
) -> std::collections::BTreeMap<String, Vec<String>> {
    roots
        .iter()
        .map(|r| {
            let mut owners: Vec<String> = files
                .iter()
                .filter(|(_, f)| f.repo == r.source.repo && f.branch == r.source.git_ref)
                .map(|(p, _)| p.to_string())
                .collect();
            owners.sort();
            (r.id.clone(), owners)
        })
        .collect()
}

/// One root as an IDE brings it in: where to clone it from, at which commit,
/// under which directory name.
fn catalogue_root(scope: Scope, r: super::gearbox::ReadRoot) -> GearboxRootDto {
    let needs_token = !r.root.source.token.is_empty();
    GearboxRootDto {
        clone_path: needs_token.then(|| corpus_git_path(scope, &r.root)),
        source_id: r.root.id,
        url: r.root.source.url,
        git_ref: r.root.source.git_ref,
        commit: r.commit,
        needs_token,
        tier: if r.root.organization {
            "organization".to_string()
        } else {
            "platform".to_string()
        },
        gears: u32::try_from(r.gears).unwrap_or(u32::MAX),
    }
}

/// Where the corpus's first root is cloned from through this backend; `git`
/// appends the protocol paths (`/info/refs`, `/git-upload-pack`). Kept for
/// IDEs that read one root.
const CORPUS_GIT_PATH: &str = "/studio-product/v1/gearbox/corpus";

/// Where root `root` of `scope` is cloned from through this backend: the
/// platform's under `/gearbox/corpus/{source_id}`, an organization's own under
/// `/organizations/{org}/gearbox/corpus/{source_id}` (ADR-0046 phase 2).
fn corpus_git_path(scope: Scope, root: &super::gearbox::GearRoot) -> String {
    match scope.filter(|_| root.organization) {
        Some(org) => format!(
            "/studio-product/v1/organizations/{org}/gearbox/corpus/{}",
            root.id
        ),
        None => format!("{CORPUS_GIT_PATH}/{}", root.id),
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct CorpusRefsQuery {
    pub service: Option<String>,
}

/// The client that relays corpus packs. No overall timeout, because a clone
/// streams for as long as it takes; the connect timeout keeps a dead host from
/// hanging one.
fn corpus_client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_default()
    })
}

/// One smart-HTTP request for the gear corpus, relayed with the corpus's own
/// token so a laptop can clone a private corpus without ever holding it
/// (ADR-0027). Any signed-in member may read it: the catalogue it describes is
/// already listed to them. Fetch only -- a push is refused here, whatever the
/// token upstream would allow.
async fn corpus_git(
    product: &Product,
    root: CorpusRoot,
    protocol_path: &str,
    service: super::git_relay::Service,
    request: Request,
) -> Response {
    use super::git_relay::{Service, upstream_url};
    use super::git_relay::{authenticate_member, refuse, send_upstream, stream_back};

    let Ok(authn) = product
        .hub
        .get::<dyn authn_resolver_sdk::AuthNResolverClient>()
    else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "Studio cannot check sign-ins right now; try again.",
        );
    };
    let ctx = match authenticate_member(authn.as_ref(), request.headers()).await {
        Ok(ctx) => ctx,
        Err(refused) => return refused,
    };
    let Some(gearbox) = product.gearbox.as_ref() else {
        return refuse(StatusCode::NOT_FOUND, "This Studio keeps no gear corpus.");
    };
    if service != Service::UploadPack {
        return refuse(
            StatusCode::FORBIDDEN,
            "The gear corpus is read-only through Studio.",
        );
    }
    // An organization's own repository is relayed to its members only; "not
    // yours" and "not there" are one answer.
    let scope = match root.organization {
        None => None,
        Some(org) => {
            // The core's proof that the member reaches the organization.
            let Ok(reached) = studio_kit_ports::reach::reach(&product.hub, &ctx, org).await else {
                return refuse(
                    StatusCode::NOT_FOUND,
                    "No such gear repository, or you are not a member of its organization.",
                );
            };
            super::gear_roots::scope_for(gearbox, &product.hub, Some(&reached), false).await
        }
    };
    let Some((url, token)) = gearbox.corpus_fetch(scope, root.source_id.as_deref()) else {
        return refuse(StatusCode::NOT_FOUND, "No such gear repository.");
    };
    let Some(url) = upstream_url(&url, protocol_path) else {
        return refuse(
            StatusCode::NOT_FOUND,
            "The gear corpus is not an http(s) repository, so it cannot be cloned through Studio.",
        );
    };
    let token = (!token.is_empty()).then_some(token.as_str());
    match send_upstream(
        corpus_client(),
        &url,
        protocol_path,
        service,
        token,
        request,
        "The corpus's host refused its token; ask an administrator to update the gears connection.",
    )
    .await
    {
        Ok((_, response, answer)) => stream_back(response, answer),
        Err(refused) => refused,
    }
}

/// Which root a relay request is for: the first (the routes kept for IDEs that
/// read one), one of the platform's by source id, or one of an
/// organization's own.
#[derive(Default)]
struct CorpusRoot {
    organization: Option<Uuid>,
    source_id: Option<String>,
}

async fn corpus_refs_of(
    product: &Product,
    root: CorpusRoot,
    query: CorpusRefsQuery,
    request: Request,
) -> Response {
    use super::git_relay::Service;
    let Some(service) = query.service.as_deref().and_then(Service::parse) else {
        return super::git_relay::refuse(
            StatusCode::BAD_REQUEST,
            "Only the smart HTTP protocol is served (service=git-upload-pack).",
        );
    };
    corpus_git(product, root, "info/refs", service, request).await
}

async fn corpus_pack_of(product: &Product, root: CorpusRoot, request: Request) -> Response {
    corpus_git(
        product,
        root,
        "git-upload-pack",
        super::git_relay::Service::UploadPack,
        request,
    )
    .await
}

/// GET …/gearbox/corpus/info/refs?service= — the first request of a clone.
async fn corpus_refs(
    Extension(product): Extension<Product>,
    Query(query): Query<CorpusRefsQuery>,
    request: Request,
) -> Response {
    corpus_refs_of(&product, CorpusRoot::default(), query, request).await
}

/// POST …/gearbox/corpus/git-upload-pack — the pack a clone downloads.
async fn corpus_pack(Extension(product): Extension<Product>, request: Request) -> Response {
    corpus_pack_of(&product, CorpusRoot::default(), request).await
}

/// GET …/gearbox/corpus/{source_id}/info/refs — one of the platform's roots.
async fn root_refs(
    Extension(product): Extension<Product>,
    Path(source_id): Path<String>,
    Query(query): Query<CorpusRefsQuery>,
    request: Request,
) -> Response {
    let root = CorpusRoot {
        organization: None,
        source_id: Some(source_id),
    };
    corpus_refs_of(&product, root, query, request).await
}

/// POST …/gearbox/corpus/{source_id}/git-upload-pack.
async fn root_pack(
    Extension(product): Extension<Product>,
    Path(source_id): Path<String>,
    request: Request,
) -> Response {
    let root = CorpusRoot {
        organization: None,
        source_id: Some(source_id),
    };
    corpus_pack_of(&product, root, request).await
}

/// GET …/organizations/{org}/gearbox/corpus/{source_id}/info/refs — one of an
/// organization's own roots.
async fn org_root_refs(
    Extension(product): Extension<Product>,
    Path((org, source_id)): Path<(Uuid, String)>,
    Query(query): Query<CorpusRefsQuery>,
    request: Request,
) -> Response {
    let root = CorpusRoot {
        organization: Some(org),
        source_id: Some(source_id),
    };
    corpus_refs_of(&product, root, query, request).await
}

/// POST …/organizations/{org}/gearbox/corpus/{source_id}/git-upload-pack.
async fn org_root_pack(
    Extension(product): Extension<Product>,
    Path((org, source_id)): Path<(Uuid, String)>,
    request: Request,
) -> Response {
    let root = CorpusRoot {
        organization: Some(org),
        source_id: Some(source_id),
    };
    corpus_pack_of(&product, root, request).await
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct StatusQuery {
    #[serde(default)]
    pub refresh: Option<bool>,
}

async fn gearbox_status(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Query(query): Query<StatusQuery>,
) -> ApiResult<JsonBody<GearboxStatusDto>> {
    let profiles = PROFILES.iter().map(|p| (*p).to_string()).collect();
    let Some(gearbox) = product.gearbox.as_ref() else {
        return Ok(Json(GearboxStatusDto {
            enabled: false,
            engine_version: None,
            corpus_url: None,
            corpus_ref: None,
            corpus_commit: None,
            source_id: super::gearbox::corpus_source_id().to_string(),
            profiles,
            problem: Some("STUDIO_GEARBOX_WORKDIR is not set".to_string()),
            sources: Vec::new(),
            shadowed: Vec::new(),
            unreadable: Vec::new(),
            frontx: FrontxDefaultsDto::from_env(),
        }));
    };
    let scope = product
        .scope(
            &ctx,
            ctx.subject_tenant_id(),
            query.refresh.unwrap_or(false),
        )
        .await;
    let status = gearbox.status(scope).await;
    Ok(Json(GearboxStatusDto {
        enabled: true,
        engine_version: status.engine_version,
        corpus_url: Some(status.corpus_url),
        corpus_ref: Some(status.corpus_ref),
        corpus_commit: status.corpus_commit,
        source_id: gearbox.corpus_source_id(scope),
        profiles,
        problem: status.problem,
        shadowed: status.shadowed,
        unreadable: scope
            .map(|org| gearbox.unreadable_sources_of(org))
            .unwrap_or_default()
            .into_iter()
            .map(UnreadableSourceDto::from)
            .collect(),
        frontx: FrontxDefaultsDto::from_env(),
        sources: status
            .sources
            .into_iter()
            .map(|s| GearboxSourceDto {
                source_id: s.source_id,
                repo: s.repo,
                git_ref: s.git_ref,
                commit: s.commit,
                gears: u32::try_from(s.gears).unwrap_or(u32::MAX),
                connection_id: s.connection_id,
                tier: s.tier.to_string(),
            })
            .collect(),
    }))
}

/// Where a project's product description goes in its repository: where it was
/// last written, so a project keeps one description however its id changes
/// (projects created before `products/<id>/` keep theirs at the root), and
/// otherwise `products/<id>/product.gdl`, the layout the IDE's Gearbox finds
/// and New Product suggests. Recorded with every write, so a reader follows the
/// record.
fn product_path_for(record: Option<&Value>, product_id: &str) -> String {
    record
        .and_then(|r| r.pointer("/written/path"))
        .and_then(Value::as_str)
        .filter(|p| super::gearbox::is_product_path(p))
        .map_or_else(
            || super::gearbox::product_gdl_path(product_id),
            str::to_owned,
        )
}

/// `f`'s output and how long it took, in milliseconds: a slow stage shows up
/// in the log by name.
async fn timed<T>(f: impl std::future::Future<Output = T>) -> (T, u128) {
    let started = std::time::Instant::now();
    let out = f.await;
    (out, started.elapsed().as_millis())
}

async fn preview_product(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<ProductPreviewRequest>,
) -> ApiResult<Response> {
    let reached = product.reach(&ctx, project_id).await?;
    let started = std::time::Instant::now();
    let gearbox = product.gearbox()?;
    let invalid = |e: anyhow::Error| {
        StudioProductError::invalid_argument()
            .with_constraint(format!("{e:#}"))
            .create()
    };
    let profile = body.profile.clone().unwrap_or_else(|| "dev".to_string());
    let name = body
        .name
        .clone()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| body.product_id.clone());
    let name_for_record = name.clone();
    // Three reads that do not need each other: the record, the corpus the
    // project's organization reads, and the repository the description goes
    // to. Read side by side; each stage's time is logged.
    let project = project_id.to_string();
    let ((record, record_ms), (scope, scope_ms), (repo, repo_ms), (home, home_ms)) = tokio::join!(
        timed(product.service.get_project_product(&ctx, &project)),
        timed(product.scope(&ctx, project_id, false)),
        timed(product.service.write_repo(&ctx, &project)),
        timed(product.home(&reached, project_id)),
    );
    tracing::info!(
        %project_id,
        record_ms,
        scope_ms,
        repo_ms,
        home_ms,
        "studio-product: preview inputs read"
    );
    // The project's own repository is read as a build reads it (ADR-0060
    // §6): a description of its gears without it would leave them out.
    // A home source the server cannot read is checked without, and said in
    // the answer rather than left out silently.
    let (home, unreadable) = match home {
        Err(e) => match e.downcast::<super::project_roots::HomeUnreadable>() {
            Ok(why) => {
                tracing::warn!(%project_id, source = %why.0.source, reason = %why.0.reason, "studio-product: the check runs without the project's home source");
                (Ok(None), vec![UnreadableSourceDto::from(why.0)])
            }
            Err(e) => (Err(e), Vec::new()),
        },
        ok => (ok, Vec::new()),
    };
    let home = home.map_err(|e| {
        if e.downcast_ref::<super::gearbox::HomeStillReading>()
            .is_some()
        {
            CanonicalError::service_unavailable()
                .with_detail(format!("{e:#}"))
                .create()
        } else {
            invalid(e)
        }
    })?;
    let record = record.map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    // The whole product, with the request's fields only overriding (ADR-0060
    // §4): a save that names only its gears keeps the record's configuration
    // and frontend, and one that names none keeps its gears.
    let composed = super::save_guard::compose_request(
        &body.gears,
        body.config.as_ref(),
        record.as_ref().map(|n| &n.value),
    );
    // Saving no gears is how a product project gets its `product.gdl` when it
    // is created; previewing none has nothing to show.
    if composed.gears.is_empty() && !body.write.unwrap_or(false) {
        return Err(invalid(anyhow::anyhow!("pick at least one gear")));
    }
    let config = super::gearbox::gear_config_from(composed.config.as_ref()).map_err(invalid)?;
    let product_path = product_path_for(record.as_ref().map(|n| &n.value), &body.product_id);
    // The frontend the Frontend section saved with the product: the
    // description is the whole product, its screens with its gears, once the
    // engine reads them.
    let frontend = if super::gearbox::engine_reads_frontx() {
        super::gearbox::frontend_pick_from(record.as_ref().and_then(|n| n.value.get("frontend")))
            .map_err(invalid)?
    } else {
        None
    };
    // What the caller changed against the record: the latest revision is
    // edited by that alone (ADR-0060 §4), never written over by a render.
    let kept = product.service.descriptions().is_some();
    let write = body.write.unwrap_or(false);
    let latest = if kept {
        product
            .service
            .latest_description(&reached, project_id)
            .await
            .map_err(|e| descriptions_rest::internal(&e))?
    } else {
        None
    };
    let latest_text = match &latest {
        Some(l) => Some(l.text.clone()),
        // Without kept revisions, the repository's file is the latest. A
        // read that failed is no missing file: written over by a render, the
        // description would lose what the record does not hold.
        None if write && !kept => product
            .service
            .read_project_file(&reached, &project, &product_path)
            .await
            .map_err(|e| write_problem("the description could not be read", &e))?,
        None => None,
    };
    let record_value = record.as_ref().map(|n| &n.value);
    let removed: Vec<String> = record_value
        .and_then(super::port::picks_of)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !composed.gears.contains(p))
        .collect();
    let config_before =
        super::gearbox::gear_config_from(record_value.and_then(|r| r.get("config")))
            .unwrap_or_default();
    let config_changed: Vec<String> = config
        .iter()
        .filter(|(k, v)| config_before.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .chain(
            config_before
                .keys()
                .filter(|k| !config.contains_key(*k))
                .cloned(),
        )
        .collect();
    let frontend_change = match record_value.and_then(|r| r.get("frontend")) {
        Some(Value::Null) => super::description_edit::FrontendChange::Remove,
        Some(_) if frontend.is_some() => super::description_edit::FrontendChange::Write,
        _ => super::description_edit::FrontendChange::Keep,
    };
    let input = PreviewInput {
        latest: latest_text,
        removed,
        config_changed,
        frontend_change,
        product_id: body.product_id.clone(),
        product_path: product_path.clone(),
        name,
        gears: composed.gears.clone(),
        profile: profile.clone(),
        config: config.clone(),
        repo,
        // A check may take the answer of an earlier check of the same text
        // against the same commits (the key holds both): it is the answer a
        // fresh run gives.
        reuse: true,
        frontend,
        home,
        development: body.strictness.as_deref().map(str::trim) == Some("dev"),
    };
    // The text first, without the engine: it is all a save keeps, so a save
    // never waits on a check to be kept (the check of a product of sixty
    // gears outlasted the gateway, and the save was lost with it).
    let described = gearbox.describe(scope, &input).await.map_err(|e| {
        if let Some(drop) = e.downcast_ref::<super::description_edit::WouldDrop>() {
            StudioProductError::failed_precondition()
                .with_precondition_violation(
                    "product_description",
                    drop.to_string(),
                    super::description_edit::DESCRIPTION_WOULD_DROP,
                )
                .create()
        } else if e
            .downcast_ref::<super::gearbox::HomeStillReading>()
            .is_some()
        {
            CanonicalError::service_unavailable()
                .with_detail(format!("{e:#}"))
                .create()
        } else {
            invalid(e)
        }
    })?;
    let product_gdl = described.product_gdl.clone();
    let gdl_sha256 = super::descriptions::digest(&product_gdl);
    let composition = described.composition.clone();
    let corpus_commit = described.corpus_commit.clone();

    // ADR-0053 §1: a save is a revision Studio keeps; the repository is
    // written only when the person publishes (§3). A deployment whose gear
    // has no database keeps writing branches, as before.
    let mut description_revision = None;
    if write && kept {
        // Nothing the latest revision had and the product still wants is
        // dropped without a word (ADR-0060 §4).
        if let Some(latest) = &latest {
            let frontend_kept = record
                .as_ref()
                .and_then(|n| n.value.get("frontend"))
                .is_some_and(|f| !f.is_null());
            let lost = super::save_guard::stripped(
                &latest.text,
                &product_gdl,
                &composed.gears,
                frontend_kept,
            );
            if !lost.is_empty() {
                return Err(invalid(anyhow::anyhow!(
                    "the save is refused, so revision {} is not stripped: {}",
                    latest.revision,
                    lost.join("; ")
                )));
            }
        }
        let base = match body.base_revision {
            Some(b) => Some(b),
            None => latest.as_ref().map(|l| l.revision),
        };
        let saved = product
            .service
            .save_description(
                &reached,
                project_id,
                base,
                &product_gdl,
                super::descriptions::SOURCE_STUDIO,
                Some(&product_path),
            )
            .await
            .map_err(|e| descriptions_rest::internal(&e))?;
        description_revision = Some(match saved {
            super::descriptions::Saved::Created(r) => ProductPreviewRevisionDto {
                revision: r.revision,
                created: true,
                sha256: r.sha256,
            },
            super::descriptions::Saved::Unchanged(r) => ProductPreviewRevisionDto {
                revision: r.revision,
                created: false,
                sha256: r.sha256,
            },
            super::descriptions::Saved::Stale(latest) => {
                return Ok(descriptions_rest::conflict_response(
                    body.base_revision,
                    latest,
                    product_gdl,
                ));
            }
        });
    }
    let publish = body.publish.unwrap_or(false)
        || body.open_pr.unwrap_or(false)
        || body.onto_base.unwrap_or(false);
    let written = if write && kept && publish {
        let share = if body.open_pr.is_none() && body.onto_base.is_none() {
            product
                .service
                .write_share_mode(&ctx, &project_id.to_string())
                .await
        } else {
            None
        };
        let (_, onto_base) = save_mode(body.open_pr, body.onto_base, share);
        let p = product
            .service
            .publish_description(&reached, project_id, onto_base)
            .await
            .map_err(|e| {
                descriptions_rest::not_reachable(&e)
                    .unwrap_or_else(|| write_problem("publishing product.gdl failed", &e))
            })?;
        Some(ProductWriteDto {
            branch: p.branch,
            commit_sha: p.commit_sha,
            pr_url: p.pr_url,
        })
    } else if write && !kept {
        // A `product/…` branch named after the content by default, so the
        // same description saved twice lands on the branch it already has
        // (`write_scaffold` returns it rather than refusing), and a
        // connected repository that is shared never has its base branch moved
        // by a preview. `onto_base` is for a repository the product owns
        // outright: a session opens the base branch, so there the description
        // is in the IDE the moment "Open in IDE" lands.
        let share = if body.open_pr.is_none() && body.onto_base.is_none() {
            product
                .service
                .write_share_mode(&ctx, &project_id.to_string())
                .await
        } else {
            None
        };
        let (open_pr, onto_base) = save_mode(body.open_pr, body.onto_base, share);
        let branch =
            (!onto_base).then(|| format!("product/{}-{}", body.product_id, &gdl_sha256[..8]));
        let pr_title = open_pr.then(|| format!("Describe the {} product", body.product_id));
        let w = product
            .service
            .write_to_project_repo(
                &reached,
                &project_id.to_string(),
                branch.as_deref(),
                &[super::scaffold::ScaffoldFile {
                    path: product_path.clone(),
                    content: product_gdl.clone(),
                }],
                &format!("product: describe {} for Gearbox", body.product_id),
                pr_title.as_deref(),
            )
            .await
            .map_err(|e| write_problem("writing product.gdl failed", &e))?;
        Some(ProductWriteDto {
            branch: w.branch,
            commit_sha: w.commit_sha,
            pr_url: w.pr_url,
        })
    } else {
        None
    };

    // The preview is the project's product now: what was asked, what the
    // engine said, and where it was saved. Recorded on every run, so the
    // project remembers its product without anybody pressing a second button.
    let mut record = serde_json::Map::new();
    record.insert("product_id".into(), body.product_id.clone().into());
    record.insert("name".into(), name_for_record.into());
    record.insert("gears".into(), serde_json::json!(composed.gears));
    record.insert(
        "config".into(),
        serde_json::to_value(&config).unwrap_or(Value::Null),
    );
    if let Some(w) = &written {
        record.insert(
            "written".into(),
            serde_json::json!({
                "branch": w.branch,
                "commit_sha": w.commit_sha,
                "pr_url": w.pr_url,
                "path": product_path,
            }),
        );
    }
    // A save is recorded now, before its check: what was saved stands
    // whatever the check says and however long it takes. A check alone is
    // recorded with its verdict, as before.
    if write {
        record_product(
            &product.service,
            &ctx,
            project_id,
            std::mem::take(&mut record),
        )
        .await;
    }

    // The check runs on a task of its own, so it finishes -- and its verdict
    // is kept under `checks.<profile>` -- even when nobody waits for it any
    // more: a save answers by `SAVE_ANSWERS_WITHIN` whether or not it is done, and
    // the gateway may give up on a check alone.
    let check = tokio::spawn(check_and_record(
        Arc::clone(gearbox),
        Arc::clone(&product.service),
        ctx.clone(),
        project_id,
        scope,
        input,
        described,
        record,
    ));
    let checked = if write {
        let left = SAVE_ANSWERS_WITHIN.saturating_sub(started.elapsed());
        tokio::time::timeout(left, check).await.ok()
    } else {
        Some(check.await)
    };
    let verdict = match checked {
        Some(Ok(Ok(preview))) => Verdict::Checked(preview.resolution),
        Some(Ok(Err(e))) if !write => return Err(invalid(e)),
        Some(Ok(Err(e))) => {
            tracing::warn!(%project_id, error = %format!("{e:#}"), "gearbox: the check of a saved description failed");
            Verdict::Failed(format!("{e:#}"))
        }
        Some(Err(e)) => {
            return Err(CanonicalError::internal(format!("the check task failed: {e}")).create());
        }
        None => {
            tracing::info!(%project_id, %profile, "gearbox: the save answers before its check; the check is kept when it finishes");
            Verdict::Checking
        }
    };

    Ok(axum::response::IntoResponse::into_response(axum::Json(
        preview_dto(
            ProductPreviewDto {
                ok: false,
                product_gdl,
                gdl_sha256,
                profile,
                diagnostics: Vec::new(),
                applications: Vec::new(),
                gears: Vec::new(),
                added: composition
                    .added_hosts
                    .into_iter()
                    .map(|(host, plugin)| GearboxAddedDto {
                        reason: format!("host of {plugin}"),
                        id: host,
                    })
                    .collect(),
                plugin_options: composition
                    .plugin_options
                    .into_iter()
                    .map(|(host, available)| GearboxPluginOptionDto { host, available })
                    .collect(),
                not_described: composition.not_described,
                corpus_commit,
                written,
                description_revision,
                checking: false,
                unreadable,
            },
            verdict,
        ),
    )))
}

/// The api-gateway's request timeout: fixed at 30 s in cf-gears-api-gateway
/// 0.5.2, which has no setting for it (config/*.yaml say so).
const GATEWAY_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// By when, from its start, a save answers: with its check when the check is
/// done by then, else without it. Well inside [`GATEWAY_REQUEST_TIMEOUT`], so
/// a save is never lost to the gateway; the check carries on and is kept
/// under the product's `checks.<profile>`.
const SAVE_ANSWERS_WITHIN: std::time::Duration = std::time::Duration::from_secs(20);
const _: () = assert!(SAVE_ANSWERS_WITHIN.as_secs() + 5 < GATEWAY_REQUEST_TIMEOUT.as_secs());

/// What the engine said of a description, as far as the request knows.
enum Verdict {
    Checked(super::gearbox::Resolution),
    /// Still running: kept on the product's record when it finishes.
    Checking,
    /// The engine could not check it (a save stands regardless).
    Failed(String),
}

/// `dto` with the engine's verdict in it.
fn preview_dto(mut dto: ProductPreviewDto, verdict: Verdict) -> ProductPreviewDto {
    match verdict {
        Verdict::Checked(r) => {
            dto.ok = !r.diagnostics.iter().any(|d| d.is_error());
            dto.diagnostics = r
                .diagnostics
                .into_iter()
                .map(|d| GearboxDiagnosticDto {
                    code: d.code,
                    severity: d.severity,
                    message: d.message,
                    help: d.help,
                    file: d.file,
                    line: d.line,
                })
                .collect();
            dto.applications = r
                .applications
                .into_iter()
                .map(|a| GearboxApplicationDto {
                    name: a.name,
                    kind: a.kind,
                    anchor: a.anchor,
                    gears: a.gears,
                    replicas: a.replicas,
                    listens: a
                        .listens
                        .into_iter()
                        .map(|l| GearboxListenDto {
                            name: l.name,
                            gear: l.gear,
                            address: l.address,
                        })
                        .collect(),
                })
                .collect();
            dto.gears = r
                .gears
                .into_iter()
                .map(|g| GearboxGearDto {
                    id: g.id,
                    crate_name: g.crate_name,
                    reasons: g.reasons,
                })
                .collect();
        }
        Verdict::Checking => {
            dto.ok = false;
            dto.checking = true;
        }
        Verdict::Failed(why) => {
            dto.ok = false;
            dto.diagnostics = vec![GearboxDiagnosticDto {
                code: "check-failed".to_owned(),
                severity: "error".to_owned(),
                message: format!("the engine could not check the description: {why}"),
                help: Some("the description is saved; check it again".to_owned()),
                file: None,
                line: None,
            }];
        }
    }
    dto
}

/// Merge `patch` into the project's product record. A failure is logged,
/// not the request's: what was asked stands, only its memory is lost.
async fn record_product(
    service: &ProductService,
    ctx: &SecurityContext,
    project_id: Uuid,
    patch: serde_json::Map<String, Value>,
) {
    if patch.is_empty() {
        return;
    }
    if let Err(e) = service
        .update_project_product(ctx, &project_id.to_string(), patch)
        .await
    {
        tracing::warn!(error = %format!("{e:#}"), "gearbox: could not record the project's product");
    }
}

/// The engine's check of `described` for its profile, kept on the project's
/// product record -- with `record`, what else the request records -- under
/// `checks.<profile>` (ADR-0057) and `last_preview`. Run on a task of its
/// own, so the verdict is kept whether or not anybody still waits for it.
#[allow(clippy::too_many_arguments)]
async fn check_and_record(
    gearbox: Arc<Gearbox>,
    service: Arc<ProductService>,
    ctx: SecurityContext,
    project_id: Uuid,
    scope: Scope,
    input: PreviewInput,
    described: super::gearbox::Described,
    mut record: serde_json::Map<String, Value>,
) -> anyhow::Result<super::gearbox::Preview> {
    let profile = input.profile.clone();
    // Nobody may be waiting any more (the gateway gives up at 30 s): a check
    // that fails says why here, or its cause is lost with the request.
    let preview = match gearbox.check(scope, input, described).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(%project_id, %profile, error = %format!("{e:#}"), "gearbox: a check did not finish");
            return Err(e);
        }
    };
    let (check, last) = check_record(&preview, &profile);
    record.insert("last_preview".into(), last);
    let mut checks = serde_json::Map::new();
    checks.insert(profile, check);
    record.insert("checks".into(), Value::Object(checks));
    record_product(&service, &ctx, project_id, record).await;
    Ok(preview)
}

/// A profile's kept check (ADR-0057), and `last_preview`: the same with the
/// profile in it, for older readers. The description's hash says whether the
/// check is still about the product as it is now.
fn check_record(preview: &super::gearbox::Preview, profile: &str) -> (Value, Value) {
    let r = &preview.resolution;
    let errors = r.diagnostics.iter().filter(|d| d.is_error()).count();
    let warnings = r
        .diagnostics
        .iter()
        .filter(|d| d.severity == "warning")
        .count();
    let check = serde_json::json!({
        "ok": errors == 0,
        "errors": errors,
        "warnings": warnings,
        "applications": r.applications.iter().map(|a| &a.name).collect::<Vec<_>>(),
        "gears": r.gears.iter().map(|g| &g.crate_name).collect::<Vec<_>>(),
        "infrastructure": preview.infrastructure,
        "corpus_commit": preview.corpus_commit,
        "gdl_sha256": super::descriptions::digest(&preview.product_gdl),
    });
    let mut last = check.clone();
    if let Some(o) = last.as_object_mut() {
        o.insert("profile".into(), profile.into());
    }
    (check, last)
}

async fn create_repo(
    OrgCtx(ctx): OrgCtx,
    Extension(product): Extension<Product>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<CreateRepoRequest>,
) -> ApiResult<(StatusCode, JsonBody<CreateRepoResultDto>)> {
    let reached = product.reach(&ctx, project_id).await?;
    let created = product
        .service
        .create_project_repo(
            &reached,
            &project_id.to_string(),
            body.tenant,
            body.connection_id,
            body.owner.as_deref(),
            body.is_org.unwrap_or(false),
            &body.name,
            body.private.unwrap_or(true),
        )
        .await
        .map_err(|e| write_problem("create repo failed", &e))?;
    Ok((
        StatusCode::CREATED,
        Json(CreateRepoResultDto {
            full_name: created.full_name,
            html_url: created.html_url,
            default_branch: created.default_branch,
        }),
    ))
}

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Arc<ProductService>,
    hub: Arc<ClientHub>,
    gearbox: Option<Arc<Gearbox>>,
) -> Router {
    let router = OperationBuilder::get("/studio-product/v1/projects/{project_id}/gear-repo")
        .operation_id("studio_product.get_project_repo")
        .summary("The project source new gears go to (0 or 1 node)")
        .description(
            "Returns the project's source marked `gears_here` (ADR-0060), the \
                 repository \"Create a gear\" writes into, as zero or one node \
                 `{tenant, connection_id, repo, branch, source: true}`. The old \
                 per-project gear repository record is folded into the project's \
                 sources the first time it is read, and answered as it was until \
                 it can be. It decides neither where product.gdl is published nor \
                 what a build clones.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(get_project_repo)
        .json_response_with_schema::<ProductRecordListDto>(
            openapi,
            StatusCode::OK,
            "Connected gear repo",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/projects/{project_id}/gear-repo")
        .operation_id("studio_product.set_project_repo")
        .summary("Mark the project source new gears go to")
        .description(
            "Marks the project source that is this repository `gears_here` \
                 (ADR-0060), adding it to the project's sources when it is not \
                 one, and clears the mark on every other source. The branch \
                 defaults to the repository's default branch, else `main`. The repository is reached through a studio-connector \
                 connection, so its credential stays in credstore. The \
                 connection must be the organization's own -- held by it, a \
                 workspace or a project of it; one inherited from the platform \
                 or held by another organization is a 400 `CONNECTION_NOT_OWNED`.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(set_project_repo)
        .json_request::<SetProjectRepoRequest>(openapi, "Gear repository")
        .json_response_with_schema::<ProductRecordDto>(
            openapi,
            StatusCode::OK,
            "Connected gear repo",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/projects/{project_id}/scaffold")
        .operation_id("studio_product.scaffold_gear")
        .summary("Write a scaffolded gear skeleton into the project's connected gear repo")
        .description(
            "Writes a gear skeleton on a branch named after the slug, and opens \
                 a pull request when asked to. The repository is the project's \
                 gear repository; without one, the organization's gear repository \
                 (ADR-0042); without that, the project's own repository from its \
                 sources. Returns what was written, the repository (`repo`) and \
                 which of the three it was (`target`: `project`, `organization` \
                 or `sources`); a dry run says the same of where it would go. \
                 Written only through a connection the organization owns: one \
                 inherited from the platform is a 400 `CONNECTION_NOT_OWNED`.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(scaffold_gear)
        .json_request::<ScaffoldRequest>(openapi, "Gear scaffold")
        .json_response_with_schema::<ScaffoldResultDto>(openapi, StatusCode::OK, "Scaffold written")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/projects/{project_id}/create-repo")
        .operation_id("studio_product.create_repo")
        .summary("Create a new repository via the connector and set it as the project's gear repo")
        .description(
            "Creates a repository through the project's connector and records \
                 it as that project's gear repository in one step, so a new \
                 project does not need the repository to exist first. Answers 201; \
                 `GET …/projects/{project_id}/gear-repo` reads the record back. \
                 A connection the organization does not own (the platform's, \
                 inherited) is a 400 `CONNECTION_NOT_OWNED`; nothing is created.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(create_repo)
        .json_request::<CreateRepoRequest>(openapi, "New repository")
        .json_response_with_schema::<CreateRepoResultDto>(
            openapi,
            StatusCode::CREATED,
            "Created repository",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-product/v1/projects/{project_id}/product")
        .operation_id("studio_product.get_project_product")
        .summary("The product a project is composing out of gears")
        .description(
            "The gears picked for the project's product, and what the Gearbox \
                 engine said of it per deployment profile (`checks`, ADR-0057) and \
                 at the last preview. Empty until something is picked.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(get_project_product)
        .json_response_with_schema::<ProductRecordListDto>(
            openapi,
            StatusCode::OK,
            "Project product",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-product/v1/gdl-file")
        .operation_id("studio_product.get_gdl_file")
        .summary("A component's description file, as the server's checkout holds it")
        .description(
            "The `gear.gdl` of a gear (`gear`, engine id or crate name), or a `.gdl` \
             file at `path` (a micro-frontend's `frontx.gdl`, a service's \
             `service.gdl`), read from the project's own repository first and then \
             from the gear repositories its product reads. 404 when none has it. \
             Writes nothing.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "Project tenant id")
        .query_param("gear", false, "A gear's engine id or crate name")
        .query_param("path", false, "A .gdl path relative to a repository's root")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(get_gdl_file)
        .json_response_with_schema::<GdlFileDto>(openapi, StatusCode::OK, "The file")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::put("/studio-product/v1/projects/{project_id}/product")
        .operation_id("studio_product.upsert_project_product")
        .summary("Save which gears a project's product is made of")
        .description(
            "Merges the given fields into the project's product record; \
                 fields left out keep their value.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(save_project_product)
        .json_request::<SaveProjectProductRequest>(openapi, "Product fields")
        .json_response_with_schema::<ProductRecordDto>(openapi, StatusCode::OK, "Saved product")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-product/v1/gearbox/extension-points")
        .operation_id("studio_product.list_extension_points")
        .summary("The hosts a new plugin gear can fill, from the Gearbox engine's catalogue")
        .description(
            "One entry per host extension point in the gear corpus: the host crate, \
             the SDK crate the point is declared in, and whether the host can run \
             in a product. A scaffold with `gear_kind: plugin` names one as \
             `plugin_host`.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(extension_points)
        .json_response_with_schema::<ExtensionPointListDto>(
            openapi,
            StatusCode::OK,
            "Extension points",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/gearbox/complete")
        .operation_id("studio_product.resolve_product")
        .summary("Complete picked gears into a set the Gearbox engine can resolve")
        .description(
            "Drops what the gear catalogue proves cannot run (a gear with required \
             configuration nobody set, a host no plugin fills, a plugin with no \
             host, a gear that must run with one of those), adds a plugin for a \
             host that has none and a REST host for REST gears, and says why for \
             each. Writes nothing.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(complete_product)
        .json_request::<CompleteProductRequest>(openapi, "Picked gears")
        .json_response_with_schema::<CompleteProductDto>(openapi, StatusCode::OK, "Completed picks")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/gearbox/brings")
        .operation_id("studio_product.query_gear_brings")
        .summary("What adding one gear would bring into a product with it")
        .description(
            "From the gear catalogue alone: the gears the candidate would add (the \
             ones it must share a binary with, the host a plugin runs under, what \
             completion adds for it), each with why and whether it keeps its own \
             database, and every contract the product would then get from two gears \
             — the second audit store a certified platform cannot keep. Ask it before \
             adding a gear. Writes nothing; the engine still resolves the product.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(gear_brings)
        .json_request::<GearBringsRequest>(openapi, "The product's gears and the candidate")
        .json_response_with_schema::<GearBringsDto>(openapi, StatusCode::OK, "What it brings")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/gearbox/config-schema")
        .operation_id("studio_product.query_gear_config_schemas")
        .summary("The configuration fields of named gears, as their gear.gdl declares them")
        .description(
            "For each named gear (crate name or engine id, at most 200): its config \
             fields with `required`, `default`, and `derived` for the addresses \
             generation writes. A required field with no default that the product \
             does not set is what makes the engine refuse it. A gear the corpus \
             does not describe answers with no `id` and no fields. Writes nothing.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(gear_config_schemas)
        .json_request::<GearConfigSchemaRequest>(openapi, "Gears to describe")
        .json_response_with_schema::<GearConfigSchemaListDto>(
            openapi,
            StatusCode::OK,
            "Config schemas",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-product/v1/gearbox/catalogue")
        .operation_id("studio_product.get_gearbox_catalogue")
        .summary("The gear corpus's catalogue, as the Gearbox engine reads it")
        .description(
            "Every gear the corpus describes, read by the engine from the gear \
             repositories this backend keeps checked out, with each repository in \
             `roots`. An IDE whose workspace holds no gear corpus lists the gears \
             from here instead of cloning it, and brings each repository in when \
             asked.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(gearbox_catalogue)
        .json_response_with_schema::<GearboxCatalogueDto>(openapi, StatusCode::OK, "Catalogue")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // The corpus Git relay. `.anonymous().exposed()` for the reason studio-git
    // gives: `git` sends Basic credentials, which the gateway's Bearer-only
    // layer would refuse before they arrive; `authenticate_member` is the check.
    let router = OperationBuilder::get("/studio-product/v1/gearbox/corpus/info/refs")
        .operation_id("studio_product.get_corpus_refs")
        .summary("Git smart-HTTP ref advertisement for the gear corpus")
        .description(
            "The first request of a clone of the gear corpus through this backend. \
             Authenticated with the member's Studio token as the Basic password (or a \
             Bearer token); the corpus's own token is attached upstream and never \
             returned. Fetch only.",
        )
        .tag("StudioProduct")
        .anonymous()
        .exposed()
        .handler(corpus_refs)
        .text_response(
            StatusCode::OK,
            "Ref advertisement",
            "application/x-git-upload-pack-advertisement",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/gearbox/corpus/git-upload-pack")
        .operation_id("studio_product.pull_corpus_pack")
        .summary("Git smart-HTTP upload-pack (clone and fetch) for the gear corpus")
        .description(
            "Streams the negotiation to the corpus's host with its token attached, \
                 and streams the pack back.",
        )
        .tag("StudioProduct")
        .anonymous()
        .exposed()
        .handler(corpus_pack)
        .text_response(
            StatusCode::OK,
            "Pack",
            "application/x-git-upload-pack-result",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // One relay per root (ADR-0046 phase 2): the platform's by source id, and
    // an organization's own under the organization, for its members only.
    let router = OperationBuilder::get("/studio-product/v1/gearbox/corpus/{source_id}/info/refs")
        .operation_id("studio_product.get_root_refs")
        .summary("Git smart-HTTP ref advertisement for one of the platform's gear repositories")
        .description(
            "The first request of a clone of the platform's gear repository \
             `source_id` through this backend, its token attached upstream. \
             Authenticated like the corpus relay. Fetch only.",
        )
        .tag("StudioProduct")
        .anonymous()
        .exposed()
        .path_param("source_id", "The gear repository's source id")
        .handler(root_refs)
        .text_response(
            StatusCode::OK,
            "Ref advertisement",
            "application/x-git-upload-pack-advertisement",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router =
        OperationBuilder::post("/studio-product/v1/gearbox/corpus/{source_id}/git-upload-pack")
            .operation_id("studio_product.pull_root_pack")
            .summary("Git smart-HTTP upload-pack for one of the platform's gear repositories")
            .description(
                "Streams the negotiation to the repository's host with its token \
                 attached, and streams the pack back.",
            )
            .tag("StudioProduct")
            .anonymous()
            .exposed()
            .path_param("source_id", "The gear repository's source id")
            .handler(root_pack)
            .text_response(
                StatusCode::OK,
                "Pack",
                "application/x-git-upload-pack-result",
            )
            .error_401(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .register(router, openapi);

    let router = OperationBuilder::get(
        "/studio-product/v1/organizations/{organization_id}/gearbox/corpus/{source_id}/info/refs",
    )
    .operation_id("studio_product.get_org_root_refs")
    .summary("Git smart-HTTP ref advertisement for one of an organization's gear repositories")
    .description(
        "The first request of a clone of the organization's own gear repository \
         `source_id`, for the organization's members; 404 for anyone else. Fetch \
         only.",
    )
    .tag("StudioProduct")
    .anonymous()
    .exposed()
    .path_param("organization_id", "The organization")
    .path_param("source_id", "The gear repository's source id")
    .handler(org_root_refs)
    .text_response(
        StatusCode::OK,
        "Ref advertisement",
        "application/x-git-upload-pack-advertisement",
    )
    .error_400(openapi)
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::post(
        "/studio-product/v1/organizations/{organization_id}/gearbox/corpus/{source_id}/git-upload-pack",
    )
    .operation_id("studio_product.pull_org_root_pack")
    .summary("Git smart-HTTP upload-pack for one of an organization's gear repositories")
    .description(
        "Streams the negotiation to the repository's host with its token attached, \
         for the organization's members.",
    )
    .tag("StudioProduct")
    .anonymous()
    .exposed()
    .path_param("organization_id", "The organization")
    .path_param("source_id", "The gear repository's source id")
    .handler(org_root_pack)
    .text_response(
        StatusCode::OK,
        "Pack",
        "application/x-git-upload-pack-result",
    )
    .error_401(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    let router = OperationBuilder::get("/studio-product/v1/gearbox")
        .operation_id("studio_product.get_gearbox_status")
        .summary("Whether product previews can run, and against which gear corpus")
        .description(
            "Reports the Gearbox engine version and the gear corpus checkout \
             previews resolve against: every gear repository it reads, in order \
             (ADR-0046). A session opened for a product project checks out the \
             first beside the project, under `source_id`.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(
            "refresh",
            false,
            "`true`: list the platform's gear repositories again now, rather than \
             within the minute",
        )
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(gearbox_status)
        .json_response_with_schema::<GearboxStatusDto>(openapi, StatusCode::OK, "Engine status")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-product/v1/projects/{project_id}/product/preview")
        .operation_id("studio_product.materialize_product_preview")
        .summary("Compose a product.gdl from picked gears and resolve it")
        .description(
            "Writes a product.gdl naming the picked gears (a plugin under the host \
         whose extension point it fills), then asks the Gearbox engine to \
         validate and resolve it for one deployment profile. Returns the \
         description, the engine's diagnostics, and the applications and gears \
         the resolution arrived at. With `write`, also saves product.gdl as the \
         project's next description revision, which Studio keeps (ADR-0053): \
         made against `base_revision`, a 409 with both texts when that is not \
         the latest -- unless the text is the latest's already, which is that \
         revision (`created: false`), so a save sent again is safe. A save \
         answers within 20 s: with the engine's verdict when it is done by then, \
         else `checking: true` and none, the check carrying on. With `publish` \
         (or `open_pr` / `onto_base`) it is also \
         published to the repository, onto `product/<id>` with one pull request \
         or onto the base branch. A deployment whose product gear has no \
         database commits it onto a branch instead, as before. `write` with no \
         gears saves the description a new product project starts from, without \
         resolving it. A write through a connection the organization does not \
         own is a 400 `CONNECTION_NOT_OWNED`. The verdict is kept on the \
         product under `checks.<profile>` with the description's hash, beside \
         the other profiles' (ADR-0057), whenever the check finishes.",
        )
        .tag("StudioProduct")
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project_id", "Project tenant id")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(preview_product)
        .json_request::<ProductPreviewRequest>(openapi, "Picked gears")
        .json_response_with_schema::<ProductPreviewDto>(openapi, StatusCode::OK, "Preview")
        .json_response_with_schema::<descriptions_rest::ProductDescriptionConflictDto>(
            openapi,
            StatusCode::CONFLICT,
            "Saved against a revision that is no longer the latest: both texts",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = explanations_rest::register(router, openapi);
    let router = descriptions_rest::register(router, openapi);
    let router = description_ops_rest::register(router, openapi);
    let router = gear_match_rest::register(router, openapi);
    let router = assembly_rest::register(router, openapi);
    let router = gear_match_usage_rest::register(router, openapi);
    let router = check_task::register(router, openapi);
    let router = gear_match_settings_rest::register(router, openapi);
    let router = register_legacy_routes(router, openapi);
    let product = Product::new(service, hub, gearbox);
    // The queued checks run through the same handle the routes do.
    check_task::serve(&product);
    router.layer(Extension(product))
}

/// The paths these routes had under `studio-components-catalog` that a client
/// already in the field still calls: the IDE's remote catalogue
/// (`theia/studio`, `gearbox-remote-catalogue.ts`) and a desktop clone of the
/// corpus, whose `origin` is the path it was cloned from. Same handlers.
/// Remove once no supported desktop release reads them.
fn register_legacy_routes(router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    let router = OperationBuilder::get("/studio-components-catalog/v1/gearbox/catalogue")
        .operation_id("studio_components_catalog.get_gearbox_catalogue")
        .summary("Deprecated: the gear corpus's catalogue, now under studio-product")
        .description(
            "The same answer as `GET /studio-product/v1/gearbox/catalogue`, kept \
             for IDEs released before the product became its own gear.",
        )
        .tag("StudioComponentsCatalog")
        .authenticated()
        .require_license_features::<License>([])
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(gearbox_catalogue)
        .json_response_with_schema::<GearboxCatalogueDto>(openapi, StatusCode::OK, "Catalogue")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-components-catalog/v1/gearbox/corpus/info/refs")
        .operation_id("studio_components_catalog.get_corpus_refs")
        .summary("Deprecated: Git ref advertisement for the gear corpus, now under studio-product")
        .description(
            "The same relay as `GET /studio-product/v1/gearbox/corpus/info/refs`, \
             kept because a desktop clone fetches from the URL it was cloned from.",
        )
        .tag("StudioComponentsCatalog")
        .anonymous()
        .exposed()
        .handler(corpus_refs)
        .text_response(
            StatusCode::OK,
            "Ref advertisement",
            "application/x-git-upload-pack-advertisement",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    OperationBuilder::post("/studio-components-catalog/v1/gearbox/corpus/git-upload-pack")
        .operation_id("studio_components_catalog.pull_corpus_pack")
        .summary("Deprecated: Git upload-pack for the gear corpus, now under studio-product")
        .description(
            "The same relay as `POST /studio-product/v1/gearbox/corpus/git-upload-pack`, \
             kept because a desktop clone fetches from the URL it was cloned from.",
        )
        .tag("StudioComponentsCatalog")
        .anonymous()
        .exposed()
        .handler(corpus_pack)
        .text_response(
            StatusCode::OK,
            "Pack",
            "application/x-git-upload-pack-result",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi)
}

#[cfg(test)]
mod save_mode_tests {
    use super::save_mode;
    use studio_kit_ports::sources::ShareMode;

    #[test]
    fn the_repository_s_share_mode_decides_when_the_caller_does_not() {
        assert_eq!(
            save_mode(None, None, Some(ShareMode::Branch)),
            (false, true)
        );
        assert_eq!(
            save_mode(None, None, Some(ShareMode::PullRequest)),
            (true, false)
        );
        // A repository no source names: its own branch, as before.
        assert_eq!(save_mode(None, None, None), (false, false));
    }

    #[test]
    fn what_the_caller_asked_for_wins() {
        assert_eq!(
            save_mode(Some(true), None, Some(ShareMode::Branch)),
            (true, false)
        );
        assert_eq!(
            save_mode(None, Some(true), Some(ShareMode::PullRequest)),
            (false, true)
        );
        assert_eq!(save_mode(Some(true), Some(true), None), (true, false));
        assert_eq!(
            save_mode(Some(false), None, Some(ShareMode::Branch)),
            (false, false)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{file_in_scope, product_path_for, project_source_owners};
    use serde_json::json;

    #[test]
    fn a_project_root_is_owned_by_the_projects_whose_file_it_was_read_beside() {
        use super::super::gearbox::{CorpusSource, GearRoot, ProjectFile};
        let root = |id: &str, repo: &str| GearRoot {
            id: id.into(),
            source: CorpusSource {
                label: repo.into(),
                key: repo.into(),
                repo: repo.into(),
                url: format!("https://example.test/{repo}.git"),
                username: String::new(),
                token: String::new(),
                git_ref: "main".into(),
                local: None,
            },
            connection_id: None,
            organization: true,
            subdir: Some(id.into()),
        };
        let file = |repo: &str, branch: &str| ProjectFile {
            organization: uuid::Uuid::nil(),
            repo: repo.into(),
            branch: branch.into(),
            path: "product.gdl".into(),
            commit: None,
            gears: Vec::new(),
        };
        let (a, b, c) = (
            uuid::Uuid::from_u128(1),
            uuid::Uuid::from_u128(2),
            uuid::Uuid::from_u128(3),
        );
        let owners = project_source_owners(
            &[
                root("shop-backend", "acme/shop"),
                root("crm-backend", "acme/crm"),
            ],
            &[
                (a, file("acme/shop", "main")),
                (b, file("acme/crm", "main")),
                (c, file("acme/crm", "release")),
            ],
        );
        assert_eq!(owners["shop-backend"], vec![a.to_string()]);
        assert_eq!(
            owners["crm-backend"],
            vec![b.to_string()],
            "another branch of the same repository is another project's file"
        );
    }

    #[test]
    fn a_cached_product_file_reaches_only_its_own_organization() {
        let org = uuid::Uuid::new_v4();
        let file = super::super::gearbox::ProjectFile {
            organization: org,
            repo: "acme/shop".into(),
            branch: "main".into(),
            path: "product.gdl".into(),
            commit: None,
            gears: vec!["credstore".into()],
        };
        assert_eq!(
            file_in_scope(Some(file.clone()), Some(org)),
            Some(file.clone())
        );
        assert_eq!(
            file_in_scope(Some(file.clone()), None),
            None,
            "a caller who could not resolve the project's organization"
        );
        assert_eq!(
            file_in_scope(Some(file), Some(uuid::Uuid::new_v4())),
            None,
            "another organization"
        );
    }

    #[test]
    fn a_new_product_goes_under_products_and_a_written_one_stays_where_it_is() {
        assert_eq!(product_path_for(None, "shop"), "products/shop/product.gdl");
        let unwritten = json!({ "product_id": "shop" });
        assert_eq!(
            product_path_for(Some(&unwritten), "shop"),
            "products/shop/product.gdl"
        );
        // A project created before `products/<id>/` keeps its root file, and a
        // renamed product keeps the file it has.
        let at_root = json!({ "written": { "path": "product.gdl" } });
        assert_eq!(product_path_for(Some(&at_root), "shop"), "product.gdl");
        let renamed = json!({ "written": { "path": "products/old/product.gdl" } });
        assert_eq!(
            product_path_for(Some(&renamed), "new"),
            "products/old/product.gdl"
        );
        let outside = json!({ "written": { "path": "../product.gdl" } });
        assert_eq!(
            product_path_for(Some(&outside), "shop"),
            "products/shop/product.gdl"
        );
    }
}

#[cfg(test)]
mod product_file_tests {
    use super::super::gearbox::ProjectFile;
    use super::{EDITED_OVER, from_product_file};
    use serde_json::json;
    use studio_kit_ports::catalog_graph::gts::project_product_node;

    fn file(commit: &str) -> ProjectFile {
        ProjectFile {
            organization: uuid::Uuid::nil(),
            repo: "acme/web".into(),
            branch: "main".into(),
            path: "product.gdl".into(),
            commit: Some(commit.into()),
            gears: vec!["api-gateway".into(), "authn-resolver".into()],
        }
    }

    fn gears_of(record: serde_json::Value, commit: &str) -> serde_json::Value {
        let node = project_product_node("p1", record);
        from_product_file(Some(node), "p1", &file(commit)).value["gears"].clone()
    }

    #[test]
    fn gears_picked_here_win_until_the_file_moves_on() {
        // Cleared here over commit c1: the file has not moved, the record speaks.
        let cleared = json!({"gears": [], EDITED_OVER: "c1"});
        assert_eq!(gears_of(cleared.clone(), "c1"), json!([]));
        // The file moved on (an edit in the IDE): it is the newer word.
        assert_eq!(
            gears_of(cleared, "c2"),
            json!(["api-gateway", "authn-resolver"])
        );
    }

    #[test]
    fn a_record_never_edited_here_reads_the_file() {
        assert_eq!(
            gears_of(json!({"gears": ["old"]}), "c1"),
            json!(["api-gateway", "authn-resolver"])
        );
        assert_eq!(
            gears_of(json!({}), "c1"),
            json!(["api-gateway", "authn-resolver"])
        );
    }
}
