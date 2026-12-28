//! The Vendor code kit's model request guard (#1307): a model request from a
//! company's workspace that holds a vendor's shared code goes only to a model
//! the share allows (`model_rules`).
//!
//! The assistant kit's proxy asks it before every request leaves
//! (`studio_kit_ports::model_guard`, #1223), and refuses the request when this
//! answers an error or nothing in time. Here:
//!
//! - a request outside a workspace, or from a workspace no vendor marked
//!   (`workspace::ORIGIN_METADATA_TYPE`), goes;
//! - from a marked workspace, its model must be allowed by every share whose
//!   company project went there (the vendor's list, narrowed by the
//!   company's): a request is not told which project it is about, so the
//!   strictest of them applies. A marked workspace with no such share takes
//!   the installation's default;
//! - a request that names no model goes only with no body (a listing);
//! - a refusal is `MODEL_NOT_APPROVED`, naming the model, never the code.
//!
//! The rules of a workspace are read as Studio on the caller's proof that it
//! reaches the workspace (the proxy checked that already) and kept for
//! [`TTL`], so a request is not slowed by two reads; a change to a list
//! reaches the guard within that time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::model_guard::{
    GuardDecision, MODEL_NOT_APPROVED, ModelRequest, ModelRequestGuard,
};
use studio_kit_ports::reach::{NotReached, TenantReach};
use studio_kit_ports::records::KitRecords;

use super::model_rules::{self, ShareRule};
use super::share::ShareState;
use super::store::{self, GEAR};
use super::workspace::{ORIGIN_METADATA_TYPE, WorkspaceOrigin};

/// How long a workspace's rules are kept before they are read again.
pub const TTL: Duration = Duration::from_secs(30);

/// Where the guard reads: the ClientHub's ports, or a test's.
enum Ports {
    Hub(Arc<ClientHub>),
    #[cfg(test)]
    Fixed {
        reach: Arc<dyn TenantReach>,
        records: Arc<dyn KitRecords>,
    },
}

/// A workspace's rules: `None` for a workspace no vendor marked.
type Rules = Option<Arc<Vec<ShareRule>>>;

pub struct ShareModelGuard {
    ports: Ports,
    default: Vec<String>,
    ttl: Duration,
    kept: Mutex<HashMap<Uuid, (Instant, Rules)>>,
}

impl ShareModelGuard {
    /// The guard as the gear registers it: the hub's ports, the
    /// installation's default list.
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self {
            ports: Ports::Hub(hub),
            default: model_rules::installation_default().to_vec(),
            ttl: TTL,
            kept: Mutex::default(),
        }
    }

    /// For a test: these ports and default, rules kept for `ttl`.
    #[cfg(test)]
    pub fn fixed(
        reach: Arc<dyn TenantReach>,
        records: Arc<dyn KitRecords>,
        default: Vec<String>,
        ttl: Duration,
    ) -> Self {
        Self {
            ports: Ports::Fixed { reach, records },
            default,
            ttl,
            kept: Mutex::default(),
        }
    }

    fn ports(&self) -> anyhow::Result<(Arc<dyn TenantReach>, Arc<dyn KitRecords>)> {
        match &self.ports {
            #[cfg(test)]
            Ports::Fixed { reach, records } => Ok((Arc::clone(reach), Arc::clone(records))),
            Ports::Hub(hub) => Ok((
                hub.get::<dyn TenantReach>()
                    .map_err(|_| anyhow::anyhow!("organizations are not available"))?,
                hub.get::<dyn KitRecords>()
                    .map_err(|_| anyhow::anyhow!("the kits' records are not available"))?,
            )),
        }
    }

    fn cached(&self, workspace: Uuid) -> Option<Rules> {
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.get(&workspace)
            .filter(|(at, _)| at.elapsed() < self.ttl)
            .map(|(_, rules)| rules.clone())
    }

    /// `workspace`'s rules, read on `ctx`'s proof. An error when they cannot
    /// be read: the proxy then refuses the request.
    async fn rules(&self, ctx: &SecurityContext, workspace: Uuid) -> anyhow::Result<Rules> {
        if let Some(rules) = self.cached(workspace) {
            return Ok(rules);
        }
        let (reach, records) = self.ports()?;
        let at = match reach.reach(ctx, workspace).await {
            Ok(at) => at,
            Err(NotReached::Refused(_)) => {
                anyhow::bail!("the caller does not reach workspace {workspace}")
            }
            Err(NotReached::Unavailable(why)) => anyhow::bail!("{why}"),
        };
        let rules = match records
            .load(GEAR, &at, workspace, ORIGIN_METADATA_TYPE)
            .await?
        {
            None => None,
            Some(row) => {
                let origin: WorkspaceOrigin = serde_json::from_value(row.value)
                    .map_err(|e| anyhow::anyhow!("the workspace's mark is unreadable: {e}"))?;
                let ledger =
                    store::ledger(records.as_ref(), &at, origin.shared_from_organization_id)
                        .await?;
                let mut rules: Vec<ShareRule> = ledger
                    .given
                    .iter()
                    .filter(|s| {
                        s.company_workspace_id == Some(workspace) && s.state != ShareState::Declined
                    })
                    .map(|s| {
                        ShareRule::of(
                            s.allowed_models.as_ref(),
                            s.company_models.as_ref(),
                            &self.default,
                        )
                    })
                    .collect();
                if rules.is_empty() {
                    rules.push(ShareRule::of(None, None, &self.default));
                }
                Some(Arc::new(rules))
            }
        };
        self.kept
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(workspace, (Instant::now(), rules.clone()));
        Ok(rules)
    }
}

#[async_trait]
impl ModelRequestGuard for ShareModelGuard {
    async fn check(
        &self,
        ctx: &SecurityContext,
        request: &ModelRequest<'_>,
    ) -> anyhow::Result<GuardDecision> {
        let Some(workspace) = request.workspace_id else {
            return Ok(GuardDecision::Allow);
        };
        let Some(rules) = self.rules(ctx, workspace).await? else {
            return Ok(GuardDecision::Allow);
        };
        let Some(model) = request.model else {
            return Ok(if request.body.iter().all(u8::is_ascii_whitespace) {
                GuardDecision::Allow
            } else {
                GuardDecision::refuse(
                    MODEL_NOT_APPROVED,
                    "This workspace holds a vendor's shared code, and the request names no \
                     model: only a model its share allows may receive it.",
                )
            });
        };
        if rules.iter().all(|r| r.allows(request.provider, model)) {
            return Ok(GuardDecision::Allow);
        }
        Ok(GuardDecision::refuse(
            MODEL_NOT_APPROVED,
            format!(
                "This workspace holds a vendor's shared code, and `{model}` through \
                 `{}` is not a model its share allows. The vendor sets the list on the \
                 share; your organization's owner may narrow it.",
                request.provider
            ),
        ))
    }
}

#[cfg(test)]
#[path = "model_guard_tests.rs"]
mod tests;
