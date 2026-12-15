//! The sandbox tenant: the home a person signed in through a broker carries.
//!
//! The realm's brokers (Constructor, GitHub, GitLab; keycloak/*_SSO.md) give
//! every person they admit the token claim `tenant_id` = the sandbox tenant,
//! because Studio's authentication refuses a token without one (ADR-0011,
//! amendments of 2026-11-19 and 2026-11-24). account-management bootstraps
//! only the platform root, so that tenant did not exist, and whatever keys on
//! the caller's home failed for those people: credstore resolves the tenant a
//! secret is read in, so a person's own model key and the sign-in state of a
//! connection were refused with "tenant resolver unavailable".
//!
//! This gear makes the tenant exist, at every start and idempotently: a child
//! of the platform root of its own type, [`SANDBOX_TENANT_TYPE`]. It is not an
//! organization ([`super::sdk::organization_of`] never answers it, no list of
//! organizations shows it) and no tenant type admits it as a parent, so it
//! never holds a workspace or a project: the reach a token naming it gives is
//! the sandbox itself, which holds nothing shared. Everything a person keeps
//! there is credstore's `private`, theirs alone though everyone a broker
//! admits shares the tenant.
//!
//! account-management's bootstrap creates the root only (its `bootstrap`
//! config has no list of further tenants), so the seeding is here; and it is
//! retried, because the root is created in account-management's serve phase,
//! after every gear's `init`.

use std::time::Duration;

use account_management_sdk::{AccountManagementClient, CreateTenantRequest};
use anyhow::anyhow;
use gts::GtsTypeId;
use toolkit_security::SecurityContext;
use tracing::{info, warn};
use uuid::Uuid;

/// The sandbox tenant's type: not an organization, a child of the platform
/// root only, and the parent of nothing (declared in every profile's
/// `types_registry` entities).
pub const SANDBOX_TENANT_TYPE: &str = "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.sandbox.v1~";

/// The id the realm's brokers put in a new person's token, and so the default
/// of `studio-organizations.sandbox_tenant_id` (chart value `sandboxTenantId`,
/// which also feeds the brokers' `tenantId`).
pub const DEFAULT_SANDBOX_TENANT_ID: Uuid = Uuid::from_u128(2);

/// Its name, as account-management lists it.
const SANDBOX_NAME: &str = "Sandbox";

/// The subject the seeding is recorded under.
const SEEDER: Uuid = Uuid::from_u128(0x5a4d_b0c5);

/// What [`ensure`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seeded {
    Created,
    Present,
}

/// The sandbox id a configured value names: `None` when it is blank (no
/// sandbox in this installation) or names the root.
pub fn configured(raw: &str, root: Uuid) -> anyhow::Result<Option<Uuid>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let id = Uuid::parse_str(raw).map_err(|e| anyhow!("sandbox_tenant_id '{raw}': {e}"))?;
    Ok((!id.is_nil() && id != root).then_some(id))
}

/// This gear, acting in the root as a service: what creates a child of the
/// root.
fn seeder_context(root: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(SEEDER)
        .subject_type("service")
        .subject_tenant_id(root)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow!("cannot build the sandbox seeder's context: {e}"))
}

/// Make tenant `id` the sandbox under `root`, unless it already is. A tenant
/// of another type at that id is refused, never changed: an organization
/// there would be a misconfiguration to see, not to paper over.
pub async fn ensure(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    root: Uuid,
    id: Uuid,
) -> anyhow::Result<Seeded> {
    if let Ok(existing) = am.get_tenant(ctx, id).await {
        return present(existing.tenant_type.as_deref(), id);
    }
    let request =
        CreateTenantRequest::new(id, root, SANDBOX_NAME, GtsTypeId::new(SANDBOX_TENANT_TYPE));
    match am.create_tenant(ctx, request).await {
        Ok(_) => Ok(Seeded::Created),
        // Another replica created it first, or the root is not there yet: the
        // tenant read again says which.
        Err(error) => match am.get_tenant(ctx, id).await {
            Ok(existing) => present(existing.tenant_type.as_deref(), id),
            Err(_) => Err(anyhow!("cannot create the sandbox tenant {id}: {error}")),
        },
    }
}

fn present(tenant_type: Option<&str>, id: Uuid) -> anyhow::Result<Seeded> {
    if tenant_type == Some(SANDBOX_TENANT_TYPE) {
        Ok(Seeded::Present)
    } else {
        Err(anyhow!(
            "tenant {id} exists as {}, not as the sandbox; it is left as it is",
            tenant_type.unwrap_or("a tenant without a type")
        ))
    }
}

/// Seed the sandbox in the background, retried while account-management's
/// root is not there yet.
pub fn spawn(am: std::sync::Arc<dyn AccountManagementClient>, root: Uuid, id: Uuid) {
    tokio::spawn(async move {
        let ctx = match seeder_context(root) {
            Ok(ctx) => ctx,
            Err(e) => {
                warn!("studio-organizations: the sandbox tenant is not seeded: {e:#}");
                return;
            }
        };
        const ATTEMPTS: u32 = 60;
        for attempt in 1..=ATTEMPTS {
            match ensure(am.as_ref(), &ctx, root, id).await {
                Ok(Seeded::Created) => {
                    info!(%id, "studio-organizations: the sandbox tenant was created");
                    return;
                }
                Ok(Seeded::Present) => return,
                Err(e) if attempt < ATTEMPTS => {
                    if attempt % 6 == 1 {
                        info!(
                            attempt,
                            "studio-organizations: the sandbox tenant is not seeded yet: {e:#}"
                        );
                    }
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
                Err(e) => warn!(
                    "studio-organizations: the sandbox tenant is not seeded, so people signed in \
                     through a broker cannot keep a key or a sign-in of their own: {e:#}"
                ),
            }
        }
    });
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod sandbox_tests;
