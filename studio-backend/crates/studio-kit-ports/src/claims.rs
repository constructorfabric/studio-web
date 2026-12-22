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
//!
//! What a route does not claim but a handler needs, it asks of [`KitGate`]
//! (also published by studio-kits): whether a kit applies where the call
//! acts, and the same `KIT_NOT_INSTALLED` answer when it does not.

/// The core's check of the claimed write routes.
pub trait RouteClaims: Send + Sync + 'static {
    /// `router` with `gear`'s claimed write routes checked on the way in.
    /// Only `gear`'s claims are looked at, so a layer that also wraps another
    /// gear's routes leaves them alone.
    fn with_claimed_routes(&self, router: axum::Router, gear: &'static str) -> axum::Router;
}

/// The `failed_precondition` reason a call answers where a kit it needs does
/// not apply (ADR-0071 §4): studio-kits' one shared answer.
pub const KIT_NOT_INSTALLED: &str = "KIT_NOT_INSTALLED";

/// Why a call is refused for a kit, as the core answers it.
#[derive(Debug)]
pub struct KitRefused {
    /// [`KIT_NOT_INSTALLED`], or `UNAVAILABLE` when whether the kit applies
    /// could not be read.
    pub code: &'static str,
    /// The sentence a person reads: which kit, and where it is installed or
    /// switched on.
    pub detail: String,
    /// The REST answer: 400 `failed_precondition` with [`KIT_NOT_INSTALLED`]
    /// and the kit's slug as the violation's subject, or 503.
    pub problem: toolkit_canonical_errors::CanonicalError,
}

/// Whether a kit applies where a call acts: what a kit's gear asks before it
/// does what only another kit (or its own) brings. Published on the
/// ClientHub by the core's studio-kits, which answers it from the
/// deployment's composition and the effective kits of the organization or
/// project.
#[async_trait::async_trait]
pub trait KitGate: Send + Sync + 'static {
    /// Whether `kit` applies where `tenant` (a project or an organization)
    /// is, by its effective kits.
    async fn applies(
        &self,
        ctx: &toolkit_security::SecurityContext,
        tenant: uuid::Uuid,
        kit: &str,
    ) -> anyhow::Result<bool>;

    /// `Ok` where `kit` runs in this deployment and applies where `tenant`
    /// is; otherwise the core's refusal.
    async fn require(
        &self,
        ctx: &toolkit_security::SecurityContext,
        tenant: uuid::Uuid,
        kit: &str,
    ) -> Result<(), KitRefused>;
}

/// Whether a gear's sync reads one type where a tenant is (ADR-0071 §4): a
/// kit that claims the type with `sync_only_with_kit` wants it synced only
/// where it applies. Published on the ClientHub by the core's studio-kits;
/// absent, a sync reads everything. Asked by the sync in the Project Git
/// kit's crate (#1201).
#[async_trait::async_trait]
pub trait SyncClaims: Send + Sync + 'static {
    /// Whether `gear`'s sync reads `type_id` where `tenant` is: always,
    /// unless the kit claiming it opted in and does not apply there.
    async fn sync_wanted(
        &self,
        ctx: &toolkit_security::SecurityContext,
        tenant: uuid::Uuid,
        gear: &str,
        type_id: &str,
    ) -> bool;
}
