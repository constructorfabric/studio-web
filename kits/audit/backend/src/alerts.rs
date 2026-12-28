//! Suspicious activity over the trail (#1310): rules an organization tunes,
//! run over each new event of its chain, raising an alert to its reviewers
//! (holders of `audit.read`) with the events that tripped it.
//!
//! Three kinds of rule, each with its own thresholds:
//!
//! - **threshold**: at least `threshold` events matching the rule's actions
//!   (`*` a wildcard), outcomes and channels, by one person or in one
//!   session, within `window_secs`: a burst of file reads, repeated
//!   downloads, refusals in a row (the boundary, the model filter, transfer
//!   limits), an agent reading far more than its task. An event that
//!   stands for several (a session's relay folds a minute of the agent's
//!   tool calls into one, with `detail.count`) counts as that many;
//! - **off_hours**: a person acting outside the organization's working hours
//!   (its UTC offset; weekends optional);
//! - **new_client**: a person acting from a client (`x-studio-client`) not
//!   seen for them in `lookback_days`.
//!
//! A rule raises one alert per person (or session) per window; the alert and
//! a reviewer marking it reviewed are both recorded in the trail. The audit's
//! own events are never counted, so an alert cannot trip another.
//!
//! The rules read from where they last stopped; an organization seen for the
//! first time is read from its head on, never its history.

use std::sync::Arc;
use std::time::Duration;

use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{ActiveValue, ColumnTrait, Condition, EntityTrait, Order};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use studio_kit_ports::audit::AuditEvent;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use toolkit_db::Db;
use toolkit_db::secure::{SecureEntityExt, SecureInsertExt, SecureUpdateExt};
use toolkit_security::AccessScope;
use uuid::Uuid;

use crate::entity::{alert_cursors, alert_rules, alerts, events, heads};
use crate::store::{Keep, Kept, Store};

/// `audit_alert.*` and `audit_alert_rules.*`: what the audit records about
/// its alerts.
pub const RAISED: &str = "audit_alert.raised";
pub const RESOLVED: &str = "audit_alert.resolved";
pub const RULES_CHANGED: &str = "audit_alert_rules.changed";

/// How often the rules look for new events.
const TICK: Duration = Duration::from_secs(15);
/// Events read per organization per step.
const STEP: u64 = 500;
/// Events an alert lists at most.
const LISTED: u64 = 50;

/// What a rule counts by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AuditAlertGroupBy)]
pub enum GroupBy {
    #[default]
    Person,
    Session,
}

/// What kind of rule it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AuditAlertRuleKind)]
pub enum RuleKind {
    #[default]
    Threshold,
    OffHours,
    NewClient,
}

/// One rule, as an organization sets it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
#[schema(as = AuditAlertRule)]
pub struct Rule {
    /// Its id, `[a-z0-9_]`, unique among the organization's rules.
    pub id: String,
    pub kind: RuleKind,
    pub enabled: bool,
    /// What it watches for, in a reviewer's words.
    pub summary: String,
    /// The actions it counts (`*` a wildcard); none: every action.
    pub actions: Vec<String>,
    /// The outcomes it counts; none: every outcome.
    pub outcomes: Vec<String>,
    /// The channels it counts; none: every channel.
    pub channels: Vec<String>,
    pub group_by: GroupBy,
    /// `threshold`: events within the window that raise an alert.
    pub threshold: u32,
    /// `threshold`: the window, in seconds.
    pub window_secs: u64,
    /// `off_hours`: the working day, `[start, end)` in the organization's
    /// time, hours 0-24.
    pub work_start_hour: u8,
    pub work_end_hour: u8,
    /// `off_hours`: the organization's offset from UTC, in minutes.
    pub utc_offset_minutes: i16,
    /// `off_hours`: Saturday and Sunday are outside working hours.
    pub weekends_off: bool,
    /// `new_client`: how far back a client counts as known, in days.
    pub lookback_days: u32,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: RuleKind::Threshold,
            enabled: true,
            summary: String::new(),
            actions: Vec::new(),
            outcomes: Vec::new(),
            channels: Vec::new(),
            group_by: GroupBy::Person,
            threshold: 10,
            window_secs: 600,
            work_start_hour: 7,
            work_end_hour: 21,
            utc_offset_minutes: 0,
            weekends_off: false,
            lookback_days: 30,
        }
    }
}

/// What the file-read rules count: `file.read`, the one action every writer
/// of a file read uses (#1310). Today that is the IDE session's agent reading
/// a workspace file (`studio-theia`, through its relay, a minute folded into
/// one event). A person's own reads inside the IDE stay in the session's
/// container and are not in the trail; their downloads are, as
/// `*.downloaded` (`artifact_output.downloaded`), which `repeated_downloads`
/// counts.
const READS: &[&str] = &["file.read"];

/// The most one event counts for: what a writer may fold into one.
const MAX_WEIGHT: u64 = 10_000;

/// How many occurrences `record` stands for: its `detail.count`, 1 without
/// one.
pub fn weight(record: &Value) -> u64 {
    record
        .get("detail")
        .and_then(|d| d.get("count"))
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, MAX_WEIGHT)
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// The rules an organization has until it sets its own.
pub fn default_rules() -> Vec<Rule> {
    vec![
        Rule {
            id: "bulk_reads".into(),
            summary: "A burst of file reads by one person (today: their session agent's)".into(),
            actions: strings(READS),
            threshold: 200,
            window_secs: 600,
            ..Rule::default()
        },
        Rule {
            id: "repeated_downloads".into(),
            summary: "Repeated downloads or download requests by one person".into(),
            actions: strings(&[
                "*.downloaded",
                "*.download_requested",
                "*.download_approved",
                "transfer.*",
            ]),
            threshold: 20,
            window_secs: 3600,
            ..Rule::default()
        },
        Rule {
            id: "repeated_refusals".into(),
            summary: "Many refusals in a row for one person: the boundary, the model filter, transfer limits".into(),
            outcomes: strings(&["refused"]),
            threshold: 10,
            window_secs: 600,
            ..Rule::default()
        },
        Rule {
            id: "agent_overreach".into(),
            summary: "An agent reading far more of a project than a task touches".into(),
            actions: strings(READS),
            channels: strings(&["agent"]),
            group_by: GroupBy::Session,
            threshold: 300,
            window_secs: 1800,
            ..Rule::default()
        },
        Rule {
            id: "off_hours".into(),
            // Off until the organization sets its working day and opts in: in
            // UTC with no hours set it would only be noise.
            enabled: false,
            kind: RuleKind::OffHours,
            summary: "Activity outside the organization's working hours".into(),
            ..Rule::default()
        },
        Rule {
            id: "new_client".into(),
            // Off until the organization opts in: every first use is "new".
            enabled: false,
            kind: RuleKind::NewClient,
            summary: "Activity from a client not seen for that person".into(),
            ..Rule::default()
        },
    ]
}

/// What is wrong with `rules`, or `None`.
pub fn invalid(rules: &[Rule]) -> Option<String> {
    let mut seen = std::collections::BTreeSet::new();
    if rules.len() > 50 {
        return Some("at most 50 rules".into());
    }
    for r in rules {
        if r.id.is_empty()
            || r.id.len() > 64
            || !r
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Some(format!("rule id `{}` is not [a-z0-9_]{{1,64}}", r.id));
        }
        if !seen.insert(r.id.as_str()) {
            return Some(format!("rule id `{}` is used twice", r.id));
        }
        match r.kind {
            RuleKind::Threshold => {
                if r.threshold < 2 || r.threshold > 10_000 {
                    return Some(format!("rule `{}`: threshold is 2 to 10000", r.id));
                }
                if r.window_secs < 60 || r.window_secs > 7 * 86_400 {
                    return Some(format!("rule `{}`: window_secs is 60 to 604800", r.id));
                }
            }
            RuleKind::OffHours => {
                if r.work_start_hour > 24
                    || r.work_end_hour > 24
                    || r.work_start_hour >= r.work_end_hour
                {
                    return Some(format!(
                        "rule `{}`: the working day is work_start_hour < work_end_hour, within 0-24",
                        r.id
                    ));
                }
                if r.utc_offset_minutes.abs() > 14 * 60 {
                    return Some(format!(
                        "rule `{}`: utc_offset_minutes is within ±840",
                        r.id
                    ));
                }
            }
            RuleKind::NewClient => {
                if r.lookback_days == 0 || r.lookback_days > 365 {
                    return Some(format!("rule `{}`: lookback_days is 1 to 365", r.id));
                }
            }
        }
        if r.actions
            .iter()
            .chain(&r.outcomes)
            .chain(&r.channels)
            .any(|p| p.is_empty() || p.len() > 128)
        {
            return Some(format!("rule `{}`: an empty or over-long pattern", r.id));
        }
    }
    None
}

/// Whether `text` matches `pattern`, `*` matching any run of characters.
pub fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut rest = text;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            match rest.strip_prefix(part) {
                Some(r) => rest = r,
                None => return false,
            }
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else if let Some(at) = rest.find(part) {
            rest = &rest[at + part.len()..];
        } else {
            return false;
        }
    }
    true
}

/// `pattern` as SQL `LIKE`, its own `%`, `_` and `\` escaped.
pub fn like(pattern: &str) -> String {
    pattern
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
        .replace('*', "%")
}

/// One kept event, as a rule reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub seq: i64,
    pub id: String,
    pub at: OffsetDateTime,
    pub gear: String,
    pub action: String,
    pub outcome: String,
    pub person: Option<String>,
    pub channel: Option<String>,
    pub session: Option<String>,
    pub client_label: Option<String>,
}

impl Seen {
    pub fn from_record(seq: i64, record: &Value) -> Option<Self> {
        let text = |k: &str| record.get(k).and_then(Value::as_str).map(str::to_owned);
        let at = text("at").and_then(|at| {
            OffsetDateTime::parse(&at, &time::format_description::well_known::Rfc3339).ok()
        })?;
        Some(Self {
            seq,
            id: text("id").unwrap_or_default(),
            at,
            gear: text("gear").unwrap_or_default(),
            action: text("action").unwrap_or_default(),
            outcome: text("outcome").unwrap_or_default(),
            person: text("person"),
            channel: text("channel"),
            session: text("session"),
            client_label: text("client_label"),
        })
    }

    /// What `rule` counts this event by, when it counts it at all.
    pub fn key(&self, rule: &Rule) -> Option<String> {
        match rule.group_by {
            GroupBy::Person => self.person.clone(),
            GroupBy::Session => self.session.clone(),
        }
        .filter(|k| !k.is_empty())
    }
}

/// Whether `rule`'s filter takes `event` (its actions, outcomes, channels);
/// the audit's own events never.
pub fn takes(rule: &Rule, event: &Seen) -> bool {
    if !rule.enabled || event.gear == crate::GEAR {
        return false;
    }
    let any = |list: &[String], value: &str| list.is_empty() || list.iter().any(|p| glob(p, value));
    any(&rule.actions, &event.action)
        && any(&rule.outcomes, &event.outcome)
        && any(&rule.channels, event.channel.as_deref().unwrap_or_default())
}

/// Whether `at` is outside `rule`'s working hours.
pub fn off_hours(rule: &Rule, at: OffsetDateTime) -> bool {
    let local = at.to_offset(
        time::UtcOffset::from_whole_seconds(i32::from(rule.utc_offset_minutes) * 60)
            .unwrap_or(time::UtcOffset::UTC),
    );
    if rule.weekends_off
        && matches!(
            local.weekday(),
            time::Weekday::Saturday | time::Weekday::Sunday
        )
    {
        return true;
    }
    let hour = local.hour();
    hour < rule.work_start_hour || hour >= rule.work_end_hour
}

/// The alert store and the events the rules count, on the gear's database.
pub struct Alerts {
    db: Db,
}

impl Alerts {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// The organization's rules: its own, or the defaults.
    pub async fn rules(&self, organization: Uuid) -> anyhow::Result<(Vec<Rule>, bool)> {
        let conn = self.db.conn()?;
        let row = alert_rules::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .one(&conn)
            .await?;
        Ok(match row {
            Some(row) => (
                serde_json::from_value(row.rules).unwrap_or_else(|_| default_rules()),
                true,
            ),
            None => (default_rules(), false),
        })
    }

    pub async fn set_rules(
        &self,
        organization: Uuid,
        rules: &[Rule],
        by: Uuid,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        let row = alert_rules::ActiveModel {
            organization: ActiveValue::Set(organization),
            rules: ActiveValue::Set(serde_json::to_value(rules)?),
            updated_by: ActiveValue::Set(by),
            updated_at: ActiveValue::Set(OffsetDateTime::now_utc()),
        };
        alert_rules::Entity::insert(row)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(organization))?
            .on_conflict_raw(
                OnConflict::column(alert_rules::Column::Organization)
                    .update_columns([
                        alert_rules::Column::Rules,
                        alert_rules::Column::UpdatedBy,
                        alert_rules::Column::UpdatedAt,
                    ])
                    .to_owned(),
            )
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// The organization's alerts in `state` (any when `None`), newest first,
    /// and how many there are.
    pub async fn list(
        &self,
        organization: Uuid,
        state: Option<&str>,
        offset: u64,
        limit: u64,
    ) -> anyhow::Result<(Vec<alerts::Model>, u64)> {
        let conn = self.db.conn()?;
        let mut cond = Condition::all();
        if let Some(state) = state {
            cond = cond.add(alerts::Column::State.eq(state));
        }
        let scope = AccessScope::for_tenant(organization);
        let total = alerts::Entity::find()
            .secure()
            .scope_with(&scope)
            .filter(cond.clone())
            .count(&conn)
            .await?;
        let items = alerts::Entity::find()
            .secure()
            .scope_with(&scope)
            .filter(cond)
            .order_by(alerts::Column::At, Order::Desc)
            .offset(offset)
            .limit(limit)
            .all(&conn)
            .await?;
        Ok((items, total))
    }

    pub async fn get(&self, organization: Uuid, id: Uuid) -> anyhow::Result<Option<alerts::Model>> {
        let conn = self.db.conn()?;
        Ok(alerts::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(Condition::all().add(alerts::Column::Id.eq(id)))
            .one(&conn)
            .await?)
    }

    /// Mark an open alert reviewed; `false` when it is not open (or not
    /// there).
    pub async fn resolve(
        &self,
        organization: Uuid,
        id: Uuid,
        by: Uuid,
        note: Option<String>,
    ) -> anyhow::Result<bool> {
        let conn = self.db.conn()?;
        let done = alerts::Entity::update_many()
            .col_expr(alerts::Column::State, Expr::value("resolved"))
            .col_expr(alerts::Column::ResolvedBy, Expr::value(Some(by)))
            .col_expr(
                alerts::Column::ResolvedAt,
                Expr::value(Some(OffsetDateTime::now_utc())),
            )
            .col_expr(alerts::Column::Note, Expr::value(note))
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(
                Condition::all()
                    .add(alerts::Column::Id.eq(id))
                    .add(alerts::Column::State.eq("open")),
            )
            .exec(&conn)
            .await?;
        Ok(done.rows_affected > 0)
    }

    /// Whether `rule` already raised an alert for `key` since `since`.
    async fn raised_since(
        &self,
        organization: Uuid,
        rule: &str,
        key: &str,
        since: OffsetDateTime,
    ) -> anyhow::Result<bool> {
        let conn = self.db.conn()?;
        Ok(!alerts::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(
                Condition::all()
                    .add(alerts::Column::Rule.eq(rule))
                    .add(alerts::Column::Key.eq(key))
                    .add(alerts::Column::At.gte(since)),
            )
            .limit(1)
            .all(&conn)
            .await?
            .is_empty())
    }

    async fn insert(
        &self,
        organization: Uuid,
        rule: &Rule,
        key: &str,
        tripped: &[(i64, String)],
        at: OffsetDateTime,
        summary: String,
    ) -> anyhow::Result<alerts::Model> {
        let conn = self.db.conn()?;
        let first = tripped.iter().map(|(s, _)| *s).min().unwrap_or_default();
        let last = tripped.iter().map(|(s, _)| *s).max().unwrap_or_default();
        let listed: Vec<Value> = tripped
            .iter()
            .map(|(seq, id)| json!({ "seq": seq, "id": id }))
            .collect();
        let row = alerts::ActiveModel {
            id: ActiveValue::Set(Uuid::now_v7()),
            organization: ActiveValue::Set(organization),
            rule: ActiveValue::Set(rule.id.clone()),
            key: ActiveValue::Set(key.to_owned()),
            at: ActiveValue::Set(at),
            first_seq: ActiveValue::Set(first),
            last_seq: ActiveValue::Set(last),
            events: ActiveValue::Set(Value::Array(listed)),
            summary: ActiveValue::Set(summary),
            state: ActiveValue::Set("open".into()),
            resolved_by: ActiveValue::Set(None),
            resolved_at: ActiveValue::Set(None),
            note: ActiveValue::Set(None),
        };
        Ok(alerts::Entity::insert(row)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(organization))?
            .exec_with_returning(&conn)
            .await?)
    }

    /// The events `rule` counts for `key` within `[from, to]`, newest first,
    /// `limit` at most, each with its [`weight`].
    async fn matching(
        &self,
        organization: Uuid,
        rule: &Rule,
        key: &str,
        from: OffsetDateTime,
        to: OffsetDateTime,
        limit: u64,
    ) -> anyhow::Result<Vec<(i64, String, u64)>> {
        let conn = self.db.conn()?;
        let mut cond = Condition::all()
            .add(events::Column::At.gte(from))
            .add(events::Column::At.lte(to))
            .add(events::Column::Gear.ne(crate::GEAR));
        cond = match rule.group_by {
            GroupBy::Person => cond.add(events::Column::Person.eq(key)),
            GroupBy::Session => cond.add(Expr::cust_with_values("event ->> 'session' = ?", [key])),
        };
        if !rule.actions.is_empty() {
            let mut any = Condition::any();
            for p in &rule.actions {
                any = any.add(events::Column::Action.like(like(p)));
            }
            cond = cond.add(any);
        }
        if !rule.outcomes.is_empty() {
            let mut any = Condition::any();
            for p in &rule.outcomes {
                any = any.add(events::Column::Outcome.like(like(p)));
            }
            cond = cond.add(any);
        }
        if !rule.channels.is_empty() {
            let mut any = Condition::any();
            for p in &rule.channels {
                any = any.add(Expr::cust_with_values(
                    "event ->> 'channel' LIKE ?",
                    [like(p)],
                ));
            }
            cond = cond.add(any);
        }
        Ok(events::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(cond)
            .order_by(events::Column::At, Order::Desc)
            .limit(limit)
            .all(&conn)
            .await?
            .into_iter()
            .map(|e| (e.seq, e.id.to_string(), weight(&e.event)))
            .collect())
    }

    /// Whether `person` acted in the organization within `[from, to)`, with
    /// `client` when it is named.
    async fn acted(
        &self,
        organization: Uuid,
        person: &str,
        client: Option<&str>,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> anyhow::Result<bool> {
        let conn = self.db.conn()?;
        let mut cond = Condition::all()
            .add(events::Column::Person.eq(person))
            .add(events::Column::At.gte(from))
            .add(events::Column::At.lt(to));
        if let Some(client) = client {
            cond = cond.add(Expr::cust_with_values(
                "event ->> 'client_label' = ?",
                [client],
            ));
        }
        Ok(!events::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .filter(cond)
            .limit(1)
            .all(&conn)
            .await?
            .is_empty())
    }

    /// Every chain's head: which organizations have events, and how many.
    async fn heads(&self) -> anyhow::Result<Vec<(Uuid, i64)>> {
        let conn = self.db.conn()?;
        Ok(heads::Entity::find()
            .secure()
            .scope_with(&AccessScope::allow_all())
            .all(&conn)
            .await?
            .into_iter()
            .map(|h| (h.organization, h.seq))
            .collect())
    }

    async fn cursor(&self, organization: Uuid) -> anyhow::Result<Option<i64>> {
        let conn = self.db.conn()?;
        Ok(alert_cursors::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(organization))
            .one(&conn)
            .await?
            .map(|c| c.seq))
    }

    async fn set_cursor(&self, organization: Uuid, seq: i64) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        alert_cursors::Entity::insert(alert_cursors::ActiveModel {
            organization: ActiveValue::Set(organization),
            seq: ActiveValue::Set(seq),
        })
        .secure()
        .scope_unchecked(&AccessScope::for_tenant(organization))?
        .on_conflict_raw(
            OnConflict::column(alert_cursors::Column::Organization)
                .update_column(alert_cursors::Column::Seq)
                .to_owned(),
        )
        .exec(&conn)
        .await?;
        Ok(())
    }
}

/// The task that runs the rules.
pub struct Watcher {
    pub store: Arc<Store>,
    pub alerts: Arc<Alerts>,
}

impl Watcher {
    pub async fn run(self: Arc<Self>, shutdown: CancellationToken) {
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                () = tokio::time::sleep(TICK) => {}
            }
            if let Err(e) = self.step().await {
                tracing::warn!("studio-audit: the alert rules could not run: {e:#}");
            }
        }
    }

    /// Read every organization's new events once.
    pub async fn step(&self) -> anyhow::Result<()> {
        for (organization, head) in self.alerts.heads().await? {
            let Some(cursor) = self.alerts.cursor(organization).await? else {
                // Seen for the first time: from its head on, not its history.
                self.alerts.set_cursor(organization, head).await?;
                continue;
            };
            if head <= cursor {
                continue;
            }
            if let Err(e) = self.organization(organization, cursor).await {
                tracing::warn!(%organization, "studio-audit: alert rules: {e:#}");
            }
        }
        Ok(())
    }

    async fn organization(&self, organization: Uuid, cursor: i64) -> anyhow::Result<()> {
        let (rules, _) = self.alerts.rules(organization).await?;
        let links = self.store.chain(organization, cursor, STEP).await?;
        let mut last = cursor;
        for link in links {
            last = link.seq;
            let Some(event) = Seen::from_record(link.seq, &link.record) else {
                continue;
            };
            for rule in &rules {
                self.evaluate(organization, rule, &event).await?;
            }
        }
        self.alerts.set_cursor(organization, last).await
    }

    async fn evaluate(&self, organization: Uuid, rule: &Rule, event: &Seen) -> anyhow::Result<()> {
        if !takes(rule, event) {
            return Ok(());
        }
        match rule.kind {
            RuleKind::Threshold => {
                let Some(key) = event.key(rule) else {
                    return Ok(());
                };
                let window = time::Duration::seconds(rule.window_secs as i64);
                let from = event.at - window;
                let found = self
                    .alerts
                    .matching(
                        organization,
                        rule,
                        &key,
                        from,
                        event.at,
                        u64::from(rule.threshold),
                    )
                    .await?;
                // Each event weighs at least 1, so `threshold` of them always
                // suffice; fewer may still reach it by their counts.
                let counted: u64 = found.iter().map(|(_, _, w)| w).sum();
                if counted < u64::from(rule.threshold)
                    || self
                        .alerts
                        .raised_since(organization, &rule.id, &key, from)
                        .await?
                {
                    return Ok(());
                }
                let listed: Vec<(i64, String)> = found
                    .into_iter()
                    .take(LISTED as usize)
                    .map(|(seq, id, _)| (seq, id))
                    .collect();
                let summary = format!(
                    "{}: {} or more within {} min",
                    rule.summary,
                    rule.threshold,
                    rule.window_secs / 60
                );
                self.raise(organization, rule, &key, &listed, event.at, summary)
                    .await
            }
            RuleKind::OffHours => {
                let Some(person) = event.person.as_deref().filter(|p| !p.is_empty()) else {
                    return Ok(());
                };
                if !off_hours(rule, event.at)
                    || self
                        .alerts
                        .raised_since(
                            organization,
                            &rule.id,
                            person,
                            event.at - time::Duration::hours(12),
                        )
                        .await?
                {
                    return Ok(());
                }
                let summary = format!("{}: `{}` at {}", rule.summary, event.action, event.at);
                self.raise(
                    organization,
                    rule,
                    person,
                    &[(event.seq, event.id.clone())],
                    event.at,
                    summary,
                )
                .await
            }
            RuleKind::NewClient => {
                let (Some(person), Some(client)) = (
                    event.person.as_deref().filter(|p| !p.is_empty()),
                    event.client_label.as_deref().filter(|c| !c.is_empty()),
                ) else {
                    return Ok(());
                };
                let from = event.at - time::Duration::days(i64::from(rule.lookback_days));
                // A person seen for the first time has no client to compare.
                if !self
                    .alerts
                    .acted(organization, person, None, from, event.at)
                    .await?
                    || self
                        .alerts
                        .acted(organization, person, Some(client), from, event.at)
                        .await?
                {
                    return Ok(());
                }
                let key = format!("{person}|{client}");
                if self
                    .alerts
                    .raised_since(organization, &rule.id, &key, from)
                    .await?
                {
                    return Ok(());
                }
                let summary = format!("{}: `{client}`", rule.summary);
                self.raise(
                    organization,
                    rule,
                    &key,
                    &[(event.seq, event.id.clone())],
                    event.at,
                    summary,
                )
                .await
            }
        }
    }

    async fn raise(
        &self,
        organization: Uuid,
        rule: &Rule,
        key: &str,
        tripped: &[(i64, String)],
        at: OffsetDateTime,
        summary: String,
    ) -> anyhow::Result<()> {
        let alert = self
            .alerts
            .insert(organization, rule, key, tripped, at, summary)
            .await?;
        tracing::info!(%organization, rule = %rule.id, alert = %alert.id, "studio-audit: alert raised");
        // The audit's own event, kept as the buffer keeps its own: straight
        // into the chain, no caller behind it, so no identity is made for it.
        let kept = Kept {
            event: AuditEvent::by_subject(
                crate::buffer::GEAR_SUBJECT,
                organization,
                crate::GEAR,
                RAISED,
            )
            .on(alert.id.to_string())
            .with(json!({
                "alert_id": alert.id,
                "rule": rule.id,
                "count": tripped.len(),
                "first_seq": alert.first_seq,
                "last_seq": alert.last_seq,
            })),
            organization,
            person: None,
        };
        if let Err(e) = self.store.keep(vec![kept]).await {
            tracing::warn!(%organization, alert = %alert.id, "studio-audit: the alert was not recorded in the trail: {e:#}");
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "alerts_tests.rs"]
mod tests;
