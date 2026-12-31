//! studio-mcp: Studio's functions as MCP tools, for the agent a developer
//! already works in (Claude Code, Codex, Cursor).
//!
//! One route, `POST /studio-mcp/v1/messages`, speaks MCP's Streamable HTTP
//! transport in its simplest form: every request is answered with one JSON
//! body, and there is no stream to open (`GET` answers 405, which the
//! transport allows).
//!
//! **Sign-in** is MCP's authorization: the route checks the bearer token
//! itself, through the same resolver as the gateway, so that a request without
//! one is answered 401 with a `WWW-Authenticate` challenge naming this
//! resource's metadata (RFC 9728, `GET /studio-mcp/v1/oauth-protected-resource`).
//! The metadata names Studio's Keycloak realm, where the agent signs its person
//! in. The gateway's own 401 carries no such challenge, which is why the route
//! is not left to it.
//!
//! The tools are not written here. The gear that owns the routes a tool uses
//! declares it beside them, in its own `mcp.rs`, so a feature and its tool land
//! in one PR, and an owner changing a route sees the tool that calls it.
//! The gear also registers them, as an [`sdk::ToolSet`] submitted in its own
//! module: this is the core's MCP port (ADR-0079), and studio-mcp names no
//! gear. [`tools`] collects what gears registered, in their `order`.
//!
//! A tool reaches Studio through the REST API, as its caller ([`sdk::Api`]):
//! MCP adds a way in and no rights. Why that, and not in-process calls, is in
//! `sdk`'s docs; how to use the server is `docs/mcp.md`.

mod answer_audit; // every answer the safe-answers check sees, in the audit
mod protocol;
mod rest;
mod safe_answers;
pub mod sdk;
mod session_agent; // a session agent's calls: only its policy's tools (#1303)

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use authn_resolver_sdk::AuthNResolverClient;
use axum::Router;
use serde::Deserialize;
use toolkit::api::OpenApiRegistry;
use toolkit::contracts::RestApiCapability;
use toolkit::{Gear, GearCtx};

/// Every tool the server offers, in the order `tools/list` gives them.
pub fn tools() -> Vec<sdk::Tool> {
    tools_by_gear().into_iter().map(|(_, tool)| tool).collect()
}

/// Every tool the server offers with the gear that serves it, in the order
/// `tools/list` gives them: what a component's page lists under the gear,
/// and what the kits' claims test holds to the claims.
pub fn tools_by_gear() -> Vec<(&'static str, sdk::Tool)> {
    // A switched-off kit brings no tool (ADR-0079 §5): neither its gear's
    // sets nor a tool another gear serves for it.
    let claims = crate::kit_registry::port::Claims::builtin();
    let mut sets: Vec<&sdk::ToolSet> = inventory::iter::<sdk::ToolSet>
        .into_iter()
        .filter(|set| crate::composition::contributes(set.gear))
        .collect();
    sets.sort_by_key(|set| set.order);
    sets.into_iter()
        .flat_map(|set| (set.tools)().into_iter().map(move |tool| (set.gear, tool)))
        .filter(|(_, tool)| {
            claims
                .tool_claim(tool.name)
                .is_none_or(|c| crate::composition::kit_on(&c.kit))
        })
        .collect()
}

/// This backend's REST API as the caller of a request: the MCP port's
/// (`studio_kit_ports::mcp::api_as`), which this gear fills when it starts.
pub use studio_kit_ports::mcp::api_as;

/// `gears.studio-mcp.config`. Every setting has a default that works in every
/// profile, and the ones a deployment differs on also read a variable.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    /// Where the tools send their requests: this backend's own gateway, with
    /// its prefix. The variable named by `api_url_env` wins.
    pub api_url: String,
    pub api_url_env: String,
    /// The issuer agents sign in at, named in the resource metadata. The
    /// variable named by `authorization_server_env` wins; the default variable
    /// is the one the OIDC plugin already trusts.
    pub authorization_server: String,
    pub authorization_server_env: String,
    /// How the endpoint is reached from outside (`https://host/cf`), for the
    /// metadata and the challenge. Empty: read from the request's forwarded
    /// host and scheme.
    pub public_url: String,
    pub public_url_env: String,
    /// Calls of a tool one person may make in an hour, by the tool's name
    /// (`0` for no limit), in place of the number the gear that serves the
    /// tool registered (`sdk::ToolLimit`). Only a tool with a registered
    /// limit counts its calls; a name no gear registers is logged and left.
    pub tool_calls_per_hour: BTreeMap<String, u32>,
    /// Safe answers in the glasshouse edition (`safe_answers.rs`): `enforce`
    /// (the default: what may not leave is taken out), `count` (a trial: log
    /// what would be taken out, change nothing) or `off`. Other editions
    /// ignore it. The variable named by `safe_answers_env` wins.
    pub safe_answers: String,
    pub safe_answers_env: String,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            // The gateway as every profile binds it (port 8090, prefix `/cf`).
            api_url: "http://127.0.0.1:8090/cf".to_owned(),
            api_url_env: "STUDIO_MCP_API_URL".to_owned(),
            authorization_server: String::new(),
            authorization_server_env: "STUDIO_OIDC_ISSUER".to_owned(),
            public_url: String::new(),
            public_url_env: "STUDIO_MCP_PUBLIC_URL".to_owned(),
            tool_calls_per_hour: BTreeMap::new(),
            safe_answers: "enforce".to_owned(),
            safe_answers_env: "STUDIO_MCP_SAFE_ANSWERS".to_owned(),
        }
    }
}

/// The variable when it is set and not blank, the configured value otherwise,
/// without a trailing slash.
fn resolve(value: &str, env: &str) -> String {
    std::env::var(env)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| value.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

impl McpConfig {
    fn resolve_api_url(&self) -> String {
        resolve(&self.api_url, &self.api_url_env)
    }

    /// Each tool's limit as the linked gears register it (`sdk::ToolLimit`),
    /// with this deployment's number where it sets one.
    fn tool_limits(&self) -> Vec<(&'static str, u32)> {
        let registered: Vec<&sdk::ToolLimit> = sdk::tool_limits().collect();
        for name in self.tool_calls_per_hour.keys() {
            if !registered.iter().any(|l| l.tool == name) {
                tracing::warn!(
                    tool = %name,
                    "studio-mcp: no linked gear limits this tool; its tool_calls_per_hour is not used"
                );
            }
        }
        registered
            .into_iter()
            .map(|l| {
                let per_hour = self.tool_calls_per_hour.get(l.tool).copied();
                (l.tool, per_hour.unwrap_or(l.per_hour))
            })
            .collect()
    }
}

/// What the routes need.
pub(crate) struct McpState {
    pub tools: Vec<sdk::Tool>,
    pub client: reqwest::Client,
    pub api_url: String,
    /// The issuer, or empty when none is known: the metadata then names none
    /// and an agent can only be given a token by hand.
    pub authorization_server: String,
    /// Empty: taken from each request.
    pub public_url: String,
    pub authn: Arc<dyn AuthNResolverClient>,
    pub limits: Arc<sdk::Limits>,
    /// Where studio-kits answers whether a tool's kit applies (ADR-0071 §4).
    pub hub: Arc<toolkit::client_hub::ClientHub>,
    /// Safe answers' mode, used only in the glasshouse edition.
    pub safe_answers: safe_answers::Mode,
}

#[toolkit::gear(
    name = "studio-mcp",
    deps = [authn_resolver],
    capabilities = [rest]
)]
#[derive(Default)]
pub struct McpGear {
    state: OnceLock<Arc<McpState>>,
}

#[async_trait]
impl Gear for McpGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        let cfg: McpConfig = ctx.config_or_default()?;
        // Without the resolver nobody can be signed in, so the gear fails the
        // boot rather than answering 500s.
        let authn = ctx.client_hub().get::<dyn AuthNResolverClient>()?;
        // A tool waits on a spec check for minutes, but each request it makes
        // is a short read or a submit.
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(120))
            .build()?;
        let state = Arc::new(McpState {
            tools: tools(),
            client,
            api_url: cfg.resolve_api_url(),
            authorization_server: resolve(&cfg.authorization_server, &cfg.authorization_server_env),
            public_url: resolve(&cfg.public_url, &cfg.public_url_env),
            authn,
            limits: Arc::new(sdk::Limits::new(cfg.tool_limits())),
            hub: ctx.client_hub(),
            safe_answers: safe_answers::Mode::parse(&resolve(
                &cfg.safe_answers,
                &cfg.safe_answers_env,
            )),
        });
        studio_kit_ports::mcp::set_self_api(state.client.clone(), state.api_url.clone());
        tracing::info!(
            api_url = %state.api_url,
            authorization_server = %state.authorization_server,
            tools = state.tools.len(),
            safe_answers = ?state.safe_answers,
            "studio-mcp: serving"
        );
        self.state
            .set(state)
            .map_err(|_| anyhow::anyhow!("studio-mcp gear already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl RestApiCapability for McpGear {
    fn register_rest(
        &self,
        _ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        let state = self
            .state
            .get()
            .ok_or_else(|| anyhow::anyhow!("studio-mcp not initialized"))?
            .clone();
        Ok(studio_kit_ports::gate::gate_api(rest::register_routes(
            router, openapi, state,
        )))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    #[test]
    fn every_tool_has_a_unique_name_a_description_and_an_object_schema() {
        let all = tools();
        assert!(!all.is_empty());
        let mut names = BTreeSet::new();
        for t in &all {
            assert!(names.insert(t.name), "two tools are called {}", t.name);
            assert!(
                t.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{} is not snake case",
                t.name
            );
            assert!(t.description.len() > 40, "{} says too little", t.name);
            assert_eq!((t.input_schema)()["type"], "object", "{}", t.name);
            // A change to what Studio holds is new enough to be allowed to move.
            if t.effect != sdk::Effect::Read {
                assert!(
                    t.experimental,
                    "{} writes and is not marked experimental",
                    t.name
                );
            }
        }
    }

    #[test]
    fn every_required_argument_is_a_declared_property() {
        for t in tools() {
            let schema = (t.input_schema)();
            let properties = schema["properties"]
                .as_object()
                .unwrap_or_else(|| panic!("{} has no properties", t.name));
            for name in schema["required"].as_array().into_iter().flatten() {
                let name = name.as_str().unwrap_or_default();
                assert!(
                    properties.contains_key(name),
                    "{} requires `{name}`, which it does not declare",
                    t.name
                );
            }
            for (name, p) in properties {
                assert!(p.is_object(), "{}: `{name}` is not a schema", t.name);
            }
        }
    }

    /// `tools/list` is the core's tools in the order `tools_order.txt` gives
    /// them, and each kit's set where its registration's `order` puts it
    /// (ADR-0079). The core's file names no kit's tool: a kit's tools are the
    /// ones its `kit.json` claims of the gear that serves them
    /// (`gears[].mcp_tools`), each served by that gear, and every one it
    /// claims of a linked gear served. A new core tool adds its line here; a
    /// kit's adds its claim to the kit's `kit.json`.
    #[test]
    fn tools_list_keeps_its_order_and_gears() {
        // A gear's tools exist only where the gear is linked: a kit's crate
        // may compile one only under its own feature.
        let registry = toolkit::GearRegistry::discover_and_build().unwrap();
        let linked: BTreeSet<&str> = registry.gears().iter().map(|e| e.name()).collect();
        let claims = crate::kit_registry::port::Claims::builtin();
        let served: Vec<(&str, &str)> = tools_by_gear()
            .iter()
            .map(|(gear, tool)| (*gear, tool.name))
            .collect();

        let core: Vec<(&str, &str)> = served
            .iter()
            .copied()
            .filter(|(_, tool)| claims.tool_claim(tool).is_none())
            .collect();
        let expected: Vec<(&str, &str)> = include_str!("tools_order.txt")
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|line| line.split_once(' ').expect("a gear and a tool"))
            .filter(|(gear, _)| linked.contains(gear))
            .collect();
        assert_eq!(core, expected, "the core's tools, in tools/list's order");

        // Each kit's, by kit and gear: what it serves is what it claims.
        let mut by_kit: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
        for (gear, tool) in &served {
            let Some(claim) = claims.tool_claim(tool) else {
                continue;
            };
            assert_eq!(
                claim.gear, *gear,
                "`{}` claims `{tool}` of `{}`, and `{gear}` serves it",
                claim.kit, claim.gear
            );
            by_kit
                .entry((claim.kit.as_str(), *gear))
                .or_default()
                .insert(*tool);
        }
        for kit in crate::kit_registry::builtin_manifests_ref() {
            for claim in &kit.gears {
                if claim.mcp_tools.is_empty() || !linked.contains(claim.gear.as_str()) {
                    continue;
                }
                let declared: BTreeSet<&str> = claim.mcp_tools.iter().map(String::as_str).collect();
                let tools = by_kit
                    .remove(&(kit.slug.as_str(), claim.gear.as_str()))
                    .unwrap_or_default();
                assert_eq!(
                    tools, declared,
                    "`{}`'s tools on `{}` are not the ones its kit.json claims",
                    kit.slug, claim.gear
                );
            }
        }
        assert!(
            by_kit.is_empty(),
            "tools served for a kit whose linked gear claims none: {by_kit:?}"
        );
    }

    #[test]
    fn no_two_tool_sets_share_an_order() {
        let mut orders = BTreeSet::new();
        for set in inventory::iter::<sdk::ToolSet> {
            assert!(
                orders.insert(set.order),
                "{} takes order {}, which another set has",
                set.gear,
                set.order
            );
        }
    }

    /// The core's steps of the pipeline an agent runs through MCP alone: a
    /// project's sources and the connections they are read through. Each
    /// kit's tests hold its own steps, and the order test above holds every
    /// tool a kit claims to be served.
    #[test]
    fn every_pipeline_step_has_its_tools() {
        let names: BTreeSet<&str> = tools().iter().map(|t| t.name).collect();
        for step in [
            "project_sources",
            "project_sources_set",
            "project_connections",
        ] {
            assert!(names.contains(step), "no tool {step}");
        }
    }

    /// The inbox is read and marked here; a kit's rows are acted on with the
    /// kit's own tools, which its tests hold.
    #[test]
    fn the_inbox_can_be_read_and_acted_on() {
        let names: BTreeSet<&str> = tools().iter().map(|t| t.name).collect();
        for tool in ["inbox", "inbox_mark", "task_run"] {
            assert!(names.contains(tool), "no tool {tool}");
        }
    }

    inventory::submit! {
        sdk::ToolLimit { tool: "fx_limited", per_hour: 7 }
    }

    #[test]
    fn a_tools_limit_is_its_gears_unless_the_deployment_sets_another() {
        let registered = McpConfig::default().tool_limits();
        assert!(registered.contains(&("fx_limited", 7)), "{registered:?}");
        let cfg = McpConfig {
            tool_calls_per_hour: BTreeMap::from([
                ("fx_limited".to_owned(), 2),
                ("fx_nobody_limits".to_owned(), 1),
            ]),
            ..McpConfig::default()
        };
        let set = cfg.tool_limits();
        assert!(set.contains(&("fx_limited", 2)), "{set:?}");
        assert!(!set.iter().any(|(tool, _)| *tool == "fx_nobody_limits"));
    }

    #[test]
    fn the_api_url_comes_from_the_variable_when_it_is_set() {
        let cfg = McpConfig {
            api_url_env: "STUDIO_MCP_API_URL_TEST".to_owned(),
            ..McpConfig::default()
        };
        assert!(cfg.tool_calls_per_hour.is_empty());
        assert_eq!(cfg.authorization_server_env, "STUDIO_OIDC_ISSUER");
        assert_eq!(cfg.resolve_api_url(), "http://127.0.0.1:8090/cf");
        let from_env =
            crate::test_env::with_var("STUDIO_MCP_API_URL_TEST", "http://backend:9000/cf/", || {
                cfg.resolve_api_url()
            });
        assert_eq!(from_env, "http://backend:9000/cf");
    }
}
