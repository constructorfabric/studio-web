//! Where a connection's token is kept: in the tenant that holds the
//! connection, whoever made it ([`super::secret_context`]).
//!
//! A person signed in through a broker (Constructor, GitHub, GitLab) carries
//! the sandbox tenant as their home. With the token keyed on the caller's
//! home, credstore could not resolve it and every use of an organization's
//! connection failed ("tenant resolver unavailable"). credstore here answers
//! as the real one does: per tenant, resolving the tenant's ancestors first,
//! and refusing a tenant it does not know.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use credstore_sdk::{CredStoreError, GetSecretResponse, TenantId, WriteOptions};
use serde_json::json;

use super::oauth_flow_tests::Catalogues;
use super::*;
use crate::connectors::ownership::PLATFORM_ROOT_TENANT;

const ROOT: Uuid = PLATFORM_ROOT_TENANT;
const ORG: Uuid = Uuid::from_u128(0x0a);
const WS: Uuid = Uuid::from_u128(0x0b);
/// A broker's sandbox tenant, unknown to account-management.
const SANDBOX: Uuid = Uuid::from_u128(2);

fn caller(person: u128, home: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(person))
        .subject_type("user")
        .subject_tenant_id(home)
        .build()
        .unwrap()
}

/// Signed in through a broker: home is the sandbox.
fn brokered() -> SecurityContext {
    caller(0xb1, SANDBOX)
}

/// A member whose home is the organization.
fn member() -> SecurityContext {
    caller(0xa1, ORG)
}

/* ── credstore: per tenant, over a tenant tree it must resolve ── */

/// One stored secret: its creator, its sharing, its value.
type Row = (Uuid, SharingMode, Vec<u8>);

struct Store {
    /// By (tenant, reference).
    rows: Mutex<HashMap<(Uuid, String), Row>>,
    /// Each known tenant's parent (`None` for the root).
    tree: HashMap<Uuid, Option<Uuid>>,
}

impl Store {
    fn new() -> Self {
        Self {
            rows: Mutex::default(),
            tree: HashMap::from([(ROOT, None), (ORG, Some(ROOT)), (WS, Some(ORG))]),
        }
    }

    /// The tenant and its ancestors, nearest first; the error credstore's
    /// tenant resolver gives for a tenant it does not know.
    fn ancestry(&self, tenant: Uuid) -> Result<Vec<Uuid>, CredStoreError> {
        let mut out = Vec::new();
        let mut at = Some(tenant);
        while let Some(t) = at {
            let parent = self
                .tree
                .get(&t)
                .ok_or_else(|| CredStoreError::internal("tenant resolver unavailable"))?;
            out.push(t);
            at = *parent;
        }
        Ok(out)
    }

    /// The tenants holding `key`.
    fn holders(&self, key: &str) -> HashSet<Uuid> {
        self.rows
            .lock()
            .unwrap()
            .keys()
            .filter(|(_, r)| r == key)
            .map(|(t, _)| *t)
            .collect()
    }

    fn seed(&self, tenant: Uuid, key: &str, creator: Uuid, sharing: SharingMode, value: &str) {
        self.rows.lock().unwrap().insert(
            (tenant, key.to_owned()),
            (creator, sharing, value.as_bytes().to_vec()),
        );
    }

    fn value(&self, tenant: Uuid, key: &str) -> Option<String> {
        self.rows
            .lock()
            .unwrap()
            .get(&(tenant, key.to_owned()))
            .map(|(_, _, v)| String::from_utf8(v.clone()).unwrap())
    }
}

fn own_readable(row: &Row, ctx: &SecurityContext) -> bool {
    row.1 != SharingMode::Private || row.0 == ctx.subject_id()
}

#[async_trait]
impl CredStoreClientV1 for Store {
    async fn get(
        &self,
        ctx: &SecurityContext,
        key: &SecretRef,
    ) -> Result<Option<GetSecretResponse>, CredStoreError> {
        let ancestry = self.ancestry(ctx.subject_tenant_id())?;
        let rows = self.rows.lock().unwrap();
        for (depth, tenant) in ancestry.iter().enumerate() {
            let Some(row) = rows.get(&(*tenant, key.as_ref().to_owned())) else {
                continue;
            };
            let readable = if depth == 0 {
                own_readable(row, ctx)
            } else {
                row.1 == SharingMode::Shared
            };
            if readable {
                return Ok(Some(GetSecretResponse {
                    value: SecretValue::new(row.2.clone()),
                    id: Uuid::nil(),
                    owner_tenant_id: TenantId(*tenant),
                    sharing: row.1,
                    is_inherited: depth > 0,
                    version: 1,
                    secret_type: String::new(),
                    expires_at: None,
                }));
            }
        }
        Ok(None)
    }

    async fn put_opts(
        &self,
        ctx: &SecurityContext,
        key: &SecretRef,
        value: SecretValue,
        _sharing: SharingMode,
        _precondition: WritePrecondition,
        _opts: WriteOptions,
    ) -> Result<(), CredStoreError> {
        self.ancestry(ctx.subject_tenant_id())?;
        let mut rows = self.rows.lock().unwrap();
        match rows
            .get_mut(&(ctx.subject_tenant_id(), key.as_ref().to_owned()))
            .filter(|row| own_readable(row, ctx))
        {
            Some(row) => {
                row.2 = value.as_bytes().to_vec();
                Ok(())
            }
            None => Err(CredStoreError::internal("no such secret")),
        }
    }

    async fn create_opts(
        &self,
        ctx: &SecurityContext,
        key: &SecretRef,
        value: SecretValue,
        sharing: SharingMode,
        _opts: WriteOptions,
    ) -> Result<(), CredStoreError> {
        self.ancestry(ctx.subject_tenant_id())?;
        self.seed(
            ctx.subject_tenant_id(),
            key.as_ref(),
            ctx.subject_id(),
            sharing,
            std::str::from_utf8(value.as_bytes()).unwrap(),
        );
        Ok(())
    }

    async fn delete(
        &self,
        ctx: &SecurityContext,
        key: &SecretRef,
        _precondition: WritePrecondition,
    ) -> Result<(), CredStoreError> {
        self.ancestry(ctx.subject_tenant_id())?;
        let mut rows = self.rows.lock().unwrap();
        let at = (ctx.subject_tenant_id(), key.as_ref().to_owned());
        match rows.get(&at) {
            Some(row) if own_readable(row, ctx) => {
                rows.remove(&at);
                Ok(())
            }
            _ => Err(CredStoreError::internal("no such secret")),
        }
    }
}

/* ── A provider that takes one good token ── */

struct Git;

#[async_trait]
impl ConnectorDriver for Git {
    fn provider(&self) -> &'static str {
        "gitlab"
    }
    fn display_name(&self) -> &'static str {
        "GitLab"
    }
    fn default_base_url(&self) -> &'static str {
        "https://gitlab.example.com"
    }
    fn category(&self) -> super::super::driver::ConnectorCategory {
        super::super::driver::ConnectorCategory::SourceCode
    }
    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        if !auth.token.starts_with("glpat-") {
            return Err(anyhow!("GitLab did not accept the token (401)"));
        }
        Ok(DriverIdentity {
            avatar_url: None,
            checks: Vec::new(),
            account: format!("user-of-{}", auth.token),
            display_name: None,
        })
    }
}

struct World {
    svc: Arc<ConnectorService>,
    store: Arc<Store>,
    am: Arc<Catalogues>,
}

fn world() -> World {
    let store = Arc::new(Store::new());
    let am = Arc::new(Catalogues {
        docs: Mutex::default(),
        parents: HashMap::from([(ORG, ROOT), (WS, ORG)]),
        calls: Mutex::default(),
    });
    let driver: Arc<dyn ConnectorDriver> = Arc::new(Git);
    let svc = ConnectorService::new(
        am.clone(),
        store.clone(),
        vec![("gitlab-instance".into(), driver)],
    );
    World { svc, store, am }
}

async fn connect(w: &World, ctx: &SecurityContext, scope: &str, token: &str) -> Connection {
    w.svc
        .create(
            ctx,
            None,
            NewConnection {
                owner_tenant: ORG,
                provider: "gitlab",
                label: "GitLab",
                base_url: None,
                token,
                scope,
                options: BTreeMap::new(),
            },
        )
        .await
        .unwrap()
        .0
}

#[tokio::test]
async fn a_brokered_persons_organization_connection_is_kept_and_read_in_the_organization() {
    let w = world();
    let c = connect(&w, &brokered(), "organization", "glpat-org").await;

    assert_eq!(w.store.holders(&c.secret_ref), HashSet::from([ORG]));
    // Its maker uses it, though credstore does not know their home...
    let (_, identity) = w.svc.test(&brokered(), ORG, c.id).await.unwrap();
    assert_eq!(identity.account, "user-of-glpat-org");
    // ...and so does a member at home in the organization.
    let (_, identity) = w.svc.test(&member(), ORG, c.id).await.unwrap();
    assert_eq!(identity.account, "user-of-glpat-org");
}

#[tokio::test]
async fn a_platform_administrators_organization_connection_is_not_kept_in_the_root() {
    let w = world();
    let admin = caller(0xad, ROOT);
    let c = connect(&w, &admin, "organization", "glpat-admin").await;

    // In the root, a `shared` token would be inherited by every organization.
    assert_eq!(w.store.holders(&c.secret_ref), HashSet::from([ORG]));
    let (_, identity) = w.svc.test(&member(), ORG, c.id).await.unwrap();
    assert_eq!(identity.account, "user-of-glpat-admin");
}

#[tokio::test]
async fn a_personal_connection_is_kept_in_the_organization_and_stays_its_makers() {
    let w = world();
    let c = connect(&w, &brokered(), "personal", "glpat-mine").await;

    assert_eq!(w.store.holders(&c.secret_ref), HashSet::from([ORG]));
    w.svc.test(&brokered(), ORG, c.id).await.unwrap();
    let refused = w.svc.test(&member(), ORG, c.id).await.unwrap_err();
    assert!(
        refused.to_string().contains("personal token"),
        "{refused:#}"
    );
}

#[tokio::test]
async fn rotating_and_deleting_touch_the_organizations_copy() {
    let w = world();
    let c = connect(&w, &brokered(), "organization", "glpat-one").await;

    w.svc
        .update(
            &brokered(),
            ORG,
            c.id,
            None,
            None,
            ConnectionEdit {
                label: None,
                base_url: None,
                token: Some("glpat-two"),
                options: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        w.store.value(ORG, &c.secret_ref).as_deref(),
        Some("glpat-two")
    );

    assert!(w.svc.delete(&brokered(), ORG, c.id).await.unwrap());
    assert!(w.store.holders(&c.secret_ref).is_empty());
}

/// A token kept before this rule is in its creator's home: a workspace's
/// connection a member at home in the organization made. It is still read,
/// rotated where it is, and deleted.
#[tokio::test]
async fn a_token_kept_in_the_creators_home_before_is_still_read_rotated_and_deleted() {
    let w = world();
    let reference = "studio-connection-legacy";
    let id = Uuid::from_u128(0x1e);
    w.am.docs.lock().unwrap().insert(
        WS,
        json!({ "items": [{
            "id": id,
            "owner_tenant_id": WS,
            "provider": "gitlab",
            "label": "Older",
            "base_url": "https://gitlab.example.com",
            "secret_ref": reference,
            "scope": "workspace",
            "created_by": member().subject_id().to_string(),
            "created_at_epoch_secs": 1,
        }]}),
    );
    w.store.seed(
        ORG,
        reference,
        member().subject_id(),
        SharingMode::Tenant,
        "glpat-old",
    );

    let (_, identity) = w.svc.test(&member(), WS, id).await.unwrap();
    assert_eq!(identity.account, "user-of-glpat-old");

    w.svc
        .update(
            &member(),
            WS,
            id,
            None,
            None,
            ConnectionEdit {
                label: None,
                base_url: None,
                token: Some("glpat-new"),
                options: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(w.store.holders(reference), HashSet::from([ORG]));
    assert_eq!(w.store.value(ORG, reference).as_deref(), Some("glpat-new"));

    assert!(w.svc.delete(&member(), WS, id).await.unwrap());
    assert!(w.store.holders(reference).is_empty());
}

/// The fallback reads the caller's home quietly: a brokered caller whose home
/// credstore cannot resolve gets "not readable", not the resolver's error.
#[tokio::test]
async fn a_missing_token_reads_as_unreadable_even_when_the_home_is_unknown() {
    let w = world();
    let c = connect(&w, &brokered(), "organization", "glpat-gone").await;
    w.store.rows.lock().unwrap().clear();

    let err = w.svc.test(&brokered(), ORG, c.id).await.unwrap_err();
    assert!(err.to_string().contains("is not readable"), "{err:#}");
}

/// A platform administrator's organization connection made before this rule
/// keeps its `shared` token in the root: the organization still inherits it,
/// and the administrator's rotation rewrites it where it is.
#[tokio::test]
async fn a_token_an_administrator_kept_in_the_root_is_still_read_and_rotated_there() {
    let w = world();
    let admin = caller(0xad, ROOT);
    let reference = "studio-connection-root";
    let id = Uuid::from_u128(0x2e);
    w.am.docs.lock().unwrap().insert(
        ORG,
        json!({ "items": [{
            "id": id,
            "owner_tenant_id": ORG,
            "provider": "gitlab",
            "label": "Older",
            "base_url": "https://gitlab.example.com",
            "secret_ref": reference,
            "scope": "organization",
            "created_by": admin.subject_id().to_string(),
            "created_at_epoch_secs": 1,
        }]}),
    );
    w.store.seed(
        ROOT,
        reference,
        admin.subject_id(),
        SharingMode::Shared,
        "glpat-root",
    );

    let (_, identity) = w.svc.test(&member(), ORG, id).await.unwrap();
    assert_eq!(identity.account, "user-of-glpat-root");

    w.svc
        .update(
            &admin,
            ORG,
            id,
            None,
            None,
            ConnectionEdit {
                label: None,
                base_url: None,
                token: Some("glpat-root-2"),
                options: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(w.store.holders(reference), HashSet::from([ROOT]));
    assert_eq!(
        w.store.value(ROOT, reference).as_deref(),
        Some("glpat-root-2")
    );
}
