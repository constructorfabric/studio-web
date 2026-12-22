//! The one shared `KIT_NOT_INSTALLED` (ADR-0071 §4): a claimed write route
//! and a claimed MCP tool answer it without their kit, reads still answer,
//! and an opted-in sync skips without the kit and resumes after an install.
//! On fake kits (`kit_registry::testing`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use async_trait::async_trait;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use serde_json::json;

use super::super::manifest::read_kit_json;
use super::*;
use crate::kit_registry::testing::{BOARD, NOTES, NOTES_GEAR, fake_kits};

const ORG: Uuid = Uuid::from_u128(0x0a);
const PROJECT: Uuid = Uuid::from_u128(0x0b);
const ELSEWHERE: Uuid = Uuid::from_u128(0x0c);

fn caller() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(ORG)
        .token_scopes(vec!["*".to_string()])
        .build()
        .unwrap()
}

/// The kits that apply, per tenant; `broken` answers an error.
#[derive(Default)]
struct Kits {
    applies: Mutex<BTreeMap<Uuid, BTreeSet<String>>>,
    broken: bool,
}

impl Kits {
    fn with(self, tenant: Uuid, kit: &str) -> Self {
        self.install(tenant, kit);
        self
    }
    fn install(&self, tenant: Uuid, kit: &str) {
        self.applies
            .lock()
            .unwrap()
            .entry(tenant)
            .or_default()
            .insert(kit.to_owned());
    }
}

#[async_trait]
impl KitPresence for Kits {
    async fn applies(&self, _: &SecurityContext, tenant: Uuid, kit: &str) -> anyhow::Result<bool> {
        anyhow::ensure!(!self.broken, "the kits could not be read");
        Ok(self
            .applies
            .lock()
            .unwrap()
            .get(&tenant)
            .is_some_and(|k| k.contains(kit)))
    }
    async fn effective(&self, _: &SecurityContext, tenant: Uuid) -> anyhow::Result<Vec<String>> {
        Ok(self
            .applies
            .lock()
            .unwrap()
            .get(&tenant)
            .map(|k| k.iter().cloned().collect())
            .unwrap_or_default())
    }
}

/// Who reaches which tenant.
struct Reach(Vec<Uuid>);

#[async_trait]
impl WorkspaceAccess for Reach {
    async fn may_reach(&self, _: &SecurityContext, id: Uuid) -> bool {
        self.0.contains(&id)
    }
}

#[test]
fn the_refusal_names_the_kit_for_a_screen_and_for_an_agent() {
    let _kits = fake_kits();
    let refusal = KitRefusal::NotInstalled { kit: BOARD.into() };
    assert!(refusal.detail().contains("the Board kit (`fx-board`)"));
    assert!(
        refusal
            .tool_text()
            .starts_with("KIT_NOT_INSTALLED (kit fx-board): ")
    );
    let response = refusal.problem().into_response();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let unavailable = KitRefusal::Unavailable("down".into())
        .problem()
        .into_response();
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_claimed_call_is_checked_where_it_acts() {
    let kits = Kits::default().with(ORG, BOARD);
    let reach = Reach(vec![PROJECT]);
    let check = |named: Named, kit: &'static str| {
        let (kits, reach) = (&kits, &reach);
        async move { claimed_call(Some(kits), Some(reach), &caller(), kit, &named).await }
    };
    // The caller's own organization.
    assert_eq!(check(Named::default(), BOARD).await, Ok(()));
    assert_eq!(
        check(Named::default(), NOTES).await,
        Err(KitRefusal::NotInstalled { kit: NOTES.into() })
    );
    // A project the call names, and the caller reaches: its kits decide.
    let in_project = Named {
        project: Some(PROJECT),
        organization: Some(ORG),
        ..Named::default()
    };
    assert!(check(in_project.clone(), BOARD).await.is_err());
    kits.install(PROJECT, BOARD);
    assert_eq!(check(in_project, BOARD).await, Ok(()));
    // A tenant the caller cannot reach is the handler's to answer.
    let elsewhere = Named {
        project: Some(ELSEWHERE),
        ..Named::default()
    };
    assert_eq!(check(elsewhere, NOTES).await, Ok(()));
    // No studio-kits in the assembly: nothing to install, nothing held back.
    assert_eq!(
        claimed_call(None, None, &caller(), "anything", &Named::default()).await,
        Ok(())
    );
    // The kits unreadable: 503, not a guess.
    let broken = Kits {
        broken: true,
        ..Kits::default()
    };
    assert!(matches!(
        claimed_call(Some(&broken), None, &caller(), BOARD, &Named::default()).await,
        Err(KitRefusal::Unavailable(_))
    ));
}

#[test]
fn a_call_names_its_tenant_by_project_workspace_or_organization() {
    let mut named = Named::default();
    named.take_object(
        json!({"organization_id": ORG.to_string(), "project_id": PROJECT.to_string(),
               "name": "x", "workspace_id": "not-a-uuid"})
        .as_object()
        .unwrap(),
    );
    assert_eq!(named.most_specific(), Some(PROJECT));
    named.project = None;
    assert_eq!(named.most_specific(), Some(ORG));
    let mut by_path = Named::default();
    by_path.take("org_id", &ELSEWHERE.to_string());
    assert_eq!(by_path.most_specific(), Some(ELSEWHERE));
    assert!(Named::default().is_empty());
}

/// A claimed write (`POST /studio-fx-notes/v1/notes`, the fake Notes kit's),
/// its read, and another gear's claimed write, behind the Notes gear's
/// layer, with the caller signed in as the gateway would.
async fn serve(kits: Arc<Kits>) -> String {
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn KitPresence>(kits as Arc<dyn KitPresence>);
    let app = Router::new()
        .route(
            "/studio-fx-notes/v1/notes",
            post(|| async { "written" }).get(|| async { "read" }),
        )
        .route(
            "/studio-kits/v1/fx-deal/deal",
            put(|| async { "not the notes'" }),
        )
        .route("/studio-fx-notes/v1/inbox", get(|| async { "inbox" }));
    let app = with_claimed_routes(app, hub, NOTES_GEAR).layer(axum::Extension(caller()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    origin
}

#[tokio::test]
async fn a_claimed_write_route_answers_kit_not_installed_and_reads_still_answer() {
    let _kits = fake_kits();
    let kits = Arc::new(Kits::default());
    let origin = serve(Arc::clone(&kits)).await;
    let http = reqwest::Client::new();
    let refused = http
        .post(format!("{origin}/studio-fx-notes/v1/notes"))
        .json(&json!({"notes": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let body: Value = refused.json().await.unwrap();
    let violation = &body["context"]["violations"][0];
    let kind = violation.get("type_").or_else(|| violation.get("type"));
    assert_eq!(kind, Some(&json!(KIT_NOT_INSTALLED)), "{body}");
    assert_eq!(violation["subject"], NOTES, "{body}");
    // Reads are not claimed.
    let read = http
        .get(format!("{origin}/studio-fx-notes/v1/notes"))
        .send()
        .await
        .unwrap();
    assert_eq!(read.text().await.unwrap(), "read");
    // Another gear's claim is that gear's layer's to check.
    let other = http
        .put(format!("{origin}/studio-kits/v1/fx-deal/deal"))
        .send()
        .await
        .unwrap();
    assert_eq!(other.text().await.unwrap(), "not the notes'");
    // Installed: written, and the body arrives whole.
    kits.install(ORG, NOTES);
    let written = http
        .post(format!("{origin}/studio-fx-notes/v1/notes"))
        .json(&json!({"notes": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(written.text().await.unwrap(), "written");
}

#[tokio::test]
async fn a_claimed_tool_answers_kit_not_installed() {
    let _kits = fake_kits();
    let hub = ClientHub::new();
    let kits = Arc::new(Kits::default());
    hub.register::<dyn KitPresence>(Arc::clone(&kits) as Arc<dyn KitPresence>);
    let args = Map::new();
    let refused = tool_refusal(&hub, &caller(), "fx_notes_list", &args)
        .await
        .expect("refused");
    assert_eq!(refused, KitRefusal::NotInstalled { kit: NOTES.into() });
    // The shell's tools always answer.
    assert_eq!(
        tool_refusal(&hub, &caller(), "kits_catalog", &args).await,
        None
    );
    kits.install(ORG, NOTES);
    assert_eq!(
        tool_refusal(&hub, &caller(), "fx_notes_list", &args).await,
        None
    );
}

#[tokio::test]
async fn an_opted_in_sync_skips_without_its_kit_and_resumes_after_an_install() {
    let kit = |flag: bool| {
        read_kit_json(
            &json!({"slug": "fx-runs", "name": "Runs",
                "gears": [{"gear": "studio-fx-runs", "types": ["fx-run"],
                           "sync_only_with_kit": flag}]})
            .to_string(),
        )
        .unwrap()
    };
    let opted = Claims::of(&[kit(true)]).unwrap();
    let plain = Claims::of(&[kit(false)]).unwrap();
    let kits = Kits::default();
    async fn wanted(claims: &Claims, kits: Option<&Kits>, type_id: &str) -> bool {
        sync_wanted(
            claims,
            kits.map(|k| k as &dyn KitPresence),
            &caller(),
            PROJECT,
            "studio-fx-runs",
            type_id,
        )
        .await
    }
    assert!(!wanted(&opted, Some(&kits), "fx-run").await, "skipped");
    assert!(
        wanted(&plain, Some(&kits), "fx-run").await,
        "writes as before"
    );
    assert!(wanted(&opted, Some(&kits), "release").await, "not claimed");
    assert!(wanted(&opted, None, "fx-run").await, "no studio-kits");
    let broken = Kits {
        broken: true,
        ..Kits::default()
    };
    assert!(wanted(&opted, Some(&broken), "fx-run").await, "unreadable");
    kits.install(PROJECT, "fx-runs");
    assert!(wanted(&opted, Some(&kits), "fx-run").await, "resumed");
}

/// The kits this build links leave it off, naming none: every gear writes
/// the types they claim as before.
#[test]
fn the_built_in_claims_opt_no_sync_in() {
    for kit in super::super::claims::builtin_manifests() {
        for claim in &kit.gears {
            for type_id in &claim.types {
                assert_eq!(
                    Claims::builtin().sync_kit(&claim.gear, type_id),
                    None,
                    "{}: {} {type_id}",
                    kit.slug,
                    claim.gear
                );
            }
        }
    }
}

/// Projects archived, by id.
struct Archived(BTreeSet<Uuid>);

#[async_trait]
impl crate::organizations::sdk::archive::ProjectArchive for Archived {
    async fn archived(&self, project: Uuid) -> bool {
        self.0.contains(&project)
    }
    fn changed(&self) {}
}

#[tokio::test]
async fn a_write_to_an_archived_project_answers_project_archived_in_any_gear() {
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn crate::organizations::sdk::archive::ProjectArchive>(Arc::new(Archived(
        BTreeSet::from([PROJECT]),
    )));
    let app = Router::new()
        .route(
            "/studio-sample/v1/things",
            put(|| async { "written" })
                .get(|| async { "read" })
                .post(|| async { "posted" }),
        )
        .route(
            "/studio-sample/v1/projects/{id}/things",
            put(|| async { "written" }),
        )
        .route(
            "/studio-organizations/v1/project-archive",
            put(|| async { "restored" }),
        );
    // Two gears' layers on one router: the project is looked at once.
    let app = with_claimed_routes(app, Arc::clone(&hub), "studio-sample");
    let app = with_claimed_routes(app, hub, "studio-other").layer(axum::Extension(caller()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();

    let reason = |body: &Value| {
        let violation = &body["context"]["violations"][0];
        violation
            .get("type_")
            .or_else(|| violation.get("type"))
            .cloned()
    };
    // Named in the query.
    let refused = http
        .put(format!(
            "{origin}/studio-sample/v1/things?project_id={PROJECT}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let body: Value = refused.json().await.unwrap();
    assert_eq!(reason(&body), Some(json!("PROJECT_ARCHIVED")), "{body}");
    assert_eq!(
        body["context"]["violations"][0]["subject"],
        PROJECT.to_string()
    );
    // Named in the path.
    let refused = http
        .put(format!(
            "{origin}/studio-sample/v1/projects/{PROJECT}/things"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    // Named in the body, which still arrives whole elsewhere.
    let refused = http
        .post(format!("{origin}/studio-sample/v1/things"))
        .json(&json!({ "project_id": PROJECT }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let other = http
        .post(format!("{origin}/studio-sample/v1/things"))
        .json(&json!({ "project_id": ELSEWHERE }))
        .send()
        .await
        .unwrap();
    assert_eq!(other.text().await.unwrap(), "posted");
    // A read, and restoring it, still answer.
    let read = http
        .get(format!(
            "{origin}/studio-sample/v1/things?project_id={PROJECT}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(read.text().await.unwrap(), "read");
    let restored = http
        .put(format!(
            "{origin}/studio-organizations/v1/project-archive?project_id={PROJECT}"
        ))
        .json(&json!({ "archived": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(restored.text().await.unwrap(), "restored");
}

/// ADR-0086 Amendment 4: a tool its built-in kit names in
/// `every_organization` (answering a vendor's invitation) answers in an
/// organization that did not install the kit, wherever the deployment runs
/// the kit; the kit's other tools keep `KIT_NOT_INSTALLED`. The kit is a
/// linked one (the fake set's [`NOTES`]): the composition switches only the
/// kits this binary links, and leaves any other kit on.
#[test]
fn a_tool_that_reaches_every_organization_answers_wherever_its_kit_runs() {
    let _kits = fake_kits();
    let manifest: crate::kit_registry::manifest::KitManifest = serde_json::from_value(json!({
        "slug": NOTES, "name": "Notes",
        "gears": [{"gear": NOTES_GEAR,
                   "mcp_tools": ["fx_notes_answer", "fx_notes_start"]}],
        "every_organization": {"mcp_tools": ["fx_notes_answer"]}
    }))
    .unwrap();
    let claims = Claims::of(&[manifest]).unwrap();
    let answer = claims.tool_claim("fx_notes_answer").unwrap();
    let start = claims.tool_claim("fx_notes_start").unwrap();
    assert!(answer.every_organization);
    assert!(!start.every_organization, "only the tools it names");
    assert_eq!(answer.kit, NOTES);
    assert_eq!(every_organization_refusal(answer), None);
    // A deployment that does not run the kit has none of it anywhere.
    crate::composition::with(
        crate::composition::Composition::Only(Default::default()),
        || {
            assert_eq!(
                every_organization_refusal(answer),
                Some(KitRefusal::NotInstalled { kit: NOTES.into() })
            );
        },
    );
}
