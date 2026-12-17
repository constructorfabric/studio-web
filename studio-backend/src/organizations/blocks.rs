//! The core's Overview port (ADR-0079 §4): the blocks an organization's
//! Overview shows are the kits', and the core only collects them.
//!
//! A kit's gear registers its block in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::overview::OverviewBlock {
//!         kit: "org-costs",
//!         gear: "studio-usage",
//!         id: "spend",
//!         order: 10,
//!         level: studio_kit_ports::overview::Level::Organization,
//!         source: &SpendBlock,
//!     }
//! }
//! ```
//!
//! studio-organizations names no kit's gear: it reads the organization's
//! tree (workspaces, projects, members, background runs), asks every block
//! registered for the level whose kit applies to the organization, and
//! returns them in `blocks`, lowest `order` first. A block of a kit not
//! installed for the organization is not asked and not shown.
//!
//! **What a block gives back** ([`BlockAnswer`]):
//!
//! - a **tile**: a title, a figure, quieter lines and where its figures come
//!   from, in the kit's own words ([`Words`](studio_kit_ports::overview::Words)) with the numbers as arguments
//!   the portal formats ([`LineDto`]) -- so the portal draws any kit's tile
//!   without knowing the kit;
//! - **needs**: what waits on the organization's leaders, worded the same way;
//! - **signals** the core's own rules read: spend and stuck work per project
//!   (a project's health and its workspace's place in the list), and who was
//!   seen at work (who is idle);
//! - **data**: the block's figures as JSON, for a screen that wants more
//!   than the tile.
//!
//! A block is asked in two steps, so its reads do not wait on the core's:
//! [`BlockSource::prepare`] starts with the organization alone, beside the
//! core's reads of the tree; [`BlockSource::answer`] gets the tree.

use std::collections::BTreeMap;

use serde_json::Value;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;

pub use super::overview::{STUCK_DAYS, median};
// What a kit's block reads of the tree, re-exported for the tests that build one.
#[cfg(test)]
pub use super::overview::{Row, windows};
pub use super::status::Kits;
// The block a kit registers, what it is given and what it answers are the
// Overview port's (`studio_kit_ports::overview`); the core collects them here.
pub use studio_kit_ports::overview::{
    Activity, BlockAnswer, BlockAt, BlockNeedDto, BlockScope, BlockSource, DetailRowDto,
    DetailsDto, ItemsDto, Level, LineDto, LinkDto, OverviewBlock, OverviewItemDto, Prepared,
    Signals, TileDto, english, words,
};

/// Every registered block of `level`, lowest `order` first, then by id.
pub fn registered(level: Level) -> Vec<&'static OverviewBlock> {
    let mut out: Vec<&'static OverviewBlock> = inventory::iter::<OverviewBlock>
        .into_iter()
        .filter(|b| b.level == level)
        .filter(|b| crate::composition::contributes(b.gear) && crate::composition::kit_on(b.kit))
        .collect();
    out.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then(a.kit.cmp(b.kit))
            .then(a.id.cmp(b.id))
    });
    out
}

/// The blocks of `level` that apply where `kits` are installed.
pub fn applicable(level: Level, kits: &Kits) -> Vec<&'static OverviewBlock> {
    registered(level)
        .into_iter()
        .filter(|b| kits.has(Some(b.kit)))
        .collect()
}

/// Every block's signals, merged: the first block to say spend says it,
/// stuck work adds up, and anyone unknown makes idleness unknown.
pub fn merge(signals: impl IntoIterator<Item = Signals>) -> Signals {
    let mut out = Signals::default();
    for s in signals {
        if out.spend.is_none() {
            out.spend = s.spend;
            out.previous = s.previous;
            out.currency = s.currency;
        }
        if let Some(stuck) = s.stuck {
            let into = out.stuck.get_or_insert_with(BTreeMap::new);
            for (k, n) in stuck {
                *into.entry(k).or_default() += n;
            }
        }
        out.activity = match (out.activity, s.activity) {
            (Activity::Unknown, _) | (_, Activity::Unknown) => Activity::Unknown,
            (Activity::Silent, other) | (other, Activity::Silent) => other,
            (Activity::Seen(mut a), Activity::Seen(b)) => {
                a.extend(b);
                Activity::Seen(a)
            }
        };
    }
    out
}

/// Every block's [`BlockSource::prepare`], side by side, in the blocks' order.
pub async fn prepare_all(
    blocks: &[&'static OverviewBlock],
    hub: &ClientHub,
    ctx: &SecurityContext,
    at: &BlockAt,
) -> Vec<Prepared> {
    futures_util::future::join_all(blocks.iter().map(|b| b.source.prepare(hub, ctx, at))).await
}

/// Every block's [`BlockSource::answer`], side by side, in the blocks'
/// order; a block that answers `None` is left out.
pub async fn answer_all(
    blocks: &[&'static OverviewBlock],
    prepared: Vec<Prepared>,
    hub: &ClientHub,
    ctx: &SecurityContext,
    scope: &BlockScope<'_>,
) -> Vec<(&'static OverviewBlock, BlockAnswer)> {
    let answers =
        futures_util::future::join_all(blocks.iter().zip(prepared).map(|(b, p)| async move {
            b.source.answer(hub, ctx, p, scope).await.map(|a| (*b, a))
        }))
        .await;
    answers.into_iter().flatten().collect()
}

// ── What the portal draws ────────────────────────────────────────────────────

/// One block of the overview, as the portal reads it.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct OverviewBlockDto {
    pub kit: String,
    pub id: String,
    pub order: u16,
    /// Null for a block with nothing to draw on its own (its needs still are).
    pub tile: Option<TileDto>,
    pub needs: Vec<BlockNeedDto>,
    /// The block's figures, the kit's own shape.
    pub data: Value,
}

impl OverviewBlockDto {
    pub fn of(block: &OverviewBlock, answer: BlockAnswer) -> Self {
        Self {
            kit: block.kit.to_owned(),
            id: block.id.to_owned(),
            order: block.order,
            tile: answer.tile,
            needs: answer.needs,
            data: answer.data,
        }
    }
}

#[cfg(test)]
#[path = "blocks_tests.rs"]
mod tests;
