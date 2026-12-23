//! What a read costs the database: the statements it runs and the rows each
//! one returns, counted on a test pool (studio-web#1077).
//!
//! The portal's reads went 5-10x slower when what they count moved into the
//! read model, because a count became "read every object of the type for
//! every project, then count them here". Nothing about a passing test says
//! how many rows it read, so the guards on those reads fix the two numbers
//! that changed: statements per call and rows they return.
//!
//! [`Recorder::connect`] hands out a pool whose every statement is kept, with
//! its parameters (`toolkit_db`'s metric callback, its `test-support`
//! feature). [`Recorder::tally`] then asks Postgres how many rows each kept
//! `SELECT` returns, by running it again inside a `COUNT(*)`: the rows the
//! statement handed to the gear, which is what the stand's log reported
//! ("returning 15 208 rows"). Writes are counted as statements, not rows.

use std::sync::{Arc, Mutex};

use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use toolkit_db::{ConnectOpts, Db, connect_db_with_metric_callback};

/// The statements a test pool ran, kept until [`Self::clear`].
pub struct Recorder {
    dsn: String,
    seen: Arc<Mutex<Vec<Statement>>>,
}

/// What [`Recorder::tally`] found.
#[derive(Debug, Clone, Default)]
pub struct Tally {
    /// Statements run, reads and writes.
    pub statements: usize,
    /// Rows the reads returned, all of them together.
    pub rows: u64,
    /// The most rows one read returned.
    pub widest: u64,
    /// Each statement's first words and the rows it returned (0 for a write).
    pub each: Vec<(String, u64)>,
}

impl std::fmt::Display for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "{} statements, {} rows (widest {})",
            self.statements, self.rows, self.widest
        )?;
        for (sql, rows) in &self.each {
            writeln!(f, "  {rows:>6}  {sql}")?;
        }
        Ok(())
    }
}

impl Recorder {
    /// A pool on `dsn` whose statements this recorder keeps.
    pub async fn connect(dsn: &str) -> (Self, Db) {
        let seen: Arc<Mutex<Vec<Statement>>> = Arc::default();
        let keep = Arc::clone(&seen);
        let db = connect_db_with_metric_callback(dsn, ConnectOpts::default(), move |info| {
            if let Ok(mut seen) = keep.lock() {
                seen.push(info.statement.clone());
            }
        })
        .await
        .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
        (
            Self {
                dsn: dsn.to_string(),
                seen,
            },
            db,
        )
    }

    /// Forget what was run so far: the fixture's writes, say.
    pub fn clear(&self) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.clear();
        }
    }

    /// The statements run since the last [`Self::clear`], and the rows each
    /// read returns now.
    pub async fn tally(&self) -> Tally {
        let taken: Vec<Statement> = self.seen.lock().map(|s| s.clone()).unwrap_or_default();
        let conn = Database::connect(self.dsn.as_str())
            .await
            .unwrap_or_else(|e| panic!("connect to {} failed: {e}", self.dsn));
        let mut tally = Tally {
            statements: taken.len(),
            ..Tally::default()
        };
        for stmt in taken {
            let head = stmt.sql.trim_start();
            let is_read = head
                .get(..6)
                .is_some_and(|w| w.eq_ignore_ascii_case("select"))
                || head
                    .get(..4)
                    .is_some_and(|w| w.eq_ignore_ascii_case("with"));
            let rows = if is_read {
                let counted = Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("SELECT COUNT(*) AS n FROM ({}) AS counted", stmt.sql),
                    stmt.values.clone().map(|v| v.0).unwrap_or_default(),
                );
                conn.query_one_raw(counted)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|row| row.try_get::<i64>("", "n").ok())
                    .map_or(0, |n| u64::try_from(n).unwrap_or(0))
            } else {
                0
            };
            tally.rows += rows;
            tally.widest = tally.widest.max(rows);
            tally
                .each
                .push((head.chars().take(140).collect::<String>(), rows));
        }
        tally
    }
}
