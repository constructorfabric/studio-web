//! What another gear may do with schedules, in-process: find the one it
//! keeps, and make sure it exists, at the expression and enabled state it
//! wants. The reports gear keeps a report current this way (ADR-0033).
//!
//! Narrow on purpose. Schedules are platform-level (see the module note on
//! [`super`]): a gear that keeps one for an organization names the
//! organization in the payload, and it is that gear, not its caller, that
//! writes it -- so a client never hands a tenant to the API.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;
use time::format_description::well_known::Rfc3339;

use super::service::{NewSchedule, ScheduleUpdate, SchedulerService};

// The schedules a gear keeps (`ScheduleView`, `ScheduleSpec`, `Schedules`,
// `payload_matches`) live in `studio_kit_ports::tasks` (ADR-0079, #1201): a
// kit's crate keeps one without naming this crate. Re-exported here, where
// the core has always named them.
use studio_kit_ports::reach::Reached;
pub use studio_kit_ports::tasks::{
    ScheduleSpec, ScheduleView, Schedules, kept_for, payload_matches,
};

/// Whether `payload` is kept for `tenant`, the one a proof reaches: it names
/// it ([`kept_for`]), or names no tenant at all where the proof is of the
/// platform's root (the platform's own schedule).
fn kept_for_proven(payload: &Value, tenant: uuid::Uuid) -> bool {
    match payload.get(studio_kit_ports::tasks::SCHEDULE_TENANT_KEY) {
        Some(_) => kept_for(payload, tenant),
        None => tenant == studio_kit_ports::connectors::PLATFORM_ROOT_TENANT,
    }
}

fn view(m: &super::entity::Model) -> ScheduleView {
    ScheduleView {
        id: m.id,
        expression: m.expression.clone(),
        enabled: m.enabled,
        next_run_at: m.next_run_at.format(&Rfc3339).unwrap_or_default(),
        last_run_id: m.last_run_id,
    }
}

#[async_trait]
impl Schedules for SchedulerService {
    async fn find(
        &self,
        reached: &Reached,
        task_type: &str,
        matching: &Value,
    ) -> Result<Option<ScheduleView>> {
        // Only a schedule kept for the tenant proven: another organization's
        // is not this caller's to read.
        Ok(self
            .list()
            .await?
            .iter()
            .find(|s| {
                s.task_type == task_type
                    && kept_for(&s.payload, reached.tenant())
                    && payload_matches(&s.payload, matching)
            })
            .map(view))
    }

    async fn ensure(&self, reached: &Reached, spec: ScheduleSpec) -> Result<ScheduleView> {
        // A kit switched off registers no handler: no schedule is created or
        // changed for it, for any organization (#1131).
        if crate::tasks::sdk::handler(spec.task_type).is_none() {
            anyhow::bail!(
                "no gear in this deployment runs task type '{}' (its kit is off), so it is not \
                 scheduled",
                spec.task_type
            );
        }
        // Kept for the tenant proven, and only for it: the tenant its runs
        // are handed to is one the caller reaches.
        if !kept_for_proven(&spec.payload, reached.tenant()) {
            anyhow::bail!(
                "a schedule of task type '{}' is kept for the tenant its proof reaches ({}), \
                 which its payload must name",
                spec.task_type,
                reached.tenant()
            );
        }
        let ctx = reached.acting();
        let existing =
            self.list().await?.into_iter().find(|s| {
                s.task_type == spec.task_type && payload_matches(&s.payload, &spec.payload)
            });
        let model = match existing {
            Some(s) if s.expression == spec.cron && s.enabled == spec.enabled => s,
            Some(s) => {
                self.patch(
                    ctx,
                    s.id,
                    ScheduleUpdate {
                        expression_kind: Some("cron"),
                        expression: Some(&spec.cron),
                        enabled: Some(spec.enabled),
                        ..ScheduleUpdate::default()
                    },
                )
                .await?
            }
            None => {
                self.create(
                    ctx,
                    NewSchedule {
                        name: &spec.name,
                        task_type: spec.task_type,
                        payload: spec.payload.clone(),
                        expression_kind: "cron",
                        expression: &spec.cron,
                        timezone: Some("UTC"),
                        // A refresh still running when the next is due is let finish.
                        concurrency: Some("forbid"),
                        missed_policy: Some("skip"),
                        max_catch_up_runs: None,
                        enabled: spec.enabled,
                    },
                )
                .await?
            }
        };
        Ok(view(&model))
    }
}

/// Publish the port. Called once the service exists.
pub fn publish(hub: &toolkit::client_hub::ClientHub, service: &Arc<SchedulerService>) {
    hub.register::<dyn Schedules>(Arc::clone(service) as Arc<dyn Schedules>);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_payload_matches_when_it_holds_every_field_asked_for() {
        let p = json!({ "report": "roadmap", "organization_id": "o1", "extra": 1 });
        assert!(payload_matches(
            &p,
            &json!({ "report": "roadmap", "organization_id": "o1" })
        ));
        assert!(payload_matches(&p, &json!({})));
        assert!(!payload_matches(
            &p,
            &json!({ "report": "roadmap", "organization_id": "o2" })
        ));
        assert!(!payload_matches(
            &json!({ "report": "roadmap" }),
            &json!({ "report": "roadmap", "organization_id": "o1" })
        ));
        assert!(!payload_matches(
            &json!("x"),
            &json!({ "report": "roadmap" })
        ));
    }

    #[test]
    fn a_schedule_is_kept_only_for_the_tenant_its_proof_reaches() {
        let org = uuid::Uuid::from_u128(7);
        let root = studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
        let for_org = json!({ "organization_id": org.to_string() });
        assert!(kept_for_proven(&for_org, org));
        assert!(!kept_for_proven(&for_org, uuid::Uuid::from_u128(8)));
        assert!(!kept_for_proven(&for_org, root));
        // The platform's own names no tenant, and only its root keeps it.
        assert!(kept_for_proven(&json!({ "platform": true }), root));
        assert!(!kept_for_proven(&json!({ "platform": true }), org));
    }
}
