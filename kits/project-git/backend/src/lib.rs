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
//!
//! Its other gear, studio-artifact-ingest ([`artifact_ingest`]), is the sync
//! of a project's repositories into the artifact graph. It reads the source
//! hosts through `git_host::SourceHosts` and answers the other gears through
//! the artifacts port (`studio_kit_ports::artifacts`).

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// Its gears' sections in the deployment profiles Studio ships, which name no
// kit (`kits/<slug>/config/<profile>.yaml`), laid under the profile when the
// backend loads it (`studio_kit_ports::composition::KitConfig`).
inventory::submit! {
    studio_kit_ports::composition::KitConfig {
        kit: "project-git",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
            ("stand-product", include_str!("../../config/stand-product.yaml")),
        ],
    }
}

// What an IDE session calls of this kit's gears through its `/studio-api`
// bridge where the edition guarantees closed session egress (#1330): the
// project's artifact graph the IDE shows, and its sources. Reads only.
inventory::submit! {
    studio_kit_ports::session_api::SessionApiRoutes {
        kit: Some("project-git"),
        routes: &[
            "GET /studio-artifact-ingest/v1/nodes",
            "GET /studio-artifact-ingest/v1/edges",
            "GET /studio-git/v1/sources",
        ],
    }
}

pub mod artifact_ingest;
mod creation_steps; // the `repository` step of a project's creation (ADR-0079 §4)
pub mod gear;
pub mod outcome;
pub mod refresh;
pub mod rest;
pub mod sources;
mod sync_ports; // the sync's part in the core's neutral ports: a Git space's event, Search, People

// The github-mirror gear the sync reads GitHub through, linked with the
// `github-mirror` feature (the Studio backend forwards its own).
#[cfg(feature = "github-mirror")]
use github_mirror as _;

mod flight_cache; // single-flight reads under a key, kept a few seconds
mod graph_error; // a graph-storage refusal, said in words
mod idempotency; // the `Idempotency-Key` header, as the routes document it
mod pg_text; // text PostgreSQL takes: no NUL
mod plural; // "1 file", "2 files"
#[cfg(all(test, feature = "test-support"))]
mod test_pg; // a throwaway PostgreSQL for the index tests

/// This test binary's voucher, for the core's proofs its fakes make: taken
/// once, here only (`studio_kit_ports::reach::Voucher`).
#[cfg(test)]
pub(crate) fn test_voucher() -> &'static studio_kit_ports::reach::Voucher {
    static V: std::sync::OnceLock<&'static studio_kit_ports::reach::Voucher> =
        std::sync::OnceLock::new();
    V.get_or_init(|| {
        studio_kit_ports::reach::Voucher::take().expect("nothing else in this binary takes it")
    })
}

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

/// The kit gears this crate registers (ADR-0079 §7): the gears the core's
/// composition switch starts and stops with the kit, held here, beside their
/// registrations, rather than in a list of every kit's in the core.
#[cfg(test)]
mod kit_gears_tests {
    #[test]
    fn the_crate_registers_its_kit_gears() {
        let mut registered: Vec<(&str, &str)> =
            inventory::iter::<studio_kit_ports::composition::KitGear>
                .into_iter()
                .map(|g| (g.gear, g.kit))
                .collect();
        registered.sort_unstable();
        assert_eq!(
            registered,
            [
                ("studio-artifact-ingest", "project-git"),
                ("studio-git", "project-git")
            ]
        );
    }
}

/// What ADR-0071 §6 gives this kit, held to its own `kit.json`: the types
/// and tools its gears' claims name.
#[cfg(test)]
mod adr_claims_tests {
    #[test]
    fn the_kit_json_claims_what_the_adr_gives_the_kit() {
        let kit: serde_json::Value =
            serde_json::from_str(include_str!("../../kit.json")).expect("the kit.json reads");
        let claimed = |key: &str| -> Vec<String> {
            kit["gears"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g[key].as_array().into_iter().flatten())
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let types = claimed("types");
        for t in ["work-item", "comment"] {
            assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
        }
    }
}
