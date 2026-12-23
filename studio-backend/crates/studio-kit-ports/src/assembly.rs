//! The assembly strategies the kits provide (ADR-0074): the ways of
//! assembling a product a kit's manifest declares (`assembly_strategy`), as
//! the core's kit registry reads them, for the kit that assembles a product
//! (the product kit's studio-product).
//!
//! The core answers [`AssemblyStrategies`] once, with
//! `inventory::submit! { AssemblyStrategiesCore(&...) }`, so a kit's gear may
//! read it before any core gear has started and in an assembly without the
//! core's kit registry (studio-kits): the built-in kits' manifests are the
//! core's, compiled in. In a build that links no core, [`builtin`] answers
//! none and [`applying`] `None`.

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::claims::KitRefused;

/// The service contracts a strategy may speak: `gears-matcher/v1` is the
/// gears-matcher service's.
pub const STRATEGY_CONTRACTS: &[&str] = &["gears-matcher/v1"];

/// The connector provider a strategy's service is connected with (the
/// product kit's driver of that name, registered with studio-connector): its
/// address and secret, never the manifest.
pub const SERVICE_PROVIDER: &str = "assembly-service";

/// The option of a [`SERVICE_PROVIDER`] connection naming the strategy it
/// serves.
pub const SERVICE_STRATEGY_OPTION: &str = "strategy";

/// A way of assembling a product that a kit provides: its manifest's
/// `assembly_strategy`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProvidedStrategy {
    /// The kit that provides it.
    pub kit: String,
    pub id: String,
    pub name: String,
    pub description: String,
    /// The contract of the service that runs it (`gears-matcher/v1`); `None`
    /// for a strategy the assembling kit runs itself (`spec_mapping`).
    pub service: Option<String>,
}

impl ProvidedStrategy {
    /// Whether this Studio can call the strategy's service: none, or one of
    /// [`STRATEGY_CONTRACTS`].
    pub fn speaks_a_known_contract(&self) -> bool {
        self.service
            .as_deref()
            .is_none_or(|c| STRATEGY_CONTRACTS.contains(&c))
    }
}

/// The core's reading of the kits' strategies.
#[async_trait]
pub trait AssemblyStrategies: Send + Sync + 'static {
    /// The strategies the built-in kits `slugs` provide, in the order given;
    /// a slug that is not a built-in kit, or a kit that declares none,
    /// provides none.
    fn builtin(&self, slugs: &[String]) -> Vec<ProvidedStrategy>;

    /// The strategy `id` a built-in kit provides, if one does. Provided as
    /// none.
    fn builtin_strategy(&self, _id: &str) -> Option<ProvidedStrategy> {
        None
    }

    /// The strategies the kits that apply where `tenant` is (a project or an
    /// organization `ctx` was shown to reach) provide: the built-in kits' and,
    /// for an organization's own kit, its manifest at the version installed.
    /// `None` when the core's kit registry is not in the assembly: nothing is
    /// installed then.
    async fn applying(
        &self,
        hub: &ClientHub,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> Option<anyhow::Result<Vec<ProvidedStrategy>>>;

    /// The refusal of a write that needs the built-in kit `kit` where it does
    /// not apply: `KIT_NOT_INSTALLED`, as the claimed routes answer it.
    fn not_installed(&self, kit: &str) -> KitRefused;
}

/// The core's [`AssemblyStrategies`], submitted once by the core.
pub struct AssemblyStrategiesCore(pub &'static dyn AssemblyStrategies);

inventory::collect!(AssemblyStrategiesCore);

fn core() -> Option<&'static dyn AssemblyStrategies> {
    inventory::iter::<AssemblyStrategiesCore>
        .into_iter()
        .next()
        .map(|c| c.0)
}

/// [`AssemblyStrategies::builtin`]; none in a build without the core.
pub fn builtin(slugs: &[String]) -> Vec<ProvidedStrategy> {
    core().map(|c| c.builtin(slugs)).unwrap_or_default()
}

/// [`AssemblyStrategies::builtin_strategy`]; none in a build without the core.
pub fn builtin_strategy(id: &str) -> Option<ProvidedStrategy> {
    core().and_then(|c| c.builtin_strategy(id))
}

/// [`AssemblyStrategies::applying`]; `None` in a build without the core.
pub async fn applying(
    hub: &ClientHub,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> Option<anyhow::Result<Vec<ProvidedStrategy>>> {
    core()?.applying(hub, ctx, tenant).await
}

/// [`AssemblyStrategies::not_installed`]; `None` in a build without the
/// core, whose caller answers in its own words.
pub fn not_installed(kit: &str) -> Option<KitRefused> {
    core().map(|c| c.not_installed(kit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strategy(service: Option<&str>) -> ProvidedStrategy {
        ProvidedStrategy {
            kit: "k".into(),
            id: "s".into(),
            name: "S".into(),
            description: String::new(),
            service: service.map(str::to_owned),
        }
    }

    #[test]
    fn a_strategy_is_callable_with_no_service_or_a_known_contract() {
        assert!(strategy(None).speaks_a_known_contract());
        assert!(strategy(Some("gears-matcher/v1")).speaks_a_known_contract());
        assert!(!strategy(Some("someone-else/v9")).speaks_a_known_contract());
    }
}
