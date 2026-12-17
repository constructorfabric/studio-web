//! `Idempotency-Key`, as the image routes declare it: the core's
//! `idempotency::param`, as this kit's crate needs it (a kit names the ports
//! and external crates only), in the same words, so the OpenAPI document says
//! the same of the header whichever gear serves the route.

use toolkit::api::operation_builder::ParamSpec;

/// The header name, as the OpenAPI document and the portals spell it.
pub const HEADER: &str = "Idempotency-Key";

/// The header, declared on an operation: `.param(idempotency::param())`.
pub fn param() -> ParamSpec {
    ParamSpec::header(HEADER).description(
        "Optional. One fresh value per user action (a UUID), reused only for that action's \
         own retry. A repeat with the same key in the same tenant answers the same 202 and \
         the same run_id instead of starting the work again. Trimmed; 1-255 visible ASCII \
         characters, otherwise 400 invalid_argument.",
    )
}
