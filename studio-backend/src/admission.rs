//! Organization limits: the admission port (ADR-0085 §8). The port is
//! `studio_kit_ports::admission`, so the kit that counts limits fills it from
//! its own crate; the core re-exports it here, where its creating gears have
//! always named it. Without a kit filling it, everything is admitted and
//! nothing is counted.

pub use studio_kit_ports::admission::*;
