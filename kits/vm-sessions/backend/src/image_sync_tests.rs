//! The image sync against a fake registry and a fake Glance and Nova.
use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use uuid::Uuid;

use super::*;

const REPO: &str = "studio/cf-studio-session-vm";
const TOKEN: &str = "pull-token";

/// A disk that is not all one byte, so a slip in the tar reader shows.
fn disk(len: usize) -> Vec<u8> {
    let mut x: u32 = 0x1234_5678;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn tar_header(name: &str, size: usize, flag: u8) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..108].copy_from_slice(b"0000644\0");
    h[108..116].copy_from_slice(b"0000107\0");
    h[116..124].copy_from_slice(b"0000107\0");
    h[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
    h[136..148].copy_from_slice(b"00000000000\0");
    h[156] = flag;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    h
}

fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(512) {
        out.push(0);
    }
}

/// The layer kits/vm-sessions/image/Containerfile makes: `disk/` and
/// `disk/session.qcow2`, the file's name given by a PAX header.
fn layer_tar(content: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    out.extend_from_slice(&tar_header("disk/", 0, b'5'));
    let record_body = format!(" path={DISK}\n");
    let len = record_body.len() + 2;
    let record = format!("{len}{record_body}");
    assert_eq!(record.len(), len);
    out.extend_from_slice(&tar_header("disk/PaxHeaders/session", record.len(), b'x'));
    out.extend_from_slice(record.as_bytes());
    pad(&mut out);
    out.extend_from_slice(&tar_header("disk/sess", content.len(), b'0'));
    out.extend_from_slice(content);
    pad(&mut out);
    out.extend_from_slice(&[0u8; 1024]);
    out
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    gz.write_all(bytes).unwrap();
    gz.finish().unwrap()
}

fn digest_of(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

/// A published containerDisk: an index (image + attestation), its manifest,
/// config and layer.
struct Published {
    blobs: Vec<(String, Vec<u8>)>,
    manifests: Vec<(String, Vec<u8>)>,
    index_digest: String,
    sha512: String,
    disk: Vec<u8>,
}

fn publish_disk(disk: Vec<u8>, recorded_sha512: Option<String>) -> Published {
    let sha512 = recorded_sha512.unwrap_or_else(|| hex::encode(Sha512::digest(&disk)));
    let layer = gzip(&layer_tar(&disk));
    let config = serde_json::to_vec(&json!({"architecture":"amd64","os":"linux","config":{"Labels":{
        "studio.disk.sha512": sha512,
        "studio.session.image": format!("registry.example.com/studio/cf-studio-theia@sha256:{}", "c".repeat(64)),
        "org.opencontainers.image.revision": "0123456789abcdef0123456789abcdef01234567",
    }}}))
    .unwrap();
    let manifest = serde_json::to_vec(&json!({"schemaVersion":2,
        "mediaType":"application/vnd.oci.image.manifest.v1+json",
        "config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":digest_of(&config),"size":config.len()},
        "layers":[{"mediaType":"application/vnd.oci.image.layer.v1.tar+gzip","digest":digest_of(&layer),"size":layer.len()}]}))
    .unwrap();
    let attestation = serde_json::to_vec(&json!({"schemaVersion":2,"layers":[]})).unwrap();
    let index = serde_json::to_vec(&json!({"schemaVersion":2,
        "mediaType":"application/vnd.oci.image.index.v1+json",
        "manifests":[
            {"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":digest_of(&attestation),"size":attestation.len(),
             "platform":{"os":"unknown","architecture":"unknown"},
             "annotations":{"vnd.docker.reference.type":"attestation-manifest"}},
            {"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":digest_of(&manifest),"size":manifest.len(),
             "platform":{"os":"linux","architecture":"amd64"}}
        ]}))
    .unwrap();
    Published {
        blobs: vec![(digest_of(&config), config), (digest_of(&layer), layer)],
        manifests: vec![
            ("sha-0123456789ab".into(), index.clone()),
            (digest_of(&index), index.clone()),
            (digest_of(&manifest), manifest),
            (digest_of(&attestation), attestation),
        ],
        index_digest: digest_of(&index),
        sha512,
        disk,
    }
}

#[derive(Default)]
struct Upload {
    chunked: bool,
    frames: usize,
    bytes: usize,
    complete: bool,
}

#[derive(Default)]
struct Fake {
    published: Option<Published>,
    images: Vec<Value>,
    uploads: Vec<Upload>,
    deleted: Vec<Uuid>,
    booting: Vec<Uuid>,
    token_requests: usize,
    /// JSON patches of an image.
    patches: usize,
    /// Glance records a hash other than the upload's.
    corrupt: bool,
    /// The layer trickles out, for a cancellation to catch it.
    slow: bool,
}

type Shared = Arc<Mutex<Fake>>;

async fn handle(fake: Shared, base: String, request: Request) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let query: Vec<(String, String)> = request
        .uri()
        .query()
        .map(|q| {
            reqwest::Url::parse(&format!("http://x/?{q}"))
                .unwrap()
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default();
    let headers: HeaderMap = request.headers().clone();
    let registry = format!("/v2/{REPO}/");
    if path == "/token" {
        fake.lock().unwrap().token_requests += 1;
        assert!(
            query
                .iter()
                .any(|(k, v)| k == "scope" && v == &format!("repository:{REPO}:pull"))
        );
        return axum::Json(json!({"token": TOKEN})).into_response();
    }
    if let Some(rest) = path.strip_prefix(&registry) {
        let bearer = format!("Bearer {TOKEN}");
        if headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            != Some(bearer.as_str())
        {
            return (
                StatusCode::UNAUTHORIZED,
                [(
                    header::WWW_AUTHENTICATE,
                    format!(r#"Bearer realm="{base}/token",service="test",scope="repository:{REPO}:pull""#),
                )],
            )
                .into_response();
        }
        let state = fake.lock().unwrap();
        let published = state.published.as_ref().unwrap();
        if let Some(reference) = rest.strip_prefix("manifests/") {
            return match published.manifests.iter().find(|(r, _)| r == reference) {
                Some((_, bytes)) => (
                    [(
                        header::CONTENT_TYPE,
                        "application/vnd.oci.image.index.v1+json",
                    )],
                    bytes.clone(),
                )
                    .into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            };
        }
        if let Some(digest) = rest.strip_prefix("blobs/") {
            let Some((_, bytes)) = published.blobs.iter().find(|(d, _)| d == digest) else {
                return StatusCode::NOT_FOUND.into_response();
            };
            let pieces: Vec<Vec<u8>> = bytes.chunks(4096).map(<[u8]>::to_vec).collect();
            let slow = state.slow;
            let stream = futures_util::stream::iter(pieces).then(move |piece| async move {
                if slow {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Ok::<_, std::io::Error>(piece)
            });
            return Body::from_stream(stream).into_response();
        }
        return StatusCode::NOT_FOUND.into_response();
    }
    if path == "/v2/images" && method == Method::GET {
        let state = fake.lock().unwrap();
        let mut images: Vec<Value> = state
            .images
            .iter()
            .filter(|image| {
                query
                    .iter()
                    .filter(|(k, _)| {
                        !matches!(k.as_str(), "limit" | "sort_key" | "sort_dir" | "marker")
                    })
                    .all(|(k, v)| image[k.as_str()] == v.as_str())
            })
            .cloned()
            .collect();
        if query.iter().any(|(k, v)| k == "sort_dir" && v == "desc") {
            images.reverse();
        }
        return axum::Json(json!({"images": images})).into_response();
    }
    if path == "/v2/images" && method == Method::POST {
        let body = axum::body::to_bytes(request.into_body(), 1 << 20)
            .await
            .unwrap();
        let mut image: Value = serde_json::from_slice(&body).unwrap();
        let id = Uuid::new_v4();
        image["id"] = json!(id);
        image["status"] = json!("queued");
        fake.lock().unwrap().images.push(image.clone());
        return (StatusCode::CREATED, axum::Json(image)).into_response();
    }
    if let Some(rest) = path.strip_prefix("/v2/images/") {
        let (id, file) = match rest.strip_suffix("/file") {
            Some(id) => (id, true),
            None => (rest, false),
        };
        let id: Uuid = id.parse().unwrap();
        if file && method == Method::PUT {
            let chunked = headers
                .get(header::TRANSFER_ENCODING)
                .is_some_and(|v| v == "chunked")
                && headers.get(header::CONTENT_LENGTH).is_none();
            let index = {
                let mut state = fake.lock().unwrap();
                state.uploads.push(Upload {
                    chunked,
                    ..Upload::default()
                });
                state.uploads.len() - 1
            };
            let mut hasher = Sha512::new();
            let mut stream = request.into_body().into_data_stream();
            while let Some(frame) = stream.next().await {
                let Ok(frame) = frame else {
                    return StatusCode::BAD_REQUEST.into_response();
                };
                hasher.update(&frame);
                let mut state = fake.lock().unwrap();
                state.uploads[index].frames += 1;
                state.uploads[index].bytes += frame.len();
            }
            let mut state = fake.lock().unwrap();
            state.uploads[index].complete = true;
            let hash = if state.corrupt {
                "0".repeat(128)
            } else {
                hex::encode(hasher.finalize())
            };
            if let Some(image) = state.images.iter_mut().find(|i| i["id"] == json!(id)) {
                image["status"] = json!("active");
                image["os_hash_algo"] = json!("sha512");
                image["os_hash_value"] = json!(hash);
            }
            return StatusCode::NO_CONTENT.into_response();
        }
        if method == Method::PATCH {
            assert_eq!(
                headers.get(header::CONTENT_TYPE).unwrap(),
                "application/openstack-images-v2.1-json-patch"
            );
            let body = axum::body::to_bytes(request.into_body(), 1 << 20)
                .await
                .unwrap();
            let ops: Value = serde_json::from_slice(&body).unwrap();
            let mut state = fake.lock().unwrap();
            let Some(at) = state.images.iter().position(|i| i["id"] == json!(id)) else {
                return StatusCode::NOT_FOUND.into_response();
            };
            for op in ops.as_array().unwrap() {
                assert_eq!(op["op"], "add");
                let key = op["path"].as_str().unwrap().trim_start_matches('/');
                state.images[at][key] = op["value"].clone();
            }
            state.patches += 1;
            return axum::Json(state.images[at].clone()).into_response();
        }
        let mut state = fake.lock().unwrap();
        let at = state.images.iter().position(|i| i["id"] == json!(id));
        return match (method, at) {
            (Method::GET, Some(at)) => axum::Json(state.images[at].clone()).into_response(),
            (Method::DELETE, Some(at)) => {
                state.images.remove(at);
                state.deleted.push(id);
                StatusCode::NO_CONTENT.into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        };
    }
    if path == "/v2.1/servers" {
        let state = fake.lock().unwrap();
        let image: Uuid = query
            .iter()
            .find(|(k, _)| k == "image")
            .unwrap()
            .1
            .parse()
            .unwrap();
        let servers: Vec<Value> = if state.booting.contains(&image) {
            vec![json!({"id": Uuid::new_v4()})]
        } else {
            vec![]
        };
        return axum::Json(json!({"servers": servers})).into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn fake(published: Published) -> (String, Shared) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let base = format!("http://{host}");
    let shared: Shared = Arc::new(Mutex::new(Fake {
        published: Some(published),
        ..Fake::default()
    }));
    let state = shared.clone();
    let url = base.clone();
    let router =
        Router::new().fallback(move |request: Request| handle(state.clone(), url.clone(), request));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (host, shared)
}

fn env(host: &str) -> Env {
    Env {
        reference: format!("{host}/{REPO}:sha-0123456789ab"),
        registry_auth: None,
        cloud: Some(format!("http://{host}")),
        // These tests follow the direct upload; image_import_volume_tests.rs `auto`.
        import: import_volume::Strategy::Direct,
        ..Env::default()
    }
}

fn cloud(explicit: Option<(Uuid, String)>) -> CloudSettings {
    CloudSettings {
        auth_url: "https://keystone.example.com/v3".into(),
        project: Some(Uuid::from_u128(1)),
        explicit,
        volume: import_volume::Target::default(),
    }
}

fn credential() -> (String, String) {
    ("id".into(), "secret".into())
}

/// OpenStack settings that leave the image to Studio (no image set).
fn managed_settings() -> Settings {
    serde_json::from_value(json!({
        "backend_ip": "10.0.0.1", "default_size": "standard", "workspace_gib": 20,
        "gpu_organizations": [],
        "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "gpus": 0, "warm": 0, "flavor": "m1"}},
        "provider": {"driver": "openstack", "auth_url": "https://keystone.example.com/v3",
            "project": Uuid::from_u128(1), "network": Uuid::from_u128(2),
            "security_group": Uuid::from_u128(3)}
    }))
    .unwrap()
}

async fn run_publish(host: &str, keep: &[Uuid]) -> Result<SyncOutcome> {
    let progress = Progress::default();
    let created = Mutex::new(None);
    publish(
        &env(host),
        &cloud(None),
        &credential(),
        keep,
        &progress,
        &created,
    )
    .await
}

fn test_sync(host: &str) -> Arc<ImageSync> {
    let sync = Arc::new(ImageSync::new(|| bail!("the test names its environment")));
    *lock(&sync.test_env) = Some(env(host));
    sync
}

async fn settled(sync: &ImageSync) -> SyncStatus {
    for _ in 0..1000 {
        let status = sync.status();
        if status.state != JobState::Running {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the sync did not finish: {:?}", sync.status());
}

/// The old three-argument form: no repository, no release tag.
fn from_session(
    guest: Option<&str>,
    session: Option<&str>,
    edition: Option<&str>,
) -> Result<String> {
    release_reference(ReleaseSources {
        guest,
        session,
        edition,
        ..ReleaseSources::default()
    })
}

#[test]
fn the_release_reference_follows_the_session_image_and_edition() {
    let session = "ghcr.io/example/studio/cf-studio-theia:sha-abc";
    assert_eq!(
        from_session(None, Some(session), Some("studio")).unwrap(),
        "ghcr.io/example/studio/cf-studio-session-vm:sha-abc"
    );
    assert_eq!(
        from_session(
            Some(""),
            Some("ghcr.io/example/studio/cf-studio-theia-glasshouse:v1.2.0"),
            Some("glasshouse")
        )
        .unwrap(),
        "ghcr.io/example/studio/cf-studio-session-vm-glasshouse:v1.2.0"
    );
    assert_eq!(
        from_session(
            None,
            Some("registry.example.com:5000/cf-studio-theia:sha-1"),
            None
        )
        .unwrap(),
        "registry.example.com:5000/cf-studio-session-vm:sha-1"
    );
    let pinned = format!(
        "registry.example.com/x/cf-studio-session-vm@sha256:{}",
        "a".repeat(64)
    );
    assert_eq!(
        from_session(Some(&pinned), Some(session), None).unwrap(),
        pinned
    );
    // No tag to follow, no host, or nothing at all: refused with a reason.
    assert!(
        from_session(
            None,
            Some(&format!(
                "ghcr.io/x/cf-studio-theia@sha256:{}",
                "a".repeat(64)
            )),
            None
        )
        .is_err()
    );
    assert!(from_session(None, Some("cf-studio-theia:sha-1"), None).is_err());
    assert!(from_session(None, None, None).is_err());
    assert!(from_session(Some("ghcr.io/x/vm@sha256:short"), None, None).is_err());

    let parsed =
        Reference::parse("127.0.0.1:5000/studio/cf-studio-session-vm-glasshouse:sha-1").unwrap();
    assert_eq!(parsed.registry, "127.0.0.1:5000");
    assert_eq!(
        parsed.repo(),
        "127.0.0.1:5000/studio/cf-studio-session-vm-glasshouse"
    );
    assert_eq!(parsed.glance_prefix(), "cf-studio-session-vm-glasshouse-");
}

#[test]
fn a_bearer_challenge_keeps_commas_inside_quotes() {
    let params = challenge_params(
        r#"realm="https://ghcr.io/token",service="ghcr.io",scope="repository:a/b:pull,push""#,
    );
    assert_eq!(
        params,
        vec![
            ("realm".to_owned(), "https://ghcr.io/token".to_owned()),
            ("service".to_owned(), "ghcr.io".to_owned()),
            ("scope".to_owned(), "repository:a/b:pull,push".to_owned()),
        ]
    );
}

#[test]
fn the_tar_reader_takes_the_disk_whatever_the_pieces() {
    let content = disk(70_001);
    let tar = layer_tar(&content);
    for piece in [1, 7, 511, 512, 513, 4096, tar.len()] {
        let mut take = TarTake::new(DISK);
        let mut got = vec![];
        for chunk in tar.chunks(piece) {
            take.write_all(chunk).unwrap();
            got.append(&mut take.out);
        }
        assert!(take.done, "piece {piece}");
        assert_eq!(take.found, Some(content.len() as u64));
        assert_eq!(got, content, "piece {piece}");
    }
    // A layer without the disk ends without it.
    let mut other = vec![];
    other.extend_from_slice(&tar_header("etc/other", 3, b'0'));
    other.extend_from_slice(b"abc");
    pad(&mut other);
    other.extend_from_slice(&[0u8; 1024]);
    let mut take = TarTake::new(DISK);
    take.write_all(&other).unwrap();
    assert!(!take.done && take.out.is_empty());
    // A broken header is refused.
    let mut broken = tar_header(DISK, 3, b'0');
    broken[0] ^= 1;
    assert!(TarTake::new(DISK).write_all(&broken).is_err());
}

#[tokio::test]
async fn a_sync_streams_the_disk_into_glance_and_a_rerun_reuses_it() {
    let published = publish_disk(disk(300_000), None);
    let (sha512, index, content_len) = (
        published.sha512.clone(),
        published.index_digest.clone(),
        published.disk.len(),
    );
    let (host, fake) = fake(published).await;

    let first = run_publish(&host, &[]).await.unwrap();
    assert!(!first.reused);
    assert_eq!(first.sha512, sha512);
    assert_eq!(first.artifact, format!("{host}/{REPO}@{index}"));
    assert_eq!(first.revision, "0123456789abcdef0123456789abcdef01234567");
    {
        let state = fake.lock().unwrap();
        assert_eq!(
            state.token_requests, 1,
            "one anonymous token for the whole pull"
        );
        let [upload] = state.uploads.as_slice() else {
            panic!("one upload")
        };
        assert!(
            upload.chunked,
            "the disk is sent chunked, its length unknown up front"
        );
        assert!(
            upload.frames > 1,
            "the disk arrives in pieces, not as one buffer"
        );
        assert_eq!(upload.bytes, content_len);
        let [image] = state.images.as_slice() else {
            panic!("one image")
        };
        assert_eq!(image["id"], json!(first.image_id));
        assert_eq!(image["name"], "cf-studio-session-vm-0123456789ab");
        assert_eq!(image["visibility"], "private");
        assert_eq!(image["disk_format"], "qcow2");
        assert_eq!(image["container_format"], "bare");
        assert_eq!(image["cf_studio_artifact"], first.artifact.as_str());
        assert!(
            image["cf_studio_session_image"]
                .as_str()
                .unwrap()
                .contains("@sha256:")
        );
        assert_eq!(image["hw_qemu_guest_agent"], "yes");
        assert_eq!(image["hw_firmware_type"], "uefi");
        assert_eq!(image["hw_machine_type"], "q35");
        assert_eq!(image["os_hash_value"], sha512.as_str());
    }

    let second = run_publish(&host, &[]).await.unwrap();
    assert!(second.reused);
    assert_eq!(second.image_id, first.image_id);
    assert_eq!(
        fake.lock().unwrap().uploads.len(),
        1,
        "a rerun uploads nothing"
    );
    assert_eq!(fake.lock().unwrap().patches, 0, "its hints are in place");
}

#[tokio::test]
async fn an_image_without_the_firmware_hints_gets_them_not_a_new_upload() {
    let (host, fake) = fake(publish_disk(disk(50_000), None)).await;
    let first = run_publish(&host, &[]).await.unwrap();
    // As an older release published it: no firmware hints.
    {
        let mut state = fake.lock().unwrap();
        let props = state.images[0].as_object_mut().unwrap();
        props.remove("hw_firmware_type");
        props.remove("hw_machine_type");
    }
    let again = run_publish(&host, &[]).await.unwrap();
    assert!(again.reused);
    assert_eq!(again.image_id, first.image_id);
    let state = fake.lock().unwrap();
    assert_eq!(state.uploads.len(), 1, "the disk is not uploaded again");
    assert_eq!(state.patches, 1);
    assert_eq!(state.images[0]["hw_firmware_type"], "uefi");
    assert_eq!(state.images[0]["hw_machine_type"], "q35");
}

#[tokio::test]
async fn a_disk_that_is_not_the_builds_never_becomes_an_image() {
    // The config records another SHA-512 than the disk's.
    let (host, fake) = fake(publish_disk(disk(50_000), Some("f".repeat(128)))).await;
    let sync = test_sync(&host);
    sync.configure(&managed_settings(), Some(&credential()));
    let status = settled(&sync).await;
    assert_eq!(status.state, JobState::Failed);
    assert_eq!(status.attempt, 1, "a hash mismatch is not retried");
    assert!(
        status.error.as_deref().unwrap().contains("SHA-512"),
        "{status:?}"
    );
    let state = fake.lock().unwrap();
    assert!(state.images.is_empty(), "the new image is deleted");
    assert_eq!(state.deleted.len(), 1);
    assert!(
        state.uploads.iter().all(|u| !u.complete),
        "the upload was aborted before its end"
    );
    assert!(sync.pinned().is_none());
}

#[tokio::test]
async fn an_image_glance_stored_with_another_hash_is_deleted() {
    let (host, fake) = fake(publish_disk(disk(20_000), None)).await;
    fake.lock().unwrap().corrupt = true;
    let error = run_publish(&host, &[]).await.unwrap_err();
    assert!(is_permanent(&error), "{error:#}");
    assert!(format!("{error:#}").contains("was deleted"), "{error:#}");
    let state = fake.lock().unwrap();
    assert!(state.images.is_empty());
    assert_eq!(state.deleted.len(), 1);
}

fn old_image(name: &str, artifact: &str) -> Value {
    json!({"id": Uuid::new_v4(), "name": name, "status": "active", "visibility": "private",
        "cf_studio_artifact": artifact, "os_hash_algo": "sha512", "os_hash_value": "e".repeat(128)})
}

#[tokio::test]
async fn pruning_keeps_two_previous_releases_and_what_is_in_use() {
    let (host, fake) = fake(publish_disk(disk(10_000), None)).await;
    let release = |n: u8| format!("{host}/{REPO}@sha256:{}", format!("{n}").repeat(64));
    // Oldest first, as Glance creates them.
    let r1 = old_image("cf-studio-session-vm-aaaaaaaaaaa1", &release(1));
    let r2 = old_image("cf-studio-session-vm-aaaaaaaaaaa2", &release(2));
    let r2_pinned = old_image("cf-studio-session-vm-aaaaaaaaaaa2", &release(2));
    let r3a = old_image("cf-studio-session-vm-aaaaaaaaaaa3", &release(3));
    let r3b = old_image("cf-studio-session-vm-aaaaaaaaaaa3", &release(3));
    let r4 = old_image("cf-studio-session-vm-aaaaaaaaaaa4", &release(4));
    let r0 = old_image("cf-studio-session-vm-unknown", &release(5));
    let edition = old_image(
        "cf-studio-session-vm-glasshouse-aaaaaaaaaaa1",
        &format!(
            "{host}/studio/cf-studio-session-vm-glasshouse@sha256:{}",
            "1".repeat(64)
        ),
    );
    let foreign = old_image(
        "cf-studio-session-vm-aaaaaaaaaaa9",
        &format!("registry.example.com/{REPO}@sha256:{}", "9".repeat(64)),
    );
    let id = |v: &Value| -> Uuid { v["id"].as_str().unwrap().parse().unwrap() };
    {
        let mut state = fake.lock().unwrap();
        state.images = vec![
            r0.clone(),
            r1.clone(),
            r2.clone(),
            r2_pinned.clone(),
            r3a.clone(),
            r3b.clone(),
            r4.clone(),
            edition.clone(),
            foreign.clone(),
        ];
        // A server boots from the oldest release's image.
        state.booting.push(id(&r1));
    }
    let outcome = run_publish(&host, &[id(&r2_pinned)]).await.unwrap();
    assert_eq!(outcome.prune_error, None);
    let mut pruned = outcome.pruned.clone();
    pruned.sort();
    let mut expected = vec![id(&r2), id(&r0)];
    expected.sort();
    assert_eq!(
        pruned, expected,
        "release 2 and the unnamed one go; 4 and 3 stay whole"
    );
    let state = fake.lock().unwrap();
    let left: Vec<Uuid> = state.images.iter().map(id).collect();
    for kept in [&r1, &r2_pinned, &r3a, &r3b, &r4, &edition, &foreign] {
        assert!(left.contains(&id(kept)), "{kept}");
    }
    assert!(left.contains(&outcome.image_id));
}

fn recorded(settings: &Settings, image: Uuid, sum: &str) -> Settings {
    let mut settings = settings.clone();
    if let Provider::OpenStack {
        image: i,
        sha512: s,
        ..
    } = &mut settings.provider
    {
        *i = Some(image);
        *s = Some(sum.to_owned());
    }
    settings
}

#[tokio::test]
async fn the_job_pins_this_release_and_the_check_records_it() {
    let (host, fake) = fake(publish_disk(disk(30_000), None)).await;
    let sync = test_sync(&host);
    // No credential: the check says what to do first.
    let (before, record) = sync.readiness(&managed_settings(), None).await;
    assert!(!before.ok && before.fix.is_some() && record.is_none());

    let settings = managed_settings();
    sync.configure(&settings, Some(&credential()));
    let status = settled(&sync).await;
    assert_eq!(status.state, JobState::Succeeded, "{status:?}");
    let outcome = status.outcome.unwrap();
    assert_eq!(status.bytes_done, 30_000);
    let pinned = sync.pinned().unwrap();
    assert_eq!(
        (pinned.image, pinned.sha512.as_str()),
        (outcome.image_id, outcome.sha512.as_str())
    );

    let (check, record) = sync.readiness(&settings, Some(&credential())).await;
    assert_eq!(check.id, "image");
    assert!(check.ok, "{check:?}");
    assert_eq!(record, Some((outcome.image_id, outcome.sha512.clone())));
    assert!(check.fix.is_none(), "the image asks for UEFI: {check:?}");

    // A pin made before the firmware hints: the check sets them in place.
    {
        let mut state = fake.lock().unwrap();
        let props = state.images[0].as_object_mut().unwrap();
        props.remove("hw_firmware_type");
        props.remove("hw_machine_type");
    }
    let (check, _) = sync.readiness(&settings, Some(&credential())).await;
    assert!(check.ok && check.fix.is_none(), "{check:?}");
    assert_eq!(fake.lock().unwrap().images[0]["hw_firmware_type"], "uefi");

    // Configured again with the image recorded: the pin holds, nothing
    // restarts, and launches boot it.
    let settings = recorded(&settings, outcome.image_id, &outcome.sha512);
    sync.configure(&settings, Some(&credential()));
    assert_eq!(sync.status().state, JobState::Succeeded);
    assert_eq!(
        sync.effective(&settings),
        Some((outcome.image_id, outcome.sha512.clone()))
    );

    // The image goes away in the cloud: the check syncs it again.
    fake.lock().unwrap().images.clear();
    let (gone, record) = sync.readiness(&settings, Some(&credential())).await;
    assert!(!gone.ok && gone.detail.contains("syncing"), "{gone:?}");
    assert_eq!(record, None);
    assert_eq!(settled(&sync).await.state, JobState::Succeeded);
    let (again, record) = sync.readiness(&settings, Some(&credential())).await;
    assert!(again.ok, "{again:?}");
    assert!(record.is_some());
}

#[tokio::test]
async fn a_studio_image_of_an_earlier_release_in_the_settings_is_replaced() {
    let (host, fake) = fake(publish_disk(disk(10_000), None)).await;
    let old = old_image(
        "cf-studio-session-vm-aaaaaaaaaaa1",
        &format!("{host}/{REPO}@sha256:{}", "1".repeat(64)),
    );
    let old_id: Uuid = old["id"].as_str().unwrap().parse().unwrap();
    fake.lock().unwrap().images.push(old);
    let settings = recorded(&managed_settings(), old_id, &"e".repeat(128));
    let sync = test_sync(&host);
    // Until the backend knows it is a Studio image, launches boot it as set.
    assert_eq!(sync.effective(&settings).map(|(id, _)| id), Some(old_id));
    sync.configure(&settings, Some(&credential()));
    for _ in 0..500 {
        if sync.status().state != JobState::Idle {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let status = settled(&sync).await;
    assert_eq!(status.state, JobState::Succeeded, "{status:?}");
    let new = status.outcome.unwrap();
    assert_ne!(new.image_id, old_id);
    // Launches move to this release's image; the check records it.
    assert_eq!(
        sync.effective(&settings).map(|(id, _)| id),
        Some(new.image_id)
    );
    let (check, record) = sync.readiness(&settings, Some(&credential())).await;
    assert!(check.ok, "{check:?}");
    assert_eq!(record, Some((new.image_id, new.sha512)));
    // The image the settings still name is not pruned under them.
    assert!(
        fake.lock()
            .unwrap()
            .images
            .iter()
            .any(|i| i["id"] == json!(old_id))
    );
}

/// The kit's settings store as the driver sees it: the stored settings, and
/// the compare-and-swap a finished sync records its pin with.
#[derive(Default)]
struct Store {
    settings: Mutex<Option<Value>>,
    records: Mutex<usize>,
}

#[async_trait]
impl studio_kit_ports::session::DriverStorage for Store {
    async fn settings(&self) -> Result<Option<Value>> {
        Ok(lock(&self.settings).clone())
    }
    async fn launch(&self, _: Uuid) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    async fn create(&self, _: Uuid, _: Vec<u8>) -> Result<()> {
        Ok(())
    }
    async fn remove(&self, _: Uuid) -> Result<()> {
        Ok(())
    }
    async fn record(&self, expected: &Value, settings: Value) -> Result<bool> {
        let mut stored = lock(&self.settings);
        if stored.as_ref() != Some(expected) {
            return Ok(false);
        }
        *stored = Some(settings);
        *lock(&self.records) += 1;
        Ok(true)
    }
}

fn stored_pin(store: &Store) -> (Option<Uuid>, Option<String>) {
    let settings: Settings =
        serde_json::from_value(lock(&store.settings).clone().unwrap()).unwrap();
    match settings.provider {
        Provider::OpenStack { image, sha512, .. } => (image, sha512),
        Provider::KubeVirt { .. } => unreachable!(),
    }
}

#[tokio::test]
async fn the_pin_outlives_a_restart_and_nothing_is_uploaded_twice() {
    let (host, fake) = fake(publish_disk(disk(30_000), None)).await;
    let store = Arc::new(Store::default());
    *lock(&store.settings) = Some(json!(managed_settings()));

    // The background sync, with no readiness run: the pin is recorded in the
    // settings store as Studio-managed values.
    let sync = test_sync(&host);
    sync.attach(store.clone());
    sync.configure(&managed_settings(), Some(&credential()));
    let status = settled(&sync).await;
    assert_eq!(status.state, JobState::Succeeded, "{status:?}");
    let outcome = status.outcome.unwrap();
    assert!(!outcome.reused);
    assert_eq!(
        stored_pin(&store),
        (Some(outcome.image_id), Some(outcome.sha512.clone()))
    );
    assert_eq!(*lock(&store.records), 1);

    // A restart: a new backend, its memory empty, configured from the store.
    let stored: Settings = serde_json::from_value(lock(&store.settings).clone().unwrap()).unwrap();
    let restarted = test_sync(&host);
    restarted.attach(store.clone());
    restarted.configure(&stored, Some(&credential()));
    // Something to report from the start: checking the recorded image, then
    // the sync's phases.
    let early = restarted.status();
    assert!(
        early.state == JobState::Running || early.phase.is_some(),
        "{early:?}"
    );
    let status = settled_after_start(&restarted).await;
    assert_eq!(status.state, JobState::Succeeded, "{status:?}");
    let again = status.outcome.unwrap();
    assert!(
        again.reused,
        "the image in Glance is taken, not uploaded again"
    );
    assert_eq!(again.image_id, outcome.image_id);
    assert_eq!(fake.lock().unwrap().uploads.len(), 1);
    // Launches boot it throughout; the store is not written again.
    assert_eq!(
        restarted.effective(&stored),
        Some((outcome.image_id, outcome.sha512.clone()))
    );
    assert_eq!(*lock(&store.records), 1);
    assert_eq!(
        restarted.pinned().map(|p| p.artifact),
        Some(outcome.artifact.clone())
    );
}

#[tokio::test]
async fn a_restart_boots_the_recorded_image_even_while_the_registry_is_away() {
    let (host, _fake) = fake(publish_disk(disk(30_000), None)).await;
    let first = run_publish(&host, &[]).await.unwrap();
    let settings = recorded(&managed_settings(), first.image_id, &first.sha512);
    // This release's tag cannot be read: the sync fails, and launches still
    // boot the image the settings record, active with its SHA-512.
    let sync = test_sync(&host);
    let mut away = env(&host);
    away.reference = format!("{host}/{REPO}:sha-missing");
    *lock(&sync.test_env) = Some(away);
    sync.configure(&settings, Some(&credential()));
    let status = settled_after_start(&sync).await;
    assert_eq!(status.state, JobState::Failed, "{status:?}");
    assert_eq!(
        sync.effective(&settings),
        Some((first.image_id, first.sha512.clone()))
    );
    assert_eq!(sync.pinned().unwrap().artifact, first.artifact);
}

#[tokio::test]
async fn an_administrators_save_meanwhile_is_not_overwritten() {
    let (host, _fake) = fake(publish_disk(disk(10_000), None)).await;
    let store = Arc::new(Store::default());
    // The store holds an administrator's own image: the sync does not
    // replace it.
    let own = recorded(&managed_settings(), Uuid::new_v4(), &"f".repeat(128));
    *lock(&store.settings) = Some(json!(own));
    let sync = test_sync(&host);
    sync.attach(store.clone());
    sync.configure(&managed_settings(), Some(&credential()));
    assert_eq!(settled(&sync).await.state, JobState::Succeeded);
    assert_eq!(*lock(&store.records), 0);
    assert_eq!(lock(&store.settings).clone(), Some(json!(own)));
}

#[tokio::test]
async fn a_half_upload_a_restart_left_is_deleted_before_uploading_again() {
    let published = publish_disk(disk(10_000), None);
    let artifact_digest = published.index_digest.clone();
    let (host, fake) = fake(published).await;
    let half = Uuid::new_v4();
    fake.lock().unwrap().images.push(json!({"id": half,
        "name": "cf-studio-session-vm-0123456789ab", "status": "saving",
        "visibility": "private", "cf_studio_artifact": format!("{host}/{REPO}@{artifact_digest}")}));
    let outcome = run_publish(&host, &[]).await.unwrap();
    assert!(!outcome.reused);
    let state = fake.lock().unwrap();
    assert!(state.deleted.contains(&half), "the orphan is gone");
    assert_eq!(state.images.len(), 1);
}

/// [`settled`], for a job a background check starts a moment later.
async fn settled_after_start(sync: &ImageSync) -> SyncStatus {
    for _ in 0..500 {
        if sync.status().state != JobState::Idle {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    settled(sync).await
}

#[tokio::test]
async fn an_administrators_own_image_is_checked_and_kept() {
    let (host, fake) = fake(publish_disk(disk(10_000), None)).await;
    let own = Uuid::new_v4();
    fake.lock()
        .unwrap()
        .images
        .push(json!({"id": own, "name": "custom-guest",
        "status": "active", "visibility": "private",
        "os_hash_algo": "sha512", "os_hash_value": "f".repeat(128)}));
    let settings = recorded(&managed_settings(), own, &"f".repeat(128));
    let sync = test_sync(&host);
    sync.configure(&settings, Some(&credential()));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        sync.status().state,
        JobState::Idle,
        "an administrator's image is not synced over"
    );
    let (check, record) = sync.readiness(&settings, Some(&credential())).await;
    assert!(check.ok, "{check:?}");
    assert_eq!(
        record, None,
        "nothing to record: the settings keep their image"
    );
    // Without hw_firmware_type the check passes with a warning, and Studio
    // does not touch the administrator's image.
    assert!(check.detail.contains("hw_firmware_type"), "{check:?}");
    assert!(check.fix.unwrap().contains("hw_firmware_type=uefi"));
    assert_eq!(fake.lock().unwrap().patches, 0);
    {
        let mut state = fake.lock().unwrap();
        let image = state
            .images
            .iter_mut()
            .find(|i| i["id"] == json!(own))
            .unwrap();
        image["hw_firmware_type"] = json!("uefi");
    }
    let (check, _) = sync.readiness(&settings, Some(&credential())).await;
    assert!(check.ok && check.fix.is_none(), "{check:?}");
    assert_eq!(sync.effective(&settings).map(|(id, _)| id), Some(own));
    // Its checksum stops matching: the check says so.
    let wrong = recorded(&managed_settings(), own, &"0".repeat(128));
    let (check, _) = sync.readiness(&wrong, Some(&credential())).await;
    assert!(!check.ok && check.fix.unwrap().contains("Advanced"));
}

#[tokio::test]
async fn a_cancelled_sync_leaves_no_half_image() {
    let (host, fake) = fake(publish_disk(disk(400_000), None)).await;
    fake.lock().unwrap().slow = true;
    let sync = test_sync(&host);
    sync.configure(&managed_settings(), Some(&credential()));
    for _ in 0..500 {
        if sync.status().phase.as_deref() == Some("uploading") && sync.status().bytes_done > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // One at a time: a second start answers the running job.
    assert_eq!(sync.start().unwrap().state, JobState::Running);
    sync.cancel();
    let status = settled(&sync).await;
    assert_eq!(status.state, JobState::Cancelled);
    for _ in 0..100 {
        if fake.lock().unwrap().images.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let state = fake.lock().unwrap();
    assert!(
        state.images.is_empty(),
        "the half-uploaded image is deleted"
    );
    assert_eq!(state.deleted.len(), 1);
}

#[tokio::test]
async fn without_cloud_settings_there_is_nothing_to_start() {
    let sync = Arc::new(ImageSync::new(|| bail!("unused")));
    assert!(sync.start().is_err());
    sync.configure(&crate::fake::settings(), None);
    assert!(sync.start().is_err());
}

/// The sync's routes are claimed in kit.json: the read in permissions.reads,
/// the writes on studio-kits.
#[test]
fn the_sync_routes_are_claimed_in_the_kit_json() {
    fn unanswered(r: Refusal) -> CanonicalError {
        unreachable!("no route is called here: {r:?}")
    }
    let routes = SyncRoutes {
        hub: Arc::new(ClientHub::new()),
        refused: unanswered,
    };
    let openapi = toolkit::api::OpenApiRegistryImpl::new();
    let _router = routes.register_rest(Router::new(), &openapi);
    let kit: Value = serde_json::from_str(include_str!("../../kit.json")).unwrap();
    let listed = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(str::to_owned))
            .collect()
    };
    let reads = listed(&kit["permissions"]["reads"]);
    let claim = kit["gears"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["gear"] == GEAR)
        .unwrap();
    let writes = listed(&claim["routes"]);
    let tools = listed(&claim["mcp_tools"]);
    let served: Vec<String> = openapi
        .operation_specs
        .iter()
        .map(|e| format!("{} {}", e.value().method.as_str(), e.value().path))
        .collect();
    assert_eq!(served.len(), 3);
    for route in served {
        let claimed = if route.starts_with("GET ") {
            reads.contains(&route)
        } else {
            writes.contains(&route)
        };
        assert!(claimed, "{route} is not claimed");
    }
    assert!(
        tools.iter().any(|t| t == "vm_image_sync"),
        "vm_image_sync is not claimed"
    );
}

#[test]
fn the_release_tag_is_the_built_commit_else_the_backend_image_tag() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(
        own_release_tag(Some(commit), Some("v1.2.0")).as_deref(),
        Some("sha-0123456789abcdef0123456789abcdef01234567")
    );
    // A local build carries an empty commit: the image tag stands in.
    assert_eq!(
        own_release_tag(Some(""), Some(" v1.2.0 ")).as_deref(),
        Some("v1.2.0")
    );
    assert_eq!(
        own_release_tag(None, Some("sha-abc")).as_deref(),
        Some("sha-abc")
    );
    // Not a commit (uppercase, too short, not hex): not trusted as one.
    assert_eq!(
        own_release_tag(Some("HEAD"), Some("v1")).as_deref(),
        Some("v1")
    );
    assert_eq!(own_release_tag(Some("abc"), None), None);
    assert_eq!(own_release_tag(None, Some("  ")), None);
}

#[test]
fn the_guest_repository_takes_the_edition_and_the_own_release_tag() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let tag = format!("sha-{commit}");
    let session = "mirror.example.com/studio/cf-studio-theia-glasshouse:sha-other";
    let pinned = format!(
        "registry.example.com/x/cf-studio-session-vm-glasshouse@sha256:{}",
        "b".repeat(64)
    );
    let base = ReleaseSources {
        guest: None,
        repository: Some("ghcr.io/constructorfabric/studio-web"),
        release_tag: Some(&tag),
        session: Some(session),
        edition: Some("glasshouse"),
    };
    // The repository wins over the session image: its registry and tag
    // play no part.
    assert_eq!(
        release_reference(base).unwrap(),
        format!("ghcr.io/constructorfabric/studio-web/cf-studio-session-vm-glasshouse:{tag}")
    );
    // A pull-through proxy, with a port and a trailing slash; the studio
    // edition's name has no suffix.
    assert_eq!(
        release_reference(ReleaseSources {
            repository: Some(
                "registry.example.com:8443/proxy-ghcr.io/constructorfabric/studio-web/"
            ),
            edition: Some("studio"),
            ..base
        })
        .unwrap(),
        format!(
            "registry.example.com:8443/proxy-ghcr.io/constructorfabric/studio-web/cf-studio-session-vm:{tag}"
        )
    );
    // guestImage, whole, wins over both.
    assert_eq!(
        release_reference(ReleaseSources {
            guest: Some(&pinned),
            ..base
        })
        .unwrap(),
        pinned
    );
    // Empty repository: back to the session image.
    assert_eq!(
        release_reference(ReleaseSources {
            repository: Some(" "),
            ..base
        })
        .unwrap(),
        "mirror.example.com/studio/cf-studio-session-vm-glasshouse:sha-other"
    );
    // No release tag of its own: refused, naming the repository, rather
    // than falling back to a session image that may live elsewhere.
    let err = release_reference(ReleaseSources {
        release_tag: None,
        ..base
    })
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("ghcr.io/constructorfabric/studio-web"),
        "{err:#}"
    );
    // A repository with a tag or a digest, or without a registry host, is
    // refused.
    for bad in [
        "ghcr.io/constructorfabric/studio-web:sha-1",
        "ghcr.io/constructorfabric/studio-web@sha256:abc",
        "constructorfabric/studio-web",
        "ghcr.io/Constructorfabric/studio-web",
    ] {
        assert!(
            release_reference(ReleaseSources {
                repository: Some(bad),
                ..base
            })
            .is_err(),
            "{bad} was taken"
        );
    }
}

// ------------------------------------------------- last good image, choice

fn id_of(image: &Value) -> Uuid {
    image["id"].as_str().unwrap().parse().unwrap()
}

/// An earlier release's Studio image as Glance lists it, with the
/// properties the list shows.
fn release_image(host: &str, n: u8) -> Value {
    let mut image = old_image(
        &format!("cf-studio-session-vm-aaaaaaaaaaa{n}"),
        &format!("{host}/{REPO}@sha256:{}", format!("{n}").repeat(64)),
    );
    image["cf_studio_revision"] = json!(format!("{n}").repeat(40));
    image["created_at"] = json!(format!("2026-12-0{n}T00:00:00Z"));
    image["size"] = json!(1000 + u64::from(n));
    image["disk_format"] = json!("qcow2");
    image
}

fn as_guest(image: &Value) -> GuestImage {
    GuestImage {
        image: id_of(image),
        sha512: image["os_hash_value"].as_str().unwrap().to_owned(),
        artifact: image["cf_studio_artifact"].as_str().map(str::to_owned),
        revision: image["cf_studio_revision"].as_str().map(str::to_owned),
        cloud: None,
    }
}

/// This backend, its release's guest image named but never published.
fn unpublished(host: &str) -> Arc<ImageSync> {
    let sync = test_sync(host);
    let mut away = env(host);
    away.reference = format!("{host}/{REPO}:sha-fedcba987654");
    *lock(&sync.test_env) = Some(away);
    sync
}

#[tokio::test]
async fn after_a_restart_launches_boot_the_last_good_image_while_the_release_is_unpublished() {
    let (host, _fake) = fake(publish_disk(disk(30_000), None)).await;
    let store = Arc::new(Store::default());
    *lock(&store.settings) = Some(json!(managed_settings()));
    // Yesterday's release synced: the store keeps it as the last good image.
    let sync = test_sync(&host);
    sync.attach(store.clone());
    sync.configure(&managed_settings(), Some(&credential()));
    let outcome = settled(&sync).await.outcome.unwrap();
    let stored: Settings = serde_json::from_value(lock(&store.settings).clone().unwrap()).unwrap();
    let good = stored.last_good_image.clone().unwrap();
    assert_eq!(
        (good.image, good.sha512.as_str(), good.artifact.as_deref()),
        (
            outcome.image_id,
            outcome.sha512.as_str(),
            Some(outcome.artifact.as_str())
        )
    );
    assert_eq!(good.revision.as_deref(), Some(outcome.revision.as_str()));
    assert_eq!(good.release(), "sha-0123456789ab");

    // Tonight's promotion: a new backend whose release's image was never
    // built. Its memory is empty and the settings no longer record the
    // image itself; the last good one still boots.
    let mut promoted = stored.clone();
    if let Provider::OpenStack { image, sha512, .. } = &mut promoted.provider {
        *image = None;
        *sha512 = None;
    }
    promoted.launchable().unwrap();
    let restarted = unpublished(&host);
    restarted.attach(store.clone());
    assert_eq!(
        restarted.effective(&promoted),
        Some((outcome.image_id, outcome.sha512.clone()))
    );
    restarted.configure(&promoted, Some(&credential()));
    let status = settled_after_start(&restarted).await;
    assert_eq!(status.state, JobState::Failed, "{status:?}");
    assert_eq!(status.attempt, 1, "an unpublished image is not retried");
    assert_eq!(
        restarted.effective(&promoted),
        Some((outcome.image_id, outcome.sha512.clone()))
    );
    // The check warns, never blocks, and says which image boots.
    let (check, record) = restarted.readiness(&promoted, Some(&credential())).await;
    assert!(!check.ok && check.warning && !check.blocks(), "{check:?}");
    assert!(
        check.detail.starts_with(
            "sha-fedcba987654's guest image is not published; launches use sha-0123456789ab's image"
        ),
        "{check:?}"
    );
    assert_eq!(record, None);
    // With nothing to fall back on, it blocks.
    let mut bare = promoted.clone();
    bare.last_good_image = None;
    let fresh = unpublished(&host);
    let (check, _) = fresh.readiness(&bare, Some(&credential())).await;
    assert!(check.blocks(), "{check:?}");
    assert!(check.detail.contains("is not published"), "{check:?}");
    assert_eq!(fresh.effective(&bare), None);
}

#[tokio::test]
async fn while_the_release_syncs_the_check_warns_and_launches_use_the_last_good_image() {
    let (host, fake) = fake(publish_disk(disk(400_000), None)).await;
    let previous = release_image(&host, 1);
    let mut settings = managed_settings();
    settings.last_good_image = Some(as_guest(&previous));
    {
        let mut state = fake.lock().unwrap();
        state.images.push(previous.clone());
        state.slow = true;
    }
    let sync = test_sync(&host);
    assert_eq!(
        sync.effective(&settings).map(|(id, _)| id),
        Some(id_of(&previous))
    );
    sync.configure(&settings, Some(&credential()));
    let (check, record) = sync.readiness(&settings, Some(&credential())).await;
    assert!(check.warning && !check.ok, "{check:?}");
    assert!(
        check.detail.starts_with("syncing sha-0123456789ab"),
        "{check:?}"
    );
    assert!(
        check.detail.contains(&format!(
            "launches use sha-111111111111's image ({})",
            id_of(&previous)
        )),
        "{check:?}"
    );
    assert_eq!(record, None);
    assert_eq!(
        sync.effective(&settings).map(|(id, _)| id),
        Some(id_of(&previous))
    );
    sync.cancel();
    settled(&sync).await;
    // The last good image gone from Glance: nothing boots, the check blocks.
    fake.lock()
        .unwrap()
        .images
        .retain(|i| i["id"] != previous["id"]);
    let (check, _) = sync.readiness(&settings, Some(&credential())).await;
    assert!(check.blocks(), "{check:?}");
    sync.cancel();
    settled(&sync).await;
}

#[tokio::test]
async fn a_chosen_image_boots_whatever_the_release_syncs() {
    let (host, fake) = fake(publish_disk(disk(20_000), None)).await;
    let previous = release_image(&host, 2);
    fake.lock().unwrap().images.push(previous.clone());
    let sync = test_sync(&host);
    let (settings, by) = choice::chosen(
        &sync,
        managed_settings(),
        &credential(),
        &choice::VmGuestImageChoice {
            mode: "pinned".into(),
            image_id: Some(id_of(&previous).to_string()),
        },
    )
    .await
    .unwrap();
    // Its build cannot be read from the registry (only this release is
    // published there): Glance's own hash is what was checked.
    assert_eq!(by, Some("glance"));
    assert_eq!(settings.image_mode, ImageMode::Pinned);
    let chosen = settings.pinned_image.clone().unwrap();
    assert_eq!(chosen.image, id_of(&previous));
    assert_eq!(chosen.revision.as_deref(), Some("2".repeat(40).as_str()));
    settings.launchable().unwrap();

    // The release's sync runs and finishes; launches stay on the choice.
    sync.configure(&settings, Some(&credential()));
    let status = settled_after_start(&sync).await;
    assert_eq!(status.state, JobState::Succeeded, "{status:?}");
    let new = status.outcome.unwrap();
    assert_ne!(new.image_id, chosen.image);
    assert_eq!(
        sync.effective(&settings),
        Some((chosen.image, chosen.sha512.clone()))
    );
    let (check, record) = sync.readiness(&settings, Some(&credential())).await;
    assert!(check.ok, "{check:?}");
    assert_eq!(record, None, "the settings keep what they record");
    assert!(check.detail.contains("sha-222222222222") && check.detail.contains("is chosen"));
    assert!(
        check.detail.contains(&format!(
            "this Studio version's image sha-0123456789ab is available (image {})",
            new.image_id
        )),
        "{check:?}"
    );
    // Back to following the release: this release's image boots.
    let (following, by) = choice::chosen(
        &sync,
        settings.clone(),
        &credential(),
        &choice::VmGuestImageChoice {
            mode: "follow_release".into(),
            image_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(by, None);
    assert_eq!(following.image_mode, ImageMode::FollowRelease);
    assert!(following.pinned_image.is_none());
    assert_eq!(
        sync.effective(&following).map(|(id, _)| id),
        Some(new.image_id)
    );
    // The chosen image gone from Glance: the check blocks, launches do not
    // move to another image.
    fake.lock()
        .unwrap()
        .images
        .retain(|i| i["id"] != previous["id"]);
    let (gone, _) = sync.readiness(&settings, Some(&credential())).await;
    assert!(
        gone.blocks() && gone.detail.contains("not active"),
        "{gone:?}"
    );
    assert_eq!(
        sync.effective(&settings).map(|(id, _)| id),
        Some(chosen.image)
    );
}

#[tokio::test]
async fn choosing_checks_the_image_against_glance_and_its_build() {
    let (host, fake) = fake(publish_disk(disk(20_000), None)).await;
    let release = run_publish(&host, &[]).await.unwrap();
    let sync = test_sync(&host);
    let pin = |id: Uuid| choice::VmGuestImageChoice {
        mode: "pinned".into(),
        image_id: Some(id.to_string()),
    };
    // This release's image: its SHA-512 is the build's, read from the registry.
    let (settings, by) = choice::chosen(
        &sync,
        managed_settings(),
        &credential(),
        &pin(release.image_id),
    )
    .await
    .unwrap();
    assert_eq!(by, Some("registry"));
    assert_eq!(settings.pinned_image.unwrap().sha512, release.sha512);
    // Glance holds another disk under that artifact: refused.
    let forged = {
        let mut state = fake.lock().unwrap();
        let mut image = state.images[0].clone();
        image["id"] = json!(Uuid::new_v4());
        image["os_hash_value"] = json!("d".repeat(128));
        state.images.push(image.clone());
        id_of(&image)
    };
    let refused = choice::chosen(&sync, managed_settings(), &credential(), &pin(forged))
        .await
        .err()
        .unwrap();
    assert!(
        format!("{refused:#}").contains("not the one its build"),
        "{refused:#}"
    );
    // Not active, without a SHA-512, unknown, or no id: refused.
    let queued = Uuid::new_v4();
    let unhashed = Uuid::new_v4();
    {
        let mut state = fake.lock().unwrap();
        state
            .images
            .push(json!({"id": queued, "name": "x", "status": "queued"}));
        state
            .images
            .push(json!({"id": unhashed, "name": "y", "status": "active"}));
    }
    for (id, why) in [
        (queued, "not active"),
        (unhashed, "no SHA-512"),
        (Uuid::new_v4(), "has no image"),
    ] {
        let e = choice::chosen(&sync, managed_settings(), &credential(), &pin(id))
            .await
            .err()
            .unwrap();
        assert!(format!("{e:#}").contains(why), "{e:#}");
    }
    let no_id = choice::VmGuestImageChoice {
        mode: "pinned".into(),
        image_id: None,
    };
    assert!(
        choice::chosen(&sync, managed_settings(), &credential(), &no_id)
            .await
            .is_err()
    );
    // An administrator's own image: active with Glance's SHA-512 is enough.
    let own = Uuid::new_v4();
    fake.lock()
        .unwrap()
        .images
        .push(json!({"id": own, "name": "custom",
        "status": "active", "os_hash_algo": "sha512", "os_hash_value": "f".repeat(128)}));
    let (settings, by) = choice::chosen(&sync, managed_settings(), &credential(), &pin(own))
        .await
        .unwrap();
    assert_eq!(by, Some("glance"));
    assert_eq!(settings.pinned_image.as_ref().unwrap().artifact, None);
    // Checked again without an id: the chosen one.
    let (again, _) = choice::chosen(&sync, settings, &credential(), &no_id)
        .await
        .unwrap();
    assert_eq!(again.pinned_image.unwrap().image, own);
}

#[tokio::test]
async fn pruning_keeps_the_chosen_and_the_last_good_image() {
    let (host, fake) = fake(publish_disk(disk(10_000), None)).await;
    let images: Vec<Value> = (1..=5).map(|n| release_image(&host, n)).collect();
    fake.lock().unwrap().images = images.clone();
    let mut settings = managed_settings();
    // The oldest is chosen (while following the release, still kept), the
    // next the last good.
    settings.pinned_image = Some(as_guest(&images[0]));
    settings.last_good_image = Some(as_guest(&images[1]));
    let sync = test_sync(&host);
    sync.configure(&settings, Some(&credential()));
    let status = settled(&sync).await;
    assert_eq!(status.state, JobState::Succeeded, "{status:?}");
    let outcome = status.outcome.unwrap();
    assert_eq!(outcome.prune_error, None);
    // Releases 5 and 4 are the two previous ones; 3 goes; 1 and 2 stay.
    assert_eq!(outcome.pruned, vec![id_of(&images[2])]);
    let left: Vec<Uuid> = fake.lock().unwrap().images.iter().map(id_of).collect();
    for kept in [&images[0], &images[1], &images[3], &images[4]] {
        assert!(left.contains(&id_of(kept)), "{kept}");
    }
}

#[tokio::test]
async fn the_list_marks_each_image() {
    let (host, fake) = fake(publish_disk(disk(10_000), None)).await;
    let older = release_image(&host, 1);
    let mut unhinted = release_image(&host, 2);
    unhinted.as_object_mut().unwrap().remove("hw_firmware_type");
    let own = Uuid::new_v4();
    let foreign = old_image(
        "cf-studio-session-vm-aaaaaaaaaaa9",
        &format!(
            "registry.example.com/other/{REPO}@sha256:{}",
            "9".repeat(64)
        ),
    );
    {
        let mut state = fake.lock().unwrap();
        for image in [&older, &unhinted, &foreign] {
            state.images.push(image.clone());
        }
        state.images[0]["hw_firmware_type"] = json!("uefi");
        state.images[0]["hw_machine_type"] = json!("q35");
        state
            .images
            .push(json!({"id": own, "name": "custom", "status": "active",
            "visibility": "shared", "created_at": "2026-11-01T00:00:00Z",
            "os_hash_algo": "sha512", "os_hash_value": "f".repeat(128)}));
    }
    let sync = test_sync(&host);
    let release = {
        sync.configure(&managed_settings(), Some(&credential()));
        settled(&sync).await.outcome.unwrap()
    };
    let mut settings = recorded(&managed_settings(), own, &"f".repeat(128));
    settings.last_good_image = Some(as_guest(&unhinted));
    let view = choice::list(&sync, &settings, &credential()).await.unwrap();
    assert_eq!(view.image_mode, "follow_release");
    assert_eq!(view.release.as_deref(), Some("sha-0123456789ab"));
    assert_eq!(view.last_good_release.as_deref(), Some("sha-222222222222"));
    // The administrator's own image the settings name is what boots.
    assert_eq!(view.effective_image, Some(own.to_string()));
    let ids: Vec<&str> = view.items.iter().map(|i| i.id.as_str()).collect();
    assert!(
        !ids.contains(&foreign["id"].as_str().unwrap()),
        "another repository's"
    );
    let find = |id: Uuid| view.items.iter().find(|i| i.id == id.to_string()).unwrap();
    let this = find(release.image_id);
    assert!(this.studio && this.this_release && !this.booted);
    assert_eq!(this.release.as_deref(), Some("sha-0123456789ab"));
    assert!(this.firmware_hints);
    let one = find(id_of(&older));
    assert_eq!(
        (
            one.release.as_deref(),
            one.size,
            one.disk_format.as_deref(),
            one.status.as_str()
        ),
        (
            Some("sha-111111111111"),
            Some(1001),
            Some("qcow2"),
            "active"
        )
    );
    assert!(!one.this_release && !one.last_good);
    let two = find(id_of(&unhinted));
    assert!(two.last_good && !two.firmware_hints);
    let mine = find(own);
    assert!(!mine.studio && mine.booted && mine.release.is_none());
    // Newest first, by Glance's creation time.
    assert_eq!(view.total, view.items.len() as u32);
    let dated: Vec<&str> = view
        .items
        .iter()
        .filter_map(|i| i.created_at.as_deref())
        .collect();
    let mut sorted = dated.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(dated, sorted);
}

#[tokio::test]
async fn the_image_tools_call_the_choice_routes() {
    use axum::routing::get;
    use studio_kit_ports::mcp::Api;
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let put_seen = seen.clone();
    let router = Router::new()
        .route(
            choice::IMAGES_PATH,
            get(|| async {
                axum::Json(json!({"image_mode": "follow_release", "items": [], "total": 0}))
            }),
        )
        .route(
            choice::CHOICE_PATH,
            axum::routing::put(move |axum::Json(body): axum::Json<Value>| {
                let seen = put_seen.clone();
                async move {
                    seen.lock().unwrap().push(body.clone());
                    axum::Json(json!({"image_mode": body["mode"], "items": [], "total": 0}))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let api = Api::new(Client::builder().no_proxy().build().unwrap(), &base, None);
    let tool = |name: &str| {
        inventory::iter::<ToolSet>
            .into_iter()
            .flat_map(|set| (set.tools)())
            .find(|t| t.name == name)
            .unwrap()
    };
    let listing = tool("vm_images");
    assert!(matches!(listing.effect, Effect::Read));
    let Run::Custom(run) = listing.run else {
        panic!("custom tool")
    };
    assert_eq!(
        run(api.clone(), serde_json::Map::new()).await.unwrap()["image_mode"],
        "follow_release"
    );
    let choose = tool("vm_image_choose");
    let Run::Custom(run) = choose.run else {
        panic!("custom tool")
    };
    let image = Uuid::new_v4().to_string();
    let args = json!({"mode": "pinned", "image_id": image});
    let answer = run(api.clone(), args.as_object().unwrap().clone())
        .await
        .unwrap();
    assert_eq!(answer["image_mode"], "pinned");
    assert_eq!(seen.lock().unwrap().as_slice(), &[args]);
    // A mode the route would refuse never leaves the tool.
    let bad = json!({"mode": "latest"});
    assert!(run(api, bad.as_object().unwrap().clone()).await.is_err());
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// The choice's routes and tools are claimed in kit.json.
#[test]
fn the_choice_routes_and_tools_are_claimed_in_the_kit_json() {
    struct Unread;
    #[async_trait]
    impl studio_kit_ports::session::SettingsStore for Unread {
        async fn current(
            &self,
            _: &SecurityContext,
        ) -> Result<Option<studio_kit_ports::session::PlatformSettings>> {
            unreachable!("no route is called here")
        }
        async fn save(
            &self,
            _: &SecurityContext,
            _: Value,
            _: studio_kit_ports::session::CredentialChange,
        ) -> Result<studio_kit_ports::session::PlatformSettings> {
            unreachable!("no route is called here")
        }
    }
    fn unanswered(r: Refusal) -> CanonicalError {
        unreachable!("no route is called here: {r:?}")
    }
    let routes = choice::ChoiceRoutes {
        hub: Arc::new(ClientHub::new()),
        storage: Arc::new(Unread),
        refused: unanswered,
    };
    let openapi = toolkit::api::OpenApiRegistryImpl::new();
    let _router = routes.register_rest(Router::new(), &openapi);
    let kit: Value = serde_json::from_str(include_str!("../../kit.json")).unwrap();
    let listed = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(str::to_owned))
            .collect()
    };
    let claim = kit["gears"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["gear"] == GEAR)
        .unwrap();
    let mut served: Vec<String> = openapi
        .operation_specs
        .iter()
        .map(|e| format!("{} {}", e.value().method.as_str(), e.value().path))
        .collect();
    served.sort();
    assert_eq!(
        served,
        vec![
            format!("GET {}", choice::IMAGES_PATH),
            format!("PUT {}", choice::CHOICE_PATH)
        ]
    );
    assert!(listed(&kit["permissions"]["reads"]).contains(&served[0]));
    assert!(listed(&kit["permissions"]["writes"]).contains(&served[1]));
    assert!(listed(&claim["routes"]).contains(&served[1]));
    for tool in ["vm_images", "vm_image_choose"] {
        assert!(
            listed(&claim["mcp_tools"]).iter().any(|t| t == tool),
            "{tool} is not claimed"
        );
    }
}

#[path = "image_import_volume_tests.rs"]
mod volume;
