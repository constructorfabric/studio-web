//! studio-git — the Git remote a desktop session clones from (ADR-0027 §3).
//!
//! A desktop session must not hold a source host's token, so its clones do not
//! point at the source host. They point here: a Git smart-HTTP proxy that
//! authenticates the member's own Studio token, finds the repository in the
//! workspace's settings under that member's identity, reads the repository's
//! token from credstore, and attaches it on the way upstream. It is
//! `studio-llm-proxy`'s pattern applied to Git — the member holds an identity,
//! the server holds the key.
//!
//! Git speaks Basic authentication, and the api-gateway reads only Bearer, so
//! the three protocol routes are `.anonymous().exposed()` and this gear
//! authenticates them itself through the AuthN resolver — the same resolver the
//! gateway uses, so a token that the portal accepts is accepted here and one it
//! refuses is refused here.
//!
//! A push that goes through also moves the server's copy (ADR-0027 phase 2):
//! each project source it went to gets the `artifact.ingest` run the portal's
//! Re-sync would queue. See [`refresh`].

//!
//! The Project Git kit's crate (`kits/project-git/backend/`, ADR-0079 §7,
//! #1201): it names the core only through `studio_kit_ports` -- the project's
//! sources, connections and checkout through `git::ProjectRemotes`, how a
//! clone went through `clones::CloneOutcomes`, the re-sync through the task
//! queue, and whoever looks again after a push through `git::PushListener`.
//! The sync itself (artifact-ingest) is still the core crate's module.

pub mod gear;
pub mod ingest;
pub mod outcome;
pub mod refresh;
pub mod rest;
pub mod sources;

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (ADR-0079 §5), and the core lists no
// kit's domain.
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-git",
        kit: "project-git",
    }
}
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-git") }
