//! `kit-project-lifecycle-phase`: the Project lifecycle kit's function as a
//! gear beside Studio (ADR-0077 phase 1, the pilot; Amendment 6).
//!
//! The kit `project-lifecycle`'s gear `phase` (the id rule of Amendment 2,
//! decision 1: `kit-<slug>-<name>`). It serves the routes the built-in kit
//! serves on studio-kits, under its own name:
//!
//! | Studio, in process                 | this gear, through Studio's gateway                  |
//! |------------------------------------|------------------------------------------------------|
//! | `GET /studio-kits/v1/project-phase`  | `GET /kit-project-lifecycle-phase/v1/project-phase`  |
//! | `PUT /studio-kits/v1/project-phase`  | `PUT /kit-project-lifecycle-phase/v1/project-phase`  |
//! | `GET /studio-kits/v1/project-phases` | `GET /kit-project-lifecycle-phase/v1/project-phases` |
//!
//! with the same handlers (`project_lifecycle_kit::rest`), so they answer
//! alike: `NO_SUCH_TRANSITION`, the PDP's `DOMAIN_EDIT_REQUIRED`,
//! `KIT_NOT_INSTALLED`.
//!
//! **How it starts.** [`studio_kit_ports::oop::run`] takes the process's proof
//! voucher before any of the kit's code runs, registers the gear in Studio's
//! directory under its name, serves its routes with the person's token
//! re-validated by authn-resolver, and puts the remote kit-runtime ports on
//! the ClientHub. The gear's `init` takes them (`studio_kit_ports::remote::host`)
//! and builds the same function studio-kits builds inside Studio. Every read
//! and write of the kit's state is a call to Studio's kit-runtime routes as
//! the caller, with the gear's platform-plane token beside the caller's: Studio
//! stays the authority (Amendment 4).
//!
//! **What is not here.** The rollups' `ProjectPhases` port is a ClientHub
//! port, which a process of its own cannot fill: Studio keeps answering it in
//! process (Amendment 2, decision 11). The MCP tools stay Studio's: a
//! deployment that routes the kit here forwards the kit's Studio routes, which
//! the tools call (Amendment 6).
//!
//! The environment it reads: the toolkit's (`TOOLKIT_CONFIG_PATH`,
//! `TOOLKIT_DIRECTORY_ENDPOINT`) and the ports' (`STUDIO_API_URL`, the gear's
//! platform-plane token file). `config/kit-project-lifecycle-phase.yaml` is
//! an example of the configuration file.

use std::sync::OnceLock;

use async_trait::async_trait;
use axum::Router;
use project_lifecycle_kit::rest::{self, License};
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};

/// The gear's name: its directory registration, its configuration section,
/// its service account and its routes' first segment.
const GEAR: &str = "kit-project-lifecycle-phase";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    studio_kit_ports::oop::run(studio_kit_ports::oop::Options::from_env(GEAR)?).await
}

#[toolkit::gear(name = "kit-project-lifecycle-phase", capabilities = [rest])]
#[derive(Default)]
pub struct PhaseGear {
    state: OnceLock<rest::State>,
}

#[async_trait]
impl Gear for PhaseGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        let host = studio_kit_ports::remote::host(&ctx.client_hub())?;
        self.state
            .set(project_lifecycle_kit::state(&host))
            .map_err(|_| anyhow::anyhow!("{GEAR} already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for PhaseGear {
    fn register_rest(
        &self,
        _ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        let state = self
            .state
            .get()
            .ok_or_else(|| anyhow::anyhow!("{GEAR} not initialized"))?
            .clone();
        Ok(register_routes(router, openapi, state))
    }
}

/// The kit's routes under the gear's own name. The same operations as
/// `project_lifecycle_kit::rest::register_routes`, which declares them for
/// studio-kits; a path stays a literal in each chain.
fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    state: rest::State,
) -> Router {
    router = OperationBuilder::get("/kit-project-lifecycle-phase/v1/project-phase")
        .operation_id("kit_project_lifecycle_phase.get_project_phase")
        .summary("A project's phase (Project lifecycle's gear)")
        .description(
            "As `GET /studio-kits/v1/project-phase`, served by the kit's gear beside Studio. Any \
             member who reaches the project; `installed` is false, and the rest empty, where \
             Project lifecycle does not apply to the project.",
        )
        .tag("ProjectLifecycle")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .handler(rest::get_project_phase)
        .json_response_with_schema::<rest::ProjectPhaseDto>(openapi, StatusCode::OK, "The phase")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/kit-project-lifecycle-phase/v1/project-phase")
        .operation_id("kit_project_lifecycle_phase.update_project_phase")
        .summary("Move a project to a phase (Project lifecycle's gear)")
        .description(
            "As `PUT /studio-kits/v1/project-phase`, served by the kit's gear beside Studio. Only \
             along a transition the lifecycle declares (400 `NO_SUCH_TRANSITION`), written as the \
             caller through Studio, where the PDP decides (403 `DOMAIN_EDIT_REQUIRED`); 400 \
             `KIT_NOT_INSTALLED` where the kit does not apply.",
        )
        .tag("ProjectLifecycle")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<rest::SetProjectPhaseDto>(openapi, "The phase, and optionally its owner")
        .handler(rest::put_project_phase)
        .json_response_with_schema::<rest::ProjectPhaseDto>(openapi, StatusCode::OK, "The phase")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/kit-project-lifecycle-phase/v1/project-phases")
        .operation_id("kit_project_lifecycle_phase.list_project_phases")
        .summary("Every project of an organization with its phase (Project lifecycle's gear)")
        .description(
            "As `GET /studio-kits/v1/project-phases`, served by the kit's gear beside Studio. Any \
             member; `installed` is false, and the list empty, where Project lifecycle does not \
             apply to the organization.",
        )
        .tag("ProjectLifecycle")
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, rest::ORG_PARAM_DOC, "string")
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first item",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(rest::list_project_phases)
        .json_response_with_schema::<rest::ProjectPhaseListDto>(
            openapi,
            StatusCode::OK,
            "The phases",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(axum::Extension(state))
}
