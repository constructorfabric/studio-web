//! A kit's claimed write routes (ADR-0071 §4), as a kit's gear puts the check
//! on its router.
//!
//! A kit's `kit.json` claims some of its gear's write routes; where the kit
//! does not apply (not installed for the organization or project a request
//! names), such a route answers `KIT_NOT_INSTALLED` before its handler runs.
//! The claims and the check are the core's (studio-kits); it publishes
//! [`RouteClaims`] on the ClientHub at `init`, so it is there for every gear's
//! REST phase. A kit's gear puts it on its router as the last thing its
//! `register_rest` does:
//!
//! ```ignore
//! let claims = ctx.client_hub().get::<dyn RouteClaims>()?;
//! Ok(claims.with_claimed_routes(router, "studio-spec-graph"))
//! ```
//!
//! A gear whose kit claims write routes refuses to start without it: a write
//! the kit claims is never left unchecked.

/// The core's check of the claimed write routes.
pub trait RouteClaims: Send + Sync + 'static {
    /// `router` with `gear`'s claimed write routes checked on the way in.
    /// Only `gear`'s claims are looked at, so a layer that also wraps another
    /// gear's routes leaves them alone.
    fn with_claimed_routes(&self, router: axum::Router, gear: &'static str) -> axum::Router;
}
