use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::model_guard::{
    GuardDecision, MODEL_NOT_APPROVED, ModelRequest, ModelRequestGuard, ModelRoute,
};
use studio_kit_ports::reach::{NotReached, Reached, RunReach, TenantReach};
use studio_kit_ports::records::KitRecords;

use super::ShareModelGuard;
use crate::share::{Ledger, ProjectShare, SHARES_METADATA_TYPE};
use crate::store::memory::Records;
use crate::workspace::ORIGIN_METADATA_TYPE;

const VENDOR: Uuid = Uuid::from_u128(0x7e);
const COMPANY: Uuid = Uuid::from_u128(0xc0);
const MARKED: Uuid = Uuid::from_u128(0x3a);
const PLAIN: Uuid = Uuid::from_u128(0x3b);
const OUTSIDE: Uuid = Uuid::from_u128(0x3c);

fn person() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0xc2))
        .subject_type("user")
        .subject_tenant_id(COMPANY)
        .build()
        .unwrap()
}

/// Reaches every workspace but [`OUTSIDE`], counting the asks.
#[derive(Default)]
struct Reach(AtomicUsize);

#[async_trait]
impl TenantReach for Reach {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        self.0.fetch_add(1, Ordering::SeqCst);
        if tenant == OUTSIDE {
            return Err(NotReached::Refused(tenant));
        }
        Ok(Reached::vouch(crate::test_voucher(), ctx, tenant).unwrap())
    }

    async fn reach_organization_of(
        &self,
        _ctx: &SecurityContext,
        scope: Uuid,
    ) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(scope))
    }

    async fn reach_for_run(&self, _run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
        Err(NotReached::Refused(tenant))
    }
}

fn share(
    id: u128,
    workspace: Uuid,
    vendor: Option<&[&str]>,
    company: Option<&[&str]>,
) -> ProjectShare {
    let list = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut s = ProjectShare::invite(
        Uuid::from_u128(id),
        VENDOR,
        Uuid::from_u128(0x7e1),
        COMPANY,
        Vec::new(),
        Uuid::from_u128(7),
        "2026-12-23T00:00:00Z",
    );
    s.accept(Uuid::from_u128(0xc1), "2026-12-23T00:00:00Z")
        .unwrap();
    s.company_workspace_id = Some(workspace);
    s.allowed_models = vendor.map(list);
    s.company_models = company.map(list);
    s
}

async fn stores(shares: Vec<ProjectShare>) -> Arc<Records> {
    let records = Arc::new(Records::default());
    let at = Reached::vouch(crate::test_voucher(), &person(), MARKED).unwrap();
    records
        .save(
            "studio-vendor-code",
            &at,
            MARKED,
            ORIGIN_METADATA_TYPE,
            json!({ "shared_from_organization_id": VENDOR }),
            None,
        )
        .await
        .unwrap();
    let ledger = Ledger {
        given: shares,
        received: Vec::new(),
    };
    records
        .save(
            "studio-vendor-code",
            &at,
            VENDOR,
            SHARES_METADATA_TYPE,
            serde_json::to_value(ledger).unwrap(),
            None,
        )
        .await
        .unwrap();
    records
}

fn guard(records: Arc<Records>, reach: Arc<Reach>, default: &[&str]) -> ShareModelGuard {
    ShareModelGuard::fixed(
        reach,
        records,
        default.iter().map(|s| (*s).to_owned()).collect(),
        Duration::from_secs(60),
    )
}

async fn ask(
    g: &ShareModelGuard,
    workspace: Option<Uuid>,
    provider: &str,
    model: Option<&str>,
    body: &[u8],
) -> anyhow::Result<GuardDecision> {
    g.check(
        &person(),
        &ModelRequest::new(ModelRoute::Agent, provider, model, workspace, body),
    )
    .await
}

fn refused(d: &GuardDecision) -> bool {
    matches!(d, GuardDecision::Refuse { code, .. } if code == MODEL_NOT_APPROVED)
}

#[tokio::test]
async fn a_share_s_workspace_reaches_only_the_models_its_vendor_allowed() {
    let records = stores(vec![share(1, MARKED, Some(&["anthropic/claude-*"]), None)]).await;
    let g = guard(records, Arc::default(), &[]);
    let body = b"{\"messages\":[]}";
    assert_eq!(
        ask(
            &g,
            Some(MARKED),
            "anthropic",
            Some("claude-sonnet-4-5"),
            body
        )
        .await
        .unwrap(),
        GuardDecision::Allow
    );
    assert!(refused(
        &ask(&g, Some(MARKED), "openai", Some("gpt-5"), body)
            .await
            .unwrap()
    ));
    assert!(refused(
        &ask(
            &g,
            Some(MARKED),
            "token-factory",
            Some("claude-sonnet-4-5"),
            body
        )
        .await
        .unwrap()
    ));
    // The refusal names the model, never the request's content.
    match ask(&g, Some(MARKED), "openai", Some("gpt-5"), body)
        .await
        .unwrap()
    {
        GuardDecision::Refuse { message, .. } => {
            assert!(message.contains("gpt-5"));
            assert!(!message.contains("messages"));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_company_narrows_the_vendor_s_list_and_cannot_widen_it() {
    let records = stores(vec![share(
        1,
        MARKED,
        Some(&["claude-*"]),
        Some(&["claude-sonnet-*", "gpt-*"]),
    )])
    .await;
    let g = guard(records, Arc::default(), &[]);
    let ok = |d: GuardDecision| d == GuardDecision::Allow;
    assert!(ok(ask(
        &g,
        Some(MARKED),
        "anthropic",
        Some("claude-sonnet-4-5"),
        b"x"
    )
    .await
    .unwrap()));
    assert!(!ok(ask(
        &g,
        Some(MARKED),
        "anthropic",
        Some("claude-opus"),
        b"x"
    )
    .await
    .unwrap()));
    assert!(!ok(ask(&g, Some(MARKED), "openai", Some("gpt-5"), b"x")
        .await
        .unwrap()));
}

#[tokio::test]
async fn the_strictest_share_of_the_workspace_applies_and_a_list_less_one_takes_the_default() {
    let records = stores(vec![
        share(1, MARKED, Some(&["claude-*"]), None),
        share(2, MARKED, None, None),
        // Another workspace's share does not count here.
        share(3, Uuid::from_u128(0x99), Some(&[]), None),
    ])
    .await;
    let g = guard(Arc::clone(&records), Arc::default(), &["claude-sonnet-*"]);
    assert_eq!(
        ask(
            &g,
            Some(MARKED),
            "anthropic",
            Some("claude-sonnet-4-5"),
            b"x"
        )
        .await
        .unwrap(),
        GuardDecision::Allow
    );
    assert!(refused(
        &ask(&g, Some(MARKED), "anthropic", Some("claude-opus"), b"x")
            .await
            .unwrap()
    ));
    // No default at all: a share without a list allows nothing.
    let none = guard(records, Arc::default(), &[]);
    assert!(refused(
        &ask(
            &none,
            Some(MARKED),
            "anthropic",
            Some("claude-sonnet-4-5"),
            b"x"
        )
        .await
        .unwrap()
    ));
}

#[tokio::test]
async fn other_workspaces_and_requests_outside_one_go_as_before() {
    let records = stores(vec![share(1, MARKED, Some(&[]), None)]).await;
    let g = guard(records, Arc::default(), &[]);
    for ws in [Some(PLAIN), None] {
        assert_eq!(
            ask(&g, ws, "openai", Some("gpt-5"), b"x").await.unwrap(),
            GuardDecision::Allow
        );
    }
}

#[tokio::test]
async fn a_request_naming_no_model_goes_only_without_a_body() {
    let records = stores(vec![share(1, MARKED, Some(&["claude-*"]), None)]).await;
    let g = guard(records, Arc::default(), &[]);
    assert_eq!(
        ask(&g, Some(MARKED), "anthropic", None, b"  ")
            .await
            .unwrap(),
        GuardDecision::Allow
    );
    assert!(refused(
        &ask(&g, Some(MARKED), "anthropic", None, b"{\"x\":1}")
            .await
            .unwrap()
    ));
}

#[tokio::test]
async fn an_unreadable_workspace_is_an_error_so_the_proxy_refuses() {
    let records = stores(Vec::new()).await;
    let g = guard(records, Arc::default(), &[]);
    assert!(
        ask(&g, Some(OUTSIDE), "anthropic", Some("claude-x"), b"x")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_workspace_s_rules_are_read_once_within_the_ttl() {
    let records = stores(vec![share(1, MARKED, Some(&["claude-*"]), None)]).await;
    let reach = Arc::new(Reach::default());
    let g = guard(records, Arc::clone(&reach), &[]);
    for _ in 0..3 {
        ask(&g, Some(MARKED), "anthropic", Some("claude-x"), b"x")
            .await
            .unwrap();
    }
    assert_eq!(reach.0.load(Ordering::SeqCst), 1);
}
