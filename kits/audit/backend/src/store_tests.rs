//! The store against PostgreSQL ([`crate::test_pg`]), migrated as the gear
//! migrates it: a resent event is kept once, a chain links each event to
//! the last with no gap in `seq` under concurrent writers, and the trail
//! refuses `UPDATE`, `DELETE` and `TRUNCATE` (ADR-0092 D7, D8).

use std::sync::Arc;

use studio_kit_ports::audit::AuditEvent;
use tokio::sync::OnceCell;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{Keep, Kept, Store};
use crate::chain;
use crate::migrations::Migrator;

static DSN: OnceCell<String> = OnceCell::const_new();

async fn dsn() -> &'static str {
    DSN.get_or_init(|| async {
        crate::test_pg::migrated_database("audit_store", |dsn| async move {
            let conn = connect_db(&dsn, ConnectOpts::default())
                .await
                .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
            run_migrations_for_testing(&conn, Migrator::migrations())
                .await
                .expect("run migrations");
        })
        .await
    })
    .await
}

async fn store() -> Arc<Store> {
    let conn = connect_db(dsn().await, ConnectOpts::default())
        .await
        .expect("connect");
    Arc::new(Store::new(DBProvider::<anyhow::Error>::new(conn).db()))
}

fn ctx(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x5e))
        .subject_tenant_id(tenant)
        .build()
        .unwrap()
}

fn kept(organization: Uuid, action: &str) -> Kept {
    Kept {
        event: AuditEvent::new(&ctx(organization), organization, "studio-test", action)
            .on("thing-1"),
        organization,
        person: Some("person-1".to_owned()),
    }
}

/// `organization`'s whole chain holds, from its first event to its head,
/// and its `seq` runs 1, 2, ... with no gap. Answers its length.
async fn holds(store: &Store, organization: Uuid) -> usize {
    let links = store.chain(organization, 0, 10_000).await.unwrap();
    let seqs: Vec<i64> = links.iter().map(|l| l.seq).collect();
    let expected: Vec<i64> = (1..=i64::try_from(links.len()).unwrap()).collect();
    assert_eq!(seqs, expected, "a gap in seq");
    assert_eq!(
        chain::first_break(
            chain::GENESIS,
            links.iter().map(|l| (l.seq, l.hash.as_str(), &l.record))
        ),
        None,
        "the chain breaks"
    );
    let head = store.head(organization).await.unwrap();
    assert_eq!(head.seq, i64::try_from(links.len()).unwrap());
    assert_eq!(
        head.hash,
        links
            .last()
            .map_or(chain::GENESIS.to_owned(), |l| l.hash.clone())
    );
    links.len()
}

#[tokio::test]
async fn a_resent_event_is_kept_once() {
    let store = store().await;
    let org = Uuid::new_v4();
    let first = kept(org, "thing.noted");
    assert_eq!(store.keep(vec![first.clone()]).await.unwrap(), 1);
    // A retry sends the same id: nothing new, no seq taken.
    assert_eq!(store.keep(vec![first.clone()]).await.unwrap(), 0);
    let second = kept(org, "thing.noted");
    assert_eq!(
        store
            .keep(vec![first.clone(), second.clone(), second])
            .await
            .unwrap(),
        1
    );
    assert_eq!(holds(&store, org).await, 2);
    let links = store.chain(org, 0, 10).await.unwrap();
    assert_eq!(links[0].record["id"], first.event.id.to_string());
    assert_eq!(links[0].record["person"], "person-1");
    assert_eq!(links[0].record["organization"], org.to_string());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_keep_one_gapless_chain_per_organization() {
    let store = store().await;
    let (one, two) = (Uuid::new_v4(), Uuid::new_v4());
    let mut writers = Vec::new();
    for w in 0..8 {
        let store = Arc::clone(&store);
        let org = if w % 2 == 0 { one } else { two };
        writers.push(tokio::spawn(async move {
            for _ in 0..20 {
                // Some batches span both chains.
                let mut batch = vec![kept(org, "thing.noted")];
                if w % 4 == 0 {
                    batch.push(kept(two, "thing.noted"));
                }
                store.keep(batch).await.unwrap();
            }
        }));
    }
    for w in writers {
        w.await.unwrap();
    }
    assert_eq!(holds(&store, one).await, 4 * 20);
    assert_eq!(holds(&store, two).await, 4 * 20 + 2 * 20);
}

#[tokio::test]
async fn the_trail_refuses_update_delete_and_truncate() {
    let store = store().await;
    let org = Uuid::new_v4();
    store.keep(vec![kept(org, "thing.noted")]).await.unwrap();

    let (client, connection) = tokio_postgres::connect(dsn().await, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(connection);
    let now = time::OffsetDateTime::now_utc();
    let partition = format!(
        "audit_events_{:04}_{:02}",
        now.year(),
        u8::from(now.month())
    );
    for sql in [
        format!("UPDATE audit_events SET action = 'thing.changed' WHERE organization = '{org}'"),
        format!("DELETE FROM audit_events WHERE organization = '{org}'"),
        format!("UPDATE {partition} SET action = 'thing.changed' WHERE organization = '{org}'"),
        format!("DELETE FROM {partition} WHERE organization = '{org}'"),
        "TRUNCATE audit_events".to_owned(),
        format!("TRUNCATE {partition}"),
        "TRUNCATE audit_events_default".to_owned(),
    ] {
        let err = client.batch_execute(&sql).await.expect_err(&sql);
        assert!(format!("{err:?}").contains("append-only"), "{sql}: {err:?}");
    }
    assert_eq!(holds(&store, org).await, 1, "nothing changed");
}
