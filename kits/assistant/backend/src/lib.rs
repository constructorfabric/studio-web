//! studio-llm-proxy — Studio's one way out to a model provider, on a person's
//! key.
//!
//! The agents in an IDE session (Claude Code, Codex) and the IDE's built-in
//! chat (Theia AI) reach their providers through this gear, under the Studio
//! gateway (`/studio-llm/v1/*`), authenticated with the member's own Studio
//! token. The call leaves with that member's key — their profile key, else an
//! AI connection they reach ([`keys`]) — so no provider key ever enters the
//! IDE container, and Studio holds none of its own.
//!
//! It is also Studio's one way out to a model provider (ADR-0039): another
//! gear that needs a provider takes [`port::ModelProviders`] from the
//! ClientHub rather than calling one itself.
//!
//! The assistant kit's crate (`kits/assistant/backend/`, ADR-0079 §7,
//! #1201): it names the core only through `studio_kit_ports` -- the
//! model-provider port it fills (`models`), the connector-driver port its
//! drivers and a member's AI connection keys come through (`connectors`), the
//! cost-metering port its calls are recorded through (`metering`), and the
//! installation's device gate on its routes (`gate`).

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
        kit: "assistant",
        profiles: &[
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
        ],
    }
}

// What an IDE session calls of this kit's gear through its `/studio-api`
// bridge where the edition guarantees closed session egress (#1330): its
// agent's model calls on the session's workspace (OpenCode's relay, the
// IDE's chat), and the client configuration and model list the IDE reads.
// Not the keys.
inventory::submit! {
    studio_kit_ports::session_api::SessionApiRoutes {
        kit: Some("assistant"),
        routes: &[
            "POST /studio-llm/v1/workspaces/{workspace_id}/providers/{provider}/{*rest}",
            "GET /studio-llm/v1/workspaces/{workspace_id}/providers/{provider}/{*rest}",
            "POST /studio-llm/v1/workspaces/{workspace_id}/chat/completions",
            "GET /studio-llm/v1/workspaces/{workspace_id}/models",
            "GET /studio-llm/v1/workspaces/{workspace_id}/client-config",
            "POST /studio-llm/v1/providers/{provider}/{*rest}",
            "GET /studio-llm/v1/providers/{provider}/{*rest}",
            "POST /studio-llm/v1/chat/completions",
            "GET /studio-llm/v1/models",
            "GET /studio-llm/v1/providers",
            "GET /studio-llm/v1/client-config",
        ],
    }
}

pub mod config;
/// The model providers' connector drivers, contributed through
/// studio-connector's driver port (ADR-0079).
mod connector_drivers;
pub mod gateway;
#[cfg(test)]
mod gateway_tests;

/// The caller acting in `workspace`, as the core's proof carries it: what a
/// test's workspace check answers. The voucher is this test binary's, taken
/// once (`studio_kit_ports::reach::Voucher`).
#[cfg(test)]
pub(crate) fn test_acting(
    ctx: &toolkit_security::SecurityContext,
    workspace: uuid::Uuid,
) -> toolkit_security::SecurityContext {
    use studio_kit_ports::reach::{Reached, Voucher};
    static V: std::sync::OnceLock<&'static Voucher> = std::sync::OnceLock::new();
    let voucher = V.get_or_init(|| Voucher::take().expect("nothing else in this binary takes it"));
    Reached::vouch(voucher, ctx, workspace)
        .expect("a context in the workspace")
        .acting()
        .clone()
}
/// The installation's OpenAI-compatible gateways, configured as data
/// (`STUDIO_LLM_GATEWAYS`).
pub mod gateways;
pub mod gear;
pub mod guard;
pub mod keys;
pub mod model_audit;
pub mod port;
pub mod providers;
pub mod rest;
pub mod session_models;
pub mod usage_tap;

// One module per plugin gear: `#[toolkit::gear]` aliases its dependencies at
// module scope, so two gears in one module collide (see connectors/plugin.rs).
/// Anthropic — the credential `@theia/ai-claude-code` authenticates with. Its
/// key test goes out through this gear's provider layer.
#[path = "plugins/anthropic/mod.rs"]
mod anthropic_connector_plugin;
/// A model gateway at the installation's hosts, speaking Anthropic's or
/// OpenAI's API ([`gateway`]).
#[path = "plugins/llm_gateway/mod.rs"]
mod llm_gateway_connector_plugin;
/// OpenAI — what `@theia/ai-codex` uses.
#[path = "plugins/openai/mod.rs"]
mod openai_connector_plugin;
/// The installation's own OpenAI-compatible gateways ([`gateways`]), each as
/// an AI connection of provider `<id>`: the proxy's provider of that name, on
/// a key an owner stores once for the organization.
#[path = "plugins/openai_gateway/mod.rs"]
mod openai_gateway_connector_plugin;

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (`studio_kit_ports::composition`,
// ADR-0079 §5), and the core lists no kit's domain.
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "studio-llm-proxy",
        kit: "assistant",
    }
}
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "anthropic-connector-plugin",
        kit: "assistant",
    }
}
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "openai-connector-plugin",
        kit: "assistant",
    }
}
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "llm-gateway-connector-plugin",
        kit: "assistant",
    }
}
inventory::submit! {
    studio_kit_ports::composition::KitGear {
        gear: "openai-gateway-connector-plugin",
        kit: "assistant",
    }
}
inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-llm") }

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
                ("anthropic-connector-plugin", "assistant"),
                ("llm-gateway-connector-plugin", "assistant"),
                ("openai-connector-plugin", "assistant"),
                ("openai-gateway-connector-plugin", "assistant"),
                ("studio-llm-proxy", "assistant")
            ]
        );
    }
}
