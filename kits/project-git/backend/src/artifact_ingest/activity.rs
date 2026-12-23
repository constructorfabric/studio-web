//! What has been happening, folded out of the graph a sync already filled.
//!
//! Two questions, both answered from the same nodes and both previously
//! answered in the browser:
//!
//! * **Per repository** — a week of pull-request and commit movement, for the
//!   Sources table. The product's own version of that table labels its numbers
//!   "demo values"; these are not, which is the whole point of folding them
//!   from real nodes rather than inventing a plausible seven.
//! * **Per project** — one feed of what was checked and what was said, for the
//!   Activity page.
//!
//! ── Why this is not in the browser any more ──────────────────────────────────
//!
//! Both folds needed their inputs in the page first, and both got them by
//! PAGING THE GRAPH. The Sources table walked `pull_request` and `commit`
//! newest-first until it fell out of the window — commits outnumber everything
//! else in a repository — and the Activity page walked `spec_finding` and
//! `comment` to a cap. The projection cannot narrow by a payload field, so
//! every one of those pages is a slice of the tenant's whole typed node set.
//!
//! One consequence is worth stating because it does NOT survive the move:
//! `olderThanWindow`, which let the browser stop its walk early, has no
//! counterpart here. There is no walk to stop — the projection is read once,
//! in this process, and the window is applied to what it holds.
//!
//! ── What the history can and cannot say ──────────────────────────────────────
//!
//! The feed shows the LATEST check per document and nothing before it, and that
//! is a property of the data rather than a shortcut: a `spec_finding`'s
//! instance id is keyed on (detector, subject), so re-running a detector
//! UPSERTS. There is one finding per detector per document, carrying when it
//! was last produced — a current state with a timestamp on it, not a log.
//! Comments are the other half and are a genuine history: every comment a sync
//! pulled is its own node with its own `created_at`.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A day, in milliseconds.
pub(super) const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Day `day` since the epoch as `YYYY-MM-DD`: a bound an RFC 3339 string
/// compares against as text (the index narrows commits by it).
pub(super) fn date_of_day(day: i64) -> String {
    // Days to a civil date, after Howard Hinnant's `civil_from_days`.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// One repository's movement over the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoActivity {
    /// Pull requests open RIGHT NOW, however old. Deliberately not windowed:
    /// one opened three weeks ago and still open is the one most worth seeing,
    /// and counting only the last seven days would hide it.
    pub open: u32,
    /// Pull requests merged inside the window. Windowed, because a merge rate
    /// is only interesting recently.
    pub merged: u32,
    /// Commits inside the window, for the same reason.
    pub commits: u32,
    /// One bucket per day, oldest first, always `days` long — so a sparkline
    /// never has to guess its own axis and a quiet repository draws a flat
    /// line rather than nothing.
    pub days: Vec<u32>,
}

impl RepoActivity {
    fn empty(days: usize) -> Self {
        Self {
            open: 0,
            merged: 0,
            commits: 0,
            days: vec![0; days],
        }
    }
}

/// Fold pull-request and commit nodes into one summary per repository.
///
/// `now` is a parameter rather than the clock so every row on one screen is
/// measured against the same instant: a render spanning midnight would
/// otherwise put two repositories on different axes.
#[must_use]
pub fn repo_activity(
    pulls: &[Value],
    commits: &[Value],
    now: i64,
    days: usize,
) -> BTreeMap<String, RepoActivity> {
    let mut out: BTreeMap<String, RepoActivity> = BTreeMap::new();
    // Buckets run to the END of today, so the last one is the day in progress
    // rather than a stub three hours wide that reads as a quiet day.
    let end = now.div_euclid(DAY_MS) * DAY_MS + DAY_MS;
    let start = end - days as i64 * DAY_MS;
    let bucket = |ms: Option<i64>| -> Option<usize> {
        let ms = ms?;
        if ms < start || ms >= end {
            return None;
        }
        usize::try_from((ms - start) / DAY_MS).ok()
    };

    for pull in pulls {
        let Some(repo) = field_str(pull, "repo") else {
            continue;
        };
        let activity = out
            .entry(repo.to_owned())
            .or_insert_with(|| RepoActivity::empty(days));
        let merged = pull.get("merged").and_then(Value::as_bool) == Some(true)
            || field_str(pull, "state") == Some("merged");
        let closed = merged || field_str(pull, "state") == Some("closed");
        if !closed {
            activity.open += 1;
        }
        // `updated_at` is when the pull request last moved, which for a merged
        // one is the merge. The node carries no `merged_at` of its own, and
        // inventing a more precise claim than the data supports is worse.
        let moved = bucket(instant(pull, "updated_at").or_else(|| instant(pull, "created_at")));
        if let Some(day) = moved {
            if merged {
                activity.merged += 1;
            }
            activity.days[day] += 1;
        }
    }

    for commit in commits {
        let Some(repo) = field_str(commit, "repo") else {
            continue;
        };
        let activity = out
            .entry(repo.to_owned())
            .or_insert_with(|| RepoActivity::empty(days));
        if bucket(instant(commit, "created_at")).is_some() {
            activity.commits += 1;
        }
    }
    out
}

// ── the feed ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Check,
    Comment,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Check => "check",
            EventKind::Comment => "comment",
        }
    }
}

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityEvent {
    pub id: String,
    pub kind: EventKind,
    /// What happened, in the product's words.
    pub event: String,
    /// What it happened to — a document, or the issue a comment is on.
    pub subject: String,
    /// Who or what did it. A detector is a "who" here: the product writes
    /// "Studio" for its own checks and this names the detector, which is the
    /// same claim with more in it.
    pub by: String,
    /// RFC 3339, or `None` when the node carries no time.
    pub recorded: Option<String>,
    /// The detector's own word for how it went, when there is one.
    pub severity: Option<String>,
    /// The [`ActivityDocument`] it happened to, by its `id`: what a screen
    /// folds a document's events under. `None` only for a comment that names
    /// neither a repository and number nor anything else to hang it on.
    pub document: Option<String>,
    /// `by` is an automation account ([`is_bot_login`]): a CI bot, an app, a
    /// project access token. Always `false` for a check: a detector is the
    /// product's own, and its kind already says so.
    pub by_bot: bool,
    /// A comment's opening words (the node's 80-character snippet).
    pub text: Option<String>,
    /// Where the comment is on its provider.
    pub url: Option<String>,
}

/// What a document is, as the feed tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    /// A pull request, or GitLab's merge request.
    PullRequest,
    Issue,
    /// A comment's target the sync did not keep, and whose address does not
    /// say which of the two it is.
    Item,
    /// A project document a check was run on.
    Document,
}

impl DocumentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DocumentKind::PullRequest => "pull_request",
            DocumentKind::Issue => "issue",
            DocumentKind::Item => "item",
            DocumentKind::Document => "document",
        }
    }
}

/// What the events of the feed happened to, once each: the feed's events
/// name one by `id`, so its title is sent once however many comments it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityDocument {
    /// The node's instance id; for a target the sync did not keep,
    /// `<repository node>#<number>`.
    pub id: String,
    pub kind: DocumentKind,
    /// The provider's number (`#42`, `!42`), for a pull request or issue.
    pub number: Option<i64>,
    pub title: Option<String>,
    /// Where it is on its provider.
    pub url: Option<String>,
    /// The repository's path on its provider (`group/repo`).
    pub repo: Option<String>,
    /// `open`, `closed`, `merged`, … as the provider says it.
    pub state: Option<String>,
}

/// The feed: its events, newest first, and the documents they name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivityFeed {
    pub events: Vec<ActivityEvent>,
    pub documents: Vec<ActivityDocument>,
}

/// The project's pull requests, issues and repositories, which name what a
/// comment is on: each `(instance id, value)` as the graph holds it.
#[derive(Debug, Clone, Copy, Default)]
pub struct FeedSources<'a> {
    pub pulls: &'a [(String, Value)],
    pub issues: &'a [(String, Value)],
    pub repos: &'a [(String, Value)],
}

// ── where an event stands in the feed ────────────────────────────────────────

/// An event's place in the feed: its time, newest first and undated last,
/// then its id. The feed's order, and what a page of it starts after
/// (`GET /activity?cursor=`, studio-web#1077).
///
/// The time is the node's own text, compared as text, because that is how
/// the domain model orders and compares a timestamp: a page the model cuts
/// is the page cut here. For what the sync writes -- RFC 3339 in UTC, each
/// host at its own precision -- text order is time order, except that two
/// hosts writing different precisions can swap two events of the same second,
/// and a time with an offset other than `Z` sorts by its local clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedKey {
    /// A finding's `recorded_at`; a comment's `created_at`, else its
    /// `updated_at`. `None`: the node carries no such text.
    pub at: Option<String>,
    pub id: String,
}

impl FeedKey {
    /// A finding's place: by when its check ran.
    #[must_use]
    pub fn of_finding(id: &str, value: &Value) -> Self {
        Self {
            at: finding_time(value).map(str::to_owned),
            id: id.to_owned(),
        }
    }

    /// A comment's place: by when it was written, else last edited.
    #[must_use]
    pub fn of_comment(id: &str, value: &Value) -> Self {
        Self {
            at: comment_time(value).map(str::to_owned),
            id: id.to_owned(),
        }
    }
}

impl Ord for FeedKey {
    /// `Less` comes first in the feed.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (&self.at, &other.at) {
            (Some(a), Some(b)) if a != b => b.cmp(a),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            _ => self.id.cmp(&other.id),
        }
    }
}

impl PartialOrd for FeedKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The time a finding sorts by: its `recorded_at`, when it is text.
pub(super) fn finding_time(value: &Value) -> Option<&str> {
    value.get("recorded_at").and_then(Value::as_str)
}

/// The time a comment sorts by: its `created_at` when it is text, else its
/// `updated_at`. Two fields, so the model reads the two kinds of comment
/// apart (`model_store`), each ordered by its own.
pub(super) fn comment_time(value: &Value) -> Option<&str> {
    match value.get("created_at") {
        Some(Value::String(at)) => Some(at),
        _ => value.get("updated_at").and_then(Value::as_str),
    }
}

/// Where the next page of the feed starts, as the answer hands it out
/// (`next_cursor`) and takes it back (`cursor`): the last event of the page
/// before, and the feed's `total` as the first page counted it, so the pages
/// after it say the same number without counting the feed again.
///
/// Opaque to a caller: base64url of a small JSON object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedCursor {
    pub after: FeedKey,
    pub total: u64,
}

impl FeedCursor {
    #[must_use]
    pub fn encode(&self) -> String {
        use base64::Engine as _;
        let body = serde_json::json!({
            "at": self.after.at,
            "id": self.after.id,
            "total": self.total,
        });
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(body.to_string())
    }

    /// `None` for anything [`FeedCursor::encode`] did not write.
    #[must_use]
    pub fn decode(token: &str) -> Option<Self> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(token.trim())
            .ok()?;
        let body: Value = serde_json::from_slice(&bytes).ok()?;
        let at = match body.get("at")? {
            Value::Null => None,
            Value::String(at) => Some(at.clone()),
            _ => return None,
        };
        Some(Self {
            after: FeedKey {
                at,
                id: body.get("id")?.as_str()?.to_owned(),
            },
            total: body.get("total")?.as_u64()?,
        })
    }
}

/// An account that is automation rather than a person, read off its login.
///
/// The providers' own conventions: GitHub apps are `name[bot]`, GitLab's
/// project and group access tokens are `project_<n>_bot_<hash>` and
/// `group_<n>_bot_<hash>`, and everyone else spells it as a `bot` word of its
/// own (`ci-bot`, `bot_release`). A few well-known automations carry no such
/// word. A login is only a hint, so this errs towards a person: `abbot` and
/// `robotics` are not bots.
#[must_use]
pub fn is_bot_login(login: &str) -> bool {
    const KNOWN: [&str; 8] = [
        "dependabot",
        "renovate",
        "renovatebot",
        "github-actions",
        "gitlab-ci",
        "mergify",
        "codecov",
        "sonarcloud",
    ];
    let lower = login.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.ends_with("[bot]") || KNOWN.contains(&lower.as_str()) {
        return true;
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == "bot" || word == "bots")
}

/// Which of a pull request and an issue a comment's own address says it is
/// on: GitHub writes `/pull/42#…` or `/issues/42#…`, GitLab
/// `/-/merge_requests/42#note_…` or `/-/issues/42#note_…`.
fn kind_in_url(url: &str) -> Option<DocumentKind> {
    if url.contains("/pull/") || url.contains("/merge_requests/") {
        Some(DocumentKind::PullRequest)
    } else if url.contains("/issues/") || url.contains("/work_items/") {
        Some(DocumentKind::Issue)
    } else {
        None
    }
}

/// A comment's address without its anchor: the page of what it is on.
fn page_of(url: &str) -> String {
    url.split('#').next().unwrap_or(url).to_owned()
}

/// Pull requests or issues by their repository and number.
fn by_number(nodes: &[(String, Value)]) -> HashMap<(&str, i64), (&str, &Value)> {
    nodes
        .iter()
        .filter_map(|(id, v)| {
            let repo = field_str(v, "repo")?;
            let number = v.get("number").and_then(Value::as_i64)?;
            Some(((repo, number), (id.as_str(), v)))
        })
        .collect()
}

/// One feed out of findings and comments, newest first.
///
/// `name_of` turns a subject node id into something worth reading. A subject
/// nothing can name falls back to its own path and then to its id: a row
/// naming an opaque id is still a row somebody can chase, and DROPPING it
/// would hide a check that really happened.
#[must_use]
pub fn activity_feed(
    findings: &[(String, Value)],
    comments: &[(String, Value)],
    name_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<ActivityEvent> {
    activity_feed_with_documents(findings, comments, name_of, FeedSources::default()).events
}

/// [`activity_feed`], with what each event happened to: a comment is hung on
/// the pull request or issue of its repository and number — the one its own
/// address names where the provider numbers the two apart (GitLab), else the
/// pull request, else the issue — and a check on its document. A comment
/// whose target the sync did not keep still gets a document, from its
/// repository, number and address, so its events still fold together and
/// still link somewhere.
#[must_use]
pub fn activity_feed_with_documents(
    findings: &[(String, Value)],
    comments: &[(String, Value)],
    name_of: &dyn Fn(&str) -> Option<String>,
    sources: FeedSources<'_>,
) -> ActivityFeed {
    let mut out: Vec<(FeedKey, ActivityEvent)> =
        Vec::with_capacity(findings.len() + comments.len());
    let mut documents: BTreeMap<String, ActivityDocument> = BTreeMap::new();

    let repo_path: HashMap<&str, &str> = sources
        .repos
        .iter()
        .filter_map(|(id, v)| Some((id.as_str(), field_str(v, "full_path")?)))
        .collect();
    let pulls = by_number(sources.pulls);
    let issues = by_number(sources.issues);

    for (id, value) in findings {
        let subject = field_str(value, "subject");
        let path = field_str(value, "path");
        let named = subject
            .and_then(name_of)
            .or_else(|| path.map(leaf))
            .or_else(|| subject.map(str::to_owned))
            .unwrap_or_else(|| id.clone());
        let document = subject.map_or_else(|| format!("finding:{id}"), str::to_owned);
        documents
            .entry(document.clone())
            .or_insert_with(|| ActivityDocument {
                id: document.clone(),
                kind: DocumentKind::Document,
                number: None,
                title: Some(named.clone()),
                url: None,
                repo: None,
                state: None,
            });
        out.push((
            FeedKey::of_finding(id, value),
            ActivityEvent {
                id: id.clone(),
                kind: EventKind::Check,
                event: "Document checked".to_owned(),
                subject: named,
                by: field_str(value, "detector").unwrap_or("Studio").to_owned(),
                recorded: field_str(value, "recorded_at").map(str::to_owned),
                severity: field_str(value, "severity").map(str::to_owned),
                document: Some(document),
                by_bot: false,
                text: None,
                url: None,
            },
        ));
    }

    for (id, value) in comments {
        let number = value.get("target_number").and_then(Value::as_i64);
        let repo = field_str(value, "repo");
        let url = field_str(value, "url");
        let by = field_str(value, "author").unwrap_or("unknown").to_owned();
        let document = match (repo, number) {
            (Some(repo), Some(n)) => {
                let key = (repo, n);
                let hint = url.and_then(kind_in_url);
                let found = match hint {
                    Some(DocumentKind::PullRequest) => {
                        pulls.get(&key).map(|f| (DocumentKind::PullRequest, f))
                    }
                    Some(DocumentKind::Issue) => issues.get(&key).map(|f| (DocumentKind::Issue, f)),
                    _ => None,
                }
                .or_else(|| pulls.get(&key).map(|f| (DocumentKind::PullRequest, f)))
                .or_else(|| issues.get(&key).map(|f| (DocumentKind::Issue, f)));
                let repo_name = repo_path.get(repo).map(|p| (*p).to_owned());
                let doc = match found {
                    Some((kind, (node, v))) => ActivityDocument {
                        id: (*node).to_owned(),
                        kind,
                        number: Some(n),
                        title: field_str(v, "title").map(str::to_owned),
                        url: field_str(v, "url").map(str::to_owned),
                        repo: repo_name,
                        state: if v.get("merged").and_then(Value::as_bool) == Some(true) {
                            Some("merged".to_owned())
                        } else {
                            field_str(v, "state").map(str::to_owned)
                        },
                    },
                    None => ActivityDocument {
                        id: format!("{repo}#{n}"),
                        kind: hint.unwrap_or(DocumentKind::Item),
                        number: Some(n),
                        title: None,
                        url: url.map(page_of),
                        repo: repo_name,
                        state: None,
                    },
                };
                let doc_id = doc.id.clone();
                documents.entry(doc_id.clone()).or_insert(doc);
                Some(doc_id)
            }
            _ => None,
        };
        out.push((
            FeedKey::of_comment(id, value),
            ActivityEvent {
                id: id.clone(),
                kind: EventKind::Comment,
                event: "Comment".to_owned(),
                // The comment's own text is its title; what it is ON is the number.
                subject: match number {
                    Some(n) => format!("#{n}"),
                    None => field_str(value, "title")
                        .map(str::to_owned)
                        .unwrap_or_else(|| id.clone()),
                },
                by_bot: is_bot_login(&by),
                by,
                recorded: field_str(value, "created_at")
                    .or_else(|| field_str(value, "updated_at"))
                    .map(str::to_owned),
                severity: None,
                document,
                text: field_str(value, "title").map(str::to_owned),
                url: url.map(str::to_owned),
            },
        ));
    }

    // Newest first, and everything undated LAST rather than first: a missing
    // timestamp sorting to the top would put the least informative rows where
    // the most recent ones belong. Findings written before `recorded_at`
    // existed are exactly that case. The order is [`FeedKey`]'s, which a page
    // of the feed is cut by.
    out.sort_by(|(a, _), (b, _)| a.cmp(b));
    ActivityFeed {
        events: out.into_iter().map(|(_, event)| event).collect(),
        documents: documents.into_values().collect(),
    }
}

// ── one project's row ────────────────────────────────────────────────────────

/// The severities a detector writes for a verdict that FAILED. The rest are
/// verdicts too, but nothing is left to do about them, and a row counting them
/// would call a checked project busy.
///
/// `some` is not among them, although it reads like a warning: its only
/// writer is traceability, for a document that cites no other one in its set,
/// recorded with the gate passed and no items (`kits/project-specs/backend/src/record.rs`).
/// Counting it put a red "1 finding" on a document whose analysis shows nothing
/// to fix.
pub(super) const FAILING_SEVERITIES: [&str; 2] = ["high", "gate-failed"];

/// How many things one verdict says are wrong with its document.
///
/// The findings a detector placed in the text, under `details.findings` — "3
/// findings" means three places, not three detectors that looked. A verdict
/// recorded before the server kept the items has only its severity to say it
/// with, so a failing one counts as one rather than letting an old row read as
/// clean.
///
/// The one rule for both the Specs list and the projects table: when each
/// counted its own way they disagreed about the same project.
#[must_use]
pub fn placed_findings(verdict: &Value) -> u32 {
    placed_findings_except(verdict, &BTreeSet::new())
}

/// [`placed_findings`] without the findings a member marked as not a problem
/// (✗), by their `id` (the finding's fingerprint). A verdict whose every
/// placed finding was dismissed counts nothing, even when its severity fails:
/// the severity was the detector's summary of those findings.
#[must_use]
pub fn placed_findings_except(verdict: &Value, dismissed: &BTreeSet<String>) -> u32 {
    let items = verdict
        .get("details")
        .and_then(|d| d.get("findings"))
        .and_then(Value::as_array);
    if let Some(items) = items.filter(|i| !i.is_empty()) {
        let kept = items
            .iter()
            .filter(|f| {
                f.get("id")
                    .and_then(Value::as_str)
                    .is_none_or(|id| !dismissed.contains(id))
            })
            .count();
        return u32::try_from(kept).unwrap_or(u32::MAX);
    }
    u32::from(field_str(verdict, "severity").is_some_and(|s| FAILING_SEVERITIES.contains(&s)))
}

/// What a document's recorded verdicts say, for its row on the Specs list:
/// the artifacts port's (`studio_kit_ports::artifacts`). Its `findings` are
/// [`placed_findings`] summed over every detector's verdict.
pub use studio_kit_ports::artifacts::ReviewSummary;

/// Every document's verdicts folded into its summary, keyed by `subject`: a
/// file's node id, or `studio-doc:<id>` for a document written in Studio.
#[cfg(test)]
#[must_use]
pub fn review_by_subject(findings: &[(String, Value)]) -> HashMap<String, ReviewSummary> {
    review_by_subject_except(findings, &BTreeSet::new())
}

/// [`review_by_subject`], leaving out the findings members dismissed.
#[must_use]
pub fn review_by_subject_except(
    findings: &[(String, Value)],
    dismissed: &BTreeSet<String>,
) -> HashMap<String, ReviewSummary> {
    let mut out: HashMap<String, (ReviewSummary, Option<i64>)> = HashMap::new();
    for (_, f) in findings {
        let Some(subject) = field_str(f, "subject") else {
            continue;
        };
        let (summary, newest) = out.entry(subject.trim().to_owned()).or_default();
        summary.findings = summary
            .findings
            .saturating_add(placed_findings_except(f, dismissed));
        if let Some(at) = instant(f, "recorded_at")
            && newest.is_none_or(|n| at > n)
        {
            *newest = Some(at);
            summary.checked_at = field_str(f, "recorded_at").map(str::to_owned);
        }
    }
    out.into_iter().map(|(k, (s, _))| (k, s)).collect()
}

/// What a project's row in the projects table says about its review and its
/// sources, folded from the nodes those columns are about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSignals {
    /// Findings still to fix, counted by [`placed_findings`] over every
    /// verdict in the project — the Specs list's rows summed, since a verdict
    /// now goes with its document (studio-web#706).
    pub open_findings: u32,
    /// Unresolved threads the project's repositories report: on documents and
    /// on pull requests under review. `None` when no repository could say —
    /// a GitLab source, or one never synced from a checkout.
    pub open_comments: Option<u32>,
    /// Pull requests, folded across every repository of the project, over the
    /// same window and by the same rules as the Sources table.
    pub pulls: RepoActivity,
    /// Whether any pull request was ever synced. A project whose sources were
    /// never read has no activity to show, which is a different sentence from
    /// a quiet week.
    pub pulls_known: bool,
    /// The newest thing the feed would list first, if anything.
    pub last_event: Option<ActivityEvent>,
}

/// Fold one project's nodes into its row.
///
/// `now` is a parameter for the reason [`repo_activity`] gives: every row of
/// one table is measured against the same instant.
#[must_use]
pub fn project_signals(
    findings: &[(String, Value)],
    comments: &[(String, Value)],
    pulls: &[Value],
    repos: &[Value],
    now: i64,
    days: usize,
) -> ProjectSignals {
    let open_findings = findings
        .iter()
        .fold(0u32, |n, (_, f)| n.saturating_add(placed_findings(f)));

    let mut open_comments: Option<u32> = None;
    for repo in repos {
        for key in ["open_document_threads", "open_review_threads"] {
            if let Some(n) = repo.get(key).and_then(Value::as_u64) {
                let n = u32::try_from(n).unwrap_or(u32::MAX);
                open_comments = Some(open_comments.unwrap_or(0).saturating_add(n));
            }
        }
    }

    // Every repository on one axis: the project's row is one sparkline, not
    // one per repository. Folded from the per-repository answer so the two
    // screens cannot disagree about what counts as merged.
    let mut total = RepoActivity::empty(days);
    for a in repo_activity(pulls, &[], now, days).into_values() {
        total.open += a.open;
        total.merged += a.merged;
        for (day, n) in total.days.iter_mut().zip(a.days) {
            *day += n;
        }
    }

    ProjectSignals {
        open_findings,
        open_comments,
        pulls: total,
        pulls_known: !pulls.is_empty(),
        // Names only matter for reading the feed; the row shows what happened
        // and when, and falls back to the path exactly as the feed does.
        last_event: activity_feed(findings, comments, &|_| None)
            .into_iter()
            .next()
            .filter(|e| e.recorded.is_some()),
    }
}

// ── reading the nodes ────────────────────────────────────────────────────────

fn field_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn instant(value: &Value, key: &str) -> Option<i64> {
    parse_rfc3339_ms(field_str(value, key)?)
}

/// The last path segment, which is what a reader recognises.
fn leaf(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_owned()
}

/// An RFC 3339 timestamp as epoch milliseconds.
///
/// Hand-parsed rather than pulled from a date crate, because the whole of what
/// is needed is "is this before that": the nodes carry what a connector wrote,
/// which is `YYYY-MM-DDTHH:MM:SS` with an optional fraction and an optional
/// zone. Anything that is not that shape is `None`, and every caller treats
/// `None` as "no time on this node" rather than as a time.
pub(super) fn parse_rfc3339_ms(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !matches!(bytes[10], b'T' | b't' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let year: i64 = value.get(0..4)?.parse().ok()?;
    let month: u32 = value.get(5..7)?.parse().ok()?;
    let day: u32 = value.get(8..10)?.parse().ok()?;
    let hour: i64 = value.get(11..13)?.parse().ok()?;
    let minute: i64 = value.get(14..16)?.parse().ok()?;
    let second: i64 = value.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || day == 0 || day > 31 || hour > 23 || minute > 59 || second > 60
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let mut ms = ((days * 24 + hour) * 60 + minute) * 60 + second;
    ms *= 1000;

    // The offset, when there is one. `Z` and a missing zone both mean UTC
    // here: a connector that omits it is writing UTC, and guessing a local
    // zone would move every row by hours.
    let rest = &value[19..];
    let rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if let Some(sign) = rest.chars().next()
        && (sign == '+' || sign == '-')
    {
        let offset = &rest[1..];
        let (oh, om) = match offset.split_once(':') {
            Some((h, m)) => (h, m),
            None if offset.len() >= 4 => (&offset[0..2], &offset[2..4]),
            None => return Some(ms),
        };
        let oh: i64 = oh.parse().ok()?;
        let om: i64 = om.get(0..2).unwrap_or(om).parse().ok()?;
        let delta = (oh * 60 + om) * 60 * 1000;
        ms += if sign == '-' { delta } else { -delta };
    }
    Some(ms)
}

/// Howard Hinnant's `days_from_civil`.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 2026-09-23T12:00:00Z, a Wednesday.
    const NOW: i64 = 1_790_164_800_000;

    fn ago(days: i64) -> String {
        let ms = NOW - days * DAY_MS;
        let secs = ms / 1000;
        let day = secs.div_euclid(86_400);
        let rest = secs.rem_euclid(86_400);
        let (y, m, d) = civil(day);
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
            rest / 3600,
            (rest % 3600) / 60,
            rest % 60
        )
    }

    fn civil(z: i64) -> (i64, u32, u32) {
        let z = z + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
        (if m <= 2 { y + 1 } else { y }, m, d)
    }

    fn pull(state: &str, updated: &str, repo: &str) -> Value {
        json!({ "repo": repo, "state": state, "updated_at": updated })
    }

    fn commit_at(created: &str, repo: &str) -> Value {
        json!({ "repo": repo, "created_at": created })
    }

    // ---- reading the clock -------------------------------------------------

    #[test]
    fn a_timestamp_reads_back_as_the_instant_it_names() {
        assert_eq!(parse_rfc3339_ms("2026-09-23T12:00:00Z"), Some(NOW));
        // A fraction and a missing zone are both things connectors write.
        assert_eq!(parse_rfc3339_ms("2026-09-23T12:00:00.123Z"), Some(NOW));
        assert_eq!(parse_rfc3339_ms("2026-09-23T12:00:00"), Some(NOW));
        // An offset moves it, in the direction that makes the instant equal.
        assert_eq!(parse_rfc3339_ms("2026-09-23T14:00:00+02:00"), Some(NOW));
        assert_eq!(parse_rfc3339_ms("2026-09-23T10:00:00-0200"), Some(NOW));
    }

    #[test]
    fn a_time_that_is_not_one_is_no_time_rather_than_a_wrong_one() {
        for value in ["", "yesterday", "2026-09-23", "2026-13-01T00:00:00Z", "x"] {
            assert_eq!(parse_rfc3339_ms(value), None, "{value}");
        }
    }

    // ---- a week of movement ------------------------------------------------

    #[test]
    fn an_open_pull_request_counts_however_old_it_is() {
        // The one most worth seeing, and a window would hide it.
        let out = repo_activity(&[pull("open", &ago(90), "r1")], &[], NOW, 7);
        assert_eq!(out["r1"].open, 1);
        assert_eq!(out["r1"].merged, 0);
    }

    #[test]
    fn a_merge_counts_only_inside_the_window() {
        let inside = repo_activity(&[pull("merged", &ago(2), "r1")], &[], NOW, 7);
        assert_eq!(inside["r1"].merged, 1);
        let outside = repo_activity(&[pull("merged", &ago(30), "r1")], &[], NOW, 7);
        assert_eq!(outside["r1"].merged, 0);
        assert_eq!(outside["r1"].open, 0, "merged is not open");
    }

    #[test]
    fn the_merged_flag_counts_as_much_as_the_state() {
        let out = repo_activity(
            &[json!({ "repo": "r1", "merged": true, "updated_at": ago(1) })],
            &[],
            NOW,
            7,
        );
        assert_eq!(out["r1"].merged, 1);
        assert_eq!(out["r1"].open, 0);
    }

    #[test]
    fn a_closed_unmerged_pull_request_is_not_open() {
        let out = repo_activity(&[pull("closed", &ago(1), "r1")], &[], NOW, 7);
        assert_eq!(out["r1"].open, 0);
        assert_eq!(out["r1"].merged, 0);
    }

    #[test]
    fn today_is_the_last_bucket_not_a_stub_at_the_end() {
        // The window runs to the END of today, so the day in progress is a
        // whole bucket rather than three hours that read as a quiet day.
        let out = repo_activity(&[pull("open", &ago(0), "r1")], &[], NOW, 7);
        assert_eq!(out["r1"].days.last().copied(), Some(1));
    }

    #[test]
    fn days_run_oldest_first() {
        let out = repo_activity(
            &[pull("open", &ago(6), "r1"), pull("open", &ago(0), "r1")],
            &[],
            NOW,
            7,
        );
        assert_eq!(out["r1"].days.first().copied(), Some(1));
        assert_eq!(out["r1"].days.last().copied(), Some(1));
    }

    #[test]
    fn a_quiet_repository_still_gets_a_full_week_of_buckets() {
        // So a sparkline draws a flat line rather than nothing at all.
        let out = repo_activity(&[], &[commit_at(&ago(1), "r1")], NOW, 7);
        assert_eq!(out["r1"].days.len(), 7);
        assert!(out["r1"].days.iter().all(|n| *n == 0));
        assert_eq!(out["r1"].commits, 1);
    }

    #[test]
    fn repositories_are_kept_apart() {
        let out = repo_activity(
            &[pull("open", &ago(1), "r1")],
            &[commit_at(&ago(1), "r2")],
            NOW,
            7,
        );
        assert_eq!(out["r1"].open, 1);
        assert_eq!(out["r1"].commits, 0);
        assert_eq!(out["r2"].open, 0);
        assert_eq!(out["r2"].commits, 1);
    }

    #[test]
    fn a_node_with_no_repository_on_it_is_ignored() {
        let out = repo_activity(
            &[json!({ "state": "open", "updated_at": ago(1) })],
            &[json!({ "created_at": ago(1) })],
            NOW,
            7,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn a_date_that_cannot_be_read_costs_the_bucket_not_the_row() {
        // The pull request is still open; only its place on the axis is lost.
        let out = repo_activity(
            &[json!({ "repo": "r1", "state": "open", "updated_at": "not a date" })],
            &[json!({ "repo": "r1", "created_at": "also not" })],
            NOW,
            7,
        );
        assert_eq!(out["r1"].open, 1);
        assert_eq!(out["r1"].commits, 0);
        assert!(out["r1"].days.iter().all(|n| *n == 0));
    }

    // ---- the feed ----------------------------------------------------------

    fn nothing_named(_: &str) -> Option<String> {
        None
    }

    fn finding(id: &str, value: Value) -> (String, Value) {
        (id.to_owned(), value)
    }

    #[test]
    fn a_finding_reads_as_a_check_naming_the_detector_that_made_it() {
        let out = activity_feed(
            &[finding(
                "f1",
                json!({ "subject": "n1", "detector": "bloat", "recorded_at": ago(1), "severity": "high" }),
            )],
            &[],
            &nothing_named,
        );
        assert_eq!(out[0].kind, EventKind::Check);
        assert_eq!(out[0].event, "Document checked");
        assert_eq!(out[0].by, "bloat");
        assert_eq!(out[0].severity.as_deref(), Some("high"));
    }

    #[test]
    fn a_check_with_no_detector_is_still_the_products_own() {
        let out = activity_feed(
            &[finding("f1", json!({ "subject": "n1" }))],
            &[],
            &nothing_named,
        );
        assert_eq!(out[0].by, "Studio");
    }

    #[test]
    fn a_subject_falls_back_to_its_file_then_to_its_id_rather_than_being_dropped() {
        let named = |id: &str| (id == "n1").then(|| "prd.md".to_owned());
        let out = activity_feed(
            &[
                finding("f1", json!({ "subject": "n1" })),
                finding(
                    "f2",
                    json!({ "subject": "n2", "path": "docs/adr/0007-shell.md" }),
                ),
                finding("f3", json!({})),
            ],
            &[],
            &named,
        );
        let by_id = |id: &str| out.iter().find(|e| e.id == id).unwrap();
        assert_eq!(by_id("f1").subject, "prd.md", "the name wins");
        assert_eq!(by_id("f2").subject, "0007-shell.md", "then the file");
        assert_eq!(by_id("f3").subject, "f3", "and a row is never dropped");
    }

    #[test]
    fn a_comment_reads_as_what_it_is_on_not_as_its_own_text() {
        let out = activity_feed(
            &[],
            &[finding(
                "c1",
                json!({ "target_number": 42, "title": "Looks good to me", "author": "ann" }),
            )],
            &nothing_named,
        );
        assert_eq!(out[0].kind, EventKind::Comment);
        assert_eq!(out[0].subject, "#42");
        assert_eq!(out[0].by, "ann");
    }

    #[test]
    fn a_comment_with_no_number_falls_back_to_its_title() {
        let out = activity_feed(
            &[],
            &[finding("c1", json!({ "title": "On the design" }))],
            &nothing_named,
        );
        assert_eq!(out[0].subject, "On the design");
        assert_eq!(out[0].by, "unknown");
    }

    // ---- what each event happened to ---------------------------------------

    #[test]
    fn a_comment_is_hung_on_its_pull_request_with_its_title_and_repository() {
        let pulls = [finding(
            "pr1",
            json!({ "repo": "r1", "number": 42, "title": "Add the parser", "url": "https://git.example/g/app/pull/42", "state": "closed", "merged": true }),
        )];
        let repos = [finding("r1", json!({ "full_path": "g/app" }))];
        let comments = [finding(
            "c1",
            json!({ "repo": "r1", "target_number": 42, "title": "Looks good", "author": "ann",
                    "url": "https://git.example/g/app/pull/42#issuecomment-1" }),
        )];
        let feed = activity_feed_with_documents(
            &[],
            &comments,
            &nothing_named,
            FeedSources {
                pulls: &pulls,
                issues: &[],
                repos: &repos,
            },
        );
        let event = &feed.events[0];
        assert_eq!(event.document.as_deref(), Some("pr1"));
        assert_eq!(event.text.as_deref(), Some("Looks good"));
        assert!(!event.by_bot);
        assert_eq!(feed.documents.len(), 1);
        let doc = &feed.documents[0];
        assert_eq!(doc.kind, DocumentKind::PullRequest);
        assert_eq!(doc.number, Some(42));
        assert_eq!(doc.title.as_deref(), Some("Add the parser"));
        assert_eq!(doc.repo.as_deref(), Some("g/app"));
        assert_eq!(doc.state.as_deref(), Some("merged"), "a merged one says so");
    }

    #[test]
    fn where_issues_and_merge_requests_share_numbers_the_address_decides() {
        let pulls = [finding(
            "mr5",
            json!({ "repo": "r1", "number": 5, "title": "MR five" }),
        )];
        let issues = [finding(
            "is5",
            json!({ "repo": "r1", "number": 5, "title": "Issue five" }),
        )];
        let comments = [
            finding(
                "c1",
                json!({ "repo": "r1", "target_number": 5, "url": "https://git.example/g/app/-/issues/5#note_1" }),
            ),
            finding(
                "c2",
                json!({ "repo": "r1", "target_number": 5, "url": "https://git.example/g/app/-/merge_requests/5#note_2" }),
            ),
            finding("c3", json!({ "repo": "r1", "target_number": 5 })),
        ];
        let feed = activity_feed_with_documents(
            &[],
            &comments,
            &nothing_named,
            FeedSources {
                pulls: &pulls,
                issues: &issues,
                repos: &[],
            },
        );
        let doc_of = |id: &str| {
            feed.events
                .iter()
                .find(|e| e.id == id)
                .unwrap()
                .document
                .clone()
                .unwrap()
        };
        assert_eq!(doc_of("c1"), "is5");
        assert_eq!(doc_of("c2"), "mr5");
        assert_eq!(doc_of("c3"), "mr5", "no address: the pull request first");
        assert_eq!(feed.documents.len(), 2, "each document once");
    }

    #[test]
    fn a_target_the_sync_did_not_keep_still_folds_and_links() {
        let comments = [
            finding(
                "c1",
                json!({ "repo": "r1", "target_number": 7, "url": "https://git.example/g/app/issues/7#issuecomment-1" }),
            ),
            finding(
                "c2",
                json!({ "repo": "r1", "target_number": 7, "url": "https://git.example/g/app/issues/7#issuecomment-2" }),
            ),
        ];
        let feed =
            activity_feed_with_documents(&[], &comments, &nothing_named, FeedSources::default());
        assert_eq!(feed.events[0].document, feed.events[1].document);
        let doc = &feed.documents[0];
        assert_eq!(doc.id, "r1#7");
        assert_eq!(doc.kind, DocumentKind::Issue);
        assert_eq!(
            doc.url.as_deref(),
            Some("https://git.example/g/app/issues/7")
        );
        assert_eq!(doc.title, None);
    }

    #[test]
    fn a_check_is_hung_on_the_document_it_checked() {
        let feed = activity_feed_with_documents(
            &[finding(
                "f1",
                json!({ "subject": "n1", "detector": "leak" }),
            )],
            &[],
            &|id| (id == "n1").then(|| "prd.md".to_owned()),
            FeedSources::default(),
        );
        assert_eq!(feed.events[0].document.as_deref(), Some("n1"));
        assert_eq!(feed.documents[0].kind, DocumentKind::Document);
        assert_eq!(feed.documents[0].title.as_deref(), Some("prd.md"));
        assert!(!feed.events[0].by_bot, "a detector is the product's own");
    }

    #[test]
    fn automation_accounts_are_told_from_people() {
        for bot in [
            "ci-bot",
            "release_bot",
            "project_49_bot_0a1b2c3d",
            "group_7_bot_ffff",
            "helper[bot]",
            "dependabot",
            "Renovate",
            "github-actions",
        ] {
            assert!(is_bot_login(bot), "{bot} is a bot");
        }
        for person in ["ann", "abbot", "robotics", "bottle-ann", "", "unknown"] {
            assert!(!is_bot_login(person), "{person} is not a bot");
        }
    }

    #[test]
    fn a_bot_comment_says_so() {
        let feed = activity_feed(
            &[],
            &[finding(
                "c1",
                json!({ "target_number": 1, "author": "ci-bot" }),
            )],
            &nothing_named,
        );
        assert!(feed[0].by_bot);
        assert_eq!(
            feed[0].document, None,
            "no repository: nothing to hang it on"
        );
    }

    #[test]
    fn the_feed_runs_newest_first() {
        let out = activity_feed(
            &[
                finding("old", json!({ "subject": "a", "recorded_at": ago(9) })),
                finding("new", json!({ "subject": "b", "recorded_at": ago(1) })),
            ],
            &[],
            &nothing_named,
        );
        assert_eq!(out[0].id, "new");
        assert_eq!(out[1].id, "old");
    }

    #[test]
    fn an_undated_row_goes_last_not_first() {
        // Findings written before `recorded_at` existed are exactly this case,
        // and they must not take the place where the most recent rows belong.
        let out = activity_feed(
            &[
                finding("undated", json!({ "subject": "a" })),
                finding("dated", json!({ "subject": "b", "recorded_at": ago(9) })),
            ],
            &[],
            &nothing_named,
        );
        assert_eq!(out[0].id, "dated");
        assert_eq!(out[1].id, "undated");
    }

    #[test]
    fn both_kinds_share_one_ordering() {
        let out = activity_feed(
            &[finding(
                "f",
                json!({ "subject": "a", "recorded_at": ago(5) }),
            )],
            &[finding(
                "c",
                json!({ "target_number": 1, "created_at": ago(1) }),
            )],
            &nothing_named,
        );
        assert_eq!(out[0].id, "c");
        assert_eq!(out[1].id, "f");
    }

    // ---- one project's row -------------------------------------------------

    fn verdict(id: &str, severity: &str, days_ago: i64) -> (String, Value) {
        (
            id.to_owned(),
            json!({ "subject": id, "path": format!("docs/{id}.md"), "severity": severity, "recorded_at": ago(days_ago) }),
        )
    }

    #[test]
    fn only_verdicts_left_to_fix_are_open() {
        let findings = [
            verdict("a", "high", 1),
            verdict("b", "gate-failed", 1),
            verdict("c", "some", 1),
            verdict("d", "gate-passed", 1),
            verdict("e", "clean", 1),
            verdict("f", "analyzed", 1),
        ];
        let s = project_signals(&findings, &[], &[], &[], NOW, 7);
        assert_eq!(s.open_findings, 2);
    }

    #[test]
    fn a_verdict_counts_the_findings_it_placed_in_the_text() {
        // Three places in the text, whatever the verdict's own word for it —
        // and the projects table counts them the same way the Specs list does.
        let placed = json!({
            "subject": "a",
            "severity": "gate-passed",
            "details": { "findings": [{ "id": "1" }, { "id": "2" }, { "id": "3" }] },
        });
        assert_eq!(placed_findings(&placed), 3);
        let s = project_signals(
            &[("a".to_owned(), placed), verdict("b", "high", 1)],
            &[],
            &[],
            &[],
            NOW,
            7,
        );
        assert_eq!(s.open_findings, 4);
    }

    #[test]
    fn a_verdict_without_items_counts_once_if_it_failed_and_never_otherwise() {
        for (severity, n) in [
            ("high", 1),
            ("gate-failed", 1),
            // Traceability's "cites nothing", recorded with the gate passed.
            ("some", 0),
            ("gate-passed", 0),
            ("clean", 0),
        ] {
            let v = json!({ "severity": severity, "details": { "findings": [] } });
            assert_eq!(placed_findings(&v), n, "{severity}");
        }
    }

    #[test]
    fn a_documents_review_is_its_verdicts_summed_and_dated_by_the_newest() {
        let findings = [
            (
                "f1".to_owned(),
                json!({ "subject": "n1", "detector": "purpose", "recorded_at": ago(3),
                        "details": { "findings": [{ "id": "1" }, { "id": "2" }] } }),
            ),
            (
                "f2".to_owned(),
                json!({ "subject": "n1", "detector": "bloat", "recorded_at": ago(1), "severity": "high" }),
            ),
            (
                "f3".to_owned(),
                json!({ "subject": "studio-doc:d1", "detector": "leak", "recorded_at": ago(2), "severity": "clean" }),
            ),
        ];
        let by = review_by_subject(&findings);
        assert_eq!(by["n1"].findings, 3);
        assert_eq!(by["n1"].checked_at.as_deref(), Some(ago(1).as_str()));
        // Checked and clean is not the same as never checked.
        assert_eq!(by["studio-doc:d1"].findings, 0);
        assert!(by["studio-doc:d1"].checked_at.is_some());
        assert!(!by.contains_key("n2"));
    }

    #[test]
    fn a_dismissed_finding_is_not_counted_and_all_dismissed_is_clean() {
        let verdict = json!({ "subject": "n1", "severity": "high",
            "details": { "findings": [{ "id": "a" }, { "id": "b" }] } });
        let one: BTreeSet<String> = ["a".to_owned()].into();
        assert_eq!(placed_findings_except(&verdict, &one), 1);
        let both: BTreeSet<String> = ["a".to_owned(), "b".to_owned()].into();
        assert_eq!(placed_findings_except(&verdict, &both), 0);
        let by = review_by_subject_except(&[("f".to_owned(), verdict)], &both);
        assert_eq!(by["n1"].findings, 0);
    }

    #[test]
    fn an_undated_verdict_counts_but_does_not_date_the_check() {
        let by = review_by_subject(&[(
            "f".to_owned(),
            json!({ "subject": "n1", "severity": "high" }),
        )]);
        assert_eq!(by["n1"].findings, 1);
        assert_eq!(by["n1"].checked_at, None);
    }

    #[test]
    fn open_comments_are_unknown_until_a_repository_says() {
        let s = project_signals(&[], &[], &[], &[json!({ "repo": "a" })], NOW, 7);
        assert_eq!(s.open_comments, None);
        let repos = [
            json!({ "open_document_threads": 2 }),
            json!({ "open_review_threads": 1, "open_document_threads": 0 }),
        ];
        let s = project_signals(&[], &[], &[], &repos, NOW, 7);
        assert_eq!(s.open_comments, Some(3));
    }

    #[test]
    fn pull_requests_of_every_repository_share_one_axis() {
        let pulls = [
            pull("open", &ago(0), "a"),
            pull("merged", &ago(1), "a"),
            pull("merged", &ago(1), "b"),
            pull("merged", &ago(30), "b"),
        ];
        let s = project_signals(&[], &[], &pulls, &[], NOW, 7);
        assert!(s.pulls_known);
        assert_eq!(s.pulls.open, 1);
        assert_eq!(s.pulls.merged, 2);
        assert_eq!(s.pulls.days.len(), 7);
        assert_eq!(s.pulls.days[5], 2);
        assert_eq!(s.pulls.days[6], 1);
        // Never synced is not the same as a quiet week.
        assert!(!project_signals(&[], &[], &[], &[], NOW, 7).pulls_known);
    }

    #[test]
    fn the_last_event_is_the_newest_dated_one() {
        let findings = [verdict("old", "clean", 3), verdict("new", "high", 1)];
        let s = project_signals(&findings, &[], &[], &[], NOW, 7);
        let last = s.last_event.expect("an event");
        assert_eq!(last.id, "new");
        assert_eq!(last.subject, "new.md");
        let undated = [(
            "x".to_owned(),
            json!({ "subject": "x", "severity": "high" }),
        )];
        assert_eq!(
            project_signals(&undated, &[], &[], &[], NOW, 7).last_event,
            None
        );
    }

    #[test]
    fn a_day_number_is_its_civil_date() {
        assert_eq!(date_of_day(0), "1970-01-01");
        assert_eq!(date_of_day(-1), "1969-12-31");
        assert_eq!(date_of_day(59), "1970-03-01");
        assert_eq!(date_of_day(10_957), "2000-01-01");
        assert_eq!(date_of_day(11_016), "2000-02-29");
        assert_eq!(date_of_day(20_774), "2026-11-17");
    }
}
