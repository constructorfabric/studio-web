//! An organization's audit sent to its SIEM (ADR-0092 D13).
//!
//! An export names one of the organization's SIEM connections and keeps its
//! place in the organization's chain (`position`, the last `seq` delivered).
//! A task reads each due export's chain on from there, a batch at a time, and
//! sends it through the connection ([`crate::siem::Sender`]):
//!
//! - **landed**: the position moves to the batch's last `seq`;
//! - **the receiver down, slow, or refusing the token**: nothing moves, the
//!   export waits (1 s, 2 s, 4 s … up to 5 min) and tries the same batch
//!   again; the lag and the error show in its status;
//! - **the payload refused** (400, 413, 415, 422): the batch is sent again an
//!   event at a time, so only an event the receiver refuses on its own is set
//!   aside: counted (`dead_letters`), listed, recorded in the trail
//!   (`audit_export.dead_lettered`), and the export moves past it.
//!
//! At least once: a receiver deduplicates by the event's id. Transcripts are
//! never exported (D13); the chain holds none.
//!
//! The work is a core task (`audit.siem_export`) on the organization's own
//! schedule, every minute, kept for the organization when an export is set up
//! there. A run delivers the organization's due exports and opens each
//! connection on the run's proof, the core's (ADR-0079 Amendment 3): the
//! kit never makes an identity of its own. An export whose connection the
//! run can no longer open stops with that error until it is set up again.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::anyhow;
use async_trait::async_trait;
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{ActiveValue, ColumnTrait, Condition, DbErr, EntityTrait, Order};
use studio_kit_ports::audit::AuditEvent;
use studio_kit_ports::connectors::ConnectionCatalog;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::tasks::{ScheduleSpec, Schedules, TaskContext, TaskHandler, TaskOutcome};
use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_db::Db;
use toolkit_db::secure::{
    ScopeError, SecureDeleteExt, SecureEntityExt, SecureInsertExt, SecureUpdateExt,
};
use toolkit_security::{AccessScope, SecurityContext};
use uuid::Uuid;

use crate::entity::{dead_letters, exports};
use crate::siem::{Entry, SendError, Sender};
use crate::store::{Keep, Kept, Store};

/// Events a batch holds at most.
pub const BATCH: u64 = 200;
/// The core task that delivers an organization's due exports.
pub const TASK_TYPE: &str = "audit.siem_export";
/// How often an organization's schedule fires it.
const EVERY_MINUTE: &str = "* * * * *";
/// The longest wait between two tries.
const MAX_BACKOFF_SECS: i64 = 300;

/// `audit_export.*`: what the audit records about its own exports.
pub const CREATED: &str = "audit_export.created";
pub const CHANGED: &str = "audit_export.changed";
pub const DELETED: &str = "audit_export.deleted";
pub const DEAD_LETTERED: &str = "audit_export.dead_lettered";

/// How long to wait after `failures` tries in a row did not land.
pub fn backoff(failures: i32) -> Duration {
    let exp = failures.clamp(0, 16) as u32;
    let secs = Ord::min(
        1i64.checked_shl(exp).unwrap_or(MAX_BACKOFF_SECS),
        MAX_BACKOFF_SECS,
    );
    Duration::from_secs(secs as u64)
}

/// The export store, on the gear's database.
pub struct Exports {
    db: Db,
}

/// Why an export could not be made or changed.
#[derive(Debug)]
pub enum ExportError {
    /// The organization already exports to that connection.
    Exists,
    NotFound,
    Other(anyhow::Error),
}

impl From<ScopeError> for ExportError {
    fn from(e: ScopeError) -> Self {
        Self::Other(e.into())
    }
}

impl From<toolkit_db::DbError> for ExportError {
    fn from(e: toolkit_db::DbError) -> Self {
        Self::Other(e.into())
    }
}

impl From<anyhow::Error> for ExportError {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(e)
    }
}

fn unique_violation(e: &ScopeError) -> bool {
    let text = e.to_string();
    text.contains("duplicate key") || text.contains("unique constraint")
}

impl Exports {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// The organization's exports, oldest first.
    pub async fn list(&self, organization: Uuid) -> anyhow::Result<Vec<exports::Model>> {
        let conn = self.db.conn()?;
        Ok(exports::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .order_by(exports::Column::CreatedAt, Order::Asc)
            .all(&conn)
            .await?)
    }

    pub async fn get(
        &self,
        organization: Uuid,
        id: Uuid,
    ) -> anyhow::Result<Option<exports::Model>> {
        let conn = self.db.conn()?;
        Ok(exports::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(Condition::all().add(exports::Column::Id.eq(id)))
            .one(&conn)
            .await?)
    }

    /// A new export of `organization`'s chain to `connection`, from
    /// `position` on.
    pub async fn create(
        &self,
        organization: Uuid,
        connection: Uuid,
        position: i64,
        by: Uuid,
    ) -> Result<exports::Model, ExportError> {
        let conn = self.db.conn()?;
        let now = OffsetDateTime::now_utc();
        let row = exports::ActiveModel {
            id: ActiveValue::Set(Uuid::now_v7()),
            organization: ActiveValue::Set(organization),
            connection_id: ActiveValue::Set(connection),
            enabled: ActiveValue::Set(true),
            position: ActiveValue::Set(position),
            delivered_total: ActiveValue::Set(0),
            dead_letters: ActiveValue::Set(0),
            failures: ActiveValue::Set(0),
            next_attempt_at: ActiveValue::Set(now),
            last_attempt_at: ActiveValue::Set(None),
            last_delivered_at: ActiveValue::Set(None),
            last_error: ActiveValue::Set(None),
            created_by: ActiveValue::Set(by),
            created_at: ActiveValue::Set(now),
            updated_at: ActiveValue::Set(now),
        };
        let inserted = exports::Entity::insert(row)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(organization))?
            .exec_with_returning(&conn)
            .await;
        match inserted {
            Ok(model) => Ok(model),
            Err(e) if unique_violation(&e) => Err(ExportError::Exists),
            Err(e) => Err(e.into()),
        }
    }

    /// Switch an export on or off; on again, it is due now.
    pub async fn set_enabled(
        &self,
        organization: Uuid,
        id: Uuid,
        enabled: bool,
    ) -> Result<exports::Model, ExportError> {
        let conn = self.db.conn()?;
        let now = OffsetDateTime::now_utc();
        let mut update = exports::Entity::update_many()
            .col_expr(exports::Column::Enabled, Expr::value(enabled))
            .col_expr(exports::Column::UpdatedAt, Expr::value(now));
        if enabled {
            update = update
                .col_expr(exports::Column::Failures, Expr::value(0))
                .col_expr(exports::Column::NextAttemptAt, Expr::value(now));
        }
        let done = update
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(Condition::all().add(exports::Column::Id.eq(id)))
            .exec(&conn)
            .await?;
        if done.rows_affected == 0 {
            return Err(ExportError::NotFound);
        }
        self.get(organization, id)
            .await?
            .ok_or(ExportError::NotFound)
    }

    pub async fn delete(&self, organization: Uuid, id: Uuid) -> Result<(), ExportError> {
        let conn = self.db.conn()?;
        let done = exports::Entity::delete_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(Condition::all().add(exports::Column::Id.eq(id)))
            .exec(&conn)
            .await?;
        if done.rows_affected == 0 {
            return Err(ExportError::NotFound);
        }
        Ok(())
    }

    /// The organization's exports due now: a run's reading.
    pub async fn due(
        &self,
        organization: Uuid,
        now: OffsetDateTime,
    ) -> anyhow::Result<Vec<exports::Model>> {
        let conn = self.db.conn()?;
        Ok(exports::Entity::find()
            .secure()
            .scope_with(&AccessScope::allow_all())
            .filter(
                Condition::all()
                    .add(exports::Column::Organization.eq(organization))
                    .add(exports::Column::Enabled.eq(true))
                    .add(exports::Column::NextAttemptAt.lte(now)),
            )
            .order_by(exports::Column::NextAttemptAt, Order::Asc)
            .limit(100)
            .all(&conn)
            .await?)
    }

    /// A batch landed: the position moves to `to`.
    pub async fn delivered(&self, e: &exports::Model, to: i64, count: i64) -> anyhow::Result<()> {
        let now = OffsetDateTime::now_utc();
        self.update(
            e,
            vec![
                (exports::Column::Position, Expr::value(to)),
                (
                    exports::Column::DeliveredTotal,
                    Expr::col(exports::Column::DeliveredTotal).add(count),
                ),
                (exports::Column::Failures, Expr::value(0)),
                (exports::Column::NextAttemptAt, Expr::value(now)),
                (exports::Column::LastAttemptAt, Expr::value(now)),
                (exports::Column::LastDeliveredAt, Expr::value(now)),
                (
                    exports::Column::LastError,
                    Expr::value(Option::<String>::None),
                ),
            ],
        )
        .await
    }

    /// A try did not land: wait, and say why.
    pub async fn failed(&self, e: &exports::Model, error: &str) -> anyhow::Result<()> {
        let now = OffsetDateTime::now_utc();
        let failures = e.failures.saturating_add(1);
        let next = now + backoff(failures);
        self.update(
            e,
            vec![
                (exports::Column::Failures, Expr::value(failures)),
                (exports::Column::NextAttemptAt, Expr::value(next)),
                (exports::Column::LastAttemptAt, Expr::value(now)),
                (
                    exports::Column::LastError,
                    Expr::value(Some(error.to_owned())),
                ),
            ],
        )
        .await
    }

    /// The receiver refused `entry` on its own: set it aside and move past it.
    pub async fn set_aside(
        &self,
        e: &exports::Model,
        entry: &Entry,
        error: &str,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        let now = OffsetDateTime::now_utc();
        let scope = AccessScope::for_tenant(e.organization);
        dead_letters::Entity::insert(dead_letters::ActiveModel {
            id: ActiveValue::Set(Uuid::now_v7()),
            organization: ActiveValue::Set(e.organization),
            export_id: ActiveValue::Set(e.id),
            seq: ActiveValue::Set(entry.seq),
            event_id: ActiveValue::Set(entry.id().to_owned()),
            error: ActiveValue::Set(error.to_owned()),
            at: ActiveValue::Set(now),
        })
        .secure()
        .scope_unchecked(&scope)?
        .exec(&conn)
        .await?;
        self.update(
            e,
            vec![
                (exports::Column::Position, Expr::value(entry.seq)),
                (
                    exports::Column::DeadLetters,
                    Expr::col(exports::Column::DeadLetters).add(1),
                ),
                (exports::Column::LastAttemptAt, Expr::value(now)),
                (
                    exports::Column::LastError,
                    Expr::value(Some(error.to_owned())),
                ),
            ],
        )
        .await
    }

    /// The events an export set aside, newest first.
    pub async fn dead_letters(
        &self,
        organization: Uuid,
        export: Uuid,
        limit: u64,
    ) -> anyhow::Result<Vec<dead_letters::Model>> {
        let conn = self.db.conn()?;
        Ok(dead_letters::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(Condition::all().add(dead_letters::Column::ExportId.eq(export)))
            .order_by(dead_letters::Column::Seq, Order::Desc)
            .limit(limit)
            .all(&conn)
            .await?)
    }

    async fn update(
        &self,
        e: &exports::Model,
        cols: Vec<(exports::Column, sea_orm::sea_query::SimpleExpr)>,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        let mut update = exports::Entity::update_many();
        for (col, expr) in cols {
            update = update.col_expr(col, expr);
        }
        update
            .secure()
            .scope_with(&AccessScope::for_tenant(e.organization))
            .filter(
                Condition::all()
                    .add(exports::Column::Id.eq(e.id))
                    // Moved meanwhile (deleted and made again, or switched
                    // off): this try's answer is not the export's any more.
                    .add(exports::Column::Position.eq(e.position)),
            )
            .exec(&conn)
            .await
            .map_err(|e| match e {
                ScopeError::Db(DbErr::RecordNotUpdated) => anyhow!("the export moved meanwhile"),
                other => other.into(),
            })?;
        Ok(())
    }
}

/// The schedule that runs an organization's exports: kept for it, every
/// minute, enabled while it has an export.
pub fn schedule_spec(organization: Uuid, enabled: bool) -> ScheduleSpec {
    ScheduleSpec {
        name: "Deliver the audit to the organization's SIEM".to_owned(),
        task_type: TASK_TYPE,
        payload: serde_json::json!({ "organization_id": organization }),
        cron: EVERY_MINUTE.to_owned(),
        enabled,
    }
}

/// Keep the organization's schedule as `enabled`, on the caller's proof of the
/// organization. Best effort: without a scheduler nothing is delivered, and the
/// export's status says so by its lag.
pub async fn ensure_schedule(hub: &ClientHub, organization: &Reached, enabled: bool) {
    let Ok(schedules) = hub.get::<dyn Schedules>() else {
        tracing::warn!("studio-audit: no scheduler; exports are not delivered");
        return;
    };
    if let Err(e) = schedules
        .ensure(organization, schedule_spec(organization.tenant(), enabled))
        .await
    {
        tracing::warn!(organization = %organization.tenant(), "studio-audit: the export schedule could not be kept: {e:#}");
    }
}

/// What a run needs to deliver.
pub struct Deliverer {
    pub hub: Arc<ClientHub>,
    pub store: Arc<Store>,
    pub exports: Arc<Exports>,
    pub http: reqwest::Client,
}

/// `audit.siem_export`: one organization's due exports, a step each.
pub struct ExportTask(pub Arc<Deliverer>);

#[async_trait]
impl TaskHandler for ExportTask {
    fn task_type(&self) -> &'static str {
        TASK_TYPE
    }

    async fn run(&self, ctx: &TaskContext) -> TaskOutcome {
        // The run's proof of its tenant, the core's; a test's context carries
        // only the worker's.
        let acting = ctx
            .reach
            .as_ref()
            .map_or_else(|| ctx.security.clone(), |r| r.home().acting().clone());
        let due = match self
            .0
            .exports
            .due(ctx.tenant, OffsetDateTime::now_utc())
            .await
        {
            Ok(due) => due,
            Err(e) => {
                return TaskOutcome::Failed(format!(
                    "studio-audit: cannot read the exports: {e:#}"
                ));
            }
        };
        let mut stepped = 0usize;
        for export in due {
            if ctx.cancelled() {
                break;
            }
            if let Err(e) = self.0.once(&export, &acting).await {
                tracing::warn!(export = %export.id, "studio-audit: export step failed: {e:#}");
            }
            stepped += 1;
        }
        TaskOutcome::done(format!("{stepped} export(s) stepped"))
    }

    /// A missed step is the next minute's: the queue does not retry it.
    fn max_attempts(&self) -> i16 {
        1
    }
}

impl Deliverer {
    /// One step of one export: a batch sent, or why not. `acting` is the
    /// run's proof of the organization.
    pub async fn once(
        &self,
        export: &exports::Model,
        acting: &SecurityContext,
    ) -> anyhow::Result<()> {
        let links = self
            .store
            .chain(export.organization, export.position, BATCH)
            .await?;
        if links.is_empty() {
            // Nothing new: look again on the next run.
            return Ok(());
        }
        let entries: Vec<Entry> = links
            .into_iter()
            .map(|l| Entry {
                seq: l.seq,
                hash: l.hash,
                record: l.record,
            })
            .collect();
        let sender = match self.sender(export, acting).await {
            Ok(sender) => sender,
            Err(e) => return self.exports.failed(export, &format!("{e:#}")).await,
        };
        match sender.send(&entries).await {
            Ok(()) => {
                let last = entries.last().map_or(export.position, |e| e.seq);
                self.exports
                    .delivered(export, last, entries.len() as i64)
                    .await
            }
            Err(SendError::Transient(e)) => self.exports.failed(export, &e).await,
            Err(SendError::Rejected(_)) => self.one_by_one(export, &sender, entries).await,
        }
    }

    /// The batch an event at a time: only what the receiver refuses on its
    /// own is set aside.
    async fn one_by_one(
        &self,
        export: &exports::Model,
        sender: &Sender,
        entries: Vec<Entry>,
    ) -> anyhow::Result<()> {
        let mut current = export.clone();
        for entry in entries {
            match sender.send(std::slice::from_ref(&entry)).await {
                Ok(()) => {
                    self.exports.delivered(&current, entry.seq, 1).await?;
                }
                Err(SendError::Transient(e)) => return self.exports.failed(&current, &e).await,
                Err(SendError::Rejected(e)) => {
                    self.exports.set_aside(&current, &entry, &e).await?;
                    current.dead_letters += 1;
                    // The audit's own event, kept as the buffer keeps its own:
                    // straight into the chain, no caller behind it.
                    let kept = Kept {
                        event: AuditEvent::by_subject(
                            crate::buffer::GEAR_SUBJECT,
                            current.organization,
                            crate::GEAR,
                            DEAD_LETTERED,
                        )
                        .on(current.id.to_string())
                        .with(serde_json::json!({
                            "export_id": current.id,
                            "seq": entry.seq,
                        })),
                        organization: current.organization,
                        person: None,
                    };
                    if let Err(e) = self.store.keep(vec![kept]).await {
                        tracing::warn!(export = %current.id, "studio-audit: the dead letter was not recorded: {e:#}");
                    }
                }
            }
            current.position = entry.seq;
        }
        Ok(())
    }

    async fn sender(
        &self,
        export: &exports::Model,
        acting: &SecurityContext,
    ) -> anyhow::Result<Sender> {
        let catalog = self
            .hub
            .get::<dyn ConnectionCatalog>()
            .map_err(|_| anyhow!("connections are not available in this deployment"))?;
        let (info, auth) = catalog
            .open(acting, export.organization, export.connection_id)
            .await?;
        let options: BTreeMap<String, String> = catalog
            .list(acting, export.organization)
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|(c, _)| c.id == export.connection_id)
            .map(|(_, o)| o)
            .unwrap_or_default();
        Sender::new(&info.provider, auth, &options, self.http.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::backoff;
    use std::time::Duration;

    #[test]
    fn the_wait_doubles_up_to_five_minutes() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(5), Duration::from_secs(32));
        assert_eq!(backoff(9), Duration::from_secs(300));
        assert_eq!(backoff(40), Duration::from_secs(300));
        assert_eq!(backoff(-3), Duration::from_secs(1));
    }
}
