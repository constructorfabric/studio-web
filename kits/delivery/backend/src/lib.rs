//! studio-environments — where an organization's products run (ADR-0043).
//!
//! An organization lists its **environments**: a Kubernetes cluster reached
//! through a `kubernetes` connection it holds, an image registry, a namespace
//! pattern, whether a deploy needs approval, and which projects may deploy
//! there. A project binds each of them to the `kubernetes` profile of its
//! product it runs there, one profile to any number of them (ADR-0057). A
//! **deploy** is a request to this gear: the server installs the generated
//! chart as a background run (ADR-0038) with the environment's connection, so
//! a member's machine never holds a cluster credential (ADR-0027). Every deploy
//! is a record, and a release's rollout is read back from its cluster on
//! demand.
//!
//! ## Where things are kept
//!
//! Account-management metadata, one row each: the environments and the
//! deployment records on the organization, the bindings on the project. The
//! first two are written by this gear alone, as the service, after its own
//! administrator check; the PDP refuses a write of them by anybody else
//! (`studio_authz_plugin::GEAR_HELD_METADATA`). The records are bounded
//! (`model::HISTORY`) and read per organization.
//!
//! Its own tables (`records`, ADR-0062) keep what is not bounded and must
//! not be a member's to write: each project's immutable slug, the namespace
//! it was given in each environment, and its image and chart records. Without
//! a database the gear stands down to what it did before: namespaces from the
//! pattern, paths from the project's name, and the image routes answer 503.
//!
//! ## What it does not do yet
//!
//! Databases and required configuration from the environment (ADR-0043 phase
//! 4) wait for the engine's chart to ask for them (constructorfabric/gearbox#8,
//! #9): an environment records its database mode, nothing hands it on. Images
//! are built and pushed before a deploy, by CI or by the desktop.

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// Its gears' sections in the deployment profiles Studio ships, which name no
// kit (`kits/<slug>/config/<profile>.yaml`), laid under the profile when the
// backend loads it (`studio_kit_ports::composition::KitConfig`).
inventory::submit! {
    studio_kit_ports::composition::KitConfig {
        kit: "delivery",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
            ("stand-product", include_str!("../../config/stand-product.yaml")),
        ],
    }
}

// The ports this crate reads the core through, and the small helpers it keeps
// a copy of (a kit's crate names `studio-kit-ports` and external crates only,
// ADR-0079): see each module's head.
mod checkout; // a project source's checkout on this server, read with local git
mod ci;
mod connections; // the core's connection catalogue, through the ports
mod git; // local git: a build's working copy, a file at a ref, a checkout's branches
mod idempotency; // the `Idempotency-Key` header, as the routes document it
mod org_scope; // `?organization_id=`, resolved for the caller
mod plural; // "1 image", "2 images"
mod service_rules; // what a service's passport may declare (ADR-0064)
#[cfg(all(test, feature = "test-support"))]
mod test_pg; // a throwaway PostgreSQL for the records tests
mod ttl_cache; // a value kept a few seconds under a key

pub(crate) mod build; // a product built by Studio in the organization's cluster (ADR-0048 §9)
mod build_detect; // an own build proposed from the repository's Dockerfiles and chart
mod build_recipe; // a project's build derived from its repositories: parts, recipes, generated Dockerfiles (ADR-0089)
mod build_records; // a project's build records, kept in its organization's model

/// This test binary's voucher, for the core's proofs its fakes make: taken
/// once, here only (`studio_kit_ports::reach::Voucher`).
#[cfg(test)]
pub(crate) fn test_voucher() -> &'static studio_kit_ports::reach::Voucher {
    static V: std::sync::OnceLock<&'static studio_kit_ports::reach::Voucher> =
        std::sync::OnceLock::new();
    V.get_or_init(|| {
        studio_kit_ports::reach::Voucher::take().expect("nothing else in this binary takes it")
    })
}
mod build_refs; // the refs a project's build can take, read from its checkout
mod cli; // the build Job's steps on the command line (the command-line port, ADR-0079)
/// A cluster connection's driver, contributed through studio-connector's
/// connector-driver port (ADR-0079).
pub(crate) mod cluster_driver;
mod database;
mod default_chart; // the chart an own build without one of its own deploys with (ADR-0054 §7)
mod deploy;
mod failure; // why a build or a deploy failed, and the action that fixes it (#1054)
mod gear_overrides; // a configuration secret that sets a gear's field the description sets
mod image_tasks; // delete, copy (promote, import) and sweep of image records
pub(crate) mod images; // a project's images and charts as records (ADR-0062 §4)
pub(crate) mod images_sink; // a pipeline's published images, recorded (ADR-0062 §4)
mod inbox; // deploys awaiting approval in the Inbox tool (the Inbox port, ADR-0079)
pub(crate) mod infra; // a product's infra services, placed and installed with it (ADR-0064)
mod mcp;
mod mcp_ship;
pub(crate) mod registry_driver; // a container registry's driver (ADR-0048) // build, follow and deploy a branch from an agent (docs/mcp.md)
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-environments",
        order: 110,
        tools: mcp::tools,
    }
}

mod migrations;
mod model;
#[doc(hidden)]
pub mod path; // a project's path from its product to running (#1050); the core's path tests name it
mod placement; // a project's slug, namespaces and registry path (ADR-0062 §3, §7)
mod plan_needs; // what a build plan says a build makes and needs before it starts (#1052)
pub(crate) mod port; // what another gear asks of this one directly
mod preflight; // what a deploy checks before and while it installs
mod preview; // a build tried in a namespace of its own, removed when it expires (ADR-0055)
mod protection; // Glasshouse build protection: protected code and its masking (#1306)
mod protection_deploy; // what a protected deploy may not turn on (#1306)
mod protection_image; // the build Job's side of build protection (#1306)
mod protection_push; // a checked image pushed from its OCI layout (#1306)
mod readiness;
mod realm; // the Keycloak realm a product's own Keycloak imports // what a build or a deploy checks before it is queued
mod records; // the gear's own tables (ADR-0062)
mod research; // building and running on Constructor Research (ADR-0049 §3, §4)
mod research_app; // a rendered chart as a Constructor Research application (ADR-0049 §4)
mod research_envs; // one Research environment per Research project (#1053)
// The Research API client, and what Research says of each image of a build:
// the core's Research emulator test names both.
#[doc(hidden)]
pub mod research_api;
#[doc(hidden)]
pub mod research_images;
mod research_keys; // what a Research image is made of, so an unchanged one is reused
mod research_progress; // how far a Research build and deploy are, counted (#1053)
mod rest;
mod secret_needs; // the configuration secrets a product needs in an environment
mod secret_preflight; // a secret the description reads: made, or the deploy refused
mod service;
mod status_part; // its part of a project's status (ADR-0079)
mod store;
mod workflow; // the build workflow proposed to a product's repository (ADR-0048)

// One module per plugin gear: `#[toolkit::gear]` aliases its dependencies at
// module scope, so two gears in one module collide (see connectors/plugin.rs).
/// Kubernetes — the cluster an organization's environments deploy into.
#[path = "plugins/kubernetes/mod.rs"]
mod kubernetes_connector_plugin;
/// A container registry — where the organization's products are pushed and
/// its clusters pull from (ADR-0048).
#[path = "plugins/registry/mod.rs"]
mod registry_connector_plugin;

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::{DatabaseCapability, RestApiCapability};
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};

/// The organization's environments.
pub const ENVIRONMENTS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.environment.list.v1~";
/// A project's profile bindings.
pub const BINDINGS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.environment.bindings.v1~";
/// The organization's deployment records.
pub const DEPLOYMENTS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.environment.deployments.v1~";

// Only this gear writes the environments, the deployment records and a
// project's bindings: it checks who may, then writes as the service. The PDP
// refuses a caller's own write (ADR-0043; ADR-0079 §4 access rules). A
// project's bindings hold its own environments, whose connections a deploy
// reads as the service, so they are checked here as the organization's are,
// never written through the generic metadata route.
inventory::submit! {
    studio_kit_ports::access::GearHeldMetadata {
        gear: "studio-environments",
        type_ids: &[
            ENVIRONMENTS_METADATA_TYPE,
            DEPLOYMENTS_METADATA_TYPE,
            BINDINGS_METADATA_TYPE,
        ],
    }
}

/// The documents this gear keeps as domain objects, each record of their
/// lists an object (ADR-0066 §8a, `storage.metadata`).
pub(crate) static MODEL_KINDS: &[studio_kit_ports::records::MetadataKind] = {
    use studio_kit_ports::records::{MetadataKind as Kind, MetadataPart as Part};
    &[
        Kind {
            type_id: ENVIRONMENTS_METADATA_TYPE,
            gear: "studio-environments",
            parts: &[Part {
                field: "items",
                entity: "deployment-environment",
                name: "Deployment Environment",
                description: "A cluster namespace an organization deploys its products to.",
                key: &["id"],
            }],
        },
        Kind {
            type_id: BINDINGS_METADATA_TYPE,
            gear: "studio-environments",
            parts: &[
                Part {
                    field: "items",
                    entity: "environment-binding",
                    name: "Environment Binding",
                    description: "Which environment a project's deployment profile deploys to, with its values.",
                    key: &["profile", "environment_id"],
                },
                Part {
                    field: "secrets",
                    entity: "environment-config-secret",
                    name: "Environment Config Secret",
                    description: "A configuration secret a project sets for one environment; the value stays in credstore.",
                    key: &["environment_id", "key"],
                },
            ],
        },
        Kind {
            type_id: DEPLOYMENTS_METADATA_TYPE,
            gear: "studio-environments",
            parts: &[Part {
                field: "items",
                entity: "deployment",
                name: "Deployment",
                description: "One deploy of a project's build to an environment, and how it went.",
                key: &["id"],
            }],
        },
    ]
};

// The core's model declares their records' types (`deployment`, ...).
inventory::submit! {
    studio_kit_ports::records::ModelKinds {
        gear: "studio-environments",
        kinds: MODEL_KINDS,
    }
}

#[toolkit::gear(
    name = "studio-environments",
    deps = [account_management],
    capabilities = [db, rest]
)]
#[derive(Default)]
pub struct StudioEnvironmentsGear {
    /// The gear's own tables; `None` when no database is configured.
    records: OnceLock<Option<Arc<records::Records>>>,
}

impl DatabaseCapability for StudioEnvironmentsGear {
    fn migrations(&self) -> Vec<Box<dyn toolkit_db::sea_orm_migration::MigrationTrait>> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Vec::new();
        }
        use toolkit_db::sea_orm_migration::MigratorTrait;
        migrations::Migrator::migrations()
    }
}

#[async_trait]
impl Gear for StudioEnvironmentsGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let records = match ctx.db_required() {
            Ok(db) => Some(Arc::new(records::Records::new(db.db()))),
            Err(e) => {
                warn!(
                    "studio-environments: no database configured -- namespaces follow the \
                     pattern, image paths the project's name, and the image routes answer 503 \
                     until a `database:` section is added: {e}"
                );
                None
            }
        };
        // The runs find the tables where every gear finds its clients.
        if let Some(r) = &records {
            ctx.client_hub().register::<records::Records>(Arc::clone(r));
        }
        let _ = self.records.set(records);
        // Deleting and copying images, and the retention sweep (ADR-0062 §4).
        studio_kit_ports::tasks::register(Arc::new(image_tasks::ImageTask::new(ctx.client_hub())))?;
        studio_kit_ports::tasks::register(Arc::new(image_tasks::SweepTask::new(ctx.client_hub())))?;
        studio_kit_ports::tasks::register(Arc::new(deploy::DeployTask::new(ctx.client_hub())))?;
        // A build in the organization's cluster, and the watch that records it (ADR-0048 §9).
        studio_kit_ports::tasks::register(Arc::new(build::BuildTask::new(ctx.client_hub())))?;
        studio_kit_ports::tasks::register(Arc::new(build::WatchTask::new(ctx.client_hub())))?;
        studio_kit_ports::tasks::register(Arc::new(research::ResearchBuildTask::new(
            ctx.client_hub(),
        )))?;
        // Previews removed when they expire, or when somebody asks (ADR-0055).
        studio_kit_ports::tasks::register(Arc::new(preview::SweepTask::new(ctx.client_hub())))?;
        studio_kit_ports::tasks::register(Arc::new(service::review_preview::ReviewPreview))?;
        info!("studio-environments: deploy runs registered");
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for StudioEnvironmentsGear {
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        if !studio_kit_ports::composition::gear_on(Self::MODULE_NAME) {
            return Ok(studio_kit_ports::gate::gate_api(router));
        }
        let am = ctx
            .client_hub()
            .get::<dyn account_management_sdk::AccountManagementClient>()?;
        let access = crate::org_scope::OrgAccess(ctx.client_hub());
        let service = Arc::new(service::EnvironmentService::new(
            store::Store::new(
                studio_kit_ports::records::client_for(ctx, am, MODEL_KINDS),
                ctx.client_hub(),
            ),
            ctx.client_hub(),
        ));
        if let Some(records) = self.records.get().cloned().flatten() {
            service.set_records(records);
        }
        // A pipeline's manifest, read by studio-artifact-ingest, becomes image
        // records here too (ADR-0062 §4).
        images_sink::set(Arc::clone(&service));
        studio_kit_ports::builds::publish_images_to(Arc::new(images_sink::ImagesSink));
        // The Research environments the deploy dialog forked before #1053,
        // merged once at start, per project, where nothing ran in them.
        studio_kit_ports::records::register(Arc::new(service::ResearchMerges::new(Arc::clone(
            &service,
        ))));
        // A project's deployments, for its status (studio-organizations).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::path::ProjectDeployments>(Arc::new(
                port::DeploymentsPort(Arc::clone(&service)),
            ));
        // A project's stages from its product to running, for its status's
        // whole path (`project_path.rs`).
        ctx.client_hub()
            .register::<dyn studio_kit_ports::path::ProjectDeliveryStages>(Arc::new(
                port::DeliveryStagesPort(Arc::clone(&service)),
            ));
        // A project's protected code, for the Studio MCP's safe answers:
        // build protection's index, so an answer is held to the lines a
        // build's log is.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::session::ProjectVendorLines>(Arc::new(
                port::VendorLinesPort(Arc::clone(&service)),
            ));
        let router = rest::register_routes(router, openapi, service);
        // The write routes a kit claims answer KIT_NOT_INSTALLED without it
        // (ADR-0071 §4): studio-kits' one shared check.
        let claims = ctx
            .client_hub()
            .get::<dyn studio_kit_ports::claims::RouteClaims>()?;
        let router = claims.with_claimed_routes(router, "studio-environments");
        // `?organization_id=` resolves through it; without it a request that
        // names an organization is refused rather than served from the
        // caller's home tenant. The installation's trusted-device check, as
        // on every gear's API (`studio_kit_ports::gate`).
        Ok(studio_kit_ports::gate::gate_api(
            router.layer(axum::Extension(access)),
        ))
    }
}

/// The code of the cause a Research build's failure `text` in `step` reads
/// as: for a test elsewhere that makes a failure for real (the core's
/// Research emulator test names it).
#[doc(hidden)]
pub fn failure_code_for_tests(text: &str, step: &str) -> &'static str {
    failure::explain(failure::Of::Build, text, Some(step), true).code
}

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (the core's composition, ADR-0079 §5), and
// the core lists no kit's domain (its API contract).
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-environments",
        kit: "delivery",
    }
}
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "kubernetes-connector-plugin",
        kit: "delivery",
    }
}
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "registry-connector-plugin",
        kit: "delivery",
    }
}
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-environments") }

#[cfg(test)]
mod held_tests {
    /// A project's bindings are written by this gear alone, as its
    /// environments and deployment records are: the PDP refuses a member's
    /// own write of each through the generic metadata route
    /// (`PUT /account-management/v1/tenants/{id}/metadata/{type}`).
    #[test]
    fn bindings_are_written_by_this_gear_alone() {
        let held: Vec<&str> = inventory::iter::<studio_kit_ports::access::GearHeldMetadata>
            .into_iter()
            .filter(|h| h.gear == "studio-environments")
            .flat_map(|h| h.type_ids.iter().copied())
            .collect();
        for type_id in [
            super::ENVIRONMENTS_METADATA_TYPE,
            super::DEPLOYMENTS_METADATA_TYPE,
            super::BINDINGS_METADATA_TYPE,
        ] {
            assert!(held.contains(&type_id), "{type_id} is not gear-held");
        }
    }
}

/// The kit gears this crate registers (ADR-0079 §7): the gears the core's
/// composition switch starts and stops with the kit, held here, beside their
/// registrations, rather than in a list of every kit's in the core.
#[cfg(test)]
mod kit_gears_tests {
    #[test]
    fn the_crate_registers_its_kit_gears() {
        let mut registered: Vec<(&str, &str)> =
            inventory::iter::<studio_kit_ports::composition::KitGear>
                .into_iter()
                .map(|g| (g.gear, g.kit))
                .collect();
        registered.sort_unstable();
        assert_eq!(
            registered,
            [
                ("kubernetes-connector-plugin", "delivery"),
                ("registry-connector-plugin", "delivery"),
                ("studio-environments", "delivery")
            ]
        );
    }
}

/// What ADR-0071 §6 gives this kit, held to its own `kit.json`: the types
/// and tools its gears' claims name (the deploys are the delivery kit's).
#[cfg(test)]
mod adr_claims_tests {
    #[test]
    fn the_kit_json_claims_what_the_adr_gives_the_kit() {
        let kit: serde_json::Value =
            serde_json::from_str(include_str!("../../kit.json")).expect("the kit.json reads");
        let claimed = |key: &str| -> Vec<String> {
            kit["gears"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g[key].as_array().into_iter().flatten())
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let types = claimed("types");
        for t in ["deployment-environment", "deployment", "product-build"] {
            assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
        }
        let mcp_tools = claimed("mcp_tools");
        let t = "deploy_request";
        assert!(
            mcp_tools.iter().any(|x| x == t),
            "the tool `{t}`: {mcp_tools:?}"
        );
    }
}
