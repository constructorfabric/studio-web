//! The store's schema (ADR-0092 D7, D8). PostgreSQL only: the events are
//! range-partitioned by month, and the append-only rule is a trigger.
//!
//! **Partitions.** `audit_events` is partitioned on `at` by month, with a
//! default partition. A month's partition is made by the database the first
//! time the store keeps an event of that month: the store inserts the month
//! into `audit_months` first in its transaction, and that table's trigger
//! makes the partition (toolkit-db gives a gear no DDL at run time, by
//! design). A partition that cannot be made (a row of that month already in
//! the default partition) is warned about and the events go to the default
//! one: a write never fails for it. This migration makes this month's and
//! the next two.
//!
//! **Append-only.** A trigger refuses `UPDATE`, `DELETE` and `TRUNCATE` on
//! the events from any role. toolkit-db connects a gear with one role, which
//! runs the migrations too, so the run-time role with `INSERT` and `SELECT`
//! only that D7 names is not there yet: the trigger and the chain carry the
//! rule until toolkit-db gives a gear a second role. Removing rows is the
//! retention task's (D9, a later step), which this trigger will then admit.
//!
//! Written for PostgreSQL 11 and later (the test server's): row triggers on a
//! partitioned table are `AFTER` ones there.
//!
//! `m0002` adds what reads the chains: the exports to an organization's SIEM
//! (D13) with the events they set aside, and the alerts the rules raise over
//! the trail (#1310) with each organization's rules and how far they read.

use toolkit_db::sea_orm_migration::prelude::*;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(m0001::Migration), Box::new(m0002::Migration)]
    }
}

mod m0001 {
    use toolkit_db::sea_orm_migration::prelude::*;
    use toolkit_db::sea_orm_migration::sea_orm;
    use toolkit_db::sea_orm_migration::sea_orm::ConnectionTrait;

    const ONLY_POSTGRES: &str = "studio-audit migrations: only PostgreSQL is supported";

    pub struct Migration;

    // Spelled out: the name is a schema-history key and must survive a rename
    // of this module.
    impl MigrationName for Migration {
        fn name(&self) -> &str {
            "m0001_audit_events"
        }
    }

    #[async_trait::async_trait]
    impl MigrationTrait for Migration {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            if manager.get_database_backend() != sea_orm::DatabaseBackend::Postgres {
                return Err(DbErr::Custom(ONLY_POSTGRES.to_owned()));
            }
            manager.get_connection().execute_unprepared(UP).await?;
            Ok(())
        }

        async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            if manager.get_database_backend() != sea_orm::DatabaseBackend::Postgres {
                return Err(DbErr::Custom(ONLY_POSTGRES.to_owned()));
            }
            manager.get_connection().execute_unprepared(DOWN).await?;
            Ok(())
        }
    }

    const UP: &str = r"
-- The events, partitioned by month on `at`. Unique on the event's id with
-- `at` (a key of a partitioned table holds its partition key): a resent event
-- is absorbed. `event` is the event as kept and hashed.
CREATE TABLE IF NOT EXISTS audit_events (
    id           UUID        NOT NULL,
    at           TIMESTAMPTZ NOT NULL,
    organization UUID        NOT NULL,
    seq          BIGINT      NOT NULL,
    hash         TEXT        NOT NULL,
    tenant       UUID        NOT NULL,
    person       TEXT,
    actor        UUID        NOT NULL,
    gear         TEXT        NOT NULL,
    action       TEXT        NOT NULL,
    outcome      TEXT        NOT NULL,
    event        JSONB       NOT NULL,
    PRIMARY KEY (id, at)
) PARTITION BY RANGE (at);

CREATE TABLE IF NOT EXISTS audit_events_default PARTITION OF audit_events DEFAULT;

-- Read by organization and time, by organization and action, by person, by
-- a party, and a chain in order.
CREATE INDEX IF NOT EXISTS audit_events_organization_at ON audit_events (organization, at);
CREATE INDEX IF NOT EXISTS audit_events_organization_action ON audit_events (organization, action, at);
CREATE INDEX IF NOT EXISTS audit_events_person ON audit_events (person, at);
CREATE INDEX IF NOT EXISTS audit_events_organization_seq ON audit_events (organization, seq);
CREATE INDEX IF NOT EXISTS audit_events_parties ON audit_events USING GIN ((event -> 'parties'));

-- Each chain's head: its last seq and hash. A write takes its organization's
-- row first, so one writer per organization at a time keeps seq gapless.
CREATE TABLE IF NOT EXISTS audit_chain_heads (
    organization UUID   PRIMARY KEY,
    seq          BIGINT NOT NULL,
    hash         TEXT   NOT NULL
);

-- Append-only, from any role.
CREATE OR REPLACE FUNCTION audit_events_append_only() RETURNS trigger
LANGUAGE plpgsql AS $fn$
BEGIN
    RAISE EXCEPTION 'audit_events is append-only: % refused', TG_OP
        USING ERRCODE = 'insufficient_privilege';
END
$fn$;

-- The months the store has kept events in; a new one makes its partition.
CREATE TABLE IF NOT EXISTS audit_months (
    month DATE PRIMARY KEY
);

CREATE OR REPLACE FUNCTION audit_events_month(p_month DATE) RETURNS void
LANGUAGE plpgsql AS $fn$
DECLARE
    m_start DATE := date_trunc('month', p_month)::date;
    m_name  TEXT := 'audit_events_' || to_char(date_trunc('month', p_month), 'YYYY_MM');
BEGIN
    IF to_regclass(m_name) IS NOT NULL THEN
        RETURN;
    END IF;
    EXECUTE format(
        'CREATE TABLE IF NOT EXISTS %I PARTITION OF audit_events FOR VALUES FROM (%L) TO (%L)',
        m_name,
        (m_start::timestamp AT TIME ZONE 'UTC'),
        ((m_start + INTERVAL '1 month')::timestamp AT TIME ZONE 'UTC'));
    -- A statement trigger is not a partition's from its parent: TRUNCATE
    -- of the partition itself is refused here.
    EXECUTE format(
        'CREATE TRIGGER audit_events_no_truncate BEFORE TRUNCATE ON %I '
        'FOR EACH STATEMENT EXECUTE FUNCTION audit_events_append_only()',
        m_name);
EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'audit: no partition for the month of %: %; its events go to audit_events_default',
        m_start, SQLERRM;
END
$fn$;

CREATE OR REPLACE FUNCTION audit_months_partition() RETURNS trigger
LANGUAGE plpgsql AS $fn$
BEGIN
    PERFORM audit_events_month(NEW.month);
    RETURN NULL;
END
$fn$;

DROP TRIGGER IF EXISTS audit_months_partition ON audit_months;
CREATE TRIGGER audit_months_partition AFTER INSERT ON audit_months
    FOR EACH ROW EXECUTE FUNCTION audit_months_partition();

-- A row trigger of the parent is each partition's too, those made later
-- included; a statement trigger is not, so TRUNCATE is refused on the parent,
-- the default partition and each month's (`audit_events_month`).
DROP TRIGGER IF EXISTS audit_events_append_only ON audit_events;
CREATE TRIGGER audit_events_append_only AFTER UPDATE OR DELETE ON audit_events
    FOR EACH ROW EXECUTE FUNCTION audit_events_append_only();
DROP TRIGGER IF EXISTS audit_events_no_truncate ON audit_events;
CREATE TRIGGER audit_events_no_truncate BEFORE TRUNCATE ON audit_events
    FOR EACH STATEMENT EXECUTE FUNCTION audit_events_append_only();
DROP TRIGGER IF EXISTS audit_events_no_truncate ON audit_events_default;
CREATE TRIGGER audit_events_no_truncate BEFORE TRUNCATE ON audit_events_default
    FOR EACH STATEMENT EXECUTE FUNCTION audit_events_append_only();

INSERT INTO audit_months (month) VALUES
    (date_trunc('month', now())::date),
    ((date_trunc('month', now()) + INTERVAL '1 month')::date),
    ((date_trunc('month', now()) + INTERVAL '2 months')::date)
ON CONFLICT (month) DO NOTHING;
";

    const DOWN: &str = r"
DROP TABLE IF EXISTS audit_events CASCADE;
DROP TABLE IF EXISTS audit_chain_heads;
DROP TABLE IF EXISTS audit_months;
DROP FUNCTION IF EXISTS audit_months_partition();
DROP FUNCTION IF EXISTS audit_events_month(DATE);
DROP FUNCTION IF EXISTS audit_events_append_only();
";
}

mod m0002 {
    use toolkit_db::sea_orm_migration::prelude::*;
    use toolkit_db::sea_orm_migration::sea_orm;
    use toolkit_db::sea_orm_migration::sea_orm::ConnectionTrait;

    const ONLY_POSTGRES: &str = "studio-audit migrations: only PostgreSQL is supported";

    pub struct Migration;

    impl MigrationName for Migration {
        fn name(&self) -> &str {
            "m0002_audit_exports_and_alerts"
        }
    }

    #[async_trait::async_trait]
    impl MigrationTrait for Migration {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            if manager.get_database_backend() != sea_orm::DatabaseBackend::Postgres {
                return Err(DbErr::Custom(ONLY_POSTGRES.to_owned()));
            }
            manager.get_connection().execute_unprepared(UP).await?;
            Ok(())
        }

        async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            if manager.get_database_backend() != sea_orm::DatabaseBackend::Postgres {
                return Err(DbErr::Custom(ONLY_POSTGRES.to_owned()));
            }
            manager.get_connection().execute_unprepared(DOWN).await?;
            Ok(())
        }
    }

    const UP: &str = r"
-- An organization's export to one SIEM connection: where in its chain it has
-- delivered to (`position`, a seq), and how the last tries went.
CREATE TABLE IF NOT EXISTS audit_exports (
    id                UUID        PRIMARY KEY,
    organization      UUID        NOT NULL,
    connection_id     UUID        NOT NULL,
    enabled           BOOLEAN     NOT NULL,
    position          BIGINT      NOT NULL,
    delivered_total   BIGINT      NOT NULL,
    dead_letters      BIGINT      NOT NULL,
    failures          INTEGER     NOT NULL,
    next_attempt_at   TIMESTAMPTZ NOT NULL,
    last_attempt_at   TIMESTAMPTZ,
    last_delivered_at TIMESTAMPTZ,
    last_error        TEXT,
    created_by        UUID        NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL,
    updated_at        TIMESTAMPTZ NOT NULL,
    UNIQUE (organization, connection_id)
);
CREATE INDEX IF NOT EXISTS audit_exports_due ON audit_exports (enabled, next_attempt_at);

-- An event a receiver refused on its own: set aside, the export moved past
-- it. The event stays in the chain.
CREATE TABLE IF NOT EXISTS audit_export_dead_letters (
    id           UUID        PRIMARY KEY,
    organization UUID        NOT NULL,
    export_id    UUID        NOT NULL,
    seq          BIGINT      NOT NULL,
    event_id     TEXT        NOT NULL,
    error        TEXT        NOT NULL,
    at           TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS audit_export_dead_letters_export ON audit_export_dead_letters (export_id, seq);

-- What a rule found: the events that tripped it, for the reviewers.
CREATE TABLE IF NOT EXISTS audit_alerts (
    id           UUID        PRIMARY KEY,
    organization UUID        NOT NULL,
    rule         TEXT        NOT NULL,
    key          TEXT        NOT NULL,
    at           TIMESTAMPTZ NOT NULL,
    first_seq    BIGINT      NOT NULL,
    last_seq     BIGINT      NOT NULL,
    events       JSONB       NOT NULL,
    summary      TEXT        NOT NULL,
    state        TEXT        NOT NULL,
    resolved_by  UUID,
    resolved_at  TIMESTAMPTZ,
    note         TEXT
);
CREATE INDEX IF NOT EXISTS audit_alerts_organization ON audit_alerts (organization, state, at);
CREATE INDEX IF NOT EXISTS audit_alerts_rule_key ON audit_alerts (organization, rule, key, at);

-- How far the rules have read each organization's chain.
CREATE TABLE IF NOT EXISTS audit_alert_cursors (
    organization UUID   PRIMARY KEY,
    seq          BIGINT NOT NULL
);

-- An organization's own rules, when it changed the defaults.
CREATE TABLE IF NOT EXISTS audit_alert_rules (
    organization UUID        PRIMARY KEY,
    rules        JSONB       NOT NULL,
    updated_by   UUID        NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL
);

-- A person's events with one client, for the new-client rule.
CREATE INDEX IF NOT EXISTS audit_events_person_client ON audit_events (organization, person, (event ->> 'client_label'), at);
";

    const DOWN: &str = r"
DROP INDEX IF EXISTS audit_events_person_client;
DROP TABLE IF EXISTS audit_alert_rules;
DROP TABLE IF EXISTS audit_alert_cursors;
DROP TABLE IF EXISTS audit_alerts;
DROP TABLE IF EXISTS audit_export_dead_letters;
DROP TABLE IF EXISTS audit_exports;
";
}
