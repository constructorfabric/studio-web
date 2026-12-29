//! Constructor Studio Backend — the Studio backend assembled from CF/Gears.
//!
//! A library, so that a Gearbox product can link the Studio gears it names
//! (`gear.gdl` beside each one: `cargo(crate_name = "cf-studio-backend", lib =
//! "cf_studio_backend", attr = ...)`). Modeled after
//! `gears-rust/apps/cf-gears-example-server`: all gear logic lives in the gear
//! modules and the linked gear crates (see `registered_gears.rs`); [`run_cli`]
//! only loads layered config and hands control to `toolkit::bootstrap`. The
//! core links no kit (ADR-0079): the `studio-backend` binary is the
//! assembly's (`assembly/src/main.rs`), which links the kits' crates and
//! calls it.

mod access_config; // the Studio access-config document: one shape, one reader, one writer
mod admission; // organization limits: the admission port a creating gear asks, filled by a kit (ADR-0085)
mod api_contract; // the mechanical half of docs/api-conventions.md, as a ratchet
mod assembly; // studio-assembly: the gears this process linked, its build, its session image
mod audit; // the audit port: who did what, where and when, recorded through the audit kit's recorder
mod catalog_graph; // the catalogue graph's stores, neutral: the kits' registrations name the types
mod clone_outcomes; // how a clone of a project's source went: a core port its writers record through (#1071)
mod composition; // which kits run in this deployment: the composition switch (ADR-0079 §5)
mod config_overlay; // `--overlay <name>`: a file laid over the profile at start, e.g. `kit-gears` (ADR-0077 §2)
mod connectors; // source connectors: driver plugins + tenant connection catalogue
mod credstore_pg; // persistent credstore value store (issue #66)
mod data_places; // where each gear keeps its records, as the architecture page shows it
mod database_bootstrap; // config-discovered PostgreSQL provisioning + migrations
mod derived_view; // what a gear computes from a project's synced repositories, kept until they move
mod domain_model; // store the Studio domain model as GTS types in the graph; create/extend objects
mod flight_cache; // single-flight reads under a key, kept a few seconds: shared by the core's gears
mod gdl_literal; // the literal subset of GDL a passport is written in, read without evaluating it
mod graph_error; // a gear refusal said in full: CanonicalError plus its field violations
mod gts_audit; // `gts-audit`: diff the live registries against that inventory (ADR-0013)
mod gts_inventory; // every GTS document the assembly registers, built offline for the drift test
mod ide_bridge; // a workspace's IDE as the core reaches it: a port the IDE kit's gear fills (ADR-0079)
mod ide_runtime; // the IDE a session runs: image, port, control endpoint, capabilities; a port IDE kits fill (ADR-0080)
mod idempotency; // the Idempotency-Key request header every 202 operation takes, parsed once
mod identity_directory; // platform-admin view of assigned and unassigned Keycloak identities
mod kit_config; // the kits' sections of the deployment profiles, laid under a profile as it loads (wave 5b)
mod kit_gears_host; // whether the directory takes kit gears over TCP, and the start-time check (studio-kits §3.23)
mod kit_registry; // Git-backed kit catalogue + project-scoped desired installations
mod kits_layout; // where a kit lives in the tree, kits/<slug>/: its manifest, gear folders and MFE
mod metering; // cost metering: what Studio meters and the port a use is recorded through (ADR-0079)
mod model_metadata; // tenant documents a gear keeps (account-management metadata), held as domain objects
mod model_sweep; // moves every tenant's records into (or back out of) the domain model at start
// keycloak-idp-plugin is the official cf-gears-keycloak-idp-plugin (linked in
// registered_gears.rs). The former in-crate implementation was removed once the
// official plugin went green — see docs/keycloak-idp-migration.md.
mod kit_storage;
mod mcp; // studio-mcp: Studio's functions as MCP tools for a developer's own agent (docs/mcp.md)
mod notify; // studio-notify: durable delivery queue for notifications (toolkit-db outbox)
mod org_scope; // `?organization_id=`: a request acts in the organization it names, once the caller reaches it
mod organizations; // studio-organizations: a person creates an organization and owns it (ADR-0018)
mod outbox_repair; // bring pre-0.16 toolkit-db outboxes up to the schema 0.16 expects (gears-rust#5044)
mod pagination; // one ?offset=&limit= contract + total for every list endpoint
mod pg_text; // text PostgreSQL can store: no U+0000 in a jsonb or text column
mod plural; // "1 document", "2 documents": a count with its noun, never "document(s)"
mod presence; // studio-presence: who is in Studio now, and a note to reach them
mod project_checkout; // a project's one checkout of each source, as the last sync left it: a core port the syncing kit fills
mod project_path; // a project's one path, sources to running product: the stages every tab draws
mod project_sources; // a project's repositories: one record, project.config sources[]
mod registered_gears;
mod repository_synced; // who is told that a repository's sync finished: a core port the syncing kit calls
mod scheduler; // studio-scheduler: cron/interval schedules that enqueue into studio-tasks
mod secrets_bootstrap; // self-heal for config-seeded credstore secrets at boot
mod studio_authz_plugin; // Studio PDP: the AuthZ resolver plugin (ADR-0009)
mod studio_events; // studio-events: the assembly's one push channel to the portal (SSE + replay)
mod studio_session; // Studio's own gear: per-workspace Theia IDE containers
mod tasks; // studio-tasks: durable background runs (queue + history + cancel)
#[cfg(test)]
mod test_env; // one lock for the process environment, shared by every test that sets a variable
#[cfg(all(test, feature = "graph"))]
mod test_graph; // the graph-storage gear in process, over its in-memory store
#[cfg(any(test, feature = "assembly-tests"))]
#[cfg_attr(not(test), allow(dead_code))]
mod test_pg; // one PostgreSQL for the whole test process, shared by the suites that keep tables
#[cfg(any(test, feature = "assembly-tests"))]
#[cfg_attr(not(test), allow(dead_code))]
mod test_sql; // a test pool that counts the statements a read runs and the rows they return
/// What the assembly's tests need of the core to test a kit's code against
/// the core's (`studio-backend/assembly/tests/`), and the core over the kits
/// the assembly links (`studio-backend/assembly/src/core_over_kits/`), which
/// belong to neither crate's own tests: the core depends on no kit, its tests
/// included. Behind the `assembly-tests` feature, which only the assembly's
/// dev-dependencies turn on.
#[cfg(feature = "assembly-tests")]
pub mod assembly_tests {
    pub use crate::domain_model::ReadModel;
    pub use crate::kit_config::configured_gears;
    pub use crate::test_sql::Tally;

    /// Which kits run: the switch for one thread, and every kit known.
    pub mod composition {
        pub use crate::composition::{Composition, known_kits, with};
    }
    /// A project's status: the core's assembly of the kits' words.
    pub mod status {
        pub use crate::organizations::status::*;
        /// Which kit owns which part of a project's status and path.
        pub mod kit_parts {
            pub use crate::organizations::kit_parts::*;
        }
    }
    /// A project's creation: which gear does each of its kits' steps.
    pub mod project_create {
        pub use crate::organizations::creation_port::step;
    }
    /// A project's one path, sources to running product.
    pub mod project_path {
        pub use crate::project_path::*;
    }
    /// The rows of a table of projects, and what they ask their sources.
    pub mod rollups {
        pub use crate::flight_cache::FlightCache;
        pub use crate::organizations::rollups::*;
    }
    /// Whether each built-in kit requires the kits whose gears it reads
    /// (ADR-0071 §5), held to an allowlist of reviewed exceptions.
    pub mod requires_reads {
        pub use crate::kit_registry::requires_reads::{
            cycles, judged_count, stale, undeclared, unlisted,
        };
    }
    /// What the binary declares, as the files committed for it say it.
    pub mod declared {
        /// `docs/api-contract.json`, the rules' ratchet, and the core's
        /// API domains.
        pub use crate::api_contract::{
            DOMAINS as CORE_API_DOMAINS, ratchet as api_rules, to_pretty_json as api_contract,
        };
        /// The linked gears, as `studio-backend gears` prints them.
        pub use crate::assembly::gears_json;
        /// Every type the linked gears declare (`gear-declared-types.json`).
        pub use crate::domain_model::gear_declared_types;
        /// `docs/gts-types.json`.
        pub use crate::gts_inventory::to_pretty_json as gts_types;
        /// The built-in kits' claims (ADR-0071 §3).
        pub use crate::kit_registry::{CORE_GEAR_TYPES, Claims};
        /// studio-mcp's `instructions`.
        pub use crate::mcp::sdk::instructions as mcp_instructions;
        /// The kinds of item the `inbox` tool lists, in their order.
        pub use crate::user_profile::port::tool_sources as inbox_tool_sources;
    }
}
/// The order the kit library lists the built-in kits in, by slug, which the
/// binary that links them registers: Studio's assembly writes it from the
/// order its `Cargo.toml` names the kits in. The core names no kit.
pub use kit_registry::LibraryOrder;
mod ttl_cache; // a short answer cache with single-flight, for reads allowed to be seconds stale
mod user_profile; // studio-user: canonical user + profile + sign-in methods (identity mapper)

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use toolkit::bootstrap::{
    AppConfig, dump_effective_gears_config_yaml, list_gear_names, run_migrate, run_server,
};

/// Constructor Studio backend server (CF/Gears assembly).
#[derive(Parser)]
#[command(name = "studio-backend")]
#[command(about = "Constructor Studio backend — CF/Gears assembly (account-management demo)")]
#[command(version = env!("CARGO_PKG_VERSION"))]
struct Cli {
    /// Path to configuration file (default: config/dev.yaml conventions apply)
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// A configuration overlay laid over the profile: `overlays/<NAME>.yaml`
    /// beside it, e.g. `kit-gears` (repeatable; later ones win)
    #[arg(long = "overlay", value_name = "NAME")]
    overlays: Vec<String>,

    /// Print effective configuration (YAML) and exit
    #[arg(long)]
    print_config: bool,

    /// List all configured gear names and exit
    #[arg(long)]
    list_gears: bool,

    /// Dump effective per-gear configuration (YAML) and exit
    #[arg(long)]
    dump_gears_config: bool,

    /// Log verbosity level (-v debug, -vv trace)
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the server (default)
    Run,
    /// Run database migrations and exit
    Migrate,
    /// Discover configured PostgreSQL gear databases, create only missing ones, then migrate
    Bootstrap {
        /// Perform changes. Without this flag, print the database plan only.
        #[arg(long)]
        apply: bool,
    },
    /// Print the API surface this binary declares (JSON) and exit.
    ///
    /// Built from the source alone — no config, no database, no listener.
    /// Regenerates `docs/api-contract.json`, which `cargo test` drift-checks
    /// (see `api_contract`). NOT the OpenAPI document: that one needs a booted
    /// assembly and is served at `/cf/docs`.
    ApiContract {
        /// Print the open rule violations instead of the surface, with the
        /// baseline lines to paste.
        #[arg(long)]
        violations: bool,
        /// Accept the contract as it stands: rewrite
        /// `docs/api-contract-accepted.txt` and `docs/api-contract.json` in
        /// place. Refuses, and writes nothing, while a change breaks a promise
        /// not recorded in `docs/api-contract-breaks.txt` (rule G4).
        #[arg(long, conflicts_with = "violations")]
        accept: bool,
    },
    /// Print every GTS document this assembly registers (JSON) and exit.
    ///
    /// Built from the code alone — no config, no database, no registry, no
    /// listener. Regenerates `docs/gts-types.json`, which `cargo test`
    /// drift-checks (see `gts_inventory`).
    GtsTypes,
    /// Print the gears this binary links (JSON) and exit.
    ///
    /// Built from the code alone, like `gts-types`. `scripts/product-gdl.mjs`
    /// gives the list to the Gearbox engine, which writes `product.gdl`.
    Gears,
    /// Audit a running deployment: diff both live registries against the
    /// inventory this binary would register, and exit non-zero on any
    /// disagreement (ADR-0013 §6.3).
    GtsAudit {
        /// Deployment base URL **including the route prefix**, e.g.
        /// `http://127.0.0.1:8090/cf` for `config/dev.yaml`.
        #[arg(long)]
        base_url: String,
        /// Bearer token — both list endpoints are authenticated (dev.yaml:
        /// `studio-admin-token`).
        #[arg(long)]
        token: Option<String>,
        /// Tenant for the graph-storage read (`X-Tenant-ID`). Graph types are
        /// registered per tenant, so this is part of the question.
        #[arg(long)]
        tenant: Option<String>,
    },
}

/// A command a kit's gear brings to the `studio-backend` command line, the
/// command-line port (ADR-0079 §4): `studio_kit_ports::cli::CliCommand`,
/// re-exported where it was.
pub(crate) use studio_kit_ports::cli::CliCommand;

/// The `studio-backend` command line: parse it and run what it asks for.
pub async fn run_cli() -> Result<()> {
    use clap::{CommandFactory, FromArgMatches};
    // The kits' proof voucher, before any kit's code runs (its command line
    // below, its gears later): the core alone makes the proofs a kit hands
    // the ports (ADR-0079 Amendment 3).
    let _ = org_scope::voucher();
    let mut kits: Vec<&CliCommand> = inventory::iter::<CliCommand>.into_iter().collect();
    kits.sort_by_key(|k| k.order);
    let mut command = Cli::command();
    for kit in &kits {
        command = command.subcommand((kit.command)());
    }
    let matches = command.get_matches();
    // A kit's command: no profile, no database, no listener.
    if let Some((name, args)) = matches.subcommand()
        && let Some(kit) = kits.iter().find(|k| (k.command)().get_name() == name)
    {
        return (kit.run)(args);
    }
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());

    // Emitted from the code alone, so it runs before the config is loaded: an
    // offline emit has to work in a checkout with no deployment profile, and
    // its output must not depend on which profile was passed.
    if matches!(cli.command, Some(Commands::Gears)) {
        println!("{}", assembly::gears_json()?);
        return Ok(());
    }
    if matches!(cli.command, Some(Commands::GtsTypes)) {
        print!("{}", gts_inventory::to_pretty_json()?);
        return Ok(());
    }

    // Same shape as `gts-types`: read out of the code, so it needs no profile
    // and no database, and it is the snapshot `cargo test` drift-checks.
    if let Some(Commands::ApiContract { violations, accept }) = &cli.command {
        if *violations {
            api_contract::print_violations();
        } else if *accept {
            api_contract::compat::accept()?;
        } else {
            print!("{}", api_contract::to_pretty_json()?);
        }
        return Ok(());
    }

    // Same reason: the audit talks HTTP to a deployment that is already
    // running, so it needs this binary's inventory and a URL, never a profile.
    if let Some(Commands::GtsAudit {
        base_url,
        token,
        tenant,
    }) = &cli.command
    {
        return gts_audit::run(&gts_audit::Target {
            base_url: base_url.clone(),
            token: token.clone(),
            tenant: tenant.clone(),
        })
        .await;
    }

    // rustls 0.23 carries both crypto providers in this tree (aws-lc-rs from
    // credstore/TLS, ring from file-storage/pingora). rustls refuses to pick
    // a process default when more than one is compiled in, and the kube client
    // (studio-session's Kubernetes driver) builds its TLS config off that
    // default — so without this the first API call panics. Pin aws-lc-rs, the
    // provider the rest of the stack already uses; a no-op if one is set.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    // Layered config: defaults -> the linked kits' sections for the profile
    // (kit_config) -> YAML (env-expanded, #65) -> env (APP__*) -> overlays ->
    // CLI overrides.
    let mut config = load_config(cli.config.as_ref(), &cli.overlays)?;
    config.apply_cli_overrides(cli.verbose);
    // Which kits start is the deployment's choice (ADR-0079 §5), fixed
    // before any gear does.
    composition::configure(&config)?;

    if cli.print_config {
        println!("Effective configuration:\n{}", config.to_yaml()?);
        return Ok(());
    }

    if cli.list_gears {
        let gears = list_gear_names(&config);
        println!("Configured gears ({}):", gears.len());
        for gear in gears {
            println!("  - {gear}");
        }
        return Ok(());
    }

    if cli.dump_gears_config {
        println!("{}", dump_effective_gears_config_yaml(&config)?);
        return Ok(());
    }

    match cli.command.unwrap_or(Commands::Run) {
        Commands::Run => {
            // The directory never listens on the network unauthenticated
            // (studio-kits §3.23 step 2), checked before any gear starts.
            kit_gears_host::configure(&config)?;
            run_server(config).await
        }
        Commands::Migrate => run_migrate(config).await,
        Commands::Bootstrap { apply } => database_bootstrap::run(config, apply).await,
        // Both handled above, before the config was loaded.
        Commands::ApiContract { .. }
        | Commands::GtsTypes
        | Commands::Gears
        | Commands::GtsAudit { .. } => Ok(()),
    }
}

/// Load the config file with `${VAR}` / `${VAR:-default}` pre-expansion (#65).
///
/// The toolkit loader reads the YAML verbatim; only database DSNs were ever
/// expanded (toolkit-db wires `var_expand` into the DB layer, not into the
/// loader). Every other placeholder — the OIDC trusted issuer, the
/// file-storage signing key, the keycloak-idp and mini-chat secrets —
/// travelled into the runtime as a literal `${...}` string, which is exactly
/// what a Kubernetes deployment feeds through Secret-backed env vars.
///
/// Expansion is strict on purpose: a `${VAR}` with no `:-default` whose
/// variable is unset fails the boot NAMING the variable, instead of limping
/// along with a literal that surfaces later as "invalid issuer" three layers
/// deep. Set-but-empty is a value like any other. Comments count too — a
/// `${VAR}`-shaped example in a comment is expanded (or rejected) like
/// everything else, so config comments must spell placeholders differently.
///
/// The profile names no kit: what it loaded (with its `APP__` variables) is
/// laid over the linked kits' sections for it ([`kit_config`]). Each
/// `--overlay` is then laid over the gear sections ([`config_overlay`]), in
/// the order given.
fn load_config(config_path: Option<&PathBuf>, overlays: &[String]) -> Result<AppConfig> {
    let mut config = load_profile(config_path)?;
    let Some(profile) = config_path else {
        if overlays.is_empty() {
            return Ok(config);
        }
        anyhow::bail!("--overlay needs --config: an overlay is laid over a profile");
    };
    kit_config::lay_under(profile, &mut config.gears)?;
    for name in overlays {
        config_overlay::read(profile, name)?.apply(&mut config.gears);
    }
    Ok(config)
}

/// The profile alone, expanded and loaded (`load_config`).
fn load_profile(config_path: Option<&PathBuf>) -> Result<AppConfig> {
    let Some(path) = config_path else {
        return AppConfig::load_or_default(None);
    };
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("config file is not readable: {}", path.display()))?;
    let expanded = toolkit_utils::var_expand::expand_env_vars(&raw).map_err(|e| {
        anyhow::anyhow!(
            "{}: {e}; every ${{VAR}} in the config must be set in the environment \
             (write ${{VAR:-default}} for an optional one)",
            path.display()
        )
    })?;
    if expanded == raw {
        // Nothing to expand — hand the loader the original file.
        return AppConfig::load_or_default(Some(path));
    }
    // The loader only accepts a path, so the expanded text takes a detour
    // through a private temp file. It now contains secrets: created 0600
    // (unix), never overwriting an existing file, and removed as soon as the
    // loader has read it.
    let tmp = std::env::temp_dir().join(format!(
        "studio-backend-config-{}-{:x}.yaml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    write_private(&tmp, &expanded)?;
    let loaded = AppConfig::load_or_default(Some(&tmp));
    let _ = std::fs::remove_file(&tmp);
    loaded
}

/// Create `path` exclusively (no follow-through to an existing file) and as
/// private as the platform allows, then write `contents` into it.
fn write_private(path: &Path, contents: &str) -> Result<()> {
    use std::io::Write;

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .with_context(|| format!("create expanded config {}", path.display()))?;
    file.write_all(contents.as_bytes())
        .with_context(|| format!("write expanded config {}", path.display()))
}

#[cfg(test)]
mod config_expansion_tests {
    //! What matters: every shipped profile expands cleanly given the
    //! variables its deployment provides, no placeholder survives expansion
    //! (a `${VAR}`-shaped comment would), and a missing required variable
    //! fails naming itself. The tests share the process environment, so they
    //! serialize on a lock instead of racing over `set_var`/`remove_var`.

    use std::sync::{Mutex, MutexGuard};

    use toolkit_utils::var_expand::expand_env_vars;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> MutexGuard<'static, ()> {
        // A test that panicked while holding the lock has already failed;
        // the environment it leaves behind is still fine for the others.
        ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    const PROFILES: [(&str, &str); 5] = [
        ("dev.yaml", include_str!("../config/dev.yaml")),
        ("docker.yaml", include_str!("../config/docker.yaml")),
        ("oidc.yaml", include_str!("../config/oidc.yaml")),
        ("postgres.yaml", include_str!("../config/postgres.yaml")),
        ("k8s.yaml", include_str!("../config/k8s.yaml")),
    ];

    /// The union of no-default placeholders across the profiles — what the
    /// Helm chart (k8s) and docker-compose (docker/oidc/postgres) provide.
    const REQUIRED: [&str; 12] = [
        "STUDIO_PG_HOST",
        "STUDIO_PG_USER",
        "STUDIO_PG_PASSWORD",
        "STUDIO_PG_DBNAME",
        "STUDIO_OIDC_ISSUER",
        "STUDIO_FS_SIGNING_KEY",
        "STUDIO_FS_FINALIZE_SECRET",
        "STUDIO_IDP_ADMIN_BASE_URL",
        "STUDIO_IDP_ADMIN_SECRET",
        "STUDIO_SESSION_ENABLED",
        "STUDIO_SESSION_IMAGE",
        "STUDIO_SESSION_GATEWAY_URL",
    ];

    #[test]
    fn every_profile_expands_with_its_deployment_variables_set() {
        let _guard = lock();
        for name in REQUIRED {
            // SAFETY: process-global env mutation, serialized by ENV_LOCK.
            unsafe { std::env::set_var(name, "test-value") };
        }
        for (name, text) in PROFILES {
            let expanded =
                expand_env_vars(text).unwrap_or_else(|e| panic!("{name} must expand: {e}"));
            assert!(
                !expanded.contains("${"),
                "{name}: a placeholder survived expansion — if it is a comment, \
                 spell it without the dollar-brace shape"
            );
        }
    }

    /// Expansion is not loading: the loader parses the YAML itself, with a
    /// parser of its own limits. k8s.yaml once carried 36 comment lines in a
    /// row, granit-parser refuses more than 32 before the next entry, and the
    /// backend in the cluster stopped at "Failed to extract config from
    /// figment" while every test here passed. So each profile goes through
    /// the loader `load_config` hands it to.
    #[test]
    fn every_profile_loads_through_the_config_loader() {
        let _guard = lock();
        for name in REQUIRED {
            // SAFETY: process-global env mutation, serialized by ENV_LOCK.
            unsafe { std::env::set_var(name, "test-value") };
        }
        for (name, text) in PROFILES {
            let expanded =
                expand_env_vars(text).unwrap_or_else(|e| panic!("{name} must expand: {e}"));
            let tmp = std::env::temp_dir().join(format!(
                "studio-backend-profile-test-{}-{name}",
                std::process::id()
            ));
            std::fs::write(&tmp, expanded).expect("write the expanded profile");
            let loaded = super::AppConfig::load_or_default(Some(&tmp));
            let _ = std::fs::remove_file(&tmp);
            let mut loaded = loaded.unwrap_or_else(|e| panic!("{name} must load: {e:#}"));
            // And with the kits' sections for it, as `load_config` lays a
            // linked kit's (this crate's tests link none, so every kit in
            // the tree).
            let profile = name.trim_end_matches(".yaml");
            let kits = crate::kit_config::kits_on_disk();
            if let Err(e) = crate::kit_config::lay_under_from(profile, &kits, &mut loaded.gears) {
                panic!("{name} must load with its kits' sections: {e:#}");
            }
        }
    }

    /// mini-chat resolves its thread-summary model in the static policy
    /// plugin's catalogue as it starts. A model the catalogue does not list,
    /// or lists disabled, is an ERROR in the log and every summary task is
    /// rejected (`model_unavailable`); left empty, the gear asks for a model
    /// of its own choice, which no profile lists. So a profile that runs the
    /// summaries names their model, and its catalogue lists it enabled. The
    /// core boot proof reads the log of `postgres.yaml`; this holds them all.
    #[test]
    fn every_profiles_thread_summary_model_is_in_its_catalogue() {
        for (name, text) in PROFILES {
            let profile: serde_yaml::Value =
                serde_yaml::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            let gears = &profile["gears"];
            let summaries = &gears["mini-chat"]["config"]["thread_summary_worker"];
            if gears.get("mini-chat").is_none() || summaries["enabled"].as_bool() == Some(false) {
                continue;
            }
            let model = summaries["summary_model_id"]
                .as_str()
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| {
                    panic!("{name}: mini-chat's thread_summary_worker.summary_model_id is not set")
                });
            let catalogue =
                gears["static-mini-chat-model-policy-plugin"]["config"]["model_catalog"]
                    .as_sequence()
                    .unwrap_or_else(|| {
                        panic!("{name}: the static model policy lists no catalogue")
                    });
            assert!(
                catalogue
                    .iter()
                    .any(|entry| entry["id"].as_str() == Some(model)
                        && entry["enabled"].as_bool() == Some(true)),
                "{name}: the thread-summary model `{model}` is not an enabled entry of the \
                 static model policy's catalogue"
            );
        }
    }

    #[test]
    fn a_missing_required_variable_fails_naming_it() {
        let _guard = lock();
        // SAFETY: process-global env mutation, serialized by ENV_LOCK.
        unsafe { std::env::remove_var("STUDIO_OIDC_ISSUER") };
        for name in REQUIRED {
            if name != "STUDIO_OIDC_ISSUER" {
                // SAFETY: as above.
                unsafe { std::env::set_var(name, "test-value") };
            }
        }
        let (profile, text) = PROFILES[4];
        assert_eq!(profile, "k8s.yaml");
        let err = expand_env_vars(text).expect_err("k8s.yaml requires the OIDC issuer");
        assert!(
            err.to_string().contains("STUDIO_OIDC_ISSUER"),
            "the failure must name the missing variable, got: {err}"
        );
    }
}

#[cfg(test)]
mod operation_docs_tests {
    //! Every REST operation this assembly registers must arrive at `/cf/docs`
    //! describing itself.
    //!
    //! A `summary` is a label; a `description` is the sentence that says what
    //! comes back and what it means. Fifty-five operations shipped without one
    //! because nothing asked for it — the omission is invisible in review, and
    //! only shows up as an empty panel in the API browser months later.
    //!
    //! The scan is textual, like the profile scan in [`crate::gts_inventory`]:
    //! building the real OpenAPI document offline would mean constructing every
    //! gear's service first. It reads the `OperationBuilder` chains in the
    //! sources, which is the same place a reviewer would look.

    use std::path::{Path, PathBuf};

    /// The methods an operation's chain starts with
    /// (`OperationBuilder::<method>(`), as the API contract reads them.
    const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

    /// Every source file that registers an operation, with its path from the
    /// crate's root: each Rust file under the crate's source roots (`src/`, and
    /// each kit's `backend/`, `crate::kits_layout`) that starts an operation's
    /// chain, test files aside. Read from the tree, so a new gear's or kit's
    /// routes are checked without a line here, and no file is listed by hand.
    fn rest_modules() -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        for source_root in crate::kits_layout::rust_source_roots(root) {
            rust_files(&source_root, &mut files);
        }
        files.sort();
        files
            .into_iter()
            .filter_map(|file| {
                let source = std::fs::read_to_string(&file).ok()?;
                starts_an_operation(&source)
                    .then(|| (crate::kits_layout::relative_to_crate(&file, root), source))
            })
            .collect()
    }

    /// The Rust files under `dir`, test files (`*tests.rs`, `*_test.rs`) and
    /// build output aside.
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    rust_files(&path, out);
                }
            } else if name.ends_with(".rs")
                && !name.ends_with("tests.rs")
                && !name.ends_with("_test.rs")
            {
                out.push(path);
            }
        }
    }

    /// Whether `source` starts an operation's chain: `OperationBuilder::`
    /// followed by a method and its `(`. A file that only names the builder
    /// (a scanner, this test) starts none.
    fn starts_an_operation(source: &str) -> bool {
        source.split("OperationBuilder::").skip(1).any(|after| {
            METHODS.iter().any(|method| {
                after
                    .strip_prefix(method)
                    .is_some_and(|r| r.starts_with('('))
            })
        })
    }

    /// One `OperationBuilder::…().register(…)` chain, as text.
    struct Chain<'a> {
        operation_id: String,
        body: &'a str,
    }

    /// Split a source file into the operation chains it registers.
    ///
    /// A chain starts at `OperationBuilder::` and ends at the `.register(` that
    /// closes it — the same shape every one of these files is written in. A
    /// file that stops following it reads as zero chains, which
    /// [`every_rest_module_registers_something`] refuses.
    fn chains(source: &str) -> Vec<Chain<'_>> {
        let mut out = Vec::new();
        let mut rest = source;
        while let Some(start) = rest.find("OperationBuilder::") {
            let tail = &rest[start..];
            let Some(end) = tail.find(".register(") else {
                break;
            };
            let body = &tail[..end];
            out.push(Chain {
                operation_id: operation_id_of(body),
                body,
            });
            rest = &tail[end + ".register(".len()..];
        }
        out
    }

    /// The chain's `operation_id`, or the route when it is built at runtime
    /// (studio-theia formats one) — either way something a failure can name.
    fn operation_id_of(body: &str) -> String {
        let quoted = |after: &str| -> Option<String> {
            let at = body.find(after)? + after.len();
            let tail = &body[at..];
            let open = tail.find('"')? + 1;
            let close = tail[open..].find('"')?;
            Some(tail[open..open + close].to_string())
        };
        quoted(".operation_id(")
            .or_else(|| quoted("OperationBuilder::"))
            .unwrap_or_else(|| "<unnamed operation>".to_string())
    }

    #[test]
    fn every_operation_describes_itself() {
        let mut undocumented = Vec::new();
        for (module, source) in &rest_modules() {
            for chain in chains(source) {
                if !chain.body.contains(".description(") {
                    undocumented.push(format!("{module}: {}", chain.operation_id));
                }
            }
        }
        assert!(
            undocumented.is_empty(),
            "these operations reach /cf/docs with no description — add one \
             between .summary() and .tag(), saying what comes back and what it \
             means:\n  {}",
            undocumented.join("\n  ")
        );
    }

    /// A summary is not a description restated. Both exist because they answer
    /// different questions, and a `description` that only repeats the summary
    /// leaves the panel as empty as before.
    #[test]
    fn a_description_says_more_than_its_summary() {
        for (module, source) in &rest_modules() {
            for chain in chains(source) {
                let (Some(summary), Some(description)) = (
                    chain.body.find(".summary("),
                    chain.body.find(".description("),
                ) else {
                    continue;
                };
                let summary_text = &chain.body[summary..description];
                let description_text = &chain.body[description..];
                assert!(
                    description_text.len() > summary_text.len(),
                    "{module}: {} has a description no longer than its summary",
                    chain.operation_id
                );
            }
        }
    }

    #[test]
    fn every_rest_module_registers_something() {
        for (module, source) in &rest_modules() {
            assert!(
                !chains(source).is_empty(),
                "{module} parsed as zero operations — if these files no \
                 longer end a chain with `.register(`, teach `chains` the new \
                 shape, or this gate silently passes everything"
            );
        }
    }

    /// The walk reads the core's sources and the kits'. A source root it
    /// stopped reading would leave every check above passing on fewer files.
    #[test]
    fn the_walk_reads_the_core_and_the_kits() {
        let modules = rest_modules();
        let read_from = |prefix: &str| modules.iter().any(|(file, _)| file.starts_with(prefix));
        assert!(
            read_from("src/"),
            "no file under src/ registers an operation"
        );
        assert!(
            read_from("../kits/"),
            "no kit's file registers an operation: is kits/ beside the crate?"
        );
        let mut seen = std::collections::BTreeSet::new();
        for (file, _) in &modules {
            assert!(seen.insert(file), "{file} is read twice");
        }
    }
}
