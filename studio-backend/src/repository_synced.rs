//! Who is told that a repository's sync has finished: the synced port
//! (`studio_kit_ports::synced`), moved there when the sync moved into the
//! Project Git kit's crate (#1201); re-exported where the core's observers
//! always named it.

pub use studio_kit_ports::synced::{RepositorySynced, SyncedRepository, on_repository_synced};
