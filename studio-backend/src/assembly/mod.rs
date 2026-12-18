//! studio-assembly — what this backend is made of, said by the backend itself.
//!
//! A diagram of the architecture drawn by hand is out of date the week after
//! it is drawn. This gear answers the same question from the running process:
//! the gears the toolkit registry linked and the order it initialises them in,
//! what each depends on, which are plugins and of what, the commit the binary
//! was built from and the IDE image it launches. The portal's
//! `/architecture/` page draws it.
//!
//! What it reads, and why none of it can drift:
//!
//! * **the gears** — `GearRegistry::discover_and_build()`, the same inventory
//!   walk and topological sort the runtime ran at start. It is run once more
//!   at `init`, which also logs "Gear dependency order resolved (topo)" a
//!   second time; every gear's constructor runs again and the instances are
//!   dropped. The runtime's own registry is not reachable from a gear.
//! * **a Studio gear's purpose** — the first paragraph of section 1.1 of
//!   `docs/design/<gear>.md`, compiled in by `build.rs`;
//! * **the build** — `STUDIO_BUILD_COMMIT`, `STUDIO_BUILD_REF` and
//!   `STUDIO_BUILD_TIME`, compiled in by `build.rs` (CI sets them), the
//!   cargo features and the platform release (`platform-release.toml`);
//! * **the session image** — `studio-session`'s own config section, parsed
//!   with that gear's config type.
//!
//! A second read, `GET /studio-assembly/v1/versions`, answers what is
//! deployed: the build of every component this backend can name, for a bug
//! report (`versions.rs`). The portal's About this Studio and the MCP tool
//! `studio_versions` show it.
//!
//! Nothing secret is in the answer: no config value but image references
//! without their registry, no tenant data. It still needs a signed-in caller,
//! like every other read.

mod manifest;
mod mcp;
mod rest;
mod versions;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use axum::Router;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx, GearRegistry};

use crate::studio_session::sdk::StudioSessionConfig;

use manifest::Described;

/// Everything the endpoints answer, fixed at start, and where the chart's
/// facts are read.
#[derive(Debug)]
pub struct Snapshot {
    pub commit: Option<String>,
    /// The branch or tag CI built from; when it built.
    pub source_ref: Option<String>,
    pub built_at: Option<String>,
    pub features: Vec<String>,
    pub sessions_enabled: bool,
    pub session_image: Option<String>,
    pub gears: Vec<Described>,
    /// The edition this deployment runs, and its kits that run.
    pub edition: String,
    pub kits: Vec<versions::Kit>,
    /// The image a session starts from, for its IDE runtime.
    pub session: Option<versions::Deployed>,
    /// The chart's facts, read per request (`versions::DEPLOYED_FILE_ENV`).
    pub deployed_file: Option<PathBuf>,
}

// This gear's MCP tool, collected by studio-mcp (ADR-0079): what is deployed.
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-assembly",
        order: 160,
        tools: mcp::tools,
    }
}

/// The gears this binary links, described, in start order: the registry the
/// runtime builds, walked again. Needs no config, so it also answers offline.
fn linked() -> anyhow::Result<Vec<Described>> {
    let registry = GearRegistry::discover_and_build()
        .map_err(|e| anyhow::anyhow!("studio-assembly: the gear registry: {e}"))?;
    let linked: Vec<manifest::Linked> = registry
        .gears()
        .iter()
        .map(|entry| manifest::Linked {
            name: entry.name().to_owned(),
            deps: entry.deps().iter().map(|d| (*d).to_owned()).collect(),
            capabilities: entry
                .caps()
                .labels()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        })
        .collect();
    Ok(manifest::describe(&linked))
}

/// What `studio-backend gears` prints: the manifest's gears, as the endpoint
/// answers them, from the code alone. `scripts/product-gdl.mjs` hands this list
/// to the Gearbox engine, which writes the product description from it.
pub fn gears_json() -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(&rest::gears_of(&linked()?))?)
}

#[toolkit::gear(name = "studio-assembly", capabilities = [rest])]
#[derive(Default)]
pub struct AssemblyGear {
    snapshot: OnceLock<Arc<Snapshot>>,
}

#[async_trait]
impl Gear for AssemblyGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // The session gear's own parse of its own section: the image it will
        // actually start, with the same defaults it applies.
        let session: StudioSessionConfig =
            toolkit::gear_config_or_default(ctx.config_provider(), "studio-session")?;

        let edition = crate::composition::edition();
        let snapshot = Snapshot {
            commit: manifest::build_commit(),
            source_ref: versions::build_ref(),
            built_at: versions::build_time(),
            features: manifest::features(),
            sessions_enabled: session.enabled,
            session_image: session.enabled.then(|| session.image.clone()),
            gears: linked()?,
            kits: versions::running_kits(&edition),
            edition,
            session: versions::ide_image(&session),
            deployed_file: versions::deployed_file(),
        };
        tracing::info!(
            gears = snapshot.gears.len(),
            commit = snapshot.commit.as_deref().unwrap_or("local build"),
            "studio-assembly: manifest ready"
        );
        self.snapshot
            .set(Arc::new(snapshot))
            .map_err(|_| anyhow::anyhow!("studio-assembly already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for AssemblyGear {
    fn register_rest(
        &self,
        _ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        let snapshot = self
            .snapshot
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-assembly not initialized"))?
            .clone();
        Ok(studio_kit_ports::gate::gate_api(rest::register_routes(
            router, openapi, snapshot,
        )))
    }
}

#[cfg(test)]
#[path = "product_tests.rs"]
mod product_tests;

#[cfg(test)]
mod core_kit_tests;
