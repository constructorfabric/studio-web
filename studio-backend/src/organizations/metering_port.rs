//! The cost metering port (ADR-0079 §4): what an organization spent, as the
//! kits that meter it say, for the metrics board's money half.
//!
//! A kit's gear registers its meter in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::metering::CostMeter {
//!         gear: "studio-usage",
//!         order: 10,
//!         source: &UsageMeter,
//!     }
//! }
//! ```
//!
//! A meter says whether the caller may see the organization's costs, and
//! what was spent over a window: each metered item's tenant, its cost (`None`
//! when it has no price) and its name. Only the organization's own money is
//! metered here: what people pay with their own keys is the meter's to leave
//! out.

use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

// The meter a kit registers, and what it says, are the metering port's
// (`studio_kit_ports::metering`): the core collects them here.
#[cfg(test)]
pub use studio_kit_ports::metering::MeteredItem;
pub use studio_kit_ports::metering::{CostMeter, MeterSource, Metered};

/// Every registered meter, lowest `order` first, then by gear.
pub fn registered() -> Vec<&'static CostMeter> {
    let mut out: Vec<&'static CostMeter> = inventory::iter::<CostMeter>
        .into_iter()
        .filter(|m| crate::composition::contributes(m.gear))
        .collect();
    out.sort_by(|a, b| a.order.cmp(&b.order).then(a.gear.cmp(b.gear)));
    out
}

/// The meters through which `ctx` may see `org`'s costs, in order; none when
/// the costs are not the caller's to see.
pub async fn viewable(
    hub: &ClientHub,
    ctx: &SecurityContext,
    org: Uuid,
) -> Vec<&'static CostMeter> {
    let meters = registered();
    let may =
        futures_util::future::join_all(meters.iter().map(|m| m.source.may_view(hub, ctx, org)))
            .await;
    meters
        .into_iter()
        .zip(may)
        .filter_map(|(m, may)| may.then_some(m))
        .collect()
}

/// What `meters` say was spent over each of `periods`, in their order,
/// together: per period, the first meter's currency and every meter's items.
/// Each meter is asked once for all the periods, so it can share its gate,
/// its walk of the tree and each tenant's reach between them. A meter that
/// cannot say makes every period unreadable.
pub async fn spent_periods(
    meters: &[&'static CostMeter],
    hub: &ClientHub,
    ctx: &SecurityContext,
    org: Uuid,
    periods: &[(OffsetDateTime, OffsetDateTime)],
) -> anyhow::Result<Vec<Metered>> {
    let parts = futures_util::future::join_all(
        meters
            .iter()
            .map(|m| m.source.spent_periods(hub, ctx, org, periods)),
    )
    .await;
    let mut out: Option<Vec<Metered>> = None;
    for part in parts {
        let part = part?;
        anyhow::ensure!(
            part.len() == periods.len(),
            "a meter said {} periods of {}",
            part.len(),
            periods.len()
        );
        match out.as_mut() {
            None => out = Some(part),
            Some(all) => {
                for (all, part) in all.iter_mut().zip(part) {
                    all.items.extend(part.items);
                }
            }
        }
    }
    Ok(out.unwrap_or_else(|| periods.iter().map(|_| Metered::default()).collect()))
}
