//! The Git space's rules and provisioning against a fake ledger, a fake
//! catalogue and a fake Gitea (axum) that keeps what it was asked to make.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, Uri};
use base64::Engine;
use serde_json::{Value, json};
use studio_kit_ports::reach::Reached;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::model::{
    Installation, Ledger, SOURCE_DEPLOYMENT_SECRET, STATUS_FAILED, STATUS_PENDING,
    STATUS_PROVISIONING, STATUS_READY, STATUS_REJECTED,
};
use super::service::{
    AdminAccess, Authority, Backing, ConnectionRef, Denied, GitSpaceService, Runner,
};

const ORG: Uuid = Uuid::from_u128(0xa0a0_0000_0000_4000_8000_0000_0000_0001);
/// An organization nobody here owns or belongs to (no owner yet).
const OWNERLESS: Uuid = Uuid::from_u128(0xa0a0_0000_0000_4000_8000_0000_0000_0002);
const INSTALLATION: Uuid = Uuid::from_u128(0x1111_0000_0000_4000_8000_0000_0000_0001);
const OWNER: Uuid = Uuid::from_u128(0x0e0e_0000_0000_4000_8000_0000_0000_0001);
const MEMBER: Uuid = Uuid::from_u128(0x0e0e_0000_0000_4000_8000_0000_0000_0002);
const ADMIN: Uuid = Uuid::from_u128(0xad00_0000_0000_4000_8000_0000_0000_0001);
const STRANGER: Uuid = Uuid::from_u128(0x5000_0000_0000_4000_8000_0000_0000_0001);

const ADMIN_TOKEN: &str = "admin-token";

fn ctx(subject: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("user")
        .subject_tenant_id(ORG)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .unwrap()
}

/// The core's proof that `ctx` reaches `org`, as the fake authority makes it.
fn proof(ctx: &SecurityContext, org: Uuid) -> Reached {
    Reached::vouch(crate::test_voucher(), ctx, org).unwrap()
}

/// The provisioning run of `org`: its worker, vouched for in `org`.
fn run(org: Uuid) -> Reached {
    let worker = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x7a5c))
        .subject_type("service")
        .subject_tenant_id(org)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .unwrap();
    proof(&worker, org)
}

/* ── A fake Gitea ── */

#[derive(Default)]
struct Gitea {
    /// name -> description
    orgs: BTreeMap<String, String>,
    /// name -> (full_name, password)
    users: BTreeMap<String, (String, String)>,
    /// id -> (org, name, members)
    teams: BTreeMap<i64, (String, String, BTreeSet<String>)>,
    /// (user, token name) -> token
    tokens: BTreeMap<(String, String), String>,
    /// Paths answered 500 the next time they are asked, by `METHOD path`.
    fail_once: BTreeSet<String>,
    /// Every call: `METHOD path`.
    calls: Vec<String>,
    /// Every request body: JSON of each call, in order.
    bodies: Vec<Value>,
}

type Fake = Arc<Mutex<Gitea>>;

fn reply(status: u16, body: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn basic(headers: &HeaderMap) -> Option<(String, String)> {
    let raw = headers.get("authorization")?.to_str().ok()?;
    let b64 = raw.strip_prefix("Basic ")?;
    let text =
        String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b64).ok()?).ok()?;
    let (u, p) = text.split_once(':')?;
    Some((u.to_owned(), p.to_owned()))
}

async fn serve(
    State(fake): State<Fake>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response<Body> {
    let path = uri.path().trim_start_matches("/api/v1").to_owned();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let mut g = fake.lock().unwrap();
    let call = format!("{method} {path}");
    g.calls.push(call.clone());
    g.bodies.push(body.clone());
    if g.fail_once.remove(&call) {
        return reply(500, json!({ "message": "boom" }));
    }
    let admin = headers.get("authorization").and_then(|v| v.to_str().ok())
        == Some(&format!("token {ADMIN_TOKEN}"));
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        ("GET", ["orgs", name]) => match g.orgs.get(*name) {
            Some(d) => reply(200, json!({ "username": name, "description": d })),
            None => reply(404, json!({ "message": "not found" })),
        },
        ("POST", ["orgs"]) if admin => {
            let name = body["username"].as_str().unwrap().to_owned();
            if g.orgs.contains_key(&name) || g.users.contains_key(&name) {
                return reply(422, json!({ "message": "user already exists" }));
            }
            let d = body["description"].as_str().unwrap_or_default().to_owned();
            g.orgs.insert(name.clone(), d);
            reply(201, json!({ "username": name }))
        }
        ("GET", ["users", name]) => match g.users.get(*name) {
            Some((full, _)) => reply(200, json!({ "login": name, "full_name": full })),
            None => reply(404, json!({ "message": "not found" })),
        },
        ("POST", ["admin", "users"]) if admin => {
            let name = body["username"].as_str().unwrap().to_owned();
            assert_eq!(body["must_change_password"], false);
            assert_eq!(body["restricted"], true);
            if g.orgs.contains_key(&name) || g.users.contains_key(&name) {
                return reply(422, json!({ "message": "user already exists" }));
            }
            let full = body["full_name"].as_str().unwrap_or_default().to_owned();
            let pw = body["password"].as_str().unwrap().to_owned();
            g.users.insert(name.clone(), (full, pw));
            reply(201, json!({ "login": name }))
        }
        ("PATCH", ["admin", "users", name]) if admin => {
            let pw = body["password"].as_str().unwrap().to_owned();
            match g.users.get_mut(*name) {
                Some(u) => {
                    u.1 = pw;
                    reply(200, json!({ "login": name }))
                }
                None => reply(404, json!({ "message": "not found" })),
            }
        }
        ("GET", ["orgs", org, "teams"]) => {
            let teams: Vec<Value> = g
                .teams
                .iter()
                .filter(|(_, t)| t.0 == *org)
                .map(|(id, t)| json!({ "id": id, "name": t.1 }))
                .collect();
            reply(200, json!(teams))
        }
        ("POST", ["orgs", org, "teams"]) if admin => {
            assert_eq!(body["includes_all_repositories"], true);
            assert_eq!(body["can_create_org_repo"], true);
            let id = g.teams.len() as i64 + 7;
            let name = body["name"].as_str().unwrap().to_owned();
            g.teams
                .insert(id, ((*org).to_owned(), name.clone(), BTreeSet::new()));
            reply(201, json!({ "id": id, "name": name }))
        }
        ("GET", ["teams", id]) => match g.teams.get(&id.parse::<i64>().unwrap_or(-1)) {
            Some(t) => reply(
                200,
                json!({ "id": id.parse::<i64>().unwrap(), "name": t.1 }),
            ),
            None => reply(404, json!({ "message": "not found" })),
        },
        ("PUT", ["teams", id, "members", user]) if admin => {
            let user = (*user).to_owned();
            match g.teams.get_mut(&id.parse::<i64>().unwrap_or(-1)) {
                Some(t) => {
                    t.2.insert(user);
                    Response::builder().status(204).body(Body::empty()).unwrap()
                }
                None => reply(404, json!({ "message": "not found" })),
            }
        }
        (m @ ("POST" | "DELETE"), ["users", user, "tokens", rest @ ..]) => {
            let Some((u, p)) = basic(&headers) else {
                return reply(401, json!({ "message": "auth required" }));
            };
            if u != *user || g.users.get(&u).map(|x| x.1.as_str()) != Some(p.as_str()) {
                return reply(401, json!({ "message": "bad credentials" }));
            }
            if m == "DELETE" {
                let name = rest.first().copied().unwrap_or_default().to_owned();
                return match g.tokens.remove(&(u, name)) {
                    Some(_) => Response::builder().status(204).body(Body::empty()).unwrap(),
                    None => reply(404, json!({ "message": "not found" })),
                };
            }
            let name = body["name"].as_str().unwrap().to_owned();
            if g.tokens.contains_key(&(u.clone(), name.clone())) {
                return reply(422, json!({ "message": "token name exists" }));
            }
            let token = format!("tok-{}-{}", u, g.tokens.len() + g.calls.len());
            g.tokens.insert((u, name), token.clone());
            reply(201, json!({ "name": "studio-git-space", "sha1": token }))
        }
        _ => reply(403, json!({ "message": format!("fake refuses {call}") })),
    }
}

async fn fake_gitea() -> (String, Fake) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state: Fake = Arc::new(Mutex::new(Gitea::default()));
    let app = Router::new().fallback(serve).with_state(Arc::clone(&state));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, state)
}

/* ── Fake ports ── */

#[derive(Default)]
struct Store {
    ledger: Ledger,
    version: Option<i64>,
    org_connections: Vec<ConnectionRef>,
    /// Tokens the organization's connections were made with.
    made_with: Vec<String>,
    /// Fail this many connection creates before one succeeds.
    fail_creates: u32,
    /// The runner cluster's token, as credstore would keep it.
    runner_token: Option<String>,
}

struct FakeBacking {
    store: Mutex<Store>,
    gitea: String,
}

#[async_trait]
impl Backing for FakeBacking {
    async fn runner_cluster_token(&self) -> anyhow::Result<Option<String>> {
        Ok(self.store.lock().unwrap().runner_token.clone())
    }
    async fn keep_runner_cluster_token(&self, value: Option<&str>) -> anyhow::Result<()> {
        self.store.lock().unwrap().runner_token = value.map(str::to_owned);
        Ok(())
    }
    async fn load(&self) -> anyhow::Result<(Ledger, Option<i64>)> {
        let s = self.store.lock().unwrap();
        Ok((s.ledger.clone(), s.version))
    }
    async fn save(&self, ledger: &Ledger, version: Option<i64>) -> anyhow::Result<()> {
        let mut s = self.store.lock().unwrap();
        if s.version != version {
            anyhow::bail!("version mismatch");
        }
        s.ledger = ledger.clone();
        s.version = Some(s.version.unwrap_or(0) + 1);
        Ok(())
    }
    async fn platform_connections(&self) -> anyhow::Result<Vec<ConnectionRef>> {
        Ok(vec![ConnectionRef {
            id: INSTALLATION,
            provider: "gitea".into(),
            label: "Installation Git".into(),
            base_url: self.gitea.clone(),
        }])
    }
    async fn admin_access(&self, _i: &Installation) -> anyhow::Result<AdminAccess> {
        Ok(AdminAccess {
            base_url: self.gitea.clone(),
            token: ADMIN_TOKEN.into(),
        })
    }
    async fn organization_name(&self, reached: &Reached) -> anyhow::Result<Option<String>> {
        let org = reached.tenant();
        Ok(if org == ORG {
            Some("Acme Corp".to_owned())
        } else if org == OWNERLESS {
            Some("Nobody's Own".to_owned())
        } else {
            None
        })
    }
    async fn organization_connections(
        &self,
        _reached: &Reached,
    ) -> anyhow::Result<Vec<ConnectionRef>> {
        Ok(self.store.lock().unwrap().org_connections.clone())
    }
    async fn create_organization_connection(
        &self,
        _reached: &Reached,
        label: &str,
        base_url: &str,
        token: &str,
    ) -> anyhow::Result<Uuid> {
        let mut s = self.store.lock().unwrap();
        if s.fail_creates > 0 {
            s.fail_creates -= 1;
            anyhow::bail!("credstore unavailable");
        }
        let id = Uuid::new_v4();
        s.org_connections.push(ConnectionRef {
            id,
            provider: "gitea".into(),
            label: label.into(),
            base_url: base_url.into(),
        });
        s.made_with.push(token.to_owned());
        Ok(id)
    }
}

struct FakeAuthority;

#[async_trait]
impl Authority for FakeAuthority {
    async fn is_platform_admin(&self, ctx: &SecurityContext) -> bool {
        ctx.subject_id() == ADMIN
    }
    async fn owns(&self, ctx: &SecurityContext, _org: Uuid) -> bool {
        // The platform administrator owns nothing here: `request` lets one
        // in on any organization without asking.
        ctx.subject_id() == OWNER
    }
    async fn reach(&self, ctx: &SecurityContext, org: Uuid) -> Option<Reached> {
        // A platform administrator reaches every organization there is; a
        // member only their own.
        let reaches = if ctx.subject_id() == ADMIN {
            org == ORG || org == OWNERLESS
        } else {
            org == ORG && ctx.subject_id() != STRANGER
        };
        reaches.then(|| proof(ctx, org))
    }
}

#[derive(Default)]
struct FakeRunner {
    started: Mutex<Vec<Uuid>>,
}

#[async_trait]
impl Runner for FakeRunner {
    async fn start(&self, reached: &Reached) -> anyhow::Result<Option<Uuid>> {
        self.started.lock().unwrap().push(reached.tenant());
        Ok(Some(Uuid::from_u128(42)))
    }
}

struct World {
    svc: GitSpaceService,
    backing: Arc<FakeBacking>,
    runner: Arc<FakeRunner>,
    gitea: Fake,
}

async fn world(installation: bool, auto_approve: bool) -> World {
    let (base, gitea) = fake_gitea().await;
    let mut ledger = Ledger::default();
    if installation {
        ledger.settings.installation = Some(Installation {
            connection_id: INSTALLATION,
            source: SOURCE_DEPLOYMENT_SECRET.into(),
            seed_hash: Some("h".into()),
            org: Some("glasshouse".into()),
            provisioner: true,
            updated_at: None,
        });
    }
    ledger.settings.auto_approve = auto_approve;
    let backing = Arc::new(FakeBacking {
        store: Mutex::new(Store {
            ledger,
            ..Store::default()
        }),
        gitea: base,
    });
    let runner = Arc::new(FakeRunner::default());
    let svc = GitSpaceService::new(
        backing.clone(),
        Arc::new(FakeAuthority),
        runner.clone(),
        reqwest::Client::new(),
    );
    World {
        svc,
        backing,
        runner,
        gitea,
    }
}

/* ── Permissions ── */

#[tokio::test]
async fn only_the_owner_asks_and_only_a_platform_administrator_decides() {
    let w = world(true, false).await;
    assert!(matches!(
        w.svc.request(&ctx(MEMBER), ORG, None).await,
        Err(Denied::OwnerRequired)
    ));
    assert!(matches!(
        w.svc.request(&ctx(STRANGER), ORG, None).await,
        Err(Denied::NotFound)
    ));
    let r = w
        .svc
        .request(&ctx(OWNER), ORG, Some(" please "))
        .await
        .unwrap();
    assert_eq!(r.status, STATUS_PENDING);
    assert_eq!(r.note.as_deref(), Some("please"));
    assert_eq!(r.organization_name, "Acme Corp");

    for denied in [
        w.svc.approve(&ctx(OWNER), ORG).await.err(),
        w.svc.reject(&ctx(OWNER), ORG, Some("no")).await.err(),
        w.svc.list(&ctx(OWNER), None).await.err(),
        w.svc.settings(&ctx(OWNER)).await.err(),
        w.svc.set_settings(&ctx(OWNER), None, true).await.err(),
    ] {
        assert!(
            matches!(denied, Some(Denied::PlatformAdminRequired)),
            "{denied:?}"
        );
    }
    assert_eq!(
        w.svc
            .list(&ctx(ADMIN), Some(STATUS_PENDING))
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(w.runner.started.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_platform_administrator_creates_a_space_for_any_organization_approved_at_once() {
    let w = world(true, false).await;
    // An organization with no owner, which the administrator does not reach
    // as a member: created, recorded as theirs, and provisioning at once.
    let r = w.svc.request(&ctx(ADMIN), OWNERLESS, None).await.unwrap();
    assert_eq!(r.status, STATUS_PROVISIONING);
    assert_eq!(r.organization_name, "Nobody's Own");
    assert_eq!(r.requested_by, ADMIN.to_string());
    assert_eq!(r.decided_by.as_deref(), Some(ADMIN.to_string().as_str()));
    assert!(r.decided_at.is_some());
    assert_eq!(r.run_id, Some(Uuid::from_u128(42)));
    assert_eq!(*w.runner.started.lock().unwrap(), vec![OWNERLESS]);

    // Nobody else asks for it: not the owner of another, not a stranger.
    assert!(matches!(
        w.svc.request(&ctx(OWNER), OWNERLESS, None).await,
        Err(Denied::NotFound)
    ));
    assert!(matches!(
        w.svc.request(&ctx(MEMBER), ORG, None).await,
        Err(Denied::OwnerRequired)
    ));

    // One the owner asked for and is still waiting: the administrator's ask
    // approves it, keeping who asked.
    let pending = w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    assert_eq!(pending.status, STATUS_PENDING);
    let decided = w.svc.request(&ctx(ADMIN), ORG, None).await.unwrap();
    assert_eq!(decided.status, STATUS_PROVISIONING);
    assert_eq!(decided.requested_by, OWNER.to_string());
    assert_eq!(
        decided.decided_by.as_deref(),
        Some(ADMIN.to_string().as_str())
    );
    assert_eq!(w.runner.started.lock().unwrap().len(), 2);

    // An organization that does not exist is not found.
    assert!(matches!(
        w.svc
            .request(&ctx(ADMIN), Uuid::from_u128(0xdead), None)
            .await,
        Err(Denied::NotFound)
    ));
}

#[tokio::test]
async fn the_organization_reads_its_status_and_asking_twice_is_one_request() {
    let w = world(true, false).await;
    let s = w.svc.status(&ctx(MEMBER), ORG).await.unwrap();
    assert!(s.available && !s.connected && s.request.is_none());
    let first = w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    let again = w.svc.request(&ctx(OWNER), ORG, Some("ping")).await.unwrap();
    assert_eq!(first, again);
    assert!(matches!(
        w.svc.status(&ctx(STRANGER), ORG).await,
        Err(Denied::NotFound)
    ));
}

#[tokio::test]
async fn without_an_installation_git_nothing_can_be_asked() {
    let w = world(false, false).await;
    assert!(!w.svc.status(&ctx(OWNER), ORG).await.unwrap().available);
    match w.svc.request(&ctx(OWNER), ORG, None).await {
        Err(Denied::Refused(r)) => assert_eq!(r.code(), "NO_INSTALLATION_GIT"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_rejection_says_why_and_the_owner_may_ask_again() {
    let w = world(true, false).await;
    w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    assert!(matches!(
        w.svc.reject(&ctx(ADMIN), ORG, Some("  ")).await,
        Err(Denied::Refused(_))
    ));
    let r = w
        .svc
        .reject(&ctx(ADMIN), ORG, Some("not this quarter"))
        .await
        .unwrap();
    assert_eq!(r.status, STATUS_REJECTED);
    assert_eq!(r.reason.as_deref(), Some("not this quarter"));
    assert!(matches!(
        w.svc.approve(&ctx(ADMIN), ORG).await,
        Err(Denied::Refused(_))
    ));
    let again = w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    assert_eq!(again.status, STATUS_PENDING);
    assert_eq!(again.reason, None);
}

#[tokio::test]
async fn approving_automatically_starts_the_run_at_once() {
    let w = world(true, true).await;
    let r = w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    assert_eq!(r.status, STATUS_PROVISIONING);
    assert_eq!(r.decided_by.as_deref(), Some("auto"));
    assert_eq!(r.run_id, Some(Uuid::from_u128(42)));
    assert_eq!(*w.runner.started.lock().unwrap(), vec![ORG]);
}

#[tokio::test]
async fn a_seeded_installation_is_not_replaced_from_admin() {
    let w = world(true, false).await;
    // auto_approve alone may change; the installation stays the Secret's.
    let v = w.svc.set_settings(&ctx(ADMIN), None, true).await.unwrap();
    assert!(v.auto_approve);
    assert_eq!(v.installation.unwrap().source, SOURCE_DEPLOYMENT_SECRET);
    assert!(
        w.svc
            .set_settings(&ctx(ADMIN), Some(Uuid::from_u128(99)), true)
            .await
            .is_err()
    );
}

/* ── Provisioning ── */

#[tokio::test]
async fn approving_makes_the_space_and_the_organizations_connection() {
    let w = world(true, false).await;
    w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    let r = w.svc.approve(&ctx(ADMIN), ORG).await.unwrap();
    assert_eq!(r.status, STATUS_PROVISIONING);
    assert_eq!(r.decided_by.as_deref(), Some(ADMIN.to_string().as_str()));
    assert_eq!(r.run_id, Some(Uuid::from_u128(42)));

    let r = w.svc.provision(&run(ORG)).await.unwrap();
    assert_eq!(r.status, STATUS_READY);
    assert_eq!(r.progress.gitea_org.as_deref(), Some("acme-corp"));
    assert_eq!(r.progress.service_user.as_deref(), Some("acme-corp-studio"));
    assert!(r.progress.member_added);

    let token = {
        let g = w.gitea.lock().unwrap();
        assert!(g.orgs["acme-corp"].contains(&ORG.to_string()));
        let (_, team) = g.teams.iter().next().unwrap();
        assert_eq!(team.0, "acme-corp");
        assert!(team.2.contains("acme-corp-studio"));
        // The token was made as the service user and is the one the connection holds.
        let token =
            g.tokens[&("acme-corp-studio".to_owned(), "studio-git-space".to_owned())].clone();
        let asked = g
            .calls
            .iter()
            .position(|c| c == "POST /users/acme-corp-studio/tokens")
            .unwrap();
        assert_eq!(
            g.bodies[asked]["scopes"],
            json!([
                "write:repository",
                "write:organization",
                "read:user",
                "write:issue"
            ])
        );
        token
    };
    {
        let s = w.backing.store.lock().unwrap();
        assert_eq!(s.made_with, vec![token]);
        assert_eq!(s.org_connections.len(), 1);
        assert_eq!(Some(s.org_connections[0].id), r.progress.connection_id);
    }
    let status = w.svc.status(&ctx(MEMBER), ORG).await.unwrap();
    assert!(status.connected);
    // Running it again changes nothing.
    let calls = w.gitea.lock().unwrap().calls.len();
    let again = w.svc.provision(&run(ORG)).await.unwrap();
    assert_eq!(again, r);
    assert_eq!(w.gitea.lock().unwrap().calls.len(), calls);
}

#[tokio::test]
async fn a_retry_continues_where_the_failure_stopped() {
    let w = world(true, false).await;
    w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    w.svc.approve(&ctx(ADMIN), ORG).await.unwrap();
    w.gitea
        .lock()
        .unwrap()
        .fail_once
        .insert("POST /orgs/acme-corp/teams".to_owned());
    let e = w.svc.provision(&run(ORG)).await.unwrap_err();
    assert!(format!("{e:#}").contains("Gitea 500"), "{e:#}");
    let (ledger, _) = w.backing.load().await.unwrap();
    let failed = ledger.request(ORG).unwrap();
    assert_eq!(failed.status, STATUS_FAILED);
    assert!(failed.last_error.as_deref().unwrap().contains("boom"));
    assert_eq!(failed.progress.gitea_org.as_deref(), Some("acme-corp"));
    assert_eq!(
        failed.progress.service_user.as_deref(),
        Some("acme-corp-studio")
    );
    assert_eq!(failed.progress.team_id, None);

    // The administrator approves again: the run picks up at the team.
    w.svc.approve(&ctx(ADMIN), ORG).await.unwrap();
    let r = w.svc.provision(&run(ORG)).await.unwrap();
    assert_eq!(r.status, STATUS_READY);
    assert_eq!(r.last_error, None);
    let g = w.gitea.lock().unwrap();
    assert_eq!(
        g.calls.iter().filter(|c| *c == "POST /orgs").count(),
        1,
        "{:?}",
        g.calls
    );
    assert_eq!(
        g.calls.iter().filter(|c| *c == "POST /admin/users").count(),
        1
    );
    // The first password was never kept: the retry set a new one for the token.
    assert_eq!(
        g.calls
            .iter()
            .filter(|c| *c == "PATCH /admin/users/acme-corp-studio")
            .count(),
        1
    );
}

#[tokio::test]
async fn a_failed_connection_is_made_again_with_a_fresh_token() {
    let w = world(true, false).await;
    w.backing.store.lock().unwrap().fail_creates = 1;
    w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    w.svc.approve(&ctx(ADMIN), ORG).await.unwrap();
    assert!(w.svc.provision(&run(ORG)).await.is_err());
    w.svc.approve(&ctx(ADMIN), ORG).await.unwrap();
    let r = w.svc.provision(&run(ORG)).await.unwrap();
    assert_eq!(r.status, STATUS_READY);
    let g = w.gitea.lock().unwrap();
    // The token made by the failed attempt was deleted before the new one.
    assert!(
        g.calls
            .iter()
            .any(|c| c == "DELETE /users/acme-corp-studio/tokens/studio-git-space")
    );
    assert_eq!(g.tokens.len(), 1);
}

#[tokio::test]
async fn names_taken_by_somebody_else_are_skipped() {
    let w = world(true, false).await;
    {
        let mut g = w.gitea.lock().unwrap();
        // Somebody's organization of that name, and a user of the next one.
        g.orgs.insert("acme-corp".into(), "the real Acme".into());
        g.users
            .insert("acme-corp-2".into(), ("someone".into(), "pw".into()));
        // And a user where the service user would go.
        g.users
            .insert("acme-corp-3-studio".into(), ("someone".into(), "pw".into()));
    }
    w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    w.svc.approve(&ctx(ADMIN), ORG).await.unwrap();
    let r = w.svc.provision(&run(ORG)).await.unwrap();
    assert_eq!(r.progress.gitea_org.as_deref(), Some("acme-corp-3"));
    assert_eq!(
        r.progress.service_user.as_deref(),
        Some("acme-corp-3-studio-2")
    );
    let g = w.gitea.lock().unwrap();
    assert_eq!(g.orgs["acme-corp"], "the real Acme");
}

#[tokio::test]
async fn a_space_made_before_the_record_was_written_is_claimed_not_doubled() {
    let w = world(true, false).await;
    {
        // An earlier attempt made the organization and died before recording it.
        let mut g = w.gitea.lock().unwrap();
        g.orgs.insert("acme-corp".into(), super::model::marker(ORG));
    }
    w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    w.svc.approve(&ctx(ADMIN), ORG).await.unwrap();
    let r = w.svc.provision(&run(ORG)).await.unwrap();
    assert_eq!(r.progress.gitea_org.as_deref(), Some("acme-corp"));
    assert!(
        !w.gitea
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|c| c == "POST /orgs")
    );
}

#[tokio::test]
async fn a_pending_request_is_not_provisioned() {
    let w = world(true, false).await;
    w.svc.request(&ctx(OWNER), ORG, None).await.unwrap();
    assert!(w.svc.provision(&run(ORG)).await.is_err());
    assert!(w.gitea.lock().unwrap().calls.is_empty());
}

/* ── The provisioning token at boot ── */

#[tokio::test]
async fn the_provisioning_token_is_made_as_the_administrator() {
    let (base, gitea) = fake_gitea().await;
    gitea
        .lock()
        .unwrap()
        .users
        .insert("root".into(), ("Admin".into(), "s3cret".into()));
    let cfg = super::seed::SeedConfig {
        kind: "gitea".into(),
        url: base,
        token: "plain".into(),
        username: Some("root".into()),
        password: Some("s3cret".into()),
        admin_token: None,
        org: None,
    };
    let http = reqwest::Client::new();
    let made = super::seed::provisioner_token(&http, &cfg).await.unwrap();
    assert!(made.is_some_and(|t| t.starts_with("tok-root")));
    {
        let g = gitea.lock().unwrap();
        let i = g
            .calls
            .iter()
            .position(|c| c == "POST /users/root/tokens")
            .expect("a token was asked for as root");
        assert_eq!(g.bodies[i]["name"], "studio-provisioner");
        assert_eq!(
            g.bodies[i]["scopes"],
            json!([
                "write:admin",
                "write:organization",
                "write:repository",
                "read:user"
            ])
        );
    }

    // An admin token in the Secret is used as it is, with no call at all.
    let (base, gitea) = fake_gitea().await;
    let cfg = super::seed::SeedConfig {
        url: base,
        admin_token: Some("given".into()),
        ..cfg
    };
    assert_eq!(
        super::seed::provisioner_token(&http, &cfg)
            .await
            .unwrap()
            .as_deref(),
        Some("given")
    );
    assert!(gitea.lock().unwrap().calls.is_empty());
}

/// The ledger is the gear's alone: the PDP refuses anybody's own write of it
/// through the generic metadata route. What the PDP decides is the core's
/// test over every registration.
#[test]
fn the_ledger_is_written_by_its_gear_alone() {
    assert!(
        inventory::iter::<studio_kit_ports::access::GearHeldMetadata>
            .into_iter()
            .any(|h| h.type_ids.contains(&super::GIT_SPACES_METADATA_TYPE)),
        "the Git space ledger is not gear-held"
    );
}

/* ── Runner settings (ADR-0090 §5) ── */

const RUNNER_CA: &str = include_str!("../testdata/runner_cluster_ca.pem");
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn runner_input(token: Option<&str>) -> super::service::RunnerSettingsInput {
    super::service::RunnerSettingsInput {
        cluster_url: "https://cluster.example.com:6443/".into(),
        cluster_ca: RUNNER_CA.into(),
        cluster_token: token.map(str::to_owned),
        runner_image: format!("registry.example.com/ci/runner@sha256:{DIGEST}"),
        job_image: format!("registry.example.com/ci/job@sha256:{DIGEST}"),
    }
}

#[tokio::test]
async fn only_a_platform_administrator_reads_and_sets_the_runner_settings() {
    let w = world(true, false).await;
    for who in [OWNER, MEMBER, STRANGER] {
        assert!(matches!(
            w.svc.runner_settings(&ctx(who)).await,
            Err(Denied::PlatformAdminRequired)
        ));
        assert!(matches!(
            w.svc
                .set_runner_settings(&ctx(who), runner_input(Some("t")))
                .await,
            Err(Denied::PlatformAdminRequired)
        ));
        assert!(matches!(
            w.svc.clear_runner_settings(&ctx(who)).await,
            Err(Denied::PlatformAdminRequired)
        ));
    }
    assert!(
        w.backing
            .store
            .lock()
            .unwrap()
            .ledger
            .settings
            .runners
            .is_none()
    );
    assert!(w.backing.store.lock().unwrap().runner_token.is_none());
}

#[tokio::test]
async fn stored_runner_settings_keep_the_token_write_only() {
    let w = world(true, false).await;
    let admin = ctx(ADMIN);
    let before = w.svc.runner_settings(&admin).await.unwrap();
    assert!(before.stored.is_none());
    assert!(!before.token_set);

    // The first time, the token is required.
    assert!(matches!(
        w.svc.set_runner_settings(&admin, runner_input(None)).await,
        Err(Denied::Refused(super::model::Refusal::BadText(_)))
    ));

    let set = w
        .svc
        .set_runner_settings(&admin, runner_input(Some(" deployer-token \n")))
        .await
        .unwrap();
    assert_eq!(set.source(), "stored");
    assert!(set.token_set);
    let stored = set.stored.clone().unwrap();
    assert_eq!(stored.cluster_url, "https://cluster.example.com:6443");
    assert_eq!(
        stored.updated_by.as_deref(),
        Some(ADMIN.to_string().as_str())
    );
    // The token is in credstore, trimmed, and nowhere in the ledger.
    {
        let s = w.backing.store.lock().unwrap();
        assert_eq!(s.runner_token.as_deref(), Some("deployer-token"));
        assert!(
            !serde_json::to_string(&s.ledger)
                .unwrap()
                .contains("deployer-token")
        );
    }

    // Set again without a token: the kept one stays.
    let mut again = runner_input(None);
    again.cluster_url = "https://other.example.com".into();
    let kept = w.svc.set_runner_settings(&admin, again).await.unwrap();
    assert!(kept.token_set);
    assert_eq!(
        kept.stored.unwrap().cluster_url,
        "https://other.example.com"
    );
    assert_eq!(
        w.backing.store.lock().unwrap().runner_token.as_deref(),
        Some("deployer-token")
    );
}

#[tokio::test]
async fn runner_settings_are_checked_before_anything_is_kept() {
    let w = world(true, false).await;
    let admin = ctx(ADMIN);
    let cases: [fn(&mut super::service::RunnerSettingsInput); 5] = [
        |i| i.cluster_url = "http://cluster.example.com".into(),
        |i| i.cluster_ca = "not a certificate".into(),
        |i| i.runner_image = "registry.example.com/ci/runner:latest".into(),
        |i| i.job_image = "job@sha256:abc".into(),
        |i| i.cluster_token = Some("two words".into()),
    ];
    for change in cases {
        let mut input = runner_input(Some("t"));
        change(&mut input);
        assert!(matches!(
            w.svc.set_runner_settings(&admin, input).await,
            Err(Denied::Refused(super::model::Refusal::BadText(_)))
        ));
    }
    let s = w.backing.store.lock().unwrap();
    assert!(s.ledger.settings.runners.is_none());
    assert!(s.runner_token.is_none());
}

#[tokio::test]
async fn clearing_the_runner_settings_takes_the_token_too() {
    let w = world(true, false).await;
    let admin = ctx(ADMIN);
    assert!(matches!(
        w.svc.clear_runner_settings(&admin).await,
        Err(Denied::Refused(super::model::Refusal::NoRunnerSettings))
    ));
    w.svc
        .set_runner_settings(&admin, runner_input(Some("t")))
        .await
        .unwrap();
    w.svc.clear_runner_settings(&admin).await.unwrap();
    let after = w.svc.runner_settings(&admin).await.unwrap();
    assert!(after.stored.is_none());
    assert!(!after.token_set);
    assert_ne!(after.source(), "stored");
    // Cleared twice: nothing is left to clear.
    assert!(matches!(
        w.svc.clear_runner_settings(&admin).await,
        Err(Denied::Refused(super::model::Refusal::NoRunnerSettings))
    ));
}

/// Stored settings win as a whole: a provisioning call reads them, with
/// their own token, and refuses without one rather than borrow the
/// deployment's.
#[tokio::test]
async fn provisioning_reads_the_stored_settings_with_their_own_token() {
    let w = world(true, false).await;
    let admin = ctx(ADMIN);
    w.svc
        .set_runner_settings(&admin, runner_input(Some("t")))
        .await
        .unwrap();
    // Without the token (credstore lost it): no fallback to the variables.
    w.backing.store.lock().unwrap().runner_token = None;
    {
        let mut s = w.backing.store.lock().unwrap();
        s.ledger.requests.push(super::model::GitSpaceRequest {
            organization_id: ORG,
            organization_name: "Acme Corp".into(),
            status: STATUS_READY.into(),
            requested_by: OWNER.to_string(),
            requested_at: "t".into(),
            note: None,
            decided_by: None,
            decided_at: None,
            reason: None,
            progress: super::model::Progress {
                gitea_org: Some("acme-corp".into()),
                connection_id: Some(Uuid::from_u128(7)),
                ..Default::default()
            },
            last_error: None,
            run_id: None,
            updated_at: "t".into(),
        });
    }
    let refused = w
        .svc
        .ci_runner(
            &admin,
            ORG,
            studio_kit_ports::git_space::RunnerAction::Status,
        )
        .await;
    match refused {
        Err(Denied::Failed(e)) => {
            assert!(format!("{e:#}").contains("token is not set"), "{e:#}")
        }
        other => panic!("expected the missing token, got {other:?}"),
    }
}

/// What the audit kept, as a recorder of the test's.
#[derive(Default)]
struct Kept(Mutex<Vec<studio_kit_ports::audit::AuditEvent>>);

#[async_trait]
impl studio_kit_ports::audit::AuditRecorder for Kept {
    async fn record(
        &self,
        _ctx: &SecurityContext,
        events: Vec<studio_kit_ports::audit::AuditEvent>,
    ) -> anyhow::Result<()> {
        self.0.lock().unwrap().extend(events);
        Ok(())
    }
}

/// Setting and clearing the runner settings are gated audit events on the
/// platform's root, written ahead and closed with their outcome, and the
/// token is in none of them.
#[tokio::test]
async fn a_runner_settings_change_is_audited_without_its_token() {
    use studio_kit_ports::audit::Outcome;
    let w = world(true, false).await;
    let kept = Arc::new(Kept::default());
    let svc = GitSpaceService::new(
        w.backing.clone(),
        Arc::new(FakeAuthority),
        w.runner.clone(),
        reqwest::Client::new(),
    )
    .with_audit(studio_kit_ports::audit::Audit::fixed(kept.clone()));
    let admin = ctx(ADMIN);
    svc.set_runner_settings(&admin, runner_input(Some("secret-deployer-token")))
        .await
        .unwrap();
    svc.clear_runner_settings(&admin).await.unwrap();
    let events = kept.0.lock().unwrap();
    let seen: Vec<(&str, Outcome)> = events
        .iter()
        .map(|e| (e.action.as_str(), e.outcome))
        .collect();
    assert_eq!(
        seen,
        [
            ("ci_runner_settings.changed", Outcome::Attempted),
            ("ci_runner_settings.changed", Outcome::Done),
            ("ci_runner_settings.cleared", Outcome::Attempted),
            ("ci_runner_settings.cleared", Outcome::Done),
        ]
    );
    for e in events.iter() {
        assert_eq!(e.tenant, studio_kit_ports::connectors::PLATFORM_ROOT_TENANT);
        assert_eq!(e.gear, "studio-gitea");
        assert!(
            !serde_json::to_string(e)
                .unwrap()
                .contains("secret-deployer-token")
        );
    }
    assert_eq!(events[0].detail["token_replaced"], true);
}
