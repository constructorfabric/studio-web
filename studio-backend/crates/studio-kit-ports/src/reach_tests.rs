use std::sync::OnceLock;

use super::*;

/// This test binary's voucher: taken once, kept.
pub(crate) fn voucher() -> &'static Voucher {
    static V: OnceLock<&'static Voucher> = OnceLock::new();
    V.get_or_init(|| Voucher::take().expect("nothing else in this binary takes it"))
}

fn person(home: u128) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x5e1f))
        .subject_type("user")
        .subject_tenant_id(Uuid::from_u128(home))
        .token_scopes(vec!["studio".into()])
        .bearer_token("t0ken".to_string())
        .build()
        .unwrap()
}

#[test]
fn the_voucher_is_given_once_and_never_again() {
    let first = voucher();
    // Whoever asks after the first taker -- a kit's gear after the core --
    // gets nothing, so it cannot make a proof.
    assert!(Voucher::take().is_none());
    assert!(Voucher::take().is_none());
    assert!(std::ptr::eq(first, voucher()));
}

#[test]
fn a_proof_is_the_caller_acting_in_the_tenant_it_reached() {
    let caller = person(1);
    let org = Uuid::from_u128(0xc0de);
    let reached = Reached::vouch(voucher(), &caller, org).unwrap();
    assert_eq!(reached.tenant(), org);
    assert_eq!(reached.caller().subject_tenant_id(), Uuid::from_u128(1));
    let acting = reached.acting();
    assert_eq!(acting.subject_tenant_id(), org);
    assert_eq!(acting.subject_id(), caller.subject_id());
    assert_eq!(acting.subject_type(), Some("user"));
    assert_eq!(acting.token_scopes(), caller.token_scopes());
    assert!(acting.bearer_token().is_some());
}

#[test]
fn a_proof_of_the_callers_own_home_is_the_caller_unchanged() {
    let caller = person(0xc0de);
    let reached = Reached::vouch(voucher(), &caller, Uuid::from_u128(0xc0de)).unwrap();
    assert_eq!(
        reached.acting().subject_tenant_id(),
        caller.subject_tenant_id()
    );
    assert_eq!(reached.acting().subject_id(), caller.subject_id());
}

#[test]
fn a_proof_says_nothing_of_the_token_when_printed() {
    let reached = Reached::vouch(voucher(), &person(1), Uuid::from_u128(2)).unwrap();
    assert!(!format!("{reached:?}").contains("t0ken"));
}

#[tokio::test]
async fn a_run_reaches_its_own_tenant_without_asking_and_nothing_else_without_the_core() {
    let worker = SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x7a5c))
        .subject_type("service")
        .subject_tenant_id(Uuid::from_u128(0xc0de))
        .token_scopes(vec!["*".into()])
        .build()
        .unwrap();
    let home = Reached::vouch(voucher(), &worker, Uuid::from_u128(0xc0de)).unwrap();
    let run = RunReach::vouch(voucher(), home, Some(Uuid::from_u128(0x5e1f)));
    assert_eq!(run.asked_by(), Some(Uuid::from_u128(0x5e1f)));
    let hub = ClientHub::new();
    let own = reach_for_run(&hub, &run, Uuid::from_u128(0xc0de))
        .await
        .expect("its own tenant");
    assert_eq!(own.tenant(), Uuid::from_u128(0xc0de));
    // Another tenant needs the core's check, which this hub does not have.
    assert!(matches!(
        reach_for_run(&hub, &run, Uuid::from_u128(0xbad)).await,
        Err(NotReached::Unavailable(_))
    ));
    assert!(matches!(
        reach(&hub, &worker, Uuid::from_u128(0xbad)).await,
        Err(NotReached::Unavailable(_))
    ));
}

/// A check written before the gear's identities were provided: it builds,
/// and makes a kit's gear nothing anywhere, the root least of all.
struct Bare;

#[async_trait]
impl TenantReach for Bare {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        Reached::vouch(voucher(), ctx, tenant).map_err(|e| NotReached::Unavailable(e.to_string()))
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
}

#[tokio::test]
async fn a_gears_identity_is_refused_where_the_core_makes_none() {
    let hub = ClientHub::new();
    hub.register::<dyn TenantReach>(std::sync::Arc::new(Bare));
    let root = crate::connectors::PLATFORM_ROOT_TENANT;
    let within = reach(&hub, &person(0xc0de), Uuid::from_u128(0xc0de))
        .await
        .unwrap();
    assert_eq!(
        as_gear(&hub, &within, "studio-example", root).await.err(),
        Some(NotReached::Refused(root))
    );
    assert_eq!(
        as_gear_reading_root(&hub, &within, "studio-example")
            .await
            .err(),
        Some(NotReached::Refused(root))
    );
}
