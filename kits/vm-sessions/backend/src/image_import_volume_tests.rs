//! The import through a volume (image_import_volume.rs) against the fake
//! registry of the sync's tests and the fake cloud (fake_cloud.rs): Nova,
//! Neutron, Cinder and Glance; the helper VM's listener is a stand-in.
use super::*;
use crate::fake_cloud;
use import_volume::{IMPORT_TAG, Strategy};

const GIB: u64 = 1 << 30;

/// A disk that starts as a qcow2 of `virtual_size` does.
fn qcow2(virtual_size: u64, len: usize) -> Vec<u8> {
    let mut d = disk(len);
    d[..72].fill(0);
    d[..4].copy_from_slice(b"QFI\xfb");
    d[4..8].copy_from_slice(&3u32.to_be_bytes());
    d[20..24].copy_from_slice(&16u32.to_be_bytes());
    d[24..32].copy_from_slice(&virtual_size.to_be_bytes());
    d
}

/// The helper's listener: answers as the script does, to the poll token.
async fn helper(answer: Value) -> String {
    let router = Router::new().fallback(move |headers: HeaderMap| {
        let answer = answer.clone();
        async move {
            if headers.get("X-Studio-Probe").is_none() {
                return (StatusCode::FORBIDDEN, axum::Json(Value::Null));
            }
            (StatusCode::OK, axum::Json(answer))
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    format!("http://{addr}")
}

const RAW: &str = "ab";

fn raw_sha512() -> String {
    RAW.repeat(64)
}

/// What Glance records for the qcow2 Cinder makes of the volume: no
/// function of the raw hash.
fn qcow2_sha512() -> String {
    "9a".repeat(64)
}

fn finished(raw_bytes: u64) -> Value {
    json!({"phase": "done", "finished": true, "ok": true, "done": raw_bytes, "total": raw_bytes,
        "raw_sha512": raw_sha512(), "raw_bytes": raw_bytes, "converter": "built-in"})
}

struct Stand {
    env: Env,
    cloud: CloudSettings,
    state: fake_cloud::Shared,
    sha512: String,
}

/// A registry with a 3 GiB guest disk, a cloud with a Debian image whose
/// Glance refuses uploads, and a helper answering `answer`.
async fn stand(answer: Value) -> Stand {
    let published = publish_disk(qcow2(3 * GIB - 5, 70_001), None);
    let sha512 = published.sha512.clone();
    let (registry, _) = fake(published).await;
    let (cloud_url, state) = fake_cloud::start().await;
    {
        let mut s = state.lock().unwrap();
        s.forbid_upload = true;
        s.upload_hash = Some(raw_sha512());
        s.qcow2_hash = Some(qcow2_sha512());
        s.images = vec![
            json!({"id": Uuid::from_u128(20), "name": "Debian 12", "status": "active",
                "visibility": "public", "size": 400u64 << 20}),
        ];
    }
    Stand {
        env: Env {
            reference: format!("{registry}/{REPO}:sha-0123456789ab"),
            registry_auth: None,
            import: Strategy::Auto,
            cloud: Some(cloud_url),
            helper: Some(helper(answer).await),
        },
        cloud: CloudSettings {
            auth_url: "https://keystone.example.com/v3".into(),
            project: Some(Uuid::from_u128(1)),
            explicit: None,
            volume: import_volume::Target {
                network: Some(Uuid::from_u128(2)),
                volume_type: Some("standard".into()),
                backend_ip: Some("10.0.0.1".parse().unwrap()),
            },
        },
        state,
        sha512,
    }
}

impl Stand {
    async fn publish(&self) -> Result<SyncOutcome> {
        let progress = Progress::default();
        let created = Mutex::new(None);
        publish(
            &self.env,
            &self.cloud,
            &credential(),
            &[],
            &progress,
            &created,
        )
        .await
    }

    /// Nothing of the import is left: no server, port, group or volume, no
    /// test image, and only `images` beside the Debian one.
    fn assert_cleaned(&self, images: usize) {
        let s = self.state.lock().unwrap();
        assert!(s.servers.is_empty(), "the helper server is deleted");
        assert!(s.ports.is_empty(), "the helper port is deleted");
        assert!(s.volumes.is_empty(), "the import volume is deleted");
        let name = format!("studio-vm-import-{}", crate::security_group::installation());
        assert!(
            s.groups.values().all(|g| g["name"] != name.as_str()),
            "the temporary group is deleted"
        );
        assert!(
            s.images
                .iter()
                .all(|i| i["name"] != "cf-studio-upload-probe"),
            "the test upload's image is deleted"
        );
        assert_eq!(s.images.len(), images + 1, "{:#?}", s.images);
    }

    /// The `os-volume_upload_image` actions Cinder was asked for.
    fn uploads(&self) -> Vec<Value> {
        let s = self.state.lock().unwrap();
        s.log
            .iter()
            .filter(|r| r.0 == Method::POST && r.1.ends_with("/action"))
            .map(|r| r.2["os-volume_upload_image"].clone())
            .collect()
    }

    fn image(&self, id: Uuid) -> Value {
        let s = self.state.lock().unwrap();
        s.images
            .iter()
            .find(|i| i["id"] == json!(id))
            .unwrap()
            .clone()
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        let s = self.state.lock().unwrap();
        s.log
            .iter()
            .filter(|r| r.0 == Method::POST && r.1 == path)
            .map(|r| r.2.clone())
            .collect()
    }
}

#[tokio::test]
async fn a_cloud_that_refuses_uploads_gets_the_image_through_a_volume() {
    let stand = stand(finished(3 * GIB)).await;
    // What an interrupted import left is swept first.
    let name = format!("studio-vm-import-{}", crate::security_group::installation());
    stand.state.lock().unwrap().servers.insert(
        Uuid::from_u128(9).to_string(),
        json!({"id": Uuid::from_u128(9), "name": name, "status": "ACTIVE", "tags": [IMPORT_TAG], "metadata": {}}),
    );
    let outcome = stand.publish().await.unwrap();
    assert_eq!(outcome.import, Strategy::Volume);
    assert!(!outcome.reused);
    // Cinder was asked for a qcow2 image, once.
    let uploads = stand.uploads();
    assert_eq!(uploads.len(), 1, "{uploads:?}");
    assert_eq!(uploads[0]["disk_format"], "qcow2");
    assert_eq!(uploads[0]["container_format"], "bare");
    // The pin records what Glance stores (its hash of Cinder's qcow2); the
    // build's qcow2 SHA-512 and the volume's raw one stay beside it.
    assert_eq!(outcome.sha512, qcow2_sha512());
    assert_eq!(outcome.disk_sha512, stand.sha512);
    stand.assert_cleaned(1);
    {
        let s = stand.state.lock().unwrap();
        // One test byte, refused; never the disk.
        assert_eq!(s.image_uploads, 1);
        let image = s
            .images
            .iter()
            .find(|i| i["id"] == json!(outcome.image_id))
            .unwrap();
        assert_eq!(image["status"], "active");
        assert_eq!(image["visibility"], "private");
        assert_eq!(image["disk_format"], "qcow2");
        assert_eq!(image["os_hash_value"], qcow2_sha512().as_str());
        assert_eq!(image["cf_studio_raw_sha512"], raw_sha512().as_str());
        // From the virtual size, not the (small) qcow2 file.
        assert_eq!(image["min_disk"], 3);
        assert_eq!(image["name"], "cf-studio-session-vm-0123456789ab");
        assert_eq!(image["cf_studio_artifact"], outcome.artifact.as_str());
        assert_eq!(image["cf_studio_import"], "volume");
        assert_eq!(image["cf_studio_disk_sha512"], stand.sha512.as_str());
        assert_eq!(image["cf_studio_revision"], outcome.revision.as_str());
        assert_eq!(image["hw_disk_bus"], "virtio");
        assert_eq!(image["hw_firmware_type"], "uefi");
        assert_eq!(image["hw_machine_type"], "q35");
        assert!(
            image["cf_studio_session_image"]
                .as_str()
                .unwrap()
                .contains("@sha256:")
        );
    }
    // The volume: the disk's virtual size rounded up, the settings' type.
    let volumes = stand.posts("/volumes");
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0]["volume"]["size"], 3);
    assert_eq!(volumes[0]["volume"]["volume_type"], "standard");
    // The helper: the smallest flavor with 1 GiB, booted from the Debian
    // image with room for the qcow2, the volume as its second disk.
    let servers = stand.posts("/v2.1/servers");
    let server = &servers[0]["server"];
    assert_eq!(server["flavorRef"], "f-small");
    assert_eq!(server["tags"], json!([IMPORT_TAG]));
    let root = &server["block_device_mapping_v2"][0];
    assert_eq!(root["uuid"], json!(Uuid::from_u128(20)));
    assert_eq!(root["volume_size"], 10 + 1 + 2);
    assert_eq!(root["volume_type"], "standard");
    let second = &server["block_device_mapping_v2"][1];
    assert_eq!(second["source_type"], "volume");
    assert_eq!(second["delete_on_termination"], false);
    let data = String::from_utf8(
        STANDARD
            .decode(server["user_data"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    let config: Value = serde_json::from_str(&data["#cloud-config\n".len()..]).unwrap();
    let files = config["write_files"].as_array().unwrap();
    assert_eq!(files[0]["path"], "/run/studio-import/import.py");
    let written: Value = serde_json::from_slice(
        &STANDARD
            .decode(files[1]["content"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(written["disk_sha512"], stand.sha512.as_str());
    assert_eq!(written["volume_bytes"], 3 * GIB);
    assert_eq!(written["volume_id"], second["uuid"]);
    assert_eq!(written["port"], 3003);
    assert_eq!(written["disk"], DISK);
    // Anonymous: the helper runs the token flow itself; no credential.
    assert!(written["registry"]["token"].is_null());
    assert!(
        written["registry"]["digest"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );
    // The temporary group admits the backend alone on 3003, egress open.
    let rules = stand.posts("/v2.0/security-group-rules");
    assert!(
        rules
            .iter()
            .any(|r| r["security_group_rule"]["direction"] == "ingress"
                && r["security_group_rule"]["remote_ip_prefix"] == "10.0.0.1/32"
                && r["security_group_rule"]["port_range_min"] == 3003)
    );
    // A rerun takes the image already there.
    let again = stand.publish().await.unwrap();
    assert!(again.reused);
    assert_eq!(again.image_id, outcome.image_id);
    assert_eq!(
        (again.import, again.sha512.as_str()),
        (Strategy::Volume, qcow2_sha512().as_str())
    );
    assert_eq!(stand.posts("/volumes").len(), 1);
}

#[tokio::test]
async fn a_raw_image_an_older_release_imported_is_reused() {
    let stand = stand(finished(3 * GIB)).await;
    let outcome = stand.publish().await.unwrap();
    // As an older release left it: raw, hashed as the helper read it back,
    // without the raw-hash property.
    {
        let mut s = stand.state.lock().unwrap();
        let image = s
            .images
            .iter_mut()
            .find(|i| i["id"] == json!(outcome.image_id))
            .unwrap();
        image["disk_format"] = json!("raw");
        image["os_hash_value"] = json!(raw_sha512());
        let props = image.as_object_mut().unwrap();
        props.remove("cf_studio_raw_sha512");
        // Nor the firmware hints, which came later.
        props.remove("hw_firmware_type");
        props.remove("hw_machine_type");
    }
    let again = stand.publish().await.unwrap();
    assert!(again.reused);
    assert_eq!(again.image_id, outcome.image_id);
    assert_eq!(again.sha512, raw_sha512());
    assert_eq!(stand.posts("/volumes").len(), 1);
    // Given the firmware hints in place.
    let image = stand.image(outcome.image_id);
    assert_eq!(image["hw_firmware_type"], "uefi");
    assert_eq!(image["hw_machine_type"], "q35");
}

#[tokio::test]
async fn a_cloud_that_refuses_qcow2_gets_a_raw_image() {
    for refusal in ["error", "killed"] {
        let stand = stand(finished(3 * GIB)).await;
        stand.state.lock().unwrap().qcow2_refusal = Some(refusal);
        let outcome = stand.publish().await.unwrap();
        let formats: Vec<Value> = stand
            .uploads()
            .iter()
            .map(|u| u["disk_format"].clone())
            .collect();
        assert_eq!(formats, [json!("qcow2"), json!("raw")], "{refusal}");
        // Raw is byte for byte the volume: Glance's hash is the helper's.
        assert_eq!(outcome.sha512, raw_sha512(), "{refusal}");
        let image = stand.image(outcome.image_id);
        assert_eq!(image["disk_format"], "raw");
        assert_eq!(image["min_disk"], 3);
        // A killed qcow2 image is deleted: only the raw one is left.
        stand.assert_cleaned(1);
    }
}

#[tokio::test]
async fn a_helper_that_fails_to_boot_leaves_nothing_behind() {
    let stand = stand(finished(3 * GIB)).await;
    stand.state.lock().unwrap().server_status = Some("ERROR".into());
    let error = stand.publish().await.unwrap_err();
    assert!(format!("{error:#}").contains("No valid host"), "{error:#}");
    assert!(!is_permanent(&error), "a retry may find a host");
    stand.assert_cleaned(0);
}

#[tokio::test]
async fn a_disk_that_is_not_the_builds_is_refused_in_the_helper() {
    let stand = stand(
        json!({"phase": "failed", "finished": true, "ok": false, "permanent": true,
        "error": "the disk in the containerDisk does not match its recorded SHA-512"}),
    )
    .await;
    let error = stand.publish().await.unwrap_err();
    assert!(is_permanent(&error), "{error:#}");
    assert!(format!("{error:#}").contains("recorded SHA-512"));
    // Nothing reached Glance.
    assert_eq!(stand.state.lock().unwrap().image_uploads, 1);
    stand.assert_cleaned(0);
}

#[tokio::test]
async fn a_raw_image_glance_hashed_otherwise_than_the_helper_wrote_is_deleted() {
    let stand = stand(finished(3 * GIB)).await;
    {
        let mut s = stand.state.lock().unwrap();
        s.qcow2_refusal = Some("error");
        s.upload_hash = Some("cd".repeat(64));
    }
    let error = stand.publish().await.unwrap_err();
    assert!(is_permanent(&error), "{error:#}");
    assert!(format!("{error:#}").contains("was deleted"), "{error:#}");
    stand.assert_cleaned(0);
}

#[tokio::test]
async fn auto_uploads_directly_where_glance_allows_it_and_remembers() {
    let stand = stand(finished(3 * GIB)).await;
    stand.state.lock().unwrap().forbid_upload = false;
    let outcome = stand.publish().await.unwrap();
    assert_eq!(outcome.import, Strategy::Direct);
    assert_eq!(outcome.sha512, stand.sha512);
    assert!(stand.posts("/volumes").is_empty());
    // The test byte, then the disk.
    assert_eq!(stand.state.lock().unwrap().image_uploads, 2);
    stand.assert_cleaned(1);
    // The answer is remembered for this cloud: the next upload is not tested.
    let id = outcome.image_id;
    stand
        .state
        .lock()
        .unwrap()
        .images
        .retain(|i| i["id"] != json!(id));
    let again = stand.publish().await.unwrap();
    assert_eq!(again.import, Strategy::Direct);
    assert_eq!(stand.state.lock().unwrap().image_uploads, 3);
}

#[tokio::test]
async fn a_forced_strategy_is_followed() {
    // Forced direct on a cloud that refuses uploads: refused, no volume.
    let mut stand = stand(finished(3 * GIB)).await;
    stand.env.import = Strategy::Direct;
    let error = stand.publish().await.unwrap_err();
    assert!(format!("{error:#}").contains("HTTP 403"), "{error:#}");
    assert!(stand.posts("/volumes").is_empty());
    stand.assert_cleaned(0);
    // Forced volume: no test upload at all.
    stand.env.import = Strategy::Volume;
    let uploads = stand.state.lock().unwrap().image_uploads;
    let outcome = stand.publish().await.unwrap();
    assert_eq!(outcome.import, Strategy::Volume);
    assert_eq!(stand.state.lock().unwrap().image_uploads, uploads);
    stand.assert_cleaned(1);
}

#[tokio::test]
async fn without_a_session_network_the_volume_path_says_so() {
    let mut stand = stand(finished(3 * GIB)).await;
    stand.cloud.volume.network = None;
    let error = stand.publish().await.unwrap_err();
    assert!(is_permanent(&error));
    assert!(
        format!("{error:#}").contains("session network"),
        "{error:#}"
    );
    stand.assert_cleaned(0);
}
