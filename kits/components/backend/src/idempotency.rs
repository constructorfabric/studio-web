//! `Idempotency-Key`: the request header that makes starting work safe to repeat.
//!
//! Every operation that answers `202` with a `run_id` starts a studio-tasks run
//! (docs/api-conventions.md D1). A client whose request timed out cannot tell
//! "never arrived" from "arrived, answer lost", so the only safe retry is one
//! the server recognises. The header is how it recognises it: its value becomes
//! the run's `idempotency_key`, and `tasks::service::TaskService::enqueue`
//! hands back the run already recorded under that key in the tenant instead of
//! queueing a second one. A replay therefore answers the same `202` with the
//! same `run_id`.
//!
//! A client sends one fresh value per user action (`crypto.randomUUID()`) and
//! reuses it only for that action's own retry. Absent, the request starts new
//! work every time, exactly as before.
//!
//! The core's `idempotency` module, as this kit's crate needs it: the same
//! rule, the same words and the same error type on the wire, so a bad key is
//! refused here exactly as a core gear refuses it (the rule's tests are the
//! workspace's shared ones, `studio_test_support::idempotency`).

use axum::http::HeaderMap;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::ParamSpec;
use toolkit_canonical_errors::resource_error;

/// The header name, as the OpenAPI document and the portals spell it.
pub const HEADER: &str = "Idempotency-Key";

/// Longest key accepted. A UUID is 36; the ceiling exists so a key cannot be
/// used to park arbitrary text in the run table.
pub const MAX_LEN: usize = 255;

/// A malformed `Idempotency-Key`: the caller's to fix, never a server fault.
#[resource_error(gts_id!("cf.studio._.idempotency.v1~"))]
pub struct IdempotencyKeyError;

/// The key a request carries, validated: `Ok(None)` when it carries none.
///
/// Trimmed, then 1–255 visible ASCII characters (`!`..=`~`). A header that is
/// present but empty, too long, not ASCII, or sent twice is a 400
/// `invalid_argument` rather than a silently ignored key — a client that meant
/// to make its retry safe and did not is exactly the client that must hear it.
pub fn key(headers: &HeaderMap) -> ApiResult<Option<String>> {
    parse(headers).map_err(|why| {
        IdempotencyKeyError::invalid_argument()
            .with_field_violation(HEADER, why, "INVALID_IDEMPOTENCY_KEY")
            .create()
    })
}

/// [`key`] without the error type, so the rule can be tested on its own.
fn parse(headers: &HeaderMap) -> Result<Option<String>, &'static str> {
    let mut values = headers.get_all(HEADER).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err("send Idempotency-Key once");
    }
    let raw = value
        .to_str()
        .map_err(|_| "Idempotency-Key must be visible ASCII")?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Idempotency-Key must not be empty");
    }
    if trimmed.len() > MAX_LEN {
        return Err("Idempotency-Key is at most 255 characters");
    }
    if !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Idempotency-Key must be visible ASCII, without spaces");
    }
    Ok(Some(trimmed.to_owned()))
}

/// The header, declared on an operation: `.param(idempotency::param())`.
pub fn param() -> ParamSpec {
    ParamSpec::header(HEADER).description(
        "Optional. One fresh value per user action (a UUID), reused only for that action's \
         own retry. A repeat with the same key in the same tenant answers the same 202 and \
         the same run_id instead of starting the work again. Trimmed; 1-255 visible ASCII \
         characters, otherwise 400 invalid_argument.",
    )
}

#[cfg(test)]
mod tests {
    use studio_test_support::idempotency::{assert_key_rule, headers_with};

    use super::*;

    /// This copy holds the core's rule, checked by the workspace's shared
    /// helper (the copy's own words, not only the core's tests).
    #[test]
    fn the_header_is_read_by_the_rule() {
        assert_key_rule(parse, MAX_LEN);
    }

    #[test]
    fn a_bad_key_is_refused_and_a_good_one_passes() {
        assert!(key(&headers_with(&[" "])).is_err());
        assert!(matches!(key(&headers_with(&["abc"])), Ok(Some(k)) if k == "abc"));
    }
}
