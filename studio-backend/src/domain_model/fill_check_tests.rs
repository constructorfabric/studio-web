//! The fill check a query asks before it reads the read model
//! (studio-web#1350): one at a time per tenant, under a short budget, and a
//! failure that keeps a tenant seen filled lately on the read model instead
//! of sending it to the graph. No database: the check is a closure here.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::{FILLED_CHECK_BUDGET, FILLED_GRACE, FillState, Filled};

/// Make the tenant's trust run out, as [`super::FILLED_TTL`] passing would.
fn expire_trust(fills: &FillState, tenant: Uuid) {
    fills
        .filled_seen
        .lock()
        .unwrap()
        .insert(tenant, Instant::now());
}

/// Date the tenant's last confirmation `ago` back.
fn confirmed_ago(fills: &FillState, tenant: Uuid, ago: Duration) {
    let at = Instant::now()
        .checked_sub(ago)
        .expect("the clock reaches back that far");
    fills.filled_confirmed.lock().unwrap().insert(tenant, at);
}

async fn failing() -> anyhow::Result<bool> {
    Err(anyhow::anyhow!("pool timed out"))
}

#[tokio::test]
async fn concurrent_queries_share_one_check() {
    let fills = Arc::new(FillState::default());
    let tenant = Uuid::new_v4();
    let asked = Arc::new(AtomicUsize::new(0));
    let mut joins = Vec::new();
    for _ in 0..20 {
        let fills = Arc::clone(&fills);
        let asked = Arc::clone(&asked);
        joins.push(tokio::spawn(async move {
            fills
                .filled(tenant, || async move {
                    asked.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    Ok(true)
                })
                .await
        }));
    }
    for j in joins {
        assert_eq!(j.await.unwrap(), Filled::Yes);
    }
    assert_eq!(
        asked.load(Ordering::SeqCst),
        1,
        "one read for twenty queries"
    );
    // And the answer is trusted: the next query asks nothing.
    let again = fills
        .filled(tenant, || async { panic!("asked again within FILLED_TTL") })
        .await;
    assert_eq!(again, Filled::Yes);
}

#[tokio::test]
async fn a_failed_check_keeps_a_tenant_seen_filled_lately_on_the_read_model() {
    let fills = FillState::default();
    let tenant = Uuid::new_v4();
    fills.note_filled(tenant);
    expire_trust(&fills, tenant);
    assert_eq!(fills.filled(tenant, failing).await, Filled::Yes);
    // For the grace window nothing asks the table again: the queue that
    // failed the check is not fed more of them.
    let asked = AtomicUsize::new(0);
    for _ in 0..5 {
        let got = fills
            .filled(tenant, || async {
                asked.fetch_add(1, Ordering::SeqCst);
                Ok(true)
            })
            .await;
        assert_eq!(got, Filled::Yes);
    }
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    let until = *fills.filled_seen.lock().unwrap().get(&tenant).unwrap();
    assert!(until > Instant::now() + FILLED_GRACE - Duration::from_secs(5));
}

#[tokio::test]
async fn a_check_past_its_budget_counts_as_failed() {
    let fills = FillState::default();
    let seen = Uuid::new_v4();
    fills.note_filled(seen);
    expire_trust(&fills, seen);
    let slow = || async {
        tokio::time::sleep(FILLED_CHECK_BUDGET * 4).await;
        Ok(true)
    };
    let started = Instant::now();
    assert_eq!(fills.filled(seen, slow).await, Filled::Yes);
    assert!(
        started.elapsed() < FILLED_CHECK_BUDGET * 3,
        "gave up at the budget"
    );
    // A tenant never seen filled goes to the graph, and starts no fill.
    let unseen = Uuid::new_v4();
    assert_eq!(fills.filled(unseen, slow).await, Filled::Unknown);
}

#[tokio::test]
async fn a_failed_check_sends_a_tenant_not_seen_lately_to_the_graph() {
    let fills = FillState::default();
    let tenant = Uuid::new_v4();
    fills.note_filled(tenant);
    expire_trust(&fills, tenant);
    confirmed_ago(&fills, tenant, FILLED_GRACE + Duration::from_secs(1));
    assert_eq!(fills.filled(tenant, failing).await, Filled::Unknown);
}

#[tokio::test]
async fn a_withdrawal_ends_the_grace() {
    let fills = FillState::default();
    let tenant = Uuid::new_v4();
    fills.note_filled(tenant);
    // What `IndexedDomainStore::withdraw` does.
    fills.bump(tenant);
    fills.forget_filled(tenant);
    assert_eq!(fills.filled(tenant, failing).await, Filled::Unknown);
}

#[tokio::test]
async fn a_withdrawal_during_the_check_wins_over_its_answer() {
    let fills = FillState::default();
    let tenant = Uuid::new_v4();
    let got = fills
        .filled(tenant, || async {
            // The table said filled, then a write the rows missed withdrew it.
            fills.bump(tenant);
            fills.forget_filled(tenant);
            Ok(true)
        })
        .await;
    assert_eq!(got, Filled::Unknown);
    assert!(!fills.seen_filled(tenant));
}

#[tokio::test]
async fn an_unfilled_tenant_is_asked_each_time() {
    let fills = FillState::default();
    let tenant = Uuid::new_v4();
    let asked = AtomicUsize::new(0);
    for _ in 0..3 {
        let got = fills
            .filled(tenant, || async {
                asked.fetch_add(1, Ordering::SeqCst);
                Ok(false)
            })
            .await;
        assert_eq!(got, Filled::No);
    }
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}
