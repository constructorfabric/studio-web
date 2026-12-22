//! Which kit crates the binary links, and the order the kit library lists
//! them in, from this crate's `Cargo.toml` (`build/kit_crates.rs`), written
//! to `linked_kits.rs`, which `src/main.rs` includes.

use std::env;
use std::fs;
use std::path::Path;

#[path = "build/kit_crates.rs"]
#[allow(dead_code)]
mod kit_crates;

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let out_dir = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(
        Path::new(&out_dir).join("linked_kits.rs"),
        kit_crates::linked_kits_of(
            Path::new(&manifest_dir),
            "dependencies",
            "cf_studio_backend::LibraryOrder",
        ),
    )
    .expect("write linked_kits.rs");
}
