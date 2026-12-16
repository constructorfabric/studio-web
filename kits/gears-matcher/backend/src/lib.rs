//! The gears-matcher on the Studio side (ADR-0076, `docs/design/studio-gears-matcher.md`).
//!
//! Only the id mapping is here so far; the client of the service and the pilot records are later
//! pull requests.
//!
//! A crate of its own (#1201), as the other kits' backends are: it names the core only through
//! `studio_kit_ports`, and so far needs nothing of it. The gear-match routes, tools and Inbox
//! source the Gears matcher kit (`kits/gears-matcher/kit.json`) claims are studio-product's.

pub mod mapping;

#[cfg(test)]
mod tests;
