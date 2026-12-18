use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use studio_kit_ports::audit::{AuditEvent, AuditRecorder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{Recorder, Resolve, Resolver};
use crate::buffer::{Bounds, Buffer};
use crate::store::{Keep, Kept};

const ORG: Uuid = Uuid::from_u128(0x0A);
const WORKSPACE: Uuid = Uuid::from_u128(0x0C);
const STRAY: Uuid = Uuid::from_u128(0x0D);

#[derive(Default)]
struct Memory {
    kept: Mutex<Vec<Kept>>,
}

#[async_trait]
impl Keep for Memory {
    async fn keep(&self, events: Vec<Kept>) -> anyhow::Result<u64> {
        let n = events.len() as u64;
        self.kept.lock().unwrap().extend(events);
        Ok(n)
    }
}

/// Counts what it is asked, so the cache can be seen.
#[derive(Default)]
struct Counting {
    asked: AtomicUsize,
}

#[async_trait]
impl Resolve for Counting {
    async fn organization_of(&self, tenant: Uuid) -> anyhow::Result<Option<Uuid>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok((tenant == WORKSPACE || tenant == ORG).then_some(ORG))
    }
    async fn person_of(&self, ctx: &SecurityContext) -> Option<String> {
        (ctx.subject_type() == Some("user")).then(|| "person-1".to_owned())
    }
}

fn ctx(kind: &str) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x7A5))
        .subject_type(kind)
        .subject_tenant_id(ORG)
        .build()
        .expect("security context")
}

fn recorder(resolve: Arc<Counting>) -> (Recorder, Arc<Memory>, Arc<Buffer>) {
    let store = Arc::new(Memory::default());
    let buffer = Arc::new(Buffer::new(Bounds::default()));
    let r = Recorder::new(
        Arc::new(Resolver::new(resolve)),
        Arc::clone(&store) as Arc<dyn Keep>,
        Arc::clone(&buffer),
    );
    (r, store, buffer)
}

#[tokio::test]
async fn a_gated_attempt_is_kept_now_under_its_organization_with_the_person() {
    let (r, store, buffer) = recorder(Arc::new(Counting::default()));
    let event = AuditEvent::new(&ctx("user"), WORKSPACE, "studio-test", "thing.granted");
    r.record(&ctx("user"), vec![event.clone()]).await.unwrap();
    let kept = store.kept.lock().unwrap().clone();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].event, event);
    assert_eq!(kept[0].organization, ORG);
    assert_eq!(kept[0].person.as_deref(), Some("person-1"));
    assert_eq!(buffer.state().buffered, 0, "not through the buffer");
}

#[tokio::test]
async fn a_noted_event_waits_in_the_buffer() {
    let (r, store, buffer) = recorder(Arc::new(Counting::default()));
    let event = AuditEvent::new(&ctx("user"), WORKSPACE, "studio-test", "thing.noted");
    r.note(&ctx("user"), vec![event]).await.unwrap();
    assert!(store.kept.lock().unwrap().is_empty());
    assert_eq!(buffer.state().buffered, 1);
}

#[tokio::test]
async fn a_tenant_under_no_organization_is_a_chain_of_its_own_and_a_gear_has_no_person() {
    let (r, store, _) = recorder(Arc::new(Counting::default()));
    let event = AuditEvent::new(&ctx("service"), STRAY, "studio-test", "thing.granted");
    r.record(&ctx("service"), vec![event]).await.unwrap();
    let kept = store.kept.lock().unwrap().clone();
    assert_eq!(kept[0].organization, STRAY);
    assert_eq!(kept[0].person, None);
}

#[tokio::test]
async fn an_organization_is_asked_once_and_remembered() {
    let resolve = Arc::new(Counting::default());
    let (r, _, _) = recorder(Arc::clone(&resolve));
    for _ in 0..3 {
        let event = AuditEvent::new(&ctx("user"), WORKSPACE, "studio-test", "thing.granted");
        r.record(&ctx("user"), vec![event]).await.unwrap();
    }
    assert_eq!(resolve.asked.load(Ordering::SeqCst), 1);
}
