//! What a project's people set and decided, in the gear's own database: which
//! documents its graph reads, changes to its profile and rules, labels and
//! dismissals of findings, and the latest review of each branch.
//!
//! A project is a tenant, and every row belongs to one. PostgreSQL only.

use std::collections::BTreeMap;

use sea_orm::sea_query::Expr;
use sea_orm::{ActiveValue, ColumnTrait, Condition, DbErr, EntityTrait, Order};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use spec_graph_engine::rules::{Decided, Dismissal, Label};
use time::OffsetDateTime;
use toolkit_db::Db;
use toolkit_db::secure::{
    ScopeError, SecureEntityExt, SecureInsertExt, SecureOnConflict, SecureUpdateExt,
};
use toolkit_security::AccessScope;
use uuid::Uuid;

/// The most reviews a project's list gives.
const REVIEWS: u64 = 200;

pub mod projects {
    use sea_orm::entity::prelude::*;
    use toolkit_db::secure::Scopable;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "spec_graph_projects")]
    #[secure(tenant_col = "project", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub project: Uuid,
        pub source: String,
        pub clone_path: String,
        pub branch: String,
        pub scope: String,
        #[sea_orm(column_type = "JsonBinary")]
        pub profile: Json,
        #[sea_orm(column_type = "JsonBinary")]
        pub rules: Json,
        #[sea_orm(column_type = "JsonBinary", nullable)]
        pub trace: Option<Json>,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("spec_graph_projects has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod decisions {
    use sea_orm::entity::prelude::*;
    use toolkit_db::secure::Scopable;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "spec_graph_decisions")]
    #[secure(tenant_col = "project", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub project: Uuid,
        #[sea_orm(primary_key, auto_increment = false)]
        pub fingerprint: String,
        #[sea_orm(column_type = "JsonBinary", nullable)]
        pub label: Option<Json>,
        #[sea_orm(column_type = "JsonBinary", nullable)]
        pub dismissal: Option<Json>,
        /// Not yet known to the service that runs the models' jobs: a number
        /// that differs with each change; 0 once it is.
        pub unsent: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("spec_graph_decisions has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod reviews {
    use sea_orm::entity::prelude::*;
    use toolkit_db::secure::Scopable;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "spec_graph_reviews")]
    #[secure(tenant_col = "project", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub project: Uuid,
        /// The branch reviewed.
        #[sea_orm(primary_key, auto_increment = false)]
        pub head: String,
        pub at: TimeDateTimeWithTimeZone,
        #[sea_orm(column_type = "JsonBinary")]
        pub record: Json,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("spec_graph_reviews has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod migrations {
    use toolkit_db::sea_orm_migration::prelude::*;
    use toolkit_db::sea_orm_migration::sea_orm;
    use toolkit_db::sea_orm_migration::sea_orm::ConnectionTrait;

    pub struct Migrator;

    #[async_trait::async_trait]
    impl MigratorTrait for Migrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(Settings)]
        }
    }

    struct Settings;

    // Spelled out: the name is a schema-history key and must survive a rename.
    impl MigrationName for Settings {
        fn name(&self) -> &str {
            "m0001_spec_graph_settings"
        }
    }

    impl Settings {
        async fn run(manager: &SchemaManager<'_>, sql: &str) -> Result<(), DbErr> {
            if manager.get_database_backend() != sea_orm::DatabaseBackend::Postgres {
                let why = "studio-spec-graph migrations: only PostgreSQL is supported";
                return Err(DbErr::Custom(why.to_owned()));
            }
            manager.get_connection().execute_unprepared(sql).await?;
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl MigrationTrait for Settings {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            Self::run(manager, UP).await
        }

        async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            Self::run(manager, DOWN).await
        }
    }

    const UP: &str = r"
CREATE TABLE IF NOT EXISTS spec_graph_projects (
    project    UUID  PRIMARY KEY,
    source     TEXT  NOT NULL,
    clone_path TEXT  NOT NULL,
    branch     TEXT  NOT NULL,
    scope      TEXT  NOT NULL,
    profile    JSONB NOT NULL,
    rules      JSONB NOT NULL,
    trace      JSONB
);
CREATE TABLE IF NOT EXISTS spec_graph_decisions (
    project     UUID   NOT NULL,
    fingerprint TEXT   NOT NULL,
    label       JSONB,
    dismissal   JSONB,
    unsent      BIGINT NOT NULL,
    PRIMARY KEY (project, fingerprint)
);
CREATE TABLE IF NOT EXISTS spec_graph_reviews (
    project UUID        NOT NULL,
    head    TEXT        NOT NULL,
    at      TIMESTAMPTZ NOT NULL,
    record  JSONB       NOT NULL,
    PRIMARY KEY (project, head)
);
";

    const DOWN: &str = r"
DROP TABLE IF EXISTS spec_graph_reviews;
DROP TABLE IF EXISTS spec_graph_decisions;
DROP TABLE IF EXISTS spec_graph_projects;
";
}

/// How a project's graph is read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// The Git source's name.
    pub source: String,
    /// Its path in Studio's Git proxy.
    pub clone_path: String,
    pub branch: String,
    /// The documents (`crate::scope::Reading`).
    pub scope: String,
    /// Changes to the profile.
    pub profile: Value,
    /// Changes to rules.
    pub rules: Vec<Value>,
    /// How the last check found requirements traced.
    pub trace: Option<Value>,
}

/// A decision the service has not been told.
#[derive(Debug, Clone, PartialEq)]
pub struct Unsent {
    pub fingerprint: String,
    pub label: Option<Value>,
    pub dismissal: Option<Value>,
    change: i64,
}

pub struct Store {
    db: Db,
}

impl Store {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    pub async fn settings(&self, project: Uuid) -> anyhow::Result<Option<Settings>> {
        let conn = self.db.conn()?;
        let row = projects::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .one(&conn)
            .await?;
        Ok(row.map(|r| Settings {
            source: r.source,
            clone_path: r.clone_path,
            branch: r.branch,
            scope: r.scope,
            profile: r.profile,
            rules: r.rules.as_array().cloned().unwrap_or_default(),
            trace: r.trace,
        }))
    }

    /// Sets which documents are read; what else is set stays.
    pub async fn register(&self, project: Uuid, s: &Settings) -> anyhow::Result<()> {
        let again = SecureOnConflict::<projects::Entity>::columns([projects::Column::Project])
            .update_columns([
                projects::Column::Source,
                projects::Column::ClonePath,
                projects::Column::Branch,
                projects::Column::Scope,
            ])?;
        let conn = self.db.conn()?;
        projects::Entity::insert(row(project, s))
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(project))?
            .on_conflict(again)
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// Takes over what the service kept for a project set up there, unless it
    /// is set up here.
    pub async fn adopt(
        &self,
        project: Uuid,
        settings: &Settings,
        decided: &Decided,
    ) -> anyhow::Result<()> {
        let scope = AccessScope::for_tenant(project);
        let conn = self.db.conn()?;
        // the decisions first: the project's row says they are all here
        let mut both: BTreeMap<&str, (Option<Value>, Option<Value>)> = BTreeMap::new();
        for (fingerprint, label) in &decided.labels {
            both.entry(fingerprint).or_default().0 = Some(json!(label));
        }
        for (fingerprint, dismissal) in &decided.dismissed {
            both.entry(fingerprint).or_default().1 = Some(json!(dismissal));
        }
        for (fingerprint, (label, dismissal)) in both {
            let made = decisions::ActiveModel {
                project: ActiveValue::Set(project),
                fingerprint: ActiveValue::Set(fingerprint.to_owned()),
                label: ActiveValue::Set(label),
                dismissal: ActiveValue::Set(dismissal),
                unsent: ActiveValue::Set(0),
            };
            let known = [decisions::Column::Project, decisions::Column::Fingerprint];
            let insert = decisions::Entity::insert(made)
                .secure()
                .scope_unchecked(&scope)?
                .on_conflict_raw(
                    sea_orm::sea_query::OnConflict::columns(known)
                        .do_nothing()
                        .to_owned(),
                );
            once(insert.exec(&conn).await)?;
        }
        let known = projects::Column::Project;
        let insert = projects::Entity::insert(row(project, settings))
            .secure()
            .scope_unchecked(&scope)?
            .on_conflict_raw(
                sea_orm::sea_query::OnConflict::column(known)
                    .do_nothing()
                    .to_owned(),
            );
        once(insert.exec(&conn).await)
    }

    pub async fn set_profile(&self, project: Uuid, profile: &Value) -> anyhow::Result<()> {
        self.set(project, projects::Column::Profile, profile).await
    }

    pub async fn set_rules(&self, project: Uuid, rules: &[Value]) -> anyhow::Result<()> {
        self.set(project, projects::Column::Rules, &json!(rules))
            .await
    }

    pub async fn keep_trace(&self, project: Uuid, trace: &Value) -> anyhow::Result<()> {
        self.set(project, projects::Column::Trace, trace).await
    }

    async fn set(
        &self,
        project: Uuid,
        column: projects::Column,
        value: &Value,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        projects::Entity::update_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .col_expr(column, Expr::value(value.clone()))
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// The project's own decisions.
    pub async fn decided(&self, project: Uuid) -> anyhow::Result<Decided> {
        let conn = self.db.conn()?;
        let rows = decisions::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .all(&conn)
            .await?;
        let mut out = Decided::default();
        for r in rows {
            if let Some(label) = read::<Label>(r.label)? {
                out.labels.insert(r.fingerprint.clone(), label);
            }
            if let Some(dismissal) = read::<Dismissal>(r.dismissal)? {
                out.dismissed.insert(r.fingerprint, dismissal);
            }
        }
        Ok(out)
    }

    pub async fn label(&self, project: Uuid, label: &Label) -> anyhow::Result<()> {
        let (id, label) = (&label.fingerprint, Some(json!(label)));
        self.decide(project, id, decisions::Column::Label, label, None)
            .await
    }

    pub async fn dismiss(&self, project: Uuid, dismissal: &Dismissal) -> anyhow::Result<()> {
        let (id, dismissal) = (&dismissal.fingerprint, Some(json!(dismissal)));
        self.decide(project, id, decisions::Column::Dismissal, None, dismissal)
            .await
    }

    async fn decide(
        &self,
        project: Uuid,
        fingerprint: &str,
        what: decisions::Column,
        label: Option<Value>,
        dismissal: Option<Value>,
    ) -> anyhow::Result<()> {
        let change = OffsetDateTime::now_utc().unix_timestamp_nanos();
        let made = decisions::ActiveModel {
            project: ActiveValue::Set(project),
            fingerprint: ActiveValue::Set(fingerprint.to_owned()),
            label: ActiveValue::Set(label),
            dismissal: ActiveValue::Set(dismissal),
            unsent: ActiveValue::Set(i64::try_from(change)?),
        };
        let again = SecureOnConflict::<decisions::Entity>::columns([
            decisions::Column::Project,
            decisions::Column::Fingerprint,
        ])
        .update_columns([what, decisions::Column::Unsent])?;
        let conn = self.db.conn()?;
        decisions::Entity::insert(made)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(project))?
            .on_conflict(again)
            .exec(&conn)
            .await?;
        Ok(())
    }

    pub async fn unsent(&self, project: Uuid) -> anyhow::Result<Vec<Unsent>> {
        let conn = self.db.conn()?;
        let rows = decisions::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .filter(Condition::all().add(decisions::Column::Unsent.ne(0)))
            .all(&conn)
            .await?;
        let unsent = rows.into_iter().map(|r| Unsent {
            fingerprint: r.fingerprint,
            label: r.label,
            dismissal: r.dismissal,
            change: r.unsent,
        });
        Ok(unsent.collect())
    }

    /// The service knows it, unless it changed since it was read.
    pub async fn sent(&self, project: Uuid, decision: &Unsent) -> anyhow::Result<()> {
        let same = Condition::all()
            .add(decisions::Column::Fingerprint.eq(decision.fingerprint.as_str()))
            .add(decisions::Column::Unsent.eq(decision.change));
        let conn = self.db.conn()?;
        decisions::Entity::update_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .filter(same)
            .col_expr(decisions::Column::Unsent, Expr::value(0_i64))
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// Keeps the latest review of a branch.
    pub async fn keep_review(
        &self,
        project: Uuid,
        head: &str,
        at: OffsetDateTime,
        record: Value,
    ) -> anyhow::Result<()> {
        let made = reviews::ActiveModel {
            project: ActiveValue::Set(project),
            head: ActiveValue::Set(head.to_owned()),
            at: ActiveValue::Set(at),
            record: ActiveValue::Set(record),
        };
        let again = SecureOnConflict::<reviews::Entity>::columns([
            reviews::Column::Project,
            reviews::Column::Head,
        ])
        .update_columns([reviews::Column::At, reviews::Column::Record])?;
        let conn = self.db.conn()?;
        reviews::Entity::insert(made)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(project))?
            .on_conflict(again)
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// Newest first.
    pub async fn reviews(&self, project: Uuid) -> anyhow::Result<Vec<Value>> {
        let conn = self.db.conn()?;
        let rows = reviews::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .order_by(reviews::Column::At, Order::Desc)
            .limit(REVIEWS)
            .all(&conn)
            .await?;
        Ok(rows.into_iter().map(|r| r.record).collect())
    }
}

fn row(project: Uuid, s: &Settings) -> projects::ActiveModel {
    let profile = if s.profile.is_object() {
        s.profile.clone()
    } else {
        Value::Object(Map::new())
    };
    projects::ActiveModel {
        project: ActiveValue::Set(project),
        source: ActiveValue::Set(s.source.clone()),
        clone_path: ActiveValue::Set(s.clone_path.clone()),
        branch: ActiveValue::Set(s.branch.clone()),
        scope: ActiveValue::Set(s.scope.clone()),
        profile: ActiveValue::Set(profile),
        rules: ActiveValue::Set(json!(s.rules)),
        trace: ActiveValue::Set(s.trace.clone()),
    }
}

/// An insert that found its row there is done too.
fn once<T>(inserted: Result<T, ScopeError>) -> anyhow::Result<()> {
    match inserted {
        Ok(_) | Err(ScopeError::Db(DbErr::RecordNotInserted)) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn read<T: DeserializeOwned>(value: Option<Value>) -> anyhow::Result<Option<T>> {
    Ok(value.map(serde_json::from_value).transpose()?)
}

/// Now, as answers write it: `2026-12-23T09:00:00Z`.
pub fn now() -> (OffsetDateTime, String) {
    let at = OffsetDateTime::now_utc();
    let at = at.replace_nanosecond(0).unwrap_or(at);
    (at, rfc3339(at))
}

pub fn rfc3339(at: OffsetDateTime) -> String {
    let at = at.replace_nanosecond(0).unwrap_or(at);
    at.to_offset(time::UtcOffset::UTC)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

#[cfg(all(test, feature = "test-support"))]
#[path = "store_tests.rs"]
pub(crate) mod tests;
