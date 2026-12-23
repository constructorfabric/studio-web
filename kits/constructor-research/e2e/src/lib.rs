//! Studio's Research client (the delivery kit's) against the Research
//! emulator (the Constructor Research kit's), signed in through the
//! connector-driver port's OAuth client: a test of the two kits together,
//! in a crate of its own because neither kit's crate depends on the other's
//! (ADR-0079). See `Cargo.toml`.

#[cfg(test)]
mod emulator_tests;
