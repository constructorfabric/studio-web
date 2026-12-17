use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;
use studio_kit_ports::audit::AuditEvent;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{Bounds, Buffer, EVENTS_DROPPED};
use crate::recorder::{Resolve, Resolver};
use crate::store::{Keep, Kept};

const ORG: Uuid = Uuid::from_u128(0x0A);
const PROJECT: Uuid = Uuid::from_u128(0x0B);

/// A store that fails its first `fails` calls, then keeps.
#[derive(Default)]
struct Flaky {
    fails: AtomicUsize,
    kept: Mutex<Vec<Kept>>,
}

impl Flaky {
    fn failing(n: usize) -> Arc<Self> {
        let s = Self::default();
        s.fails.store(n, Ordering::SeqCst);
        Arc::new(s)
    }
    fn kept(&self) -> Vec<Kept> {
        self.kept.lock().unwrap().clone()
    }
}

#[async_trait]
impl Keep for Flaky {
    async fn keep(&self, events: Vec<Kept>) -> anyhow::Result<u64> {
        if self
            .fails
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            anyhow::bail!("the store does not answer");
        }
        let n = events.len() as u64;
        self.kept.lock().unwrap().extend(events);
        Ok(n)
    }
}

/// The project is under the organization; everything else under none.
struct Tree;

#[async_trait]
impl Resolve for Tree {
    async fn organization_of(&self, tenant: Uuid) -> anyhow::Result<Option<Uuid>> {
        Ok((tenant == PROJECT || tenant == ORG).then_some(ORG))
    }
    async fn person_of(&self, _ctx: &SecurityContext) -> Option<String> {
        Some("person-1".to_owned())
    }
}

fn resolver() -> Resolver {
    Resolver::new(Arc::new(Tree))
}

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x7A5))
        .subject_type("user")
        .subject_tenant_id(ORG)
        .build()
        .expect("security context")
}

fn event() -> AuditEvent {
    AuditEvent::new(&ctx(), PROJECT, "studio-test", "thing.noted").with(json!({ "version": 1 }))
}

fn bounds() -> Bounds {
    Bounds {
        capacity: 10,
        batch: 10,
        retry_for: Duration::from_secs(900),
        pause: Duration::from_millis(1),
        max_pause: Duration::from_millis(2),
    }
}

#[tokio::test]
async fn a_failed_batch_is_retried_whole_and_kept_once_the_store_answers() {
    let buffer = Buffer::new(bounds());
    let store = Flaky::failing(1);
    let resolver = resolver();
    let sent = event();
    buffer.push(ctx(), sent.clone());

    assert!(buffer.flush_once(&resolver, store.as_ref()).await.is_err());
    assert_eq!(buffer.state().buffered, 1, "held for the next try");
    assert!(buffer.state().last_error.is_some());

    assert!(buffer.flush_once(&resolver, store.as_ref()).await.unwrap());
    let kept = store.kept();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].event.id, sent.id, "the same event, by its id");
    assert_eq!(
        kept[0].organization, ORG,
        "filed under the project's organization"
    );
    assert_eq!(kept[0].person.as_deref(), Some("person-1"));
    let state = buffer.state();
    assert_eq!((state.buffered, state.kept_total), (0, 1));
    assert!(state.last_kept_at.is_some());
}

#[tokio::test]
async fn a_full_buffer_drops_and_counts_and_the_trail_says_so_per_organization() {
    let buffer = Buffer::new(Bounds {
        capacity: 2,
        ..bounds()
    });
    let store = Flaky::failing(0);
    let resolver = resolver();
    for _ in 0..3 {
        buffer.push(ctx(), event());
    }
    assert_eq!(buffer.state().buffered, 2);
    assert_eq!(buffer.state().dropped_total, 1);

    assert!(buffer.flush_once(&resolver, store.as_ref()).await.unwrap());
    let kept = store.kept();
    let dropped: Vec<&Kept> = kept
        .iter()
        .filter(|k| k.event.action == EVENTS_DROPPED)
        .collect();
    assert_eq!(dropped.len(), 1, "one event for the organization");
    assert_eq!(dropped[0].organization, ORG);
    assert_eq!(dropped[0].event.tenant, ORG);
    assert_eq!(dropped[0].event.detail, json!({ "count": 1 }));
    assert_eq!(dropped[0].event.gear, crate::GEAR);
    assert_eq!(kept.len(), 3, "the two held, and the count");
}

#[tokio::test]
async fn an_event_past_the_retry_window_is_dropped_and_its_count_waits_for_the_store() {
    let buffer = Buffer::new(Bounds {
        retry_for: Duration::ZERO,
        ..bounds()
    });
    let resolver = resolver();
    buffer.push(ctx(), event());
    buffer.push(ctx(), event());

    // The store still does not answer: the count is not lost.
    let down = Flaky::failing(usize::MAX);
    assert!(!buffer.flush_once(&resolver, down.as_ref()).await.unwrap());
    let state = buffer.state();
    assert_eq!((state.buffered, state.dropped_total), (0, 2));
    assert!(state.last_error.is_some(), "the count was not written");

    let up = Flaky::failing(0);
    buffer.flush_once(&resolver, up.as_ref()).await.unwrap();
    let kept = up.kept();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].event.action, EVENTS_DROPPED);
    assert_eq!(kept[0].event.detail, json!({ "count": 2 }));
    assert!(buffer.state().last_error.is_none());

    // Said once: nothing more to say on the next flush.
    buffer.flush_once(&resolver, up.as_ref()).await.unwrap();
    assert_eq!(up.kept().len(), 1);
}

#[tokio::test]
async fn the_flusher_keeps_what_is_pushed_and_stops_when_told() {
    let buffer = Arc::new(Buffer::new(bounds()));
    let store = Flaky::failing(2);
    let stop = tokio_util::sync::CancellationToken::new();
    let running = tokio::spawn(Arc::clone(&buffer).run(
        Arc::new(resolver()),
        Arc::clone(&store) as Arc<dyn Keep>,
        stop.clone(),
    ));
    buffer.push(ctx(), event());
    for _ in 0..200 {
        if !store.kept().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(store.kept().len(), 1, "kept after two failed tries");
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("the flusher stops")
        .expect("the flusher did not panic");
}
