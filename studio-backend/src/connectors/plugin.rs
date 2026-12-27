//! Connector driver plugins.
//!
//! One gear per provider, mirroring the IdP / authn / authz plugin families:
//! each registers a `PluginV1` instance under the connector contract and
//! publishes its [`ConnectorDriver`] as a scoped ClientHub client keyed by the
//! same GTS instance id. The connector gear resolves drivers by that id, so a
//! provider is present exactly when its plugin gear is linked into the
//! assembly — no registry of hardcoded constructors.
//!
//! ## Why one module, and one directory, per gear
//!
//! `#[toolkit::gear(deps = [...])]` expands to a module-scope `use <dep> as
//! _gear_dep_<dep>;` alias for every declared dependency. Two gears in the
//! same module that both depend on `types_registry` therefore emit the same
//! alias twice and fail to compile (E0252). Each gear gets its own child
//! module; the shared config type and helpers stay here and are reachable as
//! `super::*` because private items are visible to descendant modules. Each
//! child lives in `plugins/<provider>/`, beside the `gear.gdl` that describes
//! it to Gearbox: a description names the one file its gear is declared in.

use std::sync::Arc;

use toolkit::client_hub::ClientScope;
use toolkit::context::GearCtx;
use tracing::{info, warn};
use types_registry_sdk::{RegisterResult, TypesRegistryClient};

use super::driver::{ConnectionAuth, ConnectorDriver};
use super::gts::plugin_registration;

/// Shared registration path: publish the instance document, then expose the
/// driver under the same GTS id.
pub async fn register_driver(
    ctx: &GearCtx,
    instance_id: &str,
    vendor: &str,
    priority: i16,
    driver: Arc<dyn ConnectorDriver>,
) -> anyhow::Result<()> {
    register_drivers(ctx, instance_id, vendor, priority, vec![driver]).await
}

/// [`register_driver`] for a plugin that brings several drivers under its one
/// instance id, each of its own provider -- the providers an installation
/// configures as data, whose number no instance id can know. The first is
/// what the id resolves to alone; studio-connector takes them all
/// ([`super::driver::DriverSet`]). None: nothing is registered.
pub async fn register_drivers(
    ctx: &GearCtx,
    instance_id: &str,
    vendor: &str,
    priority: i16,
    drivers: Vec<Arc<dyn ConnectorDriver>>,
) -> anyhow::Result<()> {
    let Some(driver) = drivers.first().cloned() else {
        return Ok(());
    };
    let registry = ctx.client_hub().get::<dyn TypesRegistryClient>()?;
    let doc = plugin_registration(instance_id, vendor, priority);
    // A profile that does not declare the connector contract (older config,
    // trimmed deployment) must not fail the boot over an optional feature:
    // skip the scoped registration instead, and studio-connector reports the
    // provider as unavailable.
    match registry.register(vec![doc]).await {
        Ok(results) => {
            if let Err(e) = RegisterResult::ensure_all_ok(&results) {
                warn!(
                    instance_id = %instance_id,
                    "connector driver not registered ({e}) — is \
                     cf.studio.connector.plugin.v1~ declared in this profile?"
                );
                return Ok(());
            }
        }
        Err(e) => {
            warn!(instance_id = %instance_id, "connector driver registration failed: {e}");
            return Ok(());
        }
    }
    ctx.client_hub()
        .register_scoped::<dyn ConnectorDriver>(ClientScope::gts_id(instance_id), driver);
    if drivers.len() > 1 {
        ctx.client_hub()
            .register_scoped::<super::driver::DriverSet>(
                ClientScope::gts_id(instance_id),
                Arc::new(super::driver::DriverSet(drivers)),
            );
    }
    // What it registered under, beside it: studio-connector selects drivers
    // by vendor in its own init, before the registry serves what was
    // registered in this one.
    ctx.client_hub()
        .register_scoped::<super::driver::DriverRegistration>(
            ClientScope::gts_id(instance_id),
            Arc::new(super::driver::DriverRegistration {
                vendor: vendor.to_owned(),
                priority,
            }),
        );
    info!(instance_id = %instance_id, vendor = %vendor, priority = priority,
          "connector driver registered");
    Ok(())
}

/* ── A kit's crate's drivers (the connector-driver port) ── */

/// A kit's [`studio_kit_ports::connectors::ProviderDriver`] as one of this
/// gear's drivers: what it says is forwarded, everything else is the
/// driver's default.
pub(crate) struct KitDriver(pub(crate) Arc<dyn studio_kit_ports::connectors::ProviderDriver>);

#[async_trait::async_trait]
impl ConnectorDriver for KitDriver {
    fn provider(&self) -> &'static str {
        self.0.provider()
    }

    fn display_name(&self) -> &'static str {
        self.0.display_name()
    }

    fn icon(&self) -> Option<&'static str> {
        self.0.icon()
    }

    fn default_base_url(&self) -> &'static str {
        self.0.default_base_url()
    }

    fn base_url_rule(&self) -> super::url_guard::HostRule {
        self.0.base_url_rule()
    }

    fn category(&self) -> super::driver::ConnectorCategory {
        self.0.category()
    }

    fn credential_label(&self) -> &'static str {
        self.0.credential_label()
    }

    fn credential_hint(&self) -> &'static str {
        self.0.credential_hint()
    }

    fn token_optional(&self) -> bool {
        self.0.token_optional()
    }

    fn check_options(
        &self,
        base_url: &str,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        self.0.check_options(base_url, options)
    }

    fn form_fields(&self) -> Vec<super::driver::FormField> {
        self.0.form_fields()
    }

    fn holder(&self) -> super::driver::Holder {
        self.0.holder()
    }

    fn holder_fixed(&self) -> bool {
        self.0.holder_fixed()
    }

    fn signs_in(&self) -> bool {
        self.0.signs_in()
    }

    fn takes_pasted_key(&self) -> bool {
        self.0.takes_pasted_key()
    }

    fn check_pasted_key(&self, token: &str) -> anyhow::Result<()> {
        self.0.check_pasted_key(token)
    }

    fn sign_in_url(
        &self,
        state: &str,
        pkce: &super::oauth::Pkce,
        redirect_uri: Option<&str>,
    ) -> anyhow::Result<(String, String)> {
        self.0.sign_in_url(state, pkce, redirect_uri)
    }

    async fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> anyhow::Result<super::oauth::Tokens> {
        self.0.exchange_code(code, verifier, redirect_uri).await
    }

    async fn signed_in(
        &self,
        base_url: &str,
        tokens: super::oauth::Tokens,
    ) -> anyhow::Result<super::driver::SignedIn> {
        self.0.signed_in(base_url, tokens).await
    }

    async fn access_token(&self, stored: &str) -> anyhow::Result<super::driver::AccessToken> {
        self.0.access_token(stored).await
    }

    async fn test(
        &self,
        auth: &super::driver::ConnectionAuth,
    ) -> anyhow::Result<super::driver::DriverIdentity> {
        self.0.test(auth).await
    }

    async fn test_with_options(
        &self,
        auth: &super::driver::ConnectionAuth,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<super::driver::DriverIdentity> {
        self.0.test_with_options(auth, options).await
    }
}

/// How a kit's crate registers its drivers: as this module's own are.
fn register_kit_drivers<'a>(
    ctx: &'a GearCtx,
    instance_id: &'a str,
    vendor: &'a str,
    priority: i16,
    drivers: Vec<Arc<dyn studio_kit_ports::connectors::ProviderDriver>>,
) -> studio_kit_ports::connectors::Registering<'a> {
    let drivers: Vec<Arc<dyn ConnectorDriver>> = drivers
        .into_iter()
        .map(|d| Arc::new(KitDriver(d)) as Arc<dyn ConnectorDriver>)
        .collect();
    Box::pin(register_drivers(
        ctx,
        instance_id,
        vendor,
        priority,
        drivers,
    ))
}

inventory::submit! {
    studio_kit_ports::connectors::DriverRegistrar { register: register_kit_drivers }
}

/* ── A kit's crate's source host (the Git-host driver port) ── */

/// A kit's [`studio_kit_ports::git_host::GitHostDriver`] as one of this
/// gear's source hosts (the Gitea kit's, ADR-0090 §1): what it says is
/// forwarded, everything else is the driver contract's default.
pub(crate) struct KitGitHost(pub(crate) Arc<dyn studio_kit_ports::git_host::GitHostDriver>);

#[async_trait::async_trait]
impl ConnectorDriver for KitGitHost {
    fn review_host(&self) -> Option<&dyn studio_kit_ports::pull::ReviewHost> {
        self.0.review_host()
    }

    fn supports_pull_requests(&self) -> bool {
        self.0.supports_pull_requests()
    }

    fn reads_files(&self) -> bool {
        self.0.reads_files()
    }
    async fn open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<studio_kit_ports::repositories::OpenedPullRequest> {
        self.0
            .open_pull_request(auth, repo, head, base, title, body)
            .await
    }
    async fn find_open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<studio_kit_ports::repositories::OpenedPullRequest>> {
        self.0.find_open_pull_request(auth, repo, head, base).await
    }
    async fn create_issue(
        &self,
        auth: &ConnectionAuth,
        repo: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<studio_kit_ports::repositories::CreatedIssue> {
        self.0
            .create_issue(auth, repo, title, body, assignees)
            .await
    }

    fn provider(&self) -> &'static str {
        self.0.provider()
    }

    fn display_name(&self) -> &'static str {
        self.0.display_name()
    }

    fn icon(&self) -> Option<&'static str> {
        self.0.icon()
    }

    fn default_base_url(&self) -> &'static str {
        self.0.default_base_url()
    }

    fn base_url_rule(&self) -> super::url_guard::HostRule {
        self.0.base_url_rule()
    }

    fn category(&self) -> super::driver::ConnectorCategory {
        self.0.category()
    }

    fn credential_label(&self) -> &'static str {
        self.0.credential_label()
    }

    fn credential_hint(&self) -> &'static str {
        self.0.credential_hint()
    }

    fn check_options(
        &self,
        base_url: &str,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        self.0.check_options(base_url, options)
    }

    fn form_fields(&self) -> Vec<super::driver::FormField> {
        self.0.form_fields()
    }

    async fn test(
        &self,
        auth: &super::driver::ConnectionAuth,
    ) -> anyhow::Result<super::driver::DriverIdentity> {
        self.0.test(auth).await
    }

    async fn test_with_options(
        &self,
        auth: &super::driver::ConnectionAuth,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<super::driver::DriverIdentity> {
        self.0.test_with_options(auth, options).await
    }

    async fn list_repositories(
        &self,
        auth: &ConnectionAuth,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<super::driver::RemoteRepo>> {
        self.0.list_repositories(auth, search, limit).await
    }

    async fn list_issues(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<super::driver::RemoteIssue>> {
        self.0
            .list_issues(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_pull_requests(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<super::driver::RemotePullRequest>> {
        self.0
            .list_pull_requests(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<super::driver::RemoteFileList> {
        self.0.list_files(auth, repo_full_path, git_ref).await
    }

    fn clone_url(&self, base_url: &str, repo_full_path: &str) -> anyhow::Result<String> {
        self.0.clone_url(base_url, repo_full_path)
    }

    fn clone_credentials<'a>(&self, token: &'a str) -> (&'static str, &'a str) {
        self.0.clone_credentials(token)
    }

    async fn repo_tree(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<super::driver::RepoTree> {
        self.0.repo_tree(auth, repo_full_path, git_ref).await
    }

    async fn read_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<super::driver::RemoteFileText>> {
        self.0.read_file(auth, repo_full_path, path, git_ref).await
    }

    async fn read_file_bytes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        self.0
            .read_file_bytes(auth, repo_full_path, path, git_ref)
            .await
    }

    async fn list_tags(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<String>> {
        self.0.list_tags(auth, repo_full_path, page, per_page).await
    }

    async fn default_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<String> {
        self.0.default_branch(auth, repo_full_path).await
    }

    async fn branch_head(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
    ) -> anyhow::Result<Option<String>> {
        self.0.branch_head(auth, repo_full_path, branch).await
    }

    async fn branches_with_prefix(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        prefix: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        self.0
            .branches_with_prefix(auth, repo_full_path, prefix)
            .await
    }

    async fn create_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<super::driver::CreatedRepository> {
        self.0
            .create_repository(auth, owner, is_org, name, private)
            .await
    }

    async fn list_workflow_runs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: Option<i64>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<super::driver::RemoteWorkflowRun>> {
        self.0
            .list_workflow_runs(auth, repo_full_path, workflow, page, per_page)
            .await
    }

    async fn list_workflow_jobs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        run_id: i64,
    ) -> anyhow::Result<Vec<super::driver::RemoteWorkflowJob>> {
        self.0
            .list_workflow_jobs(auth, repo_full_path, run_id)
            .await
    }

    async fn workflow_job_log(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        job_id: i64,
    ) -> anyhow::Result<String> {
        self.0.workflow_job_log(auth, repo_full_path, job_id).await
    }

    async fn list_build_artifacts(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<super::driver::RemoteBuildArtifact>> {
        self.0
            .list_build_artifacts(auth, repo_full_path, page, per_page)
            .await
    }

    async fn download_link(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: super::driver::DownloadTarget,
    ) -> anyhow::Result<String> {
        self.0.download_link(auth, repo_full_path, target).await
    }

    async fn download(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: super::driver::DownloadTarget,
    ) -> anyhow::Result<reqwest::Response> {
        self.0.download(auth, repo_full_path, target).await
    }

    async fn put_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: Option<&str>,
        path: &str,
        content: &str,
        message: &str,
    ) -> anyhow::Result<super::driver::WrittenFile> {
        self.0
            .put_file(auth, repo_full_path, branch, path, content, message)
            .await
    }

    async fn dispatch_workflow(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: &str,
        git_ref: &str,
    ) -> anyhow::Result<()> {
        self.0
            .dispatch_workflow(auth, repo_full_path, workflow, git_ref)
            .await
    }

    async fn create_empty_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<super::driver::CreatedRepository> {
        self.0
            .create_empty_repository(auth, owner, is_org, name, private)
            .await
    }

    fn reference_syntax(&self) -> super::references::ReferenceSyntax {
        self.0.reference_syntax()
    }

    async fn list_issue_page(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<(Vec<super::driver::RemoteIssue>, bool)> {
        self.0
            .list_issue_page(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn pull_request_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        number: i64,
    ) -> anyhow::Result<Vec<String>> {
        self.0
            .pull_request_files(auth, repo_full_path, number)
            .await
    }

    fn item_read_concurrency(&self) -> usize {
        self.0.item_read_concurrency()
    }

    fn comments_per_item(&self) -> bool {
        self.0.comments_per_item()
    }

    async fn list_item_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        is_pull_request: bool,
        number: i64,
    ) -> anyhow::Result<Vec<super::driver::RemoteComment>> {
        self.0
            .list_item_comments(auth, repo_full_path, since, is_pull_request, number)
            .await
    }

    async fn list_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<super::driver::RemoteComment>> {
        self.0
            .list_comments(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_commits(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<super::driver::RemoteCommit>> {
        self.0
            .list_commits(auth, repo_full_path, since, page, per_page)
            .await
    }

    async fn list_workflows(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<super::driver::RemoteWorkflow>> {
        self.0.list_workflows(auth, repo_full_path).await
    }

    async fn list_releases(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<super::driver::RemoteRelease>> {
        self.0
            .list_releases(auth, repo_full_path, page, per_page)
            .await
    }

    async fn open_review_threads(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        max_pulls: u32,
    ) -> anyhow::Result<Option<Vec<super::driver::PullRequestThreads>>> {
        self.0
            .open_review_threads(auth, repo_full_path, max_pulls)
            .await
    }
}

/// How a kit's crate registers its Git-host driver: as this module's own
/// source hosts are.
fn register_kit_git_host<'a>(
    ctx: &'a GearCtx,
    instance_id: &'a str,
    vendor: &'a str,
    priority: i16,
    driver: Arc<dyn studio_kit_ports::git_host::GitHostDriver>,
) -> studio_kit_ports::connectors::Registering<'a> {
    Box::pin(register_driver(
        ctx,
        instance_id,
        vendor,
        priority,
        Arc::new(KitGitHost(driver)),
    ))
}

inventory::submit! {
    studio_kit_ports::git_host::GitHostRegistrar { register: register_kit_git_host }
}

/// Reused by every plugin that calls its provider itself: a plain HTTPS
/// client. Source hosts and chat platforms are public endpoints with ordinary
/// certificates (model providers are reached through studio-llm-proxy, not
/// here); a self-hosted installation behind a private CA is a follow-up (same shape as
/// keycloak-idp-plugin's `custom_ca_certificate_paths`).
///
/// A connection that cannot be opened fails after [`CONNECT_TIMEOUT`] rather
/// than whenever the OS gives up: a provider this deployment has no route to
/// (Research's dev stand from studio-dev, 2026-11-03) otherwise held a
/// sign-in on "Finishing the sign-in..." for minutes. There is no overall
/// timeout, because build logs and graph syncs stream for longer.
pub(crate) fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("constructor-studio")
        .connect_timeout(CONNECT_TIMEOUT)
        .build()?)
}

const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[path = "plugins/gitlab/mod.rs"]
mod gitlab_plugin;

#[path = "plugins/github/mod.rs"]
mod github_plugin;

#[path = "plugins/bitbucket/mod.rs"]
mod bitbucket_plugin;

// A source host a kit brings registers its driver through the Git-host driver
// port (`studio_kit_ports::git_host`, answered by `KitGitHost` above), under
// the id its kit submits as a source host's slot (`DriverSlot::source_host`).

// The model providers' drivers (Anthropic, OpenAI) are the assistant kit's,
// in its own crate, through the connector-driver port
// (`studio_kit_ports::connectors`, ADR-0079). So is a cluster's (Kubernetes), the delivery
// kit's: `environments::cluster_driver`.

/* ── Chat platforms ──────────────────────────────────────────────────────────
 *
 * Two gears per platform: a bot-token driver and an incoming-webhook driver.
 * They are separate plugins rather than one plugin with a mode, because the
 * connector gear resolves a driver by GTS id and a connection names a
 * provider — so "Slack with a bot token" and "Slack with a webhook" have to be
 * two provider keys for the catalogue, the API and the form to tell them
 * apart. A deployment that wants only one of the two drops the other gear from
 * its profile and that provider stops being offered.
 */

#[path = "plugins/slack/mod.rs"]
mod slack_plugin;

#[path = "plugins/slack_webhook/mod.rs"]
mod slack_webhook_plugin;

#[path = "plugins/zulip/mod.rs"]
mod zulip_plugin;

#[path = "plugins/zulip_webhook/mod.rs"]
mod zulip_webhook_plugin;

#[path = "plugins/discord/mod.rs"]
mod discord_plugin;

#[path = "plugins/discord_webhook/mod.rs"]
mod discord_webhook_plugin;

#[path = "plugins/gear_repository/mod.rs"]
mod gear_repository_plugin;

// Constructor Research's driver (ADR-0049), signed in to, is its kit's,
// through the connector-driver port (`studio_kit_ports::connectors`). So are
// a container registry's (ADR-0048), the delivery kit's, and an assembly
// strategy's service's (ADR-0074, amendment), the product kit's: no core
// gear reads either connection (ADR-0079, wave 11).
