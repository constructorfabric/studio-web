//! The `studio-backend` binary: the core (`cf_studio_backend`) and the kits
//! this build links, under the allocator, then the core's command line
//! ([`cf_studio_backend::run_cli`]).
//!
//! This crate is where Studio names its kits; the core names none (ADR-0079).
//! `build.rs` writes, from this crate's `Cargo.toml`
//! (`build/kit_crates.rs`), one `use <kit> as _;` per kit crate, so the linker
//! keeps each and `inventory` collects what it registers (its `kit.json`, its
//! gears), and the order the kit library lists the kits in.
#![allow(unused_imports)]
#![allow(clippy::single_component_path_imports)]

use mimalloc::MiMalloc;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

include!(concat!(env!("OUT_DIR"), "/linked_kits.rs"));

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cf_studio_backend::run_cli().await
}

// How `build.rs` finds the kit crates, tested here (it runs no tests itself).
#[cfg(test)]
#[path = "../build/kit_crates.rs"]
#[allow(dead_code)]
mod kit_crates;
