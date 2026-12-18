//! Who may use the schedules routes: a platform administrator, and nobody
//! else. Each handler is asked directly, with no database behind the gear, so
//! an administrator gets as far as the service (503) and anyone else stops at
//! the gate (403) before it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::http::HeaderMap;
use axum::response::IntoResponse;

use super::*;

/// A platform administrator: a membership of the platform root.
const ADMIN: u128 = 0xad;
/// An organization's owner, and nothing on the platform.
const OWNER: u128 = 0x0e;
const ORG: Uuid = Uuid::from_u128(0x0a6);

/// studio-user's answer: only `ADMIN` administers the platform; `OWNER`
/// administers its organization.
struct Authority;

#[async_trait::async_trait]
impl crate::user_profile::OrgAuthority for Authority {
    async fn may_administer(&self, ctx: &SecurityContext, org: Uuid, _privilege: &str) -> bool {
        org == ORG && ctx.subject_id().as_u128() == OWNER
    }
    async fn may_dispose(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        org == ORG && ctx.subject_id().as_u128() == OWNER
    }
    async fn may_administer_platform(&self, ctx: &SecurityContext) -> bool {
        ctx.subject_id().as_u128() == ADMIN
    }
}

fn scheduler(with_authority: bool) -> Scheduler {
    let hub = Arc::new(ClientHub::new());
    if with_authority {
        hub.register_scoped::<dyn crate::user_profile::OrgAuthority>(
            ClientScope::gts_id(crate::user_profile::IDENTITY_INSTANCE_ID),
            Arc::new(Authority),
        );
    }
    Scheduler::new(None, hub)
}

/// A caller whose token names `home`.
fn caller(id: u128, home: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(id))
        .subject_tenant_id(home)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .unwrap()
}

fn status<T>(answer: ApiResult<T>) -> StatusCode {
    match answer {
        Ok(_) => StatusCode::OK,
        Err(e) => e.into_response().status(),
    }
}

fn create_request() -> CreateScheduleRequest {
    CreateScheduleRequest {
        name: "nightly".to_owned(),
        task_type: "notify.deliver".to_owned(),
        payload: Some(serde_json::json!({ "organization_id": ORG })),
        expression_kind: "cron".to_owned(),
        expression: "0 3 * * *".to_owned(),
        timezone: None,
        concurrency: None,
        missed_policy: None,
        max_catch_up_runs: None,
        enabled: None,
    }
}

fn patch_request() -> PatchScheduleRequest {
    PatchScheduleRequest {
        expression_kind: None,
        expression: None,
        timezone: None,
        concurrency: None,
        missed_policy: None,
        max_catch_up_runs: None,
        enabled: Some(false),
        payload: Some(serde_json::json!({ "organization_id": ORG })),
    }
}

/// What every route answers `ctx`, in route order: list, get, create, patch,
/// delete, run-now.
async fn every_route(
    scheduler: &Scheduler,
    ctx: &SecurityContext,
) -> Vec<(&'static str, StatusCode)> {
    let id = Uuid::from_u128(0x5c);
    let ext = || (Extension(ctx.clone()), Extension(scheduler.clone()));
    let mut out = Vec::new();
    let (c, s) = ext();
    out.push(("list", status(list_schedules(c, s).await)));
    let (c, s) = ext();
    out.push(("get", status(get_schedule(c, s, Path(id)).await)));
    let (c, s) = ext();
    out.push((
        "create",
        status(create_schedule(c, s, Json(create_request())).await),
    ));
    let (c, s) = ext();
    out.push((
        "patch",
        status(patch_schedule(c, s, Path(id), Json(patch_request())).await),
    ));
    let (c, s) = ext();
    out.push(("delete", status(delete_schedule(c, s, Path(id)).await)));
    let (c, s) = ext();
    out.push((
        "run-now",
        status(run_now(c, s, Path(id), HeaderMap::new()).await),
    ));
    out
}

/// A signed-in person who is not a platform administrator is refused every
/// route, whatever their token's tenant and whatever they administer.
#[tokio::test]
async fn a_caller_who_is_not_a_platform_administrator_is_refused_every_route() {
    let scheduler = scheduler(true);
    for ctx in [
        caller(0x1, ORG),
        caller(OWNER, ORG),
        // The platform root as the token's tenant is not a membership of it.
        caller(0x1, Uuid::from_u128(1)),
    ] {
        for (route, code) in every_route(&scheduler, &ctx).await {
            assert_eq!(code, StatusCode::FORBIDDEN, "{route}");
        }
    }
}

/// A platform administrator passes the gate on every route: here, with no
/// database, as far as the service's own answer.
#[tokio::test]
async fn a_platform_administrator_reaches_every_route() {
    let scheduler = scheduler(true);
    for (route, code) in every_route(&scheduler, &caller(ADMIN, ORG)).await {
        assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE, "{route}");
    }
}

/// Without studio-user there is nobody to ask, and nobody is a platform
/// administrator.
#[tokio::test]
async fn without_studio_user_every_route_refuses() {
    let scheduler = scheduler(false);
    for (route, code) in every_route(&scheduler, &caller(ADMIN, ORG)).await {
        assert_eq!(code, StatusCode::FORBIDDEN, "{route}");
    }
}
