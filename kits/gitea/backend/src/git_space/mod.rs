//! A Git space on Gitea: an organization's own place in the installation Git,
//! asked for by its owner and made by Studio once a platform administrator
//! approves (ADR-0087). The Gitea kit provides it behind the core's port
//! (`studio_kit_ports::git_space::GitSpaceProvider`, ADR-0090 §1): the routes,
//! the MCP tools, the Inbox item and the Connections and Admin screens are the
//! core's, and ask the port.
//!
//! The platform connects its installation Git once: from the deployment's
//! Secret at every start ([`seed`]), or by picking a root Gitea connection in
//! Admin. An organization's owner asks for a space (Organization › Settings ›
//! Connections, or the `git_space_request` tool); the request waits in Admin ›
//! Git spaces and in the platform administrator's Inbox. A platform
//! administrator may also create one for any organization, owned or not,
//! approved at once (Amendment 1). Approving it queues a
//! `connector.git_space_provision` run ([`task`]) that makes, through Gitea's
//! API:
//!
//! 1. a private organization named after the Studio organization;
//! 2. a restricted service user, a member of nothing else;
//! 3. a team with write on every repository of the organization, which may
//!    create repositories in it, and the user in it;
//! 4. a token of that user's (`write:repository`, `write:organization`,
//!    `read:user`), which becomes the organization's own organization-level
//!    Gitea connection, stored like any connection, in the core's catalogue.
//!
//! Each step is recorded on the request as it is done and checked against
//! Gitea before it is done again, so a retry continues where an attempt
//! stopped, and a name taken by somebody else is skipped for the next one.
//!
//! The ledger (settings and every request) is one account-management
//! metadata row on the platform's root, [`GIT_SPACES_METADATA_TYPE`], written
//! as studio-connector's service identity through the core's catalogue
//! (`studio_kit_ports::git_space::SpaceCatalogue`), only after its rules
//! decided. What the catalogue does in one organization takes the core's
//! proof that the caller, or the provisioning run, reaches it
//! (`studio_kit_ports::reach::Reached`). Its id, the task type, the credstore keys and the
//! connections are those ADR-0087 made (ADR-0090 §9): moving the code into
//! the kit moved none of them.
//!
//! The ledger's settings also hold what organizations' CI runners are
//! provisioned with ([`runner_config`], ADR-0090 §5): the cluster's address
//! and CA and the two images, set by a platform administrator through the
//! kit's own routes and tools (`runner_rest.rs`, `runner_mcp.rs`), the
//! cluster's token in credstore beside the provisioning token.

mod gitea_admin;
mod model;
mod prod;
mod provider;
mod runner_config;
mod runners;
mod seed;
mod service;
mod task;

/// The runner settings as the kit's own routes and tools reach them
/// (`runner_rest.rs`): the service, its refusals and what it reads and takes.
pub(crate) use model::Refusal;
pub(crate) use service::{Denied, GitSpaceService, RunnerSettingsInput, RunnerSettingsView};

#[cfg(test)]
mod service_tests;

use std::sync::{Arc, OnceLock};

use toolkit::client_hub::ClientHub;

use studio_kit_ports::git_space::GitSpaceProvider;

/// The ledger's metadata type, on the platform's root: the one the core's
/// catalogue keeps for a Git space provider.
pub const GIT_SPACES_METADATA_TYPE: &str = studio_kit_ports::git_space::LEDGER_TYPE;

// Only the gear whose identity writes it holds the ledger: the PDP refuses
// anybody's own write. The ledger is written through studio-connector's
// account-management client, as that gear.
inventory::submit! {
    studio_kit_ports::access::GearHeldMetadata {
        gear: "studio-connector",
        type_ids: &[GIT_SPACES_METADATA_TYPE],
    }
}

/// The service over the real ports, its provisioning task registered.
fn build(hub: Arc<ClientHub>) -> anyhow::Result<Arc<GitSpaceService>> {
    let runner = Arc::new(prod::QueueRunner {
        hub: Arc::clone(&hub),
        service: OnceLock::new(),
    });
    let audit = studio_kit_ports::audit::Audit::new(Arc::clone(&hub));
    let service = Arc::new(
        GitSpaceService::new(
            Arc::new(prod::ServiceBacking(Arc::clone(&hub))),
            Arc::new(prod::HubAuthority { hub }),
            runner.clone(),
            gitea_admin::http_client()?,
        )
        .with_audit(audit),
    );
    let _ = runner.service.set(Arc::downgrade(&service));
    studio_kit_ports::tasks::register(Arc::new(task::ProvisionTask(Arc::clone(&service))))?;
    Ok(service)
}

/// Start Git spaces on Gitea: the service, published as the core's
/// [`GitSpaceProvider`] and, for the kit's own runner routes, as itself; and
/// the deployment's seed of the installation Git.
pub fn start(hub: Arc<ClientHub>) -> anyhow::Result<()> {
    let service = build(Arc::clone(&hub))?;
    hub.register::<dyn GitSpaceProvider>(Arc::new(provider::GiteaSpaces(Arc::clone(&service))));
    hub.register::<GitSpaceService>(Arc::clone(&service));
    seed::spawn(hub, service);
    Ok(())
}
