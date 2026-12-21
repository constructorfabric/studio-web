//! A kit gear's start out of process (studio-kits §3.23 step 3, ADR-0077):
//! the toolkit's out-of-process bootstrap, with authn-resolver and its OIDC
//! plugin linked, and the kit-runtime port answered by Studio over REST.
//! Feature `remote`.
//!
//! A kit gear's binary is one call:
//!
//! ```ignore
//! #[tokio::main]
//! async fn main() -> anyhow::Result<()> {
//!     studio_kit_ports::oop::run(studio_kit_ports::oop::Options::from_env(
//!         "kit-project-lifecycle-phase",
//!     )?)
//!     .await
//! }
//! ```
//!
//! and its gear, in its `init`, takes the kit function's host from the
//! ClientHub (`crate::remote::host`) and starts the function as studio-kits
//! starts it inside Studio.
//!
//! What [`run`] does, in order:
//!
//! 1. Takes the process's proof [`Voucher`] before any gear runs, and does not
//!    start when something took it first: the kit's code makes no proof of its
//!    own, here as inside Studio. The voucher goes to the remote ports, which
//!    vouch only for what Studio confirmed (`crate::remote`).
//! 2. Starts the toolkit's out-of-process bootstrap
//!    (`run_oop_with_composition`): its configuration (`TOOLKIT_CONFIG_PATH`,
//!    `oop_http`), the directory registration under the gear's name, the HTTP
//!    server with its probes and drain, and the tenant plane: the toolkit
//!    picks up the bearer authenticator authn-resolver registers, so every
//!    route re-validates the person's token through the OIDC plugin.
//! 3. Puts the remote [`KitObjects`] and [`ProjectAccess`] on the ClientHub
//!    before any gear's `init`.
//!
//! **Platform-plane auth.** The gear's calls to Studio carry its projected
//! token, read from a file (`crate::remote`), with no Kubernetes client. The
//! directory registration and `oop_http.internal_auth` are the toolkit's:
//! with `provider: kube` the toolkit verifies inbound platform-plane tokens
//! through a TokenReview, which needs its `k8s-auth` feature. This crate does
//! not turn it on: Studio compiles this crate, and `k8s-auth` forces
//! `k8s-openapi`'s `latest` API version beside Studio's pinned `v1_32`, which
//! `k8s-openapi` refuses to build. A gear binary that needs `kube` turns on
//! `cf-gears-toolkit`'s `k8s-auth` itself; nothing else in its build pins
//! another API version. Until the platform's fix, that is where the blocker
//! is: Studio's own grpc-hub and gateway cannot verify a `kube` token
//! (studio-kits §3.23 step 2), nor can Studio's routes here (step 6).

use std::sync::{Arc, OnceLock};

use toolkit::bootstrap::{
    AppConfig, OopComposition, OopCompositionContext, OopCompositionError, OopRunOptions,
    run_oop_with_composition,
};
use toolkit::runtime::{ClientCleanup, ClientRegistration};

// The tenant plane: authn-resolver registers the bearer authenticator the
// toolkit's out-of-process server installs, and resolves tokens through the
// OIDC plugin, as Studio's own gateway does.
use authn_resolver as _;
use oidc_authn_plugin as _;

use crate::reach::Voucher;
use crate::remote::{RemoteAccess, RemoteConfig, RemoteObjects, StudioApi};
use crate::runtime::{KitObjects, ProjectAccess};

/// How a kit gear starts.
#[derive(Debug, Clone)]
pub struct Options {
    /// The toolkit's: the gear's name (its directory registration and its
    /// configuration section), the directory, the configuration file.
    pub toolkit: OopRunOptions,
    /// How it reaches Studio.
    pub studio: RemoteConfig,
}

impl Options {
    /// For the gear `gear`, from the environment: the toolkit's
    /// (`TOOLKIT_CONFIG_PATH`, `TOOLKIT_DIRECTORY_ENDPOINT`) and
    /// [`RemoteConfig::from_env`].
    pub fn from_env(gear: &str) -> anyhow::Result<Self> {
        Ok(Self {
            toolkit: OopRunOptions {
                gear_name: gear.to_owned(),
                ..OopRunOptions::default()
            },
            studio: RemoteConfig::from_env()?,
        })
    }
}

/// What the composition reads, said once by [`run`].
struct Start {
    voucher: &'static Voucher,
    studio: RemoteConfig,
    gear: String,
}

static START: OnceLock<Start> = OnceLock::new();

/// Start the kit gear and serve until it is told to stop. See the module's
/// note.
pub async fn run(options: Options) -> anyhow::Result<()> {
    let voucher = Voucher::take().ok_or_else(|| {
        anyhow::anyhow!(
            "the kits' proof voucher was taken before oop::run: something linked into this \
             gear makes proofs it may not"
        )
    })?;
    // A gear that cannot reach Studio fails here, before it registers.
    StudioApi::new(&options.studio)?;
    START
        .set(Start {
            voucher,
            studio: options.studio,
            gear: options.toolkit.gear_name.clone(),
        })
        .map_err(|_| anyhow::anyhow!("oop::run starts one gear per process"))?;
    run_oop_with_composition(options.toolkit, compose)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))
}

/// The remote ports on the ClientHub, before any gear's `init`.
fn compose(
    _: &AppConfig,
    _: &OopCompositionContext,
) -> Result<OopComposition, OopCompositionError> {
    let start = START.get().ok_or(OopCompositionError::ClientConstruction {
        component: "studio-kit-ports remote",
    })?;
    let api = StudioApi::new(&start.studio).map_err(|_| OopCompositionError::InvalidConfig {
        field: "studio.api_url",
    })?;
    let objects: Arc<dyn KitObjects> = Arc::new(RemoteObjects::new(api.clone(), start.voucher));
    let access: Arc<dyn ProjectAccess> = Arc::new(RemoteAccess::new(api, start.voucher));
    Ok(OopComposition {
        registration_name: start.gear.clone(),
        clients: vec![
            ClientRegistration::new::<dyn KitObjects>(objects),
            ClientRegistration::new::<dyn ProjectAccess>(access),
        ],
        cleanup: ClientCleanup::empty(),
    })
}
