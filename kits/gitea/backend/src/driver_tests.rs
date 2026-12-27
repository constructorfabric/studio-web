//! The Gitea driver against a fake Gitea (axum), and -- `#[ignore]`d -- against
//! the local stand's real one (`scripts/glasshouse/local-cluster.sh gitea up`).

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, Uri};
use serde_json::{Value, json};

use super::GiteaDriver;
use studio_kit_ports::connectors::{ConnectionAuth, ProviderDriver};
use studio_kit_ports::git_host::GitHostDriver;

/// One request the fake saw.
#[derive(Clone, Debug)]
struct Call {
    method: Method,
    path: String,
    query: String,
    authorization: Option<String>,
    body: Value,
}

/// A fake's answer: status, headers and body; `None` is a 404.
type Reply = Option<(u16, Vec<(&'static str, String)>, String)>;

type Answer = Box<dyn Fn(&Call) -> Reply + Send + Sync>;

struct Fake {
    calls: Mutex<Vec<Call>>,
    answer: Answer,
}

async fn serve(
    State(fake): State<Arc<Fake>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response<Body> {
    let call = Call {
        method,
        path: uri.path().to_owned(),
        query: uri.query().unwrap_or_default().to_owned(),
        authorization: headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    };
    fake.calls.lock().unwrap().push(call.clone());
    let (status, headers, body) = (fake.answer)(&call).unwrap_or((
        404,
        Vec::new(),
        json!({ "message": "not found" }).to_string(),
    ));
    let mut res = Response::builder()
        .status(status)
        .header("content-type", "application/json");
    for (k, v) in headers {
        res = res.header(k, v);
    }
    res.body(Body::from(body)).unwrap()
}

/// A fake Gitea answering with `answer`; its address and what it saw.
async fn fake(answer: impl Fn(&Call) -> Reply + Send + Sync + 'static) -> (String, Arc<Fake>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Fake {
        calls: Mutex::new(Vec::new()),
        answer: Box::new(answer),
    });
    let app = Router::new().fallback(serve).with_state(Arc::clone(&state));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, state)
}

fn ok(v: Value) -> Reply {
    Some((200, Vec::new(), v.to_string()))
}

fn driver() -> GiteaDriver {
    GiteaDriver::new(reqwest::Client::new())
}

/// The kit brings Gitea's mark (ADR-0079): the core keys no glyph by `gitea`.
#[test]
fn gitea_brings_its_mark() {
    let icon = driver().icon().expect("Gitea without a mark");
    assert!(
        icon.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
        "{icon}"
    );
    assert!(icon.ends_with("</svg>"), "{icon}");
}

fn auth(base: &str) -> ConnectionAuth {
    ConnectionAuth {
        base_url: base.to_owned(),
        token: "gt-test".into(),
    }
}

fn calls(fake: &Fake) -> Vec<Call> {
    fake.calls.lock().unwrap().clone()
}

#[tokio::test]
async fn the_token_goes_in_the_token_header_and_the_identity_comes_from_user() {
    let (base, seen) = fake(|c| match c.path.as_str() {
        "/api/v1/user" => ok(json!({ "id": 1, "login": "ada", "full_name": "Ada L",
                                     "avatar_url": "http://g/avatars/1" })),
        _ => None,
    })
    .await;
    let id = driver().test(&auth(&base)).await.unwrap();
    assert_eq!(id.account, "ada");
    assert_eq!(id.display_name.as_deref(), Some("Ada L"));
    assert_eq!(id.avatar_url.as_deref(), Some("http://g/avatars/1"));
    assert_eq!(
        calls(&seen)[0].authorization.as_deref(),
        Some("token gt-test")
    );

    // An address typed with the API's suffix reaches the same API.
    let id = driver()
        .test(&auth(&format!("{base}/api/v1/")))
        .await
        .unwrap();
    assert_eq!(id.account, "ada");
}

#[tokio::test]
async fn a_refused_token_says_gitea_and_the_scopes_it_needs() {
    let (base, _) = fake(|_| {
        Some((
            401,
            Vec::new(),
            json!({ "message": "invalid username, password or token" }).to_string(),
        ))
    })
    .await;
    let err = driver().test(&auth(&base)).await.unwrap_err().to_string();
    assert!(err.starts_with("Gitea 401"), "{err}");
    assert!(err.contains("invalid username, password or token"), "{err}");
    assert!(err.contains("write:repository"), "{err}");
}

#[tokio::test]
async fn repositories_are_searched_and_cloned_from_the_connections_own_address() {
    let (base, seen) = fake(|c| match c.path.as_str() {
        "/api/v1/repos/search" => ok(json!({ "ok": true, "data": [
            { "id": 7, "name": "learn", "full_name": "glasshouse/learn",
              "default_branch": "main", "private": true, "description": "",
              // What Gitea's ROOT_URL says: the browser's address, not ours.
              "clone_url": "http://127.0.0.1:3300/glasshouse/learn.git" },
            { "id": 8, "name": "docs", "full_name": "ada/docs",
              "default_branch": "trunk", "private": false, "description": "notes" }
        ]})),
        _ => None,
    })
    .await;
    let repos = driver()
        .list_repositories(&auth(&base), Some("le arn"), 500)
        .await
        .unwrap();
    assert_eq!(repos.len(), 2);
    assert_eq!(repos[0].full_path, "glasshouse/learn");
    assert_eq!(repos[0].id, "7");
    assert_eq!(repos[0].clone_url, format!("{base}/glasshouse/learn.git"));
    assert_eq!(repos[0].default_branch.as_deref(), Some("main"));
    assert_eq!(repos[0].visibility.as_deref(), Some("private"));
    assert_eq!(repos[0].description, None);
    assert_eq!(repos[1].visibility.as_deref(), Some("public"));
    assert_eq!(repos[1].default_branch.as_deref(), Some("trunk"));
    let q = &calls(&seen)[0].query;
    assert!(q.contains("q=le%20arn"), "{q}");
    assert!(
        q.contains("limit=50"),
        "a page is capped at Gitea's 50: {q}"
    );
}

#[tokio::test]
async fn the_tree_is_read_page_by_page_at_the_default_branch() {
    let (base, seen) = fake(|c| match (c.path.as_str(), c.query.as_str()) {
        ("/api/v1/repos/glasshouse/learn", _) => {
            ok(json!({ "id": 7, "name": "learn", "full_name": "glasshouse/learn", "default_branch": "trunk" }))
        }
        ("/api/v1/repos/glasshouse/learn/git/trees/trunk", q) if q.ends_with("&page=1") => {
            ok(json!({ "sha": "t", "truncated": true, "total_count": 3, "tree": [
                { "path": "docs", "type": "tree", "sha": "d1" },
                { "path": "docs/prd.md", "type": "blob", "sha": "b1", "size": 12 }
            ]}))
        }
        ("/api/v1/repos/glasshouse/learn/git/trees/trunk", q) if q.ends_with("&page=2") => {
            ok(json!({ "sha": "t", "truncated": false, "total_count": 3, "tree": [
                { "path": "README.md", "type": "blob", "sha": "b2", "size": 5 },
                { "path": "vendor", "type": "commit", "sha": "s1" }
            ]}))
        }
        _ => None,
    })
    .await;
    let listing = driver()
        .list_files(&auth(&base), "glasshouse/learn", None)
        .await
        .unwrap();
    assert!(!listing.truncated);
    let paths: Vec<_> = listing
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.is_dir))
        .collect();
    assert_eq!(
        paths,
        vec![("docs", true), ("docs/prd.md", false), ("README.md", false)],
        "a submodule is no file of this repository"
    );
    assert_eq!(listing.files[1].size, Some(12));
    assert_eq!(listing.files[1].sha, "b1");
    assert!(
        calls(&seen)
            .iter()
            .all(|c| c.query.is_empty() || c.query.contains("recursive=true"))
    );

    let tree = driver()
        .repo_tree(&auth(&base), "glasshouse/learn", Some("trunk"))
        .await
        .unwrap();
    assert_eq!(tree.git_ref, "trunk");
    assert_eq!(tree.entries.len(), 3);
}

#[tokio::test]
async fn an_empty_repository_has_no_files_rather_than_an_error() {
    let (base, _) = fake(|c| match c.path.as_str() {
        "/api/v1/repos/glasshouse/new" => {
            ok(json!({ "id": 9, "name": "new", "full_name": "glasshouse/new", "default_branch": "main", "empty": true }))
        }
        "/api/v1/repos/glasshouse/new/git/trees/main" => Some((
            400,
            Vec::new(),
            json!({ "message": "sha not found [main]" }).to_string(),
        )),
        "/api/v1/repos/glasshouse/new/branches" => Some((200, Vec::new(), "null".into())),
        _ => None,
    })
    .await;
    let d = driver();
    let listing = d
        .list_files(&auth(&base), "glasshouse/new", None)
        .await
        .unwrap();
    assert!(listing.files.is_empty() && !listing.truncated);
    assert!(
        d.branches_with_prefix(&auth(&base), "glasshouse/new", "")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_file_is_read_raw_at_a_ref_with_its_blob_from_the_etag() {
    let (base, seen) = fake(|c| match c.path.as_str() {
        "/api/v1/repos/glasshouse/learn/raw/docs/my%20prd.md" => Some((
            200,
            vec![("etag", "\"b1\"".to_owned())],
            "# PRD\n".to_owned(),
        )),
        _ => None,
    })
    .await;
    let d = driver();
    let file = d
        .read_file(
            &auth(&base),
            "glasshouse/learn",
            "/docs/my prd.md",
            Some("v1.0"),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(file.text, "# PRD\n");
    assert_eq!(file.sha.as_deref(), Some("b1"));
    assert_eq!(calls(&seen)[0].query, "ref=v1.0");
    assert!(
        d.read_file(&auth(&base), "glasshouse/learn", "nope.md", None)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        d.read_file(&auth(&base), "glasshouse/learn", "../etc/passwd", None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn branches_answer_their_heads_and_a_missing_one_is_none() {
    let (base, _) = fake(|c| match (c.path.as_str(), c.query.as_str()) {
        ("/api/v1/repos/glasshouse/learn/branches/vendor", _) => {
            ok(json!({ "name": "vendor", "commit": { "id": "abc" } }))
        }
        ("/api/v1/repos/glasshouse/learn/branches", q) if q.starts_with("page=1&") => ok(json!([
            { "name": "main", "commit": { "id": "m1" } },
            { "name": "product/learn", "commit": { "id": "p1" } }
        ])),
        ("/api/v1/repos/glasshouse/learn/tags", _) => {
            ok(json!([{ "name": "v1" }, { "name": "v2" }]))
        }
        _ => None,
    })
    .await;
    let d = driver();
    let a = auth(&base);
    assert_eq!(
        d.branch_head(&a, "glasshouse/learn", "vendor")
            .await
            .unwrap()
            .as_deref(),
        Some("abc")
    );
    assert_eq!(
        d.branch_head(&a, "glasshouse/learn", "gone").await.unwrap(),
        None
    );
    assert_eq!(
        d.branches_with_prefix(&a, "glasshouse/learn", "product/")
            .await
            .unwrap(),
        vec![("product/learn".to_owned(), "p1".to_owned())]
    );
    assert_eq!(
        d.branches_with_prefix(&a, "glasshouse/learn", "")
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        d.list_tags(&a, "glasshouse/learn", 1, 100).await.unwrap(),
        vec!["v1", "v2"]
    );
}

#[tokio::test]
async fn an_empty_repository_is_made_in_the_organization_and_a_first_one_on_the_account() {
    let (base, seen) = fake(|c| match (c.method.as_str(), c.path.as_str()) {
        ("POST", "/api/v1/orgs/glasshouse/repos") => Some((
            201,
            Vec::new(),
            json!({ "id": 1, "name": "learn", "full_name": "glasshouse/learn",
                    "default_branch": "main", "empty": true,
                    "html_url": "http://127.0.0.1:3300/glasshouse/learn" })
            .to_string(),
        )),
        ("POST", "/api/v1/user/repos") => Some((
            201,
            Vec::new(),
            json!({ "id": 2, "name": "scratch", "full_name": "ada/scratch", "default_branch": "main" })
                .to_string(),
        )),
        _ => None,
    })
    .await;
    let d = driver();
    let a = auth(&base);
    let made = d
        .create_empty_repository(&a, Some("glasshouse"), true, "learn", true)
        .await
        .unwrap();
    assert_eq!(made.full_name, "glasshouse/learn");
    assert_eq!(made.default_branch, "main");
    let first = d
        .create_repository(&a, None, false, "scratch", false)
        .await
        .unwrap();
    assert_eq!(first.html_url, format!("{base}/ada/scratch"));
    let seen = calls(&seen);
    assert_eq!(seen[0].body["auto_init"], json!(false));
    assert_eq!(seen[0].body["private"], json!(true));
    assert_eq!(seen[0].body["name"], json!("learn"));
    assert_eq!(seen[1].body["auto_init"], json!(true));
    assert_eq!(seen[1].body["default_branch"], json!("main"));
    assert!(
        d.create_empty_repository(&a, Some("glasshouse"), true, "a/b", true)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_repository_that_exists_is_gitea_s_conflict() {
    let (base, _) = fake(|_| {
        Some((
            409,
            Vec::new(),
            json!({ "message": "repository already exists [owner: glasshouse, repo: learn]" })
                .to_string(),
        ))
    })
    .await;
    let err = driver()
        .create_empty_repository(&auth(&base), Some("glasshouse"), true, "learn", true)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("Gitea 409"), "{err}");
    assert!(err.contains("already exists"), "{err}");
}

#[tokio::test]
async fn review_host_checks_revision_and_protection() {
    use studio_kit_ports::pull::ReviewHost;
    let (base, seen) = fake(|c| match c.path.as_str() {
        "/api/v1/repos/org/demo/pulls/4/merge" => Some((
            403,
            vec![],
            json!({"message":"approval required"}).to_string(),
        )),
        "/api/v1/repos/org/demo/pulls/4/reviews" => ok(json!({})),
        "/api/v1/repos/org/demo/issues/4/comments" => ok(json!({})),
        _ => ok(json!([{"context":"build","state":"success"}])),
    })
    .await;
    let d = driver();
    let a = auth(&base);
    let sha = "c".repeat(40);
    assert_eq!(
        d.commit_statuses(&a, "org/demo", &sha).await.unwrap()[0]["state"],
        "success"
    );
    d.submit_review(&a, "org/demo", 4, &sha, "approve", "")
        .await
        .unwrap();
    d.comment(&a, "org/demo", 4, "ready").await.unwrap();
    assert!(
        d.merge(&a, "org/demo", 4, &sha, "merge")
            .await
            .unwrap_err()
            .to_string()
            .contains("approval required")
    );
    assert_eq!(calls(&seen)[1].body["event"], "APPROVED");
    assert_eq!(calls(&seen)[3].body["head_commit_id"], sha);
    assert_eq!(calls(&seen)[3].body["force_merge"], false);
}
#[tokio::test]
async fn syncs_items_files_and_reviews() {
    let (base,seen)=fake(|c|{
if c.query.contains("page=2"){return ok(json!([]))}
if c.path.ends_with("/files"){return ok(json!([{"filename":"README.md"}]))}
if c.path.ends_with("/comments"){return ok(json!([{"id":1,"body":"note"}]))}
if c.path.ends_with("/reviews"){return ok(json!([{"id":1,"state":"APPROVED"}]))}
ok(json!([{"id":7,"number":4,"title":"work","state":"closed","merged":true,"updated_at":"2026-01-01T00:00:00Z","head":{"ref":"topic","sha":"abc"},"requested_reviewers":[{"login":"reader"}]}]))
}).await;
    let d = driver();
    let a = auth(&base);
    let repo = "org/demo";
    let p = d
        .list_pull_requests(&a, repo, Some("2026-01-01T00:00:00Z"), 1, 150)
        .await
        .unwrap();
    assert_eq!(p[0].state, "merged");
    assert_eq!(p[0].requested_reviewers, ["reader"]);
    assert!(calls(&seen)[0].query.contains("limit=100"));
    assert!(
        d.list_pull_requests(&a, repo, Some("2026-01-02T00:00:00Z"), 1, 50)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        d.list_issues(&a, repo, None, 1, 50).await.unwrap()[0].number,
        4
    );
    assert_eq!(
        d.pull_request_files(&a, repo, 4).await.unwrap(),
        ["README.md"]
    );
    let notes = d.list_item_comments(&a, repo, None, true, 4).await.unwrap();
    assert_eq!(notes.len(), 2);
    assert_ne!(notes[0].id, notes[1].id);
}
#[tokio::test]
async fn shares_once_and_creates_an_issue() {
    let (base,seen)=fake(|c|{
if c.method==Method::POST{return ok(json!({"number":5}))}
ok(json!([{"id":7,"number":4,"title":"work","state":"open","head":{"ref":"topic","repo":{"full_name":"org/demo"}},"base":{"ref":"main"}}]))
}).await;
    let d = driver();
    let a = auth(&base);
    assert!(d.supports_pull_requests());
    assert!(
        !d.open_pull_request(&a, "org/demo", "topic", "main", "work", None)
            .await
            .unwrap()
            .created
    );
    assert_eq!(
        d.create_issue(&a, "org/demo", "bug", "details", &[])
            .await
            .unwrap()
            .number,
        5
    );
    assert_eq!(calls(&seen).len(), 2);
}

/* ── The CI half: Gitea Actions (ADR-0090), on Gitea 28.4's replies ── */

/// A recorded Gitea 28.4 reply (`testdata/`).
fn recorded(name: &str) -> String {
    match name {
        "actions_runs" => include_str!("testdata/actions_runs.json"),
        "actions_run_jobs" => include_str!("testdata/actions_run_jobs.json"),
        "actions_artifacts" => include_str!("testdata/actions_artifacts.json"),
        "dispatch_run_details" => include_str!("testdata/dispatch_run_details.json"),
        "contents_file" => include_str!("testdata/contents_file.json"),
        "file_write" => include_str!("testdata/file_write.json"),
        "job_501.log" => include_str!("testdata/job_501.log"),
        other => panic!("no recorded reply {other}"),
    }
    .to_owned()
}

fn replay(name: &str) -> Reply {
    Some((200, Vec::new(), recorded(name)))
}

#[tokio::test]
async fn runs_are_read_repository_wide_in_gitea_s_pages_and_name_their_workflow_file() {
    let (base, seen) = fake(|c| match c.path.as_str() {
        "/api/v1/repos/acme/storefront/actions/runs" => replay("actions_runs"),
        _ => None,
    })
    .await;
    let d = driver();
    let a = auth(&base);
    // A workflow's id is its file name in Gitea: none is listed (the core
    // contract's default `list_workflows`, held by the core's test of
    // `KitGitHost`), so the sync reads runs repository-wide.

    let runs = d
        .list_workflow_runs(&a, "acme/storefront", None, 2, 100)
        .await
        .unwrap();
    let seen = calls(&seen);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].query, "page=2&limit=50", "Gitea's most per page");
    assert_eq!(seen[0].authorization.as_deref(), Some("token gt-test"));

    assert_eq!(runs.len(), 2);
    let done = &runs[0];
    assert_eq!(done.id, 42);
    assert_eq!(done.workflow, "build.yml");
    assert_eq!(done.workflow_path.as_deref(), Some("build.yml"));
    assert_eq!(done.title.as_deref(), Some("Add the checkout page"));
    assert_eq!(done.event.as_deref(), Some("push"));
    assert_eq!(done.branch.as_deref(), Some("main"));
    assert_eq!(done.sha, "4b825dc642cb6eb9a060e54bf8d69288fbee4904");
    assert_eq!(done.status.as_deref(), Some("completed"));
    assert_eq!(done.conclusion.as_deref(), Some("failure"));
    assert_eq!(done.actor.as_deref(), Some("acme-studio"));
    assert_eq!(
        done.url.as_deref(),
        Some("http://gitea.acme.test/acme/storefront/actions/runs/7")
    );
    assert_eq!(done.run_number, Some(7));
    assert_eq!(done.attempt, Some(1));
    assert_eq!(done.started_at.as_deref(), Some("2026-12-16T09:00:05Z"));

    // Queued: no conclusion yet, and Gitea's zero time is no time.
    let queued = &runs[1];
    assert_eq!(queued.workflow, "studio-build-web.yml");
    assert_eq!(queued.branch.as_deref(), Some("feature/cart"));
    assert_eq!(queued.conclusion, None);
    assert_eq!(queued.attempt, None);
    assert_eq!(queued.started_at, None);
    assert_eq!(queued.actor, None);

    // A numeric workflow asked anyway reads the same, repository-wide.
    let again = d
        .list_workflow_runs(&a, "acme/storefront", Some(7), 1, 20)
        .await
        .unwrap();
    assert_eq!(again.len(), 2);
}

#[tokio::test]
async fn a_run_s_jobs_name_the_first_step_that_failed_and_a_job_s_log_is_its_text() {
    let (base, seen) = fake(|c| match c.path.as_str() {
        "/api/v1/repos/acme/storefront/actions/runs/42/jobs" => replay("actions_run_jobs"),
        "/api/v1/repos/acme/storefront/actions/jobs/501/logs" => replay("job_501.log"),
        _ => None,
    })
    .await;
    let d = driver();
    let a = auth(&base);
    let jobs = d
        .list_workflow_jobs(&a, "acme/storefront", 42)
        .await
        .unwrap();
    assert_eq!(calls(&seen)[0].query, "page=1&limit=50");
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].id, 501);
    assert_eq!(jobs[0].name, "test");
    assert_eq!(jobs[0].conclusion.as_deref(), Some("failure"));
    assert_eq!(jobs[0].failed_step.as_deref(), Some("Run tests"));
    assert_eq!(
        jobs[0].url.as_deref(),
        Some("http://gitea.acme.test/acme/storefront/actions/runs/7/jobs/501")
    );
    assert_eq!(jobs[1].conclusion.as_deref(), Some("skipped"));
    assert_eq!(jobs[1].failed_step, None);
    assert_eq!(jobs[1].started_at, None);

    let log = d
        .workflow_job_log(&a, "acme/storefront", 501)
        .await
        .unwrap();
    assert!(log.contains("FAIL src/cart.test.ts"), "{log}");

    // A job Gitea does not have is an error in Gitea's words, not an empty log.
    let err = d
        .workflow_job_log(&a, "acme/storefront", 999)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("Gitea 404"), "{err}");
}

#[tokio::test]
async fn artifacts_are_all_on_page_one_and_carry_their_run_and_commit() {
    let (base, seen) = fake(|c| match c.path.as_str() {
        "/api/v1/repos/acme/storefront/actions/artifacts" => replay("actions_artifacts"),
        _ => None,
    })
    .await;
    let d = driver();
    let a = auth(&base);
    let artifacts = d
        .list_build_artifacts(&a, "acme/storefront", 1, 100)
        .await
        .unwrap();
    assert_eq!(artifacts.len(), 2);
    let build = &artifacts[0];
    assert_eq!(build.id, 9);
    assert_eq!(build.name, "studio-build");
    assert_eq!(build.size_in_bytes, Some(1532));
    assert!(!build.expired);
    assert_eq!(build.run_id, Some(42));
    assert_eq!(
        build.sha.as_deref(),
        Some("4b825dc642cb6eb9a060e54bf8d69288fbee4904")
    );
    assert_eq!(build.branch, None, "Gitea's artifact names no branch");
    assert_eq!(build.expires_at.as_deref(), Some("2027-03-16T09:04:00Z"));
    assert!(artifacts[1].expired);

    // Gitea's list has no pages: page 2 is empty, and not asked for.
    assert!(
        d.list_build_artifacts(&a, "acme/storefront", 2, 100)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(calls(&seen).len(), 1);
}

#[tokio::test]
async fn an_artifact_has_no_browser_link_and_studio_follows_gitea_s_redirect_itself() {
    use studio_kit_ports::git_host::{DownloadNeedsProxy, DownloadTarget};

    // Somebody else's storage: fetched without the token.
    let (elsewhere, elsewhere_seen) = fake(|c| match c.path.as_str() {
        "/blob/5.zip" => Some((200, Vec::new(), "zip-5".into())),
        _ => None,
    })
    .await;
    let foreign = format!("{elsewhere}/blob/5.zip?sig=s2");
    let (base, seen) = fake(move |c| match c.path.as_str() {
        // Gitea's own signed address, on its own host.
        "/api/v1/repos/acme/storefront/actions/artifacts/9/zip" => Some((
            302,
            vec![(
                "location",
                "/api/v1/repos/acme/storefront/actions/artifacts/9/zip/raw?sig=s1".to_owned(),
            )],
            String::new(),
        )),
        "/api/v1/repos/acme/storefront/actions/artifacts/9/zip/raw" => {
            Some((200, Vec::new(), "zip-9".into()))
        }
        "/api/v1/repos/acme/storefront/actions/artifacts/5/zip" => {
            Some((302, vec![("location", foreign.clone())], String::new()))
        }
        _ => None,
    })
    .await;
    let d = driver();
    let a = auth(&base);

    let err = d
        .download_link(&a, "acme/storefront", DownloadTarget::BuildArtifact(9))
        .await
        .unwrap_err();
    assert!(err.downcast_ref::<DownloadNeedsProxy>().is_some(), "{err}");

    let body = d
        .download(&a, "acme/storefront", DownloadTarget::BuildArtifact(9))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(body, "zip-9");
    let own = calls(&seen);
    assert_eq!(own.len(), 2);
    assert_eq!(own[1].query, "sig=s1");
    assert_eq!(
        own[1].authorization.as_deref(),
        Some("token gt-test"),
        "Gitea's own address gets the token again"
    );

    let body = d
        .download(&a, "acme/storefront", DownloadTarget::BuildArtifact(5))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(body, "zip-5");
    let away = calls(&elsewhere_seen);
    assert_eq!(away.len(), 1);
    assert_eq!(away[0].authorization, None, "no token leaves Gitea's host");

    assert!(
        d.download(&a, "acme/storefront", DownloadTarget::ReleaseAsset(1))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_file_is_created_with_post_and_replaced_with_put_naming_the_blob_it_replaces() {
    let (base, seen) = fake(|c| {
        let path = c.path.as_str();
        let new_file = "/api/v1/repos/acme/storefront/contents/.gitea/workflows/new.yml";
        let old_file =
            "/api/v1/repos/acme/storefront/contents/.gitea/workflows/studio-build-web.yml";
        match (c.method.as_str(), path) {
            ("GET", p) if p == new_file => None,
            ("POST", p) if p == new_file => Some((201, Vec::new(), recorded("file_write"))),
            ("GET", p) if p == old_file => replay("contents_file"),
            ("PUT", p) if p == old_file => replay("file_write"),
            _ => None,
        }
    })
    .await;
    let d = driver();
    let a = auth(&base);

    let created = d
        .put_file(
            &a,
            "acme/storefront",
            None,
            ".gitea/workflows/new.yml",
            "name: studio-build\n",
            "Studio: the build workflow",
        )
        .await
        .unwrap();
    assert!(!created.updated);
    assert_eq!(created.path, ".gitea/workflows/new.yml");
    assert_eq!(created.sha, "f00dfeedf00dfeedf00dfeedf00dfeedf00dfeed");
    assert_eq!(
        created.commit.as_deref(),
        Some("c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00")
    );
    let first = calls(&seen);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].query, "", "no branch named: the default");
    assert_eq!(first[1].method, "POST");
    assert_eq!(first[1].body["content"], "bmFtZTogc3R1ZGlvLWJ1aWxkCg==");
    assert_eq!(first[1].body["message"], "Studio: the build workflow");
    assert!(first[1].body.get("sha").is_none());
    assert!(first[1].body.get("branch").is_none());

    let replaced = d
        .put_file(
            &a,
            "acme/storefront",
            Some("main"),
            "/.gitea/workflows/studio-build-web.yml",
            "name: studio-build\n",
            "Studio: the build workflow",
        )
        .await
        .unwrap();
    assert!(replaced.updated);
    assert_eq!(replaced.branch.as_deref(), Some("main"));
    assert_eq!(replaced.path, ".gitea/workflows/studio-build-web.yml");
    let all = calls(&seen);
    assert_eq!(all[2].query, "ref=main");
    assert_eq!(all[3].method, "PUT");
    assert_eq!(
        all[3].body["sha"],
        "a3c1f0e2b4d6c8e0f2a4b6c8d0e2f4a6b8c0d2e4"
    );
    assert_eq!(all[3].body["branch"], "main");

    // No way out of the repository.
    assert!(
        d.put_file(&a, "acme/storefront", None, "../x", "", "m")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_workflow_is_started_by_its_file_name_on_a_ref() {
    let (base, seen) = fake(|c| match (c.method.as_str(), c.path.as_str()) {
        (
            "POST",
            "/api/v1/repos/acme/storefront/actions/workflows/studio-build-web.yml/dispatches",
        ) => replay("dispatch_run_details"),
        ("POST", "/api/v1/repos/acme/locked/actions/workflows/build.yml/dispatches") => Some((
            403,
            Vec::new(),
            json!({ "message": "token does not have at least one of required scope(s)" })
                .to_string(),
        )),
        _ => None,
    })
    .await;
    let d = driver();
    let a = auth(&base);
    d.dispatch_workflow(
        &a,
        "acme/storefront",
        "studio-build-web.yml",
        "feature/cart",
    )
    .await
    .unwrap();
    let seen = calls(&seen);
    assert_eq!(seen[0].query, "return_run_details=true");
    assert_eq!(seen[0].body, json!({ "ref": "feature/cart" }));

    let err = d
        .dispatch_workflow(&a, "acme/locked", "build.yml", "main")
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("Gitea 403"), "{err}");
    assert!(err.contains("write:repository"), "{err}");

    // A path is not a Gitea workflow id.
    assert!(
        d.dispatch_workflow(&a, "acme/storefront", ".gitea/workflows/build.yml", "main")
            .await
            .is_err()
    );
}

#[test]
fn a_clone_is_on_the_connections_address_with_the_token_as_password() {
    let d = driver();
    assert_eq!(
        d.clone_url("http://glasshouse-gitea:3000/api/v1/", "glasshouse/learn")
            .unwrap(),
        "http://glasshouse-gitea:3000/glasshouse/learn.git"
    );
    assert_eq!(
        d.clone_url("https://git.corp/gitea", "/acme/app.git")
            .unwrap(),
        "https://git.corp/gitea/acme/app.git"
    );
    assert!(d.clone_url("https://git.corp", "acme").is_err());
    assert!(d.clone_url("https://git.corp", "a/b/c").is_err());
    assert_eq!(d.clone_credentials("t0k"), ("oauth2", "t0k"));
}

/* ── The local stand's real Gitea ── */

/// `GITEA_URL`/`GITEA_TOKEN` from the environment, else the stand's
/// `~/.glasshouse-local/gitea.env` (with the host's address).
fn stand_gitea() -> Option<(String, String)> {
    let from_env = std::env::var("GITEA_URL")
        .ok()
        .zip(std::env::var("GITEA_TOKEN").ok());
    if from_env.is_some() {
        return from_env;
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()?;
    let text =
        std::fs::read_to_string(std::path::Path::new(&home).join(".glasshouse-local/gitea.env"))
            .ok()?;
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(str::to_owned)
    };
    Some((get("GITEA_HOST_URL")?, get("GITEA_TOKEN")?))
}

/// Against the stand's Gitea: `bash scripts/glasshouse/local-cluster.sh
/// gitea up`, then `cargo test -p gitea-kit -- --ignored`.
/// Makes two repositories in the organization `glasshouse` and deletes them.
#[tokio::test]
#[ignore = "needs the local stand's Gitea (local-cluster.sh gitea up)"]
async fn the_stand_gitea_answers_every_call_a_source_and_a_snapshot_make() {
    let (base, token) =
        stand_gitea().expect("no GITEA_URL/GITEA_TOKEN and no ~/.glasshouse-local/gitea.env");
    let a = ConnectionAuth {
        base_url: base.clone(),
        token: token.clone(),
    };
    let d = driver();
    let who = d.test(&a).await.unwrap();
    assert!(!who.account.is_empty());

    let suffix = std::process::id();
    let empty = format!("driver-empty-{suffix}");
    let first = format!("driver-first-{suffix}");
    let made = d
        .create_empty_repository(&a, Some("glasshouse"), true, &empty, true)
        .await
        .unwrap();
    assert_eq!(made.full_name, format!("glasshouse/{empty}"));
    let full = format!("glasshouse/{first}");
    d.create_repository(&a, Some("glasshouse"), true, &first, true)
        .await
        .unwrap();

    let found = d.list_repositories(&a, Some(&first), 10).await.unwrap();
    assert!(
        found.iter().any(|r| r.full_path == full),
        "search finds the new repository"
    );
    assert!(
        d.list_files(&a, &made.full_name, None)
            .await
            .unwrap()
            .files
            .is_empty()
    );
    let files = d.list_files(&a, &full, None).await.unwrap();
    assert!(
        files.files.iter().any(|f| f.path == "README.md"),
        "{:?}",
        files.files
    );
    let readme = d
        .read_file(&a, &full, "README.md", Some("main"))
        .await
        .unwrap()
        .unwrap();
    assert!(readme.text.contains(&first));
    assert!(readme.sha.is_some());
    let head = d.branch_head(&a, &full, "main").await.unwrap();
    assert!(head.is_some());
    assert_eq!(d.default_branch(&a, &full).await.unwrap(), "main");

    // git over http with the token as the password, as a sync and a
    // snapshot clone.
    let url = d.clone_url(&base, &full).unwrap();
    let (user, password) = d.clone_credentials(&token);
    let out = std::process::Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("STUDIO_GIT_TOKEN", password)
        .args(["-c", "credential.helper="])
        .arg("-c")
        .arg(format!(
            "credential.helper=!f() {{ echo username={user}; echo password=$STUDIO_GIT_TOKEN; }}; f"
        ))
        .args(["ls-remote", &url, "refs/heads/main"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).starts_with(head.as_deref().unwrap()));

    let http = reqwest::Client::new();
    for name in [&empty, &first] {
        http.delete(format!(
            "{}/api/v1/repos/glasshouse/{name}",
            super::instance_root(&base)
        ))
        .header("Authorization", format!("token {token}"))
        .send()
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn ci_run_requires_the_blob_recorded_by_studio() {
    use studio_kit_ports::ci::{CiHost, Proposal, Run};
    let (base,_)=fake(|c|match c.path.as_str(){
 "/api/v1/repos/acme/shop/actions/runs/12"=>ok(json!({"id":12,"path":"build.yml@refs/heads/main","head_sha":"abc","event":"workflow_dispatch","status":"completed","conclusion":"success"})),
 "/api/v1/repos/acme/shop/contents/.gitea/workflows/build.yml"=>ok(json!({"type":"file","encoding":"base64","sha":"recorded","content":"YWJj"})),
 _=>None
 }).await;
    let mut run = Run {
        proposal: Proposal {
            repo: "acme/shop".into(),
            product: "shop".into(),
            path: ".gitea/workflows/build.yml".into(),
            blob: "recorded".into(),
            runner_prefix: None,
        },
        id: 12,
        sha: "abc".into(),
        build: "build".into(),
        tenant: uuid::Uuid::nil(),
        connection: uuid::Uuid::nil(),
    };
    let d = driver();
    assert_eq!(d.verified(&auth(&base), &run).await.unwrap(), Some(true));
    run.proposal.blob = "different".into();
    assert!(d.verified(&auth(&base), &run).await.is_err());
}

/// A Gitea is the installation's own: gitea.com unless an address is given,
/// under a git host's address rule (any public host; plain http only where a
/// stand lists it). The rule itself is the port's, and how the core forwards
/// a kit's driver is the core's test on a fixture host.
#[test]
fn a_gitea_is_self_hosted_with_gitea_com_by_default() {
    let d = driver();
    assert_eq!(d.default_base_url(), "https://gitea.com");
    assert_eq!(
        d.base_url_rule(),
        studio_kit_ports::connectors::HostRule::GitHost
    );
}
