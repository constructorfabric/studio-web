//! What a project's people set and decided, in the gear's own database: which
//! documents its graph reads, changes to its profile and rules, labels and
//! dismissals of findings, the latest review of each branch, and the jobs that
//! ask a model: their runs, the answers and the vectors already paid for.
//!
//! A project is a tenant, and every row belongs to one. PostgreSQL only.

use std::collections::HashMap;

use sea_orm::sea_query::Expr;
use sea_orm::{ActiveValue, ColumnTrait, Condition, EntityTrait, Order, QueryFilter, SqlErr};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use spec_graph_engine::rules::{Decided, Dismissal, Label};
use time::OffsetDateTime;
use toolkit_db::Db;
use toolkit_db::secure::{
    ScopeError, SecureDeleteExt, SecureEntityExt, SecureInsertExt, SecureInsertManyExt,
    SecureOnConflict, SecureUpdateExt,
};
use toolkit_security::AccessScope;
use uuid::Uuid;

/// The most reviews a project's list gives.
const REVIEWS: u64 = 200;
/// How long a run is taken for alive after its last sign of life.
pub const SILENT: time::Duration = time::Duration::seconds(60);
/// How long ended runs, and answers and vectors nobody asked for, are kept.
const KEPT: time::Duration = time::Duration::days(90);
/// Vectors read or written with one statement.
const VECTORS: usize = 1000;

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

pub mod runs {
    use sea_orm::entity::prelude::*;
    use toolkit_db::secure::Scopable;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "spec_graph_runs")]
    #[secure(tenant_col = "project", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub project: Uuid,
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub job: String,
        #[sea_orm(column_type = "JsonBinary")]
        pub params: Json,
        /// The model asked, as `provider/model`.
        pub model: String,
        pub asked_by: Uuid,
        pub idempotency_key: Option<String>,
        pub state: String,
        /// Somebody asked it to stop.
        pub cancel: bool,
        pub revision: Option<String>,
        #[sea_orm(column_type = "JsonBinary", nullable)]
        pub progress: Option<Json>,
        #[sea_orm(column_type = "JsonBinary", nullable)]
        pub result: Option<Json>,
        pub error: Option<String>,
        pub created: TimeDateTimeWithTimeZone,
        pub started: Option<TimeDateTimeWithTimeZone>,
        pub finished: Option<TimeDateTimeWithTimeZone>,
        /// Its last sign of life.
        pub beat: TimeDateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("spec_graph_runs has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod answers {
    use sea_orm::entity::prelude::*;
    use toolkit_db::secure::Scopable;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "spec_graph_answers")]
    #[secure(tenant_col = "project", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub project: Uuid,
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub model: String,
        pub answer: String,
        pub used: TimeDateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("spec_graph_answers has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod vectors {
    use sea_orm::entity::prelude::*;
    use toolkit_db::secure::Scopable;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "spec_graph_vectors")]
    #[secure(tenant_col = "project", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub project: Uuid,
        #[sea_orm(primary_key, auto_increment = false)]
        pub space: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub vector: Vec<u8>,
        pub used: TimeDateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("spec_graph_vectors has no relations")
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
    PRIMARY KEY (project, fingerprint)
);
CREATE TABLE IF NOT EXISTS spec_graph_reviews (
    project UUID        NOT NULL,
    head    TEXT        NOT NULL,
    at      TIMESTAMPTZ NOT NULL,
    record  JSONB       NOT NULL,
    PRIMARY KEY (project, head)
);
CREATE TABLE IF NOT EXISTS spec_graph_runs (
    project         UUID        NOT NULL,
    id              UUID        NOT NULL,
    job             TEXT        NOT NULL,
    params          JSONB       NOT NULL,
    model           TEXT        NOT NULL,
    asked_by        UUID        NOT NULL,
    idempotency_key TEXT,
    state           TEXT        NOT NULL,
    cancel          BOOLEAN     NOT NULL,
    revision        TEXT,
    progress        JSONB,
    result          JSONB,
    error           TEXT,
    created         TIMESTAMPTZ NOT NULL,
    started         TIMESTAMPTZ,
    finished        TIMESTAMPTZ,
    beat            TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (project, id)
);
CREATE UNIQUE INDEX IF NOT EXISTS spec_graph_runs_once
    ON spec_graph_runs (project, idempotency_key);
CREATE INDEX IF NOT EXISTS spec_graph_runs_newest
    ON spec_graph_runs (project, created DESC);
CREATE TABLE IF NOT EXISTS spec_graph_answers (
    project UUID        NOT NULL,
    id      TEXT        NOT NULL,
    model   TEXT        NOT NULL,
    answer  TEXT        NOT NULL,
    used    TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (project, id)
);
CREATE TABLE IF NOT EXISTS spec_graph_vectors (
    project UUID        NOT NULL,
    space   TEXT        NOT NULL,
    id      TEXT        NOT NULL,
    vector  BYTEA       NOT NULL,
    used    TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (project, space, id)
);
";

    const DOWN: &str = r"
DROP TABLE IF EXISTS spec_graph_vectors;
DROP TABLE IF EXISTS spec_graph_answers;
DROP TABLE IF EXISTS spec_graph_runs;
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

/// A run to be added.
pub struct NewRun {
    pub job: String,
    pub params: Value,
    pub model: String,
    pub asked_by: Uuid,
    pub idempotency_key: Option<String>,
}

#[derive(Clone)]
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

    /// The finding is hidden no more; its label stays.
    pub async fn show_again(&self, project: Uuid, fingerprint: &str) -> anyhow::Result<()> {
        let what = decisions::Column::Dismissal;
        self.decide(project, fingerprint, what, None, None).await
    }

    /// Forgets what the project decided about a finding, its label with it.
    pub async fn undecide(&self, project: Uuid, fingerprint: &str) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        decisions::Entity::delete_many()
            .filter(decisions::Column::Fingerprint.eq(fingerprint))
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .exec(&conn)
            .await?;
        Ok(())
    }

    async fn decide(
        &self,
        project: Uuid,
        fingerprint: &str,
        what: decisions::Column,
        label: Option<Value>,
        dismissal: Option<Value>,
    ) -> anyhow::Result<()> {
        let made = decisions::ActiveModel {
            project: ActiveValue::Set(project),
            fingerprint: ActiveValue::Set(fingerprint.to_owned()),
            label: ActiveValue::Set(label),
            dismissal: ActiveValue::Set(dismissal),
        };
        let again = SecureOnConflict::<decisions::Entity>::columns([
            decisions::Column::Project,
            decisions::Column::Fingerprint,
        ])
        .update_columns([what])?;
        let conn = self.db.conn()?;
        decisions::Entity::insert(made)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(project))?
            .on_conflict(again)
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

/// The runs of the jobs that ask a model.
impl Store {
    /// Adds a run; one of the same idempotency key is answered instead, with
    /// `false`.
    pub async fn add_run(&self, project: Uuid, run: NewRun) -> anyhow::Result<(runs::Model, bool)> {
        let at = OffsetDateTime::now_utc();
        let key = run.idempotency_key.clone();
        let made = runs::ActiveModel {
            project: ActiveValue::Set(project),
            id: ActiveValue::Set(Uuid::new_v4()),
            job: ActiveValue::Set(run.job),
            params: ActiveValue::Set(run.params),
            model: ActiveValue::Set(run.model),
            asked_by: ActiveValue::Set(run.asked_by),
            idempotency_key: ActiveValue::Set(run.idempotency_key),
            state: ActiveValue::Set("queued".to_owned()),
            cancel: ActiveValue::Set(false),
            created: ActiveValue::Set(at),
            beat: ActiveValue::Set(at),
            ..Default::default()
        };
        let conn = self.db.conn()?;
        let scope = AccessScope::for_tenant(project);
        let added = runs::Entity::insert(made)
            .secure()
            .scope_unchecked(&scope)?
            .exec_with_returning(&conn)
            .await;
        match added {
            Ok(run) => Ok((run, true)),
            Err(ScopeError::Db(e))
                if matches!(e.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) =>
            {
                let same = Condition::all().add(runs::Column::IdempotencyKey.eq(key));
                let found = self.some_runs(project, same, 1).await?.pop();
                Ok((found.ok_or(e)?, false))
            }
            Err(e) => Err(e.into()),
        }
    }

    async fn some_runs(
        &self,
        project: Uuid,
        which: Condition,
        limit: u64,
    ) -> anyhow::Result<Vec<runs::Model>> {
        let conn = self.db.conn()?;
        let rows = runs::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .filter(which)
            .order_by(runs::Column::Created, Order::Desc)
            .limit(limit)
            .all(&conn)
            .await?;
        Ok(rows)
    }

    pub async fn run(&self, project: Uuid, id: Uuid) -> anyhow::Result<Option<runs::Model>> {
        let one = Condition::all().add(runs::Column::Id.eq(id));
        Ok(self.some_runs(project, one, 1).await?.pop())
    }

    /// Newest first, of one job or of all.
    pub async fn runs(
        &self,
        project: Uuid,
        job: Option<&str>,
        limit: u64,
    ) -> anyhow::Result<Vec<runs::Model>> {
        let job = job.map(|j| runs::Column::Job.eq(j));
        let which = Condition::all().add_option(job);
        self.some_runs(project, which, limit).await
    }

    /// The runs that have not ended, the oldest first: the first is the one
    /// that goes. One that gave no sign of life ended with its backend.
    pub async fn going(&self, project: Uuid) -> anyhow::Result<Vec<runs::Model>> {
        let silent = Condition::all()
            .add(runs::Column::Finished.is_null())
            .add(runs::Column::Beat.lt(OffsetDateTime::now_utc() - SILENT));
        let why = "the backend that ran it stopped";
        self.end(project, silent, "interrupted", None, Some(why))
            .await?;
        let going = Condition::all().add(runs::Column::Finished.is_null());
        let mut going = self.some_runs(project, going, 100).await?;
        going.reverse();
        Ok(going)
    }

    pub async fn start_run(&self, project: Uuid, id: Uuid) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        runs::Entity::update_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .filter(unended(id))
            .col_expr(runs::Column::State, Expr::value("running"))
            .col_expr(
                runs::Column::Started,
                Expr::value(OffsetDateTime::now_utc()),
            )
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// A run is alive, and where it is; whether it is to go on.
    pub async fn beat(
        &self,
        project: Uuid,
        id: Uuid,
        progress: Option<Value>,
        revision: Option<String>,
    ) -> anyhow::Result<bool> {
        let conn = self.db.conn()?;
        let mut update = runs::Entity::update_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .filter(unended(id).add(runs::Column::Cancel.eq(false)))
            .col_expr(runs::Column::Beat, Expr::value(OffsetDateTime::now_utc()));
        if let Some(progress) = progress {
            update = update.col_expr(runs::Column::Progress, Expr::value(progress));
        }
        if let Some(revision) = revision {
            update = update.col_expr(runs::Column::Revision, Expr::value(revision));
        }
        Ok(update.exec(&conn).await?.rows_affected > 0)
    }

    pub async fn finish_run(
        &self,
        project: Uuid,
        id: Uuid,
        state: &str,
        result: Option<Value>,
        error: Option<&str>,
    ) -> anyhow::Result<()> {
        self.end(project, unended(id), state, result, error).await
    }

    async fn end(
        &self,
        project: Uuid,
        which: Condition,
        state: &str,
        result: Option<Value>,
        error: Option<&str>,
    ) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        runs::Entity::update_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .filter(which)
            .col_expr(runs::Column::State, Expr::value(state))
            .col_expr(runs::Column::Result, Expr::value(result))
            .col_expr(runs::Column::Error, Expr::value(error))
            .col_expr(
                runs::Column::Finished,
                Expr::value(OffsetDateTime::now_utc()),
            )
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// Asks a run to stop; whoever runs it sees it at its next beat.
    pub async fn cancel_run(&self, project: Uuid, id: Uuid) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        runs::Entity::update_many()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .filter(unended(id))
            .col_expr(runs::Column::Cancel, Expr::value(true))
            .exec(&conn)
            .await?;
        Ok(())
    }
}

fn unended(id: Uuid) -> Condition {
    Condition::all()
        .add(runs::Column::Id.eq(id))
        .add(runs::Column::Finished.is_null())
}

/// What the models said, so that nobody pays for it twice.
impl Store {
    /// The answer to a question, and the model that gave it.
    pub async fn answer(
        &self,
        project: Uuid,
        id: &str,
    ) -> anyhow::Result<Option<(String, String)>> {
        let conn = self.db.conn()?;
        let one = Condition::all().add(answers::Column::Id.eq(id));
        let scope = AccessScope::for_tenant(project);
        let found = answers::Entity::find()
            .secure()
            .scope_with(&scope)
            .filter(one.clone())
            .one(&conn)
            .await?;
        let Some(found) = found else {
            return Ok(None);
        };
        let at = OffsetDateTime::now_utc();
        if at - found.used > time::Duration::days(1) {
            answers::Entity::update_many()
                .secure()
                .scope_with(&scope)
                .filter(one)
                .col_expr(answers::Column::Used, Expr::value(at))
                .exec(&conn)
                .await?;
        }
        Ok(Some((found.answer, found.model)))
    }

    pub async fn keep_answer(
        &self,
        project: Uuid,
        id: &str,
        answer: &str,
        model: &str,
    ) -> anyhow::Result<()> {
        let made = answers::ActiveModel {
            project: ActiveValue::Set(project),
            id: ActiveValue::Set(id.to_owned()),
            model: ActiveValue::Set(model.to_owned()),
            answer: ActiveValue::Set(answer.to_owned()),
            used: ActiveValue::Set(OffsetDateTime::now_utc()),
        };
        let again = SecureOnConflict::<answers::Entity>::columns([
            answers::Column::Project,
            answers::Column::Id,
        ])
        .update_columns([
            answers::Column::Model,
            answers::Column::Answer,
            answers::Column::Used,
        ])?;
        let conn = self.db.conn()?;
        answers::Entity::insert(made)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(project))?
            .on_conflict(again)
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// Those of the vectors that are kept, by id.
    pub async fn vectors(
        &self,
        project: Uuid,
        space: &str,
        ids: &[String],
    ) -> anyhow::Result<HashMap<String, Vec<f32>>> {
        let mut out = HashMap::new();
        for ids in ids.chunks(VECTORS) {
            let these = Condition::all()
                .add(vectors::Column::Space.eq(space))
                .add(vectors::Column::Id.is_in(ids));
            let scope = AccessScope::for_tenant(project);
            let conn = self.db.conn()?;
            let at = OffsetDateTime::now_utc();
            let old = vectors::Column::Used.lt(at - time::Duration::days(1));
            vectors::Entity::update_many()
                .secure()
                .scope_with(&scope)
                .filter(these.clone().add(old))
                .col_expr(vectors::Column::Used, Expr::value(at))
                .exec(&conn)
                .await?;
            let rows = vectors::Entity::find()
                .secure()
                .scope_with(&scope)
                .filter(these)
                .all(&conn)
                .await?;
            let number = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            let read = |v: &[u8]| v.chunks_exact(4).map(number).collect();
            out.extend(rows.into_iter().map(|r| (r.id, read(&r.vector))));
        }
        Ok(out)
    }

    pub async fn keep_vectors(
        &self,
        project: Uuid,
        space: &str,
        made: &[(String, Vec<f32>)],
    ) -> anyhow::Result<()> {
        let at = OffsetDateTime::now_utc();
        for made in made.chunks(VECTORS) {
            let rows = made.iter().map(|(id, vector)| vectors::ActiveModel {
                project: ActiveValue::Set(project),
                space: ActiveValue::Set(space.to_owned()),
                id: ActiveValue::Set(id.clone()),
                vector: ActiveValue::Set(vector.iter().flat_map(|n| n.to_le_bytes()).collect()),
                used: ActiveValue::Set(at),
            });
            let again = SecureOnConflict::<vectors::Entity>::columns([
                vectors::Column::Project,
                vectors::Column::Space,
                vectors::Column::Id,
            ])
            .update_columns([vectors::Column::Vector, vectors::Column::Used])?;
            let conn = self.db.conn()?;
            vectors::Entity::insert_many(rows)
                .secure()
                .scope_unchecked(&AccessScope::for_tenant(project))?
                .on_conflict(again)
                .exec(&conn)
                .await?;
        }
        Ok(())
    }

    /// Drops the project's ended runs, answers and vectors of long ago.
    pub async fn forget(&self, project: Uuid) -> anyhow::Result<()> {
        let scope = AccessScope::for_tenant(project);
        let before = OffsetDateTime::now_utc() - KEPT;
        let old = |c: sea_orm::sea_query::SimpleExpr| Condition::all().add(c);
        let conn = self.db.conn()?;
        runs::Entity::delete_many()
            .secure()
            .scope_with(&scope)
            .filter(old(runs::Column::Finished.lt(before)))
            .exec(&conn)
            .await?;
        answers::Entity::delete_many()
            .secure()
            .scope_with(&scope)
            .filter(old(answers::Column::Used.lt(before)))
            .exec(&conn)
            .await?;
        vectors::Entity::delete_many()
            .secure()
            .scope_with(&scope)
            .filter(old(vectors::Column::Used.lt(before)))
            .exec(&conn)
            .await?;
        Ok(())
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
        branch: ActiveValue::Set(s.branch.clone()),
        scope: ActiveValue::Set(s.scope.clone()),
        profile: ActiveValue::Set(profile),
        rules: ActiveValue::Set(json!(s.rules)),
        trace: ActiveValue::Set(s.trace.clone()),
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
