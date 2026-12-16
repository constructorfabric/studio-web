//! Connectors — the providers Studio talks to, and the credentials it talks
//! with.
//!
//! Three kinds today, and the difference between them is only which of the
//! driver contract's capabilities a driver implements:
//!
//! * **source hosts** (GitLab, GitHub, Bitbucket) — bring repositories into
//!   Studio instead of typing clone URLs;
//! * **model providers** (Anthropic, OpenAI) — the key the IDE agents
//!   authenticate with;
//! * **chat platforms** (Slack, Zulip, Discord) — where Studio delivers
//!   notifications, each with a bot-token and an incoming-webhook variant.
//!
//! Three moving parts, deliberately separated:
//!
//! * **driver** ([`driver::ConnectorDriver`]) — knows one provider's API. Each
//!   driver is a plugin gear ([`plugin`]) that registers a `PluginV1` instance
//!   under `cf.studio.connector.plugin.v1~` and publishes itself as a scoped
//!   ClientHub client. Adding a provider means adding a plugin, not editing
//!   this gear.
//! * **connection** ([`service::Connection`]) — a tenant-scoped record binding
//!   a driver to an installation and a credential. Stored as tenant metadata;
//!   the token lives in credstore, where the sharing mode already expresses
//!   personal / workspace / organization visibility.
//! * **gear** ([`StudioConnectorGear`]) — resolves drivers, owns the catalogue,
//!   serves REST.
//!
//! What this replaces: the portal used to ask for a clone URL, a branch and a
//! `token_ref` per repository, per workspace. Now a connection is configured
//! once and repositories are picked from a list — and because the API returns
//! the credstore reference rather than the token, launching a session with
//! private repos needs no secret handling in the browser at all.

pub(crate) mod assembly_service; // the service an assembly strategy runs on (ADR-0074)
mod bitbucket;
pub(crate) mod clone;
mod discord;
mod driver;
pub(crate) mod gear_repository; // a repository of gears a tier reads (ADR-0046)
pub(crate) mod git_space; // an organization's own place in the installation Git (ADR-0087)
mod gitea; // the installation's own Git (Glasshouse)
mod github;
mod github_write;
mod gitlab;
#[cfg(feature = "graph")]
mod graph_sync;
#[cfg(feature = "graph")]
mod graph_sync_task;
pub(crate) mod gts;
mod kit_git; // the Git-connections port a kit's crate uses (studio_kit_ports::git)
mod mcp;
// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-connector",
        order: 90,
        tools: mcp::tools,
    }
}
inventory::submit! {
    crate::mcp::sdk::ToolSet {
        gear: "studio-connector",
        order: 91,
        tools: git_space::mcp::tools,
    }
}
mod notify;
mod oauth; // a connection signed in to rather than pasted (ADR-0049)
mod ownership;
mod plugin;
#[cfg(test)]
mod provider_form_tests;
mod references; // the one resolver of references (ADR-0047)
mod registry; // an OCI registry products ship through (ADR-0048)
mod repository;
mod research; // where a member's products are built and run (ADR-0049)
mod research_api; // Research's public API, as Studio calls it (ADR-0049 §6)
mod rest;
pub mod sdk;
mod service;
mod slack;
mod url_guard; // the guard every driver's configured address passes
mod zulip;

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use axum::Router;
use credstore_sdk::CredStoreClientV1;
use serde::Deserialize;
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientScope;
use toolkit::{Gear, GearCtx};
use tracing::{info, warn};
use types_registry_sdk::{RegisterResult, TypesRegistryClient};

use driver::ConnectorDriver;
use service::ConnectorService;

// The plugin gears are not named anywhere: `#[toolkit::gear]` submits them to
// the link-time `inventory` registry, so compiling the module is what
// registers them (same as `keycloak_idp_plugin`).

/// Every driver instance id the assembly knows how to look for. Resolution is
/// by GTS id through ClientHub, so an id whose plugin gear is not linked
/// simply yields no driver.
const KNOWN_DRIVERS: [&str; 14] = [
    gts::GITLAB_INSTANCE_ID,
    gts::GITHUB_INSTANCE_ID,
    gts::BITBUCKET_INSTANCE_ID,
    gts::GITEA_INSTANCE_ID,
    gts::SLACK_INSTANCE_ID,
    gts::SLACK_WEBHOOK_INSTANCE_ID,
    gts::ZULIP_INSTANCE_ID,
    gts::ZULIP_WEBHOOK_INSTANCE_ID,
    gts::DISCORD_INSTANCE_ID,
    gts::DISCORD_WEBHOOK_INSTANCE_ID,
    gts::GEAR_REPOSITORY_INSTANCE_ID,
    gts::REGISTRY_INSTANCE_ID,
    gts::RESEARCH_INSTANCE_ID,
    gts::ASSEMBLY_SERVICE_INSTANCE_ID,
];

/// ClientHub key under which the notification sender is published for other
/// gears in this assembly.
///
/// Not a plugin: nothing selects between implementations, so — like
/// `user_profile::IDENTITY_INSTANCE_ID` — this id is the hub's scope key and
/// nothing more. It is not published to the types-registry.
pub const NOTIFY_SENDER_INSTANCE_ID: &str = "cf.studio._.notification_sender.v1~";

/// Message delivery, for gears that queue notifications rather than send them
/// inline (`studio-notify`).
///
/// Deliberately two methods and no catalogue. A consumer may ask whether a
/// connection can deliver, and ask it to deliver — it may not enumerate
/// connections, read credentials, or reach a driver. Everything this trait
/// exposes is something the connector gear would do for an HTTP caller anyway.
#[async_trait]
pub trait NotificationSender: Send + Sync + 'static {
    /// Whether this connection can deliver, and what a delivery to it needs.
    async fn preflight(
        &self,
        ctx: &toolkit_security::SecurityContext,
        tenant: uuid::Uuid,
        connection: uuid::Uuid,
    ) -> anyhow::Result<service::DeliveryPreflight>;

    /// Deliver one message. `ctx` is whatever identity the caller is acting
    /// under — a request's own context inline, or the queue worker's service
    /// identity for a queued delivery.
    async fn deliver(
        &self,
        ctx: &toolkit_security::SecurityContext,
        tenant: uuid::Uuid,
        connection: uuid::Uuid,
        target: Option<&str>,
        message: &driver::NotifyMessage,
    ) -> anyhow::Result<driver::SentMessage>;
}

#[async_trait]
impl NotificationSender for ConnectorService {
    async fn preflight(
        &self,
        ctx: &toolkit_security::SecurityContext,
        tenant: uuid::Uuid,
        connection: uuid::Uuid,
    ) -> anyhow::Result<service::DeliveryPreflight> {
        self.delivery_preflight(ctx, tenant, connection).await
    }

    async fn deliver(
        &self,
        ctx: &toolkit_security::SecurityContext,
        tenant: uuid::Uuid,
        connection: uuid::Uuid,
        target: Option<&str>,
        message: &driver::NotifyMessage,
    ) -> anyhow::Result<driver::SentMessage> {
        self.send_message(ctx, tenant, connection, target, message)
            .await
            .map(|(_, sent)| sent)
    }
}

/// Source-host driver plugin ids (github/gitlab/bitbucket/gitea), for gears that
/// resolve a driver from ClientHub without duplicating the id strings — e.g.
/// `artifact_ingest`. AI providers are excluded: they have no repositories,
/// issues or pull requests.
pub fn source_driver_ids() -> [&'static str; 4] {
    [
        gts::GITHUB_INSTANCE_ID,
        gts::GITLAB_INSTANCE_ID,
        gts::BITBUCKET_INSTANCE_ID,
        gts::GITEA_INSTANCE_ID,
    ]
}

/// studio-connector's section. Its drivers are plugins of its connector
/// point; it takes the ones registered under `vendor`, as a toolkit host
/// selects its plugins (each driver says its own vendor, `constructorfabric`
/// by default), and leaves a driver of another vendor out.
#[derive(Debug, Clone, Deserialize)]
pub struct ConnectorGearConfig {
    #[serde(default = "default_vendor")]
    pub vendor: String,
    /// Private-network hosts a connection's address may name: a self-hosted
    /// GitLab at `gitlab.corp.internal` or `10.20.0.5`. Exact host names or
    /// IP literals, set by the operator; every other private or internal
    /// address stays refused (`url_guard`). Empty by default. A list, or one
    /// comma-separated string, which is what an environment variable expanded
    /// into the config gives (`STUDIO_CONNECTOR_PRIVATE_HOSTS`, the chart's
    /// `backend.connections.privateHosts`).
    #[serde(default, deserialize_with = "host_list")]
    pub private_hosts: Vec<String>,
}

/// A list of hosts, or one string of them separated by commas or spaces.
fn host_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Hosts {
        List(Vec<String>),
        Text(String),
    }
    let raw = match Option::<Hosts>::deserialize(d)? {
        None => Vec::new(),
        Some(Hosts::List(l)) => l,
        Some(Hosts::Text(t)) => vec![t],
    };
    Ok(raw
        .iter()
        .flat_map(|h| h.split([',', ' ']))
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect())
}

// The default lives in `Default` as a literal, because Gearbox reads a
// host's selected vendor from there and from nowhere else; serde's default
// reads it back.
impl Default for ConnectorGearConfig {
    fn default() -> Self {
        Self {
            vendor: "constructorfabric".into(),
            private_hosts: Vec::new(),
        }
    }
}

fn default_vendor() -> String {
    ConnectorGearConfig::default().vendor
}

#[toolkit::gear(
    name = "studio-connector",
    deps = [types_registry, account_management, credstore],
    capabilities = [rest]
)]
#[derive(Default)]
pub struct StudioConnectorGear {
    service: std::sync::OnceLock<Arc<ConnectorService>>,
    git_spaces: std::sync::OnceLock<Arc<git_space::service::GitSpaceService>>,
}

#[async_trait]
impl Gear for StudioConnectorGear {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Catalog the repository knowledge-graph types. Before the driver loop
        // on purpose: a deployment with no driver still answers reads over a
        // graph an earlier sync wrote, and the catalog must describe those
        // types either way. Idempotent — the same documents every boot.
        let registry = ctx.client_hub().get::<dyn TypesRegistryClient>()?;
        let results = registry.register(gts::catalog_type_schemas()).await?;
        RegisterResult::ensure_all_ok(&results)?;
        info!("studio-connector: knowledge-graph types cataloged");

        let cfg: ConnectorGearConfig = ctx.config_or_default()?;
        url_guard::allow_private_hosts(&cfg.private_hosts);
        if !cfg.private_hosts.is_empty() {
            info!(hosts = ?cfg.private_hosts, "studio-connector: private hosts allowed for connections");
        }
        let mut drivers: Vec<(String, Arc<dyn ConnectorDriver>)> = Vec::new();
        for id in KNOWN_DRIVERS.into_iter().chain(sdk::drivers::slots()) {
            match ctx
                .client_hub()
                .get_scoped::<dyn ConnectorDriver>(&ClientScope::gts_id(id))
            {
                Ok(d) => {
                    // Only the drivers of this host's vendor, as each plugin
                    // published it beside its driver: the types registry does
                    // not serve what was registered during init yet.
                    let vendor = ctx
                        .client_hub()
                        .get_scoped::<driver::DriverRegistration>(&ClientScope::gts_id(id))
                        .ok()
                        .map(|r| r.vendor.clone());
                    if vendor.as_deref() != Some(cfg.vendor.as_str()) {
                        info!(instance_id = %id, vendor = ?vendor, selected = %cfg.vendor,
                              "studio-connector: driver of another vendor left out");
                        continue;
                    }
                    // A plugin that brought several drivers under its one
                    // id (`plugin::register_drivers`): every one of them.
                    let set = ctx
                        .client_hub()
                        .get_scoped::<driver::DriverSet>(&ClientScope::gts_id(id))
                        .map(|set| set.0.clone())
                        .unwrap_or_else(|_| vec![d]);
                    for d in set {
                        info!(instance_id = %id, provider = %d.provider(),
                              "studio-connector: driver resolved");
                        drivers.push((id.to_string(), d));
                    }
                }
                Err(_) => info!(
                    instance_id = %id,
                    "studio-connector: driver not registered — provider unavailable"
                ),
            }
        }
        if drivers.is_empty() {
            // Not fatal: the REST surface answers 503 with the reason, which
            // beats failing a boot over an optional feature. The catalogue of
            // connections is still readable, and `studio-git` reads only that,
            // so a service with no driver is still published for the others.
            warn!(
                "studio-connector: no connector driver plugins registered — \
                 connection APIs will answer 503"
            );
            if let (Ok(am), Ok(credstore)) = (
                ctx.client_hub()
                    .get::<dyn AccountManagementClient>()
                    .map(|am| crate::model_metadata::client_for(ctx, am, gts::MODEL_KINDS)),
                ctx.client_hub().get::<dyn CredStoreClientV1>(),
            ) {
                service::keep_catalogue_reader(Arc::clone(&am));
                let service = ConnectorService::new(am, credstore, drivers);
                ctx.client_hub()
                    .register::<ConnectorService>(Arc::clone(&service));
                ctx.client_hub()
                    .register::<dyn studio_kit_ports::connectors::ModelKeys>(
                        Arc::clone(&service) as _
                    );
                kit_git::publish(&ctx.client_hub(), service);
            }
            return Ok(());
        }

        let am = crate::model_metadata::client_for(
            ctx,
            ctx.client_hub().get::<dyn AccountManagementClient>()?,
            gts::MODEL_KINDS,
        );
        service::keep_catalogue_reader(Arc::clone(&am));
        let credstore = ctx.client_hub().get::<dyn CredStoreClientV1>()?;
        let service = ConnectorService::new(am, credstore, drivers);
        // The one connector service of the process: the other gears hold a
        // `sdk::Connectors` handle and resolve it here when they need it,
        // rather than each building its own from the same parts.
        ctx.client_hub()
            .register::<ConnectorService>(Arc::clone(&service));
        // And as a kit's crate sees it: the Git connections and the model
        // keys, through their ports.
        ctx.client_hub()
            .register::<dyn studio_kit_ports::connectors::ModelKeys>(Arc::clone(&service) as _);
        kit_git::publish(&ctx.client_hub(), Arc::clone(&service));

        // Published in `init` so a consumer resolving it in its own `init` or
        // later cannot lose a race with us. `studio-notify` resolves it lazily
        // per delivery instead, which makes the two gears independent of
        // initialization order altogether — but publishing early costs nothing
        // and keeps the option open.
        // The repository import is a task type now, so it survives a restart,
        // can be cancelled and can be retried. Registered here because the
        // service it needs is built here; the graph client and the alias
        // resolver are resolved per run, inside the handler.
        #[cfg(feature = "graph")]
        crate::tasks::sdk::register(Arc::new(graph_sync_task::GraphSyncTask::new(
            Arc::clone(&service),
            ctx.client_hub(),
        )))?;

        // Git spaces: the platform's installation Git and the organizations'
        // requests for a place in it (ADR-0087); its provisioning is a task.
        let git_spaces = git_space::build(&service, ctx.client_hub())?;
        // And as a kit's crate sees them: a company's space, opened as Studio.
        kit_git::publish_spaces(
            &ctx.client_hub(),
            Arc::clone(&service),
            Arc::clone(&git_spaces),
        );
        let _ = self.git_spaces.set(git_spaces);

        let sender: Arc<dyn NotificationSender> = service.clone();
        ctx.client_hub().register_scoped::<dyn NotificationSender>(
            ClientScope::gts_id(NOTIFY_SENDER_INSTANCE_ID),
            sender,
        );

        self.service
            .set(service)
            .map_err(|_| anyhow::anyhow!("studio-connector gear already initialized"))?;
        Ok(())
    }
}

#[async_trait]
impl toolkit::contracts::RestApiCapability for StudioConnectorGear {
    // `ctx` is read only to resolve the knowledge-graph client.
    #[cfg_attr(not(feature = "graph"), allow(unused_variables))]
    fn register_rest(
        &self,
        ctx: &GearCtx,
        router: Router,
        openapi: &dyn OpenApiRegistry,
    ) -> anyhow::Result<Router> {
        // Resolved here rather than in `init`: the REST phase runs after every
        // gear has initialized, so this does not depend on graph-storage
        // happening to come first in the topological order. A deployment
        // without it keeps the route mounted and answers 503.
        #[cfg(feature = "graph")]
        let graph = rest::GraphSink::new(
            ctx.client_hub()
                .get::<dyn graph_storage_sdk::GraphStorageClientV1>()
                .inspect_err(|_| {
                    warn!("studio-connector: no graph-storage client — imports answer 503");
                })
                .ok(),
            // The hub, not resolved clients: the import runs as a task now and
            // its handler resolves what it needs per run — including the alias
            // resolver, which used to be captured here. What is left on this
            // path is the enqueue and the poll endpoint.
            ctx.client_hub(),
        );
        // Built without the `graph` feature there is no knowledge graph to
        // import into, and the route is not registered at all.
        #[cfg(not(feature = "graph"))]
        let graph = rest::GraphSink;

        // The person resolver, for the personal-connection edit guard. Same
        // reasoning as the alias resolver above and safe in either order:
        // studio-user publishes both in its `init`, which runs before any
        // gear's REST phase. Absent when that gear is inert (no database), in
        // which case the guard compares sign-in methods as it did before.
        let people = rest::People(
            ctx.client_hub()
                .get_scoped::<dyn crate::user_profile::PersonResolver>(&ClientScope::gts_id(
                    crate::user_profile::IDENTITY_INSTANCE_ID,
                ))
                .inspect_err(|_| {
                    warn!(
                        "studio-connector: studio-user person resolver not registered — a \
                         personal connection stays editable only from the sign-in method that \
                         created it"
                    );
                })
                .ok(),
        );

        // Who is a platform administrator, for the `platform_auth` guard
        // (#1094). Published by studio-user in its `init`, like the resolver
        // above. Absent, nobody may turn `platform_auth` on or off.
        let admins = rest::Admins(
            ctx.client_hub()
                .get_scoped::<dyn crate::user_profile::OrganizationReader>(&ClientScope::gts_id(
                    crate::user_profile::IDENTITY_INSTANCE_ID,
                ))
                .inspect_err(|_| {
                    warn!(
                        "studio-connector: studio-user organization reader not registered — \
                         nobody may turn platform_auth on or off"
                    );
                })
                .ok(),
        );

        // The installation Git from the deployment's Secret, at every start
        // (ADR-0087): after every gear's `init`, retried until the catalogue
        // and credstore answer.
        let git_spaces = self.git_spaces.get().cloned();
        if let (Some(service), Some(spaces)) = (self.service.get(), git_spaces.as_ref()) {
            git_space::seed::spawn(Arc::clone(service), Arc::clone(spaces));
        }
        let router = git_space::rest::register_routes(router, openapi, git_spaces);

        Ok(crate::studio_session::gate_api(rest::register_routes(
            router,
            openapi,
            self.service.get().cloned(),
            people,
            admins,
            graph,
        )))
    }
}

#[cfg(test)]
mod vendor_tests {
    use super::*;

    #[test]
    fn the_host_and_its_drivers_default_to_one_vendor() {
        // A driver's own default (connectors/plugins/<provider>/mod.rs) and
        // the host's must agree, or the host takes none of them.
        assert_eq!(ConnectorGearConfig::default().vendor, "constructorfabric");
        let doc = gts::plugin_registration(
            gts::GITHUB_INSTANCE_ID,
            &ConnectorGearConfig::default().vendor,
            100,
        );
        assert_eq!(doc["vendor"], "constructorfabric");
    }

    #[test]
    fn private_hosts_come_as_a_list_or_as_one_string_from_the_environment() {
        let read = |v: serde_json::Value| -> Vec<String> {
            serde_json::from_value::<ConnectorGearConfig>(v)
                .unwrap()
                .private_hosts
        };
        assert_eq!(
            read(serde_json::json!({ "private_hosts": ["gitlab.corp.internal"] })),
            ["gitlab.corp.internal"]
        );
        assert_eq!(
            read(serde_json::json!({ "private_hosts": "gitlab.corp.internal, 10.20.0.5" })),
            ["gitlab.corp.internal", "10.20.0.5"]
        );
        assert!(read(serde_json::json!({ "private_hosts": "" })).is_empty());
        assert!(read(serde_json::json!({ "private_hosts": null })).is_empty());
        assert!(read(serde_json::json!({})).is_empty());
        assert_eq!(read(serde_json::json!({})), Vec::<String>::new());
        assert_eq!(
            serde_json::from_value::<ConnectorGearConfig>(serde_json::json!({}))
                .unwrap()
                .vendor,
            "constructorfabric"
        );
    }
}
