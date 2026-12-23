//! The routes over a repository in memory, the real graph-storage in process
//! ([`crate::graph::tests`]), the settings in PostgreSQL, and a stand-in for
//! the service.

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use axum::extract::State as Shared;
use studio_kit_ports::project::{SourceRef, SourceSnapshot};
use studio_kit_ports::tasks::{TaskContext, TaskHandler, TaskOutcome};

use super::*;
use crate::graph::tests::{PROJECT, hub};
use crate::runs::IndexTask;
use crate::store::tests::store;

type Files = BTreeMap<String, String>;

/// A commit named by its branch.
struct Branch {
    name: String,
    files: Files,
    base: Files,
}

impl SourceSnapshot for Branch {
    fn commit(&self) -> &str {
        &self.name
    }
    fn committed_at(&self) -> &'static str {
        "2026-12-23T09:00:00Z"
    }
    fn files(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let text = self.files.get(path).ok_or(std::io::ErrorKind::NotFound)?;
        Ok(text.as_bytes().to_vec())
    }
    /// Each changed file as if every line of it were new.
    fn patches(&self, base: &str) -> anyhow::Result<Vec<(String, String)>> {
        assert_eq!(base, "main");
        let changed = self
            .files
            .iter()
            .filter(|(p, t)| self.base.get(*p) != Some(t));
        let patch = |text: &str| {
            let lines: String = text.lines().map(|l| format!("+{l}\n")).collect();
            format!("@@ -0,0 +1,{} @@\n{lines}", text.lines().count())
        };
        Ok(changed.map(|(p, t)| (p.clone(), patch(t))).collect())
    }
}

/// One source, `shop`, with these branches.
struct Sources(BTreeMap<&'static str, Files>);

#[async_trait]
impl ProjectSources for Sources {
    async fn sources(&self, _: &SecurityContext, _: Uuid) -> Option<Vec<SourceRef>> {
        Some(vec![SourceRef {
            dir: "shop".into(),
            full_path: "acme/shop".into(),
        }])
    }
    async fn first_synced_file(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Option<&str>,
        _: &[&str],
    ) -> anyhow::Result<Option<(usize, String)>> {
        Ok(None)
    }
    async fn snapshot(
        &self,
        _: &SecurityContext,
        _: Uuid,
        source: &str,
        at: SnapshotAt<'_>,
    ) -> anyhow::Result<Option<Arc<dyn SourceSnapshot>>> {
        let name = match at {
            SnapshotAt::Synced => "main",
            SnapshotAt::Branch(name) => name,
        };
        let files = self.0.get(name).filter(|_| source == "shop");
        Ok(files.map(|files| {
            Arc::new(Branch {
                name: name.to_owned(),
                files: files.clone(),
                base: self.0["main"].clone(),
            }) as Arc<dyn SourceSnapshot>
        }))
    }
}

struct Reaches;

#[async_trait]
impl ProjectReach for Reaches {
    async fn project_workspace(
        &self,
        _: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<Option<Uuid>> {
        Ok((project == PROJECT).then(Uuid::new_v4))
    }
}

fn files(texts: &[(&str, &str)]) -> Files {
    let own = |(p, t): &(&str, &str)| ((*p).to_owned(), (*t).to_owned());
    texts.iter().map(own).collect()
}

const README: &str = "# Shop\n\nSee [the prices](prices.md) and [the rest](gone.md).\n";
const PRICES: &str = "# Prices\n\nIn euro.\n";

fn sources() -> Sources {
    let docs = [("docs/README.md", README), ("docs/prices.md", PRICES)];
    let more = "# Prices\n\nIn euro, as [the law](law.md) says.\n";
    Sources(BTreeMap::from([
        ("main", files(&docs)),
        ("pr", files(&[docs[0], ("docs/prices.md", more)])),
    ]))
}

async fn state(client: Client) -> Arc<State> {
    let (hub, _) = hub();
    hub.register::<dyn ProjectSources>(Arc::new(sources()));
    hub.register::<dyn ProjectReach>(Arc::new(Reaches));
    Arc::new(State {
        client,
        git_url: "http://gw/cf".into(),
        hub: Arc::new(hub),
        store: Some(store().await),
    })
}

fn no_service() -> Client {
    Client::new(reqwest::Client::new(), String::new(), None)
}

async fn set_up(st: &State) {
    let settings = Settings {
        source: "shop".into(),
        clone_path: "/studio-git/v1/workspaces/w/sources/shop".into(),
        branch: "main".into(),
        scope: "--docs-root docs --name shop .".into(),
        ..Settings::default()
    };
    let store = st.store.as_ref().unwrap();
    store.register(PROJECT, &settings).await.unwrap();
}

/// The caller, or a run's own identity: its home is the project.
fn who() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(2))
        .subject_tenant_id(PROJECT)
        .build()
        .unwrap()
}

fn project() -> Query<ProjectQuery> {
    let project_id = PROJECT.to_string();
    Query(ProjectQuery { project_id })
}

async fn check(st: &Arc<State>, branch: Option<&str>) -> SpecGraphCheckDto {
    let req = SpecGraphCheckRequest {
        branch: branch.map(str::to_owned),
    };
    let st = Extension(Arc::clone(st));
    let said = run_check(Extension(who()), st, project(), Json(req)).await;
    said.unwrap().0
}

async fn findings(st: &Arc<State>) -> SpecGraphFindingListDto {
    let q = Query(FindingsQuery {
        project_id: PROJECT.to_string(),
        limit: None,
    });
    let said = list_findings(Extension(who()), Extension(Arc::clone(st)), q).await;
    said.unwrap().0
}

fn ids(documents: &[Value]) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let of = |d: &Value| d["findings"].as_array().unwrap().clone();
    let all = documents.iter().flat_map(of);
    all.map(|f| (text(&f["rule"]), text(&f["id"]))).collect()
}

#[tokio::test]
async fn a_project_is_checked_indexed_and_decided_on_without_the_service() {
    let st = state(no_service()).await;
    let req = || SpecGraphCheckRequest { branch: None };
    let refused = run_check(
        Extension(who()),
        Extension(Arc::clone(&st)),
        project(),
        Json(req()),
    );
    let refused = format!("{:?}", refused.await.unwrap_err());
    assert!(refused.contains("NOT_SET_UP"), "{refused}");

    set_up(&st).await;
    // before any index: the graph's tenant was never written
    let before = check(&st, None).await;
    let broken = ids(&before.documents);
    assert!(!broken.is_empty());
    assert_eq!(before.count as usize, broken.len());
    assert_eq!((before.revision.as_str(), before.dismissed), ("main", 0));
    assert_eq!(findings(&st).await.total, 0);

    let ctx = TaskContext::for_tests(json!({}), who());
    let done = IndexTask(Arc::clone(&st)).run(&ctx).await;
    let TaskOutcome::Done { result, .. } = done else {
        panic!("{done:?}");
    };
    let result = result.unwrap();
    assert_eq!(result["revision"], "main");
    assert_eq!(result["findings"], before.count);
    let kept = findings(&st).await;
    assert_eq!(ids(&kept.items), broken);

    let metrics = get_metrics(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let metrics = metrics.unwrap().0.answer;
    assert_eq!(metrics["findings"]["total"], before.count);

    // a dismissal leaves it out everywhere
    let dismissal = Dismissal {
        fingerprint: broken[0].1.clone(),
        reason: "meant".into(),
        by: None,
        at: None,
        from: Origin::Service,
    };
    let store = st.store.as_ref().unwrap();
    store.dismiss(PROJECT, &dismissal).await.unwrap();
    let after = check(&st, None).await;
    assert_eq!((after.count, after.dismissed), (before.count - 1, 1));
    assert_eq!(findings(&st).await.dismissed, 1);
    let page = get_project(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let page = page.unwrap().0;
    assert_eq!(page.repository.as_deref(), Some("acme/shop"));
    assert_eq!(page.service, Value::Null);
    assert!(page.project["trace"]["mode"].is_string());
}

#[tokio::test]
async fn a_review_brings_what_the_branch_adds_and_is_kept() {
    let st = state(no_service()).await;
    set_up(&st).await;
    let review = |head: &str, model| {
        let req = SpecGraphReviewRequest {
            base: "main".into(),
            head: head.into(),
            model,
        };
        let st = Extension(Arc::clone(&st));
        run_review(Extension(who()), st, HeaderMap::new(), project(), Json(req))
    };
    let said = review("pr", None).await.unwrap().0.review;
    assert_eq!(said["count"], 1);
    assert_eq!(said["threads"][0]["path"], "docs/prices.md");
    assert_eq!(said["threads"][0]["line"], 3);
    assert_eq!(
        (&said["base"], &said["head"]),
        (&json!("main"), &json!("pr"))
    );
    let list = list_reviews(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let list = list.unwrap().0;
    assert_eq!(list.total, 1);
    assert_eq!(list.items[0]["result"], said);

    let nowhere = format!("{:?}", review("nowhere", None).await.unwrap_err());
    assert!(nowhere.contains("no branch `nowhere`"), "{nowhere}");
    let model = format!("{:?}", review("pr", Some(true)).await.unwrap_err());
    assert!(model.contains("STUDIO_SPEC_GRAPH_URL"), "{model}");
}

#[tokio::test]
async fn settings_that_break_the_rules_are_refused() {
    let st = state(no_service()).await;
    set_up(&st).await;
    let rules = |rules: Value| {
        let req = Json(SpecGraphRulesRequest { rules });
        update_rules(Extension(who()), Extension(Arc::clone(&st)), project(), req)
    };
    let off = json!([{"rule": "link.resolves", "enabled": false}]);
    assert!(
        rules(json!([{"rule": "no.such", "enabled": false}]))
            .await
            .is_err()
    );
    assert!(rules(json!({"rule": "link.resolves"})).await.is_err());
    let before = check(&st, None).await.count;
    let _ = rules(off.clone()).await.unwrap();
    assert!(check(&st, None).await.count < before);
    let q = Query(CalibrationQuery {
        project_id: PROJECT.to_string(),
        rule: None,
    });
    let said = get_calibration(Extension(who()), Extension(Arc::clone(&st)), q).await;
    assert_eq!(said.unwrap().0.answer["overrides"], off);

    let profile = |overrides: Value| {
        let req = Json(SpecGraphProfileRequest { overrides });
        update_profile(Extension(who()), Extension(Arc::clone(&st)), project(), req)
    };
    assert!(profile(json!({"no_such_key": 1})).await.is_err());
    let _ = profile(json!({"anchors": "github"})).await.unwrap();
    let kept = get_profile(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let kept = kept.unwrap().0.answer;
    assert_eq!(kept["overrides"], json!({"anchors": "github"}));
    assert_eq!(kept["errors"], json!([]));
}

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

/// The service, holding one project; what it was sent.
async fn service() -> (Client, Calls) {
    let calls = Calls::default();
    let answer = |Shared(calls): Shared<Calls>, req: axum::extract::Request| async move {
        let (method, path) = (req.method().clone(), req.uri().path().to_owned());
        let body = axum::body::to_bytes(req.into_body(), 1 << 20)
            .await
            .unwrap();
        let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
        if method != Method::GET {
            calls
                .lock()
                .unwrap()
                .push((format!("{method} {path}"), body));
            return axum::Json(json!({"id": "run"}));
        }
        let rest = path.rsplit('/').next().unwrap();
        axum::Json(match rest {
            "info" => json!({"server": {"version": "0.1.18"}}),
            "profile" => json!({"profile": {}, "overrides": {"anchors": "github"}, "errors": []}),
            "rules" => json!({"rules": []}),
            "labels" => json!({"labels": {}, "dismissed": {"kept": {
                "fingerprint": "kept", "reason": "old", "by": null, "at": null, "from": "service"}}}),
            "reviews" => json!({"reviews": [
                {"kind": "model", "head": "pr", "at": "2026-12-23T09:00:00Z"},
                {"kind": "review", "head": "pr", "at": "2026-12-23T08:00:00Z"}]}),
            _ => json!({
                "name": "shop", "scope": "--docs-root docs --name shop .",
                "repository": {"url": "http://gw/cf/studio-git/v1/workspaces/w/sources/shop", "ref": "main"},
            }),
        })
    };
    let app = Router::new()
        .fallback(answer)
        .with_state(Arc::clone(&calls));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = Client::new(reqwest::Client::new(), url, Some("key".into()));
    (client, calls)
}

#[tokio::test]
async fn a_project_of_the_service_is_taken_over_and_told_of_what_changed() {
    let (client, calls) = service().await;
    let st = state(client).await;
    let taken = st.project(PROJECT).await.unwrap();
    assert_eq!(taken.settings.source, "shop");
    assert_eq!(taken.settings.profile, json!({"anchors": "github"}));
    assert_eq!(taken.decided.dismissed["kept"].reason, "old");
    let list = list_reviews(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    assert_eq!(list.unwrap().0.total, 1);

    let label = SpecGraphLabelRequest {
        verdict: "not".into(),
        rule: "link.resolves".into(),
        note: None,
    };
    let on = Path("0a1b".to_owned());
    let st_ = Extension(Arc::clone(&st));
    let _ = upsert_label(Extension(who()), st_, on, project(), Json(label))
        .await
        .unwrap();
    assert!(calls.lock().unwrap().is_empty());

    let run = || {
        let req = SpecGraphReviewRequest {
            base: "main".into(),
            head: "pr".into(),
            model: Some(true),
        };
        let st = Extension(Arc::clone(&st));
        run_review(Extension(who()), st, HeaderMap::new(), project(), Json(req))
    };
    let _ = run().await.unwrap();
    let at = format!("PUT /v1/projects/{PROJECT}");
    let sent = std::mem::take(&mut *calls.lock().unwrap());
    let paths: Vec<&str> = sent.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        [
            at.clone(),
            format!("{at}/profile"),
            format!("{at}/findings/0a1b/label"),
            format!("{at}/rules"),
            format!("POST /v1/projects/{PROJECT}/reviews"),
        ]
    );
    let url = "http://gw/cf/studio-git/v1/workspaces/w/sources/shop";
    assert_eq!(sent[0].1["repository"]["url"], url);
    assert_eq!(sent[2].1["verdict"], "not");
    // told once
    let _ = run().await.unwrap();
    let again = calls.lock().unwrap();
    assert!(!again.iter().any(|(path, _)| path.ends_with("/label")));
}
