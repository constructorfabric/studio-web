//! One PostgreSQL for the whole test process, shared by the core's tests and
//! the kits' (each crate once kept a copy of this file as its `test_pg`).
//!
//! Gears that keep tables test them against the engine the assembly actually
//! runs. Proving SQL on a different engine proves it about an engine we do not
//! ship, and the two places that tried it paid for it: `studio-documents` lost
//! a migration to `ADD COLUMN IF NOT EXISTS` being a Postgres extension, and to
//! a boolean that defaults `FALSE` here and `0` there.
//!
//! The server comes from Testcontainers — one per test process, started on
//! first use and thrown away with it. `cargo test` therefore needs a Docker
//! daemon and nothing else: no compose stack to remember, no environment to
//! export. `STUDIO_TEST_PG_DSN` still overrides it for pointing at a database
//! you already have; CI points every test process at one server that way.
//!
//! An edited migration always re-applies, which a long-lived server cannot
//! promise: its schema-history ledger says the migration already ran, so the
//! change silently does not take and the test either fails against the old
//! schema or, worse, passes against it. The migrated templates below are
//! keyed by the test binary for the same reason (see [`migrated_database`]).
//!
//! # Which to ask for
//!
//! [`shared_dsn`] hands out one database that every caller shares. Suites whose
//! rows are tenant-scoped want this: they take a fresh tenant per test and
//! never see each other.
//!
//! [`fresh_database`] creates a database of its own. Suites that read a whole
//! table — "exactly one row exists, and its ciphertext does not contain the
//! plaintext" — need it, because a shared table makes that assertion about
//! whatever else happened to be running.
//!
//! [`migrated_database`] is [`fresh_database`] with the suite's migrations
//! already applied: a copy of a template database migrated once per server
//! and test binary. Nextest runs every test in a process of its own, so a
//! suite that migrated "once" behind a `OnceCell` migrated once per test;
//! copying a template is a file copy on the server instead.
//!
//! [`shared_migration_lock`] serialises the suites that migrate the shared
//! database in place, across processes.

use std::future::Future;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::OnceLock;

use testcontainers::ContainerAsync;
use testcontainers::core::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use tokio::sync::OnceCell;
use uuid::Uuid;

static SERVER: OnceCell<Server> = OnceCell::const_new();

/// The name of the container this process started, for [`remove_at_exit`].
static CONTAINER_NAME: OnceLock<String> = OnceLock::new();

/// Prefix every container this harness starts carries, so a leftover can be
/// recognised from outside — `scripts/backend-check.sh` sweeps by it.
const NAME_PREFIX: &str = "cf-studio-test-pg";

struct Server {
    /// DSN of the database the container comes up with.
    dsn: String,
    /// Everything up to the database name, so another one can be addressed on
    /// the same server.
    base: String,
    /// Held so the borrow checker keeps the container alive for the process.
    ///
    /// It used to say "dropping the handle stops PostgreSQL", which was an
    /// intention this code could not carry out: the handle lives in a `static`,
    /// and **Rust never drops a `static`**. So `ContainerAsync::drop` — the
    /// only thing that removes the container — never ran, and every `cargo
    /// test` process that touched Postgres left a `postgres:11-alpine` running
    /// for good. Eighteen of them had accumulated on one machine before anybody
    /// noticed, because nothing about a passing test run says it leaked.
    ///
    /// [`remove_at_exit`] is what actually stops it now. `None` when
    /// `STUDIO_TEST_PG_DSN` pointed us at a server somebody else owns — and
    /// then nothing here removes anything, which is the point of pointing at
    /// one.
    _container: Option<ContainerAsync<Postgres>>,
}

/// Remove the container this process started.
///
/// Registered with the C runtime's exit hook, which the test harness reaches
/// (libtest ends in `std::process::exit`), and which is the only place left to
/// do this once the handle is in a `static`.
///
/// Everything about it is deliberately primitive. An exit hook runs after the
/// tokio runtimes are gone, so testcontainers' own async client is not
/// available to it; and the image the tests run in mounts the Docker socket but
/// ships no `docker` CLI (`scripts/backend-check.sh`), so shelling out would
/// silently do nothing. That leaves one synchronous HTTP request written by
/// hand onto the socket, which needs no dependency at all.
///
/// Best effort throughout: a failure here costs a stray container that the
/// sweep in `backend-check.sh` collects, while a panic in an exit hook would
/// turn a green test run red.
#[cfg(unix)]
extern "C" fn remove_at_exit() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    let Some(name) = CONTAINER_NAME.get() else {
        return;
    };
    let socket = std::env::var("DOCKER_HOST")
        .ok()
        .and_then(|host| host.strip_prefix("unix://").map(str::to_string))
        .unwrap_or_else(|| "/var/run/docker.sock".to_string());
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return;
    };
    let request = format!(
        "DELETE /containers/{name}?force=1&v=1 HTTP/1.1\r\n\
         Host: docker\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return;
    }
    // Read the answer out rather than dropping the socket on an unread reply:
    // the daemon does the removal while we are still connected, and hanging up
    // early is how "force=1" becomes "sometimes".
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
}

/// Windows cannot run these tests at all (no Docker socket to speak of), so
/// there is nothing to clean up and nothing to register.
#[cfg(not(unix))]
extern "C" fn remove_at_exit() {}

async fn server() -> &'static Server {
    SERVER
        .get_or_init(|| async {
            let (dsn, container) = match std::env::var("STUDIO_TEST_PG_DSN") {
                Ok(dsn) => (dsn, None),
                Err(_) => {
                    /*
                     * Named, and named uniquely.
                     *
                     * The name is what lets anything outside this process
                     * recognise the container as ours -- the exit hook below
                     * addresses it by name, and the sweep in
                     * `scripts/backend-check.sh` matches the prefix. The
                     * nanosecond suffix is not decoration: a stale container
                     * from a run that was killed would otherwise collide with a
                     * new process that happened to be given the same pid, and
                     * the collision surfaces as `start()` failing with "name
                     * already in use" -- a test failure with nothing to do with
                     * the test.
                     */
                    let name = format!(
                        "{NAME_PREFIX}-{}-{}",
                        std::process::id(),
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |since| since.subsec_nanos())
                    );
                    let container = Postgres::default()
                        .with_container_name(&name)
                        .start()
                        .await
                        .expect(
                            "start a PostgreSQL container -- these tests need a Docker daemon, \
                             or set STUDIO_TEST_PG_DSN to a database you already have",
                        );
                    // Registered only once there is something to remove, and
                    // only after the container exists: an exit hook that fires
                    // against a name nothing answers to is a wasted connection
                    // on every test run that never needed a database.
                    let _ = CONTAINER_NAME.set(name);
                    // SAFETY: `atexit` takes a plain `extern "C" fn` with no
                    // arguments and no captured state; ours reads one
                    // `OnceLock` and talks to a socket. Called once, because
                    // `get_or_init` runs this block once.
                    unsafe {
                        libc::atexit(remove_at_exit);
                    }
                    // Ask the container where it is rather than assuming
                    // localhost: when the tests themselves run inside a
                    // container, the published port is on the host, not on
                    // this loopback.
                    let host = container.get_host().await.expect("container host");
                    let port = container
                        .get_host_port_ipv4(5432)
                        .await
                        .expect("published port");
                    (
                        format!("postgres://postgres:postgres@{host}:{port}/postgres"),
                        Some(container),
                    )
                }
            };
            let base = dsn
                .rsplit_once('/')
                .map_or_else(|| dsn.clone(), |(base, _)| base.to_string());
            Server {
                dsn,
                base,
                _container: container,
            }
        })
        .await
}

/// The one database every caller shares. Scope your rows by tenant.
pub async fn shared_dsn() -> &'static str {
    &server().await.dsn
}

/// A plain client on the server's own database, with its connection driven
/// in the background. Raw tokio-postgres rather than a pool: `CREATE
/// DATABASE` cannot run in a transaction, which is the same reason
/// `database_bootstrap` reaches for this client instead of SeaORM.
async fn admin(server: &Server) -> (tokio_postgres::Client, tokio::task::JoinHandle<()>) {
    let (client, connection) = tokio_postgres::connect(&server.dsn, tokio_postgres::NoTls)
        .await
        .unwrap_or_else(|e| panic!("connect to {} failed: {e}", server.dsn));
    let pump = tokio::spawn(async move {
        if let Err(e) = connection.await {
            eprintln!("test PostgreSQL connection failed: {e}");
        }
    });
    (client, pump)
}

/// A database of this test's own, created on the shared server.
///
/// `prefix` only makes the name legible while the container is alive; a uuid
/// keeps it unique. Nothing drops it — the container goes at the end of the
/// process and takes every database with it.
pub async fn fresh_database(prefix: &str) -> String {
    create_database(prefix, None).await
}

/// A database of this test's own with `migrate` already applied to it.
///
/// The first caller on a server, per test binary and `prefix`, creates a
/// template database and runs `migrate` on it (handed the template's DSN);
/// every caller then gets a copy (`CREATE DATABASE … TEMPLATE …`), which
/// costs a file copy on the server instead of every migration. A
/// session-level advisory lock on the template's name makes "the first
/// caller" one process even when many test processes start at once.
///
/// The template is named after the test binary (its path, size and mtime),
/// not after the migrations: a rebuilt binary — an edited migration among
/// its changes — takes a template of its own, so a long-lived server never
/// hands out a schema an older build migrated. `migrate` must leave nothing
/// connected that it still needs: once it returns, the template is closed to
/// connections and whatever it left connected is ended, because a database
/// with a session open cannot be copied.
pub async fn migrated_database<F, Fut>(prefix: &str, migrate: F) -> String
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = ()>,
{
    let server = server().await;
    let template = format!("tpl_{prefix}_{}", binary_fingerprint());
    // PostgreSQL cuts a longer name short without an error, and the lookup
    // below would then never find the template it made.
    assert!(
        template.len() <= 63,
        "the template name {template} is longer than PostgreSQL's 63 bytes: shorten `{prefix}`"
    );
    let (client, pump) = admin(server).await;
    client
        .execute("SELECT pg_advisory_lock($1)", &[&lock_key(&template)])
        .await
        .unwrap_or_else(|e| panic!("lock the template {template}: {e}"));
    let exists = client
        .query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&template])
        .await
        .unwrap_or_else(|e| panic!("look for the template {template}: {e}"))
        .is_some();
    if !exists {
        // Built under another name and renamed when complete: a process that
        // dies mid-migration leaves a stray database, never a half-migrated
        // template that the next run would copy.
        let building = format!("tplb_{}", Uuid::new_v4().simple());
        client
            .batch_execute(&format!("CREATE DATABASE \"{building}\""))
            .await
            .unwrap_or_else(|e| panic!("create the template {building}: {e}"));
        migrate(format!("{}/{building}", server.base)).await;
        client
            .batch_execute(&format!(
                "ALTER DATABASE \"{building}\" ALLOW_CONNECTIONS false"
            ))
            .await
            .unwrap_or_else(|e| panic!("close the template {building}: {e}"));
        // The migration's pool may still hold sessions; nothing reconnects
        // now, and RENAME (as CREATE … TEMPLATE) waits for them to end.
        client
            .execute(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
                 WHERE datname = $1 AND pid <> pg_backend_pid()",
                &[&building],
            )
            .await
            .unwrap_or_else(|e| panic!("end the sessions on {building}: {e}"));
        client
            .batch_execute(&format!(
                "ALTER DATABASE \"{building}\" RENAME TO \"{template}\""
            ))
            .await
            .unwrap_or_else(|e| panic!("name the template {template}: {e}"));
    }
    client
        .execute("SELECT pg_advisory_unlock($1)", &[&lock_key(&template)])
        .await
        .unwrap_or_else(|e| panic!("unlock the template {template}: {e}"));
    drop(client);
    pump.abort();
    create_database(prefix, Some(&template)).await
}

/// Hold this across a migration of the database every test process shares
/// ([`shared_dsn`]): two suites migrating it at the same instant -- from two
/// processes, or two test binaries -- collide on the schema-history table
/// they both create. The lock is the server's, so it holds across processes;
/// it is released when the guard is dropped (its session ends).
pub async fn shared_migration_lock() -> MigrationLock {
    const NAME: &str = "studio-test-support shared database migration";
    let server = server().await;
    let (client, pump) = admin(server).await;
    client
        .execute("SELECT pg_advisory_lock($1)", &[&lock_key(NAME)])
        .await
        .unwrap_or_else(|e| panic!("take the migration lock: {e}"));
    MigrationLock {
        _client: client,
        pump,
    }
}

/// See [`shared_migration_lock`]: the session that holds the lock.
pub struct MigrationLock {
    _client: tokio_postgres::Client,
    pump: tokio::task::JoinHandle<()>,
}

impl Drop for MigrationLock {
    fn drop(&mut self) {
        // Ending the session releases the lock.
        self.pump.abort();
    }
}

async fn create_database(prefix: &str, template: Option<&str>) -> String {
    let server = server().await;
    let name = format!("{prefix}_{}", Uuid::new_v4().simple());
    let (client, pump) = admin(server).await;

    // The name is ours and uuid-shaped, so quoting is enough; there is no
    // parameter form for CREATE DATABASE.
    let sql = match template {
        Some(template) => format!("CREATE DATABASE \"{name}\" TEMPLATE \"{template}\""),
        None => format!("CREATE DATABASE \"{name}\""),
    };
    client
        .batch_execute(&sql)
        .await
        .unwrap_or_else(|e| panic!("create test database {name}: {e}"));

    drop(client);
    pump.abort();

    format!("{}/{name}", server.base)
}

/// The advisory lock key of a name: the same in every process.
fn lock_key(name: &str) -> i64 {
    let mut h = DefaultHasher::new();
    name.hash(&mut h);
    i64::from_ne_bytes(h.finish().to_ne_bytes())
}

/// This test binary, as a short hex string: its path, size and mtime. Every
/// process of one build agrees on it; a rebuild changes it.
fn binary_fingerprint() -> String {
    static FINGERPRINT: OnceLock<String> = OnceLock::new();
    FINGERPRINT
        .get_or_init(|| {
            let mut h = DefaultHasher::new();
            if let Ok(exe) = std::env::current_exe() {
                exe.hash(&mut h);
                if let Ok(meta) = std::fs::metadata(&exe) {
                    meta.len().hash(&mut h);
                    if let Ok(modified) = meta.modified() {
                        modified.hash(&mut h);
                    }
                }
            }
            format!("{:016x}", h.finish())
        })
        .clone()
}
