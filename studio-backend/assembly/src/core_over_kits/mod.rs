//! The core over the kits this binary links: what the core says with them,
//! which the core's own tests cannot see, since they link no kit (ADR-0079;
//! `assembly::core_kit_tests::the_core_tests_link_no_kit` in the core).
//! Unit tests of the binary, so no further test binary links the kits. Each
//! module is named for the core's module it tests, so a filter such as
//! `cargo test api_contract` runs both crates' tests of it.

mod api_contract;
mod claims;
mod connectors;
mod gear_types_snapshot;
mod gts_inventory;
mod kit_registry;
mod mcp;
mod product_gdl;
mod project_create;
mod project_path;
mod repository_kits;
mod rollups;
mod rules;
mod status;
