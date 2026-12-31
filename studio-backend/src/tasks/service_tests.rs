//! Enqueue against the engine the assembly runs: coalescing and idempotency
//! keys meeting in one table, under the unique index that keeps a key to one
//! run per tenant.
//!
//! The queue is started for real, because `TaskService` writes the run row and
//! its queue entry in one transaction. Its processor is a no-op that only acks,
//! so the run rows stay exactly as the test leaves them.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::OnceCell;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::outbox::{
    LeasedMessageHandler, MessageResult, OutboxHandle, OutboxMessage, Partitions,
    outbox_migrations_with_prefix,
};
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};

use super::*;
use crate::tasks::registry::{TaskContext, TaskHandler, TaskOutcome};
use crate::tasks::{TABLE_PREFIX, migrations::Migrator};

const TASK_TYPE: &str = "test.coalesce";

/// A handler so the task type is known; the dispatcher never reaches it,
/// because the queue here is drained by [`AckOnly`].
struct Idle;

#[async_trait]
impl TaskHandler for Idle {
    fn task_type(&self) -> &'static str {
        TASK_TYPE
    }
    async fn run(&self, _: &TaskContext) -> TaskOutcome {
        TaskOutcome::done("nothing")
    }
}

/// Takes queue entries off and touches no run row.
struct AckOnly;

#[async_trait]
impl LeasedMessageHandler for AckOnly {
    async fn handle(&self, _: &OutboxMessage) -> MessageResult {
        MessageResult::Ok
    }
}

static REGISTERED: OnceCell<()> = OnceCell::const_new();

/// A database of its own, migrated, and a service over a running queue.
async fn service(name: &str) -> (Arc<TaskService>, Db, OutboxHandle) {
    let (service, db, handle, _) = service_with_dsn(name).await;
    (service, db, handle)
}

async fn service_with_dsn(_name: &str) -> (Arc<TaskService>, Db, OutboxHandle, String) {
    REGISTERED
        .get_or_init(|| async {
            // Another suite in this process may have registered it first.
            let _ = registry::register(Arc::new(Idle));
        })
        .await;

    let dsn = crate::test_pg::migrated_database("studio_tasks", |dsn| async move {
        let conn = connect_db(&dsn, ConnectOpts::default())
            .await
            .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
        let mut migrations = Migrator::migrations();
        migrations.append(&mut outbox_migrations_with_prefix(TABLE_PREFIX).expect("prefix"));
        run_migrations_for_testing(&conn, migrations)
            .await
            .expect("run migrations");
    })
    .await;
    let conn = connect_db(&dsn, ConnectOpts::default())
        .await
        .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
    let db = DBProvider::<anyhow::Error>::new(conn).db();

    let handle = Outbox::builder(db.clone())
        .table_prefix(TABLE_PREFIX)
        .expect("prefix")
        .queue(
            QUEUE,
            Partitions::of(u16::try_from(PARTITIONS).unwrap_or(u16::MAX)),
        )
        .leased(AckOnly)
        .start()
        .await
        .expect("start the queue");
    let service = TaskService::new(db.clone(), Arc::clone(handle.outbox()));
    (service, db, handle, dsn)
}

fn ctx(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::new_v4())
        .subject_type("user")
        .subject_tenant_id(tenant)
        .build()
        .expect("security context")
}

fn run(tenant: Uuid, key: Option<&str>) -> NewRun<'_> {
    NewRun {
        tenant,
        task_type: TASK_TYPE,
        payload: json!({ "repo": "a/b" }),
        partition_key: Some("a/b"),
        idempotency_key: key,
        coalesce_queued: true,
        notify_workspace_id: None,
    }
}

/// What a run looks like once a processor has picked it up.
async fn start(db: &Db, tenant: Uuid, id: Uuid) {
    let conn = db.conn().expect("conn");
    entity::Entity::update_many()
        .secure()
        .scope_with(&AccessScope::for_tenant(tenant))
        .filter(Condition::all().add(entity::Column::Id.eq(id)))
        .col_expr(
            entity::Column::State,
            Expr::value(RunState::Running.as_str()),
        )
        .exec(&conn)
        .await
        .expect("mark running");
}

/// The gap this closes: a keyed request joined a waiting run that had no key,
/// the run then started, and the replay of that same request — which no longer
/// finds a WAITING run to join — must still answer the same run.
#[tokio::test]
async fn a_keyed_request_that_joins_a_waiting_run_finds_it_again_after_it_starts() {
    let (svc, db, handle) = service("tasks_coalesce_attach").await;
    let tenant = Uuid::new_v4();
    let ctx = ctx(tenant);

    let first = svc.enqueue(&ctx, run(tenant, None)).await.unwrap();
    assert_eq!(first.idempotency_key, None);

    let joined = svc.enqueue(&ctx, run(tenant, Some("k-1"))).await.unwrap();
    assert_eq!(
        joined.id, first.id,
        "the waiting run is joined, not duplicated"
    );
    assert_eq!(joined.idempotency_key.as_deref(), Some("k-1"));
    let stored = svc.get(&ctx, tenant, first.id).await.unwrap().unwrap();
    assert_eq!(
        stored.idempotency_key.as_deref(),
        Some("k-1"),
        "the key is on the row, not only in the answer"
    );

    start(&db, tenant, first.id).await;
    let replay = svc.enqueue(&ctx, run(tenant, Some("k-1"))).await.unwrap();
    assert_eq!(replay.id, first.id, "the replay answers the run it joined");

    // An unkeyed request now starts fresh work: nothing is waiting any more.
    let fresh = svc.enqueue(&ctx, run(tenant, None)).await.unwrap();
    assert_ne!(fresh.id, first.id);
    handle.stop().await;
}

/// Two different keys are two intents, even for the same payload while the
/// first is still waiting.
#[tokio::test]
async fn a_waiting_run_under_another_key_is_not_joined() {
    let (svc, _db, handle) = service("tasks_coalesce_other_key").await;
    let tenant = Uuid::new_v4();
    let ctx = ctx(tenant);

    let first = svc.enqueue(&ctx, run(tenant, Some("a"))).await.unwrap();
    let second = svc.enqueue(&ctx, run(tenant, Some("b"))).await.unwrap();
    assert_ne!(
        second.id, first.id,
        "a different key starts a run of its own"
    );
    assert_eq!(second.idempotency_key.as_deref(), Some("b"));

    // Each key still answers its own run.
    let replay_a = svc.enqueue(&ctx, run(tenant, Some("a"))).await.unwrap();
    let replay_b = svc.enqueue(&ctx, run(tenant, Some("b"))).await.unwrap();
    assert_eq!(replay_a.id, first.id);
    assert_eq!(replay_b.id, second.id);
    let stored = svc.get(&ctx, tenant, first.id).await.unwrap().unwrap();
    assert_eq!(
        stored.idempotency_key.as_deref(),
        Some("a"),
        "never re-keyed"
    );
    handle.stop().await;
}

/// A keyed request prefers the waiting run with no key over one that answers
/// to somebody else's key.
#[tokio::test]
async fn a_keyed_request_joins_the_unkeyed_waiting_run() {
    let (svc, _db, handle) = service("tasks_coalesce_prefer").await;
    let tenant = Uuid::new_v4();
    let ctx = ctx(tenant);

    let keyed = svc.enqueue(&ctx, run(tenant, Some("a"))).await.unwrap();
    // Not coalesced into `keyed`? It is: an unkeyed request joins any waiting
    // run. Make an unkeyed one by hand instead, with coalescing off.
    let unkeyed = svc
        .enqueue(
            &ctx,
            NewRun {
                coalesce_queued: false,
                ..run(tenant, None)
            },
        )
        .await
        .unwrap();
    assert_ne!(unkeyed.id, keyed.id);

    let joined = svc.enqueue(&ctx, run(tenant, Some("c"))).await.unwrap();
    assert_eq!(joined.id, unkeyed.id);
    handle.stop().await;
}

const GIVEN_UP_TYPE: &str = "test.outlives_its_lease";

/// What the handler below was told by the queue.
static TOLD: std::sync::Mutex<Vec<(Uuid, bool, String)>> = std::sync::Mutex::new(Vec::new());

/// A handler whose every attempt outlives the lease: the queue only ever
/// gives up on it, and tells it so.
struct OutlivesItsLease;

#[async_trait]
impl TaskHandler for OutlivesItsLease {
    fn task_type(&self) -> &'static str {
        GIVEN_UP_TYPE
    }
    fn max_attempts(&self) -> i16 {
        1
    }
    async fn run(&self, _: &TaskContext) -> TaskOutcome {
        TaskOutcome::done("never reached")
    }
    async fn ended_by_queue(&self, ended: &crate::tasks::registry::EndedByQueue<'_>) {
        TOLD.lock()
            .unwrap()
            .push((ended.run_id, ended.cancelled, ended.reason.to_owned()));
    }
}

/// research-faa4fdf8107a: a run given up on after a delivery that never
/// reported back is failed, its handler is told (so the build's record can
/// say so), and the run is found again by its key.
#[tokio::test]
async fn a_run_given_up_on_tells_its_handler_and_is_found_by_its_key() {
    let _ = registry::register(Arc::new(OutlivesItsLease));
    let (svc, db, handle) = service("tasks_given_up").await;
    let tenant = Uuid::new_v4();
    let ctx = ctx(tenant);
    let row = svc
        .enqueue(
            &ctx,
            NewRun {
                task_type: GIVEN_UP_TYPE,
                payload: json!({ "build_id": "research-1" }),
                coalesce_queued: false,
                ..run(tenant, Some("research-1"))
            },
        )
        .await
        .unwrap();
    start(&db, tenant, row.id).await;

    let ready = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let dispatcher = crate::tasks::dispatch::TaskDispatcher::new(
        db.clone(),
        tokio_util::sync::CancellationToken::new(),
        ready,
        Arc::new(toolkit::client_hub::ClientHub::new()),
    );
    // The second delivery: the first never reported back.
    let msg = OutboxMessage {
        partition_id: 0,
        seq: 1,
        payload: crate::tasks::encode_payload(tenant, row.id),
        payload_type: crate::tasks::PAYLOAD_TYPE.to_owned(),
        created_at: chrono::Utc::now(),
        attempts: 1,
    };
    assert!(matches!(
        dispatcher.handle(&msg).await,
        MessageResult::Reject(_)
    ));

    let stored = svc.get(&ctx, tenant, row.id).await.unwrap().unwrap();
    assert_eq!(stored.state, RunState::Failed.as_str());
    let told = TOLD.lock().unwrap().clone();
    let (id, cancelled, reason) = told
        .iter()
        .find(|(id, _, _)| *id == row.id)
        .expect("the handler was told");
    assert_eq!(*id, row.id);
    assert!(!cancelled);
    assert!(reason.contains("gave up after 1 deliveries"), "{reason}");

    let reached = crate::tasks::core_reached(&ctx, tenant).unwrap();
    let found =
        <TaskService as crate::tasks::TaskQueue>::run_by_key(svc.as_ref(), &reached, "research-1")
            .await
            .unwrap()
            .expect("found by its key");
    assert_eq!(found.id, row.id);
    assert_eq!(found.view.state, RunState::Failed);
    assert_eq!(found.payload["build_id"], "research-1");
    handle.stop().await;
}

/// A platform administrator's sync of an organization's project is filed
/// under the organization (2026-11-24), not their home, the root. Polled
/// without the tenant it is still theirs to read, and nobody else's.
#[tokio::test]
async fn a_run_filed_under_an_organization_is_found_for_whoever_asked_for_it() {
    let (svc, _db, handle) = service("tasks_requested_by").await;
    let root = Uuid::from_u128(1);
    let org = Uuid::new_v4();
    let admin = ctx(root);

    let row = svc.enqueue(&admin, run(org, None)).await.unwrap();
    assert_eq!(row.tenant_id, org, "filed under the organization");
    assert_eq!(
        row.requested_by,
        admin.subject_id(),
        "asked by the administrator"
    );

    assert!(
        svc.get(&admin, root, row.id).await.unwrap().is_none(),
        "not in the administrator's home"
    );
    let theirs = svc.get_requested(admin.subject_id(), row.id).await.unwrap();
    assert_eq!(theirs.map(|r| r.tenant_id), Some(org));
    assert!(
        svc.get_requested(Uuid::new_v4(), row.id)
            .await
            .unwrap()
            .is_none(),
        "somebody else's run is not found by its id"
    );
    handle.stop().await;
}

/// Cancel and retry act in the tenant the run is filed in, which the REST
/// layer finds for the requester as GET does: the organization, not the
/// administrator's home.
#[tokio::test]
async fn a_run_filed_under_an_organization_is_cancelled_and_retried_there() {
    let (svc, _db, handle) = service("tasks_requested_control").await;
    let root = Uuid::from_u128(1);
    let org = Uuid::new_v4();
    let admin = ctx(root);

    let row = svc.enqueue(&admin, run(org, None)).await.unwrap();
    assert!(
        svc.cancel(&admin, root, row.id).await.is_err(),
        "not in the administrator's home"
    );
    let filed = svc
        .get_requested(admin.subject_id(), row.id)
        .await
        .unwrap()
        .expect("found for its requester")
        .tenant_id;
    let cancelled = svc.cancel(&admin, filed, row.id).await.unwrap();
    assert!(cancelled.cancel_requested);
    let refused = svc.retry(&admin, filed, row.id).await.unwrap_err();
    assert!(
        format!("{refused:#}").contains("has not given up yet"),
        "found, and refused for its state, not for its tenant: {refused:#}"
    );
    handle.stop().await;
}

/// A project's Sources tab asks for the runs of that project only: the
/// listing matches `payload.project_id` and leaves the organization's other
/// runs, and runs that name no project, out.
#[tokio::test]
async fn the_listing_narrows_to_the_runs_that_name_a_project() {
    let (svc, _db, handle) = service("tasks_list_by_project").await;
    let org = Uuid::new_v4();
    let caller = ctx(org);
    let project = Uuid::new_v4();
    let other = Uuid::new_v4();
    let of = |project: Option<Uuid>, repo: &'static str| NewRun {
        tenant: org,
        task_type: TASK_TYPE,
        payload: match project {
            Some(p) => json!({ "project_id": p.to_string(), "repo_full_path": repo }),
            None => json!({ "repo_full_path": repo }),
        },
        partition_key: Some(repo),
        idempotency_key: None,
        coalesce_queued: false,
        notify_workspace_id: None,
    };
    let mine = svc
        .enqueue(&caller, of(Some(project), "a/one"))
        .await
        .unwrap();
    svc.enqueue(&caller, of(Some(other), "a/two"))
        .await
        .unwrap();
    svc.enqueue(&caller, of(None, "a/three")).await.unwrap();

    let query = RunQuery {
        project_id: Some(project),
        limit: 50,
        ..RunQuery::default()
    };
    let (rows, total) = svc.list(&caller, &[org], &query).await.unwrap();
    assert_eq!(total, 1);
    assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![mine.id]);

    let (all, total) = svc
        .list(
            &caller,
            &[org],
            &RunQuery {
                limit: 50,
                ..RunQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (all.len(), total),
        (3, 3),
        "unfiltered, every run is listed"
    );
    handle.stop().await;
}

/// studio-web#1077: the Overview reads each tenant's newest runs, one
/// statement a tenant, where the listing's page came with a COUNT of the
/// tenant's whole history that the Overview threw away.
#[tokio::test]
async fn the_newest_runs_are_one_read_a_tenant_and_no_count() {
    let (svc, _db, handle, dsn) = service_with_dsn("tasks_newest_runs").await;
    let tenants: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
    for t in &tenants {
        for i in 0..130 {
            let repo = format!("a/{i}");
            svc.enqueue(
                &ctx(*t),
                NewRun {
                    tenant: *t,
                    task_type: TASK_TYPE,
                    payload: json!({ "repo": repo }),
                    partition_key: Some(&repo),
                    idempotency_key: None,
                    coalesce_queued: false,
                    notify_workspace_id: None,
                },
            )
            .await
            .unwrap();
        }
    }
    let (recorder, db) = crate::test_sql::Recorder::connect(&dsn).await;
    let measured = TaskService::new(db, Arc::clone(handle.outbox()));
    let sorted = |mut ids: Vec<Uuid>| {
        ids.sort();
        ids
    };

    recorder.clear();
    let mut paged = Vec::new();
    for t in &tenants {
        let query = RunQuery {
            limit: 100,
            ..RunQuery::default()
        };
        let (rows, _) = measured.list(&ctx(*t), &[*t], &query).await.unwrap();
        paged.push(sorted(rows.into_iter().map(|r| r.id).collect()));
    }
    let before = recorder.tally().await;

    recorder.clear();
    let mut newest = Vec::new();
    for t in &tenants {
        let rows = measured.newest(*t, 100).await.unwrap();
        newest.push(sorted(rows.into_iter().map(|r| r.id).collect()));
    }
    let after = recorder.tally().await;
    println!("runs paged (before #1077): {before}");
    println!("runs newest: {after}");

    assert_eq!(paged, newest, "the same runs");
    assert_eq!(before.statements, 2 * tenants.len());
    assert_eq!(after.statements, tenants.len(), "one statement a tenant");
    assert_eq!(after.rows, 100 * tenants.len() as u64);
}
