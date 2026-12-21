//! The project status port (ADR-0079 §4): what a project's status and its
//! delivery path read from the kits, collected without naming them.
//!
//! A kit's gear registers its contributor in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::status::StatusContributor {
//!         gear: "studio-documents",
//!         order: 10,
//!         source: &DocumentsStatus,
//!     }
//! }
//! ```
//!
//! Every contributor is asked side by side, as this gear's service identity
//! in the project's organization ([`super::status_read::service_ctx`]), and
//! answers the facts it owns in a [`StatusPart`]; a fact it does not own or
//! could not read stays `None`, which the status words as not known. Parts
//! are merged lowest `order` first, and the first contributor to say a fact
//! says it.

use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// What a kit's gear registers and answers: the project status port's
/// (`studio_kit_ports::status`), moved there for the kits' own crates
/// (#1201). This module keeps how the contributions are read and merged.
pub use studio_kit_ports::status::{StatusContributor, StatusPart, StatusSource};

/// Every registered contributor, lowest `order` first, then by gear.
pub fn registered() -> Vec<&'static StatusContributor> {
    let mut out: Vec<&'static StatusContributor> = inventory::iter::<StatusContributor>
        .into_iter()
        .filter(|c| crate::composition::contributes(c.gear))
        .collect();
    out.sort_by(|a, b| a.order.cmp(&b.order).then(a.gear.cmp(b.gear)));
    out
}

/// Every contributor's part, read side by side and merged in order.
pub async fn read_all(hub: &ClientHub, ctx: &SecurityContext, project: Uuid) -> StatusPart {
    let contributors = registered();
    let parts = futures_util::future::join_all(
        contributors
            .iter()
            .map(|c| c.source.read(hub, ctx, project)),
    )
    .await;
    let mut out = StatusPart::default();
    for part in parts {
        out.absorb(part);
    }
    out
}
