//! The model request hook fails closed (#1223).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use studio_kit_ports::model_guard::{
    GUARD_FAILED, GUARD_MISSING, GuardDecision, ModelRequest, ModelRequestGuard, ModelRoute,
};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::Guard;

fn person() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x7A5))
        .subject_tenant_id(Uuid::from_u128(0x0A))
        .build()
        .expect("a context")
}

fn request(model: &str) -> ModelRequest<'_> {
    ModelRequest::new(ModelRoute::Agent, "anthropic", Some(model), None, b"{}")
}

enum Answer {
    Allow,
    Refuse,
    Fail,
    Hang,
}

struct Fixed(Answer);

#[async_trait]
impl ModelRequestGuard for Fixed {
    async fn check(
        &self,
        _ctx: &SecurityContext,
        _request: &ModelRequest<'_>,
    ) -> anyhow::Result<GuardDecision> {
        match self.0 {
            Answer::Allow => Ok(GuardDecision::Allow),
            Answer::Refuse => Ok(GuardDecision::refuse("RULE_SAYS_NO", "no")),
            Answer::Fail => Err(anyhow::anyhow!("the rules could not be read")),
            Answer::Hang => {
                tokio::time::sleep(Duration::from_secs(60)).await;
                Ok(GuardDecision::Allow)
            }
        }
    }
}

fn with(answer: Answer, required: bool) -> Guard {
    Guard::fixed(Some(Arc::new(Fixed(answer))), required).with_timeout(Duration::from_millis(50))
}

#[tokio::test]
async fn an_allowing_guard_lets_the_request_go() {
    assert_eq!(
        with(Answer::Allow, true)
            .check(&person(), &request("m"))
            .await,
        Ok(())
    );
}

#[tokio::test]
async fn a_refusal_carries_the_rules_code() {
    let refusal = with(Answer::Refuse, false)
        .check(&person(), &request("m"))
        .await
        .unwrap_err();
    assert_eq!(
        (refusal.status, refusal.code.as_str()),
        (403, "RULE_SAYS_NO")
    );
}

/// A guard that errs or hangs refuses, whether the edition requires the hook
/// or not: a guard that is there is never skipped.
#[tokio::test]
async fn a_failing_or_silent_guard_refuses() {
    for required in [true, false] {
        for answer in [Answer::Fail, Answer::Hang] {
            let refusal = with(answer, required)
                .check(&person(), &request("m"))
                .await
                .unwrap_err();
            assert_eq!((refusal.status, refusal.code.as_str()), (503, GUARD_FAILED));
        }
    }
}

/// No guard: refused where the edition guarantees the hook, let through
/// where it does not (the Studio edition's behaviour today).
#[tokio::test]
async fn no_guard_is_refused_only_where_the_hook_is_required() {
    let refusal = Guard::fixed(None, true)
        .check(&person(), &request("m"))
        .await
        .unwrap_err();
    assert_eq!(
        (refusal.status, refusal.code.as_str()),
        (503, GUARD_MISSING)
    );
    assert_eq!(
        Guard::fixed(None, false)
            .check(&person(), &request("m"))
            .await,
        Ok(())
    );
    assert_eq!(Guard::none().check(&person(), &request("m")).await, Ok(()));
}

/// The body is read whole only when somebody has to judge it.
#[test]
fn the_body_is_read_when_a_guard_is_there_or_required() {
    assert!(!Guard::none().reads_body());
    assert!(Guard::fixed(None, true).reads_body());
    assert!(with(Answer::Allow, false).reads_body());
}
