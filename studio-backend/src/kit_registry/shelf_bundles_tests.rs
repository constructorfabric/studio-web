use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::bundles::KitBundles;
use super::*;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const MANIFEST: &str = r#"{"manifest": {"id": "m"}, "entries": [], "extensions": []}"#;

fn origin(path: &str) -> KitOrigin {
    KitOrigin {
        connection_id: Uuid::from_u128(7),
        provider: "github".into(),
        repository: "acme/kits".into(),
        path: path.into(),
        git_ref: None,
        commit: COMMIT.into(),
        manifest_file: "kit.json".into(),
        added_by: "someone".into(),
        added_at: "2026-11-01T00:00:00Z".into(),
        refreshed_at: None,
    }
}

/// One organization's shelf with `hello-kit` at [`COMMIT`], in `kits/hello`
/// of its repository, and the files there; counts what is read.
struct Fake {
    org: Uuid,
    /// Whose shelf holds the kit: the organization, or the platform root.
    holder: Uuid,
    files: Vec<(String, Vec<u8>)>,
    reads: AtomicUsize,
    lookups: AtomicUsize,
}

#[async_trait]
impl ShelfLookup for Fake {
    async fn pinned(&self, org: Uuid, slug: &str, version: &str) -> Result<Option<PinnedBundles>> {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        // The holder's own shelf has it too: a platform shelf kit is found
        // by the platform root's grant as well as through an organization.
        Ok(
            ((org == self.org || org == self.holder) && slug == "hello-kit" && version == COMMIT)
                .then(|| PinnedBundles {
                    holder: self.holder,
                    origin: origin("kits/hello"),
                    packages: vec!["hello".into()],
                    refused: None,
                }),
        )
    }

    async fn read(&self, holder: Uuid, origin: &KitOrigin, path: &str) -> Result<Option<Vec<u8>>> {
        assert_eq!(holder, self.holder, "read through the holder's connection");
        assert_eq!(origin.commit, COMMIT, "read at the pinned commit");
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .files
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, b)| b.clone()))
    }
}

fn fake(org: Uuid) -> Arc<Fake> {
    Arc::new(Fake {
        org,
        holder: org,
        files: vec![
            (
                "kits/hello/mfe/hello/mfe-manifest.json".into(),
                MANIFEST.as_bytes().to_vec(),
            ),
            (
                "kits/hello/mfe/hello/remoteEntry.js".into(),
                b"export const x = 1;".to_vec(),
            ),
            // Not text: a font, served as bytes.
            (
                "kits/hello/mfe/hello/assets/font-1.woff2".into(),
                vec![0, 159, 146, 150],
            ),
            // The kit's icon (#1081).
            (
                "kits/hello/mfe/hello/icons/kit.svg".into(),
                ICON.as_bytes().to_vec(),
            ),
        ],
        reads: AtomicUsize::new(0),
        lookups: AtomicUsize::new(0),
    })
}

fn bundles(source: Arc<Fake>) -> KitBundles {
    let b = KitBundles::new(Vec::new(), b"a key of sixteen bytes or more".to_vec());
    b.add_source(Arc::new(ShelfBundles::new(source)));
    b
}

const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"/>"#;

/// `hello-kit` on an organization's shelf at [`COMMIT`], naming `icon`.
fn shelf_entry(icon: &str) -> super::super::service::KitDescriptor {
    super::super::service::KitDescriptor {
        slug: "hello-kit".into(),
        name: "Hello".into(),
        description: String::new(),
        publisher: "Acme".into(),
        visibility: "private".into(),
        source: "github".into(),
        repository_url: "https://github.com/acme/kits".into(),
        default_version: COMMIT.into(),
        manifest_path: "kits/hello/kit.json".into(),
        shelf: super::super::service::SHELF_ORGANIZATION.into(),
        levels: vec!["organization".into()],
        icon: Some(icon.into()),
        category: None,
    }
}

#[tokio::test]
async fn a_shelf_kits_bundled_icon_is_served_through_the_bundle_route() {
    let org = Uuid::new_v4();
    let b = bundles(fake(org));
    let kit = shelf_entry("mfe/hello/icons/kit.svg");
    let url = b
        .icon_url(&kit, Some(org))
        .expect("a bundled icon has a URL");
    let grant = b.org_grant(org, "hello-kit", COMMIT);
    assert_eq!(
        url,
        format!("/cf/studio-kits/v1/kits/hello-kit/{COMMIT}/mfe/{grant}/hello/icons/kit.svg")
    );
    // What the anonymous file route answers for that URL: the SVG, as an SVG.
    let (file, bytes) = b
        .file("hello-kit", COMMIT, &grant, "hello", "icons/kit.svg")
        .await
        .unwrap()
        .expect("the icon is served");
    assert_eq!(file.content_type(), "image/svg+xml");
    assert_eq!(bytes, ICON.as_bytes());
    // Without the organization there is no grant to name; a lucide icon has no URL.
    assert_eq!(b.icon_url(&kit, None), None);
    assert_eq!(b.icon_url(&shelf_entry("lucide:package"), Some(org)), None);
    assert_eq!(
        b.icon_url(&shelf_entry("mfe/hello/../x.svg"), Some(org)),
        None
    );
}

#[tokio::test]
async fn an_organizations_kit_is_served_under_the_organization() {
    let org = Uuid::new_v4();
    let b = bundles(fake(org));
    let listed = b
        .manifests(org, &[("hello-kit".into(), COMMIT.into())])
        .await;
    assert_eq!(listed.len(), 1);
    let grant = b.org_grant(org, "hello-kit", COMMIT);
    assert_eq!(
        listed[0].base_path,
        format!("/cf/studio-kits/v1/kits/hello-kit/{COMMIT}/mfe/{grant}/hello/")
    );
    assert_eq!(listed[0].config.as_ref().unwrap()["manifest"]["id"], "m");
    // Another organization has no such kit on its shelf.
    assert!(
        b.manifests(Uuid::new_v4(), &[("hello-kit".into(), COMMIT.into())])
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_file_is_read_once_per_commit_and_bytes_pass_unchanged() {
    let org = Uuid::new_v4();
    let source = fake(org);
    let b = bundles(Arc::clone(&source));
    let grant = b.org_grant(org, "hello-kit", COMMIT);
    for _ in 0..3 {
        let (file, bytes) = b
            .org_file(
                org,
                "hello-kit",
                COMMIT,
                &grant,
                "hello",
                "assets/font-1.woff2",
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bytes, vec![0, 159, 146, 150]);
        assert_eq!(file.content_type(), "font/woff2");
    }
    assert_eq!(
        source.reads.load(Ordering::SeqCst),
        1,
        "the Git host is asked once"
    );
    assert_eq!(
        source.lookups.load(Ordering::SeqCst),
        1,
        "the shelf is read once"
    );
    // A missing file is remembered too.
    for _ in 0..2 {
        assert!(
            b.org_file(org, "hello-kit", COMMIT, &grant, "hello", "assets/none.js")
                .await
                .unwrap()
                .is_none()
        );
    }
    assert_eq!(source.reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn the_grant_covers_the_organization() {
    let org = Uuid::new_v4();
    let other = Uuid::new_v4();
    let b = bundles(fake(org));
    let get = |o: Uuid, grant: String| {
        let b = &b;
        async move {
            b.org_file(o, "hello-kit", COMMIT, &grant, "hello", "remoteEntry.js")
                .await
                .unwrap()
        }
    };
    assert!(
        get(org, b.org_grant(org, "hello-kit", COMMIT))
            .await
            .is_some()
    );
    // Another organization's grant, the shared route's grant, another package.
    assert!(
        get(org, b.org_grant(other, "hello-kit", COMMIT))
            .await
            .is_none()
    );
    assert!(get(org, b.grant("hello-kit", COMMIT)).await.is_none());
    assert!(
        b.org_file(
            org,
            "hello-kit",
            COMMIT,
            &b.org_grant(org, "hello-kit", COMMIT),
            "other",
            "remoteEntry.js"
        )
        .await
        .unwrap()
        .is_none()
    );
    // The file route reads the organization back from its grant.
    let (_, bytes) = b
        .file(
            "hello-kit",
            COMMIT,
            &b.org_grant(org, "hello-kit", COMMIT),
            "hello",
            "remoteEntry.js",
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bytes, b"export const x = 1;");
    assert!(KitBundles::is_org_grant(&b.org_grant(
        org,
        "hello-kit",
        COMMIT
    )));
    // A shared kit's grant does not reach an organization's kit.
    assert!(
        b.file(
            "hello-kit",
            COMMIT,
            &b.grant("hello-kit", COMMIT),
            "hello",
            "remoteEntry.js"
        )
        .await
        .unwrap()
        .is_none()
    );
}

#[test]
fn a_kits_directory_prefixes_the_path_in_its_repository() {
    let file = BundleFile::parse("assets/a.js").unwrap();
    assert_eq!(
        repository_path("kits/hello", "hello", &file),
        "kits/hello/mfe/hello/assets/a.js"
    );
    assert_eq!(repository_path("", "hello", &file), "mfe/hello/assets/a.js");
}

#[test]
fn the_cache_lets_the_oldest_go_first() {
    let mut c: Bounded<u8> = Bounded::new(10, 100);
    c.put("a".into(), 1, 6);
    c.put("b".into(), 2, 4);
    c.put("c".into(), 3, 5);
    assert_eq!(c.get("a"), None);
    assert_eq!(c.get("b"), Some(2));
    assert_eq!(c.get("c"), Some(3));
    // Larger than the whole cache: not kept, nothing pushed out.
    c.put("d".into(), 4, 11);
    assert_eq!(c.get("d"), None);
    assert_eq!(c.get("b"), Some(2));
}

/// A platform shelf kit's (#1156) files are read through the platform root's
/// connection.
#[tokio::test]
async fn a_platform_shelf_kit_is_read_through_the_platform() {
    let org = Uuid::from_u128(42);
    let platform = super::super::installed::PLATFORM_TENANT;
    let mut source = fake(org);
    Arc::get_mut(&mut source).expect("one owner").holder = platform;
    let shelf = ShelfBundles::new(source.clone());
    assert_eq!(
        shelf.packages(org, "hello-kit", COMMIT).await.unwrap(),
        vec!["hello".to_owned()]
    );
    let file = BundleFile::parse("remoteEntry.js").expect("a bundle file");
    let bytes = shelf
        .read(org, "hello-kit", COMMIT, "hello", &file)
        .await
        .unwrap();
    assert_eq!(bytes.as_deref(), Some(&b"export const x = 1;"[..]));
    assert_eq!(source.reads.load(Ordering::SeqCst), 1);
}

/// #1156: a platform shelf kit is one source for every organization, so its
/// grant names the platform root: two organizations are shown the same
/// URL, and the file route reads it through the platform's shelf.
#[tokio::test]
async fn a_platform_shelf_kit_has_one_grant_for_every_organization() {
    let org = Uuid::from_u128(42);
    let platform = super::super::installed::PLATFORM_TENANT;
    let mut source = fake(org);
    Arc::get_mut(&mut source).expect("one owner").holder = platform;
    let b = bundles(source.clone());
    let grant = b.platform_grant("hello-kit", COMMIT);
    assert_eq!(grant, b.org_grant(platform, "hello-kit", COMMIT));
    assert_ne!(grant, b.org_grant(org, "hello-kit", COMMIT));

    let listed = b
        .manifests(org, &[("hello-kit".into(), COMMIT.into())])
        .await;
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].base_path,
        format!("/cf/studio-kits/v1/kits/hello-kit/{COMMIT}/mfe/{grant}/hello/")
    );
    assert_eq!(listed[0].config.as_ref().unwrap()["manifest"]["id"], "m");

    // The file route, given the platform's grant.
    let (_, bytes) = b
        .file("hello-kit", COMMIT, &grant, "hello", "remoteEntry.js")
        .await
        .unwrap()
        .expect("served through the platform's shelf");
    assert_eq!(bytes, b"export const x = 1;");
    // A grant naming the organization, issued before, still reads it.
    let earlier = b.org_grant(org, "hello-kit", COMMIT);
    assert!(
        b.file("hello-kit", COMMIT, &earlier, "hello", "remoteEntry.js")
            .await
            .unwrap()
            .is_some()
    );
    // A forged grant reads nothing.
    let forged = format!("{}{}", platform.simple(), "0".repeat(32));
    assert!(
        b.file("hello-kit", COMMIT, &forged, "hello", "remoteEntry.js")
            .await
            .unwrap()
            .is_none()
    );

    // Its icon needs no organization: the grant names the platform root.
    let mut kit = shelf_entry("mfe/hello/icons/kit.svg");
    kit.shelf = super::super::service::SHELF_PLATFORM.into();
    let url = b
        .icon_url(&kit, None)
        .expect("a platform kit's icon has a URL");
    assert_eq!(
        url,
        format!("/cf/studio-kits/v1/kits/hello-kit/{COMMIT}/mfe/{grant}/hello/icons/kit.svg")
    );
    assert_eq!(b.icon_url(&kit, Some(org)), Some(url));
}

/// `hello-kit` on a shelf with one bundle, built for Studio `range`.
fn shelf_kit(range: Option<&str>) -> super::super::shelf::ShelfKit {
    super::super::shelf::ShelfKit {
        kit: shelf_entry("lucide:package"),
        origin: origin("kits/hello"),
        manifest: super::super::manifest::KitManifest {
            slug: "hello-kit".into(),
            name: "Hello".into(),
            mfe: vec!["mfe/hello".into()],
            studio: range.map(str::to_owned),
            ..Default::default()
        },
    }
}

/// #1200: a kit installed while its `studio` range admitted this Studio, and
/// that no longer does, is not served: its package is listed with no config
/// and the reason, which the shell shows as a tile in the screen's place.
#[tokio::test]
async fn an_installed_kit_built_for_another_studio_is_listed_with_why_and_not_served() {
    let org = Uuid::new_v4();
    let admitted = pinned_bundles(org, shelf_kit(Some(">=0.0.1")));
    assert_eq!(admitted.packages, vec!["hello".to_owned()]);
    assert_eq!(admitted.refused, None);

    let pinned = pinned_bundles(org, shelf_kit(Some(">=999.0.0")));
    assert!(pinned.packages.is_empty(), "nothing is served");
    let refused = pinned.refused.clone().expect("it says why");
    assert_eq!(refused.packages, vec!["hello".to_owned()]);
    assert!(
        refused.reason.contains(">=999.0.0")
            && refused
                .reason
                .contains(super::super::manifest::STUDIO_VERSION),
        "{}",
        refused.reason
    );

    /// A shelf whose `hello-kit` is that one.
    struct Outdated(PinnedBundles);
    #[async_trait]
    impl ShelfLookup for Outdated {
        async fn pinned(
            &self,
            _: Uuid,
            slug: &str,
            version: &str,
        ) -> Result<Option<PinnedBundles>> {
            Ok((slug == "hello-kit" && version == COMMIT).then(|| self.0.clone()))
        }
        async fn read(&self, _: Uuid, _: &KitOrigin, _: &str) -> Result<Option<Vec<u8>>> {
            panic!("a refused kit's files are not read")
        }
    }
    let b = KitBundles::new(Vec::new(), b"a key of sixteen bytes or more".to_vec());
    b.add_source(Arc::new(ShelfBundles::new(Arc::new(Outdated(pinned)))));
    let listed = b
        .manifests(org, &[("hello-kit".into(), COMMIT.into())])
        .await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].package, "hello");
    assert_eq!(listed[0].config, None);
    assert_eq!(listed[0].error.as_deref(), Some(refused.reason.as_str()));
    let grant = b.org_grant(org, "hello-kit", COMMIT);
    assert!(
        b.org_file(org, "hello-kit", COMMIT, &grant, "hello", "remoteEntry.js")
            .await
            .unwrap()
            .is_none()
    );
}
