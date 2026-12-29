//! The `repository` step of a project's creation, run from this kit: a new
//! repository is made through the organization's own connection and becomes
//! the source marked `gears_here`; an existing one is attached the same way;
//! a retried run takes the repository an earlier attempt recorded; a
//! connection the organization only inherits is refused before anything is
//! made or written.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    UpdateTenantRequest, UpsertMetadataRequest,
};
use async_trait::async_trait;
use gts::GtsTypeId;
use serde_json::{Map, Value, json};
use studio_kit_ports::connectors::NotOwned;
use studio_kit_ports::creation::{
    CreationStep, CreationStepRun, MadeRepo, Plan, RepositoryPlan, StepDone, StepError,
};
use studio_kit_ports::git_host::CreatedRepository;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::repositories::{GearRepositorySource, Repositories, RepositoryAccess};
use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::CanonicalError;
use toolkit_odata::{ODataQuery, Page};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::RepositoryStep;

const ORG: Uuid = Uuid::from_u128(0x0a6);
const WS: Uuid = Uuid::from_u128(0x0b1);
const PROJECT: Uuid = Uuid::from_u128(0x101);
const ROOT: Uuid = Uuid::from_u128(0x1);
/// The organization's own connection, and one it inherits from the root.
const OWNED: Uuid = Uuid::from_u128(0xc0);
const INHERITED: Uuid = Uuid::from_u128(0xc1);

// ── fakes ────────────────────────────────────────────────────────────────

/// The core's repository port: the organization owns [`OWNED`] only, and a
/// repository is made as `owner/name` on `main`.
#[derive(Default)]
struct Repos {
    created: AtomicUsize,
}

#[async_trait]
impl Repositories for Repos {
    async fn open(
        &self,
        _: &Reached,
        _: Uuid,
        _: Option<Uuid>,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        anyhow::bail!("not opened in these tests")
    }

    fn public(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        anyhow::bail!("not opened in these tests")
    }

    async fn create(
        &self,
        _: &Reached,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
        owner: Option<&str>,
        _: bool,
        name: &str,
        _: bool,
    ) -> anyhow::Result<CreatedRepository> {
        assert_eq!(
            (tenant, connection_id, provider),
            (ORG, Some(OWNED), "github")
        );
        self.created.fetch_add(1, Ordering::SeqCst);
        let full_name = format!("{}/{name}", owner.unwrap_or("acme"));
        Ok(CreatedRepository {
            html_url: format!("https://github.com/{full_name}"),
            full_name,
            default_branch: "main".to_owned(),
        })
    }

    async fn ensure_owned(
        &self,
        reached: &Reached,
        _: Uuid,
        connection_id: Option<Uuid>,
        _: &str,
    ) -> Result<(), NotOwned> {
        if connection_id == Some(OWNED) {
            Ok(())
        } else {
            Err(NotOwned {
                holder: ROOT,
                organization: reached.tenant(),
            })
        }
    }

    async fn locate(&self, _: &Reached, _: Uuid, id: Uuid) -> Option<Uuid> {
        (id == OWNED).then_some(ORG)
    }

    async fn gear_repositories(&self, _: &Reached) -> anyhow::Result<Vec<GearRepositorySource>> {
        Ok(Vec::new())
    }

    async fn platform_gear_repositories(&self) -> anyhow::Result<Vec<GearRepositorySource>> {
        Ok(Vec::new())
    }
}

/// Account management as far as the project's config goes: one config, the
/// one the run's `config` step wrote, read and written whole.
struct Config {
    value: Mutex<(Value, i64)>,
}

impl Config {
    fn new(value: Value) -> Self {
        Self {
            value: Mutex::new((value, 1)),
        }
    }

    fn get(&self) -> Value {
        self.value.lock().unwrap().0.clone()
    }
}

#[async_trait]
impl AccountManagementClient for Config {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        _: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn get_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn list_children(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<Tenant>, CanonicalError> {
        unimplemented!()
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
        project: Uuid,
        type_id: GtsTypeId,
    ) -> Result<MetadataEntry, CanonicalError> {
        assert_eq!(project, PROJECT);
        let (value, version) = self.value.lock().unwrap().clone();
        Ok(MetadataEntry::new(
            type_id,
            value,
            OffsetDateTime::now_utc(),
            version,
        ))
    }
    async fn resolve_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<Option<MetadataEntry>, CanonicalError> {
        unimplemented!()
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
        project: Uuid,
        request: UpsertMetadataRequest,
    ) -> Result<MetadataEntry, CanonicalError> {
        assert_eq!(project, PROJECT);
        let mut stored = self.value.lock().unwrap();
        *stored = (request.value.clone(), stored.1 + 1);
        Ok(MetadataEntry::new(
            request.type_id,
            request.value,
            OffsetDateTime::now_utc(),
            stored.1,
        ))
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

// ── rig ──────────────────────────────────────────────────────────────────

struct Rig {
    hub: ClientHub,
    repos: Arc<Repos>,
    config: Arc<Config>,
    org: Reached,
}

impl Rig {
    fn new(config: Value) -> Self {
        let hub = ClientHub::new();
        let repos = Arc::new(Repos::default());
        let config = Arc::new(Config::new(config));
        hub.register::<dyn Repositories>(repos.clone());
        hub.register::<dyn AccountManagementClient>(config.clone());
        let service = SecurityContext::builder()
            .subject_id(Uuid::new_v4())
            .subject_type("service")
            .subject_tenant_id(ORG)
            .build()
            .unwrap();
        let org = Reached::vouch(crate::test_voucher(), &service, ORG).unwrap();
        Self {
            hub,
            repos,
            config,
            org,
        }
    }

    async fn run(&self, repository: RepositoryPlan) -> Result<StepDone, StepError> {
        let plan = Plan {
            asked_by: Uuid::new_v4(),
            organization_id: ORG,
            workspace_id: WS,
            project_id: PROJECT,
            name: "Shop".to_owned(),
            config: Map::new(),
            sources: Vec::new(),
            repository: Some(repository),
            scaffold: None,
            prd: None,
            kits: Vec::new(),
        };
        RepositoryStep.run(&self.hub, &plan, &self.org, None).await
    }

    fn created(&self) -> usize {
        self.repos.created.load(Ordering::SeqCst)
    }
}

fn new_repository(connection_id: Uuid) -> RepositoryPlan {
    RepositoryPlan {
        connection_id,
        holder: ORG,
        mode: "new".to_owned(),
        name: Some("shop".to_owned()),
        owner: Some("acme".to_owned()),
        is_org: true,
        private: true,
        full_path: None,
        clone_url: None,
        default_branch: None,
    }
}

fn made(done: StepDone) -> MadeRepo {
    match done {
        StepDone::Repository(made) => made,
        StepDone::Line(line) => panic!("the step made no repository: {line}"),
    }
}

// ── tests ────────────────────────────────────────────────────────────────

#[test]
fn the_kit_registers_the_repository_step_and_no_other() {
    let ours: Vec<(&str, &str)> = inventory::iter::<CreationStep>
        .into_iter()
        .map(|s| (s.gear, s.key))
        .collect();
    assert_eq!(ours, [("studio-git", "repository")]);
}

#[tokio::test]
async fn a_new_repository_is_made_and_becomes_the_source_new_gears_go_to() {
    let rig = Rig::new(json!({"mode": "greenfield"}));
    let made = made(rig.run(new_repository(OWNED)).await.unwrap());
    assert_eq!(
        made,
        MadeRepo {
            full_name: "acme/shop".to_owned(),
            clone_url: "https://github.com/acme/shop".to_owned(),
            default_branch: "main".to_owned(),
            connection_id: OWNED,
            holder: ORG,
        }
    );
    assert_eq!(rig.created(), 1);
    let config = rig.config.get();
    assert_eq!(
        config["mode"], "greenfield",
        "the rest of the config is kept"
    );
    let sources = config["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["full_path"], "acme/shop");
    assert_eq!(sources[0]["clone_url"], "https://github.com/acme/shop.git");
    assert_eq!(sources[0]["connection_id"], OWNED.to_string());
    assert_eq!(sources[0]["branch"], "main");
    assert_eq!(sources[0]["gears_here"], true);
}

#[tokio::test]
async fn a_retried_run_takes_the_repository_an_earlier_attempt_recorded() {
    let rig = Rig::new(json!({}));
    let first = made(rig.run(new_repository(OWNED)).await.unwrap());
    let again = made(rig.run(new_repository(OWNED)).await.unwrap());
    assert_eq!(rig.created(), 1, "nothing is made twice");
    assert_eq!(again.full_name, first.full_name);
    assert_eq!(again.default_branch, "main");
    assert_eq!(again.connection_id, OWNED);
}

#[tokio::test]
async fn an_existing_repository_is_attached_as_the_source_new_gears_go_to() {
    let rig = Rig::new(json!({"sources": [{
        "connection_id": OWNED.to_string(),
        "full_path": "acme/docs",
        "clone_url": "https://github.com/acme/docs.git",
    }]}));
    let plan = RepositoryPlan {
        mode: "existing".to_owned(),
        name: None,
        owner: None,
        full_path: Some("acme/api".to_owned()),
        clone_url: Some("https://github.com/acme/api.git".to_owned()),
        default_branch: Some("trunk".to_owned()),
        ..new_repository(OWNED)
    };
    let made = made(rig.run(plan).await.unwrap());
    assert_eq!(rig.created(), 0, "an existing repository is not made");
    assert_eq!(made.full_name, "acme/api");
    assert_eq!(made.clone_url, "https://github.com/acme/api.git");
    assert_eq!(made.default_branch, "trunk");
    let config = rig.config.get();
    let sources = config["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2, "the other source is kept: {sources:?}");
    let api = sources
        .iter()
        .find(|s| s["full_path"] == "acme/api")
        .unwrap();
    assert_eq!(api["gears_here"], true);
    assert_eq!(api["branch"], "trunk");
}

#[tokio::test]
async fn a_connection_the_organization_only_inherits_is_refused() {
    let rig = Rig::new(json!({}));
    let Err(StepError::Retry(why)) = rig.run(new_repository(INHERITED)).await else {
        panic!("an inherited connection makes no repository");
    };
    assert!(
        why.starts_with("the repository could not be created"),
        "{why}"
    );
    assert_eq!(rig.created(), 0);
    assert_eq!(rig.config.get(), json!({}), "nothing is written");

    let existing = RepositoryPlan {
        mode: "existing".to_owned(),
        full_path: Some("acme/api".to_owned()),
        ..new_repository(INHERITED)
    };
    let Err(StepError::Retry(why)) = rig.run(existing).await else {
        panic!("an inherited connection attaches no repository");
    };
    assert!(
        why.starts_with("the repository could not be attached"),
        "{why}"
    );
    assert_eq!(rig.config.get(), json!({}), "nothing is written");
}

#[tokio::test]
async fn a_plan_without_a_repository_fails() {
    let rig = Rig::new(json!({}));
    let plan = Plan {
        asked_by: Uuid::new_v4(),
        organization_id: ORG,
        workspace_id: WS,
        project_id: PROJECT,
        name: "Shop".to_owned(),
        config: Map::new(),
        sources: Vec::new(),
        repository: None,
        scaffold: None,
        prd: None,
        kits: Vec::new(),
    };
    assert_eq!(
        RepositoryStep
            .run(&rig.hub, &plan, &rig.org, None)
            .await
            .err(),
        Some(StepError::Fail("the plan names no repository".to_owned()))
    );
}
