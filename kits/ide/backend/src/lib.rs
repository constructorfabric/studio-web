//! studio-theia — backend-to-backend bridge to the per-session Theia node
//! backend (ADR-0022). Publishes [`sdk::TheiaControlClientV1`] for
//! studio→Theia control calls and mounts the Theia→studio event ingress.
//!
//! Phase 2: endpoint discovery resolves through [`discovery::StudioSessionResolver`]
//! (studio-session control endpoint + per-session S2S token); the event ingress
//! authenticates and republishes onto `studio-events`. Dormant
//! unless `studio-theia.enabled = true`. See
//! `docs/adr/0022-theia-backend-bridge.md` and
//! `docs/theia-bridge-contract-v1.md`.
//!
//! The IDE kit's crate (`kits/ide/backend/`, ADR-0079 §7, #1201): it names
//! the core only through `studio_kit_ports`. It owns the features
//! `theia-bridge` and `theia-event-broker`, which the Studio backend forwards
//! under the same names. The gear's code is compiled with `theia-bridge`; the
//! IDE runtimes a session runs (`runtimes`, ADR-0080) and the kit's
//! registrations below always are.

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
        kit: "ide",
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

// What an IDE session calls of this kit's gear through its `/studio-api`
// bridge where the edition guarantees closed session egress (#1330): the
// IDE's events for the organization's audit, the OpenCode guard's refusals
// and tool calls (relayed by the session's Theia node), and the reviewed
// downloads the IDE asks for and fetches. Uploads go through the IDE proxy,
// not this bridge.
inventory::submit! {
    studio_kit_ports::session_api::SessionApiRoutes {
        kit: Some("ide"),
        routes: &[
            "POST /studio-theia/v1/events",
            "POST /studio-theia/v1/agent-refusals",
            "POST /studio-theia/v1/agent-tool-calls",
            // Reviewed downloads (#1305): ask, list the approved, fetch one.
            "POST /studio-theia/v1/transfers/downloads",
            "GET /studio-theia/v1/transfers/downloads",
            "GET /studio-theia/v1/transfers/downloads/{download_id}/content",
        ],
    }
}

/// An organization's narrowing of the IDE boundary policy (#1146).
#[cfg(feature = "theia-bridge")]
pub mod boundary;
#[cfg(feature = "theia-bridge")]
pub mod commands;
#[cfg(feature = "theia-bridge")]
pub mod config;
#[cfg(feature = "theia-bridge")]
pub mod control_client;
#[cfg(feature = "theia-bridge")]
pub mod discovery;
#[cfg(feature = "theia-bridge")]
pub mod gear;
#[cfg(feature = "theia-bridge")]
pub mod ide_bridge;
pub mod kinds;
#[cfg(feature = "theia-bridge")]
pub mod mcp;
#[cfg(feature = "theia-bridge")]
pub mod rest;
mod runtimes;
#[cfg(feature = "theia-bridge")]
pub mod sdk;
#[cfg(feature = "theia-bridge")]
pub mod service;
#[cfg(feature = "theia-bridge")]
pub mod sink;
/// The limits of reviewed downloads: the installation's, an organization's.
#[cfg(feature = "theia-bridge")]
pub mod transfer_limits;
/// What a reviewer may read of a pending download.
#[cfg(feature = "theia-bridge")]
pub mod transfer_previews;
/// Reviewed downloads out of an IDE session (#1305).
#[cfg(feature = "theia-bridge")]
pub mod transfers;

// The coding agent in a project's IDE session, for an agent outside Studio
// (ADR-0082). Only where the bridge is linked: there is no agent to reach
// without it.
#[cfg(feature = "theia-bridge")]
inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-theia",
        order: 150,
        tools: mcp::tools,
    }
}

// Questions one person may ask an IDE session's agent in an hour (ADR-0082);
// the deployment may set another number (`gears.studio-mcp.config.
// tool_calls_per_hour`).
#[cfg(feature = "theia-bridge")]
inventory::submit! {
    studio_kit_ports::mcp::ToolLimit {
        tool: mcp::ASK,
        per_hour: 30,
    }
}

// studio-theia registers the core's IDE bridge when it is wired, and the core
// asks whether a gear that does is linked before it looks on the hub.
#[cfg(feature = "theia-bridge")]
inventory::submit! { studio_kit_ports::ide::IdeBridgeGear { gear: "studio-theia" } }

// The features this crate was built with, as the build's description lists
// them (`theia-bridge`, `theia-event-broker`).
#[cfg(feature = "theia-bridge")]
inventory::submit! { studio_kit_ports::composition::LinkedFeature("theia-bridge") }
#[cfg(feature = "theia-event-broker")]
inventory::submit! { studio_kit_ports::composition::LinkedFeature("theia-event-broker") }

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (`studio_kit_ports::composition`, ADR-0079
// §5), and the core lists no kit's domain.
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-theia",
        kit: "ide",
    }
}
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-theia") }

// Comment threads waiting on someone are answered in the IDE, on the text each
// is about: the status signal opens the IDE's tab while this kit runs.
inventory::submit! {
    studio_kit_ports::project::ProjectKitParts {
        kit: "ide",
        steps: &[],
        signals: &[],
        stages: &[],
        opens: &[("threads-me", "ide")],
        words: None,
    }
}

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
        assert_eq!(registered, [("studio-theia", "ide")]);
    }
}
