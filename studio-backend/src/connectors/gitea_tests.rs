//! The Gitea driver against a fake Gitea (axum), and -- `#[ignore]`d -- against
//! the local stand's real one (`scripts/glasshouse/local-cluster.sh gitea up`).

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, Uri};
use serde_json::{Value, json};

use super::super::driver::{ConnectionAuth, ConnectorDriver};
use super::GiteaDriver;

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
async fn issues_and_pull_requests_are_none_rather_than_a_failed_sync() {
    let (base, seen) = fake(|_| None).await;
    let d = driver();
    let a = auth(&base);
    let (issues, more) = d
        .list_issue_page(&a, "glasshouse/learn", None, 1, 50)
        .await
        .unwrap();
    assert!(issues.is_empty() && !more);
    assert!(
        d.list_pull_requests(&a, "glasshouse/learn", None, 1, 50)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        calls(&seen).is_empty(),
        "nothing is asked of Gitea for them"
    );
    assert!(!d.supports_pull_requests());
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
/// gitea up`, then `cargo test -p cf-studio-backend --lib gitea -- --ignored`.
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
