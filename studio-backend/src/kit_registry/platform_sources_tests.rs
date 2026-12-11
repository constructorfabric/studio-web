use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use toolkit_security::SecurityContext;

use super::*;
use crate::kit_registry::installed::{PLATFORM_TENANT, Refusal};
use crate::kit_registry::manifest::KIT_JSON;
use crate::kit_registry::service::{builtin_catalogue, official_catalogue};
use crate::kit_registry::shelf::{Fetched, KitSourceReader};
use crate::kit_registry::testing::{Admins, Memory, PLATFORM_ADMIN, caller};

const CONNECTION: Uuid = Uuid::from_u128(0xc0);
const C1: &str = "1111111111111111111111111111111111111111";

/// A repository that answers one manifest, counts its reads and fails while
/// `down` is set.
struct Repo {
    slug: String,
    reads: AtomicUsize,
    down: Mutex<bool>,
}

#[async_trait]
impl KitSourceReader for Repo {
    async fn fetch(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &SourceInput,
    ) -> Result<Fetched, Refusal> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if *self.down.lock().unwrap() {
            return Err(Refusal::Internal(anyhow::anyhow!(
                "studio-connector is not running here"
            )));
        }
        Ok(Fetched {
            provider: "github".into(),
            commit: C1.into(),
            file: KIT_JSON,
            body: format!(
                r#"{{"slug": "{}", "name": "Ops", "levels": ["organization", "project"]}}"#,
                self.slug
            ),
            repository_url: "https://github.com/acme/kits".into(),
        })
    }
}

fn setup(slug: &str) -> (Arc<KitInstaller>, Arc<Repo>) {
    let mut library = builtin_catalogue();
    library.extend(official_catalogue());
    let repo = Arc::new(Repo {
        slug: slug.into(),
        reads: AtomicUsize::new(0),
        down: Mutex::new(false),
    });
    let installer = KitInstaller::new(library, Arc::new(Memory::default()), Arc::new(Admins))
        .with_reader(repo.clone());
    (Arc::new(installer), repo)
}

fn sources(json: &str) -> Vec<Todo> {
    parse(json).unwrap().into_iter().map(Todo::from).collect()
}

async fn is_base(installer: &KitInstaller, slug: &str) -> bool {
    installer
        .installed(&caller(PLATFORM_ADMIN, PLATFORM_TENANT), PLATFORM_TENANT)
        .await
        .unwrap()
        .base
        .iter()
        .any(|k| k.kit_slug == slug)
}

const ONE: &str = r#"[{"connection_id": "00000000-0000-0000-0000-0000000000c0", "repository": "acme/kits", "path": "/ops/", "ref": "kit-dist"}]"#;

#[test]
fn the_value_reads_or_stops_the_gear() {
    let read = parse(ONE).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].connection_id, CONNECTION);
    assert_eq!(read[0].git_ref.as_deref(), Some("kit-dist"));
    assert!(!read[0].base);
    assert!(parse("[]").unwrap().is_empty());
    // Not JSON, not an array, an unknown field, a malformed repository.
    assert!(parse("ops").is_err());
    assert!(parse(r#"{"repository": "acme/kits"}"#).is_err());
    assert!(
        parse(r#"[{"connection_id": "00000000-0000-0000-0000-0000000000c0", "repository": "acme/kits", "branch": "main"}]"#)
            .is_err()
    );
    assert!(
        parse(
            r#"[{"connection_id": "00000000-0000-0000-0000-0000000000c0", "repository": "kits"}]"#
        )
        .is_err()
    );
}

/// #1156: a source is added once, as the gear, with no person; a second
/// start finds it on the shelf and reads nothing.
#[tokio::test]
async fn a_source_is_added_once() {
    let (installer, repo) = setup("ops");
    assert!(apply(&installer, sources(ONE)).await.is_empty());
    let shelf = installer.platform_shelf().await.unwrap();
    assert_eq!(shelf.len(), 1);
    assert_eq!(shelf[0].kit.shelf, "platform");
    assert_eq!(shelf[0].origin.commit, C1);
    assert!(
        !is_base(&installer, "ops").await,
        "not asked to be a base kit"
    );

    assert!(apply(&installer, sources(ONE)).await.is_empty());
    assert_eq!(installer.platform_shelf().await.unwrap().len(), 1);
    assert_eq!(repo.reads.load(Ordering::SeqCst), 1, "no refresh");
}

#[tokio::test]
async fn base_true_installs_a_base_kit() {
    let (installer, _) = setup("ops");
    let json = r#"[{"connection_id": "00000000-0000-0000-0000-0000000000c0", "repository": "acme/kits", "path": "ops", "slug": "ops", "base": true}]"#;
    assert!(apply(&installer, sources(json)).await.is_empty());
    assert!(is_base(&installer, "ops").await);
    // A second start leaves the base kit as the root records it.
    assert!(apply(&installer, sources(json)).await.is_empty());
    assert!(is_base(&installer, "ops").await);
}

/// A source that cannot be read yet is left for the next pass, which adds
/// it.
#[tokio::test]
async fn a_failed_source_is_tried_again() {
    let (installer, repo) = setup("ops");
    *repo.down.lock().unwrap() = true;
    let left = apply(&installer, sources(ONE)).await;
    assert_eq!(left.len(), 1);
    assert!(left[0].1.contains("not running"), "{}", left[0].1);
    assert!(installer.platform_shelf().await.unwrap().is_empty());

    *repo.down.lock().unwrap() = false;
    let todo = left.into_iter().map(|(item, _)| item).collect();
    assert!(apply(&installer, todo).await.is_empty());
    assert_eq!(installer.platform_shelf().await.unwrap().len(), 1);
}
