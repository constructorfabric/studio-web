//! Shared admission protocol for the delivery and sessions gears.
pub use studio_kit_ports::admission::*;

#[cfg(test)]
#[path = "admission_tests.rs"]
mod tests;
