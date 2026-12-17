//! What another gear uses of the artifact graph: the scrubbing every graph
//! write needs. The sync's identity reaches the PDP through its port
//! (`studio_authz_plugin::MirrorSyncSubject`), not from here.
//!
//! The scrubbing (`graph_backend::without_nul`) was the reports gear's to
//! use; the Reports kit's crate keeps its own copy.
