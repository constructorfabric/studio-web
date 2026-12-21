//! Link-time gear registration.
//!
//! CF/Gears discovers gears via `inventory` at link time — importing a gear
//! crate is what registers it. This file pins the exact assembly of the
//! Studio backend. Unlike `cf-gears-example-server`, the set is fixed;
//! optional parts are Cargo features (`llm`, `graph`), never runtime plugins.
#![allow(unused_imports)]
#![allow(clippy::single_component_path_imports)]

// System gears
use api_gateway as _;
use authn_resolver as _;
use authz_resolver as _;
use grpc_hub as _;
use nodes_registry as _;
use resource_group as _;
use service_discovery as _;
use tenant_resolver as _;
use types_registry as _;
// Usage metering (issue #781): the platform's collector and the storage plugin
// it binds — the TimescaleDB plugin's code on plain PostgreSQL, vendored under
// plugins/ until the shared Postgres can have TimescaleDB.
use postgres_usage_collector_plugin as _;
use usage_collector as _;

// Kits whose backend is a crate of its own (ADR-0079, #1158), linked by path
// until it is published from the kit's repository. The crate names the core
// only through `studio_kit_ports`.
use assistant_kit as _; // studio-llm-proxy and the model providers' connector drivers
use audit_kit as _; // studio-audit: the audit's store and the recorder its guarantee needs (ADR-0092)
use components_kit as _; // studio-components-catalog: the catalogue of our gears, the component registry and the platform's publication queue
use constructor_research_kit as _; // `research-emulator`: a stand-in for Constructor Research (command-line port)
use delivery_kit as _; // studio-environments and the Kubernetes connector plugin: builds, images, environments, deploys
use dependency_map_kit as _; // studio-dependency-map: a project's map read from its own repositories
use gears_matcher_kit as _; // the Gears matcher kit's Studio side: the id mapping so far
use gitea_kit as _; // gitea-connector-plugin: the Gitea driver and organizations' Git spaces (ADR-0090)
use ide_kit as _; // studio-theia: the bridge to a session's IDE (its gear behind `theia-bridge`)
use insight_kit as _; // studio-insight: the seam to Constructor Insight
use mna_kit as _; // the M&A due diligence kit's function, mounted on studio-kits (kit runtime)
use org_costs_kit as _; // studio-usage: what model calls and IDE sessions use, and what it costs
use org_reports_kit as _; // studio-reports: report definitions, sources and drawing (ADR-0033)
use project_git_kit as _; // studio-git (the Git remote a desktop session clones from, ADR-0027) and studio-artifact-ingest (the sync into the artifact graph)
use project_lifecycle_kit as _; // the Project lifecycle kit's function, a project's phase, mounted on studio-kits (kit runtime)
use project_product_kit as _; // studio-product: a project's product, its gear repository, and the Gearbox engine
use project_specs_kit as _; // studio-spec-quality (the spec-quality detectors behind Studio's key) and studio-documents (a project's documents and their types)
use spec_graph_kit as _; // studio-spec-graph: a project's spec graph through the external spec-graph service
use spec_mapping_kit as _; // studio-spec-mapping: from a project's specification to the gears that build it
use vendor_code_kit as _; // studio-vendor-code: the vendor's snapshot in a company's repository
// Every kit crate Cargo.toml depends on, the ones above and any taken as a git
// dependency pinned to a tag (#1200): `build.rs` writes one `use` per crate
// (`build/kit_crates.rs`), so adding a kit to the build is one Cargo.toml line.
include!(concat!(env!("OUT_DIR"), "/linked_kits.rs"));

// Dev auth plugins (static tokens; swap for OIDC plugins in production)
use oidc_authn_plugin as _; // real login (config/oidc.yaml profile)
use static_authn_plugin as _;
use static_authz_plugin as _;

// Account Management + its IdP plugins.
// AM also brings its co-located Tenant Resolver plugin (reads tenant_closure).
use account_management as _;
// Two IdP plugins are linked; AM selects one per config via `idp.vendor` + each
// plugin's own `enabled` flag:
//   - static_idp_plugin  (vendor "cf")      — dev echo IdP for Keycloak-less
//     profiles (dev.yaml SQLite, postgres.yaml). Registers by default even
//     without a config block; harmless where "keycloak" is selected.
//   - keycloak_idp_plugin (vendor "keycloak") — the official
//     cf-gears-keycloak-idp-plugin; real user provisioning against Keycloak.
//     ACTIVE in docker/oidc/k8s; set `keycloak-idp-plugin.config.enabled: false`
//     in profiles that must NOT reach a Keycloak. See docs/keycloak-idp-migration.md.
use keycloak_idp_plugin as _;
use static_idp_plugin as _;

// Feature gears: per-user settings, file storage, credstore.
use credstore as _;
use file_storage as _;
use simple_user_settings as _;
use static_credstore_plugin as _;

// Workspace AI chat (mini-chat + oagw LLM egress). Behind the `llm` feature:
// oagw's post_init provisions its upstream under the root tenant, which does
// not exist on a fresh database until account-management's run-phase saga
// seeds it — so with oagw present the first boot deadlocks. Off in the k8s
// release image because of that deadlock; Studio's own provider calls go
// through studio-llm-proxy, which is always linked (ADR-0039). mini_chat also brings its
// in-crate static model-policy + audit plugins.
#[cfg(feature = "llm")]
use api_egress as _;
#[cfg(feature = "llm")]
use mini_chat as _;

// Knowledge graph: typed multi-tenant nodes and edges, bounded traversal and
// hybrid retrieval (cf-gears-graph-storage). Behind the `graph` feature: the
// gear runs only against PostgreSQL 19 with pgvector, and its migrations run
// during boot, so a deployment without that server must not link it.
#[cfg(feature = "graph")]
use graph_storage as _;

#[cfg(feature = "github-mirror")]
use github_mirror as _;

// How `build.rs` finds the kit crates, tested here (it runs no tests itself).
#[cfg(test)]
#[path = "../build/kit_crates.rs"]
mod kit_crates;
