//! The roadmap board as the components catalogue reads it, for the Reports
//! kit's crate (`org-reports-kit`): what a report is drawn over.
//!
//! The catalogue owns reading a board, because a board is a source of
//! component facts -- a gear's stage, ETA and who waits for it show on its
//! card whether or not anyone draws a report. What a report is, where its
//! plan lives and how it is laid out belong to the reports gear. Between the
//! two there are three questions, [`RoadmapCatalog`], filled by the core's
//! catalogue on the ClientHub (`hub.get::<dyn RoadmapCatalog>()`), and a few
//! pure readings of what it answers: a component's readiness
//! ([`readiness_of`]), the group a title files a gear under ([`group_of`]),
//! and the boards a finished sync could not read ([`unread_boards`]).
//!
//! Moved from the core's `components_catalog` (`port`, `sdk`, `roadmap`),
//! which re-exports each item where it was.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use toolkit_macros::api_dto;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// A roadmap board a sync reads. Half of a `catalog.sync` run's payload, so it
/// round-trips through the queue. The core's `RoadmapSource`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoardSource {
    /// Tenant that owns the GitHub connection.
    pub tenant: Uuid,
    /// Connection to use; the tenant's first GitHub connection when absent.
    #[serde(default)]
    pub connection_id: Option<Uuid>,
    /// Organization or user login that owns the board.
    pub owner: String,
    /// The board's number, as in `/orgs/<owner>/projects/<number>`.
    pub number: u32,
    /// What each priority letter stands for (`"A" → "Acronis"`). A letter with
    /// no entry is shown as the letter.
    #[serde(default)]
    pub consumers: BTreeMap<String, String>,
    /// Column names, for a board that does not use the defaults.
    #[serde(default)]
    pub fields: RoadmapFields,
    /// The issues whose direct sub-issues are the gears: `owner/repo#123`, or
    /// `123` for an issue that is itself on the board. Empty: every item is a
    /// gear.
    #[serde(default)]
    pub roots: Vec<String>,
}

/// Which of a board's columns answer which question. Every one optional: the
/// defaults read a board laid out the way GitHub lays one out.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RoadmapFields {
    /// Single-select holding the stage. Default `Status`.
    #[serde(default)]
    pub stage: Option<String>,
    /// Single-select saying whether the date is a commitment. Default `Commitment`.
    #[serde(default)]
    pub commitment: Option<String>,
    /// The per-consumer priority. Default: the field whose name ends in
    /// dotted letters, e.g. `Prio (A.C.V.Ag)`.
    #[serde(default)]
    pub priority: Option<String>,
    /// Effort estimate. Default: a field with `effort` in its name.
    #[serde(default)]
    pub effort: Option<String>,
}

impl RoadmapFields {
    /// The stage column's name.
    pub fn stage(&self) -> &str {
        self.stage.as_deref().unwrap_or("Status")
    }

    /// The commitment column's name.
    pub fn commitment(&self) -> &str {
        self.commitment.as_deref().unwrap_or("Commitment")
    }
}

/// A roadmap board a sync could not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadBoard {
    /// `owner/number`.
    pub board: String,
    pub error: String,
}

/// The boards a finished `catalog.sync` run could not read, from its result
/// (its `boards_unread`).
pub fn unread_boards(result: &Value) -> Vec<UnreadBoard> {
    result
        .get("boards_unread")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// One catalogued component's reconciled values.
#[derive(Clone, Debug)]
pub struct ComponentValues {
    pub name: String,
    pub category: String,
    pub values: Map<String, Value>,
}

/// What the catalogue answers about the roadmap, on the ClientHub.
#[async_trait]
pub trait RoadmapCatalog: Send + Sync {
    /// The gears every board plans, as the last sync that read each board
    /// stored them (`roadmap_item` payloads).
    async fn planned(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<Value>>;

    /// Every catalogued component, with its values reconciled -- not the
    /// planned gears listed as components, which `planned` already answers.
    async fn components(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<ComponentValues>>;

    /// Queue a sync of one board: a `catalog.sync` run, the same a person
    /// starts from the Components page, queued on `within`, the core's proof
    /// of the board's tenant (`board.tenant`; a board of another tenant is
    /// refused). Answers the run's id.
    async fn sync_board(
        &self,
        within: &crate::reach::Reached,
        board: BoardSource,
    ) -> anyhow::Result<Uuid>;
}

/// One consumer waiting for a component, and how badly.
#[derive(Debug, Clone, PartialEq, Eq)]
#[api_dto(response)]
pub struct ReferenceDemandDto {
    /// The consumer, as the roadmap source names its priority letter.
    pub consumer: String,
    /// 1 is the most urgent.
    pub priority: u32,
}

/// One progress axis on the roadmap board (`Design`, `SDK`, …).
#[derive(Debug, Clone, PartialEq, Eq)]
#[api_dto(response)]
pub struct ReferenceAxisDto {
    pub label: String,
    /// What the board says: `80%`, `Done`, `N/A`.
    pub value: String,
    /// The same as a number, null for `N/A`.
    pub pct: Option<u32>,
}

/// Where a component is and whether its plan meets the demand for it: the
/// roadmap board's answer beside the repository's.
///
/// Every part is optional and a component with none of them has no readiness
/// at all (null), rather than a block of empty fields.
#[derive(Debug, Clone, PartialEq, Eq)]
#[api_dto(response)]
pub struct ReferenceReadinessDto {
    /// The board's stage (`In Dev`), and where it sits in the pipeline.
    pub stage: Option<String>,
    pub stage_at: Option<u32>,
    pub stage_of: Option<u32>,
    /// The repository's answer: `in development` … `mature`.
    pub lifecycle: Option<String>,
    /// The milestone and its due date, `YYYY-MM-DD`.
    pub milestone: Option<String>,
    pub due: Option<String>,
    /// Whether the date is a commitment.
    pub committed: Option<bool>,
    /// Plan meets demand: `on track`, `check`, `at risk`, `delivered`,
    /// `unplanned`; the lamp (`good`, `watch`, `bad`, `none`) and why.
    pub plan: Option<String>,
    pub plan_lamp: Option<String>,
    pub plan_reasons: Vec<String>,
    pub demand: Vec<ReferenceDemandDto>,
    pub progress: Vec<ReferenceAxisDto>,
    /// The newest release tag and when it was cut.
    pub last_release: Option<String>,
    pub released_on: Option<String>,
    /// How many catalogued components depend on this one.
    pub used_by: Option<u32>,
    /// The board item, a link.
    pub roadmap_item: Option<String>,
    /// The quality grade (`A`…`E`) and what would raise it: the fixes of
    /// every criterion it fails.
    pub grade: Option<String>,
    pub grade_fixes: Vec<String>,
}

/// A component's readiness, read off its resolved profile values: the
/// roadmap board's fields and the repository scan's lifecycle, release and
/// dependents. Null when none of them has an answer.
pub fn readiness_of(values: &Map<String, Value>) -> Option<ReferenceReadinessDto> {
    let field = |k: &str| values.get(k).filter(|v| !v.is_null());
    let brief = |k: &str| {
        field(k)
            .and_then(|v| v.get("b").or_else(|| v.get("v")))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let part = |k: &str, p: &str| {
        field(k)
            .and_then(|v| v.get(p))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    // `In Dev (3 of 6)`: where in the pipeline.
    let (stage_at, stage_of) = part("stage", "v")
        .and_then(|v| {
            let tail = v.rsplit_once('(')?.1.trim_end_matches(')').to_string();
            let (at, of) = tail.split_once(" of ")?;
            Some((at.trim().parse().ok()?, of.trim().parse().ok()?))
        })
        .map_or((None, None), |(a, o)| (Some(a), Some(o)));
    let array = |k: &str| {
        field(k)
            .and_then(|v| v.get("parts"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let demand: Vec<ReferenceDemandDto> = array("demand")
        .iter()
        .filter_map(|p| {
            Some(ReferenceDemandDto {
                consumer: p.get("consumer")?.as_str()?.to_string(),
                priority: u32::try_from(p.get("priority")?.as_u64()?).ok()?,
            })
        })
        .collect();
    let progress: Vec<ReferenceAxisDto> = array("roadmap_progress")
        .iter()
        .filter_map(|p| {
            Some(ReferenceAxisDto {
                label: p.get("label")?.as_str()?.to_string(),
                value: p.get("value")?.as_str()?.to_string(),
                pct: p
                    .get("pct")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok()),
            })
        })
        .collect();
    let plan = brief("convergence");
    // The reasons are only reasons when the lamp is not green: a green plan's
    // `v` is its brief repeated.
    let plan_lamp = part("convergence", "s");
    let plan_reasons: Vec<String> = match plan_lamp.as_deref() {
        Some("bad" | "watch") => part("convergence", "v")
            .map(|v| v.split("; ").map(str::to_string).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let out = ReferenceReadinessDto {
        stage: brief("stage"),
        stage_at,
        stage_of,
        lifecycle: brief("lifecycle"),
        milestone: brief("milestone"),
        due: part("milestone", "u"),
        committed: brief("commitment").map(|c| c == "committed"),
        plan,
        plan_lamp,
        plan_reasons,
        demand,
        progress,
        last_release: brief("lastrelease"),
        released_on: part("lastrelease", "u"),
        used_by: field("consumers")
            .and_then(|v| v.get("n"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok()),
        roadmap_item: part("roadmap_item", "l"),
        grade: brief("grade"),
        grade_fixes: field("grade")
            .and_then(|g| g.get("parts"))
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .filter(|p| p.get("pass") == Some(&Value::Bool(false)))
                    .filter_map(|p| p.get("fix").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    };
    let empty = out.stage.is_none()
        && out.lifecycle.is_none()
        && out.milestone.is_none()
        && out.plan.is_none()
        && out.demand.is_empty()
        && out.progress.is_empty()
        && out.last_release.is_none()
        && out.grade.is_none();
    (!empty).then_some(out)
}

/// The group a title files a gear under: its `DOMAIN - ` prefix
/// (`CORE - Tenant Resolver` → `CORE`), or `Ungrouped`.
pub fn group_of(title: &str) -> String {
    match title.split_once(" - ") {
        Some((prefix, _))
            if !prefix.trim().is_empty()
                && prefix
                    .trim()
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) =>
        {
            prefix.trim().to_string()
        }
        _ => "Ungrouped".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_unread_boards_are_read_off_a_sync_result() {
        let result = json!({
            "gears": 3,
            "boards_unread": [{ "board": "acme/7", "error": "no token" }],
        });
        assert_eq!(
            unread_boards(&result),
            vec![UnreadBoard {
                board: "acme/7".into(),
                error: "no token".into(),
            }]
        );
        assert!(unread_boards(&json!({ "gears": 3 })).is_empty());
        assert!(unread_boards(&json!(null)).is_empty());
    }

    #[test]
    fn a_title_files_a_gear_under_its_prefix() {
        assert_eq!(group_of("CORE - Tenant Resolver"), "CORE");
        assert_eq!(group_of("AI2 - Chat"), "AI2");
        assert_eq!(group_of("Core - lower case"), "Ungrouped");
        assert_eq!(group_of("No prefix"), "Ungrouped");
    }

    #[test]
    fn no_answer_is_no_readiness() {
        assert!(readiness_of(&Map::new()).is_none());
        let values = json!({ "stage": { "v": "In Dev (3 of 6)", "b": "In Dev" } });
        let r = readiness_of(values.as_object().unwrap()).expect("a readiness");
        assert_eq!(r.stage.as_deref(), Some("In Dev"));
        assert_eq!((r.stage_at, r.stage_of), (Some(3), Some(6)));
    }
}
