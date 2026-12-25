//! The store (ADR-0092 D7, D8): events kept in their organization's chain,
//! each once.
//!
//! A write is one transaction per organization:
//!
//! 1. the events' months go into `audit_months`, which makes a new month's
//!    partition (first, before the transaction touches `audit_events`, so a
//!    partition being made never waits on a writer that waits on it);
//! 2. the organization's head row is taken (`INSERT … ON CONFLICT DO UPDATE`
//!    takes its lock and returns it), so one writer per organization at a
//!    time and `seq` stays gapless;
//! 3. events the store already has (a resend, by `id`) are skipped;
//! 4. each new event gets the next `seq` and its hash, and is inserted;
//! 5. the head moves to the last one.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{ActiveValue, ColumnTrait, Condition, DbErr, EntityTrait, Order};
use serde_json::Value;
use studio_kit_ports::audit::AuditEvent;
use time::{Date, OffsetDateTime};
use toolkit_db::Db;
use toolkit_db::secure::{
    DBRunner, ScopeError, SecureEntityExt, SecureInsertExt, SecureInsertManyExt, SecureUpdateExt,
};
use toolkit_security::AccessScope;
use uuid::Uuid;

use crate::chain;
use crate::entity::{events, heads, months};

/// An event the recorder resolved: what the store keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub event: AuditEvent,
    /// The chain it goes into: the organization its tenant is, or is under.
    pub organization: Uuid,
    /// The canonical person behind the actor, when there is one.
    pub person: Option<String>,
}

impl Kept {
    /// The event as kept and hashed under `seq`.
    pub fn record(&self, seq: i64) -> Value {
        let mut record = serde_json::to_value(&self.event).unwrap_or(Value::Null);
        if let Value::Object(map) = &mut record {
            map.insert(
                "organization".into(),
                Value::String(self.organization.to_string()),
            );
            map.insert(
                "person".into(),
                self.person.clone().map_or(Value::Null, Value::String),
            );
            map.insert("seq".into(), Value::from(seq));
        }
        chain::without_nul(record)
    }
}

/// Where the recorder keeps events: the store, or a test's.
#[async_trait]
pub trait Keep: Send + Sync {
    /// Keep `events`; answers how many were new (a resent one is not).
    async fn keep(&self, events: Vec<Kept>) -> anyhow::Result<u64>;
}

/// The store, on the gear's own database.
pub struct Store {
    db: Db,
}

/// A chain's head: its last `seq` and hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub seq: i64,
    pub hash: String,
}

/// What a reviewer reads the trail by: each that is set narrows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// The IDE session the events came from (`x-studio-session`).
    pub session: Option<String>,
    /// The canonical person.
    pub person: Option<String>,
    /// The action, exactly (`file.read`).
    pub action: Option<String>,
    /// From this moment on.
    pub from: Option<OffsetDateTime>,
    /// Before this moment.
    pub to: Option<OffsetDateTime>,
}

/// One kept event of a chain, as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub seq: i64,
    pub hash: String,
    pub record: Value,
}

impl Store {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// The head of `organization`'s chain; `seq` 0 before its first event.
    pub async fn head(&self, organization: Uuid) -> anyhow::Result<Head> {
        let conn = self.db.conn()?;
        Ok(heads::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .one(&conn)
            .await?
            .map_or_else(
                || Head {
                    seq: 0,
                    hash: chain::GENESIS.to_owned(),
                },
                |h| Head {
                    seq: h.seq,
                    hash: h.hash,
                },
            ))
    }

    /// `organization`'s chain in order, from `after_seq` on, `limit` at most.
    pub async fn chain(
        &self,
        organization: Uuid,
        after_seq: i64,
        limit: u64,
    ) -> anyhow::Result<Vec<Link>> {
        let conn = self.db.conn()?;
        Ok(events::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(Condition::all().add(events::Column::Seq.gt(after_seq)))
            .order_by(events::Column::Seq, Order::Asc)
            .limit(limit)
            .all(&conn)
            .await?
            .into_iter()
            .map(|e| Link {
                seq: e.seq,
                hash: e.hash,
                record: e.event,
            })
            .collect())
    }

    /// `organization`'s events that `filter` takes, newest first, from
    /// `offset`, `limit` at most, and how many it takes in all: what a
    /// reviewer reads (one session's events, one person's).
    pub async fn find(
        &self,
        organization: Uuid,
        filter: &Filter,
        offset: u64,
        limit: u64,
    ) -> anyhow::Result<(Vec<Link>, u64)> {
        let conn = self.db.conn()?;
        let mut cond = Condition::all();
        if let Some(session) = &filter.session {
            cond = cond.add(Expr::cust_with_values(
                "event ->> 'session' = ?",
                [session.clone()],
            ));
        }
        if let Some(person) = &filter.person {
            cond = cond.add(events::Column::Person.eq(person.clone()));
        }
        if let Some(action) = &filter.action {
            cond = cond.add(events::Column::Action.eq(action.clone()));
        }
        if let Some(from) = filter.from {
            cond = cond.add(events::Column::At.gte(from));
        }
        if let Some(to) = filter.to {
            cond = cond.add(events::Column::At.lt(to));
        }
        let scope = AccessScope::for_tenant(organization);
        let total = events::Entity::find()
            .secure()
            .scope_with(&scope)
            .filter(cond.clone())
            .count(&conn)
            .await?;
        let items = events::Entity::find()
            .secure()
            .scope_with(&scope)
            .filter(cond)
            .order_by(events::Column::Seq, Order::Desc)
            .offset(offset)
            .limit(limit)
            .all(&conn)
            .await?
            .into_iter()
            .map(|e| Link {
                seq: e.seq,
                hash: e.hash,
                record: e.event,
            })
            .collect();
        Ok((items, total))
    }

    /// Whether the database answers: a read of one head.
    pub async fn ping(&self) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        heads::Entity::find()
            .secure()
            .scope_with(&AccessScope::allow_all())
            .limit(1)
            .all(&conn)
            .await?;
        Ok(())
    }

    async fn keep_chain(&self, organization: Uuid, batch: Vec<Kept>) -> anyhow::Result<u64> {
        self.db
            .transaction_ref_mapped::<_, u64, anyhow::Error>(move |tx| {
                Box::pin(async move { keep_in(tx, organization, batch).await })
            })
            .await
    }
}

#[async_trait]
impl Keep for Store {
    async fn keep(&self, events: Vec<Kept>) -> anyhow::Result<u64> {
        // One transaction per chain, in the order the events came within it.
        let mut chains: BTreeMap<Uuid, Vec<Kept>> = BTreeMap::new();
        for k in events {
            chains.entry(k.organization).or_default().push(k);
        }
        let mut kept = 0;
        for (organization, batch) in chains {
            kept += self.keep_chain(organization, batch).await?;
        }
        Ok(kept)
    }
}

/// The first day of `at`'s month, in UTC: the partition it goes to.
fn month_of(at: OffsetDateTime) -> Date {
    let day = at.to_offset(time::UtcOffset::UTC).date();
    day.replace_day(1).unwrap_or(day)
}

fn nothing_inserted(e: &ScopeError) -> bool {
    matches!(e, ScopeError::Db(DbErr::RecordNotInserted))
}

async fn keep_in(tx: &impl DBRunner, organization: Uuid, batch: Vec<Kept>) -> anyhow::Result<u64> {
    let scope = AccessScope::for_tenant(organization);

    // 1. The months, first: a new one makes its partition.
    let wanted: BTreeSet<Date> = batch.iter().map(|k| month_of(k.event.at)).collect();
    let rows = wanted.into_iter().map(|month| months::ActiveModel {
        month: ActiveValue::Set(month),
    });
    let made = months::Entity::insert_many(rows)
        .secure()
        .scope_unchecked(&AccessScope::allow_all())?
        .on_conflict_raw(
            OnConflict::column(months::Column::Month)
                .do_nothing()
                .to_owned(),
        )
        .exec(tx)
        .await;
    if let Err(e) = made
        && !nothing_inserted(&e)
    {
        return Err(e.into());
    }

    // 2. The head, locked: a fresh chain starts at 0 and the genesis hash.
    let fresh = heads::ActiveModel {
        organization: ActiveValue::Set(organization),
        seq: ActiveValue::Set(0),
        hash: ActiveValue::Set(chain::GENESIS.to_owned()),
    };
    let take = OnConflict::column(heads::Column::Organization)
        .value(
            heads::Column::Seq,
            Expr::col((heads::Entity, heads::Column::Seq)),
        )
        .to_owned();
    let head = heads::Entity::insert(fresh)
        .secure()
        .scope_unchecked(&scope)?
        .on_conflict_raw(take)
        .exec_with_returning(tx)
        .await?;

    // 3. What the store already has.
    let ids: Vec<Uuid> = batch.iter().map(|k| k.event.id).collect();
    let had: BTreeSet<Uuid> = events::Entity::find()
        .secure()
        .scope_with(&scope)
        .filter(Condition::all().add(events::Column::Id.is_in(ids)))
        .all(tx)
        .await?
        .into_iter()
        .map(|e| e.id)
        .collect();

    // 4. The new ones, each following the last.
    let mut seq = head.seq;
    let mut hash = head.hash;
    let mut kept = 0u64;
    let mut seen = had;
    for k in batch {
        if !seen.insert(k.event.id) {
            continue;
        }
        let next = seq + 1;
        let record = k.record(next);
        let linked = chain::link(&hash, &record);
        let row = events::ActiveModel {
            id: ActiveValue::Set(k.event.id),
            at: ActiveValue::Set(k.event.at),
            organization: ActiveValue::Set(organization),
            seq: ActiveValue::Set(next),
            hash: ActiveValue::Set(linked.clone()),
            tenant: ActiveValue::Set(k.event.tenant),
            person: ActiveValue::Set(k.person.clone()),
            actor: ActiveValue::Set(k.event.actor),
            gear: ActiveValue::Set(k.event.gear.to_owned()),
            action: ActiveValue::Set(k.event.action.clone()),
            outcome: ActiveValue::Set(k.event.outcome.as_str().to_owned()),
            event: ActiveValue::Set(record),
        };
        // The same id kept under another chain (its tenant moved between
        // two sends) is absorbed by the key, and takes no `seq`.
        let inserted = events::Entity::insert(row)
            .secure()
            .scope_unchecked(&scope)?
            .on_conflict_raw(
                OnConflict::columns([events::Column::Id, events::Column::At])
                    .do_nothing()
                    .to_owned(),
            )
            .exec(tx)
            .await;
        match inserted {
            Ok(_) => {
                seq = next;
                hash = linked;
                kept += 1;
            }
            Err(e) if nothing_inserted(&e) => {}
            Err(e) => return Err(e.into()),
        }
    }

    // 5. The head moves.
    if kept > 0 {
        heads::Entity::update_many()
            .col_expr(heads::Column::Seq, Expr::value(seq))
            .col_expr(heads::Column::Hash, Expr::value(hash))
            .secure()
            .scope_with(&scope)
            .exec(tx)
            .await?;
    }
    Ok(kept)
}

#[cfg(all(test, feature = "test-support"))]
#[path = "store_tests.rs"]
mod tests;
