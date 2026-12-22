//! The project status port (ADR-0079 §4, "Project status"): what a kit's gear
//! says about a project's status and its delivery path, collected by the core
//! without naming the kit.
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
//! The core's studio-organizations asks every contributor of a gear that
//! starts side by side, as its own service identity in the project's
//! organization, and merges the [`StatusPart`]s lowest `order` first: the
//! first contributor to say a fact says it. A fact a contributor does not own
//! or could not read stays `None`, which the status words as not known.
//!
//! The facts' shapes ([`SpecQueues`], [`ModelFacts`], [`FindingFacts`],
//! [`ProductFacts`], [`CheckFacts`], [`BuildFacts`], [`Pull`], [`Deploy`]) and
//! the readings a kit makes of its own answers ([`spec_queues`],
//! [`product_record_facts`]) moved here from the core's
//! `organizations::{status, status_port, status_read}` and `project_path`,
//! which re-export them (#1201).
//!
//! **What the facts say is the kits' too** ([`StatusWords`]): the kit that
//! owns a part of the status (`project::ProjectKitParts`) words its steps of
//! the status path ([`PathStep`]), its signals ([`StatusSignal`]), the sources
//! it could not read ([`Unread`]) and its stages of the delivery path
//! (`path::KitStage`) from the facts every contributor read
//! ([`StatusFacts`]). The words read nothing: the facts are read once per
//! project, whatever number of kits word them. The core keeps the shell's own
//! parts (the repositories, a refused connection) and assembles the rest: the
//! path in its stages' order, the step to do now, the signals worst first,
//! the verdict.

use async_trait::async_trait;
use serde_json::Value;
use toolkit::client_hub::ClientHub;

use crate::path::{DeliveryFacts, KitStage, ProjectStageDto};
use crate::reach::Reached;
use crate::rollups::RowPart;

/// A kit's contribution to a project's status, registered by its gear.
pub struct StatusContributor {
    /// The gear that reads it (`studio-documents`): the core asks it only
    /// where that gear starts, and names it in its logs.
    pub gear: &'static str,
    /// Where its part stands when two say the same fact, lowest first.
    pub order: u16,
    pub source: &'static dyn StatusSource,
}

inventory::collect!(StatusContributor);

/// What a contributor reads.
#[async_trait]
pub trait StatusSource: Send + Sync {
    /// The facts this kit owns about the project `project` proves (the
    /// core's proof, ADR-0079 Amendment 3), read as its caller through the
    /// kit's own clients in `hub`. A read that fails leaves its facts `None`.
    async fn read(&self, hub: &ClientHub, project: &Reached) -> StatusPart;
}

/// The facts a project's status reads, each `None` until a kit says it.
#[derive(Clone, Debug, Default)]
pub struct StatusPart {
    /// The Specs queues.
    pub specs: Option<SpecQueues>,
    /// The project domain model.
    pub model: Option<ModelFacts>,
    /// Findings nobody decided.
    pub findings: Option<FindingFacts>,
    /// The product record's facts.
    pub product: Option<ProductFacts>,
    /// The engine's last verdict kept on the product record.
    pub product_check: Option<CheckFacts>,
    /// The saved description's revision; `Some(0)` for one in the
    /// repository only.
    pub product_revision: Option<i64>,
    /// The last build on the main branch.
    pub build: Option<BuildFacts>,
    /// The open pull requests, with whom each waits on by name.
    pub pulls: Option<Vec<Pull>>,
    /// The project's deployments.
    pub deployments: Option<Vec<Deploy>>,
    /// Stages 5-9 as the delivering kit decides them, on the wire: the core
    /// reads them into its own stages (`project_path`), and keeps only the
    /// ones it knows. Say only stages it numbers, or say nothing.
    pub delivery: Option<Vec<ProjectStageDto>>,
}

impl StatusPart {
    /// `other`'s facts where this part has none.
    pub fn absorb(&mut self, other: StatusPart) {
        fn take<T>(into: &mut Option<T>, from: Option<T>) {
            if into.is_none() {
                *into = from;
            }
        }
        take(&mut self.specs, other.specs);
        take(&mut self.model, other.model);
        take(&mut self.findings, other.findings);
        take(&mut self.product, other.product);
        take(&mut self.product_check, other.product_check);
        take(&mut self.product_revision, other.product_revision);
        take(&mut self.build, other.build);
        take(&mut self.pulls, other.pulls);
        take(&mut self.deployments, other.deployments);
        take(&mut self.delivery, other.delivery);
    }
}

// ── What the kits say of the facts ──────────────────────────────────────────

/// A project's line of its organization's health, as the core's overview
/// reads it: what a kit's signal may read beside the facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Health {
    /// A connection the project's repositories sync through is refused.
    pub refused: bool,
    /// Days without activity, when the project is quiet.
    pub quiet_days: Option<u32>,
    /// Its specs that fail their checks.
    pub specs_failing: Option<u32>,
    /// Its pull requests stuck, as the kits' Overview blocks count them.
    pub stuck: u32,
}

/// What every kit's words read: the facts every contributor said, and what
/// the core read of the project beside them. Read once per project, and
/// handed to each kit whole.
#[derive(Clone, Debug, Default)]
pub struct StatusFacts {
    /// Every contributor's [`StatusPart`], merged.
    pub part: StatusPart,
    /// The project's row of the projects table, as the kits filled it
    /// (`rollups::RowPart`); `None` when it could not be read.
    pub row: Option<RowPart>,
    /// The project's line of its organization's health; `None` when it
    /// could not be read.
    pub health: Option<Health>,
    /// Comment threads waiting on the caller: read in the IDE's sessions,
    /// which the server does not walk, so `None` there.
    pub waiting_on_me: Option<u32>,
}

/// How much a signal weighs on the verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// The project cannot go on until it is fixed.
    Blocked,
    /// At risk.
    Risk,
    /// Said, and moves no verdict.
    Info,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Blocked => "blocked",
            Level::Risk => "risk",
            Level::Info => "info",
        }
    }
}

/// One reason behind a project's verdict, as the kit it is read for words
/// it: one of the kit's `project::ProjectKitParts::signals`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusSignal {
    pub key: &'static str,
    pub level: Level,
    /// Where it stands among the signals of its level, every kit's, lowest
    /// first: the core lists the signals by level, then by this. The shell's
    /// own (a refused connection) is 0.
    pub order: u16,
    /// The reason in a few words.
    pub phrase: String,
    pub detail: Option<String>,
    /// What its button says (`Open Releases`).
    pub action_label: &'static str,
    /// The project tab its button opens, `pulls` (the pull requests list) or
    /// `ide`; a running kit that names a tab for the key
    /// (`project::ProjectKitParts::opens`) has its say over it.
    pub action_target: &'static str,
}

/// One step of a project's status path, as the kit whose tab holds it words
/// it: one of the kit's `project::ProjectKitParts::steps`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathStep {
    pub id: &'static str,
    /// The stage of the delivery path it is done for (`documents`,
    /// `product`): the status path lists its steps in their stages' order
    /// (`project::PathStage::number`), and one kit's steps of one stage in
    /// the order the kit gives them.
    pub stage: &'static str,
    /// The stage says what this step says: its state and its cause are the
    /// step's (Documents, Domain model, Findings). `false` where the kit
    /// decides the stage itself ([`StatusWords::delivery_stages`]).
    pub says_stage: bool,
    pub title: &'static str,
    /// Done or not; `None` when its read failed: never current, and never
    /// counted as not done.
    pub done: Option<bool>,
    /// One line from the data, e.g. "74 of 75 documents typed."
    pub status: String,
    /// The project tab where it is done; a running kit that names a tab for
    /// the step (`project::ProjectKitParts::opens`) has its say over it.
    pub tab: &'static str,
    /// Its button.
    pub action: &'static str,
    /// How the path strip draws it where its state does not say it:
    /// `failed` (a failed build, a product that does not resolve), `warn`
    /// (open high findings). `None`: by its state.
    pub flow: Option<&'static str>,
}

/// A source of a project's status a kit could not read, as it names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread {
    /// Where it stands among every kit's, lowest first; the shell's own
    /// repositories are 0.
    pub order: u16,
    /// What could not be read (`pull requests`).
    pub name: &'static str,
}

/// What a kit says of a project's status from the facts: its steps of the
/// status path, its signals, the sources it could not read and its stages of
/// the delivery path. Registered with the kit's parts
/// (`project::ProjectKitParts::words`); asked only where the kit applies to
/// the project, and never for a switched-off kit. Pure: it reads nothing.
pub trait StatusWords: Send + Sync {
    /// Its steps of the status path, in its order.
    fn steps(&self, _facts: &StatusFacts) -> Vec<PathStep> {
        Vec::new()
    }

    /// Its signals: only the ones that have something to say.
    fn signals(&self, _facts: &StatusFacts) -> Vec<StatusSignal> {
        Vec::new()
    }

    /// The sources of its parts it could not read: their parts are not
    /// known, never counted as nothing wrong or nothing done.
    fn unread(&self, _facts: &StatusFacts) -> Vec<Unread> {
        Vec::new()
    }

    /// Its stages of the delivery path from the product to running, from
    /// `facts`: the same on the project's Overview and on the delivering
    /// kit's tab. Stages 1-4 are said by the steps ([`PathStep::says_stage`]).
    fn delivery_stages(&self, _facts: &DeliveryFacts<'_>) -> Vec<KitStage> {
        Vec::new()
    }
}

// ── The facts ───────────────────────────────────────────────────────────────

/// The Specs queues: typed (bound), waiting for a decision, not read yet, and
/// history (an OpenSpec archive), which is none of the other three.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpecQueues {
    pub bound: u32,
    pub needs_review: u32,
    pub not_scanned: u32,
    /// Decided files a spec layout keeps as history: told apart, never
    /// counted among the documents to type.
    pub history: u32,
}

/// The project domain model: documents read out of how many, facts, a build running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelFacts {
    pub documents: u32,
    pub extracted: u32,
    pub facts: u32,
    pub running: bool,
}

/// Findings nobody has decided yet, and how many of them are high.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindingFacts {
    pub open: u32,
    pub high: u32,
}

/// The product record: gears picked and what the last check said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProductFacts {
    pub gears: u32,
    /// `None` before it was ever checked.
    pub resolves: Option<bool>,
    pub errors: u32,
    /// Saved to the repository.
    pub written: bool,
}

/// The engine's last verdict kept on the product record
/// (`checks.<profile>`): whether it resolves, its errors, and the
/// description revision it was about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckFacts {
    pub ok: bool,
    pub errors: u32,
    pub revision: Option<i64>,
}

/// The newest finished build on the main branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildFacts {
    /// No build was ever seen.
    Never,
    Last {
        status: String,
        sha: String,
    },
}

/// An open pull request as the signals read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pull {
    pub draft: bool,
    /// `review`, `author`, `nobody`, `draft`, …
    pub waiting: String,
    /// Who it waits on, by name.
    pub waiting_on: Vec<String>,
    pub days_since_update: Option<u32>,
}

/// A deployment as the signals read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Deploy {
    /// `install` when absent.
    pub action: Option<String>,
    pub preview: bool,
    pub state: String,
    pub environment_name: String,
    pub reason: Option<String>,
    pub outcome: Option<String>,
    /// Decided, else requested; RFC 3339.
    pub at: String,
}

fn u32_of(v: &Value) -> u32 {
    v.as_u64()
        .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

fn len_of(v: &Value) -> u32 {
    v.as_array()
        .map_or(0, |a| u32::try_from(a.len()).unwrap_or(u32::MAX))
}

/// The spec rows' queues, from their `(queue, count)`.
pub fn spec_queues(counts: &[(String, u32)]) -> SpecQueues {
    let n = |q: &str| counts.iter().find(|(k, _)| k == q).map_or(0, |(_, c)| *c);
    SpecQueues {
        bound: n("bound"),
        needs_review: n("needs-review"),
        not_scanned: n("not-scanned"),
        history: n("history"),
    }
}

/// `GET /studio-product/v1/projects/{project_id}/product`: its record, or
/// nothing picked yet.
pub fn product_facts(page: &Value) -> ProductFacts {
    let v = &page["nodes"][0]["value"];
    let preview = &v["last_preview"];
    ProductFacts {
        gears: len_of(&v["gears"]),
        resolves: preview["ok"].as_bool(),
        errors: u32_of(&preview["errors"]),
        written: v["written"].as_bool().unwrap_or(false)
            || v["description"].as_str().is_some_and(|d| !d.is_empty())
            || v["description"].is_object(),
    }
}

/// The newest verdict of the product record's `checks`, whichever profile.
pub fn check_facts(record: &Value) -> Option<CheckFacts> {
    let at = |c: &Value| c["checked_at"].as_str().unwrap_or_default().to_owned();
    record["checks"]
        .as_object()?
        .values()
        .filter(|c| c["ok"].is_boolean())
        .max_by_key(|c| at(c))
        .map(|c| CheckFacts {
            ok: c["ok"].as_bool().unwrap_or(false),
            errors: c["errors"]
                .as_u64()
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
            revision: c["revision"].as_i64(),
        })
}

/// The product record as the path reads it: its facts, and the engine's
/// last verdict kept on it (`checks.<profile>`).
pub fn product_record_facts(record: Option<&Value>) -> (ProductFacts, Option<CheckFacts>) {
    let page = match record {
        Some(value) => serde_json::json!({"nodes": [{"value": value}]}),
        None => serde_json::json!({"nodes": []}),
    };
    (product_facts(&page), record.and_then(check_facts))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_first_part_to_say_a_fact_says_it() {
        let mut merged = StatusPart {
            model: Some(ModelFacts {
                documents: 3,
                ..ModelFacts::default()
            }),
            ..StatusPart::default()
        };
        merged.absorb(StatusPart {
            model: Some(ModelFacts::default()),
            findings: Some(FindingFacts { open: 2, high: 1 }),
            ..StatusPart::default()
        });
        assert_eq!(merged.model.map(|m| m.documents), Some(3));
        assert_eq!(merged.findings, Some(FindingFacts { open: 2, high: 1 }));
        assert_eq!(merged.product, None);
    }

    #[test]
    fn the_queues_read_their_counts_and_nothing_else() {
        let counts = vec![
            ("bound".to_owned(), 74),
            ("needs-review".to_owned(), 1),
            ("history".to_owned(), 12),
            ("all".to_owned(), 102),
        ];
        assert_eq!(
            spec_queues(&counts),
            SpecQueues {
                bound: 74,
                needs_review: 1,
                not_scanned: 0,
                history: 12,
            }
        );
    }

    #[test]
    fn the_product_record_gives_its_facts_and_its_newest_check() {
        let record = json!({"gears": ["a", "b", "c"], "last_preview": {"ok": true, "errors": 0},
            "checks": {
                "dev": {"ok": true, "errors": 0, "revision": 1, "checked_at": "2026-11-19T00:00:00Z"},
                "prod": {"ok": false, "errors": 1, "revision": 2, "checked_at": "2026-11-20T00:00:00Z"}}});
        let (facts, check) = product_record_facts(Some(&record));
        assert_eq!(facts.gears, 3);
        assert_eq!(facts.resolves, Some(true));
        assert_eq!(
            check,
            Some(CheckFacts {
                ok: false,
                errors: 1,
                revision: Some(2)
            })
        );
        assert_eq!(product_record_facts(None), (ProductFacts::default(), None));
    }
}
