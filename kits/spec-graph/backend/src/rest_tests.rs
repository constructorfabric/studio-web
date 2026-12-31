//! The routes over a repository in memory, the real graph-storage in process
//! ([`crate::graph::tests`]), the settings in PostgreSQL, and a scripted model.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use studio_kit_ports::models::{Completion, CompletionError, CompletionRequest, ModelInfo};
use studio_kit_ports::project::{SourceRef, SourceSnapshot, SyncedTree};
use studio_kit_ports::reach::{RunReach, TenantReach, Voucher};
use studio_kit_ports::tasks::{TaskContext, TaskHandler, TaskOutcome};

use super::*;
use crate::config::SpecGraphConfig;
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
    async fn synced_tree(
        &self,
        _: &SecurityContext,
        _: Uuid,
        source: &str,
    ) -> anyhow::Result<Option<SyncedTree>> {
        let files = self.0.get("main").filter(|_| source == "shop");
        Ok(files.map(|files| SyncedTree {
            commit: "main".into(),
            files: files.keys().cloned().collect(),
        }))
    }
    async fn synced_texts(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
        commit: &str,
        paths: &[String],
    ) -> anyhow::Result<Vec<(String, String)>> {
        let kept = |p: &String| Some((p.clone(), self.0[commit].get(p)?.clone()));
        Ok(paths.iter().filter_map(kept).collect())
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

fn voucher() -> &'static Voucher {
    static KEPT: std::sync::OnceLock<&'static Voucher> = std::sync::OnceLock::new();
    KEPT.get_or_init(|| Voucher::take().unwrap())
}

#[async_trait]
impl TenantReach for Reaches {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        Reached::vouch(voucher(), ctx, tenant).map_err(|_| NotReached::Refused(tenant))
    }
    async fn reach_organization_of(
        &self,
        ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached> {
        self.reach(ctx, scope).await
    }
    async fn reach_for_run(&self, _: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(tenant))
    }
    async fn as_gear(
        &self,
        within: &Reached,
        gear: &str,
        tenant: Uuid,
    ) -> Result<SecurityContext, NotReached> {
        assert_eq!((within.tenant(), gear), (tenant, "studio-spec-graph"));
        let itself = SecurityContext::builder()
            .subject_id(Uuid::from_u128(9))
            .subject_tenant_id(tenant)
            .build();
        Ok(itself.unwrap())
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

async fn state() -> Arc<State> {
    with(sources(), None).await
}

async fn with(sources: Sources, model: Option<Arc<Scripted>>) -> Arc<State> {
    let (hub, _) = hub();
    hub.register::<dyn ProjectSources>(Arc::new(sources));
    hub.register::<dyn ProjectReach>(Arc::new(Reaches));
    hub.register::<dyn TenantReach>(Arc::new(Reaches));
    if let Some(model) = model {
        hub.register::<dyn ModelProviders>(model);
    }
    Arc::new(State {
        embedders: Embedders::new(SpecGraphConfig::default()),
        hub: Arc::new(hub),
        store: Some(store().await),
    })
}

async fn set_up(st: &State) {
    let settings = Settings {
        source: "shop".into(),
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

async fn findings(st: &Arc<State>, dismissed: bool) -> SpecGraphFindingListDto {
    let q = Query(FindingsQuery {
        project_id: PROJECT.to_string(),
        limit: None,
        dismissed: Some(dismissed),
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
async fn a_project_is_checked_indexed_and_decided_on_without_a_model() {
    let st = state().await;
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
    assert_eq!(findings(&st, false).await.total, 0);

    let mut ctx = TaskContext::for_tests(json!({}), who());
    let home = Reached::vouch(voucher(), &who(), PROJECT).unwrap();
    ctx.reach = Some(RunReach::vouch(voucher(), home, None));
    let done = IndexTask(Arc::clone(&st)).run(&ctx).await;
    let TaskOutcome::Done { result, .. } = done else {
        panic!("{done:?}");
    };
    let result = result.unwrap();
    assert_eq!(result["revision"], "main");
    assert_eq!(result["findings"], before.count);
    let kept = findings(&st, false).await;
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
    let kept = findings(&st, false).await;
    assert_eq!(kept.dismissed, 1);
    let gone = findings(&st, true).await;
    for left_out in [&after.dismissed_documents, &gone.items] {
        assert_eq!(ids(left_out), broken[..1]);
        assert_eq!(left_out[0]["findings"][0]["decision"]["reason"], "meant");
    }
    let metrics = get_metrics(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let figures = metrics.unwrap().0.answer["findings"].clone();
    assert_eq!(
        (&figures["total"], &figures["dismissed"]),
        (&json!(before.count - 1), &json!(1))
    );

    // taken back, it is undecided; said to be real, it stays and says so
    store.undecide(PROJECT, &broken[0].1).await.unwrap();
    let again = check(&st, None).await;
    assert_eq!((again.count, again.dismissed), (before.count, 0));
    assert!(again.dismissed_documents.is_empty());
    let real = Label {
        fingerprint: broken[0].1.clone(),
        rule: broken[0].0.clone(),
        verdict: Answer::Real,
        note: String::new(),
        by: None,
        at: None,
        from: Origin::Service,
    };
    store.label(PROJECT, &real).await.unwrap();
    let confirmed = check(&st, None).await;
    assert_eq!(confirmed.count, before.count);
    let of = |d: &Value| d["findings"].as_array().unwrap().clone();
    let all: Vec<Value> = confirmed.documents.iter().flat_map(of).collect();
    let said = |f: &&Value| f["decision"]["decision"] == "confirmed";
    assert_eq!(all.iter().filter(said).count(), 1);
    let page = get_project(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let page = page.unwrap().0;
    assert_eq!(page.repository.as_deref(), Some("acme/shop"));
    assert!(page.project["trace"]["mode"].is_string());
}

#[tokio::test]
async fn a_review_brings_what_the_branch_adds_and_is_kept() {
    let st = state().await;
    set_up(&st).await;
    let review = |head: &str, model| {
        let req = SpecGraphReviewRequest {
            base: "main".into(),
            head: head.into(),
            model,
            key: None,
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
    assert!(model.contains("no model provider"), "{model}");
}

#[tokio::test]
async fn the_folders_of_documents_are_found_and_proposed() {
    let registry = "[[systems]]\nslug = \"store\"\n";
    let main = [
        ("docs/README.md", README),
        ("gears/pay/docs/PRD.md", "# Pay\n"),
        ("web/docs/run.md", "# Run\n"),
        (".cypilot/config/artifacts.toml", registry),
    ];
    let st = with(Sources(BTreeMap::from([("main", files(&main))])), None).await;
    let page = get_project(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let page = page.unwrap().0;
    let found: Vec<_> = page.folders.iter().map(|f| (&*f.path, f.chosen)).collect();
    assert_eq!(
        found,
        [
            ("docs", true),
            ("gears/pay/docs", true),
            ("web/docs", false)
        ]
    );
    assert_eq!(
        page.proposed_scope,
        "--docs-root docs --name store gears/pay"
    );
}

#[tokio::test]
async fn settings_that_break_the_rules_are_refused() {
    let st = state().await;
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

/// A model that finds the page's size in what it is shown, and takes two of
/// them for a contradiction.
#[derive(Default)]
struct Scripted {
    asked: AtomicUsize,
    /// It never answers.
    hangs: bool,
    refuses: bool,
}

const SIZE: &str = "A page holds at most ";

fn sizes(prompt: &str) -> Vec<(u64, &str)> {
    let of = |l: &'_ str| -> Option<(u64, usize)> {
        let (n, text) = l.split_once("| ")?;
        text.starts_with(SIZE).then_some(())?;
        Some((n.trim().parse().ok()?, l.len() - text.len()))
    };
    let lines = prompt.lines();
    lines
        .filter_map(|l| of(l).map(|(n, at)| (n, &l[at..])))
        .collect()
}

fn said(request: &CompletionRequest) -> Value {
    if request.system.starts_with("You read software") {
        let facts = sizes(&request.prompt).into_iter().map(|(line, text)| {
            json!({
                "kind": "constraint", "subject": "Page", "aspect": "max size",
                "value": text[SIZE.len()..].trim_end_matches('.'), "status": "active",
                "line_start": line, "line_end": line, "quote": text,
            })
        });
        return json!({"facts": facts.collect::<Vec<_>>()});
    }
    if request.system.starts_with("You review two passages") {
        let passages = request.prompt.lines().filter(|l| l.starts_with("Passage "));
        let quotes: Vec<&str> = passages
            .filter_map(|l| l.find(SIZE).map(|at| l[at..].trim_end_matches('"')))
            .collect();
        return json!({
            "conflict": true, "quote_a": quotes[0], "quote_b": quotes[1],
            "explanation": "two sizes of one page", "confidence": "high",
        });
    }
    json!({"reconciled": "no", "quote": "", "explanation": "", "replacement": null})
}

#[async_trait]
impl ModelProviders for Scripted {
    async fn list_models(
        &self,
        _: &str,
        _: Option<&str>,
        _: &str,
    ) -> anyhow::Result<Vec<ModelInfo>> {
        Ok(Vec::new())
    }
    async fn available_keys(&self, _: &SecurityContext) -> Vec<KeyOption> {
        let key = |id: &str| KeyOption {
            id: id.into(),
            provider: "acme".into(),
            scope: "profile".into(),
            label: "key".into(),
            connection_id: None,
            model: Some("m-1".into()),
        };
        vec![key("one"), key("two")]
    }
    async fn complete_on(
        &self,
        ctx: &SecurityContext,
        request: &CompletionRequest,
        key: Option<&str>,
    ) -> Result<Completion, CompletionError> {
        assert_eq!((ctx.subject_id(), key), (who().subject_id(), Some("two")));
        self.asked.fetch_add(1, Ordering::Relaxed);
        if self.hangs {
            std::future::pending::<()>().await;
        }
        if self.refuses {
            let why = anyhow::anyhow!("acme 401 Unauthorized: no such key");
            return Err(CompletionError::Failed(why));
        }
        Ok(Completion {
            provider: "acme".into(),
            model: "m-1".into(),
            text: said(request).to_string(),
        })
    }
}

fn two_sizes() -> Sources {
    let of = |n: u32| format!("# Pages\n\n{SIZE}{n} items.\n");
    let docs = |a: u32, b: u32| {
        files(&[
            ("docs/PRD.md", &of(a)),
            ("docs/DESIGN.md", &of(b)),
            ("docs/notes.md", "# Notes\n\nNothing.\n"),
        ])
    };
    Sources(BTreeMap::from([
        ("main", docs(200, 500)),
        ("pr", docs(200, 700)),
    ]))
}

async fn start(st: &Arc<State>, job: &str, params: Value, key: Option<&str>) -> ApiResult<Value> {
    let req = SpecGraphRunRequest {
        job: job.into(),
        params: Some(params),
        key: key.map(str::to_owned),
    };
    let st = Extension(Arc::clone(st));
    let started = start_run(Extension(who()), st, HeaderMap::new(), project(), Json(req)).await;
    started.map(|run| run.0.run)
}

async fn ended(st: &Arc<State>, run: &Value) -> Value {
    let id = Uuid::parse_str(run["id"].as_str().unwrap()).unwrap();
    let store = st.store.as_ref().unwrap();
    let run = model_runs::get(store, PROJECT, id, Duration::from_mins(1)).await;
    run.unwrap().unwrap()
}

#[tokio::test]
async fn a_model_finds_contradictions_as_the_person_who_asked() {
    let model = Arc::new(Scripted::default());
    let st = with(two_sizes(), Some(Arc::clone(&model))).await;
    set_up(&st).await;
    let wrong = start(&st, "contradictions", json!({}), Some("three")).await;
    let wrong = format!("{:?}", wrong.unwrap_err());
    assert!(wrong.contains("not one you can use"), "{wrong}");

    // two at once: the second waits for its turn
    let facts = start(&st, "index", json!({}), Some("two")).await.unwrap();
    let judge = start(&st, "contradictions", json!({"cap": 5}), Some("two"));
    let judge = judge.await.unwrap();
    assert_eq!(
        (&facts["state"], &judge["state"]),
        (&json!("queued"), &json!("queued"))
    );
    assert_eq!(judge["model"], "acme/m-1");
    let facts = ended(&st, &facts).await;
    assert_eq!(facts["state"], "succeeded", "{facts}");
    assert_eq!(facts["result"]["facts"], 2);
    let judge = ended(&st, &judge).await;
    assert_eq!(judge["state"], "succeeded", "{judge}");
    assert_eq!(judge["revision"], "main");
    let result = &judge["result"];
    assert_eq!(
        (&result["confirmed"], &result["judged"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(result["embeddings"], false);
    assert!(judge["started"].as_str() >= facts["finished"].as_str());
    let stored = ids(&findings(&st, false).await.items);
    assert!(stored.iter().any(|(rule, _)| rule == "contradiction.value"));
    let now = check(&st, None).await;
    assert_eq!(now.judged.unwrap()["shown"], 1);

    // nothing is paid for twice
    let asked = model.asked.load(Ordering::Relaxed);
    let again = start(&st, "contradictions", json!({}), Some("two"))
        .await
        .unwrap();
    assert_eq!(ended(&st, &again).await["result"]["confirmed"], 1);
    assert_eq!(model.asked.load(Ordering::Relaxed), asked);

    let q = Query(RunListQuery {
        project_id: PROJECT.to_string(),
        job: Some("contradictions".into()),
        limit: None,
    });
    let runs = list_runs(Extension(who()), Extension(Arc::clone(&st)), q).await;
    assert_eq!(runs.unwrap().0.total, 2);
}

#[tokio::test]
async fn a_model_reviews_what_a_branch_brings() {
    let st = with(two_sizes(), Some(Arc::default())).await;
    set_up(&st).await;
    let req = SpecGraphReviewRequest {
        base: "main".into(),
        head: "pr".into(),
        model: Some(true),
        key: Some("two".into()),
    };
    let started = run_review(
        Extension(who()),
        Extension(Arc::clone(&st)),
        HeaderMap::new(),
        project(),
        Json(req),
    );
    let run = ended(&st, &started.await.unwrap().0.run).await;
    assert_eq!(run["state"], "succeeded", "{run}");
    let review = &run["result"];
    assert_eq!(
        (&review["base"], &review["head"]),
        (&json!("main"), &json!("pr"))
    );
    assert_eq!(review["threads"][0]["rule"], "contradiction.value");
    assert_eq!(review["threads"][0]["path"], "docs/DESIGN.md");
    let list = list_reviews(Extension(who()), Extension(Arc::clone(&st)), project()).await;
    let list = list.unwrap().0;
    assert_eq!((list.total, &list.items[0]["kind"]), (1, &json!("model")));
    assert_eq!(list.items[0]["run"]["result"], *review);
    // a review is a branch's own: the graph has nothing of it
    assert_eq!(findings(&st, false).await.total, 0);
}

#[tokio::test]
async fn a_run_stops_when_asked_and_says_why_it_failed() {
    let hangs = Scripted {
        hangs: true,
        ..Scripted::default()
    };
    let st = with(two_sizes(), Some(Arc::new(hangs))).await;
    set_up(&st).await;
    let going = start(&st, "prepare", json!({}), Some("two")).await.unwrap();
    let waits = start(&st, "prepare", json!({}), Some("two")).await.unwrap();
    let index = start(&st, "index", json!({"facts": false}), None).await;
    let index = format!("{:?}", index.unwrap_err());
    assert!(index.contains("MODEL_RUN_GOING"), "{index}");
    for run in [&waits, &going] {
        let on = Path(run["id"].as_str().unwrap().to_owned());
        let st = Extension(Arc::clone(&st));
        let run = cancel_run(Extension(who()), st, on, project()).await;
        assert_eq!(run.unwrap().0.run["state"], "cancelled");
    }

    let refuses = Scripted {
        refuses: true,
        ..Scripted::default()
    };
    let st = with(two_sizes(), Some(Arc::new(refuses))).await;
    set_up(&st).await;
    let run = start(&st, "prepare", json!({}), Some("two")).await.unwrap();
    let run = ended(&st, &run).await;
    assert_eq!(run["state"], "failed");
    assert!(run["error"].as_str().unwrap().contains("401"), "{run}");
}
