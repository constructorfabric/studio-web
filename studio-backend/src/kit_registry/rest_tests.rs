//! The platform shelf (#1156) through its routes, over account-management as
//! the gear keeps its documents (`AmInstalledStore`): who may change it, what
//! the catalogue lists, the slug rule across both shelves, and a platform
//! kit's screens served under one grant to every organization.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::Mutex;

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    TenantId, TenantStatus, UpdateTenantRequest, UpsertMetadataRequest,
};
use gts::GtsTypeId;
use serde_json::{Value, json};
use time::OffsetDateTime;
use toolkit::api::OpenApiRegistryImpl;
use toolkit_odata::{ODataQuery, Page, PageInfo};

use super::*;
use crate::kit_registry::installed::{AmInstalledStore, PLATFORM_TENANT};
use crate::kit_registry::shelf::{Fetched, KitOrigin, KitSourceReader, SourceInput};
use crate::kit_registry::shelf_bundles::{ShelfBundles, ShelfLookup};
use crate::kit_registry::testing::{
    ADMIN, Admins, GUARD, NOTES, ORG, PLATFORM_ADMIN, anyone, caller, fake_kits,
};

/// A second organization, beside [`ORG`].
const OTHER: Uuid = Uuid::from_u128(0xc31e);
const MEMBER: Uuid = Uuid::from_u128(0x3e);
const COMMIT: &str = "1111111111111111111111111111111111111111";
const MFE_MANIFEST: &str = r#"{"manifest": {"id": "ops"}, "entries": [], "extensions": []}"#;

fn tenant(id: Uuid, parent: Option<Uuid>) -> Tenant {
    let now = OffsetDateTime::now_utc();
    Tenant {
        id: TenantId(id),
        name: format!("t-{id}"),
        status: TenantStatus::Active,
        tenant_type: Some(crate::organizations::sdk::ORGANIZATION_TENANT_TYPE.to_owned()),
        parent_id: parent.map(TenantId),
        self_managed: false,
        depth: 1,
        child_count: 0,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    }
}

/// Account-management as far as the installed-kits documents need it: the
/// platform root with two organizations under it, and one metadata document
/// per tenant.
#[derive(Default)]
struct Am {
    docs: Mutex<HashMap<Uuid, (Value, i64)>>,
}

fn entry((value, version): (Value, i64)) -> MetadataEntry {
    MetadataEntry::new(
        GtsTypeId::new(super::super::installed::KITS_INSTALLED_METADATA_TYPE),
        value,
        OffsetDateTime::now_utc(),
        version,
    )
}

#[async_trait::async_trait]
impl AccountManagementClient for Am {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        _: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn get_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        if id == PLATFORM_TENANT {
            Ok(tenant(id, None))
        } else {
            Ok(tenant(id, Some(PLATFORM_TENANT)))
        }
    }
    async fn list_children(
        &self,
        _: &SecurityContext,
        parent: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<Tenant>, CanonicalError> {
        let items = if parent == PLATFORM_TENANT {
            vec![
                tenant(ORG, Some(PLATFORM_TENANT)),
                tenant(OTHER, Some(PLATFORM_TENANT)),
            ]
        } else {
            Vec::new()
        };
        Ok(Page::new(
            items,
            PageInfo {
                next_cursor: None,
                prev_cursor: None,
                limit: 200,
            },
        ))
    }
    async fn update_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: UpdateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn suspend_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn unsuspend_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn delete_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn create_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: IdpNewUser,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn get_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn list_users(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: ListUsersQuery,
    ) -> Result<Page<IdpUser>, CanonicalError> {
        unimplemented!()
    }
    async fn delete_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
    async fn update_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
        _: IdpUserPatch,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn create_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: String,
        _: Vec<String>,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!()
    }
    async fn list_service_accounts(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Vec<IdpServiceAccountSummary>, CanonicalError> {
        unimplemented!()
    }
    async fn rotate_service_account_secret(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!()
    }
    async fn revoke_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
    async fn get_metadata(
        &self,
        _: &SecurityContext,
        tenant: Uuid,
        _: GtsTypeId,
    ) -> Result<MetadataEntry, CanonicalError> {
        self.docs
            .lock()
            .unwrap()
            .get(&tenant)
            .cloned()
            .map(entry)
            .ok_or_else(|| {
                KitRegistryError::not_found("no installed kits")
                    .with_resource(tenant.to_string())
                    .create()
            })
    }
    async fn resolve_metadata(
        &self,
        _: &SecurityContext,
        tenant: Uuid,
        _: GtsTypeId,
    ) -> Result<Option<MetadataEntry>, CanonicalError> {
        Ok(self.docs.lock().unwrap().get(&tenant).cloned().map(entry))
    }
    async fn list_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<MetadataEntry>, CanonicalError> {
        unimplemented!()
    }
    async fn upsert_metadata(
        &self,
        _: &SecurityContext,
        tenant: Uuid,
        request: UpsertMetadataRequest,
    ) -> Result<MetadataEntry, CanonicalError> {
        let mut docs = self.docs.lock().unwrap();
        let version = docs.get(&tenant).map_or(0, |(_, v)| *v);
        let written = (request.value, version + 1);
        docs.insert(tenant, written.clone());
        Ok(entry(written))
    }
    async fn delete_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
}

/// A repository with one kit per directory: the directory's last segment is
/// its slug, with one bundle `mfe/ops` whose manifest reads.
struct Repo;

#[async_trait::async_trait]
impl KitSourceReader for Repo {
    async fn fetch(
        &self,
        _: &SecurityContext,
        _: Uuid,
        input: &SourceInput,
    ) -> Result<Fetched, Refusal> {
        let slug = input.path.rsplit('/').next().unwrap_or("ops");
        Ok(Fetched {
            provider: "github".into(),
            commit: COMMIT.into(),
            file: super::super::manifest::KIT_JSON,
            body: format!(
                r#"{{"slug": "{slug}", "name": "Ops", "levels": ["organization", "project"],
                    "mfe": ["mfe/ops"]}}"#
            ),
            repository_url: "https://github.com/acme/kits".into(),
        })
    }

    async fn read_file(
        &self,
        _: &SecurityContext,
        _: Uuid,
        origin: &KitOrigin,
        path: &str,
    ) -> Result<Option<Vec<u8>>, Refusal> {
        assert_eq!(origin.commit, COMMIT, "read at the pinned commit");
        Ok(path
            .ends_with("mfe/ops/mfe-manifest.json")
            .then(|| MFE_MANIFEST.as_bytes().to_vec()))
    }
}

struct Stand {
    service: Arc<KitRegistryService>,
    installer: Arc<KitInstaller>,
}

impl Stand {
    fn new() -> Self {
        let am: Arc<dyn AccountManagementClient> = Arc::new(Am::default());
        let service = KitRegistryService::new(
            Arc::clone(&am),
            Arc::new(toolkit::client_hub::ClientHub::new()),
        )
        .unwrap();
        let installer = Arc::new(
            KitInstaller::new(
                service.catalogue(),
                Arc::new(AmInstalledStore::new(am)),
                Arc::new(Admins),
            )
            .with_reader(Arc::new(Repo)),
        );
        let service = Arc::new(service);
        service.bundles().add_source(Arc::new(ShelfBundles::new(
            Arc::clone(&installer) as Arc<dyn ShelfLookup>
        )));
        Self { service, installer }
    }

    /// The routes, with `ctx` signed in as the gateway would.
    async fn serve_as(&self, ctx: SecurityContext) -> String {
        let openapi = OpenApiRegistryImpl::new();
        let app = register_routes(
            Router::new(),
            &openapi,
            Arc::clone(&self.service),
            Arc::clone(&self.installer),
            anyone(),
        )
        .layer(Extension(ctx));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        origin
    }
}

fn source(dir: &str) -> Value {
    json!({
        "connection_id": Uuid::from_u128(0xc0),
        "repository": "acme/kits",
        "path": dir,
        "ref": "main",
    })
}

fn input(dir: &str) -> SourceInput {
    SourceInput {
        connection_id: Uuid::from_u128(0xc0),
        repository: "acme/kits".into(),
        path: dir.into(),
        git_ref: Some("main".into()),
        slug: None,
    }
}

/// The `type` of each violation of a problem, and their subjects.
fn violations(body: &Value) -> Vec<(String, String)> {
    body["context"]["violations"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|v| {
            let kind = v.get("type_").or_else(|| v.get("type"));
            (
                kind.and_then(Value::as_str).unwrap_or_default().to_owned(),
                v["subject"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn only_a_platform_administrator_changes_the_platform_shelf() {
    let stand = Stand::new();
    let http = reqwest::Client::new();
    let platform = stand
        .serve_as(caller(PLATFORM_ADMIN, PLATFORM_TENANT))
        .await;
    let added = http
        .post(format!("{platform}/studio-kits/v1/platform-shelf"))
        .json(&source("kits/ops"))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), 200, "{}", added.text().await.unwrap());

    // An organization's administrator and a member: every change is 403,
    // listing is not.
    for subject in [ADMIN, MEMBER] {
        let origin = stand.serve_as(caller(subject, ORG)).await;
        let base = format!("{origin}/studio-kits/v1/platform-shelf");
        let answers = [
            http.post(format!("{base}/preview"))
                .json(&source("kits/other"))
                .send()
                .await
                .unwrap(),
            http.post(&base)
                .json(&source("kits/other"))
                .send()
                .await
                .unwrap(),
            http.post(format!("{base}/ops/refresh"))
                .send()
                .await
                .unwrap(),
            http.delete(format!("{base}/ops")).send().await.unwrap(),
        ];
        for answer in answers {
            assert_eq!(answer.status(), 403);
            let body = answer.text().await.unwrap();
            assert!(body.contains("PLATFORM_ADMIN_REQUIRED"), "{body}");
        }
        let listed: Value = http.get(&base).send().await.unwrap().json().await.unwrap();
        assert_eq!(listed["total"], 1, "{listed}");
        assert_eq!(listed["items"][0]["kit"]["slug"], "ops", "{listed}");
    }

    // The platform administrator refreshes and removes it.
    let base = format!("{platform}/studio-kits/v1/platform-shelf");
    let refreshed = http
        .post(format!("{base}/ops/refresh"))
        .send()
        .await
        .unwrap();
    assert_eq!(refreshed.status(), 200);
    let removed = http.delete(format!("{base}/ops")).send().await.unwrap();
    assert_eq!(removed.status(), 204);
    let missing = http.delete(format!("{base}/ops")).send().await.unwrap();
    assert_eq!(missing.status(), 404);
}

#[tokio::test]
async fn every_organizations_catalogue_lists_the_platform_shelf() {
    let _kits = fake_kits();
    let stand = Stand::new();
    let http = reqwest::Client::new();
    stand
        .installer
        .add_platform_shelf_kit(&caller(PLATFORM_ADMIN, PLATFORM_TENANT), input("kits/ops"))
        .await
        .unwrap();
    for org in [ORG, OTHER] {
        let origin = stand.serve_as(caller(MEMBER, org)).await;
        let only: Value = http
            .get(format!(
                "{origin}/studio-kits/v1/catalog?shelf=platform&organization_id={org}"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(only["total"], 1, "{only}");
        assert_eq!(only["items"][0]["slug"], "ops");
        assert_eq!(only["items"][0]["shelf"], "platform");
        // Without the filter it sits beside the library's kits.
        let all: Value = http
            .get(format!("{origin}/studio-kits/v1/catalog?limit=200"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let items = all["items"].as_array().unwrap();
        assert!(items.iter().any(|k| k["slug"] == "ops"), "{all}");
        assert!(items.iter().any(|k| k["shelf"] == "builtin"), "{all}");
        // The library's own shelf lists no platform kit.
        let builtin: Value = http
            .get(format!(
                "{origin}/studio-kits/v1/catalog?shelf=builtin&limit=200"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            builtin["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|k| k["shelf"] == "builtin"),
            "{builtin}"
        );
    }
}

#[tokio::test]
async fn one_slug_is_one_kit_across_the_library_and_both_shelves() {
    let _kits = fake_kits();
    let stand = Stand::new();
    let http = reqwest::Client::new();
    let platform = stand
        .serve_as(caller(PLATFORM_ADMIN, PLATFORM_TENANT))
        .await;
    let base = format!("{platform}/studio-kits/v1/platform-shelf");

    // A built-in and an official kit's slug are refused, in the preview and
    // in the addition.
    let official = super::super::service::official_catalogue()
        .into_iter()
        .next()
        .map(|k| k.slug);
    for slug in [NOTES.to_owned()].into_iter().chain(official) {
        for path in [format!("{base}/preview"), base.clone()] {
            let refused = http
                .post(&path)
                .json(&source(&format!("kits/{slug}")))
                .send()
                .await
                .unwrap();
            assert_eq!(refused.status(), 400, "{slug}");
            let body: Value = refused.json().await.unwrap();
            assert_eq!(violations(&body)[0].0, "KIT_SLUG_TAKEN", "{body}");
        }
    }

    // Both organizations put `runbooks` on their own shelves: the platform
    // may not take it, and the refusal names each of them.
    for org in [ORG, OTHER] {
        let origin = stand.serve_as(caller(ADMIN, org)).await;
        let added = http
            .post(format!(
                "{origin}/studio-kits/v1/organization-shelf?organization_id={org}"
            ))
            .json(&source("kits/runbooks"))
            .send()
            .await
            .unwrap();
        assert_eq!(added.status(), 200, "{}", added.text().await.unwrap());
    }
    for path in [format!("{base}/preview"), base.clone()] {
        let refused = http
            .post(&path)
            .json(&source("kits/runbooks"))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), 400);
        let body: Value = refused.json().await.unwrap();
        let mut found = violations(&body);
        found.sort();
        let mut want = vec![
            ("KIT_SLUG_TAKEN".to_owned(), ORG.to_string()),
            ("KIT_SLUG_TAKEN".to_owned(), OTHER.to_string()),
        ];
        want.sort();
        assert_eq!(found, want, "{body}");
    }
    assert!(stand.installer.platform_shelf().await.unwrap().is_empty());

    // The reverse: once the platform offers `ops`, an organization may not
    // add it to its own shelf.
    let added = http
        .post(&base)
        .json(&source("kits/ops"))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), 200);
    let origin = stand.serve_as(caller(ADMIN, ORG)).await;
    let refused = http
        .post(format!(
            "{origin}/studio-kits/v1/organization-shelf?organization_id={ORG}"
        ))
        .json(&source("kits/ops"))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let body: Value = refused.json().await.unwrap();
    assert_eq!(violations(&body)[0].0, "KIT_SLUG_TAKEN", "{body}");
    assert!(body.to_string().contains("platform shelf"), "{body}");
}

#[tokio::test]
async fn a_platform_kits_screens_are_served_under_one_grant_to_every_organization() {
    let stand = Stand::new();
    let http = reqwest::Client::new();
    let platform_admin = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    stand
        .installer
        .add_platform_shelf_kit(&platform_admin, input("kits/ops"))
        .await
        .unwrap();
    stand
        .installer
        .install_base(&platform_admin, "ops", None)
        .await
        .unwrap();

    let mut paths = Vec::new();
    for org in [ORG, OTHER] {
        let origin = stand.serve_as(caller(MEMBER, org)).await;
        let listed: Value = http
            .get(format!(
                "{origin}/studio-kits/v1/mfe-manifests?organization_id={org}"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ops: Vec<&Value> = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["kit_slug"] == "ops")
            .collect();
        assert_eq!(ops.len(), 1, "{listed}");
        assert_eq!(ops[0]["config"]["manifest"]["id"], "ops", "{listed}");
        paths.push(ops[0]["base_path"].as_str().unwrap().to_owned());
    }
    // The grant names the platform root, not the organization that asked.
    let grant = stand.service.bundles().platform_grant("ops", COMMIT);
    let want = format!("/cf/studio-kits/v1/kits/ops/{COMMIT}/mfe/{grant}/ops/");
    assert_eq!(paths, vec![want.clone(), want.clone()]);

    // The anonymous file route answers it, read through the platform's shelf.
    let origin = stand.serve_as(caller(MEMBER, OTHER)).await;
    let file = http
        .get(format!(
            "{origin}{}mfe-manifest.json",
            want.trim_start_matches("/cf")
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(file.text().await.unwrap(), MFE_MANIFEST);
}

/// #1222: over REST (and so through `kit_base_uninstall`, which calls it),
/// a kit the deployment's edition requires is not removed, the refusal names
/// the edition, and the catalogue and the installed list say which kit it is.
#[tokio::test]
async fn a_kit_the_edition_requires_is_marked_and_not_removed() {
    let _kits = fake_kits();
    let _glasshouse = crate::composition::edition_for_test("glasshouse");
    let stand = Stand::new();
    let http = reqwest::Client::new();
    let platform = stand
        .serve_as(caller(PLATFORM_ADMIN, PLATFORM_TENANT))
        .await;
    let refused = http
        .delete(format!("{platform}/studio-kits/v1/base-kits/{GUARD}"))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let body: Value = refused.json().await.unwrap();
    assert_eq!(
        violations(&body),
        [(
            "KIT_REQUIRED_BY_EDITION".to_owned(),
            "glasshouse".to_owned()
        )],
        "{body}"
    );
    assert!(body.to_string().contains(&format!("`{GUARD}`")), "{body}");

    let org = stand.serve_as(caller(ADMIN, ORG)).await;
    let installed: Value = http
        .get(format!("{org}/studio-kits/v1/installed-kits"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for kit in installed["base"].as_array().unwrap() {
        let expected = if kit["kit_slug"] == GUARD {
            json!("glasshouse")
        } else {
            Value::Null
        };
        assert_eq!(kit["required_by_edition"], expected, "{kit}");
    }
    assert!(
        installed["base"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["kit_slug"] == GUARD)
    );
    let catalog: Value = http
        .get(format!(
            "{org}/studio-kits/v1/catalog?shelf=builtin&limit=100"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut marked: Vec<&str> = catalog["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|k| !k["required_by_edition"].is_null())
        .map(|k| k["slug"].as_str().unwrap())
        .collect();
    marked.sort_unstable();
    assert_eq!(marked, [GUARD], "{catalog}");
}
