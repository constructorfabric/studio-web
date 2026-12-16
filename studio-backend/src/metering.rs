//! Cost metering: what Studio meters, in its own words, and the port a use is
//! recorded through (issue #781, ADR-0079 §4 "Cost metering"). The port is
//! `studio_kit_ports::metering`, so a kit's own crate meters through it too;
//! the core re-exports it here, where its gears have always named it.

pub use studio_kit_ports::metering::*;

#[cfg(test)]
#[path = "metering_tests.rs"]
mod tests;
