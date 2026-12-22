//! Publishing and suggestions over REST: who may mark an entry published,
//! and what the suggest route answers without studio-llm-proxy or a key.

use std::sync::Arc;

use axum::response::IntoResponse;

use super::*;
use crate::components_catalog::registry::{EntryRecord, STATE_PUBLISHED, STATE_REGISTERED};
use studio_kit_ports::catalog_graph::MemorySink;
use studio_kit_ports::models::{
    Completion, CompletionError, CompletionRequest, ModelInfo, ModelProviders,
};

const ORG: Uuid = Uuid::from_u128(0x0a6);
/// May decide about the registry; not a platform administrator.
const ADMIN: u128 = 7;
/// A platform administrator (who may decide about any registry too).
const PLATFORM_ADMIN: u128 = 9;

struct Authority;

#[async_trait::async_trait]
impl studio_kit_ports::org::OrgAuthority for Authority {
    async fn may_administer(&self, ctx: &SecurityContext, _org: Uuid, privilege: &str) -> bool {
        privilege == REGISTRY_PRIVILEGE
            && [ADMIN, PLATFORM_ADMIN].contains(&ctx.subject_id().as_u128())
    }
    async fn may_dispose(&self, _ctx: &SecurityContext, _org: Uuid) -> bool {
        false
    }
    async fn may_administer_platform(&self, ctx: &SecurityContext) -> bool {
        ctx.subject_id().as_u128() == PLATFORM_ADMIN
    }
}

/// A caller without a model key.
struct Keyless;

#[async_trait::async_trait]
impl ModelProviders for Keyless {
    async fn list_models(
        &self,
        _provider: &str,
        _base_url: Option<&str>,
        _key: &str,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        Ok(Vec::new())
    }
    async fn complete(
        &self,
        _ctx: &SecurityContext,
        _request: &CompletionRequest,
    ) -> Result<Completion, CompletionError> {
        Err(CompletionError::NoKey("No anthropic key for you.".into()))
    }
}

fn catalog(with_model: bool) -> Catalog {
    let hub = Arc::new(ClientHub::new());
    hub.register_scoped::<dyn studio_kit_ports::org::OrgAuthority>(
        ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
        Arc::new(Authority),
    );
    if with_model {
        hub.register::<dyn ModelProviders>(Arc::new(Keyless));
    }
    crate::components_catalog::test_reach::admit_everywhere(&hub);
    let service = Arc::new(CatalogService::new(
        Arc::new(MemorySink::default()),
        "k".to_string(),
        None,
    ));
    service.set_hub(Arc::clone(&hub));
    Catalog::new(service, hub, None)
}

fn caller(id: u128) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(id))
        .subject_tenant_id(ORG)
        .build()
        .unwrap()
}

fn status(e: CanonicalError) -> StatusCode {
    e.into_response().status()
}

async fn registered(catalog: &Catalog) {
    let record = EntryRecord {
        organization_id: ORG,
        name: "ledger".into(),
        kind: "gear".into(),
        state: STATE_REGISTERED.into(),
        ..EntryRecord::default()
    };
    catalog
        .service
        .sink
        .upsert(
            &caller(ADMIN),
            &[crate::components_catalog::gts::registry_entry_node(
                &ORG.to_string(),
                "ledger",
                serde_json::to_value(&record).unwrap(),
            )],
            &[],
        )
        .await
        .unwrap();
}

fn mark(version: Option<&str>) -> RegistryDecisionRequest {
    RegistryDecisionRequest {
        action: "mark_published".into(),
        reason: None,
        owner: None,
        kind: None,
        category: None,
        capabilities: None,
        description: None,
        replaced_by: None,
        merge_into: None,
        version: version.map(str::to_owned),
        dry_run: None,
        target: None,
    }
}

fn decision(action: &str, reason: Option<&str>) -> RegistryDecisionRequest {
    let mut body = mark(None);
    body.action = action.into();
    body.reason = reason.map(str::to_owned);
    body
}

/// The organization's administrator asks the platform to take `ledger`.
async fn request(catalog: &Catalog) {
    let mut body = decision("request_publication", Some("everyone needs a ledger"));
    body.version = Some("1.0.0".into());
    let _asked = decide_registry_entry(
        OrgCtx(caller(ADMIN)),
        Extension(catalog.clone()),
        Path("ledger".to_owned()),
        Json(body),
    )
    .await
    .unwrap();
}

/// Not a member of the organization, and not a platform administrator: a
/// person the platform named one of its gear curators.
const CURATOR: u128 = 11;

/// A caller acting from their own organization, elsewhere.
fn outsider(id: u128) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(id))
        .subject_tenant_id(Uuid::from_u128(0xb0b))
        .build()
        .unwrap()
}

/// Giving a gear to the platform is asked by the organization and answered
/// by the platform: an organization administrator cannot publish, and a
/// curator cannot publish what nobody asked for.
#[tokio::test]
async fn the_organization_asks_and_only_a_platform_curator_publishes() {
    let c = catalog(false);
    registered(&c).await;
    let mut publish = decision("publish", None);
    publish.dry_run = Some(true);

    let refused = decide_registry_entry(
        OrgCtx(caller(ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(publish),
    )
    .await
    .unwrap_err();
    assert_eq!(status(refused), StatusCode::FORBIDDEN);
    let mut publish = decision("publish", None);
    publish.dry_run = Some(true);

    let unasked = decide_registry_entry(
        OrgCtx(caller(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(publish),
    )
    .await
    .unwrap_err();
    let unasked = unasked.into_response();
    assert_eq!(unasked.status(), StatusCode::BAD_REQUEST);

    // The request is recorded on the entry and joins the platform's queue.
    request(&c).await;
    let queue = c
        .service
        .publication_requests(&caller(ADMIN))
        .await
        .unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].organization_id, ORG);
    assert_eq!(queue[0].name, "ledger");
    assert_eq!(queue[0].version.as_deref(), Some("1.0.0"));
    assert_eq!(queue[0].reason.as_deref(), Some("everyone needs a ledger"));
    assert_eq!(queue[0].requested_by, Uuid::from_u128(ADMIN).to_string());
}

/// The queue spans organizations and is a curator's: a named curator who is
/// not a member of the organization reads it and declines a request, which
/// is recorded on the organization's entry and leaves the queue.
#[tokio::test]
async fn a_curator_answers_the_queue_from_outside_the_organization() {
    use super::super::curation::{
        RequestingOrganization, decide_publication_request, list_curators,
        list_publication_requests, update_curators,
    };
    let c = catalog(false);
    registered(&c).await;
    request(&c).await;

    // Nobody named yet: an outsider is refused the queue and the list.
    let refused = list_publication_requests(Extension(outsider(CURATOR)), Extension(c.clone()))
        .await
        .unwrap_err();
    assert_eq!(status(refused), StatusCode::FORBIDDEN);
    let refused = update_curators(
        Extension(outsider(CURATOR)),
        Extension(c.clone()),
        Json(super::super::curation::SetCuratorsRequest {
            items: vec![super::super::curation::CuratorDto {
                id: Uuid::from_u128(CURATOR).to_string(),
                name: None,
            }],
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(status(refused), StatusCode::FORBIDDEN);

    // A platform administrator names the curator.
    let Json(named) = update_curators(
        Extension(outsider(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Json(super::super::curation::SetCuratorsRequest {
            items: vec![super::super::curation::CuratorDto {
                id: Uuid::from_u128(CURATOR).to_string(),
                name: Some("Grace".into()),
            }],
        }),
    )
    .await
    .unwrap();
    assert_eq!(named.total, 1);

    let Json(queue) = list_publication_requests(Extension(outsider(CURATOR)), Extension(c.clone()))
        .await
        .unwrap();
    assert_eq!(queue.total, 1);
    let Json(curators) = list_curators(Extension(outsider(CURATOR)), Extension(c.clone()))
        .await
        .unwrap();
    assert!(
        !curators.may_manage,
        "a curator reads the list, never changes it"
    );

    // Declining says why.
    let empty = decide_publication_request(
        Extension(outsider(CURATOR)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Query(RequestingOrganization {
            organization_id: ORG,
        }),
        Json(decision("decline_publication", None)),
    )
    .await
    .unwrap_err();
    assert_eq!(status(empty), StatusCode::BAD_REQUEST);

    let Json(declined) = decide_publication_request(
        Extension(outsider(CURATOR)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Query(RequestingOrganization {
            organization_id: ORG,
        }),
        Json(decision(
            "decline_publication",
            Some("too specific to one product"),
        )),
    )
    .await
    .unwrap();
    assert_eq!(declined.state, STATE_REGISTERED);
    let decisions = declined.decisions.expect("decisions");
    assert_eq!(decisions[0].action, "decline_publication");
    assert_eq!(decisions[0].by, Uuid::from_u128(CURATOR).to_string());
    assert!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .is_empty()
    );

    // Nothing open any more: a second answer finds no request.
    let gone = decide_publication_request(
        Extension(outsider(CURATOR)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Query(RequestingOrganization {
            organization_id: ORG,
        }),
        Json(decision("decline_publication", Some("again"))),
    )
    .await
    .unwrap_err();
    assert_eq!(status(gone), StatusCode::NOT_FOUND);
}

/// An organization nobody here reaches.
const OTHER_ORG: Uuid = Uuid::from_u128(0x0b7);

/// [`catalog`] as production runs it for anybody but a platform
/// administrator's proof: the queue kept in the model (here the ports'
/// double), and the core's check proving the callers' homes and the
/// platform administrator's answer to an open request, never the platform's
/// root.
fn catalog_without_the_root() -> (Catalog, Arc<studio_kit_ports::objects::MemoryObjects>) {
    use studio_kit_ports::objects::{MemoryObjects, OrgObjects};
    let objects = Arc::new(MemoryObjects::new());
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn studio_kit_ports::reach::TenantReach>(Arc::new(
        crate::components_catalog::test_reach::Curation {
            admins: Vec::new(),
            curators: vec![Uuid::from_u128(PLATFORM_ADMIN)],
            members: Vec::new(),
            under: Vec::new(),
            objects: Arc::clone(&objects),
        },
    ));
    hub.register_scoped::<dyn studio_kit_ports::org::OrgAuthority>(
        ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
        Arc::new(Authority),
    );
    let port: Arc<dyn OrgObjects> = objects.clone();
    hub.register::<dyn OrgObjects>(port);
    let service = Arc::new(CatalogService::new(
        Arc::new(MemorySink::tenant_scoped()),
        "k".to_string(),
        None,
    ));
    service.set_hub(Arc::clone(&hub));
    (Catalog::new(service, hub, None), objects)
}

fn refused_tenant(e: &anyhow::Error) -> Option<Uuid> {
    e.chain().find_map(
        |c| match c.downcast_ref::<studio_kit_ports::reach::NotReached>() {
            Some(studio_kit_ports::reach::NotReached::Refused(t)) => Some(*t),
            _ => None,
        },
    )
}

/// An organization's administrator, who cannot write the platform's root,
/// asks the platform to take a gear: the request joins the platform's queue
/// through the core, and nothing else of the platform's tier is written. A
/// decline, answered on the platform administrator's own proof of the
/// organization, takes it out again.
#[tokio::test]
async fn an_organizations_request_joins_the_queue_and_a_decline_takes_it_out() {
    use super::super::curation::{RequestingOrganization, decide_publication_request};
    use studio_kit_ports::objects::{APPROVAL_REQUEST, OrgObjects, approval_id};
    let (c, objects) = catalog_without_the_root();
    registered(&c).await;
    request(&c).await;

    let queue = c
        .service
        .publication_requests(&caller(ADMIN))
        .await
        .unwrap();
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!(queue[0].organization_id, ORG);
    assert_eq!(queue[0].name, "ledger");
    assert_eq!(queue[0].version.as_deref(), Some("1.0.0"));

    // In the root: the one request, and no settings record.
    let root = SecurityContext::builder()
        .subject_id(Uuid::from_u128(ADMIN))
        .subject_tenant_id(crate::components_catalog::tiers::PLATFORM_TENANT)
        .build()
        .unwrap();
    let (kept, total) = objects.query(&root, serde_json::json!({})).await.unwrap();
    assert_eq!(total, 1, "{kept:?}");
    assert_eq!(
        kept[0].instance_id,
        approval_id("gear-publication", ORG, "ledger")
    );
    assert_eq!(
        objects.list(&root, APPROVAL_REQUEST).await.unwrap().len(),
        1
    );
    assert!(
        c.service
            .sink
            .list(
                &root,
                Some(crate::components_catalog::gts::REGISTRY_SETTINGS_TYPE)
            )
            .await
            .unwrap()
            .is_empty(),
        "the administrator wrote nothing else in the root"
    );
    let e = c
        .service
        .set_gear_curators(&caller(ADMIN), Vec::new())
        .await
        .unwrap_err();
    assert_eq!(
        refused_tenant(&e),
        Some(crate::components_catalog::tiers::PLATFORM_TENANT)
    );

    let Json(declined) = decide_publication_request(
        Extension(outsider(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Query(RequestingOrganization {
            organization_id: ORG,
        }),
        Json(decision("decline_publication", Some("not this quarter"))),
    )
    .await
    .unwrap();
    assert_eq!(declined.state, STATE_REGISTERED);
    assert!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .is_empty(),
        "the decline left the queue"
    );
}

/// The organization's administrator deprecating the entry takes its
/// request out too, on their own proof of the organization.
#[tokio::test]
async fn deprecating_an_entry_takes_its_request_out_of_the_queue() {
    let (c, _) = catalog_without_the_root();
    registered(&c).await;
    request(&c).await;
    assert_eq!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .len(),
        1
    );
    let _deprecated = decide_registry_entry(
        OrgCtx(caller(ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(decision("deprecate", None)),
    )
    .await
    .unwrap();
    assert!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .is_empty()
    );
}

/// An organization's administrator asks and answers for their own
/// organization only: a request for another organization's entry is
/// refused with nothing queued, and another organization's request stays.
#[tokio::test]
async fn an_administrator_cannot_ask_or_withdraw_for_another_organization() {
    use crate::components_catalog::registry_curation::PublicationRequest;
    use studio_kit_ports::objects::OrgObjects;
    let (c, objects) = catalog_without_the_root();
    let theirs = PublicationRequest {
        organization_id: OTHER_ORG,
        organization_name: None,
        name: "ledger".into(),
        version: None,
        reason: None,
        requested_by: "someone".into(),
        requested_by_name: None,
        at: "2026-12-22T00:00:00Z".into(),
    };

    let e = c
        .service
        .put_publication_request(&caller(ADMIN), theirs.clone())
        .await
        .unwrap_err();
    assert_eq!(refused_tenant(&e), Some(OTHER_ORG), "{e:#}");
    assert!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .is_empty()
    );

    // The other organization's own request, as the core keeps it.
    let other = studio_kit_ports::reach::Reached::vouch(
        crate::components_catalog::test_reach::voucher(),
        &outsider(ADMIN),
        OTHER_ORG,
    )
    .unwrap();
    objects
        .submit_approval(
            &other,
            "gear-publication",
            "ledger",
            serde_json::to_value(&theirs).unwrap(),
        )
        .await
        .unwrap();
    let e = c
        .service
        .drop_publication_request(&caller(ADMIN), OTHER_ORG, "ledger")
        .await
        .unwrap_err();
    assert_eq!(refused_tenant(&e), Some(OTHER_ORG), "{e:#}");
    let queue = c
        .service
        .publication_requests(&caller(ADMIN))
        .await
        .unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].organization_id, OTHER_ORG);
}

/// studio-user's answer for the caller: a person with a name.
struct People;

#[async_trait::async_trait]
impl studio_kit_ports::org::PersonResolver for People {
    async fn resolve_caller(&self, _ctx: &SecurityContext) -> anyhow::Result<String> {
        Ok("person-ada".into())
    }
    async fn resolve_recorded_subject(&self, _subject: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
    async fn resolve_caller_named(
        &self,
        _ctx: &SecurityContext,
    ) -> anyhow::Result<(String, Option<String>)> {
        Ok(("person-ada".into(), Some("Ada Lovelace".into())))
    }
}

/// A decision shows a person, not an id: the decider's name is resolved on
/// the server and stored with the decision.
#[tokio::test]
async fn a_decision_records_who_made_it_by_name() {
    let c = catalog(false);
    c.hub
        .register_scoped::<dyn studio_kit_ports::org::PersonResolver>(
            ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
            Arc::new(People),
        );
    registered(&c).await;
    let Json(done) = decide_registry_entry(
        OrgCtx(caller(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(mark(Some("1.0.0"))),
    )
    .await
    .unwrap();
    let decisions = done.decisions.expect("decisions");
    assert_eq!(decisions[0].by, "person-ada");
    assert_eq!(decisions[0].by_name.as_deref(), Some("Ada Lovelace"));

    // Without studio-user: the token's subject, and no name to show.
    let bare = catalog(false);
    let by = bare.decider(&caller(ADMIN)).await;
    assert_eq!(by.id, Uuid::from_u128(ADMIN).to_string());
    assert_eq!(by.name, None);
}

#[tokio::test]
async fn only_a_publish_has_a_dry_run() {
    let c = catalog(false);
    registered(&c).await;
    let mut body = mark(Some("1.0.0"));
    body.dry_run = Some(true);
    let refused = decide_registry_entry(
        OrgCtx(caller(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(body),
    )
    .await
    .unwrap_err();
    assert_eq!(status(refused), StatusCode::BAD_REQUEST);
    let still = c
        .service
        .registry_entry(&caller(ADMIN), "ledger")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still.entry.state, STATE_REGISTERED, "nothing was decided");

    // A publish's dry run needs no writer: without studio-product it is
    // refused by the rules (here: the platform has no gear repository), not
    // as unavailable. It is a curator's, on the organization's request.
    request(&c).await;
    let mut preview = mark(None);
    preview.action = "publish".into();
    preview.dry_run = Some(true);
    let refused = decide_registry_entry(
        OrgCtx(caller(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(preview),
    )
    .await
    .unwrap_err();
    assert_eq!(status(refused), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn only_a_platform_administrator_marks_an_entry_published() {
    let c = catalog(false);
    registered(&c).await;
    let refused = decide_registry_entry(
        OrgCtx(caller(ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(mark(Some("1.0.0"))),
    )
    .await
    .unwrap_err();
    assert_eq!(status(refused), StatusCode::FORBIDDEN);
    let still = c
        .service
        .registry_entry(&caller(ADMIN), "ledger")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still.entry.state, STATE_REGISTERED);

    let Json(done) = decide_registry_entry(
        OrgCtx(caller(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(mark(Some("1.0.0"))),
    )
    .await
    .unwrap();
    assert_eq!(done.state, STATE_PUBLISHED);
    assert_eq!(done.version.as_deref(), Some("1.0.0"));
    let decisions = done.decisions.expect("decisions");
    assert_eq!(decisions[0].action, "mark_published");
}

#[tokio::test]
async fn publishing_without_studio_product_is_unavailable() {
    let c = catalog(false);
    registered(&c).await;
    request(&c).await;
    let mut body = mark(None);
    body.action = "publish".into();
    let refused = decide_registry_entry(
        OrgCtx(caller(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Json(body),
    )
    .await
    .unwrap_err();
    assert_eq!(status(refused), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn the_suggest_route_needs_an_administrator_the_proxy_and_a_key() {
    let c = catalog(false);
    registered(&c).await;
    let member = suggest_registry_entry(
        OrgCtx(caller(42)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
    )
    .await
    .unwrap_err();
    assert_eq!(status(member), StatusCode::FORBIDDEN);
    let no_proxy = suggest_registry_entry(
        OrgCtx(caller(ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
    )
    .await
    .unwrap_err();
    assert_eq!(status(no_proxy), StatusCode::SERVICE_UNAVAILABLE);

    let c = catalog(true);
    registered(&c).await;
    let no_key = suggest_registry_entry(
        OrgCtx(caller(ADMIN)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
    )
    .await
    .unwrap_err();
    assert_eq!(status(no_key), StatusCode::BAD_REQUEST);
    let body = format!("{:?}", no_key_problem());
    assert!(body.contains("PROVIDER_KEY_REQUIRED"), "{body}");
}

fn no_key_problem() -> CanonicalError {
    suggest_problem(SuggestFailure::NoKey("No anthropic key for you.".into()))
}

/// A project of [`ORG`]'s, whose repository declares `ledger`.
const P1: Uuid = Uuid::from_u128(0x101);
/// The platform's gear repository, by its connection.
const GEAR_REPOSITORY: Uuid = Uuid::from_u128(0x6e4);
/// Named in the catalogue's own list of curators, never in the core's.
const LISTED_ONLY: u128 = 12;
/// Named nowhere.
const NOBODY: u128 = 13;

/// What the repository double saw.
#[derive(Default)]
struct Opened {
    /// Whom the organization's repository was read as, and in which tenant.
    read_as: std::sync::Mutex<Vec<(Uuid, Uuid)>>,
    /// Whose word a contribution to the platform's gear repository was on.
    contributed_by: std::sync::Mutex<Vec<Uuid>>,
    /// The branches committed there, with their files.
    commits: std::sync::Mutex<Vec<(String, Vec<String>)>>,
}

/// One repository: `ledger`'s directory, and a writer that records.
struct Repo(Arc<Opened>);

const LEDGER_FILES: [&str; 2] = ["gears/ledger/gear.toml", "gears/ledger/src/lib.rs"];

#[async_trait::async_trait]
impl studio_kit_ports::repositories::RepositoryAccess for Repo {
    fn connection_id(&self) -> Uuid {
        GEAR_REPOSITORY
    }
    fn repo(&self) -> &str {
        "acme/app"
    }
    fn git_ref(&self) -> Option<&str> {
        None
    }
    async fn default_branch(&self) -> anyhow::Result<String> {
        Ok("main".into())
    }
    async fn tree(&self) -> anyhow::Result<studio_kit_ports::git_host::RemoteFileList> {
        let file = |path: &str| studio_kit_ports::git_host::RemoteFile {
            path: path.into(),
            sha: format!("sha-{path}"),
            is_dir: false,
            size: Some(10),
        };
        Ok(studio_kit_ports::git_host::RemoteFileList {
            files: LEDGER_FILES.iter().copied().map(file).collect(),
            truncated: false,
        })
    }
    async fn read_file(
        &self,
        path: &str,
    ) -> anyhow::Result<Option<studio_kit_ports::git_host::RemoteFileText>> {
        Ok(LEDGER_FILES
            .contains(&path)
            .then(|| studio_kit_ports::git_host::RemoteFileText {
                text: format!("# {path}"),
                sha: None,
            }))
    }
    async fn read_bytes(&self, _: &str) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(None)
    }
    async fn history(
        &self,
        _: &str,
        _: u32,
    ) -> anyhow::Result<Vec<studio_kit_ports::git_host::RemoteCommit>> {
        Ok(Vec::new())
    }
    async fn tags(&self, _: u32, _: u32) -> anyhow::Result<Vec<String>> {
        Ok(Vec::new())
    }
    async fn commit_changes(
        &self,
        _base: &str,
        branch: &str,
        files: &[studio_kit_ports::repositories::FileToWrite],
        _deleted: &[String],
        _message: &str,
    ) -> anyhow::Result<String> {
        self.0.commits.lock().unwrap().push((
            branch.to_owned(),
            files.iter().map(|f| f.path.clone()).collect(),
        ));
        Ok("c0ffee".into())
    }
    async fn commit_replacing_branch(
        &self,
        _: &str,
        _: &str,
        _: &[studio_kit_ports::repositories::FileToWrite],
        _: &str,
    ) -> anyhow::Result<String> {
        anyhow::bail!("not here")
    }
    async fn branches_with_prefix(&self, _: &str) -> anyhow::Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }
    async fn open_pull_request_from(
        &self,
        _: &str,
        _: &str,
    ) -> anyhow::Result<Option<studio_kit_ports::repositories::OpenedPullRequest>> {
        Ok(None)
    }
    async fn head_of(&self, _: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
    async fn create_tag(&self, _: &str, _: &str) -> anyhow::Result<()> {
        anyhow::bail!("not here")
    }
    async fn open_pull_request(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<studio_kit_ports::repositories::OpenedPullRequest> {
        Ok(studio_kit_ports::repositories::OpenedPullRequest {
            number: 7,
            url: Some("https://example.test/gears/pull/7".into()),
            created: true,
        })
    }
    async fn create_issue(
        &self,
        _: &str,
        _: &str,
        _: &[String],
    ) -> anyhow::Result<studio_kit_ports::repositories::CreatedIssue> {
        anyhow::bail!("not here")
    }
    fn clone_source(&self) -> anyhow::Result<(String, String, String)> {
        anyhow::bail!("not here")
    }
}

/// The core's repositories, doubled: an organization's repository opened
/// on a proof of it, and the platform's one gear repository on the core's
/// word that the caller contributes.
struct Repos(Arc<Opened>);

#[async_trait::async_trait]
impl studio_kit_ports::repositories::Repositories for Repos {
    async fn open(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        tenant: Uuid,
        _: Option<Uuid>,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<Arc<dyn studio_kit_ports::repositories::RepositoryAccess>> {
        self.0
            .read_as
            .lock()
            .unwrap()
            .push((reached.acting().subject_id(), tenant));
        Ok(Arc::new(Repo(Arc::clone(&self.0))))
    }
    fn public(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<Arc<dyn studio_kit_ports::repositories::RepositoryAccess>> {
        anyhow::bail!("no public repository here")
    }
    async fn create(
        &self,
        _: &studio_kit_ports::reach::Reached,
        _: Uuid,
        _: Option<Uuid>,
        _: &str,
        _: Option<&str>,
        _: bool,
        _: &str,
        _: bool,
    ) -> anyhow::Result<studio_kit_ports::git_host::CreatedRepository> {
        anyhow::bail!("not here")
    }
    async fn ensure_owned(
        &self,
        _: &studio_kit_ports::reach::Reached,
        _: Uuid,
        _: Option<Uuid>,
        _: &str,
    ) -> Result<(), studio_kit_ports::connectors::NotOwned> {
        Ok(())
    }
    async fn locate(&self, _: &studio_kit_ports::reach::Reached, _: Uuid, _: Uuid) -> Option<Uuid> {
        None
    }
    async fn gear_repositories(
        &self,
        _: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<Vec<studio_kit_ports::repositories::GearRepositorySource>> {
        Ok(Vec::new())
    }
    async fn platform_gear_repositories(
        &self,
    ) -> anyhow::Result<Vec<studio_kit_ports::repositories::GearRepositorySource>> {
        Ok(vec![studio_kit_ports::repositories::GearRepositorySource {
            connection_id: GEAR_REPOSITORY,
            source_id: "gears".into(),
            repo: "cf/gears".into(),
            url: String::new(),
            git_ref: "main".into(),
            username: String::new(),
            token: String::new(),
            create_target: false,
        }])
    }
    async fn open_platform_gear_repository(
        &self,
        contribution: &studio_kit_ports::reach::PlatformContribution,
        connection_id: Uuid,
    ) -> anyhow::Result<Arc<dyn studio_kit_ports::repositories::RepositoryAccess>> {
        assert_eq!(connection_id, GEAR_REPOSITORY);
        self.0
            .contributed_by
            .lock()
            .unwrap()
            .push(contribution.caller().subject_id());
        Ok(Arc::new(Repo(Arc::clone(&self.0))))
    }
}

/// studio-product's writer, which a publish into a gear repository does not
/// use.
struct NoWrites;

#[async_trait::async_trait]
impl studio_kit_ports::gears::GearWrites for NoWrites {}

/// [`catalog`] as production runs it for a curator: the queue kept in the
/// model, the core's check answering for the platform's administrator and
/// the one curator it names ([`CURATOR`]), who reaches no organization
/// here, and the core's repositories doubled.
fn catalog_for_curators() -> (Catalog, Arc<Opened>) {
    use crate::components_catalog::test_reach::Curation;
    use studio_kit_ports::objects::{MemoryObjects, OrgObjects};
    let objects = Arc::new(MemoryObjects::new());
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn studio_kit_ports::reach::TenantReach>(Arc::new(Curation {
        admins: vec![Uuid::from_u128(PLATFORM_ADMIN)],
        curators: vec![Uuid::from_u128(CURATOR)],
        members: Vec::new(),
        under: vec![(P1, ORG)],
        objects: Arc::clone(&objects),
    }));
    hub.register_scoped::<dyn studio_kit_ports::org::OrgAuthority>(
        ClientScope::gts_id(studio_kit_ports::org::IDENTITY_INSTANCE_ID),
        Arc::new(Authority),
    );
    let port: Arc<dyn OrgObjects> = objects;
    hub.register::<dyn OrgObjects>(port);
    let opened = Arc::new(Opened::default());
    hub.register::<dyn studio_kit_ports::repositories::Repositories>(Arc::new(Repos(Arc::clone(
        &opened,
    ))));
    hub.register::<dyn studio_kit_ports::gears::GearWrites>(Arc::new(NoWrites));
    let service = Arc::new(CatalogService::new(
        Arc::new(MemorySink::tenant_scoped()),
        "k".to_string(),
        Some(crate::components_catalog::service::Connections::new(
            Arc::clone(&hub),
        )),
    ));
    service.set_hub(Arc::clone(&hub));
    (Catalog::new(service, hub, None), opened)
}

/// `ledger`, declared in [`P1`]'s repository and registered by the
/// organization's administrator.
async fn declared_and_registered(c: &Catalog) {
    use crate::components_catalog::project_gears::LocalGear;
    use crate::components_catalog::registry::{Owner, RepoRead, Walk, plan};
    use crate::components_catalog::registry_decisions::{Decider, DecisionInput};
    let ctx = caller(ADMIN);
    let walk = Walk {
        org: ORG,
        now: "t1".into(),
        reads: vec![RepoRead {
            project_id: P1,
            project_name: "app".into(),
            repo: "acme/app".into(),
            repo_key: "k1".into(),
            git_ref: "main".into(),
            commit: Some("c0ffee".into()),
            fingerprint: "f1".into(),
            gears: vec![LocalGear {
                name: "ledger".into(),
                kind: "gear".into(),
                description: Some("Double-entry books.".into()),
                category: None,
                path: "gears/ledger".into(),
                declared_in: "gears/ledger/gear.toml".into(),
                repo: "acme/app".into(),
                capabilities: vec!["billing".into()],
                runtime: Vec::new(),
                built: true,
                doc: None,
            }],
            tenant: Some(P1),
            ..RepoRead::default()
        }],
        resolved: [(P1, "k1".to_string())].into_iter().collect(),
        projects_resolved: [P1].into_iter().collect(),
        in_scope: Some([P1].into_iter().collect()),
        ..Walk::default()
    };
    let p = plan(&walk, &[], &[], &[]);
    c.service
        .sink
        .upsert(&ctx, &p.upsert, &p.edges)
        .await
        .unwrap();
    let register = DecisionInput {
        action: "register".into(),
        owner: Some(Owner {
            kind: "team".into(),
            id: None,
            name: "Billing team".into(),
        }),
        ..DecisionInput::default()
    };
    let by = Decider {
        id: Uuid::from_u128(ADMIN).to_string(),
        name: None,
    };
    c.service
        .decide_registry(&ctx, "ledger", &register, &by)
        .await
        .unwrap();
}

/// A platform administrator names `people` the platform's gear curators in
/// the catalogue's own list.
async fn listed(c: &Catalog, people: &[u128]) {
    use super::super::curation::{CuratorDto, SetCuratorsRequest, update_curators};
    let _named = update_curators(
        Extension(outsider(PLATFORM_ADMIN)),
        Extension(c.clone()),
        Json(SetCuratorsRequest {
            items: people
                .iter()
                .map(|p| CuratorDto {
                    id: Uuid::from_u128(*p).to_string(),
                    name: None,
                })
                .collect(),
        }),
    )
    .await
    .unwrap();
}

/// `who` answers `ORG`'s request for `ledger` with `action`.
async fn answer_as(
    c: &Catalog,
    who: u128,
    action: &str,
) -> Result<RegistryEntryDto, CanonicalError> {
    use super::super::curation::{RequestingOrganization, decide_publication_request};
    decide_publication_request(
        Extension(outsider(who)),
        Extension(c.clone()),
        Path("ledger".to_owned()),
        Query(RequestingOrganization {
            organization_id: ORG,
        }),
        Json(decision(action, Some("not one product's"))),
    )
    .await
    .map(|Json(entry)| entry)
}

/// The decisions recorded on the organization's own entry, newest first.
async fn recorded(c: &Catalog) -> Vec<String> {
    c.service
        .registry_entry_with_decisions(&caller(ADMIN), "ledger")
        .await
        .unwrap()
        .expect("the entry")
        .1
        .into_iter()
        .map(|d| d.action)
        .collect()
}

/// A curator the platform named, who is a member of no organization here,
/// publishes an organization's gear on the core's word: the organization's
/// files are read as the catalogue's gear, never as the curator, the
/// platform's gear repository is written on the curator's own word as a
/// contributor, the decision is recorded on the organization's entry, and
/// the request leaves the queue.
#[tokio::test]
async fn a_curator_who_is_no_member_publishes_on_the_cores_word() {
    let (c, opened) = catalog_for_curators();
    declared_and_registered(&c).await;
    listed(&c, &[CURATOR]).await;
    request(&c).await;

    let published = answer_as(&c, CURATOR, "publish").await.unwrap();
    assert_eq!(published.state, STATE_REGISTERED);
    let decisions = published.decisions.expect("decisions");
    assert_eq!(decisions[0].action, "publish");
    assert_eq!(decisions[0].by, Uuid::from_u128(CURATOR).to_string());

    let read_as = opened.read_as.lock().unwrap().clone();
    assert!(!read_as.is_empty());
    assert!(
        read_as.iter().all(|(who, tenant)| *who
            == crate::components_catalog::test_reach::ANSWERING_GEAR
            && *tenant == P1),
        "{read_as:?}"
    );
    assert_eq!(
        *opened.contributed_by.lock().unwrap(),
        vec![Uuid::from_u128(CURATOR)]
    );
    let commits = opened.commits.lock().unwrap().clone();
    assert_eq!(commits.len(), 1, "{commits:?}");
    assert_eq!(commits[0].0, "contribute/organization/ledger");
    assert_eq!(
        commits[0].1,
        vec!["gears/ledger/gear.toml", "gears/ledger/src/lib.rs"]
    );
    assert!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .is_empty(),
        "published: the request left the queue"
    );
}

/// The same curator declines a request of an organization they are not a
/// member of: recorded on the organization's entry, as theirs, and the
/// request leaves the queue.
#[tokio::test]
async fn a_curator_who_is_no_member_declines_on_the_cores_word() {
    let (c, opened) = catalog_for_curators();
    declared_and_registered(&c).await;
    listed(&c, &[CURATOR]).await;
    request(&c).await;

    let declined = answer_as(&c, CURATOR, "decline_publication").await.unwrap();
    assert_eq!(declined.state, STATE_REGISTERED);
    let decisions = declined.decisions.expect("decisions");
    assert_eq!(decisions[0].action, "decline_publication");
    assert_eq!(decisions[0].by, Uuid::from_u128(CURATOR).to_string());
    assert!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(opened.contributed_by.lock().unwrap().is_empty());
}

/// Nobody else answers: a person named nowhere is refused, and so is one
/// the catalogue's own list names but the core's does not -- the core says
/// who answers, not the kit. Neither answer writes anything.
#[tokio::test]
async fn only_a_curator_the_core_names_answers() {
    let (c, opened) = catalog_for_curators();
    declared_and_registered(&c).await;
    listed(&c, &[CURATOR, LISTED_ONLY]).await;
    request(&c).await;
    let before = recorded(&c).await;

    for action in ["publish", "decline_publication"] {
        for who in [NOBODY, LISTED_ONLY] {
            let refused = answer_as(&c, who, action).await.unwrap_err();
            assert_eq!(status(refused), StatusCode::FORBIDDEN, "{who} {action}");
        }
    }
    assert_eq!(recorded(&c).await, before);
    assert_eq!(
        c.service
            .publication_requests(&caller(ADMIN))
            .await
            .unwrap()
            .len(),
        1,
        "the request stays open"
    );
    assert!(opened.contributed_by.lock().unwrap().is_empty());
    assert!(opened.read_as.lock().unwrap().is_empty());
}

/// A curator's answer writes nothing it does not answer: with no request
/// open, the organization's entry is not theirs to decide; and in an
/// answer, the platform's tier is the curator's own proof, which writes
/// nothing there, so the curators and the catalogue's root stay a platform
/// administrator's.
#[tokio::test]
async fn a_curators_answer_writes_nothing_else() {
    let (c, _) = catalog_for_curators();
    declared_and_registered(&c).await;
    listed(&c, &[CURATOR]).await;
    let before = recorded(&c).await;

    for action in ["publish", "decline_publication"] {
        let none = answer_as(&c, CURATOR, action).await.unwrap_err();
        assert_eq!(status(none), StatusCode::NOT_FOUND, "{action}");
    }
    assert_eq!(recorded(&c).await, before, "nothing asked, nothing decided");

    request(&c).await;
    let answer = studio_kit_ports::reach::answer_approval(
        &c.hub,
        &outsider(CURATOR),
        crate::components_catalog::registry_curation::REQUEST_KIND,
        ORG,
        "ledger",
    )
    .await
    .unwrap();
    let gear = studio_kit_ports::reach::reach_answering(
        &c.hub,
        &answer,
        crate::components_catalog::model_types::GEAR,
        ORG,
    )
    .await
    .unwrap()
    .acting()
    .clone();
    crate::components_catalog::service::answering(answer, async {
        let e = c
            .service
            .set_gear_curators(&gear, Vec::new())
            .await
            .unwrap_err();
        assert_eq!(
            refused_tenant(&e),
            Some(crate::components_catalog::tiers::PLATFORM_TENANT)
        );
        let e = c
            .service
            .acting_in(&gear, crate::components_catalog::tiers::PLATFORM_TENANT)
            .await
            .unwrap_err();
        assert_eq!(
            refused_tenant(&e),
            Some(crate::components_catalog::tiers::PLATFORM_TENANT)
        );
        let e = c.service.acting_in(&gear, OTHER_ORG).await.unwrap_err();
        assert_eq!(refused_tenant(&e), Some(OTHER_ORG));
    })
    .await;
    let curators = c.service.gear_curators(&caller(ADMIN)).await.unwrap();
    assert_eq!(curators.len(), 1, "the list a platform administrator set");
}
