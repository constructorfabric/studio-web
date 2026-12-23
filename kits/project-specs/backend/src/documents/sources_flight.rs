//! One read of a project's sources shared by the requests that want it at
//! once, and kept for a few seconds after (#1041).
//!
//! The Project domain model screen opens with some eight concurrent reads
//! (the model, its work, requirements, glossary, build estimate, reviews…),
//! and each of them read the project's bindings, documents, uploads and
//! checkout from the start. After a backend start that was eight cold walks
//! of the same data racing for one small pool. Here the first caller reads;
//! the others wait for its answer and take it.
//!
//! The answer is kept for [`SOURCES_KEPT_FOR`]: long enough to cover one
//! screen's burst, short enough that a write this process does not see (a
//! checkout refreshed by another replica) shows almost at once. Writes this
//! process does see — a sync's bindings, an upload, a Studio document —
//! forget the workspace's entries straight away ([`FlightCache::forget`]).
//! An error is never kept: the next caller reads again.
//!
//! The cache itself ([`crate::flight_cache`]) knows nothing of sources; the
//! project domain model's state is kept the same way.

pub use crate::flight_cache::FlightCache;

/// How long a project's sources answer other requests after one read them.
pub const SOURCES_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(10);
