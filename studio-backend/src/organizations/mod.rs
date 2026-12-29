//! studio-organizations — a person creates an organization and owns it.
//!
//! The first of ADR-0018's follow-ups. Before it, organizations were created by
//! the browser calling account-management's `createTenant` directly, which
//! cannot do this job: an organization needs a tenant *and* an owner, and a
//! client that writes only the first produces one nobody owns and nobody sees.
//!
//! The gear owns no storage. It composes: account-management holds the tenant,
//! `studio-user` holds the membership that makes somebody its owner, and the
//! tenant's access config holds the grant the Studio PDP reads. What it adds is
//! that those three are written by one operation, in an order that can be
//! resumed (see `service`).

mod access_audit; // #1311: the audit of who reaches what, and the sessions a revoke ends
mod access_grants;
/// An archived project: read only, restorable, refused writes.
pub mod archive;
/// The core's Overview port: kits' blocks on an organization's Overview (ADR-0079).
pub(crate) mod blocks;
#[cfg(test)]
pub(crate) use access_grants::{
    ChangeError as AccessChangeError, save_document as save_access_document,
};
/// The organization's CI: Studio's own or Gitea Actions (ADR-0090).
pub mod ci;
mod creation;
/// The project creation port: kits' steps and fields of a new project (ADR-0079).
pub(crate) mod creation_port;
/// The delivery path through the ports: the core's stages 5-9, and the
/// delivering kit's part of a project's status (ADR-0079).
mod delivery_path; // stages 5-9 laid over a delivering kit's steps (studio_kit_ports::path)
mod delivery_port;
mod events;
mod git_status; // the synced repositories' part of a project's status (studio_kit_ports::artifacts)
/// Which kit owns which part of a project's status and path (ADR-0079).
pub(crate) mod kit_parts;
/// A project a kit creates as Studio (ADR-0086 Amendment 1).
mod kit_project_create;
pub(crate) mod kit_records; // the kits' records and organization directory (studio_kit_ports)
/// Whether a context is a kit gear's reader of the platform's root, which
/// the core's stores refuse any write (ADR-0079 Amendment 3): what the domain
/// model's policy and its objects port ask.
pub(crate) use kit_records::reads_root_only;
pub mod logo;
mod mcp;
/// The cost metering port: what kits meter of an organization's spend (ADR-0079).
pub(crate) mod metering_port;
mod metrics;
mod overview;
pub mod platform_contributors; // who contributes to the platform's gear repositories
pub(crate) mod project_create;
mod project_create_rest;
/// A project's own settings: name, description, icon.
pub mod project_settings;
mod project_settings_rest;
pub mod project_types;
/// Whether an organization is a vendor (ADR-0073 Amendment 4).
pub mod vendor;
/// The archive row only this gear writes, for the PDP's gear-held list.
pub use archive::ARCHIVE_METADATA_TYPE;
/// The organization's CI choice only this gear writes, for the PDP's
/// gear-held list.
pub use ci::CI_METADATA_TYPE;
/// The logo document only this gear writes, for the PDP's gear-held list.
pub use logo::LOGO_METADATA_TYPE;
/// The subject the organization gear acts as (its project creation run, the logo).
pub use logo::SERVICE_SUBJECT_ID;
/// The platform contributors list only this gear writes, for the PDP's
/// gear-held list.
pub use platform_contributors::PLATFORM_CONTRIBUTORS_METADATA_TYPE;
/// A project's configuration and its version as the caller reads it; `None`
/// when it was never written.
pub(crate) use project_settings::config as project_config;
/// A project's settings as the caller reads them: refused when the caller
/// reaches no project of that id.
pub use project_settings::read as project_settings_as;
/// The vendor flag only this gear writes, for the PDP's gear-held list.
pub use vendor::VENDOR_METADATA_TYPE;
/// Whether a proof admits an organization's space: its subject reaches it,
/// or the proof is of a vendor organization (ADR-0079 Amendment 3).
pub use vendor::admits as vendor_admits;
/// Whether an organization is flagged a vendor, for the gears that act on
/// a vendor's behalf (onboarding's first-owner invitation).
pub use vendor::read as is_vendor;
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
// Where a project stands.
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-organizations",
        order: 50,
        tools: mcp::tools,
    }
}
pub mod port;
/// The repository metrics port: the metrics board's repository half (ADR-0079).
pub(crate) mod repository_metrics_port;
mod rest;
/// The rollup counts port: what kits count per project for its row (ADR-0079).
pub mod rollups;
pub mod sandbox;
pub mod sdk;
mod service;
pub(crate) mod status;
/// The project status port: kits' facts about a project (ADR-0079).
pub(crate) mod status_port;
pub(crate) mod status_read;
pub use sandbox::{DEFAULT_SANDBOX_TENANT_ID, configured as configured_sandbox_tenant};
/// What the project path (`crate::project_path`) reads of a product record, the
/// same way the project status does.
pub use status_read::product_record_facts;
mod status_view; // a project's status kept, computed again in the background
/// Deleting a project, a workspace, and what an organization holds.
mod tenant_delete;
/// A deleted project's graph, offboarded through graph-storage.
#[cfg(feature = "graph")]
mod tenant_graph;

/// The types the kept project status needs in the model, for the kits' claims
/// test (`domain_model::gear_declared_types`).
#[cfg(feature = "assembly-tests")]
pub(crate) fn declared_view_types() -> Vec<crate::domain_model::port::TypeNeed> {
    status_view::VIEW.needs()
}

use std::sync::{Arc, OnceLock};

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientScope;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};
use uuid::Uuid;

use serde::Deserialize;

pub use creation::Creation;
use service::OrganizationService;

/// What this installation lets people do with organizations.
#[derive(Debug, Clone, Deserialize)]
pub struct StudioOrganizationsConfig {
    /// May a person create one, ask for one, or neither?
    ///
    /// `open` (or `true`): somebody arrives with no organization and makes
    /// their own. `request`: they ask, and a platform administrator approves
    /// the organization (ADR-0051). `off` (or `false`): an installation inside
    /// one company, where the organization already exists and people are
    /// joined to it on first sight (`studio-user.config.on_first_login`).
    ///
    /// These two settings are the whole difference between the two ways Studio
    /// ships (ADR-0018 §4). The domain model does not change, and neither does
    /// any authorization path — only how a person comes by their first
    /// organization.
    #[serde(default)]
    pub self_service: Creation,

    /// How many organizations one person may own by creating them or by an
    /// approved request. Unset is no limit; a platform administrator's
    /// appointment never counts against it (ADR-0051 §2).
    #[serde(default)]
    pub max_owned: Option<usize>,

    /// The sandbox tenant (`sandbox.rs`): the home the realm's brokers give a
    /// person they admit, seeded at start. The same id as the brokers'
    /// `tenantId` (chart value `sandboxTenantId`). Blank: none is seeded. A
    /// value that does not parse seeds none and leaves the rest of this
    /// configuration as it is.
    #[serde(default = "default_sandbox_tenant_id")]
    pub sandbox_tenant_id: String,
}

fn default_sandbox_tenant_id() -> String {
    sandbox::DEFAULT_SANDBOX_TENANT_ID.to_string()
}

impl Default for StudioOrganizationsConfig {
    fn default() -> Self {
        Self {
            self_service: Creation::Open,
            max_owned: None,
            sandbox_tenant_id: default_sandbox_tenant_id(),
        }
    }
}

/// The tenant new organizations are created under.
///
/// The platform root, the same constant the rest of the assembly uses for it.
const PLATFORM_ROOT_TENANT_ID: Uuid = Uuid::from_u128(1);

#[toolkit::gear(
    name = "studio-organizations",
    deps = [account_management],
    capabilities = [rest]
)]
#[derive(Default)]
pub struct StudioOrganizationsGear {
    service: OnceLock<Option<Arc<OrganizationService>>>,
    creation: OnceLock<rest::CreationPolicy>,
    /// The sandbox tenant to seed, and the client it is seeded through: set
    /// at `init`, seeded from `post_init` (see there).
    sandbox_seed: OnceLock<(Arc<dyn AccountManagementClient>, Uuid)>,
}

#[async_trait]
impl Gear for StudioOrganizationsGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // A configuration that does not parse closes creation rather than
        // falling back to the default: a mistyped `request` must not open it.
        let cfg = match ctx.config_or_default::<StudioOrganizationsConfig>() {
            Ok(cfg) => cfg,
            Err(error) => {
                warn!(
                    "studio-organizations: cannot read the configuration, so organization \
                     creation is off: {error:#}"
                );
                StudioOrganizationsConfig {
                    self_service: Creation::Off,
                    max_owned: None,
                    sandbox_tenant_id: default_sandbox_tenant_id(),
                }
            }
        };
        match cfg.self_service {
            Creation::Off => info!(
                "studio-organizations: self-service creation is off — this installation's people \
                 are joined to an organization that already exists"
            ),
            Creation::Request => info!(
                "studio-organizations: a person asks for an organization and a platform \
                 administrator approves it (ADR-0051)"
            ),
            Creation::Open => {}
        }
        let _ = self.creation.set(rest::CreationPolicy {
            mode: cfg.self_service,
            max_owned: cfg.max_owned,
        });
        // A project's sources and their synced files, for a kit whose backend
        // is a crate of its own (studio_kit_ports::project): published at
        // init, read per call.
        let sources = Arc::new(crate::project_sources::HubProjectSources(ctx.client_hub()));
        ctx.client_hub()
            .register::<dyn studio_kit_ports::project::ProjectSources>(
                Arc::clone(&sources) as Arc<dyn studio_kit_ports::project::ProjectSources>
            );
        // Its configuration (owner, sources and branches) and its sources'
        // history, for the same (#1201: M&A due diligence's evidence).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::project::ProjectConfigs>(
                Arc::clone(&sources) as Arc<dyn studio_kit_ports::project::ProjectConfigs>
            );
        ctx.client_hub()
            .register::<dyn studio_kit_ports::project::SourceHistory>(
                Arc::clone(&sources) as Arc<dyn studio_kit_ports::project::SourceHistory>
            );
        // Its sources with their connections, for the sync in the Project Git
        // kit's crate (#1201).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::sources::SourceConnections>(
                Arc::clone(&sources) as Arc<dyn studio_kit_ports::sources::SourceConnections>
            );
        // Stages 5-9 of a project's path from a delivering kit's steps, the
        // build stage falling back to the synced CI runs (#1201).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::path::DeliveryPath>(Arc::new(
                delivery_path::HubDeliveryPath(ctx.client_hub()),
            ));
        // Its Git sources as Studio's Git remote serves them, for the Project
        // Git kit's crate (#1201).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::git::ProjectRemotes>(sources);
        // A project's home repository and its files, for a gear that builds
        // or reads the project's code (the delivery kit's own build): the
        // core's, so no kit's gear has to run for it (#1199).
        ctx.client_hub()
            .register::<dyn crate::project_sources::ProjectRepository>(Arc::new(
                crate::project_sources::HubProjectRepository(ctx.client_hub()),
            ));
        // The same project's sources with their connections, and this
        // server's checkout of each, for the delivery kit's crate (#1201).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::project::SourceCheckouts>(Arc::new(
                crate::project_sources::HubSourceCheckouts(ctx.client_hub()),
            ));
        // An organization's projects, for a gear that needs every one of them
        // (the components registry): published at init so it is there for
        // every gear's REST phase, whatever the order.
        let sandbox = sandbox::configured(&cfg.sandbox_tenant_id, PLATFORM_ROOT_TENANT_ID)
            .unwrap_or_else(|error| {
                warn!("studio-organizations: no sandbox tenant is seeded: {error:#}");
                None
            });
        match ctx.client_hub().get::<dyn AccountManagementClient>() {
            Ok(am) => {
                // The home a broker's sign-in carries, made to exist: from
                // `post_init`, once every gear's `init` has run.
                if let Some(id) = sandbox {
                    let _ = self.sandbox_seed.set((Arc::clone(&am), id));
                }
                // A project's creation, as one background run (studio-tasks'
                // registry is process-global, so the order of init does not
                // matter).
                crate::tasks::sdk::register(Arc::new(project_create::ProjectCreateHandler::new(
                    Arc::new(project_create::InProcess::new(
                        Arc::clone(&am),
                        ctx.client_hub(),
                    )),
                )))?;
                // Whether an organization is a vendor, for a kit's gear
                // (ADR-0073 Amendment 4).
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::org::OrganizationVendors>(Arc::new(
                        vendor::Vendors(Arc::clone(&am)),
                    ));
                // The build place an organization's CI starts a project's
                // build configuration from, for the delivery kit (ADR-0090 §4).
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::org::OrganizationCi>(Arc::new(
                        ci::CiReader {
                            am: Arc::clone(&am),
                            hub: ctx.client_hub(),
                        },
                    ));
                // Whether a project is archived, for every gear's router and
                // studio-mcp to refuse a write to it.
                ctx.client_hub()
                    .register::<dyn archive::ProjectArchive>(Arc::new(
                        archive::ArchiveReader::new(Arc::clone(&am)),
                    ));
                // The core's check a kit's proof comes from, that its caller
                // reaches a tenant (ADR-0079 Amendment 3); the voucher is
                // taken here at the latest, before a kit's gear can start.
                let _ = crate::org_scope::voucher();
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::reach::TenantReach>(Arc::new(
                        crate::org_scope::CoreReach::new(Arc::clone(&am))
                            .with_platform(ctx.client_hub()),
                    ));
                // What a kit's own crate keeps on an organization, and what it
                // may know of one (ADR-0086's project shares).
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::records::KitRecords>(Arc::new(
                        kit_records::AmKitRecords(Arc::clone(&am)),
                    ));
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::org::OrganizationDirectory>(Arc::new(
                        kit_records::Directory {
                            am: Arc::clone(&am),
                            hub: ctx.client_hub(),
                        },
                    ));
                // A project a kit's gear creates as Studio: the Vendor code
                // kit's company project of a share (ADR-0086 Amendment 1).
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::project::ProjectCreation>(Arc::new(
                        kit_project_create::KitProjectCreation {
                            am: Arc::clone(&am),
                            hub: ctx.client_hub(),
                        },
                    ));
                // The organization a tenant belongs to, read as Studio: what
                // the audit files an event under (ADR-0092 D3).
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::org::OrganizationOf>(Arc::new(
                        kit_records::OrganizationOf {
                            am: Arc::clone(&am),
                            root: PLATFORM_ROOT_TENANT_ID,
                        },
                    ));
                ctx.client_hub()
                    .register::<dyn port::ProjectsOf>(Arc::new(port::TenantTreeProjects::new(am)));
            }
            Err(_) => warn!(
                "studio-organizations: account-management is not available — no gear can list an \
                 organization's projects"
            ),
        }
        Ok(())
    }

    /// Seeding the sandbox asks account-management, which asks the Studio
    /// AuthZ plugin, and that plugin binds in its own `init`. The order of
    /// the inits is not fixed (gears of one crate declare no dependency on
    /// each other), so a seeder started at `init` could ask before the plugin
    /// was there: an error in the log and a retry ten seconds later. After
    /// every `init` the plugin is there. The seeder runs in the background, so
    /// nothing here waits on it.
    async fn post_init(&self, _ctx: &GearCtx) -> anyhow::Result<()> {
        if let Some((am, id)) = self.sandbox_seed.get() {
            sandbox::spawn(Arc::clone(am), PLATFORM_ROOT_TENANT_ID, *id);
        }
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioOrganizationsGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        let service = build_service(ctx);
        let _ = self.service.set(service.clone());
        let creation = self.creation.get().copied().unwrap_or_default();
        // The rollup's sources: the tree and the roster are resolved here,
        // in the REST phase; the kits' columns are read by their row
        // contributors from what their gears publish on the ClientHub, when
        // asked. Each is optional on purpose: a deployment without the
        // documents database or without a connector driver still renders a
        // portfolio, with the columns those gears would have filled reported
        // as unknown rather than as zero.
        let sources = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
            .ok()
            .map(|am| {
                Arc::new(rollups::Sources {
                    am,
                    hub: ctx.client_hub(),
                    roster: ctx
                        .client_hub()
                        .get_scoped::<dyn crate::user_profile::OrganizationRoster>(
                            &ClientScope::gts_id(crate::user_profile::IDENTITY_INSTANCE_ID),
                        )
                        .ok(),
                    kept: crate::flight_cache::FlightCache::new(rollups::ROLLUPS_KEPT_FOR),
                })
            });
        if sources.is_none() {
            warn!(
                "studio-organizations: account-management is not available — the portfolio's \
                 counts answer 503 rather than reporting every column as unknown"
            );
        }
        // The organization's overview reads its other gears per request:
        // several publish in their own REST phase, after this one.
        let overview = sources.as_ref().map(|sources| {
            Arc::new(overview::Overview {
                sources: Arc::clone(sources),
                hub: ctx.client_hub(),
                answers: overview::Answers::default(),
                project_lines: overview::Answers::default(),
            })
        });
        // A project's status, computed as this gear and kept
        // (`status_view.rs`): a run per project, queued by a read of a stale
        // one and after every sync of one of its repositories.
        if let (Some(sources), Some(overview)) = (&sources, &overview) {
            crate::tasks::sdk::register(Arc::new(crate::derived_view::DeriveTask::new(
                Arc::new(status_view::StatusDerive {
                    sources: Arc::clone(sources),
                    overview: Arc::clone(overview),
                }),
                ctx.client_hub(),
            )))?;
            crate::derived_view::RecomputeOnSync::register(ctx.client_hub(), &status_view::VIEW);
        }
        // The metrics board reads through the overview's sources, and admits
        // a caller the same way.
        let metrics = overview
            .as_ref()
            .map(|overview| Arc::new(metrics::Metrics::new(Arc::clone(overview))));
        // `?organization_id=` resolves through it.
        let access = sources
            .as_ref()
            .map(|sources| crate::org_scope::OrgAccess::membership(Arc::clone(&sources.am)));
        // A tenant's project types, kept as domain objects (ADR-0066 §8a).
        let project_types = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()
            .ok()
            .map(|am| {
                project_types::ProjectTypes(crate::model_metadata::client_for(
                    ctx,
                    am,
                    project_types::MODEL_KINDS,
                ))
            });
        let router = project_types::register(router, openapi, project_types);
        // A project's creation as one run: asked for as the caller here.
        let creations = ctx
            .client_hub()
            .get::<dyn AccountManagementClient>()
            .ok()
            .map(|am| project_create_rest::Creations {
                am,
                hub: ctx.client_hub(),
            });
        let router = project_create_rest::register(router, openapi, creations);
        let settings = ctx
            .client_hub()
            .get::<dyn AccountManagementClient>()
            .ok()
            .map(|am| project_settings_rest::SettingsApi {
                am,
                archive: ctx.client_hub().get::<dyn archive::ProjectArchive>().ok(),
                service: service.clone(),
            });
        let router = project_settings_rest::register(router, openapi, settings);
        let router = rest::register_routes(
            router, openapi, service, creation, sources, overview, metrics, access,
        );
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): Project lifecycle's project types.
        Ok(studio_kit_ports::gate::gate_api(
            crate::kit_registry::port::with_claimed_routes(
                router,
                ctx.client_hub(),
                "studio-organizations",
            ),
        ))
    }
}

/// Both halves, or nothing.
///
/// Without `studio-user` there is nowhere to record who owns the new
/// organization, and creating a tenant anyway would produce exactly the
/// ownerless organization this gear exists to prevent — so the route answers
/// 503 instead.
fn build_service(ctx: &GearCtx) -> Option<Arc<OrganizationService>> {
    let am = ctx
        .client_hub()
        .get::<dyn AccountManagementClient>()
        .inspect_err(|_| warn!("studio-organizations: account-management is not available"))
        .ok()?;
    let memberships = ctx
        .client_hub()
        .get_scoped::<dyn crate::user_profile::AssignmentRecorder>(&ClientScope::gts_id(
            crate::user_profile::IDENTITY_INSTANCE_ID,
        ))
        .inspect_err(|_| {
            warn!(
                "studio-organizations: studio-user is not available — organization creation \
                 answers 503 rather than creating one nobody owns"
            );
        })
        .ok()?;
    let evictions = ctx
        .client_hub()
        .get_scoped::<dyn crate::user_profile::MembershipEvictor>(&ClientScope::gts_id(
            crate::user_profile::IDENTITY_INSTANCE_ID,
        ))
        .inspect_err(|_| {
            warn!(
                "studio-organizations: studio-user is not available — organization deletion \
                 answers 503 rather than leaving memberships behind a deleted tenant"
            );
        })
        .ok()?;
    let authority = ctx
        .client_hub()
        .get_scoped::<dyn crate::user_profile::OrgAuthority>(&ClientScope::gts_id(
            crate::user_profile::IDENTITY_INSTANCE_ID,
        ))
        .ok()?;
    // Optional: without them the request routes answer 503, and an
    // installation that does not take requests loses nothing.
    let requests = ctx
        .client_hub()
        .get_scoped::<dyn crate::user_profile::OrganizationRequests>(&ClientScope::gts_id(
            crate::user_profile::IDENTITY_INSTANCE_ID,
        ))
        .ok();
    let reader = ctx
        .client_hub()
        .get_scoped::<dyn crate::user_profile::OrganizationReader>(&ClientScope::gts_id(
            crate::user_profile::IDENTITY_INSTANCE_ID,
        ))
        .ok();
    Some(Arc::new(
        OrganizationService::new(
            am,
            memberships,
            evictions,
            authority,
            requests,
            reader,
            PLATFORM_ROOT_TENANT_ID,
        )
        .with_hub(ctx.client_hub()),
    ))
}

#[cfg(test)]
#[path = "ports_tests.rs"]
mod ports_tests;
