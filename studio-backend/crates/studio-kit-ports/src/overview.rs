//! The Overview port (ADR-0079 §4): the blocks an organization's Overview
//! shows are the kits', and the core only collects them.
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
//! The core's studio-organizations names no kit's gear: it reads the
//! organization's tree (workspaces, projects, members, background runs), asks
//! every block registered for the level whose kit applies to the
//! organization, and returns them lowest `order` first. A block of a kit not
//! installed for the organization is not asked and not shown.
//!
//! **What a block gives back** ([`BlockAnswer`]): a **tile** in the kit's own
//! words ([`Words`]) with the numbers as arguments the portal formats
//! ([`LineDto`]); **needs**, what waits on the organization's leaders;
//! **signals** the core's own rules read (spend and stuck work per project,
//! who was seen at work); and **data**, the block's figures as JSON.
//!
//! A block is asked in two steps, so its reads do not wait on the core's:
//! [`BlockSource::prepare`] starts with the organization alone, beside the
//! core's reads of the tree; [`BlockSource::answer`] gets the tree
//! ([`BlockScope`]).

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use serde_json::Value;
use time::{Date, Duration, Month, OffsetDateTime, UtcOffset};
use toolkit::client_hub::ClientHub;
use toolkit_macros::api_dto;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// Where a block is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Organization › Overview.
    Organization,
    /// Project › Overview (not collected yet: the project's status still
    /// composes its kits' parts itself).
    Project,
}

/// A block, registered by the kit gear that computes it.
pub struct OverviewBlock {
    /// The kit it belongs to: shown only where that kit is installed.
    pub kit: &'static str,
    /// The gear that computes it (`studio-usage`), for logs.
    pub gear: &'static str,
    /// Its name inside the kit (`spend`); `kit/id` is unique.
    pub id: &'static str,
    /// Where it stands among the blocks, lowest first.
    pub order: u16,
    pub level: Level,
    pub source: &'static dyn BlockSource,
}

inventory::collect!(OverviewBlock);

// ── The organization, as the core read it ───────────────────────────────────

/// A workspace's or project's row of the organization, as the core's
/// overview read it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub id: Uuid,
    pub name: String,
    /// The project's workspace; `None` on a workspace's own row.
    pub workspace: Option<Uuid>,
    pub specs: Option<u32>,
    pub specs_failing: Option<u32>,
    pub open_findings: Option<u32>,
    pub pulls_open: Option<u32>,
    pub pulls_merged: Option<u32>,
    /// The newest event the Activity feed lists, RFC 3339.
    pub last_at: Option<String>,
    /// The phase Project lifecycle has the project in.
    pub phase: Option<String>,
}

/// One active member of an organization: the person, and every sign-in
/// subject that is theirs.
///
/// The subjects are carried because an access-config grant names a token
/// subject, not a person (`set_owner_grant`). Matching a grant against the
/// person's whole set is what makes a person with two logins one head, not
/// two, and a grant written through either login still theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterMember {
    pub person: String,
    pub subjects: Vec<String>,
}

/// Spend growing by this share or more is news.
pub const GROWTH_ALERT: f64 = 0.2;

/// A span of time, `[from, to)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub from: OffsetDateTime,
    pub to: OffsetDateTime,
}

/// The periods the overview compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Windows {
    /// The last 30 days, today included.
    pub current: Period,
    /// The same 30 days one month earlier.
    pub previous: Period,
    /// This month so far, today included.
    pub month: Period,
    pub elapsed_days: u32,
    pub month_days: u32,
}

fn midnight(d: Date) -> OffsetDateTime {
    d.midnight().assume_utc()
}

/// The periods the overview compares, in UTC days.
pub fn windows(now: OffsetDateTime) -> Windows {
    let today = now.to_offset(UtcOffset::UTC).date();
    let to = midnight(today) + Duration::days(1);
    // One month back; the 31st after a shorter month is that month's last day.
    let (year, month) = match today.month() {
        Month::January => (today.year() - 1, Month::December),
        m => (today.year(), m.previous()),
    };
    let day = today.day().min(month.length(year));
    let prev_to = Date::from_calendar_date(year, month, day)
        .map(midnight)
        .unwrap_or(to - Duration::days(30))
        + Duration::days(1);
    let first = today.replace_day(1).unwrap_or(today);
    Windows {
        current: Period {
            from: to - Duration::days(30),
            to,
        },
        previous: Period {
            from: prev_to - Duration::days(30),
            to: prev_to,
        },
        month: Period {
            from: midnight(first),
            to,
        },
        elapsed_days: u32::from(today.day()),
        month_days: u32::from(today.month().length(today.year())),
    }
}

/// How much `current` grew against `previous`, as a share; `None` when there
/// was nothing before to grow from.
pub fn growth(current: f64, previous: f64) -> Option<f64> {
    (previous > 0.0).then(|| (current - previous) / previous)
}

/// What a block is asked for before the tree is read.
#[derive(Clone, Copy, Debug)]
pub struct BlockAt {
    pub organization: Uuid,
    /// The periods the overview compares.
    pub windows: Windows,
    pub now: OffsetDateTime,
    /// Only the signals one project's health reads (`project-status`): no
    /// tile, no needs, and nothing read only for them.
    pub health_only: bool,
}

/// The organization as the core read it, for a block's answer.
pub struct BlockScope<'a> {
    pub at: &'a BlockAt,
    pub organization_name: &'a str,
    /// The workspaces' and projects' rows; one project's alone when
    /// [`BlockAt::health_only`].
    pub rows: &'a [Row],
    /// Every tenant's name a figure can be keyed by: the organization, its
    /// workspaces and projects.
    pub places: &'a BTreeMap<String, String>,
    /// The organization's active members; `None` when they could not be read.
    pub members: Option<&'a [RosterMember]>,
    /// Person id to display name.
    pub names: &'a BTreeMap<String, String>,
}

impl BlockScope<'_> {
    /// The project rows (not the workspaces').
    pub fn projects(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|r| r.workspace.is_some())
    }
}

/// What a block read before the tree was in, handed back to its answer.
pub type Prepared = Box<dyn Any + Send + Sync>;

#[async_trait]
pub trait BlockSource: Send + Sync {
    /// Reads that need only the organization, started beside the core's.
    async fn prepare(&self, _hub: &ClientHub, _ctx: &SecurityContext, _at: &BlockAt) -> Prepared {
        Box::new(())
    }

    /// The block, from what [`Self::prepare`] read and the tree. `None`
    /// leaves the block out (its source is not in this assembly).
    async fn answer(
        &self,
        hub: &ClientHub,
        ctx: &SecurityContext,
        prepared: Prepared,
        scope: &BlockScope<'_>,
    ) -> Option<BlockAnswer>;
}

/// Who a block saw at work in the period, for the idle-people rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Activity {
    /// The block says nothing about people.
    #[default]
    Silent,
    /// It would, but could not tell (its source could not be read or is
    /// not the caller's to see): nobody can be called idle.
    Unknown,
    /// These people (person ids).
    Seen(BTreeSet<String>),
}

/// What the core's own rules read off a block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signals {
    /// Spend per tenant (id) over the period and the one before; `None`
    /// when this block does not say, or it is unknown.
    pub spend: Option<BTreeMap<String, f64>>,
    pub previous: Option<BTreeMap<String, f64>>,
    /// The currency spend is in.
    pub currency: Option<String>,
    /// Stuck work per project (id); `None` when this block does not say.
    pub stuck: Option<BTreeMap<String, u32>>,
    pub activity: Activity,
}

/// One block's answer.
#[derive(Clone, Debug, Default)]
pub struct BlockAnswer {
    pub tile: Option<TileDto>,
    pub needs: Vec<BlockNeedDto>,
    pub signals: Signals,
    pub data: Value,
}

// ── What the portal draws ────────────────────────────────────────────────────

/// Words in each language the portal speaks, by language tag (`en`, `ru`).
/// `en` is always there; the portal falls back to it. A `{name}` is an
/// argument of the line ([`LineDto::args`]).
pub type Words = BTreeMap<String, String>;

/// Words in English and Russian.
pub fn words(en: &str, ru: &str) -> Words {
    BTreeMap::from([
        ("en".to_owned(), en.to_owned()),
        ("ru".to_owned(), ru.to_owned()),
    ])
}

/// Words in English only.
pub fn english(en: &str) -> Words {
    BTreeMap::from([("en".to_owned(), en.to_owned())])
}

/// One line of words with its arguments, formatted by the portal in the
/// reader's language.
#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct LineDto {
    pub text: Words,
    pub args: BTreeMap<String, ArgDto>,
}

/// One argument: `money` (`value` in `currency`), `count` (`value`, null
/// for unknown), `share` (`value`, a share, `+23%`), or `text` (`text`).
#[derive(Debug, Clone, Default, PartialEq)]
#[api_dto(response)]
pub struct ArgDto {
    pub kind: String,
    pub value: Option<f64>,
    pub currency: Option<String>,
    pub text: Option<String>,
}

impl LineDto {
    pub fn new(text: Words) -> Self {
        Self {
            text,
            args: BTreeMap::new(),
        }
    }

    pub fn money(mut self, name: &str, value: f64, currency: &str) -> Self {
        self.args.insert(
            name.to_owned(),
            ArgDto {
                kind: "money".into(),
                value: Some(value),
                currency: Some(currency.to_owned()),
                text: None,
            },
        );
        self
    }

    /// A number; `None` is said as unknown, never as zero.
    pub fn count(mut self, name: &str, value: Option<f64>) -> Self {
        self.args.insert(
            name.to_owned(),
            ArgDto {
                kind: "count".into(),
                value,
                ..ArgDto::default()
            },
        );
        self
    }

    pub fn text(mut self, name: &str, text: impl Into<String>) -> Self {
        self.args.insert(
            name.to_owned(),
            ArgDto {
                kind: "text".into(),
                text: Some(text.into()),
                ..ArgDto::default()
            },
        );
        self
    }
}

/// Where something leads: a screen at `route` (with `view` in it), or, with
/// `project_id`, that screen inside the project. The portal offers it only
/// where the screen shows.
#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct LinkDto {
    pub route: String,
    pub view: Option<String>,
    pub label: Words,
    pub workspace_id: Option<String>,
    pub project_id: Option<String>,
}

impl LinkDto {
    pub fn to(route: &str, label: Words) -> Self {
        Self {
            route: route.to_owned(),
            label,
            ..Self::default()
        }
    }
}

/// A list a tile folds out, each row leading somewhere.
#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct ItemsDto {
    /// The button that folds it out.
    pub label: Words,
    pub rows: Vec<OverviewItemDto>,
}

#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct OverviewItemDto {
    pub text: LineDto,
    pub link: LinkDto,
}

/// A tile: a title, its figure, quieter lines under it, where its figures
/// come from, and a list it folds out.
#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct TileDto {
    pub title: Words,
    pub value: Option<LineDto>,
    pub lines: Vec<LineDto>,
    pub link: Option<LinkDto>,
    pub items: Option<ItemsDto>,
}

/// Something that waits on the organization's leaders, in the kit's words.
#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct BlockNeedDto {
    /// Stable within the block (`queue:<person>`).
    pub key: String,
    /// `danger`, `warn` or `info`.
    pub tone: String,
    pub sentence: LineDto,
    pub detail: Option<LineDto>,
    /// Where it is answered.
    pub action: Option<LinkDto>,
    /// What it is about, folded out instead of the action.
    pub details: Option<DetailsDto>,
}

#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct DetailsDto {
    /// The button that folds them out.
    pub label: Words,
    pub rows: Vec<DetailRowDto>,
}

#[derive(Debug, Clone, Default)]
#[api_dto(response)]
pub struct DetailRowDto {
    pub text: String,
    /// An `http(s)` address it opens, in a new tab.
    pub href: Option<String>,
    /// What follows it, quieter.
    pub note: Vec<LineDto>,
}

/* ── What an overview block counts by ── */

/// A pull request is stuck after this many days without a move.
pub const STUCK_DAYS: u32 = 7;

/// The middle value; `None` for none.
pub fn median(values: &[u32]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut s = values.to_vec();
    s.sort_unstable();
    let mid = s.len() / 2;
    Some(if s.len() % 2 == 1 {
        f64::from(s[mid])
    } else {
        (f64::from(s[mid - 1]) + f64::from(s[mid])) / 2.0
    })
}
